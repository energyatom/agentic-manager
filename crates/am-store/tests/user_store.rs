//! Story 2.12 (am-store side; AD-6, AD-7, AD-17, AD-25): the user store,
//! `<app data dir>/user.db`, shared by every process of the owner on this
//! Mac. am-store opens it from the `AppDataLayout` am-app gives:
//!
//! - **Format:** WAL, `synchronous=FULL`, `foreign_keys=ON`; its own
//!   migration set (`USER_SCHEMA_VERSION`) and its own `application_id`
//!   (`USER_APPLICATION_ID`), distinct from the project store's
//!   (`am_store::APPLICATION_ID`), so neither store ever opens as the other.
//! - **Wrong file:** a database with another non-zero `application_id` (a
//!   project store) is refused in words naming what it is; so is a newer
//!   `user_version`, saying a newer app made it.
//! - **No long-lived writer:** a write is `UserStore::locked(&layout,
//!   timeout)`, which takes `user.lock` with a bounded wait (refused in
//!   words after it), opens one read-write connection and migrates it under
//!   the lock. The guard implements `ConfigHistory` (the same intent, History
//!   and audit shapes as a project store: one executor) and
//!   `append_audit`; it releases the lock on drop.
//! - **Readers:** `UserReader::open(&layout)` is read-only, takes no lock,
//!   and reads a missing `user.db` as empty without creating it.
//!
//! Written before the module exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use am_domain::runtime::AppDataLayout;
use am_domain::{Actor, AuditEvent, AuditNote, ConfigHistory, HistoryKind, NewIntent};
use am_store::user::{USER_APPLICATION_ID, USER_SCHEMA_VERSION, UserReader, UserStore};
use am_store::{Store, StoreConfigHistory, verify_jsonl};
use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The wait every test gives a lock that is free.
const WAIT: Duration = Duration::from_secs(10);

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// A temporary app data dir, owner-only as am-app creates it.
fn app_data() -> (tempfile::TempDir, AppDataLayout) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("agentic-manager");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    (tmp, AppDataLayout::new(dir))
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// The `account_added` confirmation record an add carries (AD-15 *Record*).
fn added(id: &str, host: &str) -> AuditNote {
    AuditNote {
        action: "config.widened".into(),
        target: id.into(),
        args: BTreeMap::from(
            [
                ("kind", "account_added"),
                ("file", "accounts.yaml"),
                ("account", id),
                ("provider", "anthropic"),
                ("scheme", "https"),
                ("host", host),
                ("port", "443"),
                ("key", "stored"),
                ("confirmation", "typed_id"),
            ]
            .map(|(k, v)| (k.to_string(), v.to_string())),
        ),
    }
}

/// A `create` of the user Accounts file holding `id`.
fn create(id: &str, notes: Vec<AuditNote>) -> NewIntent {
    let after = format!(
        "schema_version: 2\naccounts:\n  - id: {id}\n    provider: anthropic\n    secret_ref: {id}\n"
    )
    .into_bytes();
    NewIntent {
        file: "accounts.yaml".into(),
        kind: HistoryKind::Create,
        ref_entry: None,
        before_sha256: sha(b""),
        after_sha256: sha(&after),
        before: Vec::new(),
        diff: format!("+  - id: {id}\n"),
        after,
        audit: notes,
        tracked_before_sha256: None,
    }
}

/// Commits `intent` through `history` as one write.
fn commit(history: &dyn ConfigHistory, intent: NewIntent) {
    let id = history.begin_intent(owner(), intent).unwrap();
    history.commit_entry(owner(), id).unwrap();
}

/// The user store's audit log as JSON objects, after checking the chain.
fn audit(layout: &AppDataLayout) -> Vec<Value> {
    let reader = UserReader::open(layout).unwrap();
    let mut out = Vec::new();
    reader.export_audit_jsonl(&mut out).unwrap();
    verify_jsonl(out.as_slice()).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

// ------------------------------------------------------------ the format

/// First add on a Mac (store side): `locked` creates `user.db` and
/// `user.lock` owner-only, migrates the database to this binary's user
/// version, stamps the user store's `application_id`, and runs WAL with
/// `synchronous=FULL` and `foreign_keys=ON`.
#[test]
fn a_new_user_store_is_owner_only_wal_and_carries_its_own_application_id() {
    let (_tmp, layout) = app_data();
    let guard = UserStore::locked(&layout, WAIT).unwrap();
    commit(
        &guard,
        create("cloud", vec![added("cloud", "api.anthropic.com")]),
    );

    assert_eq!(mode(&layout.user_db()), 0o600, "user.db");
    assert_eq!(mode(&layout.user_lock()), 0o600, "user.lock");
    for suffix in ["-wal", "-shm"] {
        let side = layout.user_db().with_file_name(format!("user.db{suffix}"));
        if side.exists() {
            assert_eq!(mode(&side), 0o600, "{}", side.display());
        }
    }
    drop(guard);

    let conn = Connection::open(layout.user_db()).unwrap();
    let pragma = |name: &str| -> i64 {
        conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(pragma("application_id"), i64::from(USER_APPLICATION_ID));
    assert_eq!(pragma("user_version"), USER_SCHEMA_VERSION);
    let journal: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(journal.to_lowercase(), "wal");
    const { assert!(USER_SCHEMA_VERSION >= 1) };
}

/// The two stores carry distinct, non-zero ids.
#[test]
fn the_user_and_project_stores_have_distinct_application_ids() {
    assert_ne!(USER_APPLICATION_ID, 0);
    assert_ne!(am_store::APPLICATION_ID, 0);
    assert_ne!(USER_APPLICATION_ID, am_store::APPLICATION_ID);

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("state.db");
    drop(Store::open(&path).unwrap());
    let conn = Connection::open(&path).unwrap();
    let id: i64 = conn
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .unwrap();
    assert_eq!(id, i64::from(am_store::APPLICATION_ID));
}

/// Wrong database: a project store at `user.db` is refused in words naming
/// it as a project's database; nothing is migrated or written into it.
#[test]
fn a_project_store_at_user_db_is_refused_naming_what_it_is() {
    let (_tmp, layout) = app_data();
    drop(Store::open(&layout.user_db()).unwrap());
    let before = std::fs::read(layout.user_db()).unwrap();

    let Err(err) = UserStore::locked(&layout, WAIT) else {
        panic!("refused")
    };
    let words = err.to_string();
    assert!(words.contains("project"), "{words}");
    assert!(words.contains("user.db"), "names the file: {words}");
    let Err(err) = UserReader::open(&layout) else {
        panic!("refused")
    };
    assert!(err.to_string().contains("project"), "{err}");
    assert_eq!(std::fs::read(layout.user_db()).unwrap(), before);
}

/// The other way round: a user store placed as a project's `state.db` is
/// never opened as a project store.
#[test]
fn a_user_store_never_opens_as_a_project_store() {
    let (_tmp, layout) = app_data();
    let guard = UserStore::locked(&layout, WAIT).unwrap();
    commit(&guard, create("cloud", Vec::new()));
    drop(guard);

    let Err(err) = Store::open(&layout.user_db()) else {
        panic!("refused")
    };
    let words = err.to_string();
    assert!(
        words.contains("user") || words.contains("Accounts"),
        "names it as this Mac's user store: {words}"
    );
}

/// A newer `user_version` (a newer app wrote it) is refused in words, by
/// the writer and the reader, and nothing is written.
#[test]
fn a_newer_user_store_is_refused_naming_the_newer_binary() {
    let (_tmp, layout) = app_data();
    {
        let conn = Connection::open(layout.user_db()).unwrap();
        conn.execute_batch(&format!(
            "PRAGMA application_id = {USER_APPLICATION_ID}; PRAGMA user_version = {};",
            USER_SCHEMA_VERSION + 7
        ))
        .unwrap();
    }
    let before = std::fs::read(layout.user_db()).unwrap();

    let Err(err) = UserStore::locked(&layout, WAIT) else {
        panic!("refused")
    };
    let words = err.to_string();
    assert!(words.contains("newer"), "{words}");
    assert!(
        words.contains(&(USER_SCHEMA_VERSION + 7).to_string()),
        "{words}"
    );
    let Err(err) = UserReader::open(&layout) else {
        panic!("refused")
    };
    assert!(err.to_string().contains("newer"), "{err}");
    assert_eq!(std::fs::read(layout.user_db()).unwrap(), before);
}

// --------------------------------------------------------------- the lock

/// Lock held: while one guard holds `user.lock` (a separate file
/// description, as another process has), a second `locked` waits its
/// bounded time and is refused in words; nothing is written meanwhile.
#[test]
fn a_held_lock_refuses_after_the_bounded_wait() {
    let (_tmp, layout) = app_data();
    let held = UserStore::locked(&layout, WAIT).unwrap();
    commit(&held, create("cloud", Vec::new()));

    let started = Instant::now();
    let Err(err) = UserStore::locked(&layout, Duration::from_millis(400)) else {
        panic!("refused while held")
    };
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(400),
        "it waits before refusing: {waited:?}"
    );
    assert!(
        waited < Duration::from_secs(5),
        "the wait is bounded: {waited:?}"
    );
    let words = err.to_string();
    assert!(words.contains("user.lock"), "names the lock: {words}");
    assert!(
        words.contains("another") || words.contains("held"),
        "says who has it: {words}"
    );
    drop(held);
    assert_eq!(
        UserReader::open(&layout)
            .unwrap()
            .config_history(None)
            .unwrap()
            .len(),
        1
    );
    UserStore::locked(&layout, WAIT).expect("free again after the drop");
}

/// Concurrency (store side): two threads, each with its own guard, write
/// one after the other; both commit and the audit chain verifies.
#[test]
fn two_writers_take_turns_and_the_chain_verifies() {
    let (_tmp, layout) = app_data();
    let barrier = Arc::new(Barrier::new(2));
    let handles: Vec<_> = ["first", "second"]
        .into_iter()
        .map(|id| {
            let layout = layout.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                let guard = UserStore::locked(&layout, WAIT).unwrap();
                let intent = create(id, vec![added(id, "api.anthropic.com")]);
                let pending = guard.begin_intent(owner(), intent).unwrap();
                // Hold the lock a little: the other thread waits.
                std::thread::sleep(Duration::from_millis(150));
                guard.commit_entry(owner(), pending).unwrap();
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let reader = UserReader::open(&layout).unwrap();
    assert_eq!(reader.config_history(None).unwrap().len(), 2);
    assert_eq!(reader.verify_audit_chain().unwrap(), None);
    let actions: Vec<String> = audit(&layout)
        .iter()
        .map(|e| e["action"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        actions.iter().filter(|a| *a == "config.created").count(),
        2,
        "{actions:?}"
    );
}

// ------------------------------------------------------------- the reader

/// A missing `user.db` reads as empty, and the reader creates nothing.
#[test]
fn a_missing_user_store_reads_as_empty_and_is_not_created() {
    let (_tmp, layout) = app_data();
    let reader = UserReader::open(&layout).unwrap();
    assert!(reader.config_history(None).unwrap().is_empty());
    assert!(reader.config_intents().unwrap().is_empty());
    assert!(
        reader
            .config_note_args("config.widened", "cloud")
            .unwrap()
            .is_empty()
    );
    let mut out = Vec::new();
    assert_eq!(reader.export_audit_jsonl(&mut out).unwrap().0, 0);
    assert!(!layout.user_db().exists(), "the reader creates no user.db");
    assert!(!layout.user_lock().exists(), "nor a lock");
}

/// The reader takes no lock: it reads while a guard holds `user.lock`, and
/// it cannot write.
#[test]
fn the_reader_takes_no_lock_and_cannot_write() {
    let (_tmp, layout) = app_data();
    let guard = UserStore::locked(&layout, WAIT).unwrap();
    commit(
        &guard,
        create("cloud", vec![added("cloud", "api.anthropic.com")]),
    );

    let reader = UserReader::open(&layout).unwrap();
    let history = reader.config_history(Some("accounts.yaml")).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].kind, HistoryKind::Create);
    let notes = reader.config_note_args("config.widened", "cloud").unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].actor, owner());
    assert_eq!(notes[0].file, "accounts.yaml");
    assert_eq!(
        notes[0].args.get("host").map(String::as_str),
        Some("api.anthropic.com")
    );
    drop(guard);

    let conn =
        Connection::open_with_flags(layout.user_db(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    assert!(conn.execute_batch("CREATE TABLE x (y)").is_err());
}

// ---------------------------------------------------------- one executor

/// The user store records a config write exactly as a project store does
/// (one executor over a transaction): the same intent becomes the same
/// History entry and the same `config.*` and note entries, apart from the
/// ids, times and hashes.
#[test]
fn a_config_write_is_recorded_alike_in_both_stores() {
    let (_tmp, layout) = app_data();
    let intent = create("cloud", vec![added("cloud", "api.anthropic.com")]);

    let guard = UserStore::locked(&layout, WAIT).unwrap();
    commit(&guard, intent.clone());
    let user_entry = guard.entries(None).unwrap().remove(0);
    drop(guard);

    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("state.db")).unwrap();
    let project = StoreConfigHistory::new(&store).unwrap();
    commit(&project, intent);
    let project_entry = project.entries(None).unwrap().remove(0);

    let shape = |e: &am_domain::HistoryEntry| {
        (
            e.actor.clone(),
            e.file.clone(),
            e.kind,
            e.before.clone(),
            e.after.clone(),
            e.after_sha256.clone(),
            e.diff.clone(),
        )
    };
    assert_eq!(shape(&user_entry), shape(&project_entry));

    let strip = |entries: Vec<Value>| -> Vec<Value> {
        entries
            .into_iter()
            .filter(|e| {
                let a = e["action"].as_str().unwrap();
                a.starts_with("config.")
            })
            .map(|mut e| {
                let o = e.as_object_mut().unwrap();
                for k in ["seq", "at", "prev_hash", "entry_hash", "target"] {
                    o.remove(k);
                }
                if let Some(args) = o.get_mut("args").and_then(Value::as_object_mut) {
                    args.remove("entry_id");
                }
                e
            })
            .collect()
    };
    let mut out = Vec::new();
    store
        .reader()
        .unwrap()
        .export_audit_jsonl(&mut out)
        .unwrap();
    let project_audit: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(strip(audit(&layout)), strip(project_audit));
}

/// The guard's audit append writes one chained entry under the lock (an
/// entry that is not a `config.*` one: those go only with their intent,
/// review fix G6, 2026-11-22).
#[test]
fn the_guard_appends_an_audit_entry_to_the_chain() {
    let (_tmp, layout) = app_data();
    let guard = UserStore::locked(&layout, WAIT).unwrap();
    guard
        .append_audit(AuditEvent {
            actor: owner(),
            action: "accounts.tested".into(),
            target: "cloud".into(),
            outcome: "ok".into(),
            hash: None,
            args: BTreeMap::from([("kind".to_string(), "account_tested".to_string())]),
        })
        .unwrap();
    drop(guard);
    let entries = audit(&layout);
    let tested: Vec<&Value> = entries
        .iter()
        .filter(|e| e["args"]["kind"] == "account_tested")
        .collect();
    assert_eq!(tested.len(), 1, "{entries:?}");
    assert_eq!(tested[0]["target"], "cloud");
}

// ======================================================================
// Review fixes (2026-11-22 review pass; plan `## Review Triage Log`),
// written first, before any `src/` change.
// ======================================================================

/// G6 (Quick 6, Adversarial 6): `append_audit` writes no `config.*` entry
/// at all (`config.narrowed` with `kind: account_removed`, `config.edited`,
/// `config.widened`, `config.created`): a config entry goes only with its
/// intent, through the shared executor. Each is refused in words and
/// nothing reaches the chain.
#[test]
fn the_guard_refuses_every_config_audit_entry() {
    let (_tmp, layout) = app_data();
    let guard = UserStore::locked(&layout, WAIT).unwrap();
    let mut written = Vec::new();
    for (action, kind) in [
        ("config.narrowed", Some("account_removed")),
        ("config.edited", None),
        ("config.widened", None),
        ("config.created", None),
    ] {
        let result = guard.append_audit(AuditEvent {
            actor: owner(),
            action: action.into(),
            target: "cloud".into(),
            outcome: "ok".into(),
            hash: None,
            args: kind
                .map(|k| BTreeMap::from([("kind".to_string(), k.to_string())]))
                .unwrap_or_default(),
        });
        if result.is_ok() {
            written.push(action);
        }
    }
    drop(guard);
    assert_eq!(written, Vec::<&str>::new(), "written without an intent");
    let entries = audit(&layout);
    assert!(
        entries
            .iter()
            .all(|e| !e["action"].as_str().unwrap_or("").starts_with("config.")),
        "{entries:?}"
    );
}

/// G3 (Quick 3, Adversarial 7): the reader is never opened `immutable`.
/// Opened while `user.db` has no WAL file (the last connection closed), it
/// still sees a write another connection commits afterwards.
#[test]
fn a_reader_opened_without_a_wal_sees_a_later_commit() {
    let (_tmp, layout) = app_data();
    let guard = UserStore::locked(&layout, WAIT).unwrap();
    commit(&guard, create("cloud", Vec::new()));
    drop(guard);
    let wal = layout.dir().join("user.db-wal");
    assert!(
        !wal.exists(),
        "precondition: no WAL file once the last connection closed"
    );

    let reader = UserReader::open(&layout).unwrap();
    assert_eq!(reader.config_history(None).unwrap().len(), 1);

    let guard = UserStore::locked(&layout, WAIT).unwrap();
    commit(&guard, create("second", Vec::new()));
    assert_eq!(
        reader.config_history(None).unwrap().len(),
        2,
        "the reader sees the commit made after it was opened"
    );
    drop(guard);
    assert_eq!(reader.config_history(None).unwrap().len(), 2);
}

/// Adversarial 8b: a non-empty foreign SQLite file at `user.db` (a table of
/// its own, `application_id` 0, `user_version` 0) is refused in words
/// naming the file, not migrated into or stamped.
#[test]
fn a_foreign_database_at_user_db_is_refused_not_migrated() {
    let (_tmp, layout) = app_data();
    {
        let conn = Connection::open(layout.user_db()).unwrap();
        conn.execute_batch("CREATE TABLE notes (body TEXT); INSERT INTO notes VALUES ('mine');")
            .unwrap();
    }
    std::fs::set_permissions(layout.user_db(), std::fs::Permissions::from_mode(0o600)).unwrap();

    let result = UserStore::locked(&layout, WAIT);
    let conn =
        Connection::open_with_flags(layout.user_db(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let pragma = |name: &str| -> i64 {
        conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
            .unwrap()
    };
    let (application_id, user_version) = (pragma("application_id"), pragma("user_version"));
    let mut tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    tables.retain(|t| !t.starts_with("sqlite_"));

    let Err(err) = result else {
        panic!(
            "a foreign database was opened as the user store (application_id {application_id}, user_version {user_version}, tables {tables:?})"
        )
    };
    assert!(err.to_string().contains("user.db"), "names the file: {err}");
    assert_eq!((application_id, user_version), (0, 0), "not stamped");
    assert_eq!(tables, ["notes"], "not migrated into");
}

/// 8b (follow-up): the emptiness test matches the literal `sqlite_` prefix,
/// not `_` as a wildcard: a foreign database whose only table is `sqliteX`
/// is refused in words naming the file, not migrated into or stamped.
#[test]
fn a_foreign_database_whose_only_table_is_sqlitex_is_refused() {
    let (_tmp, layout) = app_data();
    {
        let conn = Connection::open(layout.user_db()).unwrap();
        conn.execute_batch(
            "CREATE TABLE sqliteX (body TEXT); INSERT INTO sqliteX VALUES ('mine');",
        )
        .unwrap();
    }
    std::fs::set_permissions(layout.user_db(), std::fs::Permissions::from_mode(0o600)).unwrap();

    let result = UserStore::locked(&layout, WAIT);
    let conn =
        Connection::open_with_flags(layout.user_db(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let pragma = |name: &str| -> i64 {
        conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
            .unwrap()
    };
    let (application_id, user_version) = (pragma("application_id"), pragma("user_version"));
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();

    let Err(err) = result else {
        panic!(
            "a foreign database was opened as the user store (application_id {application_id}, user_version {user_version}, tables {tables:?})"
        )
    };
    assert!(err.to_string().contains("user.db"), "names the file: {err}");
    assert_eq!((application_id, user_version), (0, 0), "not stamped");
    assert_eq!(tables, ["sqliteX"], "not migrated into");
}

// ======================================================================
// Story 2.6 (DR-086, owner Q5(a); plan matrix rows 42-45 and the owner's
// backup test), written first: user migration 0003 indexes the audit log,
// the confirmation records are read by one indexed statement with the same
// answers as story 12's scan, a v2 store is read by that scan and migrated
// only by the next write, with AD-7's pre-migration copy, and that copy
// opens with every Account.
//
// The API pinned here (plan "API the tests fix"):
// - `am_store::user::CONFIG_NOTES_SQL` (doc(hidden)): the statement the
//   read prepares on a v3 store, `?1` the action and `?2` the target;
// - `UserReader::config_note_args_by_scan` (doc(hidden)): story 12's scan.
// ======================================================================

/// The user schema version migration 0003 makes.
const V3: i64 = 3;

/// The two indexes 0003 adds.
const INDEXES: [&str; 2] = ["audit_log_by_target_action", "audit_log_by_action"];

/// The Accounts file holding `ids`, one Anthropic entry each.
fn accounts_file(ids: &[&str]) -> Vec<u8> {
    let mut text = String::from("schema_version: 2\naccounts:\n");
    for id in ids {
        text.push_str(&format!(
            "  - id: {id}\n    provider: anthropic\n    secret_ref: {id}\n"
        ));
    }
    text.into_bytes()
}

/// An edit of the Accounts file from holding `before` to holding `after`,
/// with `notes`.
fn edit(before: &[&str], after: &[&str], notes: Vec<AuditNote>) -> NewIntent {
    let (before, after) = (accounts_file(before), accounts_file(after));
    NewIntent {
        file: "accounts.yaml".into(),
        kind: HistoryKind::Edit,
        ref_entry: None,
        before_sha256: sha(&before),
        after_sha256: sha(&after),
        before,
        diff: "+  - id: …\n".into(),
        after,
        audit: notes,
        tracked_before_sha256: None,
    }
}

/// A user store whose Accounts file was created with `ids[0]` and then
/// gained each other id, each add committed with its `account_added`
/// confirmation record, as `agentic accounts add` writes them.
fn seed(layout: &AppDataLayout, ids: &[&str]) {
    let guard = UserStore::locked(layout, WAIT).unwrap();
    commit(
        &guard,
        create(ids[0], vec![added(ids[0], "api.anthropic.com")]),
    );
    for n in 1..ids.len() {
        commit(
            &guard,
            edit(
                &ids[..n],
                &ids[..=n],
                vec![added(ids[n], &format!("{}.example.test", ids[n]))],
            ),
        );
    }
}

/// `user.db` stepped back to version 2, as a store this binary's
/// predecessor made: 0003 only adds the two indexes, so dropping them and
/// the version is exactly a v2 store (and a no-op today, when neither
/// exists).
fn downgrade_to_v2(layout: &AppDataLayout) {
    let conn = Connection::open(layout.user_db()).unwrap();
    conn.execute_batch(
        "DROP INDEX IF EXISTS audit_log_by_target_action;
         DROP INDEX IF EXISTS audit_log_by_action;
         PRAGMA user_version = 2;",
    )
    .unwrap();
}

fn pragma(path: &Path, name: &str) -> i64 {
    let conn =
        Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
        .unwrap()
}

fn index_names(path: &Path) -> Vec<String> {
    let conn =
        Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    conn.prepare("SELECT name FROM sqlite_master WHERE type = 'index' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Every Account's confirmation records, as the reader gives them.
fn records(reader: &UserReader, ids: &[&str]) -> BTreeMap<String, Vec<am_store::ConfigNote>> {
    ids.iter()
        .map(|id| {
            (
                id.to_string(),
                reader.config_note_args("config.widened", id).unwrap(),
            )
        })
        .collect()
}

/// Row 42: after 0003, the confirmation-record statement is planned
/// through `audit_log_by_target_action`, and SQLite scans no part of
/// `audit_log` for it, whatever the log's length (500 rows here).
#[test]
fn confirmation_records_are_read_through_an_index() {
    let (_tmp, layout) = app_data();
    seed(&layout, &["cloud", "other"]);
    {
        let guard = UserStore::locked(&layout, WAIT).unwrap();
        for n in 0..500 {
            guard
                .append_audit(AuditEvent {
                    actor: owner(),
                    action: "accounts.tested".into(),
                    target: if n % 2 == 0 { "cloud" } else { "other" }.into(),
                    outcome: "ok".into(),
                    hash: None,
                    args: BTreeMap::from([("kind".to_string(), "account_tested".to_string())]),
                })
                .unwrap();
        }
    }
    let path = layout.user_db();
    assert_eq!(pragma(&path, "user_version"), V3, "user migration 0003");
    assert_eq!(USER_SCHEMA_VERSION, V3);
    let indexes = index_names(&path);
    for index in INDEXES {
        assert!(indexes.contains(&index.to_string()), "{index}: {indexes:?}");
    }

    let conn =
        Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let plan: Vec<String> = conn
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {}",
            am_store::user::CONFIG_NOTES_SQL
        ))
        .unwrap()
        .query_map(rusqlite::params!["config.widened", "cloud"], |r| {
            r.get::<_, String>(3)
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        plan.iter()
            .any(|l| l.contains("audit_log_by_target_action")),
        "the plan names the index: {plan:?}"
    );
    assert!(
        !plan.iter().any(|l| l.starts_with("SCAN audit_log")),
        "no line scans audit_log: {plan:?}"
    );
    // And the read through it finds the one confirmation.
    let reader = UserReader::open(&layout).unwrap();
    assert_eq!(
        reader
            .config_note_args("config.widened", "cloud")
            .unwrap()
            .len(),
        1
    );
}

/// One raw audit row (the edge cases no command writes): the chain is not
/// kept, which `config_note_args` does not read.
#[allow(clippy::too_many_arguments)]
fn raw(conn: &Connection, actor: &str, at: &str, action: &str, target: &str, args: Value) {
    conn.execute(
        "INSERT INTO audit_log (at, actor, action, target, outcome, prev_hash, entry_hash, args) VALUES (?1, ?2, ?3, ?4, 'ok', 'x', 'x', ?5)",
        rusqlite::params![at, actor, action, target, args.to_string()],
    )
    .unwrap();
}

/// Row 43 (DR-086: same answers): over a log that holds the cases story
/// 12's scan decides, the one indexed statement gives exactly the scan's
/// notes for every action and target in the log:
/// - committed intents with their confirmations (`seed`), and a
///   `config.recorded` record of a kind it carries (`account_removed`);
/// - a note with no head before it;
/// - a note whose head is followed by a row with another `at`;
/// - a `config.recorded` head followed by a kind it does not carry
///   (`account_added`);
/// - an `account_listed` note after a confirmation, in the same commit;
/// - records of another id, and a head for another file.
#[test]
fn the_indexed_read_matches_the_scan() {
    let (_tmp, layout) = app_data();
    seed(&layout, &["cloud", "other", "third"]);
    {
        let guard = UserStore::locked(&layout, WAIT).unwrap();
        let latest = guard
            .entries(Some("accounts.yaml".into()))
            .unwrap()
            .pop()
            .unwrap();
        let mut removed = BTreeMap::new();
        for (k, v) in [("kind", "account_removed"), ("account", "third")] {
            removed.insert(k.to_string(), v.to_string());
        }
        guard
            .record_config_notes(
                &owner(),
                "accounts.yaml",
                &latest.after_sha256,
                &[AuditNote {
                    action: "config.narrowed".into(),
                    target: "third".into(),
                    args: removed,
                }],
            )
            .unwrap();
    }
    let actor: String = {
        let conn = Connection::open(layout.user_db()).unwrap();
        conn.query_row("SELECT actor FROM audit_log LIMIT 1", [], |r| r.get(0))
            .unwrap()
    };
    {
        let conn = Connection::open(layout.user_db()).unwrap();
        let head = |at: &str, action: &str, file: &str, entry: &str| {
            raw(
                &conn,
                &actor,
                at,
                action,
                entry,
                json_args(&[("file", file), ("entry_id", entry), ("kind", "record")]),
            )
        };
        let note = |at: &str, action: &str, target: &str, kind: &str| {
            raw(
                &conn,
                &actor,
                at,
                action,
                target,
                json_args(&[("kind", kind), ("account", target)]),
            )
        };
        // A note with no head.
        note(
            "2026-01-01T00:00:00.000Z",
            "config.widened",
            "cloud",
            "account_added",
        );
        // A head, a row with another `at`, then a note with the head's `at`.
        head(
            "2026-01-02T00:00:00.000Z",
            "config.edited",
            "accounts.yaml",
            "e-2",
        );
        note(
            "2026-01-02T00:00:01.000Z",
            "accounts.tested",
            "cloud",
            "account_tested",
        );
        note(
            "2026-01-02T00:00:00.000Z",
            "config.widened",
            "cloud",
            "account_added",
        );
        // A record-only head, then a kind it carries and one it does not.
        head(
            "2026-01-03T00:00:00.000Z",
            "config.recorded",
            "accounts.yaml",
            "e-3",
        );
        note(
            "2026-01-03T00:00:00.000Z",
            "config.narrowed",
            "other",
            "account_removed",
        );
        note(
            "2026-01-03T00:00:00.000Z",
            "config.widened",
            "other",
            "account_added",
        );
        // A confirmation then an `account_listed` note in the same commit.
        head(
            "2026-01-04T00:00:00.000Z",
            "config.edited",
            "accounts.yaml",
            "e-4",
        );
        note(
            "2026-01-04T00:00:00.000Z",
            "config.widened",
            "fourth",
            "account_added",
        );
        note(
            "2026-01-04T00:00:00.000Z",
            "config.widened",
            "fourth",
            "account_listed",
        );
        // Records of another id, and a head of another file.
        note(
            "2026-01-04T00:00:00.000Z",
            "config.widened",
            "someone-else",
            "account_added",
        );
        head(
            "2026-01-05T00:00:00.000Z",
            "config.edited",
            "company.yaml",
            "e-5",
        );
        note(
            "2026-01-05T00:00:00.000Z",
            "config.widened",
            "cloud",
            "account_changed",
        );
    }

    let reader = UserReader::open(&layout).unwrap();
    let pairs: Vec<(String, String)> = {
        let conn = Connection::open_with_flags(
            layout.user_db(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        conn.prepare("SELECT DISTINCT action, target FROM audit_log ORDER BY action, target")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let mut found = 0;
    for (action, target) in &pairs {
        let indexed = reader.config_note_args(action, target).unwrap();
        let scanned = reader.config_note_args_by_scan(action, target).unwrap();
        assert_eq!(indexed, scanned, "{action} on {target}");
        found += scanned.len();
    }
    // The log is not trivial: the scan finds notes, and leaves some out.
    assert!(found >= 6, "the scan found {found} notes");
    let fourth = reader
        .config_note_args_by_scan("config.widened", "fourth")
        .unwrap();
    assert_eq!(
        fourth.len(),
        2,
        "a confirmation and its account_listed note"
    );
    let other = reader
        .config_note_args_by_scan("config.widened", "other")
        .unwrap();
    assert_eq!(other.len(), 1, "only the committed confirmation: {other:?}");
}

fn json_args(pairs: &[(&str, &str)]) -> Value {
    Value::Object(
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
            .collect(),
    )
}

/// Row 44 (a guard): a v2 store, which has no index, is read by story
/// 12's scan with the same answers, and a reader never migrates it.
#[test]
fn a_v2_store_is_read_by_the_scan() {
    let (_tmp, layout) = app_data();
    let ids = ["cloud", "other", "third"];
    seed(&layout, &ids);
    let before = records(&UserReader::open(&layout).unwrap(), &ids);
    downgrade_to_v2(&layout);

    let reader = UserReader::open(&layout).unwrap();
    assert_eq!(records(&reader, &ids), before, "the scan's answers");
    for id in ids {
        assert_eq!(before[id].len(), 1, "{id}'s confirmation");
    }
    drop(reader);
    assert_eq!(
        pragma(&layout.user_db(), "user_version"),
        2,
        "no reader migrates"
    );
    let indexes = index_names(&layout.user_db());
    for index in INDEXES {
        assert!(
            !indexes.contains(&index.to_string()),
            "{index}: {indexes:?}"
        );
    }
    assert!(
        !layout.backups_pre_migration().exists()
            || std::fs::read_dir(layout.backups_pre_migration())
                .unwrap()
                .next()
                .is_none(),
        "a reader takes no backup"
    );
}

/// The pre-migration copies of the user store in the app data dir.
fn user_backups(layout: &AppDataLayout) -> Vec<std::path::PathBuf> {
    let dir = layout.backups_pre_migration();
    if !dir.exists() {
        return Vec::new();
    }
    let mut found: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            name.starts_with("user-") && name.ends_with("-v2.db")
        })
        .collect();
    found.sort();
    found
}

/// Row 45 (owner Q5(a)): the next write on a v2 store (the guard every
/// `accounts add|change|remove|migrate` takes) migrates it to v3 under
/// `user.lock`, after AD-7's pre-migration copy, and audits it
/// `store.migrated` in the user store's own chain.
#[test]
fn the_next_write_migrates_to_v3_with_a_backup() {
    let (_tmp, layout) = app_data();
    seed(&layout, &["cloud", "other"]);
    downgrade_to_v2(&layout);

    drop(UserStore::locked(&layout, WAIT).unwrap());

    assert_eq!(pragma(&layout.user_db(), "user_version"), V3);
    let indexes = index_names(&layout.user_db());
    for index in INDEXES {
        assert!(indexes.contains(&index.to_string()), "{index}: {indexes:?}");
    }
    let backups = user_backups(&layout);
    assert_eq!(
        backups.len(),
        1,
        "one copy named user-<UTC>-v2.db: {backups:?}"
    );
    assert_eq!(mode(&backups[0]), 0o600, "the copy is owner-only");
    let entries = audit(&layout); // the chain verifies
    let migrated: Vec<&Value> = entries
        .iter()
        .filter(|e| e["action"] == "store.migrated")
        .collect();
    assert!(
        migrated.iter().any(|e| e["target"] == "schema version 3"
            && e["outcome"]
                .as_str()
                .unwrap_or("")
                .contains("from version 2 to 3")
            && e["outcome"].as_str().unwrap_or("").contains("-v2.db")),
        "{migrated:?}"
    );
}

/// The owner's Q5 condition (2026-11-30): the copy taken before the v2 →
/// v3 migration is the one way back, so it must open with every Account.
/// Copied into a fresh app data dir as `user.db`, it is a whole user store
/// at version 2 (integrity ok, the user store's application_id) and gives
/// each Account's confirmation records exactly as the store gave them
/// before the migration.
#[test]
fn the_pre_migration_backup_opens_with_every_account() {
    let (_tmp, layout) = app_data();
    let ids = ["cloud", "other", "third", "fourth"];
    seed(&layout, &ids);
    let before = records(&UserReader::open(&layout).unwrap(), &ids);
    let history_before = UserReader::open(&layout)
        .unwrap()
        .config_history(None)
        .unwrap();
    downgrade_to_v2(&layout);
    drop(UserStore::locked(&layout, WAIT).unwrap());

    let backups = user_backups(&layout);
    assert_eq!(backups.len(), 1, "the pre-migration copy: {backups:?}");

    let (_fresh_tmp, fresh) = app_data();
    // A stream copy (story 1.13: never `std::fs::copy`).
    am_store::stream_copy(&backups[0], &fresh.user_db()).unwrap();
    let path = fresh.user_db();
    assert_eq!(pragma(&path, "user_version"), 2);
    assert_eq!(
        pragma(&path, "application_id"),
        i64::from(USER_APPLICATION_ID)
    );
    {
        let conn =
            Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let ok: String = conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, "ok");
    }
    let reader = UserReader::open(&fresh).unwrap();
    assert!(reader.is_created());
    assert_eq!(records(&reader, &ids), before, "every Account's records");
    for id in ids {
        assert_eq!(before[id].len(), 1, "{id} was confirmed");
    }
    assert_eq!(reader.config_history(None).unwrap(), history_before);
    assert_eq!(reader.verify_audit_chain().unwrap(), None);
    drop(reader);
    assert_eq!(pragma(&path, "user_version"), 2, "opened, not migrated");
}
