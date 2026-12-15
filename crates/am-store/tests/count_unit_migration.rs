//! Story 4.31 (AD-9; migration 0040): `budget_breaches` gains `unit`, the
//! way its numbers are read: `money` (micro-units of its currency) or
//! `count` (the call and step caps per run). The migration is additive:
//! every breach recorded before it keeps its values and reads `money`; the
//! index and the no-update and no-delete triggers stay; no other unit is
//! accepted.
//!
//! Written before the migration exists (tester, 2026-12-13).
#![forbid(unsafe_code)]

use am_store::{SCHEMA_VERSION, Store};
use rusqlite::Connection;

fn db_at_39() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    am_store::testing::database_at_version(&path, 39).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO budget_breaches (id, run_id, step_run_id, item_id, scope, scope_key, period, spend_micro, reservation_micro, cap_micro, currency, created_at)
             VALUES ('a', 'r1', 's1', 'i1', 'run', 'r1', 'r1', 10, 5, 12, 'EUR', '2026-12-01T00:00:00.000Z');",
        )
        .unwrap();
    (dir, path)
}

fn insert(c: &Connection, id: &str, unit: &str) -> rusqlite::Result<usize> {
    c.execute_batch("PRAGMA foreign_keys = OFF;")?;
    c.execute(
        "INSERT INTO budget_breaches (id, run_id, step_run_id, item_id, scope, scope_key, period, spend_micro, reservation_micro, cap_micro, currency, created_at, unit)
         VALUES (?1, 'r', ?1, 'i', 'call', 'r', 'r', 200, 1, 200, 'EUR', '2026-12-04T00:00:00.000Z', ?2)",
        [id, unit],
    )
}

#[test]
fn a_breach_from_before_reads_money_and_a_count_is_accepted() {
    let (_dir, path) = db_at_39();

    drop(Store::open(&path).expect("migrates"));

    assert_eq!(SCHEMA_VERSION, 48);
    let c = Connection::open(&path).unwrap();
    let (unit, spend, cap): (String, i64, i64) = c
        .query_row(
            "SELECT unit, spend_micro, cap_micro FROM budget_breaches WHERE id = 'a'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((unit.as_str(), spend, cap), ("money", 10, 12));
    assert!(insert(&c, "c", "count").is_ok());
    assert!(insert(&c, "m", "money").is_ok());
    assert!(insert(&c, "x", "tokens").is_err(), "no other unit");
    assert!(
        c.execute(
            "UPDATE budget_breaches SET unit = 'count' WHERE id = 'a'",
            []
        )
        .is_err(),
        "a breach never changes"
    );
    assert!(
        c.execute("DELETE FROM budget_breaches WHERE id = 'c'", [])
            .is_err(),
        "a breach is never deleted"
    );
}
