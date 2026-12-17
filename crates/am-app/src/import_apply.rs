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
//! 2. every `active` schedule of a workflow the import brings is paused
//!    (`paused:owner`, as the person), so an imported schedule never fires
//!    before a person resumes it;
//! 3. the config writer writes every file as one checked batch, as the
//!    person, with the consent the route minted;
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
/// (the runtime folder's `knowledge/`).
pub fn applier(root: &Path, store: &Store, knowledge: PathBuf) -> Arc<dyn ImportApplier> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let writer = StoreConfigHistory::new(store)
        .map_err(|e| e.to_string())
        .and_then(|h| ConfigWriter::open(&root, Arc::new(h)).map_err(|e| e.to_string()));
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

fn refuse(kind: ImportRefusalKind, words: impl Into<String>) -> ImportApplyRefusal {
    ImportApplyRefusal {
        kind,
        words: words.into(),
    }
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
        let reader = self
            .store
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
        let plan = plan_import(&self.root, &record.files).map_err(|e| {
            refuse(
                ImportRefusalKind::Invalid,
                format!("The import cannot be planned against the project as it is now: {e}"),
            )
        })?;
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

    /// Pauses every `active` schedule of a workflow the import brings.
    fn pause(&self, by: &Actor, plan: &ImportPlan) -> Result<Vec<String>, String> {
        let workflows: Vec<&str> = plan
            .files
            .iter()
            .filter_map(|f| {
                f.path
                    .strip_prefix("workflows/")
                    .and_then(|w| w.strip_suffix(".yaml"))
            })
            .collect();
        let rows = self
            .store
            .reader()
            .and_then(|r| r.schedules())
            .map_err(|e| e.to_string())?;
        let mut paused = Vec::new();
        for row in rows
            .iter()
            .filter(|r| r.state == am_store::ACTIVE && workflows.contains(&r.workflow.as_str()))
        {
            am_engine::scheduler::pause_trigger(&self.store, by.clone(), &row.id)
                .map_err(|e| e.to_string())?;
            paused.push(row.id.clone());
        }
        Ok(paused)
    }

    /// Copies `seed` (its target checked absent) and reads it back.
    fn copy(&self, seed: &Seed) -> Result<(), String> {
        let dir = seed.target.parent().unwrap_or(&self.knowledge);
        for folder in [self.knowledge.as_path(), dir] {
            match std::fs::symlink_metadata(folder) {
                Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {}
                Ok(_) => return Err(format!("{} is not a plain folder", folder.display())),
                Err(_) => std::fs::create_dir(folder)
                    .map_err(|e| format!("cannot create {}: {e}", folder.display()))?,
            }
        }
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&seed.target)
            .map_err(|e| format!("cannot create {}: {e}", seed.target.display()))?;
        f.write_all(&seed.bytes)
            .and_then(|()| f.sync_all())
            .map_err(|e| format!("cannot write {}: {e}", seed.target.display()))?;
        let back = std::fs::read(&seed.target)
            .map_err(|e| format!("cannot read {} back: {e}", seed.target.display()))?;
        if sha(&back) != sha(&seed.bytes) {
            let _ = std::fs::remove_file(&seed.target);
            return Err(format!(
                "{} did not read back as written, so it was removed",
                seed.target.display()
            ));
        }
        Ok(())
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
    w.push_str(" Every active schedule of a workflow it brings is paused until you resume it.");
    w
}

impl ImportApplier for Applier {
    fn list(&self) -> Result<Vec<ImportProposalDto>, String> {
        let all = self
            .store
            .reader()
            .and_then(|r| r.import_proposals())
            .map_err(|e| e.to_string())?;
        Ok(all
            .into_iter()
            .map(|p| ImportProposalDto {
                source: UntrustedTextDto {
                    text: p.source,
                    label: format!("import:{}:source", p.id),
                    untrusted: true,
                },
                files: p.files.keys().cloned().collect(),
                applied: p.applied.is_some(),
                created_at: p.created_at,
                id: p.id,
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
                format!("A schedule could not be paused ({e}), so no file was written; schedules paused before it stay paused."),
            )
        })?;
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
        let mut copied = Vec::new();
        for seed in &seeds {
            self.copy(seed).map_err(|e| {
                refuse(
                    ImportRefusalKind::Failed,
                    format!(
                        "The project's files were written, but the seed file {} was not copied ({e}); the import is not marked applied, so applying it again copies what is missing.",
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
