//! Epic org-seats-ui story 6 (DR-328; RULE-11, AD-7): migration 0055
//! rebuilds `budget_alerts`, as 0039 did `budget_breaches`, so an alert is
//! once per scope, key, period and cap. A version-54 database migrates with
//! every alert kept, still unchangeable; a copy of the step that loses one
//! fails and rolls back.
#![forbid(unsafe_code)]

use std::path::Path;

use am_store::{SCHEMA_VERSION, Store};
use rusqlite::Connection;

type AlertRow = (
    String,
    String,
    String,
    String,
    i64,
    i64,
    String,
    Option<String>,
);

fn alerts(path: &Path) -> Vec<AlertRow> {
    let c = Connection::open(path).unwrap();
    let mut st = c
        .prepare(
            "SELECT id, scope, scope_key, period, spend_micro, cap_micro, currency, run_id
             FROM budget_alerts ORDER BY rowid",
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
        ))
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

fn insert(c: &Connection, id: &str, cap: i64) -> rusqlite::Result<usize> {
    c.execute(
        "INSERT INTO budget_alerts (id, scope, scope_key, period, spend_micro, cap_micro, currency, run_id, created_at)
         VALUES (?1, 'company_week', 'company', '2026-12-21', 80, ?2, 'EUR', NULL, '2026-12-22T00:00:00.000Z')",
        rusqlite::params![id, cap],
    )
}

fn db_at_54() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    am_store::testing::database_at_version(&path, 54).unwrap();
    let c = Connection::open(&path).unwrap();
    insert(&c, "b", 100).unwrap();
    c.execute(
        "INSERT INTO budget_alerts (id, scope, scope_key, period, spend_micro, cap_micro, currency, run_id, created_at)
         VALUES ('a', 'run', 'run-old', 'run-old', 9, 10, 'EUR', 'run-old', '2026-12-22T00:00:00.000Z')",
        [],
    )
    .unwrap();
    assert!(insert(&c, "c", 200).is_err(), "54: once per period");
    (dir, path)
}

#[test]
fn the_migration_keeps_every_alert_and_takes_one_per_cap() {
    let (_dir, path) = db_at_54();
    let before = alerts(&path);

    drop(Store::open(&path).expect("migrates"));

    assert_eq!(SCHEMA_VERSION, 55);
    assert_eq!(alerts(&path), before, "every alert identical, in order");
    let c = Connection::open(&path).unwrap();
    assert!(insert(&c, "c", 100).is_err(), "the same cap once");
    assert!(insert(&c, "c", 200).is_ok(), "a raised cap again");
    assert!(
        c.execute("UPDATE budget_alerts SET spend_micro = 1", [])
            .is_err()
    );
    assert!(c.execute("DELETE FROM budget_alerts", []).is_err());
    let leftovers: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name LIKE 'budget_alerts_0055%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(leftovers, 0, "no work table left");
}

#[test]
fn a_copy_of_the_step_that_loses_an_alert_fails_and_rolls_back() {
    let (_dir, path) = db_at_54();
    let before = alerts(&path);
    let sql = include_str!("../migrations/0055_alert_per_cap.sql");
    let lossy = sql.replace(
        "DROP TABLE budget_alerts;",
        "DELETE FROM budget_alerts_0055 WHERE id = 'a';\nDROP TABLE budget_alerts;",
    );
    assert_ne!(lossy, sql);
    let mut c = Connection::open(&path).unwrap();
    let tx = c.transaction().unwrap();
    assert!(tx.execute_batch(&lossy).is_err());
    drop(tx);
    drop(c);
    assert_eq!(alerts(&path), before);
}
