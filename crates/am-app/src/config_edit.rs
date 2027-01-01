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
    AppStartDto, DropSourceDto, EditedDto, GoalEditBody, GuidanceEditBody, HistoryDto,
    HistoryEntryDto, OutsideDto, ProblemDto, ReceivedDto, SeatSheetDto, UndoneDto,
    UntrustedTextDto,
};
use am_config::{
    ConfigEdit, ConfigSnapshot, ConfigWriter, EditOp, Severity, USER_ACCOUNTS_FILE, WriteError,
};
use am_domain::widening::{Widening, WideningConsent, WideningKind};
use am_domain::{Actor, Clock, ConfigHistory, HistoryEntry, HistoryKind};
use am_server::{ConfigEditor, EditRefusal, EditRefusalKind, ModelSlot, SetModelAsk, UndoPlan};
use am_store::{Store, StoreConfigHistory};

use crate::runtime::Places;
use crate::user::Standing;

/// The editor of the project at `root`, writing through its own config
/// writer over the project's History.
pub fn editor(root: &Path, store: &Store) -> Arc<dyn ConfigEditor> {
    open(root, store)
}

/// [`editor`] on `clock` (story 5.8): the day a guidance note's days are
/// counted from, and what still reaches a seat.
pub fn editor_at(root: &Path, store: &Store, clock: Arc<dyn Clock>) -> Arc<dyn ConfigEditor> {
    let mut editor = open_editor(root, store, None);
    editor.clock = clock;
    Arc::new(editor)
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
                // DR-058 (AD-30): nor a link into another project opened here.
                .with_recent_roots(crate::cli::other_recorded_roots(&places, &root))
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
        clock: crate::cli::system_clock(),
    }
}

/// A file whose bytes on disk are not what the app last knew: its path, what
/// it knew and what is there now.
type Changed = (String, Vec<u8>, Vec<u8>);

/// The labels of a pick (story 5.4), for the toast's words.
const MODEL: &str = "Model";
const FALLBACK: &str = "Fallback";
/// And of a list of changes to what a seat can touch (story 5.9).
pub(crate) const TOOLS: &str = "Tools";
pub(crate) const HOSTS: &str = "Allowed hosts";
pub(crate) const BUDGET: &str = "Budget";
pub(crate) const ACCESS: &str = "Tools and budget";
/// And of the rest of its card (story 5.17).
pub(crate) const FOLDERS: &str = "Folder access";
pub(crate) const SKILLS: &str = "Skills";
pub(crate) const LINKS: &str = "Links";
pub(crate) const KNOWLEDGE: &str = "Reference files";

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
    clock: Arc<dyn Clock>,
}

/// The file the CEO goals and guidance notes are in (story 5.8).
pub(crate) const COMPANY: &str = "company.yaml";
/// How many days a guidance note may last.
const NOTE_DAYS: std::ops::RangeInclusive<i32> = 1..=3650;

pub(crate) fn refuse(kind: EditRefusalKind, words: impl Into<String>) -> EditRefusal {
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
        "role" => "Role",
        "tint" => "Tint",
        _ => "Name",
    }
}

pub(crate) fn invalid(words: &str) -> EditRefusal {
    refuse(
        EditRefusalKind::Invalid,
        format!("{words} Nothing was written."),
    )
}

/// A goal's or a note's text as it is written, refused when it is blank.
fn words_of(text: &str, what: &str) -> Result<String, EditRefusal> {
    match text.trim() {
        "" => Err(invalid(&format!("The {what} is empty."))),
        text => Ok(text.to_string()),
    }
}

/// An item of `company.yaml`'s lists: the keys that have a value.
fn item(id: &str, text: String, rest: &[(&str, Option<serde_json::Value>)]) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    map.insert("id".into(), id.into());
    map.insert("text".into(), text.into());
    for (key, value) in rest {
        if let Some(value) = value {
            map.insert((*key).to_string(), value.clone());
        }
    }
    map.into()
}

/// A field left empty is one that is not set.
fn given(value: Option<String>) -> Option<serde_json::Value> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(Into::into)
}

/// A target as YAML: a whole number plainly, any other text as the text it
/// is, so no digit is lost on the way.
fn target_value(value: Option<String>) -> Option<serde_json::Value> {
    let text = given(value)?;
    let whole = text
        .as_str()
        .and_then(|t| t.parse::<i64>().ok().filter(|n| n.to_string() == t));
    Some(whole.map_or(text, Into::into))
}

/// The id after the highest of `ids` (`g7` gives `g8`), an ended one's too.
fn next_id(letter: char, ids: &[String]) -> String {
    let highest = ids
        .iter()
        .filter_map(|id| id.strip_prefix(letter)?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    format!("{letter}{}", highest.saturating_add(1))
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

/// Story 5.10 (DR-545): a seat's file coming or going is undone too, by the
/// person at the page; no other file's is. An Undo that deletes the file is
/// allowed by the owner for a seat added on the chart, not for one an
/// import brought: `here` says the edit was made in this session.
fn undoable(e: &HistoryEntry, here: bool) -> bool {
    if brought_a_seat(e) {
        return here;
    }
    UNDOABLE.contains(&e.kind) || (e.kind == HistoryKind::Removal && e.file.starts_with("seats/"))
}

/// Whether `e` made a seat's file, by a create or by the Undo of a removal:
/// undoing it would delete the file.
fn brought_a_seat(e: &HistoryEntry) -> bool {
    e.file.starts_with("seats/")
        && (e.kind == HistoryKind::Create || (e.kind == HistoryKind::Undo && e.before.is_empty()))
}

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
pub(crate) fn refusal_of(e: WriteError) -> EditRefusal {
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

impl Editor {
    pub(crate) fn writer(&self) -> Result<&ConfigWriter, EditRefusal> {
        self.writer.as_ref().map_err(|why| {
            refuse(
                EditRefusalKind::Failed,
                format!("The config writer is not available: {why}. Nothing was written."),
            )
        })
    }

    pub(crate) fn entries(&self) -> Result<Vec<HistoryEntry>, String> {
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

    /// Whether this session wrote the entry `id` through this editor.
    fn made_here(&self, id: &str) -> bool {
        self.stacks().labels.contains_key(id)
    }

    /// What an Undo (or redo) of `entry_id` may never do: change the
    /// project's identity, or delete a seat that was not added here.
    fn guard_undo(&self, entry_id: &str) -> Result<(), EditRefusal> {
        self.guard_identity(entry_id, false)?;
        if self.made_here(entry_id) {
            return Ok(());
        }
        let entries = self.entries().map_err(|why| {
            refuse(
                EditRefusalKind::Failed,
                format!("History cannot be read: {why}. Nothing was written."),
            )
        })?;
        if entries
            .iter()
            .any(|e| e.id == entry_id && brought_a_seat(e))
        {
            return Err(refuse(
                EditRefusalKind::Refused,
                "Undo deletes a seat only when it was added or put back since the app was started. Remove it on the org chart instead. Nothing was written.",
            ));
        }
        Ok(())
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
        Ok((self.writer_of(&file)?, file))
    }

    /// Story 5.17: a role is a word for the seat, but `Human seat` is what
    /// makes a seat a person's: no text edit turns one into the other.
    fn role_change(&self, file: &str, role: &str) -> Result<(), EditRefusal> {
        if role.trim().is_empty() {
            return Err(invalid("The role is empty."));
        }
        let person = |r: &str| r.trim().eq_ignore_ascii_case(crate::routing::HUMAN_ROLE);
        let id = file.trim_start_matches("seats/").trim_end_matches(".md");
        let snapshot = am_config::load(&self.root)
            .ok()
            .and_then(|l| l.snapshot)
            .ok_or_else(|| self.does_not_load())?;
        let is = snapshot.seats().get(id).is_some_and(|s| person(&s.role));
        if is || person(role) {
            return Err(invalid(
                "A person's seat and an agent's seat are never turned into one another by their role. Add a new seat instead.",
            ));
        }
        Ok(())
    }

    /// The writer, refused when `file` changed outside the app.
    pub(crate) fn writer_of(&self, file: &str) -> Result<&ConfigWriter, EditRefusal> {
        let writer = self.writer()?;
        let outside = self.changed().map_err(|why| {
            refuse(
                EditRefusalKind::Failed,
                format!("History cannot be read: {why}. Nothing was written."),
            )
        })?;
        if outside.iter().any(|(f, _, _)| f == file) {
            return Err(refuse(
                EditRefusalKind::Changed,
                format!("{file} changed outside the app. Reload it first. Nothing was written."),
            ));
        }
        Ok(writer)
    }

    /// Story 5.36 (DR-492): why the config does not load for an edit. While
    /// older files wait for their update that is the reason, and the words
    /// lead to the page that takes it.
    pub(crate) fn does_not_load(&self) -> EditRefusal {
        let waits = am_config::migration_listing(&self.root).is_ok_and(|listing| listing.waits());
        if waits {
            return invalid(
                "Config files from an earlier version of the app are waiting for an update. Update them on the project's update page first.",
            );
        }
        invalid("The project's config does not load.")
    }

    /// Story 5.8: the writer and the config an edit of `company.yaml` is
    /// built on, refused when that file changed outside the app or since it
    /// was read at `before_sha256`.
    fn company(&self, before_sha256: &str) -> Result<(&ConfigWriter, ConfigSnapshot), EditRefusal> {
        let writer = self.writer_of(COMPANY)?;
        let bytes = std::fs::read(self.root.join(COMPANY)).unwrap_or_default();
        if am_config::sha256_hex(&bytes) != before_sha256 {
            return Err(refuse(
                EditRefusalKind::Changed,
                format!("{COMPANY} changed since this was opened. Nothing was written."),
            ));
        }
        let snapshot = am_config::load(&self.root)
            .ok()
            .and_then(|loaded| loaded.snapshot)
            .ok_or_else(|| self.does_not_load())?;
        Ok((writer, snapshot))
    }

    /// Story 5.8: one item of `list` in `company.yaml` written by `by`. `at`
    /// is where the item is among the list's `count`, `None` for a new one,
    /// which goes last; `value` of `None` removes it, and the list with its
    /// last item.
    #[allow(clippy::too_many_arguments)]
    fn write_item(
        &self,
        writer: &ConfigWriter,
        by: Actor,
        list: &str,
        (at, count): (Option<usize>, usize),
        value: Option<serde_json::Value>,
        before_sha256: &str,
        label: &str,
    ) -> Result<EditedDto, EditRefusal> {
        let whole = vec![list.to_string()];
        let one = |i: usize| vec![list.to_string(), i.to_string()];
        let op = match (value, at) {
            (Some(value), None) if count == 0 => EditOp::Set {
                path: whole,
                value: serde_json::Value::Array(vec![value]),
            },
            (Some(value), at) => EditOp::Set {
                path: one(at.unwrap_or(count)),
                value,
            },
            (None, None) => return Err(invalid("There is nothing to add.")),
            (None, Some(_)) if count == 1 => EditOp::Remove { path: whole },
            (None, Some(i)) => EditOp::Remove { path: one(i) },
        };
        let edit = ConfigEdit {
            file: COMPANY.into(),
            ops: vec![op],
            body: None,
        };
        let entry = writer
            .apply_with_audit(by, edit, before_sha256, Vec::new())
            .map_err(refusal_of)?;
        Ok(self.edited(&entry, label))
    }

    /// Where `id` is in `ids`: `None` for no id (a new one), refused when
    /// it names none of them.
    fn place(ids: &[String], id: Option<&str>, what: &str) -> Result<Option<usize>, EditRefusal> {
        let Some(id) = id else { return Ok(None) };
        match ids.iter().position(|i| i == id) {
            Some(at) => Ok(Some(at)),
            None => Err(refuse(
                EditRefusalKind::NotFound,
                format!("There is no {what} {id} in this project. Nothing was written."),
            )),
        }
    }

    /// `entry`, just written, as the next thing Undo takes back.
    pub(crate) fn edited(&self, entry: &HistoryEntry, label: &str) -> EditedDto {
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

    /// The entry an undo (or, with `redo`, a redo) takes back: `entry_id`, or
    /// the last one of its stack.
    fn target(&self, entry_id: Option<&str>, redo: bool) -> Result<String, EditRefusal> {
        if let Some(id) = entry_id {
            return Ok(id.to_string());
        }
        let stacks = self.stacks();
        let stack = if redo { &stacks.redo } else { &stacks.undo };
        stack.last().map(|d| d.entry.clone()).ok_or_else(|| {
            if redo {
                refuse(
                    EditRefusalKind::NothingToRedo,
                    "There is nothing to put back.",
                )
            } else {
                refuse(
                    EditRefusalKind::NothingToUndo,
                    "There is nothing to undo from this session. Settings › History lists older changes.",
                )
            }
        })
    }

    /// Takes `target` back as `by`: an undo, or the undo of an undo (a
    /// redo). One that widens is refused by the writer unless `consent`
    /// covers exactly what it widens now, and stays on its stack.
    fn take_back(
        &self,
        by: Actor,
        target: &str,
        redo: bool,
        consent: Option<&WideningConsent>,
    ) -> Result<UndoneDto, EditRefusal> {
        let writer = self.writer()?;
        self.guard_undo(target)?;
        let entry = match consent {
            Some(consent) => writer.undo_confirmed(by, target, consent),
            None => writer.undo(by, target),
        }
        .map_err(refusal_of)?;
        let mut stacks = self.stacks();
        let label = stacks
            .labels
            .get(target)
            .cloned()
            .unwrap_or_else(|| entry.file.clone());
        stacks.labels.insert(entry.id.clone(), label.clone());
        let Stacks {
            undo, redo: again, ..
        } = &mut *stacks;
        let (from, to) = if redo { (again, undo) } else { (undo, again) };
        from.retain(|d| d.entry != target);
        to.push(Done {
            entry: entry.id.clone(),
        });
        drop(stacks);
        Ok(UndoneDto {
            entry: entry_dto(&entry, false, false),
            label,
        })
    }

    /// The edit a pick makes in `file`: its model, or its first fallback
    /// (the others stay; no choice removes it).
    fn model_edit(&self, file: String, ask: &SetModelAsk) -> Result<ConfigEdit, EditRefusal> {
        // Story 12.67: a name the page was not shown cannot be picked by its
        // marker. A key typed here is the writer's to refuse.
        let hidden = |c: &am_api::ModelRefDto| crate::accounts::hidden_model(&c.model);
        if let Some(words) = ask.choice.as_ref().and_then(hidden) {
            return Err(invalid(&format!("{words}.")));
        }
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
                    .ok_or_else(|| self.does_not_load())?;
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

    /// Story 5.9: refuses unless `seat`'s file is there, unchanged outside
    /// the app and as it was read at `before_sha256`, so an edit is never
    /// built on other bytes than the person saw.
    pub(crate) fn seat_as_read(&self, seat: &str, before_sha256: &str) -> Result<(), EditRefusal> {
        let (_, file) = self.editable(seat)?;
        let bytes = std::fs::read(self.root.join(&file)).unwrap_or_default();
        if am_config::sha256_hex(&bytes) != before_sha256 {
            return Err(refuse(
                EditRefusalKind::Changed,
                format!("{file} changed since this was opened. Nothing was written."),
            ));
        }
        Ok(())
    }

    /// Story 5.9: every check of `edit`, its diff and what it widens, as the
    /// writer decides it. Writes nothing.
    pub(crate) fn plan_access(
        &self,
        seat: &str,
        edit: ConfigEdit,
        before_sha256: &str,
    ) -> Result<(String, Vec<Widening>), EditRefusal> {
        let (writer, _) = self.editable(seat)?;
        let diff = writer
            .preview_edit(edit.clone(), before_sha256)
            .map_err(refusal_of)?;
        let widenings = writer.classify_edit(&edit).map_err(refusal_of)?;
        Ok((diff, widenings))
    }

    /// Story 5.9: `edit`, written by `by`; one that widens is refused by the
    /// writer unless `consent` covers exactly what it widens now.
    pub(crate) fn set_access(
        &self,
        by: Actor,
        seat: &str,
        edit: ConfigEdit,
        before_sha256: &str,
        consent: Option<&WideningConsent>,
        label: &str,
    ) -> Result<EditedDto, EditRefusal> {
        let (writer, _) = self.editable(seat)?;
        let entry = match consent {
            Some(consent) => {
                writer.apply_with_audit_confirmed(by, edit, before_sha256, Vec::new(), consent)
            }
            None => writer.apply_with_audit(by, edit, before_sha256, Vec::new()),
        }
        .map_err(refusal_of)?;
        Ok(self.edited(&entry, label))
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
        // Story 5.8: what the seat's next prompt would hold, by the rule the
        // plan builder uses; the engine leaves an expired note out, so this
        // does too.
        let now = self.clock.now();
        for goal in snapshot.goals_for(id, now) {
            also_receives.push(ReceivedDto {
                kind: "ceo-goal".into(),
                label: format!("CEO goal {}", goal.id.to_uppercase()),
                text: crate::run::goal_body(&goal),
            });
        }
        for note in snapshot.guidance_for(id) {
            let left = snapshot.days_left(&note, now);
            if left.is_some_and(|days| days < 1) {
                continue;
            }
            let left = match left {
                Some(1) => " (1 day left)".to_string(),
                Some(days) => format!(" ({days} days left)"),
                None => String::new(),
            };
            also_receives.push(ReceivedDto {
                kind: "guidance".into(),
                label: format!("Guidance {}{left}", note.id.to_uppercase()),
                text: note.text,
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
            tint: seat.avatar.as_ref().map(|a| a.tint.clone()),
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
            "instructions" | "name" | "role" | "goal" | "backstory" | "description" | "tint"
        ) {
            return Err(refuse(
                EditRefusalKind::NotEditable,
                format!(
                    "The sheet does not edit {field}. It edits name, role, description, goal, backstory, tint and instructions. Nothing was written."
                ),
            ));
        }
        let (writer, file) = self.editable(seat)?;
        if field == "role" {
            self.role_change(&file, value)?;
        }
        let edit = if field == "instructions" {
            let mut body = value.trim_end_matches('\n').to_string();
            body.push('\n');
            ConfigEdit {
                file: file.clone(),
                ops: Vec::new(),
                body: Some(body),
            }
        } else {
            let key = if field == "tint" { "avatar" } else { field };
            let mut path = vec![key.to_string()];
            let op = if value.is_empty() && field != "name" {
                EditOp::Remove { path }
            } else {
                if field == "tint" {
                    path.push(field.to_string());
                }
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

    fn set_goal(&self, by: Actor, body: GoalEditBody) -> Result<EditedDto, EditRefusal> {
        let sha = &body.before_sha256;
        let (writer, snapshot) = self.company(sha)?;
        let goals = &snapshot.company().goals;
        let ids: Vec<String> = goals.iter().map(|g| g.id.clone()).collect();
        let at = Self::place(&ids, body.id.as_deref(), "goal")?;
        let id = body.id.unwrap_or_else(|| next_id('g', &ids));
        let value = match body.goal {
            Some(goal) => Some(item(
                &id,
                words_of(&goal.text, "goal")?,
                &[
                    ("team", given(goal.team)),
                    ("target", target_value(goal.target)),
                    ("period", given(goal.period)),
                    ("ends", given(goal.ends)),
                ],
            )),
            None => None,
        };
        let label = crate::org::goal_label(&id);
        self.write_item(writer, by, "goals", (at, ids.len()), value, sha, &label)
    }

    fn set_guidance(&self, by: Actor, body: GuidanceEditBody) -> Result<EditedDto, EditRefusal> {
        let sha = &body.before_sha256;
        let (writer, snapshot) = self.company(sha)?;
        let notes = &snapshot.company().guidance;
        let ids: Vec<String> = notes.iter().map(|n| n.id.clone()).collect();
        let at = Self::place(&ids, body.id.as_deref(), "guidance note")?;
        let id = body.id.unwrap_or_else(|| next_id('n', &ids));
        let value = match body.note {
            Some(note) => {
                let text = words_of(&note.text, "guidance note")?;
                let expires = match note.expires_in_days {
                    Some(days) if !NOTE_DAYS.contains(&days) => {
                        return Err(invalid(&format!(
                            "A guidance note lasts from {} to {} days, not {days}.",
                            NOTE_DAYS.start(),
                            NOTE_DAYS.end()
                        )));
                    }
                    Some(days) => {
                        let day = snapshot
                            .today(self.clock.now())
                            .checked_add(jiff::Span::new().days(days))
                            .map_err(|_| invalid("No calendar has the day that note would end."))?;
                        Some(day.to_string().into())
                    }
                    None => None,
                };
                Some(item(
                    &id,
                    text,
                    &[
                        ("team", given(note.team)),
                        ("seat", given(note.seat)),
                        ("expires", expires),
                    ],
                ))
            }
            None => None,
        };
        let label = crate::org::note_label(&id);
        self.write_item(writer, by, "guidance", (at, ids.len()), value, sha, &label)
    }

    fn plan_undo(&self, entry_id: Option<&str>, redo: bool) -> Result<UndoPlan, EditRefusal> {
        let writer = self.writer()?;
        let target = self.target(entry_id, redo)?;
        self.guard_undo(&target)?;
        let (entry, diff, widenings) = writer.check_undo(&target).map_err(refusal_of)?;
        // No consent covers this one (AD-15): only a Reload takes it in.
        if widenings
            .iter()
            .any(|w| w.kind == WideningKind::CleanupDelete)
        {
            return Err(refuse(
                EditRefusalKind::Refused,
                format!(
                    "Undoing this would delete dropped files after each load again. Set it in {} and Reload, which asks for the Source's id. Nothing was written.",
                    entry.file
                ),
            ));
        }
        let label = self.stacks().labels.get(&target).cloned();
        Ok(UndoPlan {
            entry: target,
            diff,
            words: format!(
                "This puts {} back as it was, in {}.",
                label.as_deref().unwrap_or("the file"),
                entry.file
            ),
            widenings,
        })
    }

    fn undo_confirmed(
        &self,
        by: Actor,
        entry_id: &str,
        redo: bool,
        consent: &WideningConsent,
    ) -> Result<UndoneDto, EditRefusal> {
        self.take_back(by, entry_id, redo, Some(consent))
    }

    fn undo(&self, by: Actor, entry_id: Option<&str>) -> Result<UndoneDto, EditRefusal> {
        let target = self.target(entry_id, false)?;
        self.take_back(by, &target, false, None)
    }

    fn redo(&self, by: Actor) -> Result<UndoneDto, EditRefusal> {
        let target = self.target(None, true)?;
        self.take_back(by, &target, true, None)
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
                let on_disk = std::fs::read(self.root.join(&e.file)).ok();
                // A Restore writes bytes over a file that is there.
                let restorable =
                    UNDOABLE.contains(&e.kind) && on_disk.is_some() && !e.after.is_empty();
                let now = on_disk.unwrap_or_default();
                // Story 5.33: a file's version changes only with the others'.
                let can_undo = is_latest
                    && undoable(e, self.made_here(&e.id))
                    && !changes_identity(&e.file, &e.after, &e.before)
                    && !am_config::updates(&e.file, &e.after, &e.before);
                let can_restore = !is_latest
                    && restorable
                    && !changes_identity(&e.file, &now, &e.after)
                    && !am_config::updates(&e.file, &now, &e.after);
                entry_dto(e, can_undo, can_restore)
            })
            .collect();
        dtos.sort_by_key(|d| std::cmp::Reverse(d.seq));
        let history = self.history.as_ref().map_err(Clone::clone)?;
        let starts = history
            .app_starts()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|s| AppStartDto {
                run_id: s.run_id,
                workflow: s.workflow,
                at: s.at,
                who: who(&s.actor),
            })
            .collect();
        Ok(HistoryDto {
            entries: dtos,
            starts,
        })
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
