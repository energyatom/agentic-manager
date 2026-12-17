//! Story 4.31, owner answer to PR 161 question 5 (2026-12-13; AD-8, AD-9;
//! migration 0041): every step attempt counts toward the run's step cap,
//! with or without a model call. An attempt counts once, the first time its
//! row leaves `queued` for anything but `cancelled` (it started, waits on a
//! person, or, a fan-in, waits on its branches); its place in
//! the run is `step_runs.begun_seq`, numbered 1, 2, .. per run in the order
//! attempts begin. A row that waits and runs again (a resume, a Raise once)
//! keeps its number; a queued row that is cancelled never gets one.
//!
//! The migration numbers the attempts already begun, per run, by when they
//! began (`started_at`, else `updated_at`), then insertion order.
//!
//! Written before the migration exists (tester, 2026-12-13).
#![forbid(unsafe_code)]

use am_store::{SCHEMA_VERSION, Store};
use rusqlite::Connection;

const T0: &str = "2026-12-01T00:00:00.000Z";
const T1: &str = "2026-12-01T00:00:01.000Z";
const T2: &str = "2026-12-01T00:00:02.000Z";
const T3: &str = "2026-12-01T00:00:03.000Z";

fn row(
    c: &Connection,
    id: &str,
    run: &str,
    key: &str,
    status: &str,
    updated: &str,
    started: Option<&str>,
) {
    // A new attempt is inserted only as queued (migration 0021's trigger),
    // then moved to `status` as the writer would.
    c.execute(
        "INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, taint, updated_at)
         VALUES (?1, ?2, ?3, 0, 1, 'queued', 0, ?4)",
        rusqlite::params![id, run, key, updated],
    )
    .unwrap();
    if status != "queued" {
        c.execute(
            "UPDATE step_runs SET status = ?2, started_at = ?3, updated_at = ?4 WHERE id = ?1",
            rusqlite::params![id, status, started, updated],
        )
        .unwrap();
    }
}

/// A database at version 40 with two runs' attempts in every state.
fn db_at_40() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    am_store::testing::database_at_version(&path, 40).unwrap();
    let c = Connection::open(&path).unwrap();
    c.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
    // Run r1: a model attempt started at T2, a gate waiting on a person
    // since T3, a fan-in waiting on its branches since T1, an attempt that
    // failed before it started at T0, one queued and one cancelled while
    // queued.
    row(&c, "a-model", "r1", "draft", "succeeded", T2, Some(T2));
    row(&c, "b-gate", "r1", "check", "waiting_human", T3, Some(T3));
    row(&c, "c-join", "r1", "merge", "waiting_branches", T1, None);
    row(&c, "d-failed", "r1", "early", "failed", T0, None);
    row(&c, "e-queued", "r1", "later", "queued", T0, None);
    row(&c, "f-cancelled", "r1", "never", "cancelled", T0, None);
    // Run r2: one attempt started.
    row(&c, "g-other", "r2", "draft", "running", T1, Some(T1));
    (dir, path)
}

fn seq(c: &Connection, id: &str) -> Option<i64> {
    c.query_row("SELECT begun_seq FROM step_runs WHERE id = ?1", [id], |r| {
        r.get(0)
    })
    .unwrap()
}

fn set(c: &Connection, id: &str, status: &str) {
    c.execute(
        "UPDATE step_runs SET status = ?2, updated_at = ?3 WHERE id = ?1",
        rusqlite::params![id, status, T3],
    )
    .unwrap();
}

#[test]
fn the_migration_numbers_every_begun_attempt_per_run_in_begin_order() {
    let (_dir, path) = db_at_40();

    drop(Store::open(&path).expect("migrates"));

    assert_eq!(SCHEMA_VERSION, 49);
    let c = Connection::open(&path).unwrap();
    assert_eq!(
        seq(&c, "d-failed"),
        Some(1),
        "failed before it started, at T0"
    );
    assert_eq!(seq(&c, "c-join"), Some(2), "waiting on branches since T1");
    assert_eq!(seq(&c, "a-model"), Some(3), "started at T2");
    assert_eq!(seq(&c, "b-gate"), Some(4), "a person's gate, started at T3");
    assert_eq!(seq(&c, "e-queued"), None, "not begun");
    assert_eq!(seq(&c, "f-cancelled"), None, "cancelled while queued");
    assert_eq!(seq(&c, "g-other"), Some(1), "numbered per run");
}

#[test]
fn an_attempt_is_numbered_once_when_it_first_leaves_queued() {
    let (_dir, path) = db_at_40();
    drop(Store::open(&path).expect("migrates"));
    let c = Connection::open(&path).unwrap();
    c.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();

    set(&c, "e-queued", "running");
    assert_eq!(seq(&c, "e-queued"), Some(5), "the next number in its run");

    // Held at its budget or for a person, then on again: still one attempt.
    set(&c, "e-queued", "waiting_human");
    set(&c, "e-queued", "running");
    set(&c, "e-queued", "succeeded");
    assert_eq!(seq(&c, "e-queued"), Some(5), "numbered once");

    // A fan-in that starts waiting on its branches has begun.
    row(&c, "h-join", "r1", "join", "queued", T3, None);
    set(&c, "h-join", "waiting_branches");
    assert_eq!(seq(&c, "h-join"), Some(6));

    // An attempt that fails before it starts has begun too.
    row(&c, "i-fail", "r1", "fails", "queued", T3, None);
    set(&c, "i-fail", "failed");
    assert_eq!(seq(&c, "i-fail"), Some(7));

    // A queued attempt that is cancelled never began.
    row(&c, "j-cancel", "r1", "stop", "queued", T3, None);
    set(&c, "j-cancel", "cancelled");
    assert_eq!(seq(&c, "j-cancel"), None);

    // The other run counts on its own.
    row(&c, "k-other", "r2", "next", "queued", T3, None);
    set(&c, "k-other", "running");
    assert_eq!(seq(&c, "k-other"), Some(2));
}

#[test]
fn an_attempts_place_never_changes() {
    let (_dir, path) = db_at_40();
    drop(Store::open(&path).expect("migrates"));
    let c = Connection::open(&path).unwrap();

    assert!(
        c.execute(
            "UPDATE step_runs SET begun_seq = 9 WHERE id = 'a-model'",
            []
        )
        .is_err(),
        "a place is fixed once given"
    );
    assert_eq!(seq(&c, "a-model"), Some(3));
}

/// DR-340 (migration 0042): only the trigger's numbering sets a place. An
/// insert carrying one is refused, and so is a write that sets it on a row
/// that has not begun or sets any number but the run's next; nothing is
/// changed.
#[test]
fn a_place_is_never_set_but_as_the_trigger_sets_it() {
    let (_dir, path) = db_at_40();
    drop(Store::open(&path).expect("migrates"));
    assert_eq!(SCHEMA_VERSION, 49);
    let c = Connection::open(&path).unwrap();
    c.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();

    assert!(
        c.execute(
            "INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, taint, updated_at, begun_seq)
             VALUES ('x-new', 'r1', 'x', 0, 1, 'queued', 0, ?1, 1)",
            [T3],
        )
        .is_err(),
        "an insert carrying a place is refused"
    );
    assert!(
        c.execute(
            "UPDATE step_runs SET begun_seq = 5 WHERE id = 'e-queued'",
            []
        )
        .is_err(),
        "a queued row has not begun"
    );
    assert_eq!(seq(&c, "e-queued"), None);
    assert!(
        c.execute(
            "UPDATE step_runs SET begun_seq = 5 WHERE id = 'f-cancelled'",
            []
        )
        .is_err(),
        "a row cancelled while queued never began"
    );
    assert_eq!(seq(&c, "f-cancelled"), None);
    for wrong in [1, 4, 6] {
        assert!(
            c.execute(
                "UPDATE step_runs SET status = 'running', begun_seq = ?1, updated_at = ?2 WHERE id = 'e-queued'",
                rusqlite::params![wrong, T3],
            )
            .is_err(),
            "{wrong} is not the run's next place (5)"
        );
        assert_eq!(seq(&c, "e-queued"), None, "{wrong}");
    }

    // The trigger's own numbering still runs, and setting the very number
    // it would give, with the status, is the same write.
    set(&c, "e-queued", "running");
    assert_eq!(seq(&c, "e-queued"), Some(5));
    row(&c, "l-next", "r1", "next", "queued", T3, None);
    c.execute(
        "UPDATE step_runs SET status = 'running', begun_seq = 6, updated_at = ?1 WHERE id = 'l-next'",
        [T3],
    )
    .unwrap();
    assert_eq!(seq(&c, "l-next"), Some(6));
}

/// The backfill counts a cancelled attempt that had begun: one cancelled
/// after it started, and a fan-in cancelled while it waited on its branches
/// (it has a join deadline); one cancelled while queued it skips.
#[test]
fn the_migration_numbers_a_cancelled_attempt_that_had_begun() {
    let (_dir, path) = db_at_40();
    let c = Connection::open(&path).unwrap();
    c.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
    row(&c, "m-started", "r3", "draft", "cancelled", T1, Some(T1));
    row(&c, "n-join", "r3", "merge", "queued", T2, None);
    c.execute(
        "UPDATE step_runs SET status = 'waiting_branches', join_deadline = ?1 WHERE id = 'n-join'",
        [T3],
    )
    .unwrap();
    c.execute(
        "UPDATE step_runs SET status = 'cancelled' WHERE id = 'n-join'",
        [],
    )
    .unwrap();
    row(&c, "o-never", "r3", "later", "cancelled", T0, None);
    drop(c);

    drop(Store::open(&path).expect("migrates"));

    let c = Connection::open(&path).unwrap();
    assert_eq!(seq(&c, "m-started"), Some(1), "cancelled after it started");
    assert_eq!(
        seq(&c, "n-join"),
        Some(2),
        "a fan-in cancelled while it waited on its branches"
    );
    assert_eq!(seq(&c, "o-never"), None, "cancelled while queued");
}
