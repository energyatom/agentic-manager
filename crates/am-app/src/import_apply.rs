//! Story 4.11b (AD-15, AD-16, AD-38): am-app's import applier, behind the
//! UI-class route `POST /api/v1/imports/{id}/apply` (am-server's
//! `ImportApplier`). Nothing else calls its write.
//!
//! Every check and every apply reads the import Proposal again (its hashes
//! checked by the store) and recomputes the plan with
//! `am_config::department::plan_import` from those stored bytes, never from
//! the source the CLI read. An apply goes ahead only when that plan's
//! fingerprint is the one the person was shown, and then, in order:
//!
//! 1. each seed file's target in the runtime folder's `knowledge/` is
//!    checked (absent, or holding the same bytes); another file there
//!    refuses the whole apply before anything is written;
//! 2. every `active` schedule and event trigger of a workflow the import
//!    brings is paused
//!    (`paused:owner`, as the person), so an imported schedule never fires
//!    before a person resumes it; and (story 4.38) so is every active one
//!    of a workflow outside the import that runs what it brings (the
//!    plan's `outside_paused`, named in the words and the diff), and
//!    (story 12.27) of a Source outside it whose owner seat or table it
//!    brings (in the same list);
//! 3. the config writer writes every file as one checked batch, as the
//!    person, with the consent that taking the confirm token gave;
//! 4. each seed file is copied into `knowledge/<folder>/<file>` (never the
//!    project folder), read back and its sha256 checked;
//! 5. the application is recorded in the store, as the person.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_api::{ImportAppliedDto, ImportProposalDto, UntrustedTextDto};
use am_config::ConfigWriter;
use am_config::department::{ImportPlan, plan_import};
use am_domain::Actor;
use am_domain::widening::WideningConsent;
use am_server::{ImportApplier, ImportApplyRefusal, ImportPreview, ImportRefusalKind};
use am_store::{ImportProposal, Store, StoreConfigHistory};

const SEED_PREFIX: &str = "runtime-seed/knowledge/";

/// The applier of the project at `root`, writing through its own config
/// writer over the project's History, copying seed files into `knowledge`
/// (the runtime folder's `knowledge/`). `recent_roots`: the other projects
/// this Mac has opened (DR-058).
pub fn applier(
    root: &Path,
    store: &Store,
    knowledge: PathBuf,
    recent_roots: Vec<PathBuf>,
) -> Arc<dyn ImportApplier> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let writer = StoreConfigHistory::new(store)
        .map_err(|e| e.to_string())
        .and_then(|h| ConfigWriter::open(&root, Arc::new(h)).map_err(|e| e.to_string()))
        .map(|writer| writer.with_recent_roots(recent_roots));
    Arc::new(Applier {
        root,
        store: store.handle(),
        writer,
        knowledge,
    })
}

struct Applier {
    root: PathBuf,
    store: Store,
    writer: Result<ConfigWriter, String>,
    knowledge: PathBuf,
}

pub(crate) fn refuse(kind: ImportRefusalKind, words: impl Into<String>) -> ImportApplyRefusal {
    ImportApplyRefusal {
        kind,
        words: words.into(),
    }
}

/// The import Proposal `id`, its hashes checked, and not applied yet.
pub(crate) fn stored(store: &Store, id: &str) -> Result<ImportProposal, ImportApplyRefusal> {
    let reader = store
        .reader()
        .map_err(|e| refuse(ImportRefusalKind::Failed, e.to_string()))?;
    let record = match reader.import_proposal(id) {
        Ok(Some(r)) => r,
        Ok(None) => {
            return Err(refuse(
                ImportRefusalKind::NotFound,
                format!("There is no import Proposal {id}. Nothing was written."),
            ));
        }
        Err(e) => {
            return Err(refuse(
                ImportRefusalKind::Unreadable,
                format!("{e}. Nothing was written."),
            ));
        }
    };
    if record.applied.is_some() {
        return Err(refuse(
            ImportRefusalKind::Applied,
            format!("The import Proposal {id} was applied already. Nothing was written."),
        ));
    }
    Ok(record)
}

/// Why an import has no plan: `why`, in words.
pub(crate) fn unplanned(why: impl std::fmt::Display) -> ImportApplyRefusal {
    refuse(
        ImportRefusalKind::Invalid,
        format!("The import cannot be planned against the project as it is now: {why}"),
    )
}

fn sha(bytes: &[u8]) -> String {
    am_config::sha256_hex(bytes)
}

/// One seed file to copy: its import path, its target and its bytes.
struct Seed {
    path: String,
    target: PathBuf,
    bytes: Vec<u8>,
}

impl Applier {
    /// The import Proposal `id`, not applied, and its plan recomputed from
    /// its stored bytes; refused when it cannot be applied as it is.
    fn planned(&self, id: &str) -> Result<(ImportProposal, ImportPlan), ImportApplyRefusal> {
        let record = stored(&self.store, id)?;
        let plan = plan_import(&self.root, &record.files).map_err(unplanned)?;
        if !plan.can_apply() {
            let errors: Vec<String> = plan.errors.iter().map(|f| format!("- {f}")).collect();
            return Err(refuse(
                ImportRefusalKind::Invalid,
                format!(
                    "The import cannot be applied as it is; nothing was written:\n{}",
                    errors.join("\n")
                ),
            ));
        }
        Ok((record, plan))
    }

    /// The seed files still to copy; refused when a target holds another
    /// file, or is not a plain file under a plain folder.
    fn seeds(
        &self,
        record: &ImportProposal,
        plan: &ImportPlan,
    ) -> Result<Vec<Seed>, ImportApplyRefusal> {
        let invalid = |words: String| refuse(ImportRefusalKind::Invalid, words);
        let mut out = Vec::new();
        for s in &plan.runtime_seed {
            let rel = s.path.strip_prefix(SEED_PREFIX).unwrap_or_default();
            let parts: Vec<&str> = rel.split('/').collect();
            let [dir, name] = parts.as_slice() else {
                return Err(invalid(format!("{} is not a seed file's path", s.path)));
            };
            let bytes = record
                .files
                .get(&s.path)
                .cloned()
                .ok_or_else(|| invalid(format!("{} is not in the import", s.path)))?;
            if sha(&bytes) != s.sha256 {
                return Err(invalid(format!("{} does not match its hash", s.path)));
            }
            for folder in [self.knowledge.clone(), self.knowledge.join(dir)] {
                if let Ok(m) = std::fs::symlink_metadata(&folder)
                    && (m.file_type().is_symlink() || !m.is_dir())
                {
                    return Err(invalid(format!(
                        "{} in this Mac's runtime folder is not a plain folder, so no seed file is copied there; nothing was written",
                        folder.display()
                    )));
                }
            }
            let target = self.knowledge.join(dir).join(name);
            match std::fs::symlink_metadata(&target) {
                Err(_) => out.push(Seed {
                    path: s.path.clone(),
                    target,
                    bytes,
                }),
                Ok(m) if m.is_file() && !m.file_type().is_symlink() => {
                    let now = std::fs::read(&target).map_err(|e| invalid(e.to_string()))?;
                    if now != bytes {
                        return Err(invalid(format!(
                            "this Mac's runtime folder already holds knowledge/{dir}/{name} with other bytes, and an import never replaces a seed file; nothing was written. Move that file away first"
                        )));
                    }
                }
                Ok(_) => {
                    return Err(invalid(format!(
                        "knowledge/{dir}/{name} in this Mac's runtime folder is not a plain file; nothing was written"
                    )));
                }
            }
        }
        Ok(out)
    }

    /// Pauses every `active` trigger of a workflow the import brings, as
    /// the person (`paused:owner`, resumed only by a person): its
    /// schedules and (round 1, M1) its event triggers, which a changed
    /// workflow body would otherwise run on the next matching event.
    /// Story 4.38: also every active trigger of a workflow outside the
    /// import that runs what it brings (`plan.outside_paused`), listed to
    /// the person before the confirm.
    ///
    /// Returns every trigger of those workflows that is `paused:owner`
    /// once it ran: those it paused and (round 2 of PR 220, L3) those
    /// already paused, such as by an earlier attempt that was refused.
    fn pause(&self, by: &Actor, plan: &ImportPlan) -> Result<Vec<String>, String> {
        let named = |dir: &str| -> Vec<&str> {
            plan.files
                .iter()
                .filter_map(|f| f.path.strip_prefix(dir)?.strip_suffix(".yaml"))
                .collect()
        };
        // Story 12.26: and every active schedule of a Source it brings.
        let sources: Vec<String> = named("sources/")
            .into_iter()
            .map(am_domain::source_workflow)
            .collect();
        let workflows: Vec<&str> = named("workflows/")
            .into_iter()
            .chain(sources.iter().map(String::as_str))
            .chain(plan.outside_paused.iter().map(|o| o.workflow.as_str()))
            .collect();
        let reader = self.store.reader().map_err(|e| e.to_string())?;
        let schedules = reader.schedules().map_err(|e| e.to_string())?;
        let events = reader.event_triggers().map_err(|e| e.to_string())?;
        let rows: Vec<(String, String, String)> = schedules
            .into_iter()
            .map(|r| (r.id, r.workflow, r.state))
            .chain(events.into_iter().map(|r| (r.id, r.workflow, r.state)))
            .collect();
        pause_listed(&self.store, by, rows, &workflows)
    }

    /// Copies `seed` (its target checked absent): the folders are plain
    /// folders before and after the file is created, the opened file is
    /// checked to be the one the path names before any byte is written,
    /// and the bytes are read back through the same handle.
    fn copy(&self, seed: &Seed) -> Result<(), String> {
        copy_new(
            &self.knowledge,
            &seed.target,
            &seed.bytes,
            0o666,
            0o777,
            &|| Ok(()),
        )
    }
}

/// Copies `bytes` to `target`, which lies in a folder directly under `top`
/// (the two are made plain when absent, with `dir_mode`; a file is created
/// with `file_mode`, never over another file): the folders are plain
/// folders before and after the file is created, the opened file is
/// checked to be the one the path names before any byte is written, and
/// the bytes are read back through the same handle. Story 4.19 shares it
/// for a sample's drop files, with owner-only modes.
pub(crate) fn copy_new(
    top: &Path,
    target: &Path,
    bytes: &[u8],
    file_mode: u32,
    dir_mode: u32,
    guard: &dyn Fn() -> Result<(), String>,
) -> Result<(), String> {
    use std::io::{Read, Seek};
    let dir = target.parent().unwrap_or(top).to_path_buf();
    for folder in [top, dir.as_path()] {
        if !plain_folder(folder)? {
            let mut made = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                made.mode(dir_mode);
            }
            #[cfg(not(unix))]
            let _ = dir_mode;
            made.create(folder)
                .map_err(|e| format!("cannot create {}: {e}", folder.display()))?;
        }
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(file_mode);
    }
    #[cfg(not(unix))]
    let _ = file_mode;
    let mut f = opts
        .open(target)
        .map_err(|e| format!("cannot create {}: {e}", target.display()))?;
    still_here(top, &f, &dir, target)?;
    guard()?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
    let mut back = Vec::new();
    f.rewind()
        .and_then(|()| f.read_to_end(&mut back).map(|_| ()))
        .map_err(|e| format!("cannot read {} back: {e}", target.display()))?;
    if sha(&back) != sha(bytes) {
        let emptied = f.set_len(0).is_ok();
        return Err(format!(
            "{} did not read back as written{}; it is kept, and an import never replaces a seed file, so move it away before applying again",
            target.display(),
            if emptied { ", so it was emptied" } else { "" }
        ));
    }
    still_here(top, &f, &dir, target)?;
    guard()
}

/// `folder` is a plain folder: no link, nothing else. `Ok(false)` when it
/// is absent. Shared with story 4.19's drop-file copy (`sample_seed`).
pub(crate) fn plain_folder(folder: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(folder) {
        Ok(m) if m.is_dir() && !m.file_type().is_symlink() => Ok(true),
        Ok(_) => Err(format!(
            "{} is not a plain folder (a link or something else), so no seed file is copied through it",
            folder.display()
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("cannot read {}: {e}", folder.display())),
    }
}

/// Round 1 (L1): the opened `file` is the plain file `target` names,
/// under `knowledge` and `dir`, both still plain folders. am-app uses no
/// `libc` item (as `logging.rs` notes), so there is no `openat`: a
/// same-user swap of a folder for a link between the checks and the open
/// is refused here, before any byte is written, not prevented; the file
/// created where the swap led stays there, empty (round 2, L-a).
pub(crate) fn still_here(
    knowledge: &Path,
    file: &std::fs::File,
    dir: &Path,
    target: &Path,
) -> Result<(), String> {
    for folder in [knowledge, dir] {
        if !plain_folder(folder)? {
            return Err(format!("{} is gone", folder.display()));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file
            .metadata()
            .map_err(|e| format!("cannot read {}: {e}", target.display()))?;
        let at = std::fs::symlink_metadata(target)
            .map_err(|e| format!("cannot read {}: {e}", target.display()))?;
        if !at.file_type().is_file() || at.dev() != opened.dev() || at.ino() != opened.ino() {
            return Err(format!(
                "{} is not the file the import created (a folder above it changed); nothing was written to it",
                target.display()
            ));
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (file, target);
        Err("copying seed files is not supported on this platform yet".into())
    }
}

/// Round 1 of PR 220: the workflows of `now` that are not in `shown` (the
/// list the person confirmed), in `now`'s order. Story 12.27: a Source is
/// named as one, by its own id.
fn grown(
    shown: &[am_config::department::OutsidePause],
    now: &[am_config::department::OutsidePause],
) -> Vec<String> {
    now.iter()
        .filter(|n| !shown.iter().any(|s| s.workflow == n.workflow))
        .map(|n| match am_domain::source_of_workflow(&n.workflow) {
            Some(id) => format!("the Source {id}"),
            None => n.workflow.clone(),
        })
        .collect()
}

/// Pauses, as `by`, every row of `rows` (id, workflow, state as read) of
/// one of `workflows` that was `active`, and returns every such row that
/// is `paused:owner` afterwards. Verify-only check of PR 220 (1): a row
/// read as `active` that left that state before its pause (the write's own
/// config sync can pause it) is read again; it is listed when it is
/// `paused:owner` by then, and any other state still refuses.
fn pause_listed(
    store: &Store,
    by: &Actor,
    rows: Vec<(String, String, String)>,
    workflows: &[&str],
) -> Result<Vec<String>, String> {
    let mut paused = Vec::new();
    for (id, workflow, state) in rows {
        if !workflows.contains(&workflow.as_str()) {
            continue;
        }
        if state == am_store::ACTIVE {
            if let Err(e) = am_engine::scheduler::pause_trigger(store, by.clone(), &id) {
                let now = store
                    .reader()
                    .and_then(|r| r.trigger(&id))
                    .map_err(|e| e.to_string())?
                    .map(|r| r.state);
                if now.as_deref() != Some(am_store::PAUSED_OWNER) {
                    return Err(e.to_string());
                }
            }
            paused.push(id);
        } else if state == am_store::PAUSED_OWNER {
            paused.push(id);
        }
    }
    Ok(paused)
}

/// Adds the ids of `more` not in `into` yet, in order.
fn merge(into: &mut Vec<String>, more: Vec<String>) {
    for id in more {
        if !into.contains(&id) {
            into.push(id);
        }
    }
}

/// The words a person reads before confirming.
fn words(plan: &ImportPlan) -> String {
    let mut w = format!(
        "Applying this import writes {} file(s) into the project exactly as imported and copies {} seed file(s) into this Mac's runtime folder; it removes nothing.",
        plan.writes.len(),
        plan.runtime_seed.len()
    );
    if !plan.widenings.is_empty() {
        w.push_str(&format!(
            " It widens what the project may do in {} way(s), each listed.",
            plan.widenings.len()
        ));
    }
    if plan.outside_instructions() {
        w.push_str(
            " It brings instructions written outside this project: read them before applying.",
        );
    }
    w.push_str(
        " Every active schedule and event trigger of a workflow or Source it brings is paused until you resume it, before anything is written: if the apply is then refused, they stay paused.",
    );
    // Verify-only check of PR 220 (2): the answer's list.
    w.push_str(
        " The answer lists every paused schedule and event trigger of the workflows and Sources named here, including any paused before this apply.",
    );
    // Story 4.38: the outside workflows, by their ids in this project (the
    // diff, marked untrusted, says why for each).
    let workflows = plan.outside_workflows();
    if !workflows.is_empty() {
        let ids: Vec<&str> = workflows.iter().map(|o| o.workflow.as_str()).collect();
        w.push_str(&format!(
            " The same goes for every active schedule and event trigger of {} workflow(s) outside the import that run what it brings: {}; the diff says why for each.",
            ids.len(),
            ids.join(", ")
        ));
    }
    // Story 12.27 (DR-564): the outside Sources, by their ids in this project.
    let sources = plan.outside_sources();
    if !sources.is_empty() {
        let ids: Vec<&str> = sources.iter().map(|(id, _)| *id).collect();
        w.push_str(&format!(
            " The same goes for the active schedule of {} Source(s) outside the import whose owner seat or table it brings: {}; the diff says why for each.",
            ids.len(),
            ids.join(", ")
        ));
    }
    // Story 4.40: the dashboards, by their ids in this project.
    if !plan.dashboards_shown.is_empty() {
        let ids: Vec<&str> = plan
            .dashboards_shown
            .iter()
            .map(|d| d.dashboard.as_str())
            .collect();
        w.push_str(&format!(
            " A dashboard has no schedule or trigger, so nothing is paused for the {} dashboard(s) it brings or that show a table it brings: {}; the diff says why for each.",
            ids.len(),
            ids.join(", ")
        ));
    }
    w
}

impl ImportApplier for Applier {
    fn list(&self) -> Result<Vec<ImportProposalDto>, String> {
        let all = self
            .store
            .reader()
            .and_then(|r| r.import_proposals_each())
            .map_err(|e| e.to_string())?;
        Ok(all
            .into_iter()
            .map(|(id, created_at, read)| match read {
                Ok(p) => ImportProposalDto {
                    source: UntrustedTextDto {
                        text: p.source,
                        label: format!("import:{}:source", p.id),
                        untrusted: true,
                    },
                    files: p.files.keys().cloned().collect(),
                    applied: p.applied.is_some(),
                    created_at: p.created_at,
                    id: p.id,
                    unreadable: None,
                },
                // Round 1: named by its id; nothing of it is listed.
                Err(e) => ImportProposalDto {
                    source: UntrustedTextDto {
                        text: String::new(),
                        label: format!("import:{id}:source"),
                        untrusted: true,
                    },
                    files: Vec::new(),
                    applied: false,
                    unreadable: Some(e.to_string()),
                    created_at,
                    id,
                },
            })
            .collect())
    }

    fn check(&self, id: &str) -> Result<ImportPreview, ImportApplyRefusal> {
        let (record, plan) = self.planned(id)?;
        self.seeds(&record, &plan)?;
        let mut diff = Vec::new();
        crate::department::print_plan(&mut diff, &plan);
        Ok(ImportPreview {
            diff: String::from_utf8_lossy(&diff).into_owned(),
            words: words(&plan),
            widenings: plan.widenings.clone(),
            fingerprint: plan.fingerprint(),
        })
    }

    fn apply(
        &self,
        by: Actor,
        id: &str,
        fingerprint: &str,
        consent: &WideningConsent,
    ) -> Result<ImportAppliedDto, ImportApplyRefusal> {
        if !matches!(by, Actor::Human { .. }) {
            return Err(refuse(
                ImportRefusalKind::Invalid,
                "Only a person applies an import. Nothing was written.",
            ));
        }
        let (record, plan) = self.planned(id)?;
        if plan.fingerprint() != fingerprint {
            return Err(refuse(
                ImportRefusalKind::Changed,
                "The project or the import changed since it was shown. Nothing was written.",
            ));
        }
        let seeds = self.seeds(&record, &plan)?;
        let writer = self.writer.as_ref().map_err(|e| {
            refuse(
                ImportRefusalKind::Failed,
                format!("{e}. Nothing was written."),
            )
        })?;
        let paused = self.pause(&by, &plan).map_err(|e| {
            refuse(
                ImportRefusalKind::Failed,
                format!("A schedule or event trigger could not be paused ({e}), so no file was written; the schedules and event triggers paused before it stay paused."),
            )
        })?;
        // Round 1 of PR 220: the reach again, right after the pause. A
        // workflow that came to reach the import since the person confirmed
        // was in no list they read, and its triggers were not paused.
        let (_, now) = self.planned(id).map_err(|r| ImportApplyRefusal {
            words: format!(
                "{} The schedules and event triggers this apply paused stay paused until you resume them.",
                r.words
            ),
            ..r
        })?;
        let new = grown(&plan.outside_paused, &now.outside_paused);
        if !new.is_empty() {
            return Err(refuse(
                ImportRefusalKind::Changed,
                format!(
                    "While the apply ran, {} came to run or use what the import brings, and it was not in the list you confirmed. Nothing was written. The schedules and event triggers this apply paused stay paused until you resume them; apply the import again to read the new list.",
                    new.join(", ")
                ),
            ));
        }
        // Round 2 of PR 220 (L1): no hook runs a pause inside the writer's
        // lock, so the window is narrowed instead: a second sweep right
        // before the write pauses a trigger added to a listed workflow
        // since the first, and a third right after it (below) pauses any
        // trigger of a workflow that reaches the import as written. What is
        // left is recorded in the plan.
        let mut paused = paused;
        let again = self.pause(&by, &now).map_err(|e| {
            refuse(
                ImportRefusalKind::Failed,
                format!("A schedule or event trigger could not be paused ({e}), so no file was written; the schedules and event triggers paused before it stay paused."),
            )
        })?;
        merge(&mut paused, again);
        let entries = if plan.writes.is_empty() {
            Vec::new()
        } else {
            writer
                .apply_import(by.clone(), &plan.writes, consent)
                .map_err(|e| {
                    let kind = match e {
                        am_config::WriteError::ChangedOnDisk { .. } => ImportRefusalKind::Changed,
                        am_config::WriteError::ImportStopped { .. } => ImportRefusalKind::Failed,
                        _ => ImportRefusalKind::Invalid,
                    };
                    refuse(kind, e.to_string())
                })?
        };
        // The third sweep: the reach as written (the re-plan reads the
        // project now; on its refusal, the list checked before the write).
        let written = self.planned(id).map(|(_, p)| p).unwrap_or(now);
        let last = self.pause(&by, &written).map_err(|e| {
            refuse(
                ImportRefusalKind::Failed,
                format!("The project's files were written, but a schedule or event trigger could not be paused after the write ({e}); the import is not marked applied. Check its workflows' and Sources' schedules and event triggers before resuming any."),
            )
        })?;
        merge(&mut paused, last);
        let mut copied = Vec::new();
        for seed in &seeds {
            self.copy(seed).map_err(|e| {
                refuse(
                    ImportRefusalKind::Failed,
                    format!(
                        "The project's files were written, but the seed file {} was not copied ({e}); the import is not marked applied, so applying it again copies what is missing, once any seed file left in the runtime folder by this attempt has been moved away (an import never replaces a seed file).",
                        seed.path
                    ),
                )
            })?;
            copied.push(seed.path.clone());
        }
        let history_ids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
        self.store
            .writer()
            .record_import_applied(by, id, history_ids.clone(), copied)
            .map_err(|e| {
                refuse(
                    ImportRefusalKind::Failed,
                    format!(
                        "The import was written, but its application could not be recorded: {e}"
                    ),
                )
            })?;
        Ok(ImportAppliedDto {
            id: id.to_string(),
            history_ids,
            seed_files: plan.runtime_seed.iter().map(|s| s.path.clone()).collect(),
            paused_schedules: paused,
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    //! Round 2 (L-b): the check between creating a seed file and writing
    //! to it, with the swap injected between the two (no timing).
    use super::still_here;

    fn created(knowledge: &std::path::Path) -> (std::path::PathBuf, std::fs::File) {
        let dir = knowledge.join("folder");
        std::fs::create_dir_all(&dir).unwrap();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(dir.join("seed.md"))
            .unwrap();
        (dir, file)
    }

    #[test]
    fn the_file_just_created_under_plain_folders_passes() {
        let tmp = tempfile::tempdir().unwrap();
        let knowledge = tmp.path().join("knowledge");
        let (dir, file) = created(&knowledge);
        still_here(&knowledge, &file, &dir, &dir.join("seed.md")).unwrap();
    }

    #[test]
    fn a_folder_swapped_for_a_link_after_the_create_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let knowledge = tmp.path().join("knowledge");
        let (dir, file) = created(&knowledge);
        // The swap: the folder moved away, a link to another folder holding
        // a file of the same name put in its place.
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("seed.md"), b"").unwrap();
        std::fs::rename(&dir, tmp.path().join("moved")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &dir).unwrap();
        let refused = still_here(&knowledge, &file, &dir, &dir.join("seed.md")).unwrap_err();
        assert!(refused.contains("not a plain folder"), "{refused}");
    }

    #[test]
    fn another_file_at_the_path_after_the_create_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let knowledge = tmp.path().join("knowledge");
        let (dir, file) = created(&knowledge);
        let target = dir.join("seed.md");
        std::fs::rename(&target, dir.join("moved.md")).unwrap();
        std::fs::write(&target, b"").unwrap();
        let refused = still_here(&knowledge, &file, &dir, &target).unwrap_err();
        assert!(
            refused.contains("not the file the import created"),
            "{refused}"
        );
    }
}

#[cfg(test)]
mod pause_tests {
    //! Verify-only check of PR 220 (1): a trigger read as `active` that
    //! leaves that state before the pause reaches it (the write's own
    //! config sync can pause it) is listed when it is `paused:owner` by
    //! then; any other state still refuses.
    use super::pause_listed;
    use am_domain::Actor;
    use am_store::{Store, WriteCommand};

    fn owner() -> Actor {
        Actor::Human {
            person: "owner".into(),
            hat: "Owner".into(),
        }
    }

    fn system() -> Actor {
        Actor::System {
            component: "scheduler".into(),
        }
    }

    /// A store with one active schedule of workflow `w`: (store, its id).
    fn active(dir: &tempfile::TempDir) -> (Store, String) {
        let store = Store::open(&dir.path().join("state.db")).unwrap();
        let id = am_store::new_id();
        let w = store.writer();
        w.exec(
            system(),
            WriteCommand::SyncTrigger {
                trigger_id: id.clone(),
                workflow: "w".into(),
                index: 0,
                cron: "0 9 * * 1".into(),
                tz: "UTC".into(),
                catch_up: "once".into(),
                next_fire: Some("2030-01-07T09:00:00.000Z".into()),
            },
        )
        .unwrap();
        w.exec(
            owner(),
            WriteCommand::ResumeTrigger {
                trigger_id: id.clone(),
                next_fire: "2030-01-07T09:00:00.000Z".into(),
            },
        )
        .unwrap();
        (store, id)
    }

    #[test]
    fn a_trigger_paused_by_the_owner_since_it_was_read_is_listed() {
        let dir = tempfile::tempdir().unwrap();
        let (store, id) = active(&dir);
        let read = vec![(id.clone(), "w".to_string(), am_store::ACTIVE.to_string())];
        am_engine::scheduler::pause_trigger(&store, owner(), &id).unwrap();
        let listed = pause_listed(&store, &owner(), read, &["w"]).unwrap();
        assert_eq!(listed, vec![id]);
    }

    #[test]
    fn a_trigger_moved_to_another_state_since_it_was_read_still_refuses() {
        let dir = tempfile::tempdir().unwrap();
        let (store, id) = active(&dir);
        let read = vec![(id.clone(), "w".to_string(), am_store::ACTIVE.to_string())];
        store
            .writer()
            .exec(
                system(),
                WriteCommand::PauseTrigger {
                    trigger_id: id.clone(),
                    reason: "invalid-config".into(),
                },
            )
            .unwrap();
        assert!(pause_listed(&store, &owner(), read, &["w"]).is_err());
    }
}

#[cfg(test)]
mod reach_tests {
    //! Round 1 of PR 220 (2): the reach is checked again right after the
    //! pause; a workflow outside the import that reaches it now but was not
    //! in the list the person confirmed refuses the apply.
    use super::grown;
    use am_config::department::OutsidePause;

    fn list(ids: &[&str]) -> Vec<OutsidePause> {
        ids.iter()
            .map(|w| OutsidePause {
                workflow: w.to_string(),
                why: "a reason".into(),
            })
            .collect()
    }

    #[test]
    fn a_workflow_reaching_the_import_after_the_confirm_is_found() {
        assert_eq!(
            grown(&list(&["a", "b"]), &list(&["a", "b", "c"])),
            vec!["c"]
        );
        assert_eq!(grown(&list(&[]), &list(&["z"])), vec!["z"]);
    }

    /// Story 12.27: a Source that gained a schedule while the apply ran.
    #[test]
    fn a_source_reached_after_the_confirm_is_found_and_named_as_one() {
        assert_eq!(
            grown(&list(&["a"]), &list(&["a", "source:s"])),
            vec!["the Source s"]
        );
    }

    #[test]
    fn the_same_or_a_smaller_reach_is_not_growth() {
        assert!(grown(&list(&["a", "b"]), &list(&["a", "b"])).is_empty());
        assert!(grown(&list(&["a", "b"]), &list(&["b"])).is_empty());
        assert!(grown(&list(&[]), &list(&[])).is_empty());
    }
}
