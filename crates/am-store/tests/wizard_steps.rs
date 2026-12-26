//! Story 5.16 (AD-32): the first-run wizard keeps its progress in the
//! project's store, one row per completed step, written by a person. A step
//! needs the one before it, completing one again changes nothing, and a row
//! is never changed or deleted.
//!
//! The API pinned here (tester, 2026-12-26):
//!
//! ```text
//! migration 0054_wizard_steps.sql: table wizard_steps
//!     (step 1..4 primary key, done_by, done_at)
//! WriteCommand::CompleteWizardStep { step: u8 }     // a person's alone
//! Reader::wizard_steps(&self) -> Result<Vec<u8>, StoreError>   // ascending
//! audit: wizard.step_completed
//! ```
//!
//! Written before the migration and the command exist.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use am_domain::{Actor, HumanActor};
use am_store::{SCHEMA_VERSION, Store, StoreError, WriteCommand};
use rusqlite::Connection;

fn person() -> Actor {
    HumanActor::new("owner", "Owner").into()
}

fn system() -> Actor {
    Actor::System {
        component: "wizard".into(),
    }
}

fn open(dir: &Path) -> (PathBuf, Store) {
    let db = dir.join("state.db");
    let store = Store::open(&db).unwrap();
    (db, store)
}

fn complete(store: &Store, by: Actor, step: u8) -> Result<(), StoreError> {
    store
        .writer()
        .exec(by, WriteCommand::CompleteWizardStep { step })
        .map(|_| ())
}

fn steps(store: &Store) -> Vec<u8> {
    store.reader().unwrap().wizard_steps().unwrap()
}

/// The `wizard.step_completed` audit entries.
fn completed(store: &Store) -> Vec<String> {
    let mut out = Vec::new();
    store
        .reader()
        .unwrap()
        .export_audit_jsonl(&mut out)
        .unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .filter(|l| l.contains("\"action\":\"wizard.step_completed\""))
        .map(str::to_string)
        .collect()
}

/// (`done_by`, `done_at`) of `step`.
fn row(db: &Path, step: u8) -> (String, String) {
    Connection::open(db)
        .unwrap()
        .query_row(
            "SELECT done_by, done_at FROM wizard_steps WHERE step = ?1",
            [step],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

#[test]
fn a_new_store_has_no_completed_step() {
    let dir = tempfile::tempdir().unwrap();
    let (_, store) = open(dir.path());
    const { assert!(SCHEMA_VERSION >= 54) };
    assert!(steps(&store).is_empty());
}

#[test]
fn a_person_completes_the_steps_in_order_and_each_is_audited() {
    let dir = tempfile::tempdir().unwrap();
    let (db, store) = open(dir.path());
    for step in 1..=4u8 {
        complete(&store, person(), step).unwrap();
        assert_eq!(steps(&store), (1..=step).collect::<Vec<u8>>());
        let audit = completed(&store);
        assert_eq!(audit.len(), usize::from(step), "{audit:#?}");
        assert!(
            audit
                .last()
                .unwrap()
                .contains(r#""actor":{"hat":"Owner","kind":"human","person":"owner"}"#),
            "{audit:#?}"
        );
    }
    let (by, at) = row(&db, 1);
    assert!(by.contains("owner"), "{by}");
    assert!(at.parse::<jiff::Timestamp>().is_ok(), "{at}");
    assert!(at.ends_with('Z'), "{at}");
}

#[test]
fn the_steps_are_still_there_after_the_store_is_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let (db, store) = open(dir.path());
    complete(&store, person(), 1).unwrap();
    drop(store);
    assert_eq!(steps(&Store::open(&db).unwrap()), [1]);
}

#[test]
fn completing_a_step_again_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (db, store) = open(dir.path());
    complete(&store, person(), 1).unwrap();
    let first = row(&db, 1);
    std::thread::sleep(std::time::Duration::from_millis(5));
    complete(&store, person(), 1).unwrap();
    assert_eq!(steps(&store), [1]);
    assert_eq!(row(&db, 1), first, "who and when stay the first ones");
    assert_eq!(completed(&store).len(), 1, "audited once");
}

#[test]
fn a_step_needs_the_one_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let (_, store) = open(dir.path());
    assert!(complete(&store, person(), 2).is_err());
    assert!(steps(&store).is_empty());
    complete(&store, person(), 1).unwrap();
    assert!(complete(&store, person(), 3).is_err());
    assert_eq!(steps(&store), [1]);
    assert_eq!(completed(&store).len(), 1, "a refusal is no completion");
}

#[test]
fn there_is_no_step_outside_one_to_four() {
    let dir = tempfile::tempdir().unwrap();
    let (_, store) = open(dir.path());
    for step in 1..=4u8 {
        complete(&store, person(), step).unwrap();
    }
    for step in [0u8, 5, 255] {
        assert!(complete(&store, person(), step).is_err(), "{step}");
    }
    assert_eq!(steps(&store), [1, 2, 3, 4]);
}

#[test]
fn only_a_person_completes_a_step() {
    let dir = tempfile::tempdir().unwrap();
    let (_, store) = open(dir.path());
    let import = Actor::Import {
        source: "folder".into(),
    };
    for by in [system(), import] {
        let who = format!("{by:?}");
        assert!(complete(&store, by, 1).is_err(), "{who}");
    }
    assert!(steps(&store).is_empty());
    assert!(completed(&store).is_empty());
}

#[test]
fn a_row_is_never_deleted_and_never_outside_the_wizard() {
    let dir = tempfile::tempdir().unwrap();
    let (db, store) = open(dir.path());
    complete(&store, person(), 1).unwrap();
    let raw = Connection::open(&db).unwrap();
    assert!(raw.execute("DELETE FROM wizard_steps", []).is_err());
    assert!(
        raw.execute(
            "INSERT INTO wizard_steps (step, done_by, done_at) VALUES (5, 'x', '2026-12-26T00:00:00.000Z')",
            [],
        )
        .is_err()
    );
    assert_eq!(steps(&store), [1]);
}
