//! Moving a legacy in-project runtime folder out of the project (AD-32,
//! story 1.13; owner decision 2026-11-21: kept, never deleted).
//!
//! An older binary kept its runtime state in `<project>/.agentic/`. On the
//! first open by this binary, before the mint and before any store opens,
//! [`move_legacy`] fills the project's runtime folder from it:
//!
//! 1. The journal (`RuntimeLayout::legacy_journal`) is written first, with
//!    the source and the sha256 manifest of every legacy file (phase
//!    `copying`). The legacy lock is try-locked without rewriting the file
//!    and held for the whole move; a live holder refuses the move.
//! 2. `state.db` is copied with `VACUUM INTO` (through a read-only
//!    connection) and becomes the runtime store; every other file is
//!    stream-copied ([`crate::stream_copy`], never `std::fs::copy`) and its
//!    copy checked against the manifest. `lock`, `.gitignore`, `.DS_Store`
//!    and `state.db`'s `-wal`, `-shm` and `-journal` are not copied; their
//!    bytes stay in the kept folder. These names count in any letters, as on a Mac's disk
//!    (story 5.54). A copy that does not match, or whose name the runtime
//!    folder already has, refuses the move and leaves the old folder
//!    untouched (phase `copied` once all match).
//! 3. A free `legacy-agentic-<YYYY-MM-DD>[-n]` name (UTC) is chosen (the
//!    caller holds the runtime base's lock) and written to the journal
//!    (phase `moving`); the old folder leaves the project by a rename, or,
//!    when the rename fails or the project lies under a cloud root, by a
//!    stream copy checked against its files, after which the project's
//!    copy is removed. The kept folder gets 0700 and its files 0600.
//! 4. The caller writes a minted id (`id-written`) and, once the store is
//!    open and the move audited and reported, ends the journal (`done`) with
//!    [`mark`]; until then an open resumes (and reports) the move.
//!
//! An open that finds an unfinished journal resumes from its phase: before
//! the rename the source is still the truth, so the manifest is rebuilt and
//! the copy made again (nothing in the runtime folder is trusted); after
//! it, the move is finished from the recorded name. The app never deletes
//! the kept folder.
//!
//! A person's Confirm move is audited before it takes effect (story 5.42),
//! in the store that step 2 makes. So [`fill`] does the copy alone and
//! names the [`Decision`] in the journal; its audit entry carries the same
//! id ([`DECISION_ARG`]). While that entry is not in the store the source is
//! still the truth, as above. Once it is ([`decided`]) the store is, and is
//! never filled again: the caller re-points the project, [`settle`] sets the
//! phase to `moving`, and [`move_filled`] goes on from there, still under
//! the legacy lock [`fill`] took ([`move_legacy`] at a later start).

use std::fs::{File, TryLockError};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use am_domain::RuntimeLayout;
use am_domain::runtime::legacy_dir;
use rusqlite::params;

use crate::{StoreError, fsx, project};

const MAGIC: &str = "am-legacy-move 1";

/// A runtime file's name as `RuntimeLayout` names it (the legacy folder has
/// the same layout as a runtime folder's top level).
fn name_of(path: PathBuf) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `state.db`, relative to a runtime (or legacy) folder.
fn database() -> String {
    name_of(RuntimeLayout::at(PathBuf::new()).state_db())
}

/// Legacy files that are not copied into the runtime folder (the lock, the
/// `.gitignore` and the database's side files); their bytes stay in the
/// kept folder.
fn skipped(path: &str) -> bool {
    let db = database();
    let path = folded(path);
    path == name_of(RuntimeLayout::at(PathBuf::new()).lock())
        || path == ".gitignore"
        || path == format!("{db}-wal")
        || path == format!("{db}-shm")
        || path == format!("{db}-journal")
}

/// Not compared after a copy of the kept folder: SQLite may rewrite its
/// shared-memory index while the database is read.
fn unstable(path: &str) -> bool {
    folded(path) == format!("{}-shm", database())
}

/// `name` as a Mac's usual disk compares it, in any letters (stories 5.47
/// and 5.54). Upper case first: it makes an s of the long s (U+017F), and
/// lower case makes a k of the Kelvin sign.
fn folded(name: &str) -> String {
    name.to_uppercase().to_lowercase()
}

/// Whether `path` is the database's name in any letters.
fn is_database(path: &str) -> bool {
    folded(path) == database()
}

/// The database of an old folder: `state.db`, else the one file that has the
/// name in other letters. Two of those are refused: the app does not choose.
fn database_in<'a>(
    old: &Path,
    manifest: &'a [ManifestEntry],
) -> Result<Option<&'a ManifestEntry>, StoreError> {
    let found: Vec<&ManifestEntry> = manifest.iter().filter(|e| is_database(&e.path)).collect();
    if let Some(usual) = found.iter().find(|e| e.path == database()) {
        return Ok(Some(usual));
    }
    if let [one, another, ..] = found[..] {
        return Err(StoreError::Invalid(format!(
            "the project's old runtime folder {} holds both {} and {}, and either could be its database; the folder is left where it is, untouched. Move the one that is not out of it, then open the project again",
            old.display(),
            one.path,
            another.path
        )));
    }
    Ok(found.first().copied())
}

/// One move, as the resolver asks for it.
#[derive(Debug, Clone)]
pub struct LegacyMove {
    pub project_root: PathBuf,
    /// The runtime folder (it exists, 0700, and holds the root record).
    pub layout: RuntimeLayout,
    /// The project id (minted in memory when `company.yaml` has none).
    pub project_id: String,
    pub id_minted: bool,
    /// Always take the copy path (the project lies under a cloud root;
    /// am-app decides).
    pub copy_always: bool,
}

/// What a finished move left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyMoved {
    /// The kept folder inside the runtime folder.
    pub kept: PathBuf,
    /// The legacy folder held a `state.db`, now the runtime store.
    pub had_database: bool,
}

/// A journal's phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Copying,
    Copied,
    Moving,
    IdWritten,
    Done,
}

impl Phase {
    fn as_str(self) -> &'static str {
        match self {
            Phase::Copying => "copying",
            Phase::Copied => "copied",
            Phase::Moving => "moving",
            Phase::IdWritten => "id-written",
            Phase::Done => "done",
        }
    }

    fn parse(text: &str) -> Option<Phase> {
        Some(match text {
            "copying" => Phase::Copying,
            "copied" => Phase::Copied,
            "moving" => Phase::Moving,
            "id-written" => Phase::IdWritten,
            "done" => Phase::Done,
            _ => return None,
        })
    }
}

/// One legacy file: its path relative to the legacy folder and its sha256.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    pub path: String,
    pub sha256: String,
}

/// The key in a decision's audit entry `args` that holds [`Decision::id`].
pub const DECISION_ARG: &str = "decision";

/// A person's decision whose audit entry goes into the store of an
/// unfinished move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// Unique to this decision; its audit entry names it.
    pub id: String,
    /// The root it re-points the project to, as the resolver writes it.
    pub root: String,
}

/// The move journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Journal {
    /// The legacy folder being moved.
    pub source: PathBuf,
    pub project_id: String,
    pub id_minted: bool,
    pub phase: Phase,
    /// The kept folder's name, once chosen.
    pub kept: Option<String>,
    /// The decision that waits for its audit entry, or to be settled.
    pub decision: Option<Decision>,
    pub manifest: Vec<ManifestEntry>,
}

impl Journal {
    pub fn unfinished(&self) -> bool {
        self.phase != Phase::Done
    }

    /// The legacy folder held a database.
    pub fn had_database(&self) -> bool {
        self.manifest.iter().any(|e| is_database(&e.path))
    }

    fn to_text(&self) -> String {
        let mut t = format!(
            "{MAGIC}\nsource: {}\nproject_id: {}\nid_minted: {}\nphase: {}\n",
            hex::encode(self.source.as_os_str().as_encoded_bytes()),
            self.project_id,
            self.id_minted,
            self.phase.as_str()
        );
        if let Some(k) = &self.kept {
            t.push_str(&format!("kept: {}\n", hex::encode(k.as_bytes())));
        }
        if let Some(d) = &self.decision {
            t.push_str(&format!(
                "decision: {} {}\n",
                hex::encode(d.id.as_bytes()),
                hex::encode(d.root.as_bytes())
            ));
        }
        for e in &self.manifest {
            t.push_str(&format!(
                "file: {} {}\n",
                e.sha256,
                hex::encode(e.path.as_bytes())
            ));
        }
        t
    }

    fn parse(text: &str) -> Option<Journal> {
        let mut lines = text.lines();
        if lines.next()? != MAGIC {
            return None;
        }
        let text_of = |h: &str| String::from_utf8(hex::decode(h).ok()?).ok();
        let mut source = None;
        let mut project_id = None;
        let mut id_minted = None;
        let mut phase = None;
        let mut kept = None;
        let mut decision = None;
        let mut manifest = Vec::new();
        for line in lines {
            let (key, value) = line.split_once(": ")?;
            match key {
                "source" => source = Some(PathBuf::from(text_of(value)?)),
                "project_id" => project_id = Some(value.to_string()),
                "id_minted" => id_minted = Some(value == "true"),
                "phase" => phase = Phase::parse(value),
                "kept" => kept = Some(text_of(value)?),
                "decision" => {
                    let (id, root) = value.split_once(' ')?;
                    decision = Some(Decision {
                        id: text_of(id)?,
                        root: text_of(root)?,
                    });
                }
                "file" => {
                    let (sha, path) = value.split_once(' ')?;
                    manifest.push(ManifestEntry {
                        path: text_of(path)?,
                        sha256: sha.to_string(),
                    });
                }
                _ => return None,
            }
        }
        Some(Journal {
            source: source?,
            project_id: project_id?,
            id_minted: id_minted?,
            phase: phase?,
            kept,
            decision,
            manifest,
        })
    }
}

fn io(context: String) -> impl FnOnce(std::io::Error) -> StoreError {
    move |e| StoreError::io(context, e)
}

/// The runtime folder's move journal, if one was ever written.
pub fn read_journal(layout: &RuntimeLayout) -> Result<Option<Journal>, StoreError> {
    let path = layout.legacy_journal();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(StoreError::io(format!("cannot read {}", path.display()), e)),
    };
    Journal::parse(&text).map(Some).ok_or_else(|| {
        StoreError::Invalid(format!(
            "the move journal {} cannot be read; move it aside only if the project's old runtime folder was already moved, then open the project again",
            path.display()
        ))
    })
}

/// Writes the journal by temp file and rename (owner-only).
fn write_journal(layout: &RuntimeLayout, j: &Journal) -> Result<(), StoreError> {
    let path = layout.legacy_journal();
    let tmp = layout.dir().join(".legacy-move.journal.tmp");
    let mut f =
        fsx::rewrite_private_file(&tmp).map_err(io(format!("cannot write {}", tmp.display())))?;
    f.write_all(j.to_text().as_bytes())
        .and_then(|()| f.sync_all())
        .map_err(io(format!("cannot write {}", tmp.display())))?;
    std::fs::rename(&tmp, &path).map_err(io(format!("cannot write {}", path.display())))?;
    File::open(layout.dir())
        .and_then(|d| d.sync_all())
        .map_err(io(format!("cannot sync {}", layout.dir().display())))
}

/// Sets the journal's phase (`IdWritten` after the caller wrote a minted
/// id; `Done` when the open is reported).
pub fn mark(layout: &RuntimeLayout, phase: Phase) -> Result<(), StoreError> {
    let mut j = read_journal(layout)?.ok_or_else(|| {
        StoreError::Invalid(format!(
            "there is no move journal in {}",
            layout.dir().display()
        ))
    })?;
    j.phase = phase;
    write_journal(layout, &j)
}

/// The held legacy lock (released when dropped, or when the process dies).
struct HeldLock(Option<File>);

impl Drop for HeldLock {
    fn drop(&mut self) {
        if let Some(f) = &self.0 {
            let _ = f.unlock();
        }
    }
}

/// Try-locks `<legacy>/lock` without rewriting it; a live holder refuses.
fn take_lock(legacy: &Path) -> Result<HeldLock, StoreError> {
    let path = RuntimeLayout::at(legacy.to_path_buf()).lock();
    let file = match File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HeldLock(None)),
        Err(e) => return Err(StoreError::io(format!("cannot open {}", path.display()), e)),
    };
    match file.try_lock() {
        Ok(()) => Ok(HeldLock(Some(file))),
        Err(TryLockError::WouldBlock) => Err(StoreError::LegacyLocked {
            dir: legacy.to_path_buf(),
            holder: project::read_holder(&path).map(Box::new),
        }),
        Err(TryLockError::Error(e)) => {
            Err(StoreError::io(format!("cannot lock {}", path.display()), e))
        }
    }
}

/// Refuses while a live process holds the legacy folder's lock; the lock
/// file is never rewritten (the resolver's check before any write).
pub fn check_lock(legacy: &Path) -> Result<(), StoreError> {
    take_lock(legacy).map(drop)
}

/// The root a person decided for whose audit entry stands in the store of
/// an unfinished move, until [`settle`]; `None` when there is none, or its
/// entry was never written.
pub fn decided(layout: &RuntimeLayout) -> Result<Option<String>, StoreError> {
    let Some(j) = read_journal(layout)?.filter(Journal::unfinished) else {
        return Ok(None);
    };
    // A store still being copied may be cut short, and holds no entry yet.
    if j.phase == Phase::Copying {
        return Ok(None);
    }
    match j.decision {
        Some(d) if entry_stands(layout, &d.id)? => Ok(Some(d.root)),
        _ => Ok(None),
    }
}

/// Whether the store holds the audit entry of the decision `id`.
fn entry_stands(layout: &RuntimeLayout, id: &str) -> Result<bool, StoreError> {
    let db = layout.state_db();
    if !db.exists() {
        return Ok(false);
    }
    let conn = crate::open_read_only(&db)?;
    // An old store that was not migrated yet has no `args`, so no such entry.
    // Its version says nothing: the app may be newer now than at the entry.
    let has_args: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('audit_log') WHERE name = 'args')",
        [],
        |r| r.get(0),
    )?;
    if !has_args {
        return Ok(false);
    }
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM audit_log WHERE json_extract(args, '$.' || ?1) = ?2)",
        params![DECISION_ARG, id],
        |r| r.get(0),
    )?)
}

/// The decision is carried out as far as the caller goes: the store is the
/// project's, and what is left is an ordinary unfinished move.
pub fn settle(layout: &RuntimeLayout) -> Result<(), StoreError> {
    let Some(mut j) = read_journal(layout)? else {
        return Ok(());
    };
    j.decision = None;
    copy_is_final(layout, &mut j)
}

/// Past the copy: the kept folder's name is chosen, the phase `moving`. A
/// later phase stays.
fn copy_is_final(layout: &RuntimeLayout, j: &mut Journal) -> Result<(), StoreError> {
    if matches!(j.phase, Phase::Copying | Phase::Copied) {
        j.kept = Some(free_name(layout)?);
        j.phase = Phase::Moving;
    }
    write_journal(layout, j)
}

/// Fills the runtime folder for a person's `decision` and names it in the
/// journal; the old folder is only read. A move past its copy has its store
/// already. The old folder's lock is held in the result, for [`move_filled`].
pub fn fill(m: &LegacyMove, decision: Decision) -> Result<Filled, StoreError> {
    let old = legacy_dir(&m.project_root);
    let lock = lock_if_there(&old)?;
    // Named from the journal's first line on, so that a stop in the copy is
    // known for what it is ([`discard_abandoned`]).
    let mut j = begin(m, &old, Some(decision.clone()))?;
    copy(m, &old, &mut j, Some(decision.clone()))?;
    if j.decision.as_ref() != Some(&decision) {
        j.decision = Some(decision);
        write_journal(&m.layout, &j)?;
    }
    Ok(Filled { _lock: lock })
}

/// The old folder's lock from [`fill`] on, so that no older binary writes
/// in the folder between its copy and its move out.
pub struct Filled {
    _lock: HeldLock,
}

/// Drops a copy that another folder's abandoned decision left, when
/// `project_root`, the project's recorded folder, has no old folder to copy
/// instead. True when there was one. Only a copy that names a decision: the
/// folder it came from was read and never moved, so nothing is lost.
pub fn discard_abandoned(layout: &RuntimeLayout, project_root: &Path) -> Result<bool, StoreError> {
    let old = legacy_dir(project_root);
    let Some(mut j) = read_journal(layout)? else {
        return Ok(false);
    };
    if !matches!(j.phase, Phase::Copying | Phase::Copied)
        || j.decision.is_none()
        || j.source == old
        || old.is_dir()
        || decided(layout)?.is_some()
    {
        return Ok(false);
    }
    clear_copies(layout, &mut j)?;
    remove_if_there(&layout.legacy_journal())?;
    Ok(true)
}

/// Whether the unfinished journal `j` stands for no move: no copy of it is
/// in the runtime folder, the project at `project_root` has no old folder,
/// and a store is there that no move wrote (a move was refused, and the
/// person kept that store). [`forget`] ends it once the project is open.
pub fn nothing_moved(layout: &RuntimeLayout, j: &Journal, project_root: &Path) -> bool {
    j.phase == Phase::Copying
        && j.manifest.is_empty()
        && layout.state_db().is_file()
        && std::fs::symlink_metadata(legacy_dir(project_root))
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// Removes the journal of a move of which there is nothing
/// ([`nothing_moved`]).
pub fn forget(layout: &RuntimeLayout) -> Result<(), StoreError> {
    remove_if_there(&layout.legacy_journal())
}

fn lock_if_there(old: &Path) -> Result<HeldLock, StoreError> {
    if old.is_dir() {
        take_lock(old)
    } else {
        Ok(HeldLock(None))
    }
}

/// The move's journal, begun when there is none. A store that holds its
/// decision's entry is settled here at the latest, so no copy replaces it.
fn begin(m: &LegacyMove, old: &Path, decision: Option<Decision>) -> Result<Journal, StoreError> {
    if decided(&m.layout)?.is_some() {
        settle(&m.layout)?;
    }
    if let Some(j) = read_journal(&m.layout)? {
        return Ok(j);
    }
    if !old.is_dir() {
        return Err(StoreError::Invalid(format!(
            "there is no old runtime folder at {} to move",
            old.display()
        )));
    }
    let j = Journal {
        source: old.to_path_buf(),
        project_id: m.project_id.clone(),
        id_minted: m.id_minted,
        phase: Phase::Copying,
        kept: None,
        decision,
        // Nothing is copied yet, so nothing in the runtime folder is a copy
        // that [`remove_copied`] may remove.
        manifest: Vec::new(),
    };
    write_journal(&m.layout, &j)?;
    Ok(j)
}

/// Copies the old folder into the runtime folder (phase `copied`), unless
/// the move is past that; for `decision`, when a person's is what copies it.
fn copy(
    m: &LegacyMove,
    old: &Path,
    j: &mut Journal,
    decision: Option<Decision>,
) -> Result<(), StoreError> {
    if !matches!(j.phase, Phase::Copying | Phase::Copied) {
        return Ok(());
    }
    if !old.is_dir() {
        return Err(StoreError::Invalid(format!(
            "the move journal in {} says the old runtime folder {} is still being copied, but it is gone; put it back and open the project again",
            m.layout.dir().display(),
            old.display()
        )));
    }
    // Before the rename the source is the truth: the manifest is
    // rebuilt and the copy made again. What an earlier copy brought goes
    // first, while the journal still lists it: it may be another folder's.
    // A finished copy of another folder that no decision made is set aside:
    // that folder's disk may be gone for good.
    if j.phase == Phase::Copied && j.source != old && j.decision.is_none() {
        set_aside(&m.layout, &j.manifest)?;
    }
    clear_copies(&m.layout, j)?;
    let manifest = manifest_of(old)?;
    // Before the journal lists them as this move's copies.
    refuse_taken(old, &m.layout, &manifest)?;
    j.source = old.to_path_buf();
    j.manifest = manifest;
    j.phase = Phase::Copying;
    j.decision = decision;
    write_journal(&m.layout, j)?;
    if let Err(e) = copy_into_runtime(old, &m.layout, &j.manifest) {
        // The person may now put files of their own at these names. A clean-up
        // that fails leaves the list, for the next try.
        let _ = clear_copies(&m.layout, j);
        return Err(e);
    }
    j.phase = Phase::Copied;
    write_journal(&m.layout, j)?;
    #[cfg(feature = "test-support")]
    if testing::failing(FailPoint::AfterCopy) {
        return Err(StoreError::Invalid("simulated crash after the copy".into()));
    }
    Ok(())
}

/// Moves what an earlier copy made into a kept folder of its own.
fn set_aside(layout: &RuntimeLayout, manifest: &[ManifestEntry]) -> Result<(), StoreError> {
    // The store under its own name: the manifest may have it in other letters.
    let aside = set_store_aside(layout)?;
    for e in manifest {
        let from = layout.dir().join(&e.path);
        if !plainly_copied(layout, &e.path) || !from.exists() {
            continue;
        }
        let to = aside.join(&e.path);
        if let Some(parent) = to.parent() {
            private_dirs(&aside, parent)?;
        }
        std::fs::rename(&from, &to).map_err(io(format!("cannot move {}", from.display())))?;
    }
    Ok(())
}

/// Makes a new kept folder and moves the store into it; the folder.
fn set_store_aside(layout: &RuntimeLayout) -> Result<PathBuf, StoreError> {
    let aside = layout.dir().join(free_name(layout)?);
    private_dirs(layout.dir(), &aside)?;
    for name in store_files() {
        let from = layout.dir().join(&name);
        if from.exists() {
            std::fs::rename(&from, aside.join(&name))
                .map_err(io(format!("cannot move {}", from.display())))?;
        }
    }
    Ok(aside)
}

/// The store's files, its side files first: SQLite would read a left-over
/// WAL into the next copy.
fn store_files() -> [String; 4] {
    let db = database();
    [
        format!("{db}-wal"),
        format!("{db}-shm"),
        format!("{db}-journal"),
        db,
    ]
}

/// Takes what an earlier copy made out of the runtime folder, and then off
/// the journal's list: what is at those names later is not this move's.
fn clear_copies(layout: &RuntimeLayout, j: &mut Journal) -> Result<(), StoreError> {
    // None was there when the copy was made ([`refuse_taken`]), so this
    // store came after it, for a decision whose entry is not in it.
    let made_later = j.phase == Phase::Copied && j.decision.is_some() && !j.had_database();
    if made_later && layout.state_db().exists() {
        set_store_aside(layout)?;
    }
    remove_copied(layout, &j.manifest)?;
    j.manifest.clear();
    j.phase = Phase::Copying;
    write_journal(layout, j)
}

/// Removes the files of `manifest`, and the store only when a database is
/// among them: any other store is not a copy.
fn remove_copied(layout: &RuntimeLayout, manifest: &[ManifestEntry]) -> Result<(), StoreError> {
    if manifest.iter().any(|e| is_database(&e.path)) {
        for name in store_files() {
            remove_if_there(&layout.dir().join(name))?;
        }
    }
    for e in manifest {
        if plainly_copied(layout, &e.path) {
            remove_if_there(&layout.dir().join(&e.path))?;
        }
    }
    Ok(())
}

fn remove_if_there(path: &Path) -> Result<(), StoreError> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    match std::fs::remove_file(path) {
        // A file where the path has a folder: nothing is at the path.
        Err(e) if !matches!(e.kind(), NotFound | NotADirectory) => Err(StoreError::io(
            format!("cannot remove {}", path.display()),
            e,
        )),
        _ => Ok(()),
    }
}

/// Moves (or resumes moving) the project's legacy folder into the runtime
/// folder; see the module documentation for the phases.
pub fn move_legacy(m: &LegacyMove) -> Result<LegacyMoved, StoreError> {
    let lock = lock_if_there(&legacy_dir(&m.project_root))?;
    move_filled(m, Filled { _lock: lock })
}

/// [`move_legacy`] with the old folder's lock held since [`fill`].
pub fn move_filled(m: &LegacyMove, _held: Filled) -> Result<LegacyMoved, StoreError> {
    let old = legacy_dir(&m.project_root);
    let mut j = begin(m, &old, None)?;
    copy(m, &old, &mut j, None)?;
    if j.phase == Phase::Copied {
        copy_is_final(&m.layout, &mut j)?;
    }
    // The project is another folder now, with an old one of its own. What is
    // kept already of the first stays, and this one is kept beside it.
    if j.phase == Phase::Moving && j.source != old && old.is_dir() {
        let taken = |k: &String| m.layout.dir().join(k).is_dir();
        if j.kept.as_ref().is_some_and(taken) {
            j.kept = Some(free_name(&m.layout)?);
        }
        j.source = old.clone();
        j.manifest = manifest_of(&old)?;
        write_journal(&m.layout, &j)?;
    }
    let name = j.kept.clone().ok_or_else(|| {
        StoreError::Invalid(format!(
            "the move journal in {} names no kept folder",
            m.layout.dir().display()
        ))
    })?;
    let kept = m.layout.dir().join(&name);
    if j.phase == Phase::Moving {
        move_out(&old, &kept, m.copy_always)?;
        #[cfg(feature = "test-support")]
        if testing::failing(FailPoint::AfterRename) {
            return Err(StoreError::Invalid(
                "simulated crash after the rename".into(),
            ));
        }
    }
    Ok(LegacyMoved {
        kept,
        had_database: j.had_database(),
    })
}

/// The first free `legacy-agentic-<today>[-n]` name in the runtime folder.
fn free_name(layout: &RuntimeLayout) -> Result<String, StoreError> {
    let date = jiff::Timestamp::now().strftime("%Y-%m-%d").to_string();
    for n in 1..10_000 {
        let path = layout.legacy_copy(&date, n);
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok(path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default());
        }
    }
    Err(StoreError::Invalid(format!(
        "no free name for the kept folder in {}",
        layout.dir().display()
    )))
}

/// Every regular file under `dir`, relative with `/`, sorted.
fn files_under(dir: &Path) -> Result<Vec<String>, StoreError> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), StoreError> {
        let read = std::fs::read_dir(dir).map_err(io(format!("cannot read {}", dir.display())))?;
        for e in read {
            let e = e.map_err(io(format!("cannot read {}", dir.display())))?;
            let kind = e
                .file_type()
                .map_err(io(format!("cannot read {}", e.path().display())))?;
            if kind.is_dir() {
                walk(base, &e.path(), out)?;
            } else if kind.is_file() {
                let rel = e.path();
                let rel = rel.strip_prefix(base).unwrap_or(&rel);
                let parts: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                out.push(parts.join("/"));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out)?;
    out.sort();
    Ok(out)
}

fn manifest_of(dir: &Path) -> Result<Vec<ManifestEntry>, StoreError> {
    files_under(dir)?
        .into_iter()
        .map(|path| {
            let full = dir.join(&path);
            let sha256 =
                fsx::sha256_file(&full).map_err(io(format!("cannot read {}", full.display())))?;
            Ok(ManifestEntry { path, sha256 })
        })
        .collect()
}

/// Creates every missing folder from `base` down to `dir` with mode 0700.
fn private_dirs(base: &Path, dir: &Path) -> Result<(), StoreError> {
    let rel = dir.strip_prefix(base).unwrap_or(dir);
    let mut at = base.to_path_buf();
    for c in rel.components() {
        at.push(c);
        fsx::ensure_private_dir(&at).map_err(io(format!("cannot create {}", at.display())))?;
    }
    Ok(())
}

/// A runtime-folder name a legacy file may not take, in any letters: a Mac's
/// disk takes `AUDIT-TARGET.KEY` for `audit-target.key` (story 5.47).
fn reserved(layout: &RuntimeLayout, path: &str) -> bool {
    let first = folded(path.split('/').next().unwrap_or(""));
    let own = |p: PathBuf| folded(&name_of(p)) == first;
    own(layout.root_record())
        || own(layout.legacy_journal())
        || own(layout.audit_target_key())
        || RuntimeLayout::is_kept_legacy(&first)
}

/// Whether a legacy file is copied under its own name: not one that stays
/// behind, not the database in any letters, and not the file the Finder
/// leaves in every folder it shows.
fn plainly_copied(layout: &RuntimeLayout, path: &str) -> bool {
    let finders = path.rsplit('/').next() == Some(".DS_Store");
    !skipped(path) && !reserved(layout, path) && !is_database(path) && !finders
}

/// Refuses a database that would be read without all of its rows: SQLite
/// finds its log by the database's exact name, and rolls nothing back in a
/// file it only reads.
fn refuse_unread(old: &Path, db: &str, manifest: &[ManifestEntry]) -> Result<(), StoreError> {
    let refuse = |file: &str, why: &str| {
        Err(StoreError::Invalid(format!(
            "the database {db} in the project's old runtime folder {} cannot be moved with all its rows: {file} beside it {why}, then open the project again; the folder is left where it is, untouched",
            old.display()
        )))
    };
    let log = format!("{db}-wal");
    let journal = format!("{db}-journal");
    let listed = |name: &str| manifest.iter().any(|e| e.path == name);
    for e in manifest {
        let file = old.join(&e.path);
        let cannot_read = || format!("cannot read {}", file.display());
        let name = folded(&e.path);
        if name == format!("{}-wal", database()) && e.path != log {
            let rows = std::fs::metadata(&file).map_err(io(cannot_read()))?.len() > 0;
            // Where the disk takes the two names for one, SQLite finds it.
            let found = old.join(&log).exists() && !listed(&log);
            if rows && !found {
                let what = if listed(&log) {
                    "Move it out of the folder".into()
                } else {
                    format!("Rename it to that if it belongs to {db}, or move it out of the folder")
                };
                return refuse(
                    &e.path,
                    &format!("holds rows, but SQLite looks for {log}. {what}"),
                );
            }
        }
        if name == format!("{}-journal", database()) {
            let mut first = [0u8; 1];
            let read = File::open(&file)
                .and_then(|mut f| f.read(&mut first))
                .map_err(io(cannot_read()))?;
            // SQLite zeroes the header of a journal it is done with.
            if read > 0 && first[0] != 0 {
                let what = if e.path == journal {
                    "Open the project once with the older app, which finishes it".into()
                } else if listed(&journal) {
                    "Move it out of the folder".into()
                } else {
                    format!(
                        "Rename it to {journal} if it belongs to {db}, or move it out of the folder"
                    )
                };
                return refuse(&e.path, &format!("says that a write was cut short. {what}"));
            }
        }
    }
    Ok(())
}

/// Refuses a move that would copy a file over one the runtime folder already
/// has, any store there included (AD-32), or whose database is not known or
/// not whole.
fn refuse_taken(
    old: &Path,
    layout: &RuntimeLayout,
    manifest: &[ManifestEntry],
) -> Result<(), StoreError> {
    for name in store_files() {
        let there = layout.dir().join(name);
        if std::fs::symlink_metadata(&there).is_ok() {
            return Err(StoreError::Invalid(format!(
                "the project has both an old runtime folder in the project ({}) and runtime state at {}, which this app did not move there; neither is changed. Keep the one you want: move the other out of the way, then open the project again",
                old.display(),
                there.display()
            )));
        }
    }
    if let Some(db) = database_in(old, manifest)? {
        refuse_unread(old, &db.path, manifest)?;
    }
    for e in manifest.iter().filter(|e| plainly_copied(layout, &e.path)) {
        let dst = layout.dir().join(&e.path);
        if std::fs::symlink_metadata(&dst).is_ok() {
            return Err(taken(old, &dst));
        }
        // A file, or a link to nothing, where the old folder has a folder.
        let folders = dst.ancestors().skip(1);
        for at in folders.take_while(|at| *at != layout.dir()) {
            if std::fs::symlink_metadata(at).is_ok() && !at.is_dir() {
                return Err(taken(old, at));
            }
        }
    }
    Ok(())
}

fn taken(old: &Path, dst: &Path) -> StoreError {
    StoreError::Invalid(format!(
        "{} is already there, perhaps in other upper and lower case letters, so what has that name in the project's old runtime folder {} is not copied over it; the old folder is left where it is, untouched. Rename one of the two, then open the project again",
        dst.display(),
        old.display()
    ))
}

/// Copies the legacy files the runtime folder takes, each checked, and none
/// over a file that is there: whether a name is taken, the disk says.
fn copy_into_runtime(
    old: &Path,
    layout: &RuntimeLayout,
    manifest: &[ManifestEntry],
) -> Result<(), StoreError> {
    if let Some(db) = database_in(old, manifest)? {
        vacuum_into(&old.join(&db.path), &layout.state_db())?;
    }
    for e in manifest {
        if !plainly_copied(layout, &e.path) {
            continue;
        }
        let src = old.join(&e.path);
        let dst = layout.dir().join(&e.path);
        if let Some(parent) = dst.parent() {
            private_dirs(layout.dir(), parent)?;
        }
        match fsx::create_private_file(&dst) {
            // Nothing was there before the copy: another file of the old
            // folder has the name on this disk.
            Err(io) if io.kind() == std::io::ErrorKind::AlreadyExists => {
                let same =
                    |o: &&ManifestEntry| o.path != e.path && folded(&o.path) == folded(&e.path);
                let other = manifest.iter().find(same).map(|o| o.path.as_str());
                return Err(StoreError::Invalid(format!(
                    "the project's old runtime folder {} holds both {} and {}, which are one name on the disk of {}; the old folder is left where it is, untouched. Rename one of the two in the old folder, then open the project again",
                    old.display(),
                    e.path,
                    other.unwrap_or("another file"),
                    layout.dir().display()
                )));
            }
            made => made.map_err(io(format!("cannot create {}", dst.display())))?,
        };
        copy_checked(old, &src, &dst, e)?;
    }
    Ok(())
}

/// Stream-copies one file and checks the written bytes against the manifest.
fn copy_checked(old: &Path, src: &Path, dst: &Path, e: &ManifestEntry) -> Result<(), StoreError> {
    fsx::stream_copy(src, dst).map_err(io(format!(
        "cannot copy {} to {}",
        src.display(),
        dst.display()
    )))?;
    #[cfg(feature = "test-support")]
    if testing::failing(FailPoint::CorruptCopy) {
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(dst)
            .map_err(io(format!("cannot open {}", dst.display())))?;
        f.write_all(b"!")
            .map_err(io(format!("cannot write {}", dst.display())))?;
    }
    let got = fsx::sha256_file(dst).map_err(io(format!("cannot read {}", dst.display())))?;
    if got != e.sha256 && !unstable(&e.path) {
        return Err(StoreError::LegacyUnverified {
            dir: old.to_path_buf(),
            file: e.path.clone(),
        });
    }
    Ok(())
}

/// `VACUUM INTO` the runtime store from the legacy database, read through a
/// read-only connection; an earlier copy is gone ([`remove_copied`]).
fn vacuum_into(src: &Path, dst: &Path) -> Result<(), StoreError> {
    fsx::create_private_file(dst).map_err(io(format!("cannot create {}", dst.display())))?;
    let target = dst
        .to_str()
        .ok_or_else(|| StoreError::Invalid(format!("{} is not UTF-8", dst.display())))?;
    let result = crate::open_read_only(src)
        .and_then(|c| c.execute("VACUUM INTO ?1", params![target]).map(drop));
    if let Err(e) = result {
        let _ = std::fs::remove_file(dst);
        return Err(e.into());
    }
    Ok(())
}

/// The old folder leaves the project as `kept`: by a rename, or by a copy
/// checked against the folder as it is now, after which the project's copy
/// is removed. Not against the journal's manifest: a stop may lie between.
fn move_out(old: &Path, kept: &Path, copy_always: bool) -> Result<(), StoreError> {
    if !old.is_dir() {
        if kept.is_dir() {
            return Ok(());
        }
        return Err(StoreError::Invalid(format!(
            "the old runtime folder {} and its kept copy {} are both gone",
            old.display(),
            kept.display()
        )));
    }
    if !copy_always && std::fs::rename(old, kept).is_ok() {
        return private_tree(kept);
    }
    private_dirs(kept.parent().unwrap_or(kept), kept)?;
    let manifest = manifest_of(old)?;
    for e in &manifest {
        let src = old.join(&e.path);
        let dst = kept.join(&e.path);
        if let Some(parent) = dst.parent() {
            private_dirs(kept, parent)?;
        }
        copy_checked(old, &src, &dst, e)?;
    }
    // Files that appeared since the manifest (SQLite side files) go too.
    for path in files_under(old)? {
        if !manifest.iter().any(|e| e.path == path) {
            let dst = kept.join(&path);
            if let Some(parent) = dst.parent() {
                private_dirs(kept, parent)?;
            }
            fsx::stream_copy(&old.join(&path), &dst)
                .map_err(io(format!("cannot copy {}", old.join(&path).display())))?;
        }
    }
    // Once more, now that all are written: where this disk takes two of the
    // names for one, the later copy went over the earlier.
    for e in manifest.iter().filter(|e| !unstable(&e.path)) {
        let dst = kept.join(&e.path);
        let got = fsx::sha256_file(&dst).map_err(io(format!("cannot read {}", dst.display())))?;
        if got != e.sha256 {
            return Err(StoreError::Invalid(format!(
                "the project's old runtime folder {} could not be kept whole: the copy of {} was written over, because another file there has the same name but for its letters; the old folder is left where it is, untouched. Rename one of the two, then open the project again",
                old.display(),
                e.path
            )));
        }
    }
    #[cfg(feature = "test-support")]
    testing::note_kept_copy();
    std::fs::remove_dir_all(old).map_err(io(format!("cannot remove {}", old.display())))
}

/// Folders 0700 and files 0600 under (and including) `dir`.
fn private_tree(dir: &Path) -> Result<(), StoreError> {
    fsx::make_private(dir, true)
        .map_err(io(format!("cannot set the mode of {}", dir.display())))?;
    let read = std::fs::read_dir(dir).map_err(io(format!("cannot read {}", dir.display())))?;
    for e in read.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            private_tree(&e.path())?;
        } else if kind.is_file() {
            fsx::make_private(&e.path(), false)
                .map_err(io(format!("cannot set the mode of {}", e.path().display())))?;
        }
    }
    Ok(())
}

/// Where a test stops or spoils a move (`test-support` only).
#[cfg(feature = "test-support")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailPoint {
    /// After every file was copied and checked, before the name is chosen.
    AfterCopy,
    /// After the old folder left the project, before the id is written.
    AfterRename,
    /// Each copied file is changed before it is checked.
    CorruptCopy,
}

/// Fail points and probes for tests (`test-support` only; one process per
/// test under nextest).
#[cfg(feature = "test-support")]
pub mod testing {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::FailPoint;

    static FAIL: Mutex<Option<FailPoint>> = Mutex::new(None);
    static KEPT_COPY: AtomicBool = AtomicBool::new(false);

    /// Stops or spoils the next moves at `point`.
    pub fn fail_at(point: Option<FailPoint>) {
        if let Ok(mut f) = FAIL.lock() {
            *f = point;
        }
    }

    pub(super) fn failing(point: FailPoint) -> bool {
        FAIL.lock().is_ok_and(|f| *f == Some(point))
    }

    pub(super) fn note_kept_copy() {
        KEPT_COPY.store(true, Ordering::SeqCst);
    }

    /// True once a move took the copy path for the kept folder.
    pub fn copied_kept_folder() -> bool {
        KEPT_COPY.load(Ordering::SeqCst)
    }
}
