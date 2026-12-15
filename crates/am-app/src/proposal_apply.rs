//! The Proposal applier `agentic serve` hands the server (epic 4 story 34,
//! '4.33b'; AD-10, AD-15, AD-16, AD-28; owner, 2026-12-15).
//!
//! A person's apply of an `ordinary` Proposal goes through the project's
//! one config writer as a single `edit` History entry by that person, its
//! intent bound to the Proposal (the store records the application with
//! the commit and resolves the item `apply`). Before anything is written:
//!
//! - single-file only (two or more files: "Start my own edit from this");
//! - the approved shape: an existing config file am-config owns, not an
//!   Accounts file, not the project's identity (`project_id`);
//! - no outside change waiting for Reload (the Reload words);
//! - nothing changed since the Proposal's snapshot: no History entry of
//!   the file at or after it (its run's start, or a re-proposal's
//!   creation), and, for a file with no History, the project's snapshot
//!   now is the Proposal's (fail closed); refused with the re-propose
//!   offer;
//! - the writer's own checks (the edit applies, adds no error, holds no
//!   secret-looking value).
//!
//! Undo writes the applied entry's before-bytes back as one `undo` entry,
//! refused once the file no longer holds what the apply wrote. Only the
//! server's UI-class handlers call this (the confirm token is theirs).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_api::{ProposalAppliedDto, ProposalUndoneDto};
use am_config::{ConfigEdit, ConfigWriter, EditOp, WriteError, sha256_hex};
use am_domain::proposal::{PatchOp, ProposalArgs, ProposalClass, SourceRef};
use am_domain::{Actor, ConfigHistory};
use am_server::{ApplyPreview, ApplyRefusal, ApplyRefusalKind, ProposalApplier};
use am_store::{ProposalApplication, ProposalRow, Reader, Store, StoreConfigHistory};

use crate::runtime::Places;

/// The project's config snapshot hash now, or why it cannot be used.
pub type Snapshot = Arc<dyn Fn() -> Result<String, String> + Send + Sync>;

/// What every refusal adds.
const KEPT: &str = "Nothing was written, and the item stays as it was";

/// The applier over the project at `root` and its store, its snapshot
/// read as the server's pin check reads it.
pub fn applier(places: &Places, root: &Path, store: &Store) -> Arc<dyn ProposalApplier> {
    let pin = crate::serving::pin_check(places, root, store);
    applier_with(root, store, Arc::new(move || pin.current_snapshot()))
}

/// [`applier`] with the snapshot read by `snapshot` (tests give a fake).
pub fn applier_with(root: &Path, store: &Store, snapshot: Snapshot) -> Arc<dyn ProposalApplier> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let history: Result<Arc<dyn ConfigHistory>, String> = StoreConfigHistory::new(store)
        .map(|h| Arc::new(h) as Arc<dyn ConfigHistory>)
        .map_err(|e| e.to_string());
    let writer = match &history {
        Ok(h) => ConfigWriter::open(&root, h.clone()).map_err(|e| e.to_string()),
        Err(e) => Err(e.clone()),
    };
    Arc::new(Applier {
        root,
        store: store.handle(),
        history,
        writer,
        snapshot,
    })
}

struct Applier {
    root: PathBuf,
    store: Store,
    history: Result<Arc<dyn ConfigHistory>, String>,
    writer: Result<ConfigWriter, String>,
    snapshot: Snapshot,
}

fn refuse(kind: ApplyRefusalKind, words: impl Into<String>) -> ApplyRefusal {
    ApplyRefusal {
        kind,
        words: words.into(),
    }
}

fn failed(what: impl std::fmt::Display) -> ApplyRefusal {
    refuse(
        ApplyRefusalKind::Failed,
        format!("The Proposal could not be applied: {what}. {KEPT}."),
    )
}

/// A checked apply: the Proposal, the edit and the bytes it was built on.
struct Prepared {
    proposal: ProposalRow,
    edit: ConfigEdit,
    before_sha256: String,
}

impl Applier {
    fn reader(&self) -> Result<Reader, ApplyRefusal> {
        self.store.reader().map_err(failed)
    }

    fn history(&self) -> Result<&dyn ConfigHistory, ApplyRefusal> {
        self.history
            .as_ref()
            .map(|h| h.as_ref())
            .map_err(|e| failed(format!("the project's History cannot be read: {e}")))
    }

    fn writer(&self) -> Result<&ConfigWriter, ApplyRefusal> {
        self.writer
            .as_ref()
            .map_err(|e| failed(format!("the config writer cannot be opened: {e}")))
    }

    fn card(&self, reader: &Reader, item_id: &str) -> Result<ProposalRow, ApplyRefusal> {
        reader.proposal_card(item_id).map_err(failed)
    }

    /// No outside change waits for Reload (the Reload words).
    fn no_outside_change(&self) -> Result<(), ApplyRefusal> {
        crate::run::no_outside_change_in(&self.root, self.history()?, KEPT)
            .map_err(|words| refuse(ApplyRefusalKind::OutsideChange, format!("{words}.")))
    }

    /// Every check of an apply, writing nothing.
    fn prepare(&self, item_id: &str) -> Result<Prepared, ApplyRefusal> {
        let reader = self.reader()?;
        let p = self.card(&reader, item_id)?;
        if p.class == ProposalClass::TaintedOrigin {
            return Err(refuse(
                ApplyRefusalKind::EditRefused,
                format!(
                    "This Proposal was made by a step that read untrusted content, so it is never applied (AD-10). {KEPT}."
                ),
            ));
        }
        let args = ProposalArgs {
            patches: p.patches.edit_ops().to_vec(),
            summary: p.summary.text.clone(),
            sources: p
                .sources
                .iter()
                .map(|s| SourceRef {
                    kind: s.kind,
                    id: s.id.clone(),
                })
                .collect(),
            estimate_micro: p.estimate_micro,
        };
        if let Err(why) = args.check() {
            return Err(refuse(
                ApplyRefusalKind::EditRefused,
                format!("This Proposal is outside the shape a Proposal may take: {why}. {KEPT}."),
            ));
        }
        if p.patches.file_count() != 1 || p.patches.len() != 1 {
            return Err(refuse(
                ApplyRefusalKind::MultiFile,
                format!(
                    "This Proposal changes {} files, and only a single-file Proposal is applied (owner, 2026-12-15). {KEPT}. Choose \"Start my own edit from this\" to make the change yourself.",
                    p.patches.file_count()
                ),
            ));
        }
        let patch = &p.patches.edit_ops()[0];
        let mut ops = Vec::with_capacity(patch.ops.len());
        for op in &patch.ops {
            ops.push(match op {
                PatchOp::Set { path, value_json } => EditOp::Set {
                    path: path.clone(),
                    value: serde_json::from_str(value_json).map_err(|e| {
                        refuse(
                            ApplyRefusalKind::EditRefused,
                            format!("A value of this Proposal cannot be read: {e}. {KEPT}."),
                        )
                    })?,
                },
                PatchOp::Remove { path } => EditOp::Remove { path: path.clone() },
            });
        }
        let edit = ConfigEdit {
            file: patch.file.clone(),
            ops,
            body: None,
        };
        let writer = self.writer()?;
        writer.check_proposal_target(&edit).map_err(|e| {
            refuse(
                ApplyRefusalKind::Target,
                format!("A Proposal does not change this file: {e}. {KEPT}."),
            )
        })?;
        self.no_outside_change()?;
        self.not_changed_since(&reader, &p, &edit.file)?;
        let before = std::fs::read(self.root.join(&edit.file))
            .map_err(|e| failed(format!("{} cannot be read: {e}", edit.file)))?;
        Ok(Prepared {
            before_sha256: sha256_hex(&before),
            proposal: p,
            edit,
        })
    }

    /// AD-16: the file is as it was when the Proposal was made. A History
    /// entry of the file at or after the Proposal's snapshot (its run's
    /// start; a re-proposal's own creation) refuses; a file with no
    /// History needs the project's snapshot now to be the Proposal's.
    fn not_changed_since(
        &self,
        reader: &Reader,
        p: &ProposalRow,
        file: &str,
    ) -> Result<(), ApplyRefusal> {
        let since = match &p.predecessor_id {
            Some(_) => p.created_at.clone(),
            None => match reader.run(&p.run_id).map_err(failed)? {
                Some(run) => run.created_at,
                None => return Err(failed("its run is gone")),
            },
        };
        let changed = || {
            refuse(
                ApplyRefusalKind::ChangedSince,
                format!(
                    "{file} changed since this Proposal was made, so it is not applied on a config it was not made from (AD-16). {KEPT}. Re-propose it to pin it to the config as it is now."
                ),
            )
        };
        let entries = reader.config_history(Some(file)).map_err(failed)?;
        if entries.iter().any(|e| e.at.as_str() >= since.as_str()) {
            return Err(changed());
        }
        if entries.is_empty() {
            match (self.snapshot)() {
                Ok(now) if now == p.snapshot_hash => {}
                Ok(_) => return Err(changed()),
                Err(why) => {
                    return Err(refuse(
                        ApplyRefusalKind::OutsideChange,
                        format!(
                            "The project's config cannot be checked against this Proposal's: {why}."
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// The application of item `item_id`'s Proposal, undoable now.
    fn undoable(&self, item_id: &str) -> Result<(ProposalRow, ProposalApplication), ApplyRefusal> {
        let reader = self.reader()?;
        let p = self.card(&reader, item_id)?;
        let Some(app) = reader.proposal_application(&p.id).map_err(failed)? else {
            return Err(refuse(
                ApplyRefusalKind::NotApplied,
                format!("This Proposal was never applied, so there is nothing to undo. {KEPT}."),
            ));
        };
        if app.undone_by.is_some() {
            return Err(refuse(
                ApplyRefusalKind::Undone,
                format!("This Proposal's apply was undone already. {KEPT}."),
            ));
        }
        Ok((p, app))
    }
}

/// A writer refusal of an apply or an Undo, in its kind.
fn written_refusal(e: WriteError, undo: bool) -> ApplyRefusal {
    let words = format!("{e}. {KEPT}.");
    match e {
        WriteError::ChangedOnDisk { .. } => refuse(
            ApplyRefusalKind::OutsideChange,
            format!(
                "{words} The file changed on disk outside the app while you confirmed; Reload takes the change in, then re-propose."
            ),
        ),
        WriteError::ChangedSince { .. } if undo => refuse(ApplyRefusalKind::UndoChanged, words),
        WriteError::ChangedSince { .. } => refuse(ApplyRefusalKind::ChangedSince, words),
        WriteError::BadPath { .. } | WriteError::NotOwner { .. } => {
            refuse(ApplyRefusalKind::Target, words)
        }
        WriteError::Interrupted(_) | WriteError::Io { .. } => refuse(
            ApplyRefusalKind::Failed,
            format!(
                "{e}. Read the file's History: the change may be pending until the next start reconciles it."
            ),
        ),
        _ => refuse(ApplyRefusalKind::EditRefused, words),
    }
}

impl ProposalApplier for Applier {
    fn check(&self, _by: Actor, item_id: &str) -> Result<ApplyPreview, ApplyRefusal> {
        let prepared = self.prepare(item_id)?;
        let file = prepared.edit.file.clone();
        let diff = self
            .writer()?
            .preview_edit(prepared.edit, &prepared.before_sha256)
            .map_err(|e| written_refusal(e, false))?;
        Ok(ApplyPreview {
            diff,
            words: format!(
                "Applying writes this change to {file} as one History entry by you, and Undo puts the file back. Every Proposal counts as widening privileges until story 4.17 classifies it, so you confirm it a second time (AD-15, AD-16)."
            ),
        })
    }

    fn apply(&self, by: Actor, item_id: &str) -> Result<ProposalAppliedDto, ApplyRefusal> {
        let prepared = self.prepare(item_id)?;
        let entry = self
            .writer()?
            .apply_proposal(
                by,
                prepared.edit,
                &prepared.before_sha256,
                &prepared.proposal.id,
            )
            .map_err(|e| written_refusal(e, false))?;
        Ok(ProposalAppliedDto {
            item_id: prepared.proposal.item_id,
            proposal_id: prepared.proposal.id,
            history_id: entry.id,
        })
    }

    fn check_undo(&self, _by: Actor, item_id: &str) -> Result<ApplyPreview, ApplyRefusal> {
        let (_, app) = self.undoable(item_id)?;
        self.no_outside_change()?;
        let entry = self
            .history()?
            .entry(app.history_id.clone())
            .map_err(failed)?
            .ok_or_else(|| failed("its History entry is gone"))?;
        let current = std::fs::read(self.root.join(&entry.file))
            .map_err(|e| failed(format!("{} cannot be read: {e}", entry.file)))?;
        if sha256_hex(&current) != entry.after_sha256 {
            return Err(refuse(
                ApplyRefusalKind::UndoChanged,
                format!(
                    "{} changed since this Proposal was applied, so Undo would throw that change away. {KEPT}.",
                    entry.file
                ),
            ));
        }
        Ok(ApplyPreview {
            diff: entry.diff,
            words: format!(
                "Undo writes {} back as it was before this change, as one new History entry by you; the change it undoes is shown.",
                entry.file
            ),
        })
    }

    fn undo(&self, by: Actor, item_id: &str) -> Result<ProposalUndoneDto, ApplyRefusal> {
        let (p, app) = self.undoable(item_id)?;
        self.no_outside_change()?;
        let entry = self
            .writer()?
            .undo(by, &app.history_id)
            .map_err(|e| written_refusal(e, true))?;
        Ok(ProposalUndoneDto {
            item_id: p.item_id,
            proposal_id: p.id,
            history_id: entry.id,
            undone_entry_id: app.history_id,
        })
    }
}
