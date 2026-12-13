//! Epic 4 story 15 (owner answer (e) to PR 159, 2026-12-13; AD-7, AD-9):
//! migration 0039 rebuilds `budget_breaches` to widen its `scope` CHECK
//! with `chain`, as 0035 did, in the step's one transaction. A version-38
//! database with breach records migrates with every row identical, its
//! index and its fixed and no-delete triggers kept; the new scope is
//! accepted and an unknown one refused; a copy of the step's SQL that
//! loses a row fails and rolls back, leaving the database as it was.
#![forbid(unsafe_code)]

use std::path::Path;

use am_store::{SCHEMA_VERSION, Store};
use rusqlite::Connection;

type Row = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    i64,
    i64,
    String,
    String,
);

fn breaches(path: &Path) -> Vec<Row> {
    let c = Connection::open(path).unwrap();
    let mut st = c
        .prepare(
            "SELECT id, run_id, step_run_id, item_id, scope, scope_key, period, spend_micro, reservation_micro, cap_micro, currency, created_at FROM budget_breaches ORDER BY id",
        )
        .unwrap();
    st.query_map([], |r| {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
            r.get(8)?,
            r.get(9)?,
            r.get(10)?,
            r.get(11)?,
        ))
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

fn schema_of(path: &Path, like: &str) -> Vec<String> {
    let c = Connection::open(path).unwrap();
    let mut st = c
        .prepare("SELECT name FROM sqlite_master WHERE tbl_name = ?1 AND type IN ('index', 'trigger') ORDER BY name")
        .unwrap();
    st.query_map([like], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn db_at_38() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    am_store::testing::database_at_version(&path, 38).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO budget_breaches (id, run_id, step_run_id, item_id, scope, scope_key, period, spend_micro, reservation_micro, cap_micro, currency, created_at)
             VALUES ('a', 'r1', 's1', 'i1', 'run', 'r1', 'run', 10, 5, 12, 'EUR', '2026-12-01T00:00:00.000Z'),
                    ('b', 'r2', 's2', 'i2', 'seat_week', 'seat-a', '2026-W49', 0, 7, 6, 'EUR', '2026-12-02T00:00:00.000Z');",
        )
        .unwrap();
    (dir, path)
}

fn insert(c: &Connection, id: &str, scope: &str) -> rusqlite::Result<usize> {
    c.execute_batch("PRAGMA foreign_keys = OFF;")?;
    c.execute(
        "INSERT INTO budget_breaches (id, run_id, step_run_id, item_id, scope, scope_key, period, spend_micro, reservation_micro, cap_micro, currency, created_at)
         VALUES (?1, 'r', ?1, 'i', ?2, 'k', 'p', 0, 0, 0, 'EUR', '2026-12-04T00:00:00.000Z')",
        [id, scope],
    )
}

#[test]
fn the_rebuild_keeps_every_breach_its_index_and_triggers_and_accepts_the_chain_scope() {
    let (_dir, path) = db_at_38();
    let before = breaches(&path);
    let objects = schema_of(&path, "budget_breaches");

    drop(Store::open(&path).expect("migrates"));

    assert_eq!(SCHEMA_VERSION, 39);
    assert_eq!(breaches(&path), before, "every row identical");
    assert_eq!(
        schema_of(&path, "budget_breaches"),
        objects,
        "index and triggers kept"
    );
    let c = Connection::open(&path).unwrap();
    assert!(insert(&c, "c", "chain").is_ok());
    assert!(insert(&c, "d", "something_else").is_err());
    assert!(
        c.execute("DELETE FROM budget_breaches WHERE id = 'a'", [])
            .is_err()
    );
    assert!(
        c.execute(
            "UPDATE budget_breaches SET cap_micro = 99 WHERE id = 'a'",
            []
        )
        .is_err()
    );
    let leftovers: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name LIKE 'budget_breaches_0039%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(leftovers, 0);
}

#[test]
fn a_rebuild_that_loses_a_row_fails_and_rolls_back() {
    let (_dir, path) = db_at_38();
    let before = breaches(&path);
    let sql = include_str!("../migrations/0039_event_triggers.sql");
    let lossy = sql.replace(
        "DROP TABLE budget_breaches;",
        "DELETE FROM budget_breaches_0039 WHERE id = 'a';\nDROP TABLE budget_breaches;",
    );
    assert_ne!(lossy, sql);
    let mut c = Connection::open(&path).unwrap();
    c.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
    let tx = c.transaction().unwrap();
    let e = tx
        .execute_batch(&lossy)
        .expect_err("a lost row fails the step");
    assert!(
        e.to_string().contains("CHECK constraint failed"),
        "the row-count check fails it: {e}"
    );
    drop(tx);
    drop(c);
    assert_eq!(breaches(&path), before);
    let tables: i64 = Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('trigger_chains', 'trigger_chain_merges')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tables, 0, "nothing of the step is left");
}
