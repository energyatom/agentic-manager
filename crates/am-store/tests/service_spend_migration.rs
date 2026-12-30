//! Story 12.25 (AD-7, AD-9): migration 0058 adds `service_spend` beside the
//! ledger. A version-57 database migrates with every ledger row, its table
//! and its triggers as they were, and nothing filled in.
#![forbid(unsafe_code)]

use std::path::Path;

use am_store::{Reader, SCHEMA_VERSION, Store};
use rusqlite::Connection;

fn ledger(path: &Path) -> (Vec<String>, Vec<String>) {
    let c = Connection::open(path).unwrap();
    let all = |sql: &str| -> Vec<String> {
        let mut st = c.prepare(sql).unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    (
        all("SELECT json_array(model_call_id, run_id, state, currency, week, month, reserved_micro_usd,
                 settled_micro_usd, reserved_micro_company, settled_micro_company) FROM ledger ORDER BY rowid"),
        all("SELECT sql FROM sqlite_master WHERE tbl_name = 'ledger' AND sql IS NOT NULL ORDER BY name"),
    )
}

#[test]
fn migration_0058_leaves_the_ledger_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    am_store::testing::database_at_version(&path, 57).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO ledger (id, model_call_id, run_id, kind, reserved_micro_usd, state, rate_snapshot, created_at, currency, reserved_micro_company, input_micro_usd_per_mtok, output_micro_usd_per_mtok, company_micro_per_usd, counted_input_tokens, max_output_tokens, local, week, month, team)
             VALUES ('l1', 'c1', 'r1', 'model', 100, 'reserved', 's', '2026-12-29T00:00:00.000Z', 'EUR', 92, 3000000, 15000000, 920000, 10, 20, 0, '2026-12-28', '2026-12', 'core'),
                    ('l2', 'c2', 'r1', 'model', 200, 'reserved', 's', '2026-12-29T00:00:01.000Z', 'EUR', 184, 3000000, 15000000, 920000, 10, 20, 0, '2026-12-28', '2026-12', 'core');",
        )
        .unwrap();
    let before = ledger(&path);
    assert_eq!(before.0.len(), 2);

    drop(Store::open(&path).expect("migrates"));

    assert_eq!(SCHEMA_VERSION, 58);
    assert_eq!(ledger(&path), before);
    let n: i64 = Connection::open(&path)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM service_spend", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0, "no backfill");
    let week = Reader::open(&path)
        .unwrap()
        .company_week("EUR", "2026-12-28")
        .unwrap();
    assert_eq!((week.settled_micro, week.reserved_micro), (0, 276));
}
