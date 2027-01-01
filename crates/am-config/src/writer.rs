//! The config writer (AD-16, R3, story 1.8): the only code that writes
//! project config files.
//!
//! A [`ConfigEdit`] names one existing config file by its project-relative
//! path and a list of [`EditOp`]s on its parsed tree (and, for a seat or a
//! skill, an optional new Markdown body; without one the body is kept byte
//! for byte). The writer emits the result canonically (see `canon`), checks
//! that the change adds no error the project did not already have, and then
//! follows
//! AD-16's apply order through the [`ConfigHistory`] port:
//!
//! 1. commit an intent row (file, old and new sha256, both byte strings, the
//!    diff);
//! 2. write `.<name>.am-tmp` beside the file, keep the file's mode, fsync,
//!    rename over the file, fsync the folder;
//! 3. commit the History entry with its audit entry.
//!
//! [`ConfigWriter::undo`] writes an entry's before-bytes back, refused when
//! the file changed since that entry; [`ConfigWriter::restore`] writes an
//! older entry's after-bytes back. Both are new History entries naming the
//! entry they act on. Every write is refused while the file holds a
//! secret-looking value, so no key reaches History (the owner removes it by
//! hand), and a path must name each folder and file by its exact spelling. [`ConfigWriter::reconcile`] runs at startup: an intent
//! whose file holds its new bytes is completed, any other is dropped; stale
//! temp files are removed when a writer opens. One edit runs at a time. The
//! writer remembers the (file, sha256) of its own writes for the watcher.
//! It never renames a config file; it deletes one only in a migration
//! (below) and, for a person, a seat's file (story 5.10, `writer/seats.rs`);
//! and it makes a new one only through a [`ConfigCreate`], a [`NewSeat`] or
//! the Undo of a seat's removal.
//!
//! [`ConfigWriter::create`] (a [`ConfigCreate`], story 2.1, AD-16) writes a
//! new config file through the same intent and commit, under
//! `HistoryKind::Create`, placed without replacing anything: the temp file
//! is fsynced, hard-linked to the final name (`std::fs::hard_link` fails
//! when the name exists, so a file that appeared meanwhile refuses the
//! create and stays as it is), removed, and the folder is fsynced. Missing
//! parent folders inside the project are created. A volume that refuses
//! hard links refuses the create in words, and Undo of a create is refused
//! in words but for a seat's (story 5.10). A write may carry
//! [`AuditNote`]s ([`ConfigWriter::apply_with_audit`], `ConfigCreate.audit`):
//! the History port writes them with the commit (AD-15, AD-25).
//!
//! [`ConfigWriter::assign_identity`] (a [`ConfigIdentityAssign`], story 1.13,
//! AD-32) is the one write that does not emit canonically: it inserts a
//! single `project_id: <id>` line directly after `schema_version` and leaves
//! every other byte of `company.yaml` as it was (comments, key order, blank
//! lines and line endings), through the same intent, rename and commit, so
//! `reconcile` settles a crash after the rename. It commits History and its
//! audit only, never an approved grant set (AD-16).
//!
//! Story 2.13 (AD-15 *Migrate*, AD-16): [`ConfigWriter::apply_migration`]
//! applies a [`ConfigMigration`]: its Account renames (one `migration`
//! entry per file) and then the removal of the old `models/accounts.yaml`,
//! as a `removal` entry whose intent
//! is committed before the unlink (reconcile treats an absent file as
//! written). [`ConfigWriter::restore_legacy_accounts`] puts that file back
//! byte for byte from a backup (the card's *Put the old file back…*), as a
//! `create`. Both are for the owner only, and only in a project.
//!
//! Story 1.10 (AD-7): the owner's accept of migration offers (see `migrate`)
//! writes every offered file as one `migration` entry each through the same
//! sequence, after one check of the whole migrated project; it is refused
//! before any write when a file changed since it was offered.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use am_domain::widening::{Widening, WideningConsent};
use am_domain::{
    Actor, AuditNote, ConfigHistory, HistoryEntry, HistoryError, HistoryKind, NewIntent,
    PendingIntent,
};
use sha2::{Digest, Sha256};

use crate::account_migration::{ConfigMigration, MigrationStep, plan_renames};
use crate::widening::Patch;

mod guard;
mod identity;
mod seats;
use crate::canon::{self, FileKind};
use crate::department::ImportWrite;
use crate::finding::Report;
use crate::migrate::{self, MigrationOffer};
use crate::user_accounts::{LEGACY_ACCOUNTS_FILE, USER_ACCOUNTS_FILE};
use crate::{
    FOLDERS, Finding, LoadError, LoadOptions, MODEL_FILES, Severity, checks, linediff, load_exact,
    load_full,
};
pub(crate) use guard::classify_project;
pub(crate) use guard::note as widened_note;
pub use identity::ConfigIdentityDecision;
pub use seats::{NewSeat, NewSeatModel};

/// One change to a file's tree. A path names mapping keys, and list items by
/// their number from 0 (`["teams", "1", "name"]`).
#[derive(Debug, Clone, PartialEq)]
pub enum EditOp {
    /// Sets the value at `path`, creating missing mappings on the way; a list
    /// item one past the end is appended.
    Set {
        path: Vec<String>,
        value: serde_json::Value,
    },
    /// Removes the key or list item at `path`.
    Remove { path: Vec<String> },
}

/// One edit of one existing config file. Epic 4's typed patch compiles down
/// to these ops.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigEdit {
    /// Project-relative path with forward slashes, e.g. `seats/alpha.md`.
    pub file: String,
    pub ops: Vec<EditOp>,
    /// A seat's or skill's new Markdown body; `None` keeps it byte for byte.
    pub body: Option<String>,
}

/// One new config file (story 2.1, AD-16): placed only when nothing stands
/// at its name, never over a file. It carries the same intent, History and
/// audit as a [`ConfigEdit`], as a `create` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigCreate {
    /// Project-relative path with forward slashes, e.g. `models/accounts.yaml`.
    pub file: String,
    /// The file's content; it is written canonically.
    pub bytes: Vec<u8>,
    /// Audit entries written with the commit of the create (AD-15, AD-25).
    pub audit: Vec<AuditNote>,
}

/// The System mint of a missing `project_id` (AD-32): one line inserted in
/// `company.yaml` after `schema_version`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigIdentityAssign {
    /// The project id (UUIDv7, lowercase hyphenated).
    pub project_id: String,
}

/// Where a test stops a write as a crash would (`test-support` only).
#[cfg(feature = "test-support")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailPoint {
    /// After the intent and the temp file, before the rename (for a
    /// create: before the file is placed).
    BeforeRename,
    /// After the rename (for a create: after the file is placed), before
    /// History is committed.
    AfterRename,
    /// A create's hard link is refused, as on a volume without hard links.
    NoHardLinks,
}

/// Why a write was refused or did not finish.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("refused: {file}: {reason}")]
    BadPath { file: String, reason: String },
    /// Story 3.3, owner condition 3 (AD-15): an agent (a seat inside a
    /// step, or the Assistant) has no config path; only the owner's own
    /// commands write config, so a cap can never be raised by an agent.
    #[error(
        "refused: {actor} cannot change the project's config: only your own commands write config files (AD-15), and nothing was written"
    )]
    AgentWrite { actor: String },
    #[error("refused: {file} cannot be edited because {reason}; fix the file first")]
    NotEditable { file: String, reason: String },
    #[error("refused: {0}")]
    BadEdit(String),
    #[error("refused: the change would leave the project invalid:\n{}", Lines(.findings))]
    Invalid {
        file: String,
        findings: Vec<Finding>,
    },
    #[error("refused: {0}")]
    NoChange(String),
    /// Story 1.9: the session refuses the app's own write while a config
    /// file on disk differs from the accepted bytes (an outside change not
    /// yet reloaded), so the write never takes that change in silently. The
    /// writer gives the same refusal when a file changed on disk after a
    /// write (edit, Undo, Restore or identity) read it and before it is
    /// written; a migration accept reports it as `ChangedSince`.
    #[error(
        "refused: {} changed on disk outside the app; Reload (or undo that change) first, then try again",
        .files.join(", ")
    )]
    ChangedOnDisk { files: Vec<String> },
    /// The file no longer holds the bytes an Undo's entry wrote, or (story
    /// 1.10, `entry` empty) the bytes it held when a migration was offered.
    #[error("{}", changed_since(.file, .entry))]
    ChangedSince { file: String, entry: String },
    /// Story 1.10 (AD-7): a migration is accepted only by the owner.
    #[error(
        "refused: only the owner accepts a config migration (AD-7); {actor} cannot, and nothing was written"
    )]
    NotOwner { actor: String },
    /// Story 1.10: a migration accept stopped part-way (a file changed, an
    /// I/O or History error). `migrated` were written, each with its History
    /// entry; `file` was written too when `written` (a failure after its
    /// rename: its entry is recorded by `reconcile` at the next start); the
    /// rest were not.
    #[error("{}", stopped_words(.file, .migrated, *.written, .cause))]
    MigrationStopped {
        file: String,
        migrated: Vec<String>,
        written: bool,
        cause: Box<WriteError>,
    },
    /// Story 5.33 (AD-7, AD-16): an accept of migrations did not finish at
    /// `file`, and the files it had written were put back, last one first,
    /// each with one more History entry. `left`: the files that were not,
    /// the first that could not be and then each one before it; empty when
    /// every file is as it was.
    #[error("{}", put_back_words(.file, .cause, .left))]
    MigrationPutBack {
        file: String,
        cause: Box<WriteError>,
        left: Vec<NotPutBack>,
    },
    /// Story 1.10: an empty accept while no config file is older.
    #[error(
        "refused: there is nothing to migrate; every config file is at the schema_version this app reads"
    )]
    NothingToMigrate {},
    #[error(
        "refused: {file} holds a secret-looking value (line {}); remove it by hand first, then make the change (keys live in the Keychain; reference an Account instead), so that no key is ever kept in History",
        Joined(.lines)
    )]
    Secret { file: String, lines: Vec<u32> },
    /// Story 4.17 (AD-15): the write widens what the project may do, and
    /// carries no confirmation of exactly these widenings.
    #[error(
        "refused: this change widens what the project may do, and needs your confirmation of exactly that; nothing was written:\n{}",
        Widened(.widenings)
    )]
    Widening { widenings: Vec<Widening> },
    /// Story 4.11b: an import's apply stopped part-way (a file changed, an
    /// I/O or History error) after every check passed: `written` were
    /// written, each with its History entry; the rest were not.
    #[error(
        "the import stopped at {file}: {cause}; already written, each with its History entry: {}. Apply the same import again (it asks you to confirm again): it writes only what is still missing. If the files written leave the project with errors, that apply is refused until they are fixed; an edited file can be undone from its History entry, and a created file removed by hand",
        .written.join(", ")
    )]
    ImportStopped {
        file: String,
        written: Vec<String>,
        cause: Box<WriteError>,
    },
    #[error("refused: there is no History entry {0}")]
    UnknownEntry(String),
    #[error("the write stopped: {0}")]
    Interrupted(String),
    #[error("{context}: {source}")]
    Io {
        context: String,
        source: std::io::Error,
    },
    #[error(transparent)]
    History(#[from] HistoryError),
}

/// Story 5.33: a file an unfinished accept wrote and did not put back.
#[derive(Debug)]
pub struct NotPutBack {
    pub file: String,
    pub why: NotPutBackWhy,
}

/// Why a file was not put back.
#[derive(Debug)]
pub enum NotPutBackWhy {
    /// Somebody saved (or removed) it meanwhile; that is never written over.
    SavedSince,
    /// The write was refused; the file holds the accepted migration.
    Refused { cause: Box<WriteError> },
    /// Putting back stopped at `file` before it reached this one, which
    /// holds the accepted migration.
    StoppedAt { file: String },
}

/// The words of [`WriteError::MigrationPutBack`].
fn put_back_words(file: &str, cause: &WriteError, left: &[NotPutBack]) -> String {
    if left.is_empty() {
        return format!("the update stopped at {file}: {cause}; every file is as it was");
    }
    let list: Vec<String> = left
        .iter()
        .map(|l| match &l.why {
            NotPutBackWhy::SavedSince => {
                format!("{} was saved meanwhile and is kept as saved", l.file)
            }
            NotPutBackWhy::Refused { cause } => {
                format!("{} could not be put back: {cause}", l.file)
            }
            NotPutBackWhy::StoppedAt { file } => {
                format!("{} was not reached after {file}", l.file)
            }
        })
        .collect();
    format!(
        "the update stopped at {file}: {cause}; not put back: {}",
        list.join("; ")
    )
}

/// A file the accept wrote: its migration entry (none when History did not
/// take it), and the bytes it held and holds.
struct Stepped {
    file: String,
    entry: Option<String>,
    before: Vec<u8>,
    after: Vec<u8>,
}

/// The words of [`WriteError::MigrationStopped`].
fn stopped_words(file: &str, migrated: &[String], written: bool, cause: &WriteError) -> String {
    let mut all = migrated.to_vec();
    if written {
        all.push(file.to_string());
    }
    let note = match (written, migrated.is_empty()) {
        (true, true) => format!("{file}'s History entry is recorded at the next start"),
        (true, false) => format!(
            "{file}'s History entry is recorded at the next start; each other file has its entry"
        ),
        (false, _) => "each has its History entry".to_string(),
    };
    format!(
        "stopped at {file}: {cause}; already migrated: {} ({note}); ask for the migration offers again for the rest",
        all.join(", ")
    )
}

/// The refusal of an accept that would leave older files behind.
fn left_behind(why: &[String]) -> WriteError {
    WriteError::BadEdit(format!(
        "the accept would leave config files at an older schema_version, so nothing was migrated:\n- {}",
        why.join("\n- ")
    ))
}

/// Story 5.33 (AD-7): files from an earlier version are updated together, by
/// the accept alone. An undo or a restore of one of them would step it past
/// the others: `tools.yaml` would lose hosts that no seat was given.
fn refuse_lone_update(file: &str, now: &[u8], then: &[u8]) -> Result<(), WriteError> {
    if migrate::updates(file, now, then) {
        return Err(WriteError::BadEdit(format!(
            "{file}: this would change its version alone, while the project's files are updated together; accept the project's update instead"
        )));
    }
    Ok(())
}

/// The words of [`WriteError::ChangedSince`].
fn changed_since(file: &str, entry: &str) -> String {
    if entry.is_empty() {
        format!(
            "refused: {file} changed on disk since the migration was offered, so it was not overwritten; ask for the migration offers again and review the new diff"
        )
    } else {
        format!(
            "refused: {file} changed since this entry ({entry}), so undoing it would lose the later change; restore an entry instead"
        )
    }
}

/// Findings, one per line block.
struct Lines<'f>(&'f [Finding]);

impl fmt::Display for Lines<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, finding) in self.0.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{finding}")?;
        }
        Ok(())
    }
}

fn io(context: String) -> impl FnOnce(std::io::Error) -> WriteError {
    move |source| WriteError::Io { context, source }
}

/// What [`ConfigWriter::reconcile`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconcileReport {
    /// Intents whose file held the new bytes, now History entries.
    pub completed: Vec<HistoryEntry>,
    /// Ids of intents whose file was never written.
    pub dropped: Vec<String>,
    /// Files a stopped removal left aside that could not be put back when
    /// the writer was opened: where each is and what to do, in words.
    pub left_aside: Vec<String>,
}

/// Widenings, one sentence per line.
struct Widened<'w>(&'w [Widening]);

impl fmt::Display for Widened<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<String> = self.0.iter().map(|w| format!("- {}", w.sentence)).collect();
        f.write_str(&lines.join("\n"))
    }
}

/// Line numbers, comma-separated.
struct Joined<'l>(&'l [u32]);

impl fmt::Display for Joined<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let words: Vec<String> = self.0.iter().map(u32::to_string).collect();
        f.write_str(&words.join(", "))
    }
}

/// The lines of `bytes` (the config file `file` as it is now) that hold a
/// secret-looking value, as the validator detects one: a key-shaped text on
/// any line, or a secret-named key holding a value. Story 12.49: a model's
/// name that is shaped as a key is one too. The validator does not say so,
/// as a project approved with such a name goes on.
pub(crate) fn secret_lines(file: &str, bytes: &[u8]) -> Vec<u32> {
    secret_lines_of(canon::kind_of(file), file, bytes)
}

/// [`secret_lines`] for a file of `kind`.
fn secret_lines_of(kind: Option<FileKind>, file: &str, bytes: &[u8]) -> Vec<u32> {
    let text = String::from_utf8_lossy(bytes);
    let mut rep = Report::new(file);
    checks::text_secrets(&mut rep, &text, 1);
    let mut models = Vec::new();
    if let Some(kind) = kind
        && let Ok(doc) = canon::parse(kind, &text)
    {
        // A Markdown file's frontmatter starts on line 2.
        let offset = u32::from(kind.markdown());
        let mut tree_rep = Report::new(file);
        checks::secrets(&mut tree_rep, &doc.tree);
        rep.findings
            .extend(tree_rep.findings.into_iter().map(|mut f| {
                f.line += offset;
                f
            }));
        models = crate::key_models::in_tree(kind, file, &doc.tree);
    }
    let mut lines: Vec<u32> = rep.findings.iter().map(|f| f.line).collect();
    lines.extend(models.iter().map(|m| m.line));
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// How many of its own writes the writer remembers for the watcher.
const OWN_WRITES: usize = 1024;
const TMP_SUFFIX: &str = ".am-tmp";

/// A file a removal holds while it compares it: `.<name>.am-removing`.
const ASIDE_SUFFIX: &str = ".am-removing";

/// Deletes the file at `path` (`file` in the project) only while it holds
/// `before`: it is taken from its name first, so nothing saved there since
/// the last read is lost. Bytes that differ go back under the name.
fn take_away(
    path: &Path,
    file: &str,
    before: &[u8],
    gap: Option<&PutBackHook>,
) -> Result<(), WriteError> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let aside = path.with_file_name(format!(".{name}{ASIDE_SUFFIX}"));
    if std::fs::symlink_metadata(&aside).is_ok() {
        return Err(WriteError::Io {
            context: format!(
                "cannot remove {file}: an earlier removal left {} beside it; move that file away first",
                aside.display()
            ),
            source: std::io::ErrorKind::AlreadyExists.into(),
        });
    }
    std::fs::rename(path, &aside).map_err(io(format!("cannot remove {file}")))?;
    let same = std::fs::symlink_metadata(&aside).is_ok_and(|m| m.is_file())
        && std::fs::read(&aside).is_ok_and(|now| now == before);
    if same {
        return std::fs::remove_file(&aside).map_err(|e| {
            let context = match bring_back(&aside, path, gap) {
                Ok(()) => format!("cannot remove {file}"),
                Err(_) => format!("cannot remove {file}; {}", kept_aside(&aside, file)),
            };
            io(context)(e)
        });
    }
    bring_back(&aside, path, gap).map_err(io(format!(
        "{file} changed while it was removed, so it was not deleted; {}",
        kept_aside(&aside, file)
    )))?;
    Err(WriteError::ChangedOnDisk {
        files: vec![file.to_string()],
    })
}

/// Gives the file at `aside` its name `path` back, never replacing a file:
/// by a hard link alone. When the name is taken, or the volume has no hard
/// links, nothing is written and the file stays aside; the caller says so
/// ([`kept_aside`]). `gap` is set by tests only: it runs in place of the
/// link, which then fails as on such a volume.
fn bring_back(aside: &Path, path: &Path, gap: Option<&PutBackHook>) -> std::io::Result<()> {
    if let Some(gap) = gap {
        gap();
        return Err(std::io::ErrorKind::Unsupported.into());
    }
    std::fs::hard_link(aside, path)?;
    std::fs::remove_file(aside)
}

/// Where a file that did not go back to `file` is, and what to do with it.
fn kept_aside(aside: &Path, file: &str) -> String {
    format!(
        "it is kept as {}: move it back to {file} unless a newer file stands there, or delete it",
        aside.display()
    )
}

/// The test-only hook of [`bring_back`].
type PutBackHook = dyn Fn() + Send + Sync;

/// The argument of an [`AuditNote`] whose value says in words what the
/// change did beyond the file (story 4.52: what became of a removed
/// Account's key). The words also open the text of its History entry's diff.
pub const SAID: &str = "said";

/// The sha256 of `bytes` as 64 lowercase hex characters: the hash the
/// writer, History and the `accounts migrate` backup compare.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The project's config writer. Build one per open project; or, with
/// [`ConfigWriter::for_user_accounts`], the writer of this Mac's user
/// Accounts file (story 2.12).
pub struct ConfigWriter {
    root: PathBuf,
    /// The writer of the user Accounts file: `root` is the app data dir and
    /// `accounts.yaml` the one file it writes (AD-17).
    user: bool,
    /// What [`ConfigWriter::open`] could not put back, in words.
    left_aside: Vec<String>,
    history: Arc<dyn ConfigHistory>,
    /// Runs each intent, write and commit sequence alone.
    serial: Mutex<()>,
    own: Mutex<VecDeque<(String, String)>>,
    /// The Accounts whose calls stay on this Mac, for the guard's
    /// classification (story 5.5b, DR-400), read at each write; none unless
    /// [`ConfigWriter::with_local_accounts`] names them.
    local_accounts: Option<LocalAccounts>,
    /// The other projects this Mac has opened (story 5.19, DR-058), for the
    /// checks of a change; none unless [`ConfigWriter::with_recent_roots`].
    recent_roots: Vec<PathBuf>,
    #[cfg(feature = "test-support")]
    fail: Mutex<Option<FailPoint>>,
    #[cfg(feature = "test-support")]
    after_classify: Mutex<Option<ClassifyHook>>,
    #[cfg(feature = "test-support")]
    before_removal: Mutex<Option<ClassifyHook>>,
    #[cfg(feature = "test-support")]
    before_put_back: Mutex<Option<ClassifyHook>>,
}

/// How a write's intent is opened.
enum Begun<'a> {
    Plain,
    /// Bound to a person's apply of the Proposal named (story 4.33b).
    Proposal(Actor, &'a str),
    /// With the audit entries of a person's decision, and what runs after
    /// they stand and before the file changes (story 5.19).
    Decided(Vec<AuditNote>, &'a mut dyn FnMut() -> Result<(), String>),
}

/// The ids of the Accounts whose calls stay on this Mac now.
pub type LocalAccounts = Arc<dyn Fn() -> BTreeSet<String> + Send + Sync>;

/// The test-only hook run right after the guard classified a write.
#[cfg(feature = "test-support")]
type ClassifyHook = Arc<dyn Fn() + Send + Sync>;

impl ConfigWriter {
    /// A writer for the project at `root`; removes temp files a crashed
    /// write left in the config folders.
    pub fn open(root: &Path, history: Arc<dyn ConfigHistory>) -> Result<ConfigWriter, WriteError> {
        if !root.is_dir() {
            return Err(WriteError::BadPath {
                file: root.display().to_string(),
                reason: "there is no project folder here".into(),
            });
        }
        let mut left_aside = Vec::new();
        for dir in config_dirs(root) {
            let Ok(read) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in read.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                // `file_type` does not follow links: a temp-named link goes too.
                let removable = e.file_type().is_ok_and(|t| t.is_file() || t.is_symlink());
                if removable && name.starts_with('.') && name.ends_with(TMP_SUFFIX) {
                    std::fs::remove_file(e.path())
                        .map_err(io(format!("cannot remove {}", e.path().display())))?;
                }
                // A removal stopped while it held the file: the file goes
                // back, or stays aside and is named by the next reconcile.
                if let Some(file) = name
                    .strip_prefix('.')
                    .and_then(|n| n.strip_suffix(ASIDE_SUFFIX))
                    .filter(|_| removable)
                {
                    let path = dir.join(file);
                    if let Err(why) = bring_back(&e.path(), &path, None) {
                        let file = path.strip_prefix(root).unwrap_or(&path);
                        let file = file.display().to_string();
                        left_aside.push(format!(
                            "a stopped removal of {file} could not put the file back ({why}); {}",
                            kept_aside(&e.path(), &file)
                        ));
                    }
                }
            }
        }
        Ok(ConfigWriter {
            root: root.to_path_buf(),
            user: false,
            left_aside,
            history,
            serial: Mutex::new(()),
            own: Mutex::new(VecDeque::new()),
            local_accounts: None,
            recent_roots: Vec::new(),
            #[cfg(feature = "test-support")]
            fail: Mutex::new(None),
            #[cfg(feature = "test-support")]
            after_classify: Mutex::new(None),
            #[cfg(feature = "test-support")]
            before_removal: Mutex::new(None),
            #[cfg(feature = "test-support")]
            before_put_back: Mutex::new(None),
        })
    }

    /// The writer of this Mac's user Accounts file (story 2.12; AD-16,
    /// AD-17): `app_data` is the app data dir, and `accounts.yaml` in it is
    /// the one file it writes, with the same atomic write, intent, History,
    /// self-write fingerprint and `ConfigCreate` as a project file; any other
    /// name is refused. `history` is the user store's (its guard holds
    /// `user.lock`). Removes a temp file a crashed write left. The file is
    /// written owner-only (0600).
    pub fn for_user_accounts(
        app_data: &Path,
        history: Arc<dyn ConfigHistory>,
    ) -> Result<ConfigWriter, WriteError> {
        if !app_data.is_dir() {
            return Err(WriteError::BadPath {
                file: app_data.display().to_string(),
                reason: "there is no app data folder here".into(),
            });
        }
        let tmp = app_data.join(format!(".{USER_ACCOUNTS_FILE}{TMP_SUFFIX}"));
        if std::fs::symlink_metadata(&tmp).is_ok_and(|m| m.is_file() || m.file_type().is_symlink())
        {
            std::fs::remove_file(&tmp).map_err(io(format!("cannot remove {}", tmp.display())))?;
        }
        Ok(ConfigWriter {
            root: app_data.to_path_buf(),
            user: true,
            left_aside: Vec::new(),
            history,
            serial: Mutex::new(()),
            own: Mutex::new(VecDeque::new()),
            local_accounts: None,
            recent_roots: Vec::new(),
            #[cfg(feature = "test-support")]
            fail: Mutex::new(None),
            #[cfg(feature = "test-support")]
            after_classify: Mutex::new(None),
            #[cfg(feature = "test-support")]
            before_removal: Mutex::new(None),
            #[cfg(feature = "test-support")]
            before_put_back: Mutex::new(None),
        })
    }

    /// This writer, told which Accounts' calls stay on this Mac (story 5.5b,
    /// DR-400): its writes change no Account, so the set holds on both sides
    /// of each. `ids` is asked at each write, as an Account may move
    /// meanwhile. An import stays with the stricter reading.
    pub fn with_local_accounts(mut self, ids: LocalAccounts) -> ConfigWriter {
        self.local_accounts = Some(ids);
        self
    }

    /// This writer, told the roots of the other projects this Mac has opened
    /// (story 5.19, DR-058; AD-30): a change that links a folder of one of
    /// them is refused, as `agentic validate` and every run start refuse it.
    pub fn with_recent_roots(mut self, roots: Vec<PathBuf>) -> ConfigWriter {
        self.recent_roots = roots;
        self
    }

    /// How this writer loads the project to check a change.
    fn load_options(&self) -> LoadOptions {
        LoadOptions {
            recent_roots: self.recent_roots.clone(),
            ..LoadOptions::default()
        }
    }

    /// A plain write's [`Patch`], with this writer's local Accounts.
    fn plain(&self) -> Patch {
        let ids = self
            .local_accounts
            .as_ref()
            .map_or_else(BTreeSet::new, |ids| ids());
        Patch::plain().with_local_accounts(ids.clone(), ids)
    }

    /// The kind of `file` this writer writes: the user Accounts file only
    /// (user mode), or a project's config file.
    fn kind_of(&self, file: &str) -> Option<FileKind> {
        if self.user {
            (file == USER_ACCOUNTS_FILE).then_some(FileKind::Accounts)
        } else {
            canon::kind_of(file)
        }
    }

    /// The refusal of a name this writer does not write.
    fn not_written(&self) -> &'static str {
        if self.user {
            "not the file this writer writes: it writes only this Mac's Accounts file, accounts.yaml"
        } else {
            "not a config file the app writes (company.yaml, tools.yaml, models/, seats/, \
             skills/<id>/SKILL.md, workflows/, tables/, dashboards/, sources/ or schemas/)"
        }
    }

    /// Stops the next writes at `point` as a crash would (tests only).
    #[cfg(feature = "test-support")]
    pub fn fail_at(&self, point: Option<FailPoint>) {
        if let Ok(mut f) = self.fail.lock() {
            *f = point;
        }
    }

    /// Runs `hook` right after the guard classified each next write, before
    /// its intent is built (tests only; story 4.18a, review round 2, L1).
    #[cfg(feature = "test-support")]
    pub fn after_classify(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Ok(mut h) = self.after_classify.lock() {
            *h = hook;
        }
    }

    /// Runs `hook` after a removal's last check of its file, right before
    /// the file is taken from its name (tests only; story 5.10).
    #[cfg(feature = "test-support")]
    pub fn before_removal(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Ok(mut h) = self.before_removal.lock() {
            *h = hook;
        }
    }

    /// Runs `hook` where a changed file would be put back, and refuses the
    /// hard link as a volume without them does (tests only; story 5.10).
    #[cfg(feature = "test-support")]
    pub fn before_put_back(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Ok(mut h) = self.before_put_back.lock() {
            *h = hook;
        }
    }

    /// The point right after the guard classified a write: runs the
    /// test-only hook, when one is set.
    fn classified(&self) {
        #[cfg(feature = "test-support")]
        {
            let hook = self.after_classify.lock().ok().and_then(|h| h.clone());
            if let Some(hook) = hook {
                hook();
            }
        }
    }

    /// Story 3.3, owner condition 3 (AD-15): a write whose actor is a seat
    /// or the Assistant is refused first, before any read, intent or write.
    fn refuse_agent(actor: &Actor) -> Result<(), WriteError> {
        match actor {
            Actor::Seat { .. } | Actor::Assistant { .. } => Err(WriteError::AgentWrite {
                actor: actor.describe(),
            }),
            Actor::Human { .. } | Actor::Import { .. } | Actor::System { .. } => Ok(()),
        }
    }

    fn serial(&self) -> Result<std::sync::MutexGuard<'_, ()>, WriteError> {
        self.serial
            .lock()
            .map_err(|_| WriteError::Interrupted("an earlier write panicked".into()))
    }

    /// Applies `edit` by `actor` and returns its History entry.
    pub fn apply(&self, actor: Actor, edit: ConfigEdit) -> Result<HistoryEntry, WriteError> {
        self.apply_checked(actor, edit, None, Vec::new(), None)
    }

    /// [`ConfigWriter::apply`] for an edit built from an earlier read of the
    /// file (story 2.1, the interim CLI Account edit): it is applied only
    /// while the file still holds the bytes it was built on, whose sha256
    /// is `before_sha256`, and refused as `ChangedOnDisk` with nothing
    /// written otherwise (its ops name list items by number, so on other
    /// bytes they would change another item). `audit` are entries the
    /// History port writes in the transaction that commits the edit
    /// (AD-15's widening record of an Account added from the CLI).
    pub fn apply_with_audit(
        &self,
        actor: Actor,
        edit: ConfigEdit,
        before_sha256: &str,
        audit: Vec<AuditNote>,
    ) -> Result<HistoryEntry, WriteError> {
        self.apply_checked(actor, edit, Some(before_sha256), audit, None)
    }

    /// Story 2.14 (review follow-up): every check [`ConfigWriter::apply_with_audit`]
    /// runs on `edit` (the bytes it was built on, a secret-looking value in
    /// the file now or after the edit, an error the edit adds), writing and
    /// recording nothing; a caller runs it before an effect it cannot take
    /// back.
    pub fn check_edit(&self, edit: ConfigEdit, before_sha256: &str) -> Result<(), WriteError> {
        let _one = self.serial()?;
        let (file, before, after) = self.edited(edit, Some(before_sha256))?;
        let lines = secret_lines_of(self.kind_of(&file), &file, &after);
        if !lines.is_empty() {
            return Err(WriteError::Secret { file, lines });
        }
        self.step_checks(&file, &before, &after)
    }

    /// Story 4.33b (AD-15, AD-16; owner, 2026-12-15): whether `edit` is in
    /// the shape a Proposal may take: an existing config file this writer
    /// owns (exact name, no link), not an Accounts file, and not the
    /// project's identity (`project_id` in `company.yaml`). Nothing is
    /// read past the path checks, nothing written.
    pub fn check_proposal_target(&self, edit: &ConfigEdit) -> Result<(), WriteError> {
        let refuse = |reason: &str| WriteError::BadPath {
            file: edit.file.clone(),
            reason: reason.to_string(),
        };
        if edit.file == LEGACY_ACCOUNTS_FILE || edit.file == USER_ACCOUNTS_FILE {
            return Err(refuse(
                "an Accounts file; a Proposal never changes Accounts (AD-15, AD-19), so change it yourself",
            ));
        }
        self.resolve(&edit.file)?;
        let identity = |path: &[String]| path.first().is_some_and(|k| k == "project_id");
        if edit.file == "company.yaml"
            && edit.ops.iter().any(|op| match op {
                EditOp::Set { path, .. } | EditOp::Remove { path } => identity(path),
            })
        {
            return Err(refuse(
                "the project's identity (`project_id`), which a Proposal never changes",
            ));
        }
        Ok(())
    }

    /// Story 4.33b: every check [`ConfigWriter::apply_proposal`] runs
    /// before it writes ([`ConfigWriter::check_edit`]'s), writing and
    /// recording nothing; returns the diff the apply would make, for the
    /// person to read before they confirm.
    pub fn preview_edit(
        &self,
        edit: ConfigEdit,
        before_sha256: &str,
    ) -> Result<String, WriteError> {
        let _one = self.serial()?;
        let (file, before, after) = self.edited(edit, Some(before_sha256))?;
        let lines = secret_lines_of(self.kind_of(&file), &file, &after);
        if !lines.is_empty() {
            return Err(WriteError::Secret { file, lines });
        }
        self.step_checks(&file, &before, &after)?;
        Ok(linediff::unified(&file, &before, &after))
    }

    /// Story 4.33b (AD-15, AD-16, AD-28): applies `edit`, a person's
    /// confirmed apply of Proposal `proposal_id`, through the one apply
    /// order, its intent bound to that Proposal (the History port records
    /// the application with the commit). Applied only while the file still
    /// holds the bytes whose sha256 is `before_sha256`; a secret-looking
    /// value after the edit is refused. Any actor but a person is refused
    /// before anything is read (AD-15; the store checks it again).
    ///
    /// Story 4.17 (AD-15): a widening edit applies only with `consent`
    /// covering exactly what it widens now, and records one
    /// `config.widened` audit entry per widening with its commit.
    pub fn apply_proposal(
        &self,
        by: Actor,
        edit: ConfigEdit,
        before_sha256: &str,
        proposal_id: &str,
        consent: &WideningConsent,
    ) -> Result<HistoryEntry, WriteError> {
        if !matches!(by, Actor::Human { .. }) {
            return Err(WriteError::AgentWrite {
                actor: by.describe(),
            });
        }
        self.check_proposal_target(&edit)?;
        let actor = by.clone();
        let _one = self.serial()?;
        let (file, before, after) = self.edited(edit, Some(before_sha256))?;
        let lines = secret_lines_of(self.kind_of(&file), &file, &after);
        if !lines.is_empty() {
            return Err(WriteError::Secret { file, lines });
        }
        self.step_checks(&file, &before, &after)?;
        let (audit, tracked) = self.guard(&file, &after, Some(consent), &self.plain())?;
        self.write_step_bound(
            actor,
            &file,
            Change {
                kind: HistoryKind::Edit,
                ref_entry: None,
                before,
                after,
                audit,
            },
            tracked,
            Some((by, proposal_id)),
        )
    }

    fn apply_checked(
        &self,
        actor: Actor,
        edit: ConfigEdit,
        before_sha256: Option<&str>,
        audit: Vec<AuditNote>,
        consent: Option<&WideningConsent>,
    ) -> Result<HistoryEntry, WriteError> {
        Self::refuse_agent(&actor)?;
        let _one = self.serial()?;
        let (file, before, after) = self.edited(edit, before_sha256)?;
        self.step_with(
            actor,
            &file,
            Change {
                kind: HistoryKind::Edit,
                ref_entry: None,
                before,
                after,
                audit,
            },
            consent,
        )
    }

    /// The file `edit` names, its bytes now and its bytes after `edit`.
    fn edited(
        &self,
        edit: ConfigEdit,
        before_sha256: Option<&str>,
    ) -> Result<(String, Vec<u8>, Vec<u8>), WriteError> {
        let kind = self.resolve(&edit.file)?;
        let file = edit.file;
        let before = self.read(&file)?;
        if before_sha256.is_some_and(|expected| sha256_hex(&before) != expected) {
            return Err(WriteError::ChangedOnDisk { files: vec![file] });
        }
        let text = String::from_utf8(before.clone()).map_err(|_| WriteError::NotEditable {
            file: file.clone(),
            reason: "it is not UTF-8 text".into(),
        })?;
        let mut doc = canon::parse(kind, &text).map_err(|reason| WriteError::NotEditable {
            file: file.clone(),
            reason,
        })?;
        for op in &edit.ops {
            let (path, value) = match op {
                EditOp::Set { path, value } => (path, Some(value)),
                EditOp::Remove { path } => (path, None),
            };
            canon::apply(&mut doc.tree, path, value)
                .map_err(|e| WriteError::BadEdit(format!("{file}: {e}")))?;
        }
        if let Some(body) = edit.body {
            if !kind.markdown() {
                return Err(WriteError::BadEdit(format!(
                    "{file} has no Markdown body; only seat files and SKILL.md have one"
                )));
            }
            doc.body = Some(body);
        }
        let after = canon::emit(&doc)
            .map_err(|e| WriteError::BadEdit(format!("{file}: {e}")))?
            .into_bytes();
        if after == before {
            return Err(WriteError::NoChange(format!(
                "the edit changes nothing in {file}"
            )));
        }
        Ok((file, before, after))
    }

    /// Creates the config file `create.file` holding `create.bytes` (written
    /// canonically) and returns its `create` History entry. Refused, with
    /// nothing written, when anything already stands at that name (also one
    /// that appears while the create runs: it stays as it is), when the path
    /// is not a config file inside the project or a parent is a link, when
    /// the content holds a secret-looking value, when the project with the
    /// new file has an error it does not have now, and when the volume
    /// refuses hard links. Missing parent folders are created.
    pub fn create(&self, actor: Actor, create: ConfigCreate) -> Result<HistoryEntry, WriteError> {
        self.create_with(actor, create, None, &self.plain())
    }

    /// [`ConfigWriter::create`], refused (story 4.17, AD-15) when the new
    /// file widens what the project may do and `consent` does not cover
    /// exactly that.
    fn create_with(
        &self,
        actor: Actor,
        create: ConfigCreate,
        consent: Option<&WideningConsent>,
        patch: &Patch,
    ) -> Result<HistoryEntry, WriteError> {
        Self::refuse_agent(&actor)?;
        let _one = self.serial()?;
        let file = create.file.clone();
        self.plain_config_path(&file)?;
        // An intent of this file left pending is settled first, as at the
        // next start: a create interrupted after placing is then an entry,
        // and this create finds its file.
        for p in self.history.pending_intents()? {
            if p.intent.file == file {
                self.settle(p)?;
            }
        }
        let (mut change, found, tracked) = self.checked_create(create, patch)?;
        self.classified();
        change.audit.extend(self.consented(found, consent)?);
        self.place_step(actor, &file, change, tracked)
    }

    /// Every check of `create` but the consent, writing nothing: the change
    /// it makes, what that widens and the hash of the tracked files it was
    /// judged against.
    fn checked_create(
        &self,
        create: ConfigCreate,
        patch: &Patch,
    ) -> Result<(Change, Vec<Widening>, Option<String>), WriteError> {
        let file = create.file;
        let kind = self.plain_config_path(&file)?;
        self.resolve_absent(&file)?;
        // No key may reach a config file, an intent or a diff.
        let secret = |bytes: &[u8]| {
            let lines = secret_lines_of(Some(kind), &file, bytes);
            if lines.is_empty() {
                return Ok(());
            }
            Err(WriteError::BadEdit(format!(
                "the new {file} would hold a secret-looking value (line {}); keys live in the Keychain: reference an Account's key with `secret_ref` instead. Nothing was written",
                Joined(&lines)
            )))
        };
        secret(&create.bytes)?;
        let text = String::from_utf8(create.bytes).map_err(|_| WriteError::NotEditable {
            file: file.clone(),
            reason: "the new content is not UTF-8 text".into(),
        })?;
        let doc = canon::parse(kind, &text).map_err(|reason| WriteError::NotEditable {
            file: file.clone(),
            reason,
        })?;
        let after = canon::emit(&doc)
            .map_err(|e| WriteError::BadEdit(format!("{file}: {e}")))?
            .into_bytes();
        secret(&after)?;
        if after.is_empty() {
            return Err(WriteError::NoChange(format!(
                "the new {file} would be empty"
            )));
        }
        // As for an edit: refused only when the new file adds an error. The
        // project is read from an exact map of its tracked files, with and
        // without the new one (a missing file cannot be overridden).
        let now = self.scan();
        let mut with = now.clone();
        with.insert(file.clone(), after.clone());
        let new_errors = added_errors(
            self.errors_exact(now.clone())?,
            self.errors_exact(with.clone())?,
        );
        if !new_errors.is_empty() {
            return Err(WriteError::Invalid {
                file,
                findings: new_errors,
            });
        }
        let tracked = self.tracked_hash_of(&now);
        let found = self.classify_files(&file, now, with, patch)?;
        let change = Change {
            kind: HistoryKind::Create,
            ref_entry: None,
            before: Vec::new(),
            after,
            audit: create.audit,
        };
        Ok((change, found, tracked))
    }

    /// The intent, placement and commit of a file that is not there (a
    /// create, or the Undo of a seat's removal), its checks done: the
    /// intent first, then the hard link (never replacing a file), then
    /// History.
    fn place_step(
        &self,
        actor: Actor,
        file: &str,
        change: Change,
        tracked: Option<String>,
    ) -> Result<HistoryEntry, WriteError> {
        let Change {
            kind,
            ref_entry,
            before: _,
            after,
            audit,
        } = change;
        let after_sha256 = sha256_hex(&after);
        let intent = NewIntent {
            file: file.to_string(),
            kind,
            ref_entry,
            before_sha256: sha256_hex(b""),
            after_sha256: after_sha256.clone(),
            diff: linediff::unified(file, b"", &after),
            before: Vec::new(),
            after: after.clone(),
            audit,
            tracked_before_sha256: tracked,
        };
        let id = self.history.begin_intent(actor.clone(), intent)?;
        // Remembered before the file is placed, so the watcher never sees
        // it as an outside change.
        self.remember(file, &after_sha256);
        match self.place(file, &after) {
            Ok(()) => {}
            Err(Written::No(e)) => {
                // Nothing of ours stands at the name: the intent goes (best
                // effort; a left intent is dropped by the next reconcile).
                let _ = self.history.drop_intent(actor, id);
                self.forget_own_writes(file);
                return Err(e);
            }
            Err(Written::Maybe(e)) => return Err(e),
        }
        Ok(self.history.commit_entry(actor, id)?)
    }

    /// Story 4.11b (AD-15, AD-16, AD-38): writes an import plan's `writes`,
    /// a person's confirmed apply, as one checked batch. Every check runs
    /// before any file is written: the actor (a person only), each path (a
    /// file an import writes: plain, ASCII, no hidden part, exact name, no
    /// link), each file's bytes now against the write's `before` (absent
    /// for a new file), a secret-looking value before or after, an error
    /// the batch adds, and what it widens against `consent`. Bytes are
    /// written exactly as imported (never re-emitted): a new file by hard
    /// link, a changed one by temp file and rename, each with its History
    /// entry; the first entry carries one `config.widened` note per
    /// widening. A failure after the first write is `ImportStopped`.
    pub fn apply_import(
        &self,
        by: Actor,
        writes: &[ImportWrite],
        consent: &WideningConsent,
    ) -> Result<Vec<HistoryEntry>, WriteError> {
        if !matches!(by, Actor::Human { .. }) {
            return Err(WriteError::AgentWrite {
                actor: by.describe(),
            });
        }
        if self.user {
            return Err(WriteError::BadEdit(
                "the writer of this Mac's Accounts file applies no import; nothing was written"
                    .into(),
            ));
        }
        if writes.is_empty() {
            return Err(WriteError::NoChange(
                "the import writes no file; nothing was written".into(),
            ));
        }
        let _one = self.serial()?;
        let mut seen = std::collections::BTreeSet::new();
        for w in writes {
            let kind = self.import_path(&w.path)?;
            if !seen.insert(w.path.clone()) {
                return Err(WriteError::BadEdit(format!(
                    "{} is written twice in one import; nothing was written",
                    w.path
                )));
            }
            for p in self.history.pending_intents()? {
                if p.intent.file == w.path {
                    self.settle(p)?;
                }
            }
            match &w.before {
                Some(before) => {
                    self.resolve_exact(&w.path)?;
                    if &self.read(&w.path)? != before {
                        return Err(WriteError::ChangedOnDisk {
                            files: vec![w.path.clone()],
                        });
                    }
                    let lines = secret_lines_of(kind, &w.path, before);
                    if !lines.is_empty() {
                        return Err(WriteError::Secret {
                            file: w.path.clone(),
                            lines,
                        });
                    }
                }
                None => self.resolve_absent(&w.path)?,
            }
            let lines = secret_lines_of(kind, &w.path, &w.after);
            if !lines.is_empty() {
                return Err(WriteError::Secret {
                    file: w.path.clone(),
                    lines,
                });
            }
            if w.before.as_ref() == Some(&w.after) || w.after.is_empty() {
                return Err(WriteError::NoChange(format!(
                    "the import's {} changes nothing; nothing was written",
                    w.path
                )));
            }
        }
        let now = self.scan();
        let mut then = now.clone();
        for w in writes {
            then.insert(w.path.clone(), w.after.clone());
        }
        let new_errors = added_errors(
            self.errors_exact(now.clone())?,
            self.errors_exact(then.clone())?,
        );
        if let Some(first) = new_errors.first() {
            return Err(WriteError::Invalid {
                file: first.file.clone(),
                findings: new_errors,
            });
        }
        let found = self.classify_files("the import", now.clone(), then, &Patch::plain())?;
        self.classified();
        let mut notes = self.consented(found, Some(consent))?;
        let mut entries: Vec<HistoryEntry> = Vec::with_capacity(writes.len());
        let mut state = now;
        for w in writes {
            let tracked = self.tracked_hash_of(&state);
            state.insert(w.path.clone(), w.after.clone());
            let audit = std::mem::take(&mut notes);
            let done = match &w.before {
                None => self.place_step(
                    by.clone(),
                    &w.path,
                    Change {
                        kind: HistoryKind::Create,
                        ref_entry: None,
                        before: Vec::new(),
                        after: w.after.clone(),
                        audit,
                    },
                    tracked,
                ),
                Some(before) => self.write_step(
                    by.clone(),
                    &w.path,
                    Change {
                        kind: HistoryKind::Edit,
                        ref_entry: None,
                        before: before.clone(),
                        after: w.after.clone(),
                        audit,
                    },
                    tracked,
                ),
            };
            match done {
                Ok(entry) => entries.push(entry),
                Err(e) if entries.is_empty() => return Err(e),
                Err(e) => {
                    return Err(WriteError::ImportStopped {
                        file: w.path.clone(),
                        written: entries.into_iter().map(|e| e.file).collect(),
                        cause: Box::new(e),
                    });
                }
            }
        }
        Ok(entries)
    }

    /// The kind of a file an import writes (none: a skill's reference
    /// file), or a refusal: a plain, ASCII path with no hidden part, of a
    /// definition file, `company.yaml` or `tools.yaml`, or a skill's
    /// tracked reference file.
    fn import_path(&self, file: &str) -> Result<Option<FileKind>, WriteError> {
        let refuse = |reason: &str| WriteError::BadPath {
            file: file.to_string(),
            reason: format!("{reason}; nothing was written"),
        };
        if file.is_empty() || file.starts_with('/') || Path::new(file).is_absolute() {
            return Err(refuse("not a path inside the project"));
        }
        if !file.is_ascii() {
            return Err(refuse("an import path must be ASCII"));
        }
        let parts: Vec<&str> = file.split('/').collect();
        if parts
            .iter()
            .any(|p| p.is_empty() || p.starts_with('.') || p.contains(['\\', '\0']))
        {
            return Err(refuse("a hidden part, `..` or a path that is not plain"));
        }
        let kind = canon::kind_of(file);
        let taken = matches!(
            kind,
            Some(
                FileKind::Seat
                    | FileKind::Skill
                    | FileKind::Workflow
                    | FileKind::Table
                    | FileKind::Dashboard
                    | FileKind::Source
                    | FileKind::Schema
                    | FileKind::Company
                    | FileKind::Tools
            )
        );
        let reference =
            matches!(parts.as_slice(), ["skills", _, "references", _]) && crate::tracked(file);
        if taken || (kind.is_none() && reference) {
            Ok(kind)
        } else {
            Err(refuse("not a file an import writes"))
        }
    }

    /// Inserts `project_id: <id>` directly after `company.yaml`'s
    /// `schema_version` line (with that line's ending) and returns the
    /// History entry; every other byte stays. Refused when the id is not a
    /// UUIDv7, when the file already holds a `project_id` or has no
    /// `schema_version` line.
    pub fn assign_identity(
        &self,
        actor: Actor,
        assign: ConfigIdentityAssign,
    ) -> Result<HistoryEntry, WriteError> {
        Self::refuse_agent(&actor)?;
        let _one = self.serial()?;
        let id = assign.project_id;
        if am_domain::ProjectId::parse(&id).is_none() {
            return Err(WriteError::BadEdit(format!(
                "'{id}' is not a project id (a lowercase UUIDv7)"
            )));
        }
        let file = "company.yaml";
        self.resolve(file)?;
        let before = self.read(file)?;
        let text = String::from_utf8(before.clone()).map_err(|_| WriteError::NotEditable {
            file: file.to_string(),
            reason: "it is not UTF-8 text".into(),
        })?;
        let doc =
            canon::parse(FileKind::Company, &text).map_err(|reason| WriteError::NotEditable {
                file: file.to_string(),
                reason,
            })?;
        if canon::has_top_key(&doc.tree, "project_id") {
            return Err(WriteError::NoChange(format!(
                "{file} already holds a project_id; the app never writes over one"
            )));
        }
        let after =
            insert_after_schema_version(&text, &format!("project_id: {id}")).ok_or_else(|| {
                WriteError::NotEditable {
                    file: file.to_string(),
                    reason: "it has no `schema_version:` line at the top level".into(),
                }
            })?;
        // The project's identity is never widening (AD-15: an
        // IdentityChange), so the classifier is not run: it would find the
        // inserted `project_id` only, and an older project's first identity
        // must be assignable while another file has an error.
        self.step_checks(file, &before, after.as_bytes())?;
        self.write_step(
            actor,
            file,
            Change {
                kind: HistoryKind::Edit,
                ref_entry: None,
                before,
                after: after.into_bytes(),
                audit: Vec::new(),
            },
            self.tracked_hash(),
        )
    }

    /// Story 2.14 (AD-15 *Change*, *Every path*; review fix Adversarial 3):
    /// in user mode, refuses an Undo or Restore that would write `target`
    /// over `current` while it adds, removes or moves (another provider or
    /// `base_url`) any Account: "Undo of a user-file change goes through the
    /// same confirming handler", so an Account is added again only by
    /// the Account card, which removes one too, and moved by `change`.
    /// Story 2.10 (owner Q6, 2026-11-25): one that adds or removes an
    /// Account's `secret_ref` (its key state, either way) is refused too,
    /// naming `change`. Only a change that leaves every Account where it is
    /// and as keyed as it is (a name) passes.
    fn refuse_account_move(
        &self,
        entry: &HistoryEntry,
        current: &[u8],
        target: &[u8],
        action: &str,
    ) -> Result<(), WriteError> {
        if !self.user {
            return Ok(());
        }
        // The secret check first (review follow-up): no id of a file that
        // holds a secret-looking value is ever named.
        for bytes in [current, target] {
            let lines = secret_lines_of(self.kind_of(&entry.file), &entry.file, bytes);
            if !lines.is_empty() {
                return Err(WriteError::Secret {
                    file: entry.file.clone(),
                    lines,
                });
            }
        }
        let mut shown_ids: BTreeSet<String> = BTreeSet::new();
        type Destination = ((String, Option<String>), crate::KeyState);
        let mut destinations = |bytes: &[u8]| -> BTreeMap<String, Destination> {
            let loaded = crate::user_accounts::load_bytes(USER_ACCOUNTS_FILE, bytes);
            let accounts = loaded.accounts.accounts();
            shown_ids.extend(crate::user_accounts::valid_ids(accounts));
            accounts
                .iter()
                .map(|a| {
                    let to = (a.provider.clone(), a.base_url.clone());
                    (a.id.clone(), (to, crate::key_state(a)))
                })
                .collect()
        };
        let now = destinations(current);
        let then = destinations(target);
        // Only an id that loaded as a valid Account is named.
        let named = |ids: Vec<&String>| {
            ids.iter()
                .map(|id| {
                    if shown_ids.contains(*id) {
                        format!("'{id}'")
                    } else {
                        "(an entry whose id is not shown)".to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let added: Vec<&String> = then.keys().filter(|id| !now.contains_key(*id)).collect();
        let removed: Vec<&String> = now.keys().filter(|id| !then.contains_key(*id)).collect();
        let moved: Vec<&String> = then
            .iter()
            .filter(|(id, (to, _))| now.get(*id).is_some_and(|(from, _)| from != to))
            .map(|(id, _)| id)
            .collect();
        let rekeyed: Vec<&String> = then
            .iter()
            .filter(|(id, (_, to))| now.get(*id).is_some_and(|(_, from)| from != to))
            .map(|(id, _)| id)
            .collect();
        let mut why = Vec::new();
        if !added.is_empty() {
            why.push(format!(
                "add the Account {} again, which only the Account card in Models & Costs does (it asks for your confirmation and the key)",
                named(added)
            ));
        }
        if !removed.is_empty() {
            why.push(format!(
                "remove the Account {}, which only the Account card in Models & Costs does",
                named(removed)
            ));
        }
        if !moved.is_empty() {
            why.push(format!(
                "change the provider or address of the Account {}, which is confirmed only on the Account card in Models & Costs (with a new key when the provider changes)",
                named(moved)
            ));
        }
        if !rekeyed.is_empty() {
            why.push(format!(
                "add or remove the `secret_ref` of the Account {} (whether its calls carry a key), which is confirmed only on the Account card in Models & Costs",
                named(rekeyed)
            ));
        }
        if why.is_empty() {
            return Ok(());
        }
        Err(WriteError::BadEdit(format!(
            "{}: the {action} of entry {} would {} on this Mac; nothing was written",
            entry.file,
            entry.id,
            why.join(", and would ")
        )))
    }

    /// Story 2.14 (AD-15 *Record*; review fix G-record): in user mode, a
    /// History entry whose before equals its after, carrying `audit` (a
    /// confirmation of what the file already holds) through the same
    /// intent, write and commit sequence as an edit, so the confirmation
    /// commits in the transaction of its History entry. Applied only while
    /// the file holds the bytes whose sha256 is `before_sha256`; refused in
    /// project mode and with no note.
    pub fn apply_unchanged_with_audit(
        &self,
        actor: Actor,
        before_sha256: &str,
        audit: Vec<AuditNote>,
    ) -> Result<HistoryEntry, WriteError> {
        Self::refuse_agent(&actor)?;
        if !self.user {
            return Err(WriteError::BadEdit(
                "only the writer of this Mac's Accounts file records a confirmation of an unchanged file".into(),
            ));
        }
        if audit.is_empty() {
            return Err(WriteError::NoChange(format!(
                "nothing to record for {USER_ACCOUNTS_FILE}"
            )));
        }
        let _one = self.serial()?;
        let file = USER_ACCOUNTS_FILE.to_string();
        self.resolve(&file)?;
        let before = self.read(&file)?;
        if sha256_hex(&before) != before_sha256 {
            return Err(WriteError::ChangedOnDisk { files: vec![file] });
        }
        self.step(
            actor,
            &file,
            Change {
                kind: HistoryKind::Edit,
                ref_entry: None,
                after: before.clone(),
                before,
                audit,
            },
        )
    }

    /// Writes entry `id`'s before-bytes back, as a new `undo` entry. Refused
    /// when the file no longer holds that entry's after-bytes. The Undo of a
    /// seat's create deletes its file, and of its removal puts it back, for
    /// a person only (story 5.10).
    pub fn undo(&self, actor: Actor, id: &str) -> Result<HistoryEntry, WriteError> {
        self.undo_with(actor, id, None)
    }

    /// [`ConfigWriter::undo`], refused (story 4.17) when it widens and
    /// `consent` does not cover exactly that.
    fn undo_with(
        &self,
        actor: Actor,
        id: &str,
        consent: Option<&WideningConsent>,
    ) -> Result<HistoryEntry, WriteError> {
        Self::refuse_agent(&actor)?;
        let _one = self.serial()?;
        let entry = self.entry(id)?;
        let file = entry.file.clone();
        if self.is_seat_step(&entry) {
            return self.seat_step(actor, &file, || self.undo_change(entry), consent);
        }
        let change = self.undo_change(entry)?;
        self.step_with(actor, &file, change, consent)
    }

    /// The change the Undo of `entry` makes, or why it makes none. An empty
    /// side means no file, and only a seat's step has one.
    fn undo_change(&self, entry: HistoryEntry) -> Result<Change, WriteError> {
        let undo = |entry: HistoryEntry, before: Vec<u8>| Change {
            kind: HistoryKind::Undo,
            ref_entry: Some(entry.id),
            before,
            after: entry.before,
            audit: Vec::new(),
        };
        if self.is_seat_step(&entry) && entry.after.is_empty() {
            self.resolve_absent(&entry.file)?;
            return Ok(undo(entry, Vec::new()));
        }
        refuse_removal(&entry, "undo")?;
        refuse_absent(&entry, true)?;
        // Story 4.48 (AD-15 *Key replacement*): a confirmation that changed
        // no byte (a replaced key) has nothing in the file to undo, and the
        // old key is gone; an undo would only pretend to bring it back. So
        // has the record of a removal that left the file as it was (4.52).
        if self.user && entry.before == entry.after {
            return Err(WriteError::BadEdit(format!(
                "{}: entry {} is a confirmation that changed nothing in the file (a replaced key, an Account confirmed again, or a step of a removal), and a replaced or deleted key is not kept, so it cannot be undone; change the Account, replace its key or add a removed one again on the Account card in Models & Costs",
                entry.file, entry.id
            )));
        }
        if entry.kind == HistoryKind::Create && !self.is_seat_step(&entry) {
            return Err(WriteError::BadEdit(format!(
                "{}: entry {} created the file, and to undo it would delete the file; the app never deletes a config file but a seat's, so delete it by hand (and remove what names it first)",
                entry.file, entry.id
            )));
        }
        self.resolve(&entry.file)?;
        let current = self.read(&entry.file)?;
        if sha256_hex(&current) != entry.after_sha256 {
            return Err(WriteError::ChangedSince {
                file: entry.file,
                entry: entry.id,
            });
        }
        refuse_lone_update(&entry.file, &current, &entry.before)?;
        self.refuse_account_move(&entry, &current, &entry.before, "undo")?;
        Ok(undo(entry, current))
    }

    /// Writes entry `id`'s after-bytes back, as a new `restore` entry.
    pub fn restore(&self, actor: Actor, id: &str) -> Result<HistoryEntry, WriteError> {
        self.restore_with(actor, id, None)
    }

    /// [`ConfigWriter::restore`], refused (story 4.17) when it widens and
    /// `consent` does not cover exactly that.
    pub(crate) fn restore_with(
        &self,
        actor: Actor,
        id: &str,
        consent: Option<&WideningConsent>,
    ) -> Result<HistoryEntry, WriteError> {
        Self::refuse_agent(&actor)?;
        let _one = self.serial()?;
        let entry = self.entry(id)?;
        refuse_removal(&entry, "restore")?;
        refuse_absent(&entry, false)?;
        self.resolve(&entry.file)?;
        let current = self.read(&entry.file)?;
        if sha256_hex(&current) == entry.after_sha256 {
            return Err(WriteError::NoChange(format!(
                "{} already holds what entry {} wrote",
                entry.file, entry.id
            )));
        }
        refuse_lone_update(&entry.file, &current, &entry.after)?;
        self.refuse_account_move(&entry, &current, &entry.after, "restore")?;
        self.step_with(
            actor,
            &entry.file,
            Change {
                kind: HistoryKind::Restore,
                ref_entry: Some(entry.id.clone()),
                before: current,
                after: entry.after,
                audit: Vec::new(),
            },
            consent,
        )
    }

    /// Story 1.10 (AD-7): writes every offered file's migrated bytes as one
    /// `migration` entry each, by path, or none (story 5.33: a failure puts
    /// the files written back, see [`ConfigWriter::put_back`]). Only an
    /// `Actor::Human` (the owner) is accepted. Before any write: each file
    /// must still hold the bytes it held when offered and no key, each offer
    /// must be exactly the app's migration of those bytes, the offers must cover every older file
    /// with a step path (offered or not), and the whole migrated project must
    /// add no error (only added errors refuse, as for an edit). Each file
    /// then goes through the intent, write and commit sequence, after its
    /// bytes are checked once more (an edit saved during the accept stops it
    /// with `ChangedSince`); the per-file validity check is not repeated,
    /// because the set was checked as a whole. An empty accept is
    /// `NothingToMigrate` only when no file is older.
    pub(crate) fn migrate(
        &self,
        actor: Actor,
        mut offers: Vec<MigrationOffer>,
    ) -> Result<Vec<HistoryEntry>, WriteError> {
        if !matches!(actor, Actor::Human { .. }) {
            return Err(WriteError::NotOwner {
                actor: actor.describe(),
            });
        }
        let _one = self.serial()?;
        // The files as the loader reads them: a link it skips is not one.
        let on_disk = migrate::migration_files(&self.root);
        if offers.is_empty() {
            let mut why = migrate::left_behind(&self.root, &on_disk, &BTreeMap::new());
            why.extend(migrate::unmigratable(&self.root, &on_disk));
            if why.is_empty() {
                return Err(WriteError::NothingToMigrate {});
            }
            return Err(left_behind(&why));
        }
        // Story 5.33: the write order. Every `seats/` file goes before
        // `tools.yaml`, so its hosts are never in neither place: a write
        // that stops between them leaves the seats holding theirs.
        offers.sort_by(|a, b| a.file.cmp(&b.file));
        let mut overrides = BTreeMap::new();
        let mut befores = Vec::with_capacity(offers.len());
        for offer in &offers {
            if overrides.contains_key(&offer.file) {
                return Err(WriteError::BadEdit(format!(
                    "{} is offered twice; ask for the migration offers again",
                    offer.file
                )));
            }
            self.resolve(&offer.file)?;
            let before = self.read(&offer.file)?;
            if sha256_hex(&before) != offer.before_sha256 {
                return Err(WriteError::ChangedSince {
                    file: offer.file.clone(),
                    entry: String::new(),
                });
            }
            let lines = secret_lines(&offer.file, &before);
            if !lines.is_empty() {
                return Err(WriteError::Secret {
                    file: offer.file.clone(),
                    lines,
                });
            }
            overrides.insert(offer.file.clone(), offer.after.clone());
            befores.push(before);
        }
        // Story 1.14: a step sees the whole project, so every file the
        // offers were derived from must still hold the bytes it held then
        // (a Source's owner_seat, another seat's capabilities), and every
        // offer is re-derived from the whole project's current bytes (each
        // offered file as just read and checked above).
        let mut project = on_disk.clone();
        for (offer, before) in offers.iter().zip(&befores) {
            project.insert(offer.file.clone(), before.clone());
        }
        for offer in &offers {
            if let Some(file) = migrate::changed_input(&offer.inputs, &project) {
                return Err(WriteError::ChangedSince {
                    file,
                    entry: String::new(),
                });
            }
        }
        migrate::check_offers(&self.root, &project, &offers)?;
        // All or nothing: a project half on the old version cannot load, so
        // every older file with a step path must be in the accept, whatever
        // kept it from being offered.
        let why = migrate::left_behind(&self.root, &on_disk, &overrides);
        if !why.is_empty() {
            return Err(left_behind(&why));
        }
        let errors_now = self.errors(BTreeMap::new())?;
        let old_loads = errors_now.is_empty();
        let errors_after = self.errors(overrides.clone())?;
        let new_errors = added_errors(errors_now, errors_after);
        if let Some(first) = new_errors.first() {
            return Err(WriteError::Invalid {
                file: first.file.clone(),
                findings: new_errors,
            });
        }
        // Story 4.17 (AD-15 *Migrate*; review round 1): a migration whose
        // old side loads is classified snapshot to snapshot, and a widening
        // one refused (no consent reaches an accept). Today the old side
        // never loads (a file with an offer is an error, so the project
        // builds no snapshot); such an accept is trusted because each offer
        // was just checked to be exactly the app's own registered step of
        // the whole project's current bytes (`check_offers`), a residual
        // the PR names for the owner.
        if old_loads {
            let now = self.scan();
            let mut then = now.clone();
            then.extend(overrides.clone());
            let label = overrides.keys().cloned().collect::<Vec<_>>().join(", ");
            let found = self.classify_files(&label, now, then, &Patch::plain())?;
            self.consented(found, None)?;
        }
        // Once more after the validation, before the first write: an edit
        // made meanwhile refuses the accept with nothing written.
        for (offer, before) in offers.iter().zip(&befores) {
            self.unchanged(&offer.file, before)?;
        }
        // And every other file the derivation read: a change to one of them
        // changes what the steps produce.
        let project_inputs = migrate::derivation_inputs(&project);
        if let Some(file) =
            migrate::changed_input(&project_inputs, &migrate::migration_files(&self.root))
        {
            return Err(WriteError::ChangedSince {
                file,
                entry: String::new(),
            });
        }
        let mut entries: Vec<HistoryEntry> = Vec::with_capacity(offers.len());
        let mut stepped: Vec<Stepped> = Vec::with_capacity(offers.len());
        // Story 4.18b (PR 213's round-2 low L1): the tracked files are read
        // once, here, and the map is advanced by each step written, as
        // `apply_migration` does; a file saved outside between two steps is
        // never carried in an intent's hash unjudged.
        let mut state = self.scan();
        // Story 5.33 (AD-15, AD-16): accepting approves nothing new. The
        // approved grant set follows a write only by the hash it carries, so
        // an accept that gives the project any access carries none, and what
        // it gives waits for the two-step confirmation.
        let follows = self.grants_nothing_new(&state, &overrides);
        for (offer, before) in offers.into_iter().zip(befores) {
            // An owner's save while earlier files were written is never
            // overwritten: the accept stops here, before this file's intent.
            let mut reached = false;
            let written = self.unchanged(&offer.file, &before).and_then(|()| {
                self.write_step_reaching(
                    actor.clone(),
                    &offer.file,
                    Change {
                        kind: HistoryKind::Migration,
                        ref_entry: None,
                        before: before.clone(),
                        after: offer.after.clone(),
                        audit: Vec::new(),
                    },
                    self.tracked_if(follows, &state),
                    Begun::Plain,
                    &mut reached,
                )
            });
            let step = |entry: Option<String>| Stepped {
                file: offer.file.clone(),
                entry,
                before: before.clone(),
                after: offer.after.clone(),
            };
            match written {
                Ok(entry) => {
                    state.insert(offer.file.clone(), offer.after.clone());
                    stepped.push(step(Some(entry.id.clone())));
                    entries.push(entry);
                }
                Err(e) => {
                    // A failure after the rename (the folder sync, the
                    // History commit) leaves the file migrated with its
                    // intent pending: the entry is recorded now, and the
                    // file goes back with the others. Changed by somebody
                    // since, it is still one the accept wrote: the return
                    // stops at it.
                    let entry = self.settle_file(&actor, &offer.file);
                    let now = std::fs::read(self.root.join(&offer.file));
                    let as_it_was = now.as_ref().is_ok_and(|b| *b == before);
                    // A file the accept did not write and that is not as it
                    // was, saved or removed by somebody, is a change since
                    // the offer, whatever stopped the write.
                    let changed = match &now {
                        Ok(_) => !as_it_was,
                        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
                    };
                    let cause = match e {
                        WriteError::ChangedOnDisk { .. } => WriteError::ChangedSince {
                            file: offer.file.clone(),
                            entry: String::new(),
                        },
                        _ if changed && !reached => WriteError::ChangedSince {
                            file: offer.file.clone(),
                            entry: String::new(),
                        },
                        other => other,
                    };
                    if reached && !as_it_was {
                        state.insert(offer.file.clone(), offer.after.clone());
                        stepped.push(step(entry));
                    }
                    // Nothing was written and the files are not what was
                    // offered: the plain refusal stands.
                    if stepped.is_empty() && matches!(cause, WriteError::ChangedSince { .. }) {
                        return Err(cause);
                    }
                    let left = self.put_back(&actor, stepped, state, follows);
                    return Err(WriteError::MigrationPutBack {
                        file: offer.file,
                        cause: Box::new(cause),
                        left,
                    });
                }
            }
        }
        Ok(entries)
    }

    /// Story 5.33: whether the project with `overrides` written grants
    /// nothing beyond what `now` grants, its older files read at this app's
    /// version. False when it cannot be told.
    fn grants_nothing_new(
        &self,
        now: &BTreeMap<String, Vec<u8>>,
        overrides: &BTreeMap<String, Vec<u8>>,
    ) -> bool {
        let mut then = now.clone();
        then.extend(overrides.clone());
        let now = migrate::at_current_version(now);
        self.classify_files("the update", now, then, &Patch::plain())
            .is_ok_and(|found| found.is_empty())
    }

    fn tracked_if(&self, follows: bool, files: &BTreeMap<String, Vec<u8>>) -> Option<String> {
        follows.then(|| self.tracked_hash_of(files)).flatten()
    }

    /// Settles the intents a stopped write of `file` left pending, by the
    /// person whose write it was; the id of the entry recorded, if one was.
    fn settle_file(&self, actor: &Actor, file: &str) -> Option<String> {
        let mut entry = None;
        for p in self.history.pending_intents().ok()? {
            if p.intent.file == file
                && let Ok(Some(done)) = self.settle_as(actor.clone(), p)
            {
                entry = Some(done.id);
            }
        }
        entry
    }

    /// Story 5.33 (AD-7, AD-16; owner, 2026-12-27): puts the files a stopped
    /// accept wrote back to the bytes they held, strictly last one first (so
    /// `tools.yaml` before any seat), each as one `undo` entry of its
    /// migration by the same person. A file that no longer holds what the
    /// accept wrote was saved by somebody and is never written over. It
    /// stops at the first file it cannot put back and returns that one and
    /// every one it did not reach. Only [`ConfigWriter::migrate`] calls it.
    fn put_back(
        &self,
        actor: &Actor,
        stepped: Vec<Stepped>,
        mut state: BTreeMap<String, Vec<u8>>,
        follows: bool,
    ) -> Vec<NotPutBack> {
        let mut left: Vec<NotPutBack> = Vec::new();
        for s in stepped.into_iter().rev() {
            let why = match left.first() {
                Some(first) => Some(NotPutBackWhy::StoppedAt {
                    file: first.file.clone(),
                }),
                None => self.put_one_back(actor, &s, self.tracked_if(follows, &state)),
            };
            match why {
                Some(why) => left.push(NotPutBack { file: s.file, why }),
                None => {
                    state.insert(s.file, s.before);
                }
            }
        }
        left
    }

    /// The migration entry of a file whose write History failed on: settled
    /// now, or recorded although the commit said it failed.
    fn migration_of(&self, actor: &Actor, s: &Stepped) -> Option<String> {
        self.settle_file(actor, &s.file).or_else(|| {
            let all = self.history.entries(Some(s.file.clone())).ok()?;
            all.into_iter()
                .max_by_key(|e| e.seq)
                .filter(|e| e.kind == HistoryKind::Migration && e.after == s.after)
                .map(|e| e.id)
        })
    }

    /// Puts one file back; why it could not be, if it could not.
    fn put_one_back(
        &self,
        actor: &Actor,
        s: &Stepped,
        tracked: Option<String>,
    ) -> Option<NotPutBackWhy> {
        let undo = Change {
            kind: HistoryKind::Undo,
            ref_entry: s.entry.clone().or_else(|| self.migration_of(actor, s)),
            before: s.after.clone(),
            after: s.before.clone(),
            audit: Vec::new(),
        };
        let Err(cause) = self.write_step(actor.clone(), &s.file, undo, tracked) else {
            return None;
        };
        self.settle_file(actor, &s.file);
        // The write may have failed only after its rename.
        match std::fs::read(self.root.join(&s.file)) {
            Ok(now) if now == s.before => None,
            Ok(now) if now != s.after => Some(NotPutBackWhy::SavedSince),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(NotPutBackWhy::SavedSince),
            _ => Some(NotPutBackWhy::Refused {
                cause: Box::new(cause),
            }),
        }
    }

    /// Story 2.13 (AD-15 *Migrate*, AD-16): applies `migration`, every
    /// step or none, for the owner only (`NotOwner` otherwise) and only in a
    /// project (the user Accounts file's writer removes nothing). Before any
    /// write: a removal must name exactly `models/accounts.yaml`, which must
    /// still hold the bytes it names and no key; each rename's new id must be
    /// an Account id; and the project with every step applied must add no
    /// error. Then each renamed file is written as one `migration` entry,
    /// and last the old file is removed as one `removal` entry, its intent
    /// committed before the unlink. Returns the entries in that order.
    /// An `Expects` step names the exact set of files the renames may write
    /// and the bytes each must still hold (what the owner was shown; an
    /// empty set included); a file outside it, or any difference, refuses
    /// with nothing written. Every step is checked before any
    /// is written; should a write still stop part-way, a re-run completes it
    /// (a rename whose `old` is no longer named writes nothing). The old file
    /// is resolved again (exact name, no link) right before its unlink.
    pub fn apply_migration(
        &self,
        actor: Actor,
        migration: ConfigMigration,
    ) -> Result<Vec<HistoryEntry>, WriteError> {
        if !matches!(actor, Actor::Human { .. }) {
            return Err(WriteError::NotOwner {
                actor: actor.describe(),
            });
        }
        if self.user {
            return Err(WriteError::BadEdit(
                "the writer of this Mac's Accounts file makes no migration and removes no file; nothing was written".into(),
            ));
        }
        if migration.steps.is_empty() {
            return Err(WriteError::NoChange("the migration has no step".into()));
        }
        let _one = self.serial()?;
        let mut removal: Option<(String, Vec<u8>)> = None;
        let mut renames: Vec<(String, String)> = Vec::new();
        let mut expects: Option<BTreeMap<String, String>> = None;
        for step in migration.steps {
            match step {
                MigrationStep::Remove {
                    file,
                    before_sha256,
                } => {
                    if file != LEGACY_ACCOUNTS_FILE {
                        return Err(WriteError::BadPath {
                            file,
                            reason: format!(
                                "the only file a migration removes is a project's old {LEGACY_ACCOUNTS_FILE}; nothing was written"
                            ),
                        });
                    }
                    if removal.is_some() {
                        return Err(WriteError::BadEdit(format!(
                            "{file} is removed twice in one migration; nothing was written"
                        )));
                    }
                    self.resolve(&file)?;
                    let bytes = self.read(&file)?;
                    if sha256_hex(&bytes) != before_sha256 {
                        return Err(WriteError::ChangedSince {
                            file,
                            entry: String::new(),
                        });
                    }
                    let lines = secret_lines(&file, &bytes);
                    if !lines.is_empty() {
                        return Err(WriteError::Secret { file, lines });
                    }
                    removal = Some((file, bytes));
                }
                MigrationStep::RenameAccount { old, new } => renames.push((old, new)),
                MigrationStep::Expects { files } => {
                    if expects.is_some() {
                        return Err(WriteError::BadEdit(
                            "a migration names its expected files once; nothing was written".into(),
                        ));
                    }
                    expects = Some(files);
                }
            }
        }
        let disk = self.scan();
        let planned = plan_renames(&self.root, &disk, &renames)?;
        // What the owner was shown: every expected file still holds its
        // bytes, and no other file would be written.
        if let Some(holds) = &expects {
            for (file, expected) in holds {
                let now = std::fs::read(self.root.join(file))
                    .map(|b| sha256_hex(&b))
                    .unwrap_or_default();
                if now != *expected {
                    return Err(WriteError::ChangedSince {
                        file: file.clone(),
                        entry: String::new(),
                    });
                }
            }
            if let Some(r) = planned.iter().find(|r| !holds.contains_key(&r.file)) {
                return Err(WriteError::ChangedSince {
                    file: r.file.clone(),
                    entry: String::new(),
                });
            }
        }
        for r in &planned {
            let lines = secret_lines(&r.file, &r.before);
            if !lines.is_empty() {
                return Err(WriteError::Secret {
                    file: r.file.clone(),
                    lines,
                });
            }
        }
        // The whole migrated project adds no error (as for an accept).
        let mut after = disk.clone();
        for r in &planned {
            after.insert(r.file.clone(), r.after.clone());
        }
        if let Some((file, _)) = &removal {
            after.remove(file);
        }
        let new_errors = added_errors(
            self.errors_exact(disk.clone())?,
            self.errors_exact(after.clone())?,
        );
        if let Some(first) = new_errors.first() {
            return Err(WriteError::Invalid {
                file: first.file.clone(),
                findings: new_errors,
            });
        }
        // Story 4.17 (AD-15 *Migrate*): an Account renamed here is the same
        // Account, so a reference renamed with it is not widening; anything
        // else the migration widens is refused (no consent reaches a
        // migration). The old Accounts file is never parsed (an error by
        // design, granting nothing), so it is left out of both sides; any
        // other error fails closed as one `unclassified` widening, refused
        // like the rest (review round 1).
        {
            let patch = Patch {
                renames: renames.iter().cloned().collect(),
                ..Patch::default()
            };
            let mut label = planned
                .iter()
                .map(|r| r.file.clone())
                .collect::<Vec<_>>()
                .join(", ");
            if label.is_empty() {
                label = LEGACY_ACCOUNTS_FILE.to_string();
            }
            let mut now = disk.clone();
            now.remove(LEGACY_ACCOUNTS_FILE);
            let mut then = after.clone();
            then.remove(LEGACY_ACCOUNTS_FILE);
            let found = self.classify_files(&label, now, then, &patch)?;
            self.consented(found, None)?;
        }
        let mut entries: Vec<HistoryEntry> = Vec::with_capacity(planned.len() + 1);
        let stop = |file: &str, cause: WriteError, written: bool, entries: Vec<HistoryEntry>| {
            if entries.is_empty() && !written {
                return cause;
            }
            WriteError::MigrationStopped {
                file: file.to_string(),
                migrated: entries.into_iter().map(|e| e.file).collect(),
                written,
                cause: Box::new(cause),
            }
        };
        // Story 4.18a, review round 2 (L1): each step's intent carries the
        // hash of the tracked files the migration classified, with the
        // steps before it applied, never of a later scan.
        let mut state = disk;
        for r in planned {
            if let Err(e) = self.unchanged(&r.file, &r.before) {
                return Err(stop(&r.file, e, false, entries));
            }
            let after_sha256 = sha256_hex(&r.after);
            let tracked = self.tracked_hash_of(&state);
            state.insert(r.file.clone(), r.after.clone());
            match self.write_step(
                actor.clone(),
                &r.file,
                Change {
                    kind: HistoryKind::Migration,
                    ref_entry: None,
                    before: r.before,
                    after: r.after,
                    audit: Vec::new(),
                },
                tracked,
            ) {
                Ok(entry) => entries.push(entry),
                Err(e) => {
                    let written = std::fs::read(self.root.join(&r.file))
                        .is_ok_and(|b| sha256_hex(&b) == after_sha256);
                    return Err(stop(&r.file, e, written, entries));
                }
            }
        }
        if let Some((file, before)) = removal {
            let tracked = self.tracked_hash_of(&state);
            let change = Change {
                kind: HistoryKind::Removal,
                ref_entry: None,
                before,
                after: Vec::new(),
                audit: Vec::new(),
            };
            match self.remove_step(actor, &file, change, tracked) {
                Ok(entry) => entries.push(entry),
                Err(e) => {
                    let written = !self.root.join(&file).exists();
                    return Err(stop(&file, e, written, entries));
                }
            }
        }
        Ok(entries)
    }

    /// A removal's intent, unlink and commit (story 2.13): the intent is
    /// committed first; the file is read once more, and a change since
    /// refuses with nothing removed; a crash after the unlink leaves the
    /// intent, which reconcile completes (the file is absent). The file is
    /// compared a last time under a name of its own (story 5.10), so what
    /// another program saved up to then is put back, not deleted.
    fn remove_step(
        &self,
        actor: Actor,
        file: &str,
        change: Change,
        tracked: Option<String>,
    ) -> Result<HistoryEntry, WriteError> {
        let Change {
            kind,
            ref_entry,
            before,
            after: _,
            audit,
        } = change;
        let empty = sha256_hex(b"");
        let intent = NewIntent {
            file: file.to_string(),
            kind,
            ref_entry,
            before_sha256: sha256_hex(&before),
            after_sha256: empty.clone(),
            diff: linediff::unified(file, &before, b""),
            before: before.clone(),
            after: Vec::new(),
            audit,
            tracked_before_sha256: tracked,
        };
        for p in self.history.pending_intents()? {
            if p.intent.file == file {
                self.settle(p)?;
            }
        }
        // Resolved again (exact name, no link) right before the read and
        // the unlink: a link put in its place is never removed as the file.
        self.resolve(file)?;
        let id = self.history.begin_intent(actor.clone(), intent)?;
        match self.read(file) {
            Ok(now) if now == before => {}
            Ok(_) => {
                let _ = self.history.drop_intent(actor, id);
                return Err(WriteError::ChangedOnDisk {
                    files: vec![file.to_string()],
                });
            }
            Err(e) => {
                // Nothing was removed: the intent goes too.
                let _ = self.history.drop_intent(actor, id);
                return Err(e);
            }
        }
        self.remember(file, &empty);
        #[cfg(feature = "test-support")]
        if self.failpoint(FailPoint::BeforeRename) {
            return Err(WriteError::Interrupted(
                "simulated crash before the file was removed".into(),
            ));
        }
        let path = self.root.join(file);
        if let Err(e) = self.resolve(file) {
            let _ = self.history.drop_intent(actor, id);
            return Err(e);
        }
        #[cfg(feature = "test-support")]
        {
            let hook = self.before_removal.lock().ok().and_then(|h| h.clone());
            if let Some(hook) = hook {
                hook();
            }
        }
        #[cfg(feature = "test-support")]
        let gap = self.before_put_back.lock().ok().and_then(|h| h.clone());
        #[cfg(not(feature = "test-support"))]
        let gap: Option<Arc<PutBackHook>> = None;
        if let Err(e) = take_away(&path, file, &before, gap.as_deref()) {
            let _ = self.history.drop_intent(actor, id);
            return Err(e);
        }
        let dir = path.parent().unwrap_or(&self.root).to_path_buf();
        std::fs::File::open(&dir)
            .and_then(|d| d.sync_all())
            .map_err(io(format!("cannot sync the folder of {file}")))?;
        #[cfg(feature = "test-support")]
        if self.failpoint(FailPoint::AfterRename) {
            return Err(WriteError::Interrupted(
                "simulated crash after the file was removed".into(),
            ));
        }
        Ok(self.history.commit_entry(actor, id)?)
    }

    /// Story 2.13 (*Put the old file back…*; AD-15, AD-16): re-creates
    /// the project's old `models/accounts.yaml` holding exactly `bytes` (a
    /// backup's, never emitted canonically), as a `create` entry placed
    /// without replacing anything, for the owner only and only in a
    /// project. Refused, with nothing written, when anything stands at that
    /// name or the bytes hold a secret-looking value. The project's check
    /// is not run: the file is an error by design (it was the project's
    /// state before the migration) and grants nothing.
    pub fn restore_legacy_accounts(
        &self,
        actor: Actor,
        bytes: Vec<u8>,
    ) -> Result<HistoryEntry, WriteError> {
        if !matches!(actor, Actor::Human { .. }) {
            return Err(WriteError::NotOwner {
                actor: actor.describe(),
            });
        }
        if self.user {
            return Err(WriteError::BadEdit(format!(
                "the writer of this Mac's Accounts file never writes {LEGACY_ACCOUNTS_FILE}; nothing was written"
            )));
        }
        let _one = self.serial()?;
        let file = LEGACY_ACCOUNTS_FILE.to_string();
        self.plain_config_path(&file)?;
        for p in self.history.pending_intents()? {
            if p.intent.file == file {
                self.settle(p)?;
            }
        }
        self.resolve_absent(&file)?;
        let lines = secret_lines(&file, &bytes);
        if !lines.is_empty() {
            return Err(WriteError::BadEdit(format!(
                "the {file} to restore holds a secret-looking value (line {}); nothing was written",
                Joined(&lines)
            )));
        }
        if bytes.is_empty() {
            return Err(WriteError::NoChange(format!(
                "the {file} to restore would be empty"
            )));
        }
        let after_sha256 = sha256_hex(&bytes);
        let intent = NewIntent {
            file: file.clone(),
            kind: HistoryKind::Create,
            ref_entry: None,
            before_sha256: sha256_hex(b""),
            after_sha256: after_sha256.clone(),
            diff: linediff::unified(&file, b"", &bytes),
            before: Vec::new(),
            after: bytes.clone(),
            audit: Vec::new(),
            tracked_before_sha256: self.tracked_hash(),
        };
        let id = self.history.begin_intent(actor.clone(), intent)?;
        self.remember(&file, &after_sha256);
        match self.place(&file, &bytes) {
            Ok(()) => {}
            Err(Written::No(e)) => {
                let _ = self.history.drop_intent(actor, id);
                self.forget_own_writes(&file);
                return Err(e);
            }
            Err(Written::Maybe(e)) => return Err(e),
        }
        Ok(self.history.commit_entry(actor, id)?)
    }

    /// `ChangedSince` (for a migration) unless `file` still holds `before`.
    fn unchanged(&self, file: &str, before: &[u8]) -> Result<(), WriteError> {
        if self.read(file)? == before {
            Ok(())
        } else {
            Err(WriteError::ChangedSince {
                file: file.to_string(),
                entry: String::new(),
            })
        }
    }

    /// AD-16's startup rule: completes each pending intent whose file holds
    /// its new bytes (audited as reconciled by `actor`) and drops the rest.
    pub fn reconcile(&self, actor: Actor) -> Result<ReconcileReport, WriteError> {
        let _one = self.serial()?;
        let mut report = ReconcileReport {
            completed: Vec::new(),
            dropped: Vec::new(),
            left_aside: self.left_aside.clone(),
        };
        for p in self.history.pending_intents()? {
            let id = p.id.clone();
            match self.settle_as(actor.clone(), p)? {
                Some(entry) => report.completed.push(entry),
                None => report.dropped.push(id),
            }
        }
        Ok(report)
    }

    /// Settles one pending intent by the writer itself (`System(config-writer)`).
    fn settle(&self, p: PendingIntent) -> Result<Option<HistoryEntry>, WriteError> {
        let system = Actor::System {
            component: "config-writer".into(),
        };
        self.settle_as(system, p)
    }

    /// Completes the intent when its file holds the new bytes (the entry),
    /// otherwise drops it (`None`).
    fn settle_as(
        &self,
        actor: Actor,
        p: PendingIntent,
    ) -> Result<Option<HistoryEntry>, WriteError> {
        let path = self.root.join(&p.intent.file);
        let holds_new = self.kind_of(&p.intent.file).is_some()
            && if deletes(p.intent.kind, &p.intent.after) {
                // A removal is written once the file is gone (story 2.13).
                matches!(std::fs::symlink_metadata(&path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            } else {
                std::fs::read(&path).is_ok_and(|b| sha256_hex(&b) == p.intent.after_sha256)
            };
        if holds_new {
            let entry = self.history.reconcile_intent(actor, p.id)?;
            self.remember(&entry.file, &entry.after_sha256);
            Ok(Some(entry))
        } else {
            self.history.drop_intent(actor, p.id)?;
            Ok(None)
        }
    }

    /// True when (file, sha256) is one of this writer's own writes.
    pub fn is_own_write(&self, file: &str, sha256: &str) -> bool {
        self.own
            .lock()
            .is_ok_and(|own| own.iter().any(|(f, h)| f == file && h == sha256))
    }

    /// Forgets the fingerprints of this writer's writes to `file` (story
    /// 1.9): the session calls it once a write returned, so they cover only
    /// writes in flight and a later outside save of the same bytes is
    /// announced.
    pub(crate) fn forget_own_writes(&self, file: &str) {
        if let Ok(mut own) = self.own.lock() {
            own.retain(|(f, _)| f != file);
        }
    }

    /// This writer's recent writes as (file, sha256), oldest first.
    pub fn own_writes(&self) -> Vec<(String, String)> {
        self.own
            .lock()
            .map(|own| own.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn remember(&self, file: &str, sha256: &str) {
        if let Ok(mut own) = self.own.lock() {
            if own.len() == OWN_WRITES {
                own.pop_front();
            }
            own.push_back((file.to_string(), sha256.to_string()));
        }
    }

    fn entry(&self, id: &str) -> Result<HistoryEntry, WriteError> {
        self.history
            .entry(id.to_string())?
            .ok_or_else(|| WriteError::UnknownEntry(id.to_string()))
    }

    /// The kind of the config file `file` names, by its plain path inside
    /// the project (not absolute, no `..`), whether or not it exists.
    fn plain_config_path(&self, file: &str) -> Result<FileKind, WriteError> {
        let refuse = |reason: &str| WriteError::BadPath {
            file: file.to_string(),
            reason: reason.to_string(),
        };
        if file.is_empty() {
            return Err(refuse("no file was named"));
        }
        if file.starts_with('/') || Path::new(file).is_absolute() {
            return Err(refuse(
                "an absolute path; name a config file by its path inside the project",
            ));
        }
        if file.split(['/', '\\']).any(|c| c == "..") {
            return Err(refuse("a path with `..`; name a file inside the project"));
        }
        self.kind_of(file).ok_or_else(|| refuse(self.not_written()))
    }

    /// Checks that a create may place `file` (already a plain config path):
    /// nothing stands at its name (by any spelling of it, so a
    /// case-insensitive volume does not open another file), each parent
    /// folder that exists is a real folder with that exact name and no link,
    /// and the rest can be made.
    fn resolve_absent(&self, file: &str) -> Result<(), WriteError> {
        let refuse = |reason: String| WriteError::BadPath {
            file: file.to_string(),
            reason,
        };
        let parts: Vec<&str> = file.split('/').collect();
        let mut path = self.root.clone();
        for (i, c) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            let listed: Vec<String> = std::fs::read_dir(&path)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            let lower = c.to_lowercase();
            let on_disk = listed
                .iter()
                .find(|n| n.as_str() == *c)
                .or_else(|| listed.iter().find(|n| n.to_lowercase() == lower));
            path.push(c);
            let Some(on_disk) = on_disk else {
                // Neither this component nor anything below it exists.
                return Ok(());
            };
            if last {
                return Err(refuse(if on_disk == c {
                    "the file already exists; a create never replaces a file (edit it instead)"
                        .into()
                } else {
                    format!(
                        "the file already exists as '{on_disk}'; a create never replaces a file"
                    )
                }));
            }
            if on_disk != c {
                return Err(refuse(format!(
                    "the folder's name on disk is '{on_disk}'; name it with its exact spelling"
                )));
            }
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.file_type().is_symlink() => {
                    return Err(refuse(
                        "a parent folder is a link; the writer writes inside the project only"
                            .into(),
                    ));
                }
                Ok(m) if !m.is_dir() => {
                    return Err(refuse(format!("'{c}' is not a folder")));
                }
                Ok(_) => {}
                Err(_) => return Ok(()),
            }
        }
        Ok(())
    }

    /// The kind of an existing config file named by `file`, or a refusal.
    fn resolve(&self, file: &str) -> Result<FileKind, WriteError> {
        let refuse = |reason: &str| WriteError::BadPath {
            file: file.to_string(),
            reason: reason.to_string(),
        };
        if file.is_empty() {
            return Err(refuse("no file was named"));
        }
        if file.starts_with('/') || Path::new(file).is_absolute() {
            return Err(refuse(
                "an absolute path; name a config file by its path inside the project",
            ));
        }
        if file.split(['/', '\\']).any(|c| c == "..") {
            return Err(refuse("a path with `..`; name a file inside the project"));
        }
        let kind = self
            .kind_of(file)
            .ok_or_else(|| refuse(self.not_written()))?;
        self.resolve_exact(file)?;
        Ok(kind)
    }

    /// Checks that `file` (a plain relative path) names an existing file by
    /// the exact name of each component, none of them a link.
    fn resolve_exact(&self, file: &str) -> Result<(), WriteError> {
        let refuse = |reason: &str| WriteError::BadPath {
            file: file.to_string(),
            reason: reason.to_string(),
        };
        // Each component must be the exact name listed in its folder (a
        // case-insensitive volume would open `ALPHA.md` as `alpha.md`), and
        // none may be a link: the write stays inside the project.
        let mut path = self.root.clone();
        for c in file.split('/') {
            let listed: Vec<String> = std::fs::read_dir(&path)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            exact_name(&listed, c).map_err(|reason| refuse(&reason))?;
            path.push(c);
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.file_type().is_symlink() => {
                    return Err(refuse(
                        "a link; the writer edits files inside the project only",
                    ));
                }
                Ok(_) => {}
                Err(_) => {
                    return Err(refuse(
                        "the file does not exist; the writer edits existing files only",
                    ));
                }
            }
        }
        if !path.is_file() {
            return Err(refuse("not a file"));
        }
        Ok(())
    }

    fn read(&self, file: &str) -> Result<Vec<u8>, WriteError> {
        std::fs::read(self.root.join(file)).map_err(io(format!("cannot read {file}")))
    }

    /// Checks the project with `after` in place of `file`, then runs the
    /// intent, write and commit sequence.
    fn step(&self, actor: Actor, file: &str, change: Change) -> Result<HistoryEntry, WriteError> {
        self.step_with(actor, file, change, None)
    }

    /// [`ConfigWriter::step`], refused (story 4.17, AD-15) when the change
    /// widens what the project may do and `consent` does not cover exactly
    /// that; a covered one records one `config.widened` note per widening.
    fn step_with(
        &self,
        actor: Actor,
        file: &str,
        mut change: Change,
        consent: Option<&WideningConsent>,
    ) -> Result<HistoryEntry, WriteError> {
        Self::refuse_agent(&actor)?;
        self.step_checks(file, &change.before, &change.after)?;
        let (notes, tracked) = self.guard(file, &change.after, consent, &self.plain())?;
        change.audit.extend(notes);
        self.write_step(actor, file, change, tracked)
    }

    /// [`ConfigWriter::step`]'s checks of a change from `before` to `after`.
    fn step_checks(&self, file: &str, before: &[u8], after: &[u8]) -> Result<(), WriteError> {
        // No key may reach History, an intent or a diff through the bytes
        // the file holds now: the owner removes it by hand first. Story
        // 12.49: nor through the bytes to write, where the validator below
        // does not see a key that is a model's name.
        for bytes in [before, after] {
            let lines = secret_lines_of(self.kind_of(file), file, bytes);
            if !lines.is_empty() {
                return Err(WriteError::Secret {
                    file: file.to_string(),
                    lines,
                });
            }
        }
        // Owner decision (2026-11-21): refused only when the change adds an
        // error the project does not already have (errors after ⊆ errors
        // before), so a project broken in several files is fixed one file
        // at a time. Errors are compared without their line, which an edit
        // may shift.
        let errors_now = self.errors(BTreeMap::new())?;
        let errors_after = self.errors(BTreeMap::from([(file.to_string(), after.to_vec())]))?;
        let new_errors = added_errors(errors_now, errors_after);
        if !new_errors.is_empty() {
            return Err(WriteError::Invalid {
                file: file.to_string(),
                findings: new_errors,
            });
        }
        Ok(())
    }

    /// Story 4.18b (AD-16, AD-17): user mode only. Records the user
    /// Accounts file's change made outside the app as one `outside_edit`
    /// History entry (nothing is written to the file), for a person's
    /// Reload that was shown the file with the hash `expected_sha256`.
    /// `Ok(None)` when the file holds what the app last wrote. Refused, with
    /// nothing recorded, for any actor but a person, in a project's writer,
    /// when the file no longer holds `expected_sha256` or holds a
    /// secret-looking value.
    pub fn take_in_outside_edit(
        &self,
        actor: Actor,
        expected_sha256: &str,
    ) -> Result<Option<HistoryEntry>, WriteError> {
        if !matches!(actor, Actor::Human { .. }) {
            return Err(WriteError::NotOwner {
                actor: actor.describe(),
            });
        }
        if !self.user {
            return Err(WriteError::BadEdit(
                "only this Mac's Accounts file takes in an outside edit here; a project's take a Reload of the approved grant set".into(),
            ));
        }
        let _one = self.serial()?;
        let file = USER_ACCOUNTS_FILE;
        let after = std::fs::read(self.root.join(file)).unwrap_or_default();
        if sha256_hex(&after) != expected_sha256 {
            return Err(WriteError::ChangedOnDisk {
                files: vec![file.to_string()],
            });
        }
        let before = self
            .history
            .entries(Some(file.to_string()))?
            .pop()
            .map(|e| e.after)
            .unwrap_or_default();
        if before == after {
            return Ok(None);
        }
        let lines = secret_lines_of(self.kind_of(file), file, &after);
        if !lines.is_empty() {
            return Err(WriteError::Secret {
                file: file.to_string(),
                lines,
            });
        }
        let intent = NewIntent {
            file: file.to_string(),
            kind: HistoryKind::OutsideEdit,
            ref_entry: None,
            before_sha256: sha256_hex(&before),
            after_sha256: sha256_hex(&after),
            diff: linediff::unified(file, &before, &after),
            before,
            after: after.clone(),
            audit: Vec::new(),
            tracked_before_sha256: None,
        };
        let id = self.history.begin_intent(actor.clone(), intent)?;
        if std::fs::read(self.root.join(file)).unwrap_or_default() != after {
            let _ = self.history.drop_intent(actor, id);
            return Err(WriteError::ChangedOnDisk {
                files: vec![file.to_string()],
            });
        }
        self.remember(file, &sha256_hex(&after));
        Ok(Some(self.history.commit_entry(actor, id)?))
    }

    /// The intent, write and commit sequence of a change already checked
    /// (the secret check of the current bytes runs again). Refused with
    /// `ChangedOnDisk`, writing nothing, when the file no longer holds
    /// `before` once the intent is recorded. `tracked` is the approved grant
    /// set's hash of the tracked files the change was classified on (story
    /// 4.18a, review round 2, L1), carried in the intent as it is.
    fn write_step(
        &self,
        actor: Actor,
        file: &str,
        change: Change,
        tracked: Option<String>,
    ) -> Result<HistoryEntry, WriteError> {
        self.write_step_bound(actor, file, change, tracked, None)
    }

    /// [`ConfigWriter::write_step`], its intent bound to a person's apply
    /// of a Proposal when `bound` names one (story 4.33b).
    fn write_step_bound(
        &self,
        actor: Actor,
        file: &str,
        change: Change,
        tracked: Option<String>,
        bound: Option<(Actor, &str)>,
    ) -> Result<HistoryEntry, WriteError> {
        let begun = match bound {
            Some((by, proposal)) => Begun::Proposal(by, proposal),
            None => Begun::Plain,
        };
        self.write_step_reaching(actor, file, change, tracked, begun, &mut false)
    }

    /// [`ConfigWriter::write_step_bound`]; a failure leaves `reached` true
    /// when the new bytes may have reached the file (story 5.33).
    fn write_step_reaching(
        &self,
        actor: Actor,
        file: &str,
        change: Change,
        tracked: Option<String>,
        begun: Begun<'_>,
        reached: &mut bool,
    ) -> Result<HistoryEntry, WriteError> {
        Self::refuse_agent(&actor)?;
        let Change {
            kind,
            ref_entry,
            before,
            after,
            audit,
        } = change;
        let lines = secret_lines_of(self.kind_of(file), file, &before);
        if !lines.is_empty() {
            return Err(WriteError::Secret {
                file: file.to_string(),
                lines,
            });
        }
        let after_sha256 = sha256_hex(&after);
        // Story 4.52: what a note says of the change, before the diff.
        let said: String = audit
            .iter()
            .filter_map(|note| note.args.get(SAID))
            .map(|words| format!("{words}\n"))
            .collect();
        let intent = NewIntent {
            file: file.to_string(),
            kind,
            ref_entry,
            before_sha256: sha256_hex(&before),
            after_sha256: after_sha256.clone(),
            diff: said + &linediff::unified(file, &before, &after),
            before,
            after,
            audit,
            tracked_before_sha256: tracked,
        };
        let bytes = intent.after.clone();
        // An intent of this file left pending while the writer ran is settled
        // first, as at the next start; this write changes the file's hash.
        for p in self.history.pending_intents()? {
            if p.intent.file == file {
                self.settle(p)?;
            }
        }
        let before_now = intent.before.clone();
        let mut before_write = None;
        let id = match begun {
            Begun::Proposal(by, proposal) => {
                self.history
                    .begin_proposal_intent(by, intent, proposal.to_string())?
            }
            Begun::Decided(notes, step) => {
                before_write = Some(step);
                self.history
                    .begin_decided_intent(actor.clone(), intent, notes)?
            }
            Begun::Plain => self.history.begin_intent(actor.clone(), intent)?,
        };
        // The file is read again here, after the (slow) validation and the
        // durable intent: a save made outside the app since the change was
        // built is never overwritten or left out of History, and the intent
        // goes (refactor sweep, deferred from story 1.10's review).
        if self.read(file)? != before_now {
            let _ = self.history.drop_intent(actor, id);
            return Err(WriteError::ChangedOnDisk {
                files: vec![file.to_string()],
            });
        }
        if let Some(step) = before_write
            && let Err(words) = step()
        {
            let _ = self.history.drop_intent(actor, id);
            return Err(WriteError::Interrupted(words));
        }
        // Remembered before the rename, so the watcher never sees it as outside.
        self.remember(file, &after_sha256);
        match self.replace(file, &bytes) {
            Ok(()) => *reached = true,
            Err(Written::No(e)) => {
                // Nothing reached the file: the intent goes (best effort; a
                // left intent is dropped by the next reconcile).
                let _ = self.history.drop_intent(actor, id);
                return Err(e);
            }
            Err(Written::Maybe(e)) => {
                *reached = true;
                return Err(e);
            }
        }
        Ok(self.history.commit_entry(actor, id)?)
    }

    /// The project's error findings, with `overrides` read instead of disk.
    fn errors(&self, overrides: BTreeMap<String, Vec<u8>>) -> Result<Vec<Finding>, WriteError> {
        if self.user {
            let mut files = self.scan();
            files.extend(overrides);
            return Ok(user_errors(&files));
        }
        let loaded =
            load_full(&self.root, overrides, self.load_options()).map_err(|e| match e {
                LoadError::NotFound(p) | LoadError::NotADirectory(p) => WriteError::BadPath {
                    file: p.display().to_string(),
                    reason: "the project folder is gone".into(),
                },
            })?;
        Ok(loaded
            .findings
            .into_iter()
            .filter(|f| f.severity == Severity::Error)
            .collect())
    }

    /// The project's error findings when its tracked files are exactly
    /// `files` (see [`load_exact`]).
    fn errors_exact(&self, files: BTreeMap<String, Vec<u8>>) -> Result<Vec<Finding>, WriteError> {
        if self.user {
            return Ok(user_errors(&files));
        }
        let loaded = load_exact(&self.root, files, self.load_options()).map_err(|e| match e {
            LoadError::NotFound(p) | LoadError::NotADirectory(p) => WriteError::BadPath {
                file: p.display().to_string(),
                reason: "the project folder is gone".into(),
            },
        })?;
        Ok(loaded
            .findings
            .into_iter()
            .filter(|f| f.severity == Severity::Error)
            .collect())
    }

    /// The tracked files as they are on disk: the project's, or (user mode)
    /// the user Accounts file when it exists.
    fn scan(&self) -> BTreeMap<String, Vec<u8>> {
        if self.user {
            return std::fs::read(self.root.join(USER_ACCOUNTS_FILE))
                .ok()
                .map(|b| BTreeMap::from([(USER_ACCOUNTS_FILE.to_string(), b)]))
                .unwrap_or_default();
        }
        crate::session::scan(&self.root)
    }

    /// Story 4.18a, review round 1 (AD-15, AD-16): the approved grant
    /// set's hash of the project's tracked files as read now, carried in
    /// the next intent (`tracked_before_sha256`); none in user mode (this
    /// Mac's Accounts file has no approved set).
    fn tracked_hash(&self) -> Option<String> {
        self.tracked_hash_of(&self.scan())
    }

    /// [`ConfigWriter::tracked_hash`] of files already read. Story 12.49:
    /// none while a file holds a model's name that is shaped as a key, as
    /// the store would copy every file, and the name with them, into the
    /// next approved set.
    fn tracked_hash_of(&self, files: &BTreeMap<String, Vec<u8>>) -> Option<String> {
        (!self.user && crate::key_models(files).is_empty()).then(|| crate::hash_grant_files(files))
    }

    /// The options of a new temp file: owner-only (0600) in user mode.
    fn new_file(&self) -> std::fs::OpenOptions {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        if self.user {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        o
    }

    /// A create's placement (AD-16): missing parent folders, a new temp
    /// file, fsync, a hard link to the final name (which fails when the name
    /// exists), removal of the temp file, fsync of the folder.
    fn place(&self, file: &str, bytes: &[u8]) -> Result<(), Written> {
        let path = self.root.join(file);
        let dir = path.parent().unwrap_or(&self.root).to_path_buf();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let tmp = dir.join(format!(".{name}{TMP_SUFFIX}"));
        let written = (|| -> Result<(), WriteError> {
            // Each missing parent is made one folder at a time, so a link
            // that appeared meanwhile is not followed without being seen.
            let mut at = self.root.clone();
            let parents: Vec<&str> = file.split('/').collect();
            for c in &parents[..parents.len().saturating_sub(1)] {
                at.push(c);
                match std::fs::symlink_metadata(&at) {
                    Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {}
                    Ok(_) => {
                        return Err(WriteError::BadPath {
                            file: file.to_string(),
                            reason: format!(
                                "'{c}' is not a folder (a file or a link); the writer writes inside the project only"
                            ),
                        });
                    }
                    Err(_) => {
                        std::fs::create_dir(&at)
                            .map_err(io(format!("cannot create the folder {}", at.display())))?;
                        // The new folder's entry is made durable in its
                        // parent, as the file's is in its folder below.
                        let parent = at.parent().unwrap_or(&self.root);
                        std::fs::File::open(parent)
                            .and_then(|d| d.sync_all())
                            .map_err(io(format!("cannot sync the folder of {}", at.display())))?;
                    }
                }
            }
            match std::fs::symlink_metadata(&tmp) {
                Ok(m) if m.is_dir() => std::fs::remove_dir_all(&tmp),
                Ok(_) => std::fs::remove_file(&tmp),
                Err(_) => Ok(()),
            }
            .map_err(io(format!("cannot remove {}", tmp.display())))?;
            let mut f = self
                .new_file()
                .open(&tmp)
                .map_err(io(format!("cannot create {}", tmp.display())))?;
            f.write_all(bytes)
                .map_err(io(format!("cannot write {}", tmp.display())))?;
            f.sync_all()
                .map_err(io(format!("cannot sync {}", tmp.display())))?;
            Ok(())
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(Written::No(e));
        }
        #[cfg(feature = "test-support")]
        if self.failpoint(FailPoint::BeforeRename) {
            return Err(Written::Maybe(WriteError::Interrupted(
                "simulated crash before the file was placed".into(),
            )));
        }
        let linked = std::fs::hard_link(&tmp, &path);
        #[cfg(feature = "test-support")]
        let linked = if self.failpoint(FailPoint::NoHardLinks) {
            // Undo the link the test volume allowed, then refuse as a
            // volume without hard links does.
            if linked.is_ok() {
                let _ = std::fs::remove_file(&path);
            }
            Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
        } else {
            linked
        };
        if let Err(e) = linked {
            let _ = std::fs::remove_file(&tmp);
            return Err(Written::No(
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    WriteError::BadPath {
                    file: file.to_string(),
                    reason: "the file already exists (it appeared while the create ran); a create never replaces a file, so it was left as it is".into(),
                }
                } else {
                    WriteError::BadEdit(format!(
                        "{file} cannot be placed by a hard link ({e}); a new config file is only ever placed that way, so that it can never replace a file, and this volume refuses hard links. Nothing was written: create the file by hand, or keep the project on a volume that supports hard links"
                    ))
                },
            ));
        }
        // The file stands under its name from here on: a failure leaves the
        // intent for the next reconcile.
        std::fs::remove_file(&tmp)
            .map_err(io(format!("cannot remove {}", tmp.display())))
            .map_err(Written::Maybe)?;
        std::fs::File::open(&dir)
            .and_then(|d| d.sync_all())
            .map_err(io(format!("cannot sync the folder of {file}")))
            .map_err(Written::Maybe)?;
        #[cfg(feature = "test-support")]
        if self.failpoint(FailPoint::AfterRename) {
            return Err(Written::Maybe(WriteError::Interrupted(
                "simulated crash after the file was placed".into(),
            )));
        }
        Ok(())
    }

    #[cfg(feature = "test-support")]
    fn failpoint(&self, at: FailPoint) -> bool {
        self.fail.lock().is_ok_and(|f| *f == Some(at))
    }

    /// Temp file, mode, fsync, rename, fsync of the folder.
    fn replace(&self, file: &str, bytes: &[u8]) -> Result<(), Written> {
        let path = self.root.join(file);
        let dir = path.parent().unwrap_or(&self.root).to_path_buf();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let tmp = dir.join(format!(".{name}{TMP_SUFFIX}"));
        let written = (|| -> Result<(), WriteError> {
            #[allow(unused_mut)]
            let mut perms = std::fs::metadata(&path)
                .map_err(io(format!("cannot read {file}")))?
                .permissions();
            #[cfg(unix)]
            if self.user {
                use std::os::unix::fs::PermissionsExt;
                perms.set_mode(0o600);
            }
            // Whatever stands at the temp path (a file, a link, a folder) goes
            // first, and the temp file is created new: a link is never followed.
            match std::fs::symlink_metadata(&tmp) {
                Ok(m) if m.is_dir() => std::fs::remove_dir_all(&tmp),
                Ok(_) => std::fs::remove_file(&tmp),
                Err(_) => Ok(()),
            }
            .map_err(io(format!("cannot remove {}", tmp.display())))?;
            let mut f = self
                .new_file()
                .open(&tmp)
                .map_err(io(format!("cannot create {}", tmp.display())))?;
            f.write_all(bytes)
                .map_err(io(format!("cannot write {}", tmp.display())))?;
            f.set_permissions(perms)
                .map_err(io(format!("cannot set the mode of {}", tmp.display())))?;
            f.sync_all()
                .map_err(io(format!("cannot sync {}", tmp.display())))?;
            Ok(())
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(Written::No(e));
        }
        #[cfg(feature = "test-support")]
        if self.failpoint(FailPoint::BeforeRename) {
            return Err(Written::Maybe(WriteError::Interrupted(
                "simulated crash before the rename".into(),
            )));
        }
        if let Err(e) = std::fs::rename(&tmp, &path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(Written::No(WriteError::Io {
                context: format!("cannot replace {file}"),
                source: e,
            }));
        }
        std::fs::File::open(&dir)
            .and_then(|d| d.sync_all())
            .map_err(io(format!("cannot sync the folder of {file}")))
            .map_err(Written::Maybe)?;
        #[cfg(feature = "test-support")]
        if self.failpoint(FailPoint::AfterRename) {
            return Err(Written::Maybe(WriteError::Interrupted(
                "simulated crash after the rename".into(),
            )));
        }
        Ok(())
    }
}

/// The errors of the user Accounts file in `files` (none when it is absent).
fn user_errors(files: &BTreeMap<String, Vec<u8>>) -> Vec<Finding> {
    files
        .get(USER_ACCOUNTS_FILE)
        .map(|bytes| crate::user_accounts::load_bytes(USER_ACCOUNTS_FILE, bytes).findings)
        .unwrap_or_default()
        .into_iter()
        .filter(|f| f.severity == Severity::Error)
        .collect()
}

/// Story 3.26: gives a project folder just copied from a fixture (never
/// opened, so it has no History) its fixed `project_id`: one line after
/// `schema_version` in `company.yaml`, every other byte kept. Refused when
/// `id` is not a UUIDv7, when the file already holds a `project_id` or has no
/// `schema_version` line.
pub fn seed_project_id(root: &Path, id: &str) -> Result<(), String> {
    if am_domain::ProjectId::parse(id).is_none() {
        return Err(format!("'{id}' is not a project id (a lowercase UUIDv7)"));
    }
    let file = root.join("company.yaml");
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let doc =
        canon::parse(FileKind::Company, &text).map_err(|e| format!("{}: {e}", file.display()))?;
    if canon::has_top_key(&doc.tree, "project_id") {
        return Err(format!("{} already holds a project_id", file.display()));
    }
    let after = insert_after_schema_version(&text, &format!("project_id: {id}"))
        .ok_or_else(|| format!("{} has no `schema_version:` line", file.display()))?;
    // Atomic: a temporary file beside it, then a rename over it.
    let tmp = root.join(format!(".company.yaml.tmp-{}", std::process::id()));
    let done = std::fs::write(&tmp, after).and_then(|_| std::fs::rename(&tmp, &file));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done.map_err(|e| format!("{}: {e}", file.display()))
}

/// Story 3.26 (review round 1): a new project folder at `dest`, copied from
/// the template project at `template` and given `project_id` `id`. Built in
/// a temporary sibling of `dest` and renamed into place, so `dest` either
/// holds the whole project or does not exist; a failure removes the
/// temporary folder. `dest` must not exist. Nothing is written into the
/// template. Story 4.18a, review round 2 (L3, L6): a template holding a
/// symbolic link anywhere in its tree (a linked file or folder) is refused,
/// naming the link, before anything is made: the copy is exactly the
/// template's own files.
pub fn create_project_from_template(template: &Path, dest: &Path, id: &str) -> Result<(), String> {
    create_from_template(template, dest, id, &|| {})
}

/// [`create_project_from_template`] with `after_check` run once after the
/// link check and before the copy (tests only: a swap the copy must catch).
#[cfg(feature = "test-support")]
pub fn create_project_from_template_with(
    template: &Path,
    dest: &Path,
    id: &str,
    after_check: &dyn Fn(),
) -> Result<(), String> {
    create_from_template(template, dest, id, after_check)
}

/// Story 4.18b (PR 213's round-2 low L3): the template folder itself must
/// not be a link (its own entry, not followed), and each file is opened
/// and checked to be the file the walk saw ([`copy_tree`]).
fn create_from_template(
    template: &Path,
    dest: &Path,
    id: &str,
    after_check: &dyn Fn(),
) -> Result<(), String> {
    if dest.exists() {
        return Err(format!("{} already exists", dest.display()));
    }
    match std::fs::symlink_metadata(template) {
        Ok(m) if m.file_type().is_symlink() => {
            return Err(format!(
                "the template {} is a symbolic link; a project is made only from a template folder that is not a link, and nothing was made",
                template.display()
            ));
        }
        Ok(m) if !m.is_dir() => {
            return Err(format!(
                "the template {} is not a folder, and nothing was made",
                template.display()
            ));
        }
        Ok(_) => {}
        Err(e) => return Err(format!("{}: {e}", template.display())),
    }
    match first_link(template, Path::new("")) {
        Ok(None) => {}
        Ok(Some(link)) => {
            return Err(format!(
                "the template {} holds a symbolic link at {}; a project is made only from a template with no link in it, and nothing was made",
                template.display(),
                link.display()
            ));
        }
        Err(e) => return Err(format!("{}: {e}", template.display())),
    }
    after_check();
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| format!("{} has no parent folder", dest.display()))?;
    let name = dest
        .file_name()
        .ok_or_else(|| format!("{} is not a folder name", dest.display()))?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let tmp = parent.join(format!(
        ".{}.tmp-{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    let built = (|| {
        if tmp.exists() {
            std::fs::remove_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        }
        copy_tree(template, &tmp).map_err(|e| format!("{}: {e}", template.display()))?;
        seed_project_id(&tmp, id)?;
        std::fs::rename(&tmp, dest).map_err(|e| format!("{}: {e}", dest.display()))
    })();
    if built.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    built
}

/// Story 3.13 (owner, 2026-12-03: one local model is set in a
/// scratch copy, never in the reference sample): points every model seat
/// of the project at `root` at `account`'s `model` and drops its
/// `fallback:` list. Only a seat file whose frontmatter holds a top-level
/// `model:` changes; its `model:` block is replaced and its `fallback:`
/// block removed, every other byte (the body included) kept. Each file is
/// replaced atomically (a temporary file beside it, then a rename). Only
/// before the project's first open: a folder holding the open marker, or
/// one that is not a project, is refused in words with nothing written.
/// Returns the ids of the model seats, sorted.
pub fn set_every_seat_model(
    root: &Path,
    account: &str,
    model: &str,
) -> Result<Vec<String>, String> {
    set_models(root, None, account, model)
}

/// [`set_every_seat_model`] for the seats named in `seats` alone (owner,
/// 2026-12-07: a reviewer's own model in a scratch copy), under the same
/// rules. A name with no seat file, or a seat with no `model:`, is not among
/// the ids returned.
pub fn set_seat_models(
    root: &Path,
    seats: &[String],
    account: &str,
    model: &str,
) -> Result<Vec<String>, String> {
    set_models(root, Some(seats), account, model)
}

fn set_models(
    root: &Path,
    only: Option<&[String]>,
    account: &str,
    model: &str,
) -> Result<Vec<String>, String> {
    if !root.join("company.yaml").is_file() {
        return Err(format!(
            "{} is not a project folder (it has no company.yaml)",
            root.display()
        ));
    }
    if root.join(am_domain::runtime::OPEN_MARKER).exists() {
        return Err(format!(
            "{} has been opened already; a seat model is set this way only before the first open",
            root.display()
        ));
    }
    if am_domain::redaction::key_shaped_model(model) {
        return Err(
            "the model name given looks like a key, so it was not written; keys live in the Keychain"
                .into(),
        );
    }
    let account = yaml_scalar(account, "Account")?;
    let model = yaml_scalar(model, "model")?;
    let seats = root.join("seats");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&seats)
        .map_err(|e| format!("{}: {e}", seats.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "md"))
        .filter(|p| {
            only.is_none_or(|only| {
                p.file_stem()
                    .is_some_and(|s| only.iter().any(|id| s == id.as_str()))
            })
        })
        .collect();
    files.sort();
    let mut changes = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let Some(after) = with_seat_model(&text, &account, &model)
            .map_err(|e| format!("{}: {e}", file.display()))?
        else {
            continue;
        };
        let id = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        changes.push((id, file.clone(), text, after));
    }
    let mut ids = Vec::new();
    for (id, file, before, after) in changes {
        if before != after {
            let name = file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let tmp = file.with_file_name(format!(".{name}.tmp-{}", std::process::id()));
            let done = std::fs::write(&tmp, after).and_then(|_| std::fs::rename(&tmp, &file));
            if done.is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
            done.map_err(|e| format!("{}: {e}", file.display()))?;
        }
        ids.push(id);
    }
    // By id, not by file name: `a-2.md` sorts before `a.md`.
    ids.sort();
    Ok(ids)
}

/// `value` as a YAML scalar: plain when it holds only safe characters,
/// else double-quoted; one with a control character is refused.
fn yaml_scalar(value: &str, what: &str) -> Result<String, String> {
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(format!(
            "the {what} name '{}' is empty or holds a control character",
            value.escape_debug()
        ));
    }
    let plain = value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/'))
        || (value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/' | ':'))
            && value
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
            && !value.ends_with(':'));
    if plain {
        Ok(value.to_string())
    } else {
        serde_json::to_string(value).map_err(|e| e.to_string())
    }
}

/// A seat file's text with its top-level `model:` block replaced and its
/// `fallback:` block removed; `None` for a seat with no `model:` (a Human
/// seat). The body after the frontmatter is kept byte for byte.
fn with_seat_model(text: &str, account: &str, model: &str) -> Result<Option<String>, String> {
    let rest = text
        .strip_prefix("---\n")
        .ok_or("a seat file opens with a `---` line")?;
    let end = rest
        .find("\n---\n")
        .or_else(|| rest.strip_suffix("\n---").map(|r| r.len()))
        .ok_or("its frontmatter has no closing `---` line")?;
    let (front, tail) = rest.split_at(end + 1);
    let top = |l: &str, key: &str| {
        l.strip_prefix(key)
            .is_some_and(|r| r.trim_start_matches([' ', '\t']).starts_with(':'))
    };
    let nested = |l: &str| l.starts_with([' ', '\t', '-', '#']) || l.trim().is_empty();
    if !front.split_inclusive('\n').any(|l| top(l, "model")) {
        return Ok(None);
    }
    let mut out = String::from("---\n");
    let mut skipping = false;
    for l in front.split_inclusive('\n') {
        if skipping && nested(l) && !l.starts_with("---") {
            continue;
        }
        skipping = false;
        if top(l, "model") {
            out.push_str(&format!("model:\n  account: {account}\n  model: {model}\n"));
            skipping = true;
        } else if top(l, "fallback") {
            skipping = true;
        } else {
            out.push_str(l);
        }
    }
    out.push_str(tail);
    Ok(Some(out))
}

/// Story 4.18a, review round 2 (L3, L6): the path, relative to `root`, of
/// the first symbolic link (a linked file or folder) in the tree under
/// `root`, never following one; `None` when it holds no link. Sorted, so the
/// same tree names the same link.
fn first_link(root: &Path, rel: &Path) -> std::io::Result<Option<PathBuf>> {
    let mut entries = std::fs::read_dir(root.join(rel))?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let here = rel.join(entry.file_name());
        // `file_type` does not follow a link.
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Ok(Some(here));
        }
        if kind.is_dir()
            && let Some(link) = first_link(root, &here)?
        {
            return Ok(Some(link));
        }
    }
    Ok(None)
}

/// Copies a folder tree by streams (never `fs::copy`: clonefile fails under
/// cloud folders). A symbolic link is never followed: it is refused (story
/// 4.18a, review round 2, L3). Story 4.18b (PR 213's round-2 low L3): the
/// root is checked not to be a link, a folder is checked again (not
/// followed) right before it is walked, and each file is opened and checked
/// to be the very file the walk saw (device and inode), so a link swapped
/// in after the check is refused, not read through.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    let linked = |path: &Path| {
        std::io::Error::other(format!(
            "{} is a symbolic link; a template is copied only with no link in it",
            path.display()
        ))
    };
    if std::fs::symlink_metadata(from)?.file_type().is_symlink() {
        return Err(linked(from));
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let path = entry.path();
        // Not followed: the entry itself.
        let seen = std::fs::symlink_metadata(&path)?;
        if seen.file_type().is_symlink() {
            return Err(linked(&path));
        }
        if seen.is_dir() {
            copy_tree(&path, &target)?;
            continue;
        }
        let mut file = std::fs::File::open(&path)?;
        let opened = file.metadata()?;
        if !same_file(&seen, &opened) {
            return Err(linked(&path));
        }
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut bytes)?;
        std::fs::write(&target, bytes)?;
    }
    Ok(())
}

/// Whether two metadata name the same file (device and inode).
#[cfg(unix)]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino() && b.is_file()
}

/// Off Unix, the file kind alone (v1 builds macOS only, AD-47).
#[cfg(not(unix))]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    a.is_file() && b.is_file() && a.len() == b.len()
}

/// `text` with `line` inserted after its first top-level `schema_version:`
/// line, ending as that line ends (a last line without one gets the file's
/// line ending before the new line). `None` without such a line.
fn insert_after_schema_version(text: &str, line: &str) -> Option<String> {
    let crlf = text.contains("\r\n");
    let mut out = String::with_capacity(text.len() + line.len() + 2);
    let mut done = false;
    for l in text.split_inclusive('\n') {
        out.push_str(l);
        if done {
            continue;
        }
        let is_version = l
            .strip_prefix("schema_version")
            .is_some_and(|rest| rest.trim_start_matches([' ', '\t']).starts_with(':'));
        if !is_version {
            continue;
        }
        let ending = if l.ends_with("\r\n") {
            "\r\n"
        } else if l.ends_with('\n') {
            "\n"
        } else {
            let e = if crlf { "\r\n" } else { "\n" };
            out.push_str(e);
            e
        };
        out.push_str(line);
        out.push_str(ending);
        done = true;
    }
    done.then_some(out)
}

/// Refuses an Undo or Restore of a `removal` entry (story 2.13): the one
/// way back is Put the old file back… on the Account card, which re-creates
/// the file byte for byte from its backup.
fn refuse_removal(entry: &HistoryEntry, action: &str) -> Result<(), WriteError> {
    if !deletes(entry.kind, &entry.after) {
        return Ok(());
    }
    if canon::kind_of(&entry.file) == Some(FileKind::Seat) {
        return Err(WriteError::BadEdit(format!(
            "{}: entry {} deleted the file, so there is nothing of it to {action}; undo that entry to bring the file back",
            entry.file, entry.id
        )));
    }
    Err(WriteError::BadEdit(format!(
        "{}: entry {} removed the file when its Accounts moved to this Mac, so an {action} of it is refused; use Put the old file back… on the Account card in Models & Costs, which re-creates it from its backup",
        entry.file, entry.id
    )))
}

/// Whether a write of `kind` leaving `after` is written once its file is
/// gone: a removal, or the Undo of a seat's create (story 5.10).
fn deletes(kind: HistoryKind, after: &[u8]) -> bool {
    kind == HistoryKind::Removal || (kind == HistoryKind::Undo && after.is_empty())
}

/// Refuses an Undo or Restore of an outside edit that would create or
/// delete its file (story 1.9): in an `outside_edit` entry an empty side
/// means the file was absent, and the writer never creates or deletes a
/// config file. `undo` writes `before` back, `restore` writes `after`.
fn refuse_absent(entry: &HistoryEntry, undo: bool) -> Result<(), WriteError> {
    if entry.kind != HistoryKind::OutsideEdit {
        return Ok(());
    }
    let action = if undo { "undo" } else { "restore" };
    let target = if undo { &entry.before } else { &entry.after };
    let words = if target.is_empty() {
        "would delete the file; the app never deletes a config file, so delete it by hand"
    } else if undo && entry.after.is_empty() {
        "would create the file again; the app never creates a config file, so create it by hand (this entry holds its earlier content)"
    } else {
        return Ok(());
    };
    Err(WriteError::BadEdit(format!(
        "{}: entry {} recorded a change made outside the app, and to {action} it {words}",
        entry.file, entry.id
    )))
}

/// One change to an existing file, on its way through the intent, write and
/// commit sequence.
struct Change {
    kind: HistoryKind,
    /// The entry an Undo or Restore acts on.
    ref_entry: Option<String>,
    before: Vec<u8>,
    after: Vec<u8>,
    /// Audit entries the History port writes with the commit (story 2.1).
    audit: Vec<AuditNote>,
}

/// A failed replace: `No` when the file kept its bytes for certain, `Maybe`
/// when the intent must stay for the next reconcile.
enum Written {
    No(WriteError),
    Maybe(WriteError),
}

/// The folders that hold config files (where temp files can be left).
fn config_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.to_path_buf(), root.join("models")];
    dirs.extend(FOLDERS.iter().map(|(f, _)| root.join(f)));
    if let Ok(read) = std::fs::read_dir(root.join("skills")) {
        let mut skills: Vec<PathBuf> = read
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect();
        skills.sort();
        dirs.extend(skills);
    }
    dirs
}

/// The canonical bytes of the config file `file` holding `bytes`: what the
/// writer would write for an edit that changes nothing.
pub fn canonical_bytes(file: &str, bytes: &[u8]) -> Result<Vec<u8>, WriteError> {
    let user = (file == USER_ACCOUNTS_FILE).then_some(FileKind::Accounts);
    let kind = user
        .or_else(|| canon::kind_of(file))
        .ok_or_else(|| WriteError::BadPath {
            file: file.to_string(),
            reason: "not a config file the app writes".into(),
        })?;
    let text = std::str::from_utf8(bytes).map_err(|_| WriteError::NotEditable {
        file: file.to_string(),
        reason: "it is not UTF-8 text".into(),
    })?;
    let doc = canon::parse(kind, text).map_err(|reason| WriteError::NotEditable {
        file: file.to_string(),
        reason,
    })?;
    canon::emit(&doc)
        .map(String::into_bytes)
        .map_err(|e| WriteError::BadEdit(format!("{file}: {e}")))
}

/// Every config file of the project at `root` that the writer may edit, as
/// sorted project-relative paths.
pub fn config_files(root: &Path) -> Vec<String> {
    let mut out = BTreeSet::new();
    let mut add = |rel: String| {
        if canon::kind_of(&rel).is_some() && root.join(&rel).is_file() {
            out.insert(rel);
        }
    };
    add("company.yaml".into());
    add("tools.yaml".into());
    for m in MODEL_FILES {
        add(format!("models/{m}.yaml"));
    }
    for (folder, _) in FOLDERS {
        if let Ok(read) = std::fs::read_dir(root.join(folder)) {
            for e in read.flatten() {
                add(format!("{folder}/{}", e.file_name().to_string_lossy()));
            }
        }
    }
    if let Ok(read) = std::fs::read_dir(root.join("skills")) {
        for e in read.flatten() {
            add(format!(
                "skills/{}/SKILL.md",
                e.file_name().to_string_lossy()
            ));
        }
    }
    out.into_iter().collect()
}

/// How `wanted` matches the names listed in its folder: `Ok` for an exact
/// entry, otherwise the refusal's words (naming the on-disk name when only
/// the case differs).
fn exact_name(listed: &[String], wanted: &str) -> Result<(), String> {
    if listed.iter().any(|n| n == wanted) {
        return Ok(());
    }
    let lower = wanted.to_lowercase();
    match listed.iter().find(|n| n.to_lowercase() == lower) {
        Some(on_disk) => Err(format!(
            "the name on disk is '{on_disk}'; name the file with its exact spelling"
        )),
        None => Err("the file does not exist; the writer edits existing files only".into()),
    }
}

/// The errors in `after` that `before` does not account for, matched as a
/// multiset on (file, message, fix): the line is left out because an edit
/// may move an error it did not cause.
pub(crate) fn added_errors(before: Vec<Finding>, after: Vec<Finding>) -> Vec<Finding> {
    let mut known: BTreeMap<(String, String, String), usize> = BTreeMap::new();
    for f in before {
        *known.entry((f.file, f.message, f.fix)).or_default() += 1;
    }
    after
        .into_iter()
        .filter(
            |f| match known.get_mut(&(f.file.clone(), f.message.clone(), f.fix.clone())) {
                Some(n) if *n > 0 => {
                    *n -= 1;
                    false
                }
                _ => true,
            },
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{exact_name, seed_project_id};

    #[test]
    fn seed_project_id_inserts_once_and_keeps_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("company.yaml");
        let text = "schema_version: 2\nname: X\ntimezone: UTC\n";
        std::fs::write(&file, text).unwrap();
        let id = "0193a4b2-7c3e-7a10-8f5d-6b2e9c41d0a7";
        seed_project_id(dir.path(), id).unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            format!("schema_version: 2\nproject_id: {id}\nname: X\ntimezone: UTC\n")
        );
        assert!(seed_project_id(dir.path(), id).is_err(), "never over one");
        assert!(seed_project_id(dir.path(), "nope").is_err());
    }

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn exact_name_needs_the_listed_spelling() {
        let listed = names(&["alpha.md", "beta.md"]);
        assert_eq!(exact_name(&listed, "alpha.md"), Ok(()));
        let case = exact_name(&listed, "ALPHA.md").unwrap_err();
        assert!(case.contains("'alpha.md'"), "{case}");
        assert!(case.contains("exact"), "{case}");
        let missing = exact_name(&listed, "gamma.md").unwrap_err();
        assert!(missing.contains("does not exist"), "{missing}");
    }
}
