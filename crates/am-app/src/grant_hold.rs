//! The grant hold and the Reload confirmation (epic 4 story 18, '4.18a';
//! AD-15, AD-16; DR-037, DR-038, DR-072, DR-106, DR-133, DR-263, DR-377).
//!
//! - [`check`]: every start (a run, a schedule's fire, a queued or
//!   triggered start, a Source load, a drop folder's load) compares the
//!   snapshot it is about to use with the store's approved grant set
//!   through `am_config::held_widenings` (the one classifier). Anything it
//!   widens beyond what a person approved on this Mac, or a set that cannot
//!   be read, refuses the start, naming each widening.
//! - [`reloader`]: the server's [`ConfigReloader`], which takes outside
//!   changes in for a person at the app's window (the UI-class Reload
//!   route, after the confirm token when they widen): in one store
//!   transaction the `outside_edit` History entries, one `config.widened`
//!   note per widening and the approved set's next version.
//!
//! A project opened here with no approved set (a copy, a restore, a first
//! open on this Mac) is held until a person confirms it; a project the app
//! made itself (`company.yaml` created through the config writer) starts
//! from that create.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_api::{ConfigHoldDto, ConfigReloadedDto, UntrustedTextDto};
use am_config::ConfigSnapshot;
use am_domain::widening::{Widening, fingerprint};
use am_domain::{Actor, ConfigHistory, HistoryKind, NewIntent};
use am_server::{ConfigReloader, ReloadPreview, ReloadRefusal, ReloadRefusalKind};
use am_store::{ApprovedGrantSet, GrantApproval, GrantReason, Store, StoreConfigHistory};

use crate::runtime::Places;

/// What every hold refusal asks of the person.
pub const HOLD_FIX: &str = "Review it in the app (Reload) before anything runs";

/// The approved set, or why it cannot be trusted.
fn approved_of(store: &Store) -> Result<Option<ApprovedGrantSet>, String> {
    store
        .reader()
        .and_then(|r| r.approved_grant_set())
        .map_err(|e| e.to_string())
}

/// The words of a hold: why, each widening's sentence, the fix and
/// `not_done`.
pub fn hold_words(first_load: bool, widenings: &[Widening], not_done: &str) -> String {
    let why = if first_load {
        "this project has not been confirmed on this Mac yet, and its config grants"
    } else {
        "the project's config on disk grants more than a person approved on this Mac"
    };
    let list: Vec<String> = widenings
        .iter()
        .map(|w| format!("- {}", w.sentence))
        .collect();
    let mut words = format!("{why}:\n{}\n{HOLD_FIX}", list.join("\n"));
    if !not_done.is_empty() {
        words.push_str(&format!(". {not_done}"));
    }
    words
}

/// Story 4.18a: refuses a start on `snapshot` (the project at `root`, as
/// the start is about to use it) while it widens anything beyond the
/// store's approved grant set, or while that set cannot be read (fail
/// closed); `not_done` ends the words.
pub fn check(
    store: &Store,
    root: &Path,
    snapshot: &ConfigSnapshot,
    not_done: &str,
) -> Result<(), String> {
    check_approved(approved_of(store), root, snapshot, not_done)
}

/// [`check`] reading the approved set through `reader` (a read connection
/// of the project's store, as the server's pin check keeps one).
pub(crate) fn check_reader(
    reader: &am_store::Reader,
    root: &Path,
    snapshot: &ConfigSnapshot,
    not_done: &str,
) -> Result<(), String> {
    let approved = reader.approved_grant_set().map_err(|e| e.to_string());
    check_approved(approved, root, snapshot, not_done)
}

fn check_approved(
    approved: Result<Option<ApprovedGrantSet>, String>,
    root: &Path,
    snapshot: &ConfigSnapshot,
    not_done: &str,
) -> Result<(), String> {
    let approved = approved.map_err(|e| {
        format!(
            "the record of what a person approved for this project cannot be trusted ({e}), so nothing it approves is used. {HOLD_FIX}. {not_done}"
        )
    })?;
    let found = am_config::held_widenings(root, approved.as_ref().map(|s| &s.files), snapshot);
    if found.is_empty() {
        return Ok(());
    }
    Err(hold_words(approved.is_none(), &found, not_done))
}

/// The server's config reloader over the project at `root` (its id
/// `project_id`) and its store.
pub fn reloader(
    places: &Places,
    root: &Path,
    store: Arc<Store>,
    project_id: &(impl std::fmt::Display + ?Sized),
) -> Arc<dyn ConfigReloader> {
    // The files are read exactly as on disk (default load options), as the
    // approved set is: the places add only existence warnings.
    let _ = places;
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    Arc::new(Reloader {
        root,
        store,
        project_id: project_id.to_string(),
    })
}

struct Reloader {
    root: PathBuf,
    store: Arc<Store>,
    project_id: String,
}

fn refuse(kind: ReloadRefusalKind, words: impl Into<String>) -> ReloadRefusal {
    ReloadRefusal {
        kind,
        words: words.into(),
    }
}

fn failed(what: impl std::fmt::Display) -> ReloadRefusal {
    refuse(
        ReloadRefusalKind::Failed,
        format!("The Reload could not be done: {what}. Nothing was written."),
    )
}

/// What one look at the files found.
struct Looked {
    files: BTreeMap<String, Vec<u8>>,
    /// `Ok(None)`: no approved set; `Err`: a set that cannot be trusted.
    approved: Result<Option<ApprovedGrantSet>, String>,
    /// The files no Reload has taken in since the app last wrote them.
    outside: Vec<String>,
    /// `Ok`: the project loaded from the files; `Err`: why not.
    snapshot: Result<ConfigSnapshot, String>,
}

impl Looked {
    fn approved_files(&self) -> Option<&BTreeMap<String, Vec<u8>>> {
        match &self.approved {
            Ok(Some(s)) => Some(&s.files),
            _ => None,
        }
    }
}

impl Reloader {
    fn history(&self) -> Result<StoreConfigHistory, ReloadRefusal> {
        StoreConfigHistory::new(&self.store).map_err(failed)
    }

    fn look(&self) -> Result<Looked, ReloadRefusal> {
        let files = am_config::grant_files(&self.root);
        let approved = approved_of(&self.store);
        let history = self.history()?;
        let outside = am_config::outside_changes(&self.root, &history).map_err(failed)?;
        let snapshot = match am_config::snapshot_of_files(&self.root, files.clone()) {
            Ok(loaded) => match loaded.snapshot {
                Some(s) => Ok(s),
                None => {
                    let errors: Vec<String> = loaded
                        .findings
                        .iter()
                        .filter(|f| f.severity == am_config::Severity::Error)
                        .map(|f| f.to_string())
                        .collect();
                    Err(errors.join("\n"))
                }
            },
            Err(e) => Err(e.to_string()),
        };
        Ok(Looked {
            files,
            approved,
            outside,
            snapshot,
        })
    }

    fn widenings_of(&self, looked: &Looked) -> Vec<Widening> {
        match &looked.snapshot {
            Ok(snap) => am_config::held_widenings(&self.root, looked.approved_files(), snap),
            Err(_) => Vec::new(),
        }
    }

    /// Every check of a Reload; its preview.
    fn preview(&self, looked: &Looked) -> Result<ReloadPreview, ReloadRefusal> {
        let files_hash = am_store::hash_files(&looked.files);
        if let Ok(Some(set)) = &looked.approved
            && set.hash == files_hash
            && looked.outside.is_empty()
        {
            return Err(refuse(
                ReloadRefusalKind::NothingPending,
                "Nothing to reload: the config files on disk are what a person approved on this Mac, and no change made outside the app waits. Nothing was written.",
            ));
        }
        let on_disk = am_config::read_company(&self.root)
            .ok()
            .and_then(|c| c.project_id)
            .map(|id| id.to_string());
        if on_disk.as_deref() != Some(self.project_id.as_str()) {
            return Err(refuse(
                ReloadRefusalKind::IdentityChange,
                format!(
                    "Refused: company.yaml's project_id on disk ({}) is not this project's ({}); it ties the folder to its runtime folder, so Reload never takes it in. Nothing was written.",
                    on_disk.as_deref().unwrap_or("none"),
                    self.project_id
                ),
            ));
        }
        if let Err(errors) = &looked.snapshot {
            return Err(refuse(
                ReloadRefusalKind::Invalid,
                format!(
                    "Refused: the config on disk has errors, so nothing was taken in:\n{errors}"
                ),
            ));
        }
        let base: BTreeMap<String, Vec<u8>> = looked.approved_files().cloned().unwrap_or_default();
        let changes = am_config::file_changes(&base, &looked.files);
        if changes.iter().any(|c| c.secret) {
            let named: Vec<&str> = changes
                .iter()
                .filter(|c| c.secret)
                .map(|c| c.file.as_str())
                .collect();
            return Err(refuse(
                ReloadRefusalKind::Invalid,
                format!(
                    "Refused: {} holds a secret-looking value; keys live in the Keychain, so remove it by hand (reference an Account instead). Nothing was written.",
                    named.join(", ")
                ),
            ));
        }
        let diff: Vec<String> = changes.iter().map(|c| c.diff.clone()).collect();
        let widenings = self.widenings_of(looked);
        let first = matches!(looked.approved, Ok(None));
        let words = if widenings.is_empty() {
            "Taking these changes in widens nothing a person approved on this Mac.".to_string()
        } else if first {
            format!(
                "This project has not been confirmed on this Mac yet. Confirming approves everything its config grants ({} item(s)); read each before you confirm.",
                widenings.len()
            )
        } else {
            format!(
                "Taking these changes in widens access in {} way(s); read each before you confirm.",
                widenings.len()
            )
        };
        Ok(ReloadPreview {
            diff: diff.join("\n"),
            words,
            widenings,
            files_hash,
        })
    }

    /// The `outside_edit` History entries of the files changed outside the
    /// app since its last write of each.
    fn outside_edits(
        &self,
        history: &dyn ConfigHistory,
        looked: &Looked,
    ) -> Result<Vec<NewIntent>, ReloadRefusal> {
        let mut out = Vec::new();
        for file in &looked.outside {
            let entries = history.entries(Some(file.clone())).map_err(failed)?;
            let before = entries.last().map(|e| e.after.clone()).unwrap_or_default();
            let after = looked.files.get(file).cloned().unwrap_or_default();
            if before == after {
                continue;
            }
            let diff = am_config::file_changes(
                &BTreeMap::from([(file.clone(), before.clone())]),
                &BTreeMap::from([(file.clone(), after.clone())]),
            )
            .into_iter()
            .map(|c| c.diff)
            .collect::<Vec<_>>()
            .join("\n");
            out.push(NewIntent {
                file: file.clone(),
                kind: HistoryKind::OutsideEdit,
                ref_entry: None,
                before_sha256: am_config::sha256_hex(&before),
                after_sha256: am_config::sha256_hex(&after),
                before,
                after,
                diff,
                audit: Vec::new(),
                // An outside edit: the approval itself writes the new set.
                tracked_before_sha256: None,
            });
        }
        Ok(out)
    }
}

impl ConfigReloader for Reloader {
    fn check(&self) -> Result<ReloadPreview, ReloadRefusal> {
        let looked = self.look()?;
        self.preview(&looked)
    }

    fn reload(
        &self,
        by: Actor,
        files_hash: &str,
        shown: &[Widening],
    ) -> Result<ConfigReloadedDto, ReloadRefusal> {
        let looked = self.look()?;
        let preview = self.preview(&looked)?;
        if preview.files_hash != files_hash || fingerprint(&preview.widenings) != fingerprint(shown)
        {
            return Err(refuse(
                ReloadRefusalKind::Changed,
                "The config files changed while the Reload was being written, so nothing was taken in. Nothing was written.",
            ));
        }
        let history = self.history()?;
        let outside_edits = self.outside_edits(&history, &looked)?;
        let reason = match &looked.approved {
            Ok(None) => GrantReason::FirstLoad,
            _ => GrantReason::Reload,
        };
        let changed: Vec<String> = outside_edits.iter().map(|i| i.file.clone()).collect();
        let version = self
            .store
            .writer()
            .approve_grant_set(
                by,
                GrantApproval {
                    reason,
                    files: looked.files.clone(),
                    outside_edits,
                    widened: preview
                        .widenings
                        .iter()
                        .map(am_config::widened_note)
                        .collect(),
                },
            )
            .map_err(failed)?;
        let reader = self.store.reader().map_err(failed)?;
        let mut history_ids = Vec::new();
        for file in changed {
            if let Some(e) = reader.latest_config_entry(&file).map_err(failed)?
                && e.kind == HistoryKind::OutsideEdit
            {
                history_ids.push(e.id);
            }
        }
        Ok(ConfigReloadedDto {
            version,
            reason: reason.as_str().to_string(),
            history_ids,
        })
    }

    fn hold(&self) -> Result<ConfigHoldDto, String> {
        let looked = self.look().map_err(|r| r.words)?;
        let first_load = matches!(looked.approved, Ok(None));
        let base: BTreeMap<String, Vec<u8>> = looked.approved_files().cloned().unwrap_or_default();
        let changed_files: Vec<String> = am_config::file_changes(&base, &looked.files)
            .into_iter()
            .map(|c| c.file)
            .collect();
        // Review round 2 of PR 213 (L5): a waiting migration, and an outside
        // change waiting for Reload, refuse every start, so the hold says
        // held for them too.
        let migrations: Vec<String> = am_config::migration_offers(&self.root)
            .unwrap_or_default()
            .iter()
            .map(|o| format!("{} from schema_version {} to {}", o.file, o.from, o.to))
            .collect();
        let outside_words = (!looked.outside.is_empty()).then(|| {
            format!(
                "{} changed on disk outside the app since the app last wrote it, and nothing runs on that change until a person takes it in with Reload.",
                looked.outside.join(", ")
            )
        });
        let (held, widenings, words) = match (&looked.approved, &looked.snapshot) {
            (Err(e), _) => (
                true,
                Vec::new(),
                format!(
                    "the record of what a person approved for this project cannot be trusted ({e}), so nothing it approves is used. {HOLD_FIX}."
                ),
            ),
            _ if !migrations.is_empty() => (
                true,
                Vec::new(),
                format!(
                    "The project waits for a config migration ({}), and nothing runs on config a person has not accepted. `agentic validate` names each file and its fix.",
                    migrations.join(", ")
                ),
            ),
            // Review round 1 of PR 213: nothing starts on a config with
            // errors, so the hold says held, naming them.
            (_, Err(errors)) => (
                true,
                Vec::new(),
                format!(
                    "The project's config has errors, so nothing runs until they are fixed:\n{errors}"
                ),
            ),
            (Ok(_), Ok(_)) => {
                let found = self.widenings_of(&looked);
                match (found.is_empty(), outside_words) {
                    (true, None) => (
                        false,
                        Vec::new(),
                        "Nothing is held: the config on disk grants nothing beyond what a person approved on this Mac.".to_string(),
                    ),
                    (true, Some(outside)) => (true, Vec::new(), outside),
                    (false, outside) => {
                        let mut words = hold_words(first_load, &found, "");
                        if let Some(outside) = outside {
                            words.push('\n');
                            words.push_str(&outside);
                        }
                        (true, found, words)
                    }
                }
            }
        };
        Ok(ConfigHoldDto {
            held,
            first_load,
            widenings: widenings
                .iter()
                .enumerate()
                .map(|(i, w)| UntrustedTextDto {
                    text: w.sentence.clone(),
                    label: format!("config:hold:widening-{i}"),
                    untrusted: true,
                })
                .collect(),
            changed_files,
            words,
        })
    }
}

/// Story 4.18a (owner question 2): opens the project the app just made at
/// `root` (`what` names it in the words) once and records its files as
/// version 1 of its approved grant set ([`created_baseline`]).
pub(crate) fn baseline_created(
    places: &Places,
    identity: &dyn am_domain::ProjectIdentity,
    root: &Path,
    what: &str,
) -> Result<(), String> {
    let req = crate::runtime::OpenRequest {
        root: root.to_path_buf(),
        confirm_move: false,
        take_over: false,
    };
    let opened = crate::runtime::open_project(places, identity, &req, &mut crate::run::NoQuestion)
        .map_err(|e| format!("cannot open the {what} {}: {e}", root.display()))?;
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    created_baseline(&opened.store, &root).map_err(|e| {
        format!("cannot record the {what}'s files as made: {e}. Nothing was run or sent.")
    })?;
    drop(opened);
    Ok(())
}

/// Story 4.18a (owner question 2): the app's own create of a scratch copy
/// (`agentic golden-local` from the template, `agentic smoke-local` from
/// its fixture, each named by the owner at the terminal): version 1 of its
/// approved grant set, reason `create`, the files as the copy and its edits
/// left them, before anything runs.
pub(crate) fn created_baseline(store: &Store, root: &Path) -> Result<u32, String> {
    store
        .writer()
        .approve_grant_set(
            crate::runtime::owner(),
            GrantApproval {
                reason: GrantReason::Create,
                files: am_config::grant_files(root),
                outside_edits: Vec::new(),
                widened: Vec::new(),
            },
        )
        .map_err(|e| e.to_string())
}
