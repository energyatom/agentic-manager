//! This Mac's user store (story 2.12; AD-6, AD-7, AD-17, AD-25):
//! `<app data dir>/user.db`, shared by every process of the owner on this
//! Mac. It records the user Accounts file's intents and History and holds
//! its own hash-chained audit log, which carries the Account confirmation
//! records. am-store opens it from the [`AppDataLayout`] am-app gives; it
//! never computes the app data dir.
//!
//! - **Format:** WAL, `synchronous=FULL`, `foreign_keys=ON`; its own
//!   migration set ([`USER_SCHEMA_VERSION`]) and its own `application_id`
//!   ([`USER_APPLICATION_ID`]), distinct from a project store's
//!   ([`crate::APPLICATION_ID`]). A database carrying another
//!   `application_id` is refused in words naming what it is; so is a newer
//!   `user_version`, naming the newer app.
//! - **No long-lived writer:** a write happens only through
//!   [`UserStore::locked`], which takes `user.lock` with a bounded wait
//!   (`File::try_lock` polled until the deadline, refused in words after
//!   it), opens one read-write connection and migrates it under the lock
//!   (backing up first when it already holds data). Each write is a
//!   transaction that begins `IMMEDIATE` and runs the one command executor
//!   the project store's writer runs ([`crate::execute`]), so the two
//!   stores record intents, History and audit alike. The guard releases the
//!   lock on drop.
//! - **Readers:** [`UserReader::open`] is read-only (`query_only=ON`) and
//!   takes no lock; a missing `user.db` reads as empty and is not created.
//! - **The `recovered` mark** (story 2.13, user migration 0002; AD-15
//!   *Migrate*, AD-17 *Recovery*): one row in `user_marks`. am-app sets it
//!   on a store it creates while the user Accounts file or the
//!   `accounts migrate` backups already exist
//!   ([`UserStore::locked_marking_new`], in the creating transaction), or
//!   under the guard with [`UserStore::mark_recovered`]; it is never
//!   cleared. [`UserReader::is_recovered`] reads it; a store created
//!   normally, a store made before 0002 and a missing store read as not
//!   marked. Setting it is audited `store.marked_recovered`.
//! - **The audit indexes** (story 2.6, user migration 0003; DR-086, owner
//!   Q5(a)): `audit_log (target, action, seq)` and `audit_log (action,
//!   seq)`. On a v3 store an Account's confirmation records are one indexed
//!   statement ([`CONFIG_NOTES_SQL`]); a reader of a v2 store keeps story
//!   12's scan with the same answers. The step runs at the next
//!   [`UserStore::locked`], after AD-7's pre-migration copy, and is
//!   one-way: an older binary refuses a v3 store.

use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use am_domain::runtime::AppDataLayout;
use am_domain::{
    Actor, AuditEvent, ConfigHistory, HistoryEntry, HistoryError, NewIntent, PendingIntent,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::Value;

use crate::audit::{ConfigNote, GENESIS};
use crate::migrations::{self, MigrationSet};
use crate::{Reader, StoreError, WriteCommand, fsx, new_id, now_ts};

const USER_MIGRATIONS: &[&str] = &[
    include_str!("../migrations/user/0001_user.sql"),
    include_str!("../migrations/user/0002_user_marks.sql"),
    include_str!("../migrations/user/0003_audit_indexes.sql"),
];

/// The confirmation-record statement on a v3 store (story 2.6, DR-086).
#[doc(hidden)]
pub use crate::audit::CONFIG_NOTES_SQL;

/// The first user schema version with the audit indexes (user 0003).
const INDEXED_FROM: i64 = 3;

/// [`Reader::config_note_args`] on a user store: one indexed statement on a
/// store with the 0003 indexes, story 12's scan on an older one (a reader
/// never migrates).
fn config_notes(db: &Reader, action: &str, target: &str) -> Result<Vec<ConfigNote>, StoreError> {
    if migrations::user_version(&db.conn)? >= INDEXED_FROM {
        db.config_note_args_indexed(action, target)
    } else {
        db.config_note_args(action, target)
    }
}

/// The user store's `application_id`: never a project store's.
pub const USER_APPLICATION_ID: i32 = 0x414D_5553;

/// The user store's schema version this binary knows.
pub const USER_SCHEMA_VERSION: i64 = USER_MIGRATIONS.len() as i64;

const USER: MigrationSet = MigrationSet {
    migrations: USER_MIGRATIONS,
    application_id: USER_APPLICATION_ID,
    backup_prefix: "user",
};

/// How often a held `user.lock` is tried again.
const POLL: Duration = Duration::from_millis(25);

/// Refuses a database at `path` that is not this Mac's user store, or one a
/// newer app wrote. `0` with version 0 is a new database.
fn check(path: &Path, conn: &Connection) -> Result<(), StoreError> {
    check_with(path, conn, &|| {})
}

/// [`check`], calling `after_first_read` once the first read is made: the
/// test-only seam that lets a test commit a first migration from another
/// connection between the reads. `check` passes a no-op.
fn check_with(
    path: &Path,
    conn: &Connection,
    after_first_read: &dyn Fn(),
) -> Result<(), StoreError> {
    // One read transaction: the three reads below see one snapshot, so a
    // first migration another process commits between them (it stamps the id
    // and creates the tables together) is seen whole or not at all. A caller
    // already inside a transaction has its one snapshot.
    let snapshot = if conn.is_autocommit() {
        Some(rusqlite::Transaction::new_unchecked(
            conn,
            TransactionBehavior::Deferred,
        )?)
    } else {
        None
    };
    let id = migrations::application_id(conn)?;
    after_first_read();
    let version = migrations::user_version(conn)?;
    // A new database is empty: one at version 0 that holds tables of its own
    // is a foreign file, never migrated into.
    let empty = || -> Result<bool, StoreError> {
        Ok(conn.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM sqlite_master WHERE substr(name, 1, 7) <> 'sqlite_')",
            [],
            |r| r.get(0),
        )?)
    };
    let is_empty = if id == 0 && version == 0 {
        Some(empty()?)
    } else {
        None
    };
    drop(snapshot);
    let what = match id {
        USER_APPLICATION_ID => None,
        0 if is_empty == Some(true) => None,
        crate::APPLICATION_ID => Some("a project's database (state.db)"),
        _ => Some("not a database this app made"),
    };
    if let Some(what) = what {
        return Err(StoreError::WrongStore {
            path: path.to_path_buf(),
            what: what.into(),
            expected: "this Mac's user store (user.db)".into(),
        });
    }
    if version < 0 {
        return Err(StoreError::NotOurs { found: version });
    }
    if version > USER_SCHEMA_VERSION {
        return Err(StoreError::UserTooNew {
            path: path.to_path_buf(),
            found: version,
            known: USER_SCHEMA_VERSION,
        });
    }
    Ok(())
}

// ---------------------------------------------------------------- the lock

/// `user.lock`, held while this guard lives.
struct UserLock {
    file: File,
}

impl Drop for UserLock {
    fn drop(&mut self) {
        // The file stays: removing it could race a process that has it open.
        let _ = self.file.unlock();
    }
}

fn take_lock(layout: &AppDataLayout, wait: Duration) -> Result<UserLock, StoreError> {
    let path = layout.user_lock();
    let file = fsx::open_private_file(&path)
        .map_err(|e| StoreError::io(format!("cannot open {}", path.display()), e))?;
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(UserLock { file }),
            Err(TryLockError::WouldBlock) => {
                let waited = started.elapsed();
                if waited >= wait {
                    return Err(StoreError::UserLocked {
                        lock: path,
                        waited_s: waited.as_secs_f64().round() as u64,
                    });
                }
                std::thread::sleep(POLL.min(wait - waited));
            }
            Err(TryLockError::Error(e)) => {
                return Err(StoreError::io(format!("cannot lock {}", path.display()), e));
            }
        }
    }
}

/// Whether another process (or another guard) holds `user.lock` now,
/// checked by trying a shared lock on a fresh handle that is released at
/// once; the file is neither created nor rewritten.
pub fn user_lock_is_held(layout: &AppDataLayout) -> bool {
    match File::open(layout.user_lock()) {
        Ok(f) => matches!(f.try_lock_shared(), Err(TryLockError::WouldBlock)),
        Err(_) => false,
    }
}

// ---------------------------------------------------------------- the guard

/// The one way to write this Mac's user store: `user.lock` held, one
/// read-write connection, migrated under the lock. Implements
/// [`ConfigHistory`] for am-config's writer of the user Accounts file.
pub struct UserStore {
    db: Mutex<Reader>,
    path: PathBuf,
    // Dropped after `db`, so the connection closes before the lock goes.
    _lock: UserLock,
}

impl std::fmt::Debug for UserStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UserStore")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl UserStore {
    /// Takes `user.lock` (waiting at most `wait`, then refused in words),
    /// then opens, checks and migrates `user.db` under it (creating the
    /// database 0600 on the first write on this Mac).
    pub fn locked(layout: &AppDataLayout, wait: Duration) -> Result<UserStore, StoreError> {
        Self::locked_marking_new(layout, wait, false)
    }

    /// [`UserStore::locked`], and when this call creates the store (a new
    /// or never-migrated `user.db`) and `recovered_if_new` holds, the
    /// `recovered` mark commits in the creating transaction (story 2.13),
    /// so no crash leaves such a store unmarked.
    pub fn locked_marking_new(
        layout: &AppDataLayout,
        wait: Duration,
        recovered_if_new: bool,
    ) -> Result<UserStore, StoreError> {
        if !cfg!(unix) {
            return Err(StoreError::Unsupported);
        }
        // The app data dir is created 0700 on the first write on this Mac
        // (its parents as the OS makes them).
        if let Some(parent) = layout.dir().parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| StoreError::io(format!("cannot create {}", parent.display()), e))?;
        }
        fsx::ensure_private_dir(layout.dir())
            .map_err(|e| StoreError::io(format!("cannot create {}", layout.dir().display()), e))?;
        let lock = take_lock(layout, wait)?;
        let path = layout.user_db();
        if path.exists() {
            // Checked read-only first, so nothing is written to a wrong file.
            let conn = crate::open_read_only(&path)?;
            check(&path, &conn)?;
        }
        fsx::create_private_file_if_missing(&path)
            .map_err(|e| StoreError::io(format!("cannot create {}", path.display()), e))?;
        let mut conn = Connection::open(&path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        check(&path, &conn)?;
        crate::configure(&conn)?;
        let mark = |tx: &Transaction| set_recovered(tx);
        let on_create: Option<migrations::OnCreate<'_>> =
            if recovered_if_new { Some(&mark) } else { None };
        migrations::migrate_set(&mut conn, &layout.backups_pre_migration(), &USER, on_create)?;
        Ok(UserStore {
            db: Mutex::new(Reader { conn }),
            path,
            _lock: lock,
        })
    }

    fn with<T>(&self, f: impl FnOnce(&Reader) -> Result<T, StoreError>) -> Result<T, StoreError> {
        let db = self
            .db
            .lock()
            .map_err(|_| StoreError::Invalid("the user store connection is unusable".into()))?;
        f(&db)
    }

    /// One write: an `IMMEDIATE` transaction running the shared executor,
    /// after checking that no newer app migrated the store meanwhile.
    fn write(&self, actor: &Actor, cmd: &WriteCommand) -> Result<(), StoreError> {
        self.with(|db| {
            let tx = Transaction::new_unchecked(&db.conn, TransactionBehavior::Immediate)?;
            check(&self.path, &tx)?;
            // No run and no trigger is in this store, so no stop is either.
            crate::execute(&tx, actor, cmd, &crate::UnsavedStop::default())?;
            tx.commit()?;
            Ok(())
        })
    }

    /// A config intent or its commit (story 4.18b: crate-private), as
    /// [`UserStore::write`] runs the other commands.
    fn write_intent(&self, actor: &Actor, cmd: &crate::ConfigIntent) -> Result<(), StoreError> {
        self.with(|db| {
            let tx = Transaction::new_unchecked(&db.conn, TransactionBehavior::Immediate)?;
            check(&self.path, &tx)?;
            crate::execute_config_intent(&tx, actor, cmd, &crate::UnsavedStop::default())?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Appends one entry to the user store's audit chain, in its own
    /// transaction. No `config.*` entry is written here: those come only
    /// with a config intent.
    pub fn append_audit(&self, event: AuditEvent) -> Result<(), StoreError> {
        // A `config.*` entry comes only with a config intent, so none can
        // pass for an owner's confirmation or its removal.
        if event.action.starts_with("config.") {
            return Err(StoreError::Invalid(format!(
                "refused audit entry: a `{}` entry is written only with a config intent",
                event.action
            )));
        }
        if let Some(h) = &event.hash
            && !crate::is_sha256_hex(h)
        {
            return Err(StoreError::Invalid(
                "refused audit entry: `hash` must be 64 lowercase hex characters (sha256)".into(),
            ));
        }
        let mut named: serde_json::Map<String, Value> = event
            .args
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        if let Some(h) = &event.hash {
            named.insert("sha256".into(), Value::String(h.clone()));
        }
        let args = (!named.is_empty()).then_some(Value::Object(named));
        self.with(|db| {
            let tx = Transaction::new_unchecked(&db.conn, TransactionBehavior::Immediate)?;
            check(&self.path, &tx)?;
            crate::audit::append(
                &tx,
                &event.actor,
                &event.action,
                &event.target,
                &event.outcome,
                args.as_ref(),
                &now_ts(),
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Story 2.14 (AD-15 *Change*, *Record*): commits `notes` (records that
    /// grant nothing: `account_removed`, `account_key_set`) for `file` with
    /// no History entry, in their own transaction: one `config.recorded`
    /// entry by `actor` naming the file's latest History entry (its id and
    /// after-hash), then each note with `actor`, so
    /// [`UserReader::config_note_args`] reads them as it reads the notes of
    /// a commit. Used when the file already holds what is confirmed, or
    /// before the file is written. Refused, writing nothing, unless `file`
    /// has a History entry whose after-hash is `after_sha256` (the bytes the
    /// caller saw), no intent of `file` is pending, there is at least one
    /// note, and each note has an action, a target and a `kind` that grants
    /// nothing ([`crate::audit::RECORDED_KINDS`]: `account_removed`,
    /// `account_key_set`); a confirmation never commits this way.
    pub fn record_config_notes(
        &self,
        actor: &Actor,
        file: &str,
        after_sha256: &str,
        notes: &[am_domain::AuditNote],
    ) -> Result<(), StoreError> {
        let refused = |why: String| StoreError::Invalid(format!("refused config record: {why}"));
        if notes.is_empty() {
            return Err(refused("there is no note to record".into()));
        }
        if notes
            .iter()
            .any(|n| n.action.is_empty() || n.target.is_empty())
        {
            return Err(refused("a note has no action or no target".into()));
        }
        // Review fix G-record: a confirmation (`account_added`,
        // `account_changed`) commits only with its History entry; only the
        // kinds that grant nothing are recorded alone.
        if let Some(n) = notes.iter().find(|n| {
            !crate::audit::RECORDED_KINDS.contains(&n.args.get("kind").map_or("", String::as_str))
        }) {
            return Err(refused(format!(
                "a `{}` note is written only with a History entry",
                n.args.get("kind").map_or("", String::as_str)
            )));
        }
        self.with(|db| {
            let tx = Transaction::new_unchecked(&db.conn, TransactionBehavior::Immediate)?;
            check(&self.path, &tx)?;
            let pending: i64 = tx.query_row(
                "SELECT COUNT(*) FROM config_intents WHERE file = ?1",
                rusqlite::params![file],
                |r| r.get(0),
            )?;
            if pending != 0 {
                return Err(refused(format!(
                    "a write of {file} is pending; settle it first"
                )));
            }
            let latest: Option<(String, String)> = tx
                .query_row(
                    "SELECT id, after_sha256 FROM config_history WHERE file = ?1 ORDER BY seq DESC LIMIT 1",
                    rusqlite::params![file],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((entry_id, after)) = latest else {
                return Err(refused(format!("{file} has no History entry")));
            };
            if after != after_sha256 {
                return Err(refused(format!(
                    "{file} no longer holds what its latest History entry wrote"
                )));
            }
            let at = now_ts();
            let mut head = serde_json::Map::new();
            head.insert("after_sha256".into(), Value::String(after));
            head.insert("entry_id".into(), Value::String(entry_id.clone()));
            head.insert("file".into(), Value::String(file.to_string()));
            head.insert("kind".into(), Value::String("record".into()));
            crate::audit::append(
                &tx,
                actor,
                "config.recorded",
                &entry_id,
                "ok",
                Some(&Value::Object(head)),
                &at,
            )?;
            for note in notes {
                let args: serde_json::Map<String, Value> = note
                    .args
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect();
                crate::audit::append(
                    &tx,
                    actor,
                    &note.action,
                    &note.target,
                    "ok",
                    Some(&Value::Object(args)),
                    &at,
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Marks this store `recovered` (story 2.13), audited
    /// `store.marked_recovered` in the same transaction; a store already
    /// marked stays as it is and nothing is written.
    pub fn mark_recovered(&self) -> Result<(), StoreError> {
        self.with(|db| {
            let tx = Transaction::new_unchecked(&db.conn, TransactionBehavior::Immediate)?;
            check(&self.path, &tx)?;
            set_recovered(&tx)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Whether this store is marked `recovered` (read on the guard's own
    /// connection).
    pub fn is_recovered(&self) -> Result<bool, StoreError> {
        self.with(|db| recovered(&db.conn))
    }

    /// The notes of `action` on `target` that committed config intents
    /// wrote, oldest first (read on the guard's own connection).
    pub fn config_note_args(
        &self,
        action: &str,
        target: &str,
    ) -> Result<Vec<ConfigNote>, StoreError> {
        self.with(|db| config_notes(db, action, target))
    }
}

/// Sets the one mark row to `recovered` with its audit entry; nothing when
/// it is set already.
fn set_recovered(tx: &Transaction) -> Result<(), StoreError> {
    if recovered(tx)? {
        return Ok(());
    }
    let at = now_ts();
    let set = tx.execute(
        "UPDATE user_marks SET recovered = 1, recovered_at = ?1 WHERE id = 1",
        rusqlite::params![at],
    )?;
    if set != 1 {
        return Err(StoreError::Invalid(
            "this Mac's user store has no marks row to mark recovered".into(),
        ));
    }
    crate::audit::append(
        tx,
        &Actor::System {
            component: "user-store".into(),
        },
        "store.marked_recovered",
        "user store",
        "created while this Mac's Accounts file or a backup of a project's old one already existed: no project's confirmation is carried over",
        None,
        &at,
    )?;
    Ok(())
}

/// The mark. A store made before the marks table (version 1) is not
/// marked; at version 2 or later a missing table, a missing row or any
/// other read error is an error, never "not marked" (story 2.13: it
/// decides whether a project's confirmation may be carried over).
fn recovered(conn: &Connection) -> Result<bool, StoreError> {
    if migrations::user_version(conn)? < 2 {
        return Ok(false);
    }
    let marked: i64 = conn
        .query_row("SELECT recovered FROM user_marks WHERE id = 1", [], |r| {
            r.get(0)
        })
        .map_err(|e| {
            StoreError::Invalid(format!(
                "this Mac's user store cannot tell whether it was recovered ({e})"
            ))
        })?;
    match marked {
        0 => Ok(false),
        1 => Ok(true),
        other => Err(StoreError::Invalid(format!(
            "this Mac's user store holds an unknown recovered mark ({other})"
        ))),
    }
}

fn history_error(e: StoreError) -> HistoryError {
    match e {
        StoreError::NoConfigIntent(id) => HistoryError::NoIntent(id),
        other => HistoryError::Store(other.to_string()),
    }
}

impl UserStore {
    fn entry_after(&self, id: &str) -> Result<HistoryEntry, HistoryError> {
        self.with(|db| db.config_entry(id))
            .map_err(history_error)?
            .ok_or_else(|| HistoryError::Store(format!("History entry {id} was not recorded")))
    }
}

impl ConfigHistory for UserStore {
    fn begin_intent(&self, actor: Actor, intent: NewIntent) -> Result<String, HistoryError> {
        let id = new_id();
        self.write_intent(
            &actor,
            &crate::ConfigIntent::Begin {
                id: id.clone(),
                intent: Box::new(intent),
            },
        )
        .map_err(history_error)?;
        Ok(id)
    }

    fn commit_entry(&self, actor: Actor, intent_id: String) -> Result<HistoryEntry, HistoryError> {
        self.write_intent(
            &actor,
            &crate::ConfigIntent::Commit {
                intent_id: intent_id.clone(),
            },
        )
        .map_err(history_error)?;
        self.entry_after(&intent_id)
    }

    fn drop_intent(&self, actor: Actor, intent_id: String) -> Result<(), HistoryError> {
        self.write(&actor, &WriteCommand::DropConfigIntent { intent_id })
            .map_err(history_error)
    }

    fn reconcile_intent(
        &self,
        actor: Actor,
        intent_id: String,
    ) -> Result<HistoryEntry, HistoryError> {
        self.write_intent(
            &actor,
            &crate::ConfigIntent::Reconcile {
                intent_id: intent_id.clone(),
            },
        )
        .map_err(history_error)?;
        self.entry_after(&intent_id)
    }

    fn pending_intents(&self) -> Result<Vec<PendingIntent>, HistoryError> {
        self.with(|db| db.config_intents()).map_err(history_error)
    }

    fn entries(&self, file: Option<String>) -> Result<Vec<HistoryEntry>, HistoryError> {
        self.with(|db| db.config_history(file.as_deref()))
            .map_err(history_error)
    }

    fn entry(&self, id: String) -> Result<Option<HistoryEntry>, HistoryError> {
        self.with(|db| db.config_entry(&id)).map_err(history_error)
    }
}

// ---------------------------------------------------------------- the reader

/// A read-only view of this Mac's user store; takes no lock. A missing
/// `user.db` reads as empty and is not created.
pub struct UserReader {
    db: Option<Reader>,
}

impl UserReader {
    pub fn open(layout: &AppDataLayout) -> Result<UserReader, StoreError> {
        let path = layout.user_db();
        if !path.exists() {
            return Ok(UserReader { db: None });
        }
        // Read-only with `query_only`, never `immutable`: a commit made
        // after the reader opened is seen.
        let conn = Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.pragma_update(None, "query_only", "ON")?;
        conn.busy_timeout(Duration::from_secs(5))?;
        check(&path, &conn)?;
        if migrations::user_version(&conn)? == 0 {
            // Created but never migrated (a first write that stopped).
            return Ok(UserReader { db: None });
        }
        Ok(UserReader {
            db: Some(Reader { conn }),
        })
    }

    /// History entries in `seq` order, all or one file's.
    pub fn config_history(&self, file: Option<&str>) -> Result<Vec<HistoryEntry>, StoreError> {
        match &self.db {
            Some(db) => db.config_history(file),
            None => Ok(Vec::new()),
        }
    }

    /// The latest History entry of `file`, read alone (not every row with
    /// its bytes).
    pub fn latest_config_entry(&self, file: &str) -> Result<Option<HistoryEntry>, StoreError> {
        match &self.db {
            Some(db) => db.latest_config_entry(file),
            None => Ok(None),
        }
    }

    /// Intents committed but neither completed nor dropped, oldest first.
    pub fn config_intents(&self) -> Result<Vec<PendingIntent>, StoreError> {
        match &self.db {
            Some(db) => db.config_intents(),
            None => Ok(Vec::new()),
        }
    }

    /// The notes of `action` on `target` that committed config intents
    /// wrote, oldest first (see [`Reader::config_note_args`]).
    pub fn config_note_args(
        &self,
        action: &str,
        target: &str,
    ) -> Result<Vec<ConfigNote>, StoreError> {
        match &self.db {
            Some(db) => config_notes(db, action, target),
            None => Ok(Vec::new()),
        }
    }

    /// Story 5.5a: every target that has an entry of `action`, once each, in
    /// name order (the ids whose [`UserReader::config_note_args`] are read).
    pub fn audit_targets(&self, action: &str) -> Result<Vec<String>, StoreError> {
        let Some(db) = &self.db else {
            return Ok(Vec::new());
        };
        let mut st = db
            .conn
            .prepare("SELECT DISTINCT target FROM audit_log WHERE action = ?1 ORDER BY target")?;
        let rows = st.query_map([action], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Story 12's scan, kept for a v2 store and for the differential test
    /// against the indexed read (story 2.6).
    #[doc(hidden)]
    pub fn config_note_args_by_scan(
        &self,
        action: &str,
        target: &str,
    ) -> Result<Vec<ConfigNote>, StoreError> {
        match &self.db {
            Some(db) => db.config_note_args(action, target),
            None => Ok(Vec::new()),
        }
    }

    /// The `args` of every entry of `action` on `target`, oldest first.
    pub fn audit_args(
        &self,
        action: &str,
        target: &str,
    ) -> Result<Vec<BTreeMap<String, String>>, StoreError> {
        match &self.db {
            Some(db) => db.audit_args(action, target),
            None => Ok(Vec::new()),
        }
    }

    /// The audit log as JSON Lines (see [`Reader::export_audit_jsonl`]).
    pub fn export_audit_jsonl(&self, out: &mut dyn Write) -> Result<(u64, String), StoreError> {
        match &self.db {
            Some(db) => db.export_audit_jsonl(out),
            None => {
                out.flush()
                    .map_err(|e| StoreError::io("cannot write the audit export".into(), e))?;
                Ok((0, GENESIS.to_string()))
            }
        }
    }

    /// Recomputes the stored chain; returns the first broken sequence number.
    pub fn verify_audit_chain(&self) -> Result<Option<i64>, StoreError> {
        match &self.db {
            Some(db) => db.verify_audit_chain(),
            None => Ok(None),
        }
    }

    /// Whether the store exists and was migrated (a write created it); a
    /// missing or never-migrated `user.db` is not (story 2.13).
    pub fn is_created(&self) -> bool {
        self.db.is_some()
    }

    /// Whether the store is marked `recovered` (story 2.13); a missing
    /// store, or one made before the marks table, is not.
    pub fn is_recovered(&self) -> Result<bool, StoreError> {
        match &self.db {
            Some(db) => recovered(&db.conn),
            None => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    //! Story 2.12 follow-up: `check`'s reads see one snapshot, so a first
    //! migration committed between them is never mistaken for a foreign file.
    use super::*;

    fn layout() -> (tempfile::TempDir, AppDataLayout) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("agentic-manager");
        std::fs::create_dir(&dir).unwrap();
        (tmp, AppDataLayout::new(dir))
    }

    /// A reader that has read id 0 (a new file) when another process commits
    /// the first migration still reads a new store; one that starts after it
    /// reads the migrated one.
    #[test]
    fn a_first_migration_between_the_reads_is_not_a_foreign_file() {
        let (_tmp, layout) = layout();
        let path = layout.user_db();
        // A new, empty, never-migrated file.
        // In WAL mode, as the writer sets it before it migrates, so the
        // reader's open read does not block the migration.
        let new = Connection::open(&path).unwrap();
        new.pragma_update(None, "journal_mode", "WAL").unwrap();
        drop(new);
        let reader = Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .unwrap();
        let first_migration = || {
            let mut other = Connection::open(&path).unwrap();
            other.pragma_update(None, "journal_mode", "WAL").unwrap();
            migrations::migrate_set(&mut other, &layout.dir().join("backups"), &USER, None)
                .unwrap();
        };
        let r = check_with(&path, &reader, &first_migration);
        assert!(r.is_ok(), "mid-check migration read as foreign: {r:?}");
        // After it, a fresh check sees the fully migrated store.
        check(&path, &reader).unwrap();
        assert_eq!(
            migrations::user_version(&reader).unwrap(),
            USER_SCHEMA_VERSION
        );
    }
}
