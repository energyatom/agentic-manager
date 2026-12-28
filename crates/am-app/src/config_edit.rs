//! Story 5.3 (R4, AD-15, AD-16): am-app's seat sheet editor, behind the
//! UI-class routes `POST /api/v1/config/{edit,undo,redo,restore}` and the
//! reads `GET /api/v1/seats/{id}`, `/config/history` and `/config/outside`
//! (am-server's `ConfigEditor`). Nothing else calls its writes.
//!
//! Every write is the config writer's, as the person the route hands in
//! (an agent, the Assistant or an import is refused by the writer itself),
//! built on the bytes the sheet was read at, so a file changed since is
//! refused and never overwritten. The editor adds no way to write that the
//! writer lacks: it names a field of a seat file and the writer decides
//! (widening, a secret-looking value, the project staying valid).
//!
//! Undo and redo are two in-memory stacks of this run of the app. An edit
//! or a restore pushes its entry and clears redo; an undo pushes onto redo,
//! and a redo is an undo of that undo entry, so nothing in History is ever
//! rewritten: each step is a new entry.
//!
//! "Changed outside the app" is a file whose bytes on disk differ from what
//! the app last knew: its newest History entry's bytes, or the bytes it held
//! when this editor was made when it has no entry. The read also names this
//! Mac's Accounts file (story 5.25); the writes look at the project alone.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use am_api::{
    DropSourceDto, EditedDto, HistoryDto, HistoryEntryDto, OutsideDto, ProblemDto, ReceivedDto,
    SeatSheetDto, UndoneDto, UntrustedTextDto,
};
use am_config::{ConfigEdit, ConfigWriter, EditOp, Severity, USER_ACCOUNTS_FILE, WriteError};
use am_domain::widening::{Widening, WideningConsent};
use am_domain::{Actor, ConfigHistory, HistoryEntry, HistoryKind};
use am_server::{ConfigEditor, EditRefusal, EditRefusalKind, ModelSlot, SetModelAsk};
use am_store::{Store, StoreConfigHistory};

use crate::runtime::Places;
use crate::user::Standing;

/// The editor of the project at `root`, writing through its own config
/// writer over the project's History.
pub fn editor(root: &Path, store: &Store) -> Arc<dyn ConfigEditor> {
    open(root, store)
}

/// [`editor`], whose outside-change read also names this Mac's Accounts file
/// (AD-16; story 5.25): a Reload takes that file in too.
pub fn editor_on_this_mac(places: &Places, root: &Path, store: &Store) -> Arc<dyn ConfigEditor> {
    open_on_this_mac(places, root, store)
}

/// [`editor`] as itself. Story 5.4: the model desk writes a pick through the
/// same one, so a pick and a text edit share Undo and the outside check.
pub fn open(root: &Path, store: &Store) -> Arc<Editor> {
    Arc::new(open_editor(root, store, None))
}

/// [`editor_on_this_mac`] as itself, for the model desk ([`open`]).
pub fn open_on_this_mac(places: &Places, root: &Path, store: &Store) -> Arc<Editor> {
    Arc::new(open_editor(root, store, Some(places.clone())))
}

fn open_editor(root: &Path, store: &Store, places: Option<Places>) -> Editor {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let history = StoreConfigHistory::new(store)
        .map(Arc::new)
        .map_err(|e| e.to_string());
    let writer = history.clone().and_then(|h| {
        let port: Arc<dyn ConfigHistory> = h;
        let writer = ConfigWriter::open(&root, port).map_err(|e| e.to_string())?;
        // Story 5.5b (DR-400): a keyless Account on this Mac is no way off it.
        Ok(match places.clone() {
            Some(places) => writer
                .with_local_accounts(Arc::new(move || crate::key_use::local_accounts(&places))),
            None => writer,
        })
    });
    let baseline = am_config::config_files(&root)
        .into_iter()
        .map(|file| {
            let bytes = std::fs::read(root.join(&file)).unwrap_or_default();
            (file, bytes)
        })
        .collect();
    Editor {
        root,
        history,
        writer,
        baseline,
        stacks: Mutex::new(Stacks::default()),
        places,
    }
}

/// A file whose bytes on disk are not what the app last knew: its path, what
/// it knew and what is there now.
type Changed = (String, Vec<u8>, Vec<u8>);

/// The labels of a pick (story 5.4), for the toast's words.
const MODEL: &str = "Model";
const FALLBACK: &str = "Fallback";

/// One edit this run made, as an undo or a redo names it.
#[derive(Debug, Clone)]
struct Done {
    entry: String,
}

#[derive(Default)]
struct Stacks {
    undo: Vec<Done>,
    redo: Vec<Done>,
    /// What each entry this run wrote was about ("Instructions", "Goal"),
    /// for the toast's words.
    labels: BTreeMap<String, String>,
}

/// The project's one editor of this launch; made by [`open`].
pub struct Editor {
    root: PathBuf,
    history: Result<Arc<StoreConfigHistory>, String>,
    writer: Result<ConfigWriter, String>,
    /// The bytes of every config file when the editor was made.
    baseline: BTreeMap<String, Vec<u8>>,
    stacks: Mutex<Stacks>,
    /// Where this Mac's Accounts file is, when the banner names it too.
    places: Option<Places>,
}

fn refuse(kind: EditRefusalKind, words: impl Into<String>) -> EditRefusal {
    EditRefusal {
        kind,
        words: words.into(),
    }
}

/// A seat id that is a plain file name, never a path.
pub(crate) fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The sheet's name for a field, as the toast says it.
fn label_of(field: &str) -> &'static str {
    match field {
        "instructions" => "Instructions",
        "goal" => "Goal",
        "backstory" => "Backstory",
        "description" => "Description",
        _ => "Name",
    }
}

fn who(actor: &Actor) -> String {
    match actor {
        Actor::Human { hat, .. } if hat == "Owner" => "You".into(),
        other => other.describe(),
    }
}

/// The project's identity (`project_id` in `company.yaml`, AD-32): the one
/// identity key of a config file. The app mints it; a later open refuses a
/// folder whose line was removed or changed, so no Undo, redo or Restore of
/// this editor may change it.
fn project_id_of(file: &str, bytes: &[u8]) -> Option<String> {
    if file != "company.yaml" {
        return None;
    }
    String::from_utf8_lossy(bytes)
        .lines()
        .find_map(|l| l.strip_prefix("project_id:"))
        .map(|v| v.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
}

/// True when going from `from` to `to` in `file` would add, remove or change
/// the project's identity.
fn changes_identity(file: &str, from: &[u8], to: &[u8]) -> bool {
    project_id_of(file, from) != project_id_of(file, to)
}

fn identity_refusal() -> EditRefusal {
    refuse(
        EditRefusalKind::Refused,
        "That change would remove or change this project's id (project_id in company.yaml), which the app never does. Nothing was written.",
    )
}

const UNDOABLE: [HistoryKind; 4] = [
    HistoryKind::Edit,
    HistoryKind::Undo,
    HistoryKind::Restore,
    HistoryKind::OutsideEdit,
];

fn entry_dto(e: &HistoryEntry, can_undo: bool, can_restore: bool) -> HistoryEntryDto {
    HistoryEntryDto {
        id: e.id.clone(),
        seq: e.seq,
        at: e.at.clone(),
        who: who(&e.actor),
        file: e.file.clone(),
        kind: e.kind.as_str().to_string(),
        ref_entry: e.ref_entry.clone(),
        diff: UntrustedTextDto {
            text: e.diff.clone(),
            label: "config:history:diff".into(),
            untrusted: true,
        },
        can_undo,
        can_restore,
    }
}

/// The words of a write the writer refused, and what kind of refusal.
fn refusal_of(e: WriteError) -> EditRefusal {
    use EditRefusalKind as K;
    let kind = match &e {
        WriteError::AgentWrite { .. }
        | WriteError::NotOwner { .. }
        | WriteError::Secret { .. }
        | WriteError::Widening { .. } => K::Refused,
        WriteError::ChangedOnDisk { .. } | WriteError::ChangedSince { .. } => K::Changed,
        WriteError::Invalid { .. }
        | WriteError::BadEdit(_)
        | WriteError::NotEditable { .. }
        | WriteError::BadPath { .. } => K::Invalid,
        WriteError::NoChange(_) => K::NoChange,
        WriteError::UnknownEntry(_) => K::NotFound,
        _ => K::Failed,
    };
    let words = e.to_string();
    let words = if words.contains("nothing was written") || words.contains("Nothing was written") {
        words
    } else {
        format!("{words}. Nothing was written.")
    };
    refuse(kind, words)
}

/// Takes `target` off `stack`, with the entries of its file that cannot be
/// undone while it stands: the writer undoes an entry only from the bytes it
/// wrote, so those down to the first that wrote what the file holds now.
fn give_up(stack: &mut Vec<Done>, target: &str, entries: &[HistoryEntry]) {
    let find = |id: &str| entries.iter().find(|e| e.id == id);
    let refused = find(target);
    let mut blocked = true;
    let mut kept: Vec<Done> = Vec::new();
    for done in stack.drain(..).rev() {
        if done.entry == target {
            continue;
        }
        if let (Some(e), Some(refused)) = (find(&done.entry), refused)
            && e.file == refused.file
            && blocked
        {
            if e.after_sha256 != refused.after_sha256 {
                continue;
            }
            blocked = false;
        }
        kept.push(done);
    }
    kept.reverse();
    *stack = kept;
}

impl Editor {
    fn writer(&self) -> Result<&ConfigWriter, EditRefusal> {
        self.writer.as_ref().map_err(|why| {
            refuse(
                EditRefusalKind::Failed,
                format!("The config writer is not available: {why}. Nothing was written."),
            )
        })
    }

    fn entries(&self) -> Result<Vec<HistoryEntry>, String> {
        let history = self.history.as_ref().map_err(Clone::clone)?;
        history.entries(None).map_err(|e| e.to_string())
    }

    /// Refuses an Undo (or redo) of `entry_id`, or a Restore to it when
    /// `restore`, that would change the project's identity.
    fn guard_identity(&self, entry_id: &str, restore: bool) -> Result<(), EditRefusal> {
        let Ok(entries) = self.entries() else {
            return Ok(()); // the writer reports an unreadable History itself
        };
        let Some(e) = entries.iter().find(|e| e.id == entry_id) else {
            return Ok(());
        };
        let hit = if restore {
            let now = std::fs::read(self.root.join(&e.file)).unwrap_or_default();
            changes_identity(&e.file, &now, &e.after)
        } else {
            changes_identity(&e.file, &e.after, &e.before)
        };
        if hit { Err(identity_refusal()) } else { Ok(()) }
    }

    fn stacks(&self) -> std::sync::MutexGuard<'_, Stacks> {
        self.stacks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The files whose bytes on disk are not what the app last knew, with
    /// what it knew and what is there now.
    fn changed(&self) -> Result<Vec<Changed>, String> {
        let mut known = self.baseline.clone();
        for e in self.entries()? {
            known.insert(e.file.clone(), e.after.clone());
        }
        for file in am_config::config_files(&self.root) {
            known.entry(file).or_default();
        }
        let mut out = Vec::new();
        for (file, before) in known {
            let now = std::fs::read(self.root.join(&file)).unwrap_or_default();
            if now != before {
                out.push((file, before, now));
            }
        }
        Ok(out)
    }

    /// The writer and the file of seat `seat`, refused when there is no such
    /// seat or its file changed outside the app: such a change waits for
    /// Reload and is never written over.
    fn editable(&self, seat: &str) -> Result<(&ConfigWriter, String), EditRefusal> {
        let file = format!("seats/{seat}.md");
        if !plain_id(seat) || !self.root.join(&file).is_file() {
            return Err(refuse(
                EditRefusalKind::NotFound,
                format!("There is no seat {seat} in this project. Nothing was written."),
            ));
        }
        let writer = self.writer()?;
        let outside = self.changed().map_err(|why| {
            refuse(
                EditRefusalKind::Failed,
                format!("History cannot be read: {why}. Nothing was written."),
            )
        })?;
        if outside.iter().any(|(f, _, _)| *f == file) {
            return Err(refuse(
                EditRefusalKind::Changed,
                format!("{file} changed outside the app. Reload it first. Nothing was written."),
            ));
        }
        Ok((writer, file))
    }

    /// `entry`, just written, as the next thing Undo takes back.
    fn edited(&self, entry: &HistoryEntry, label: &str) -> EditedDto {
        let mut stacks = self.stacks();
        stacks.undo.push(Done {
            entry: entry.id.clone(),
        });
        stacks.redo.clear();
        stacks.labels.insert(entry.id.clone(), label.to_string());
        drop(stacks);
        EditedDto {
            entry: entry_dto(entry, false, false),
            sha256: entry.after_sha256.clone(),
            label: label.to_string(),
        }
    }

    /// The refusal of an Undo or a redo of `target`. One that would widen is
    /// never written; it leaves its stack, so it does not block the older
    /// ones.
    fn not_put_back(&self, e: WriteError, target: &str) -> EditRefusal {
        if !matches!(e, WriteError::Widening { .. }) {
            return refusal_of(e);
        }
        let entries = self.entries().unwrap_or_default();
        let mut stacks = self.stacks();
        let Stacks { undo, redo, labels } = &mut *stacks;
        let mut lost = false;
        if undo.iter().any(|d| d.entry == target) {
            let before = undo.len();
            give_up(undo, target, &entries);
            lost = before - undo.len() > 1;
        }
        if redo.iter().any(|d| d.entry == target) {
            give_up(redo, target, &entries);
        }
        let choose = match labels.get(target).map(String::as_str) {
            Some(MODEL) => Some("Choose the model again on the seat's sheet."),
            Some(FALLBACK) => Some(
                "Choose the fallback again on the seat's sheet; it takes the place of the first one, if there is one.",
            ),
            _ => None,
        };
        let mut refusal = match choose {
            Some(choose) => refuse(
                EditRefusalKind::Refused,
                format!(
                    "Putting this back widens what the seat can call, so it needs a confirmation. {choose} Nothing was written."
                ),
            ),
            None => refusal_of(e),
        };
        if lost {
            refusal.words.push_str(" Some earlier changes to this file can no longer be undone here either; Settings › History lists them.");
        }
        refusal
    }

    /// The edit a pick makes in `file`: its model, or its first fallback
    /// (the others stay; no choice removes it).
    fn model_edit(&self, file: String, ask: &SetModelAsk) -> Result<ConfigEdit, EditRefusal> {
        let value = ask
            .choice
            .as_ref()
            .map(|c| serde_json::json!({ "account": c.account, "model": c.model }));
        let key = |parts: &[&str]| parts.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        let op = match (ask.slot, value) {
            (ModelSlot::Model, Some(value)) => EditOp::Set {
                path: key(&["model"]),
                value,
            },
            (ModelSlot::Model, None) => {
                return Err(refuse(
                    EditRefusalKind::Invalid,
                    "A seat's model is changed, not removed. Nothing was written.",
                ));
            }
            (ModelSlot::Fallback, value) => {
                // Counted on the bytes the edit is built on: the writer
                // refuses it on any others.
                let loaded = am_config::load(&self.root)
                    .map_err(|e| refuse(EditRefusalKind::Failed, e.to_string()))?;
                let count = loaded
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.seats().get(&ask.seat))
                    .map(|s| s.fallback.len())
                    .ok_or_else(|| {
                        refuse(
                            EditRefusalKind::Invalid,
                            "The project's config does not load. Nothing was written.",
                        )
                    })?;
                match (value, count) {
                    (Some(value), 0) => EditOp::Set {
                        path: key(&["fallback"]),
                        value: serde_json::Value::Array(vec![value]),
                    },
                    (Some(value), _) => EditOp::Set {
                        path: key(&["fallback", "0"]),
                        value,
                    },
                    (None, 0) => {
                        return Err(refuse(
                            EditRefusalKind::NoChange,
                            "This seat has no fallback. Nothing was written.",
                        ));
                    }
                    (None, 1) => EditOp::Remove {
                        path: key(&["fallback"]),
                    },
                    (None, _) => EditOp::Remove {
                        path: key(&["fallback", "0"]),
                    },
                }
            }
        };
        Ok(ConfigEdit {
            file,
            ops: vec![op],
            body: None,
        })
    }

    /// Story 5.4: every check of a pick, its diff and what it widens, as the
    /// writer decides it. Writes nothing.
    pub(crate) fn plan_model(
        &self,
        ask: &SetModelAsk,
    ) -> Result<(String, Vec<Widening>), EditRefusal> {
        let (writer, file) = self.editable(&ask.seat)?;
        let edit = self.model_edit(file, ask)?;
        let diff = writer
            .preview_edit(edit.clone(), &ask.before_sha256)
            .map_err(refusal_of)?;
        let widenings = writer.classify_edit(&edit).map_err(refusal_of)?;
        Ok((diff, widenings))
    }

    /// Story 5.4: the pick, written by `by`; one that widens is refused by
    /// the writer unless `consent` covers exactly what it widens now.
    pub(crate) fn set_model(
        &self,
        by: Actor,
        ask: &SetModelAsk,
        consent: Option<&WideningConsent>,
    ) -> Result<EditedDto, EditRefusal> {
        let (writer, file) = self.editable(&ask.seat)?;
        let edit = self.model_edit(file, ask)?;
        let sha = &ask.before_sha256;
        let entry = match consent {
            Some(consent) => writer.apply_with_audit_confirmed(by, edit, sha, Vec::new(), consent),
            None => writer.apply_with_audit(by, edit, sha, Vec::new()),
        }
        .map_err(refusal_of)?;
        Ok(self.edited(
            &entry,
            match ask.slot {
                ModelSlot::Model => MODEL,
                ModelSlot::Fallback => FALLBACK,
            },
        ))
    }

    /// Whether this Mac's Accounts file changed outside the app. Records
    /// that cannot be read are the Accounts page's and Reload's to say.
    fn accounts_changed(&self) -> bool {
        // Read twice: the app's own write may finish during one read.
        let changed = |p| Standing::read(p).is_ok_and(|s| s.outside_change());
        self.places
            .as_ref()
            .is_some_and(|p| changed(p) && changed(p))
    }
}

impl ConfigEditor for Editor {
    fn seat(&self, id: &str) -> Result<Option<SeatSheetDto>, String> {
        if !plain_id(id) {
            return Ok(None);
        }
        let file = format!("seats/{id}.md");
        let Ok(bytes) = std::fs::read(self.root.join(&file)) else {
            return Ok(None);
        };
        let loaded = am_config::load(&self.root).map_err(|e| e.to_string())?;
        let Some(snapshot) = loaded.snapshot else {
            let problems: Vec<String> = loaded
                .findings
                .iter()
                .filter(|f| f.severity == Severity::Error)
                .map(|f| format!("{}:{}: {}", f.file, f.line, f.message))
                .collect();
            return Err(problems.join("; "));
        };
        let Some(seat) = snapshot.seats().get(id) else {
            return Ok(None);
        };
        let team_name = snapshot
            .company()
            .teams
            .iter()
            .find(|t| t.id == seat.team)
            .map_or_else(|| seat.team.clone(), |t| t.name.clone());
        let mut also_receives = Vec::new();
        if let Some(goal) = seat.goal.as_ref().filter(|g| !g.is_empty()) {
            also_receives.push(ReceivedDto {
                kind: "goal".into(),
                label: "Goal".into(),
                text: goal.clone(),
            });
        }
        if let Some(backstory) = seat.backstory.as_ref().filter(|b| !b.is_empty()) {
            also_receives.push(ReceivedDto {
                kind: "backstory".into(),
                label: "Backstory".into(),
                text: backstory.clone(),
            });
        }
        let drop_sources = snapshot
            .sources()
            .values()
            .filter(|s| s.owner_seat == id && s.source_type == "local-repository")
            .map(|s| DropSourceDto {
                id: s.id.clone(),
                name: s.name.clone().unwrap_or_else(|| s.id.clone()),
                cleanup: s.cleanup.as_str().to_string(),
            })
            .collect();
        Ok(Some(SeatSheetDto {
            id: seat.id.clone(),
            name: seat.name.clone(),
            role: seat.role.clone(),
            team: seat.team.clone(),
            team_name,
            reports_to: seat.reports_to.clone(),
            description: seat.description.clone(),
            goal: seat.goal.clone(),
            backstory: seat.backstory.clone(),
            instructions: seat.instructions.clone(),
            file,
            sha256: am_config::sha256_hex(&bytes),
            also_receives,
            drop_sources,
        }))
    }

    fn edit(
        &self,
        by: Actor,
        seat: &str,
        field: &str,
        value: &str,
        before_sha256: &str,
    ) -> Result<EditedDto, EditRefusal> {
        if !matches!(
            field,
            "instructions" | "name" | "goal" | "backstory" | "description"
        ) {
            return Err(refuse(
                EditRefusalKind::NotEditable,
                format!(
                    "The sheet does not edit {field}. It edits name, description, goal, backstory and instructions. Nothing was written."
                ),
            ));
        }
        let (writer, file) = self.editable(seat)?;
        let edit = if field == "instructions" {
            let mut body = value.trim_end_matches('\n').to_string();
            body.push('\n');
            ConfigEdit {
                file: file.clone(),
                ops: Vec::new(),
                body: Some(body),
            }
        } else {
            let path = vec![field.to_string()];
            let op = if value.is_empty() && field != "name" {
                EditOp::Remove { path }
            } else {
                EditOp::Set {
                    path,
                    value: serde_json::Value::String(value.to_string()),
                }
            };
            ConfigEdit {
                file: file.clone(),
                ops: vec![op],
                body: None,
            }
        };
        let entry = writer
            .apply_with_audit(by, edit, before_sha256, Vec::new())
            .map_err(refusal_of)?;
        Ok(self.edited(&entry, label_of(field)))
    }

    fn undo(&self, by: Actor, entry_id: Option<&str>) -> Result<UndoneDto, EditRefusal> {
        let writer = self.writer()?;
        let target = match entry_id {
            Some(id) => id.to_string(),
            None => self
                .stacks()
                .undo
                .last()
                .map(|d| d.entry.clone())
                .ok_or_else(|| {
                    refuse(
                        EditRefusalKind::NothingToUndo,
                        "There is nothing to undo from this session. Settings › History lists older changes.",
                    )
                })?,
        };
        self.guard_identity(&target, false)?;
        let entry = writer
            .undo(by, &target)
            .map_err(|e| self.not_put_back(e, &target))?;
        let mut stacks = self.stacks();
        stacks.undo.retain(|d| d.entry != target);
        let label = stacks
            .labels
            .get(&target)
            .cloned()
            .unwrap_or_else(|| entry.file.clone());
        stacks.redo.push(Done {
            entry: entry.id.clone(),
        });
        stacks.labels.insert(entry.id.clone(), label.clone());
        drop(stacks);
        Ok(UndoneDto {
            entry: entry_dto(&entry, false, false),
            label,
        })
    }

    fn redo(&self, by: Actor) -> Result<UndoneDto, EditRefusal> {
        let writer = self.writer()?;
        let target = self
            .stacks()
            .redo
            .last()
            .map(|d| d.entry.clone())
            .ok_or_else(|| {
                refuse(
                    EditRefusalKind::NothingToRedo,
                    "There is nothing to put back.",
                )
            })?;
        self.guard_identity(&target, false)?;
        let entry = writer
            .undo(by, &target)
            .map_err(|e| self.not_put_back(e, &target))?;
        let mut stacks = self.stacks();
        stacks.redo.retain(|d| d.entry != target);
        let label = stacks
            .labels
            .get(&target)
            .cloned()
            .unwrap_or_else(|| entry.file.clone());
        stacks.undo.push(Done {
            entry: entry.id.clone(),
        });
        stacks.labels.insert(entry.id.clone(), label.clone());
        drop(stacks);
        Ok(UndoneDto {
            entry: entry_dto(&entry, false, false),
            label,
        })
    }

    fn restore(&self, by: Actor, entry_id: &str) -> Result<UndoneDto, EditRefusal> {
        let writer = self.writer()?;
        self.guard_identity(entry_id, true)?;
        // An outside change waits for Reload: a restore never writes over it.
        let file = self
            .entries()
            .map_err(|why| {
                refuse(
                    EditRefusalKind::Failed,
                    format!("History cannot be read: {why}. Nothing was written."),
                )
            })?
            .into_iter()
            .find(|e| e.id == entry_id)
            .map(|e| e.file);
        if let Some(file) = file {
            let outside = self.changed().map_err(|why| {
                refuse(
                    EditRefusalKind::Failed,
                    format!("History cannot be read: {why}. Nothing was written."),
                )
            })?;
            if outside.iter().any(|(f, _, _)| *f == file) {
                return Err(refuse(
                    EditRefusalKind::Changed,
                    format!(
                        "{file} changed outside the app. Reload it first. Nothing was written."
                    ),
                ));
            }
        }
        let entry = writer.restore(by, entry_id).map_err(refusal_of)?;
        let mut stacks = self.stacks();
        let label = stacks
            .labels
            .get(entry_id)
            .cloned()
            .unwrap_or_else(|| entry.file.clone());
        stacks.undo.push(Done {
            entry: entry.id.clone(),
        });
        stacks.redo.clear();
        stacks.labels.insert(entry.id.clone(), label.clone());
        drop(stacks);
        Ok(UndoneDto {
            entry: entry_dto(&entry, false, false),
            label,
        })
    }

    fn history(&self) -> Result<HistoryDto, String> {
        let entries = self.entries()?;
        let mut latest: BTreeMap<&str, i64> = BTreeMap::new();
        for e in &entries {
            let slot = latest.entry(e.file.as_str()).or_insert(e.seq);
            if e.seq > *slot {
                *slot = e.seq;
            }
        }
        let mut dtos: Vec<HistoryEntryDto> = entries
            .iter()
            .map(|e| {
                let is_latest = latest.get(e.file.as_str()) == Some(&e.seq);
                let kind_ok = UNDOABLE.contains(&e.kind);
                let now = std::fs::read(self.root.join(&e.file)).unwrap_or_default();
                // Story 5.33: a file's version changes only with the others'.
                let can_undo = is_latest
                    && kind_ok
                    && !changes_identity(&e.file, &e.after, &e.before)
                    && !am_config::updates(&e.file, &e.after, &e.before);
                let can_restore = !is_latest
                    && kind_ok
                    && !changes_identity(&e.file, &now, &e.after)
                    && !am_config::updates(&e.file, &now, &e.after);
                entry_dto(e, can_undo, can_restore)
            })
            .collect();
        dtos.sort_by_key(|d| std::cmp::Reverse(d.seq));
        Ok(HistoryDto { entries: dtos })
    }

    fn outside(&self) -> Result<OutsideDto, String> {
        // Story 5.5b (AD-16): the project's old Accounts file is Migrate's,
        // never a change to take in or the error that stops a Reload.
        let old = am_config::LEGACY_ACCOUNTS_FILE;
        let mut changed = self.changed()?;
        changed.retain(|(file, _, _)| file != old);
        let loaded = if std::fs::symlink_metadata(self.root.join(old)).is_ok() {
            let mut files = am_config::grant_files(&self.root);
            files.remove(old);
            am_config::snapshot_of_files(&self.root, files)
        } else {
            am_config::load(&self.root)
        }
        .map_err(|e| e.to_string())?;
        let problems: Vec<ProblemDto> = loaded
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .map(|f| ProblemDto {
                file: f.file.clone(),
                line: f.line,
                message: f.message.clone(),
                fix: f.fix.clone(),
            })
            .collect();
        let before: BTreeMap<String, Vec<u8>> = changed
            .iter()
            .map(|(f, b, _)| (f.clone(), b.clone()))
            .collect();
        let after: BTreeMap<String, Vec<u8>> = changed
            .iter()
            .map(|(f, _, a)| (f.clone(), a.clone()))
            .collect();
        let mut diff_text: Vec<String> = am_config::file_changes(&before, &after)
            .into_iter()
            .map(|c| c.diff)
            .collect();
        let mut files: Vec<String> = changed.iter().map(|(f, _, _)| f.clone()).collect();
        // Reload waits for a project that loads, so this waits too.
        if problems.is_empty() && self.accounts_changed() {
            files.push(USER_ACCOUNTS_FILE.to_string());
            // AD-17: nothing in that file is repeated.
            diff_text.push(format!(
                "{USER_ACCOUNTS_FILE}: its lines are not shown here, because a key may have been typed into it. Open the file to see them."
            ));
        }
        let diff = (!diff_text.is_empty()).then(|| UntrustedTextDto {
            text: diff_text.join("\n"),
            label: "config:outside:diff".into(),
            untrusted: true,
        });
        let state = if !problems.is_empty() {
            if files.is_empty() {
                files = problems.iter().map(|p| p.file.clone()).collect();
                files.dedup();
            }
            "invalid"
        } else if files.is_empty() {
            "clean"
        } else {
            "changed"
        };
        let words = match (state, files.len()) {
            ("clean", _) => String::new(),
            ("invalid", _) => format!(
                "{} does not load. Nothing was changed in the app.",
                files.join(", ")
            ),
            (_, 1) => format!("{} changed outside the app.", files[0]),
            (_, n) => format!("{n} files changed outside the app: {}.", files.join(", ")),
        };
        Ok(OutsideDto {
            state: state.into(),
            files,
            words,
            diff,
            problems,
        })
    }
}
