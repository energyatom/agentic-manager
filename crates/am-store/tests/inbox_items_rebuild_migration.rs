//! Epic 4 story 33 ('4.33a'; owner, 2026-12-15: "The Inbox rebuild uses
//! one transaction, row counts checked, abort on mismatch, a survival
//! test"; AD-7, AD-28): migration 0047 rebuilds `inbox_items` and
//! `proposals` so a person's re-proposal (no step run) fits.
//!
//! - A version-46 database seeded with items of every kind in every state
//!   and rows in every table that refers to either table migrates with
//!   every row present and equal, every referrer unchanged, no broken
//!   reference, every index and trigger present with the same text and
//!   every other table's text unchanged; the referring tables found at run
//!   time are exactly the ones the step counts.
//! - The triggers still fire; a second run item of one (step run, kind) is
//!   refused; two step-run-less Proposal items are accepted; a step-run-less
//!   Review is refused.
//! - A copy that drops a row (or a referring row) fails the step's count
//!   check and rolls everything back; through the migrator it is
//!   `MigrationFailed` naming the backup, the database left at version 46.
//! - The Rust reader refuses a run-less Proposal row and a run-less item.
//!
//! The seed drops every trigger, writes the rows directly and recreates
//! each trigger from its saved text, so any state can be seeded. Written
//! before migration 0047 exists.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use am_store::{SCHEMA_VERSION, Store, StoreError};
use rusqlite::Connection;

const MIGRATION: &str = include_str!("../migrations/0047_proposal_items.sql");

/// Every table that refers to `inbox_items` or `proposals` at version 46.
const REFERRERS: [&str; 8] = [
    "step_inputs",
    "context_overflows",
    "review_shown",
    "review_verdicts",
    "schedule_notices",
    "budget_raises",
    "budget_breaches",
    "tool_approvals",
];

const T: &str = "2026-12-01T00:00:00.000Z";
const HUMAN: &str = r#"{"kind":"human","person":"owner","hat":"Reviewer"}"#;

/// Rows of every kind and state, and of every referring table.
fn seed_sql() -> String {
    let mut sql = String::new();
    sql.push_str(&format!(
        "INSERT INTO runs (id, workflow, origin, status, created_at, updated_at) VALUES ('r1', 'wf', 'manual', 'running', '{T}', '{T}'), ('r2', 'wf2', 'manual', 'failed', '{T}', '{T}');\n"
    ));
    for n in 1..=12 {
        let run = if n == 5 { "r2" } else { "r1" };
        sql.push_str(&format!(
            "INSERT INTO step_runs (id, run_id, step_key, seq, status, updated_at) VALUES ('s{n}', '{run}', 'k{n}', {n}, 'running', '{T}');\n"
        ));
    }
    for (id, step) in [("dl-one", "s8"), ("dl-two", "s9")] {
        sql.push_str(&format!(
            "INSERT INTO handoff_deliveries (id, from_run, from_step_run, from_step, from_workflow, from_team, payload_kind, payload_version, label, taint, to_teams, to_workflow, status, created_at, review) VALUES ('{id}', 'r1', '{step}', 'k-{step}', 'wf', 'core', 'output', 1, 'l', 0, '[\"core\"]', 'wf2', 'pending', '{T}', 'held');\n"
        ));
    }
    // id, kind, status, run, step, payload, taint, decision, note, choices, choice, closed, review_delivery, expired_at, body_untrusted, closed_refused, max_returns
    let items: [(&str, &str, &str, &str, &str, &str); 12] = [
        (
            "i-review-open",
            "review",
            "open",
            "s1",
            "NULL",
            "max_returns = 2",
        ),
        (
            "i-review-done",
            "review",
            "resolved",
            "s11",
            "NULL",
            "max_returns = 3, decision = 'return', note = 'fix the title'",
        ),
        (
            "i-approval",
            "approval",
            "open",
            "s2",
            "NULL",
            "body_untrusted = 0",
        ),
        (
            "i-draft",
            "draft",
            "resolved",
            "s3",
            "'s3'",
            "decision = 'dismiss'",
        ),
        (
            "i-question",
            "question",
            "resolved",
            "s4",
            "NULL",
            "decision = 'answer', choices = '[\"split_input\",\"use_fallback\"]', choice = 'use_fallback', note = 'go'",
        ),
        (
            "i-budget",
            "budget_ask",
            "open",
            "s5",
            "NULL",
            "closed = 'run_cancelled', closed_at = 'T', closed_by = 'H'",
        ),
        (
            "i-failure",
            "failure",
            "resolved",
            "s6",
            "NULL",
            "decision = 'dismiss', taint = 1",
        ),
        (
            "i-proposal",
            "proposal",
            "open",
            "s7",
            "NULL",
            "body_untrusted = 0",
        ),
        (
            "i-refused",
            "review",
            "open",
            "s8",
            "NULL",
            "max_returns = 1, review_delivery = 'dl-one', closed_refused = 'review_refused', closed_refused_at = 'T', closed_refused_by = 'H'",
        ),
        (
            "i-expired",
            "review",
            "open",
            "s9",
            "NULL",
            "max_returns = 1, review_delivery = 'dl-two', expired_at = 'T'",
        ),
        (
            "i-failure-2",
            "failure",
            "open",
            "s10",
            "NULL",
            "taint = 1, body_untrusted = 1",
        ),
        (
            "i-proposal-done",
            "proposal",
            "resolved",
            "s12",
            "NULL",
            "decision = 'dismiss'",
        ),
    ];
    for (id, kind, status, step, payload, extra) in items {
        let run = if step == "s5" { "r2" } else { "r1" };
        sql.push_str(&format!(
            "INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, payload, title, body, created_at) VALUES ('{id}', '{kind}', 'open', '{run}', '{step}', {payload}, 'title {id}', 'body {id}', '{T}');\n"
        ));
        let mut extra = extra
            .replace("'T'", &format!("'{T}'"))
            .replace("'H'", &format!("'{HUMAN}'"));
        if status == "resolved" {
            extra = format!(
                "status = 'resolved', resolved_by = '{HUMAN}', resolved_at = '{T}', {extra}"
            );
        }
        sql.push_str(&format!(
            "UPDATE inbox_items SET {extra} WHERE id = '{id}';\n"
        ));
    }
    sql.push_str(&format!(
        "INSERT INTO step_inputs (step_run_id, kind, label, taint, created_at, from_item) VALUES ('s1', 'item', 'from an item', 0, '{T}', 'i-review-done');
INSERT INTO context_overflows (id, step_run_id, turn, link_index, account, model, prompt_tokens, output_tokens, window, window_source, item_id, choice, applied_at, created_at) VALUES ('o1', 's4', 1, 0, 'acc', 'm', 10, 5, 8192, 'default', 'i-question', 'use_fallback', '{T}', '{T}');
INSERT INTO review_shown (item_id, producer_step_run_id, kinds, bytes, created_at) VALUES ('i-refused', 's8', 'handoff', 12, '{T}');
INSERT INTO review_verdicts (id, run_id, producer_step_run_id, item_id, delivery_id, verdict, actor, taint, return_no, created_at) VALUES ('v1', 'r1', 's9', 'i-expired', 'dl-two', 'approve', '{HUMAN}', 0, 0, '{T}');
INSERT INTO schedule_notices (trigger_id, run_id, item_id, created_at) VALUES ('t1', 'r1', 'i-failure', '{T}');
INSERT INTO budget_raises (id, item_id, run_id, scope, scope_key, period, cap_micro, raised_to_micro, currency, raised_by, created_at) VALUES ('b1', 'i-budget', 'r2', 'run', 'r2', 'run', 10, 20, 'EUR', '{HUMAN}', '{T}');
INSERT INTO budget_breaches (id, run_id, step_run_id, item_id, scope, scope_key, period, spend_micro, reservation_micro, cap_micro, currency, created_at) VALUES ('bb1', 'r2', 's5', 'i-budget', 'run', 'r2', 'run', 9, 2, 10, 'EUR', '{T}');
INSERT INTO tool_approvals (id, item_id, run_id, step_run_id, tool_call_id, call_seq, model_call_id, tool, arguments_json, arguments_sha256, size_bytes, status, created_at) VALUES ('a1', 'i-approval', 'r1', 's2', 'tc1', 1, 'mc1', 'send', '{{}}', 'h', 2, 'held', '{T}');
INSERT INTO proposals (id, item_id, run_id, step_run_id, call_seq, created_by, class, patches_json, summary, privilege_widening, sources_json, snapshot_hash, estimate_micro, predecessor_id, created_at) VALUES ('p1', 'i-proposal', 'r1', 's7', 1, '{{}}', 'ordinary', '[]', 'a summary', 1, '[]', 'h', NULL, NULL, '{T}');
INSERT INTO proposals (id, item_id, run_id, step_run_id, call_seq, created_by, class, patches_json, summary, privilege_widening, sources_json, snapshot_hash, estimate_micro, predecessor_id, created_at) VALUES ('p2', 'i-proposal-done', 'r1', 's12', 2, '{{}}', 'tainted_origin', '[]', 'b summary', 1, '[]', 'h', 5, 'p1', '{T}');
"
    ));
    sql
}

/// A version-46 database holding [`seed_sql`]'s rows, every trigger as it
/// was.
fn db_at_46() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    am_store::testing::database_at_version(&path, 46).unwrap();
    let c = Connection::open(&path).unwrap();
    c.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
    let triggers: Vec<(String, String)> = c
        .prepare("SELECT name, sql FROM sqlite_master WHERE type = 'trigger' ORDER BY name")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for (name, _) in &triggers {
        c.execute_batch(&format!("DROP TRIGGER {name};")).unwrap();
    }
    c.execute_batch(&seed_sql()).unwrap();
    for (_, sql) in &triggers {
        c.execute_batch(&format!("{sql};")).unwrap();
    }
    (dir, path)
}

/// Every row of `table`, each as the text of its quoted columns, sorted.
fn rows(c: &Connection, table: &str) -> Vec<String> {
    let cols: Vec<String> = c
        .prepare(&format!(
            "SELECT name FROM pragma_table_info('{table}') ORDER BY cid"
        ))
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let expr = cols
        .iter()
        .map(|c| format!("'{c}=' || quote({c})"))
        .collect::<Vec<_>>()
        .join(" || '|' || ");
    let mut out: Vec<String> = c
        .prepare(&format!("SELECT {expr} FROM {table}"))
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    out.sort();
    out
}

#[derive(Debug, PartialEq)]
struct Snapshot {
    version: i64,
    data: Vec<(String, Vec<String>)>,
    /// (type, name, sql) of every index and trigger with a text.
    objects: Vec<(String, String, String)>,
    /// (name, sql) of every table but the two rebuilt.
    tables: Vec<(String, String)>,
    /// Every index SQLite made for a constraint (no text).
    auto: Vec<String>,
}

fn snapshot(path: &Path) -> Snapshot {
    let c = Connection::open(path).unwrap();
    let mut data = Vec::new();
    for t in ["inbox_items", "proposals"].into_iter().chain(REFERRERS) {
        data.push((t.to_string(), rows(&c, t)));
    }
    let objects = c
        .prepare("SELECT type, name, sql FROM sqlite_master WHERE type IN ('index', 'trigger') AND sql IS NOT NULL ORDER BY name")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let tables = c
        .prepare("SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name NOT IN ('inbox_items', 'proposals') ORDER BY name")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let auto = c
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND sql IS NULL ORDER BY name",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    Snapshot {
        version: c
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap(),
        data,
        objects,
        tables,
        auto,
    }
}

fn broken(path: &Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })
        .unwrap()
}

fn leftovers(path: &Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name LIKE '%_0047' OR name LIKE 'm0047%'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn the_schema_is_version_48() {
    assert_eq!(SCHEMA_VERSION, 48);
}

#[test]
fn the_step_counts_every_table_that_refers_to_either_table() {
    let (_dir, path) = db_at_46();
    let c = Connection::open(&path).unwrap();
    let found: BTreeSet<String> = c
        .prepare(
            "SELECT DISTINCT m.name FROM sqlite_master m, pragma_foreign_key_list(m.name) f
             WHERE m.type = 'table' AND f.\"table\" IN ('inbox_items', 'proposals')
               AND m.name NOT IN ('inbox_items', 'proposals')",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let expected: BTreeSet<String> = REFERRERS.iter().map(|s| s.to_string()).collect();
    assert_eq!(found, expected, "the referring tables at version 46");
    for t in found
        .iter()
        .map(String::as_str)
        .chain(["inbox_items", "proposals"])
    {
        assert!(
            MIGRATION.contains(&format!("SELECT '{t}', COUNT(*) FROM {t}")),
            "0047 counts {t} before"
        );
        assert!(
            MIGRATION.contains(&format!("WHEN '{t}' THEN (SELECT COUNT(*) FROM {t})")),
            "0047 checks {t} after"
        );
    }
}

#[test]
fn every_row_index_and_trigger_survives_the_rebuild() {
    let (dir, path) = db_at_46();
    assert_eq!(broken(&path), 0, "the seed is whole");
    let before = snapshot(&path);
    assert_eq!(before.version, 46);
    assert!(
        before.data.iter().all(|(_, rows)| !rows.is_empty()),
        "{before:#?}"
    );

    // Story 4.33b: through 0047 only, so 0048's additions are not counted
    // as changes of this step.
    am_store::testing::migrate_with_step(&path, &dir.path().join("backups"), 47, MIGRATION)
        .expect("migrates");

    let after = snapshot(&path);
    assert_eq!(after.version, 47);
    assert_eq!(after.data, before.data, "every row present and equal");
    assert_eq!(
        after.objects, before.objects,
        "every index and trigger, same text"
    );
    assert_eq!(after.tables, before.tables, "every other table unchanged");
    assert_eq!(after.auto, before.auto, "the constraint indexes");
    assert_eq!(broken(&path), 0, "no broken reference");
    assert_eq!(leftovers(&path), 0, "no copy or temp table left");
}

#[test]
fn the_triggers_still_fire_and_run_less_proposal_items_fit() {
    let (_dir, path) = db_at_46();
    drop(Store::open(&path).expect("migrates"));
    let c = Connection::open(&path).unwrap();
    // Resolved items never change; an item is never replaced; taint only rises.
    assert!(
        c.execute("UPDATE inbox_items SET note = 'x' WHERE id = 'i-draft'", [])
            .is_err()
    );
    assert!(
        c.execute(
            &format!("INSERT OR REPLACE INTO inbox_items (id, kind, status, run_id, step_run_id, title, body, created_at) VALUES ('i-approval', 'approval', 'open', 'r1', 's2', 't', 'b', '{T}')"),
            [],
        )
        .is_err()
    );
    assert!(
        c.execute(
            "UPDATE inbox_items SET taint = 0 WHERE id = 'i-failure-2'",
            []
        )
        .is_err()
    );
    assert!(
        c.execute("DELETE FROM proposals WHERE id = 'p1'", [])
            .is_err()
    );
    assert!(
        c.execute("UPDATE proposals SET summary = 'x' WHERE id = 'p1'", [])
            .is_err()
    );
    // A second run item of one (step run, kind).
    let item = |id: &str, kind: &str, run: &str, step: &str| {
        c.execute(
            &format!("INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, title, body, created_at) VALUES ('{id}', '{kind}', 'open', {run}, {step}, 't', 'b', '{T}')"),
            [],
        )
    };
    assert!(
        item("i-dup", "review", "'r1'", "'s1'").is_err(),
        "one per (step run, kind)"
    );
    // Two step-run-less Proposal items are accepted.
    assert!(item("i-p-a", "proposal", "'r1'", "NULL").is_ok());
    assert!(item("i-p-b", "proposal", "'r1'", "NULL").is_ok());
    // A step-run-less item of any other kind is refused, and so is a step
    // run without a run.
    for kind in [
        "review",
        "approval",
        "draft",
        "question",
        "budget_ask",
        "failure",
    ] {
        assert!(
            item(&format!("i-{kind}-x"), kind, "'r1'", "NULL").is_err(),
            "{kind}"
        );
        assert!(
            item(&format!("i-{kind}-y"), kind, "NULL", "NULL").is_err(),
            "{kind}"
        );
    }
    assert!(
        item("i-p-c", "proposal", "NULL", "'s3'").is_err(),
        "a step run without a run"
    );
    // A step-run-less Proposal row has no call either.
    let proposal = |id: &str, item: &str, step: &str, seq: &str| {
        c.execute(
            &format!("INSERT INTO proposals (id, item_id, run_id, step_run_id, call_seq, created_by, class, patches_json, summary, privilege_widening, sources_json, snapshot_hash, created_at) VALUES ('{id}', '{item}', 'r1', {step}, {seq}, '{{}}', 'ordinary', '[]', 's', 1, '[]', 'h', '{T}')"),
            [],
        )
    };
    assert!(proposal("p-a", "i-p-a", "NULL", "NULL").is_ok());
    assert!(
        proposal("p-b", "i-p-b", "NULL", "1").is_err(),
        "a call without a step run"
    );
}

/// Splices `extra` before `DROP TABLE inbox_items;` in 0047's SQL.
fn lossy(extra: &str) -> String {
    let sql = MIGRATION.replace(
        "DROP TABLE inbox_items;",
        &format!("{extra}\nDROP TABLE inbox_items;"),
    );
    assert_ne!(sql, MIGRATION);
    sql
}

#[test]
fn a_copy_that_loses_a_row_or_a_referring_row_fails_and_rolls_back() {
    for extra in [
        "DELETE FROM inbox_items_0047 WHERE id = 'i-question';",
        "DELETE FROM proposals_0047 WHERE id = 'p2';",
        "DELETE FROM step_inputs WHERE from_item = 'i-review-done';",
        "DELETE FROM schedule_notices WHERE item_id = 'i-failure';",
    ] {
        let (_dir, path) = db_at_46();
        let before = snapshot(&path);
        let mut c = Connection::open(&path).unwrap();
        c.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
        let tx = c.transaction().unwrap();
        let e = tx.execute_batch(&lossy(extra)).expect_err(extra);
        assert!(
            e.to_string().contains("CHECK constraint failed"),
            "{extra}: the count check fails it: {e}"
        );
        drop(tx);
        drop(c);
        assert_eq!(snapshot(&path), before, "{extra}: rolled back");
        assert_eq!(leftovers(&path), 0, "{extra}");
    }
}

#[test]
fn through_the_migrator_a_lossy_copy_names_the_backup_and_changes_nothing() {
    let (dir, path) = db_at_46();
    let before = snapshot(&path);
    let backups = dir.path().join("backups");
    let e = am_store::testing::migrate_with_step(
        &path,
        &backups,
        47,
        &lossy("DELETE FROM inbox_items_0047 WHERE id = 'i-question';"),
    )
    .expect_err("the lossy step fails");
    let StoreError::MigrationFailed {
        from, to, backup, ..
    } = &e
    else {
        panic!("expected MigrationFailed, got {e:?}");
    };
    assert_eq!((*from, *to), (46, 47));
    let backup = backup.clone().expect("a backup was taken");
    assert!(backup.exists());
    assert!(e.to_string().contains(&backup.display().to_string()), "{e}");
    assert_eq!(snapshot(&path), before, "the database is unchanged");
    assert_eq!(leftovers(&path), 0);
}

#[test]
fn the_reader_refuses_a_run_less_proposal_row_and_item() {
    let (_dir, path) = db_at_46();
    let store = Store::open(&path).expect("migrates");
    let c = Connection::open(&path).unwrap();
    c.execute_batch(&format!(
        "PRAGMA foreign_keys = OFF;
         INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, title, body, created_at) VALUES ('i-runless', 'proposal', 'open', NULL, NULL, 't', 'b', '{T}');
         INSERT INTO proposals (id, item_id, run_id, step_run_id, call_seq, created_by, class, patches_json, summary, privilege_widening, sources_json, snapshot_hash, created_at) VALUES ('p-runless', 'i-runless', NULL, NULL, NULL, '{{}}', 'ordinary', '[]', 's', 1, '[]', 'h', '{T}');"
    ))
    .unwrap();
    let reader = store.reader().unwrap();
    let e = reader
        .proposal("p-runless")
        .expect_err("a run-less Proposal");
    assert!(e.to_string().contains("no run"), "{e}");
    let e = reader.inbox_item("i-runless").expect_err("a run-less item");
    assert!(e.to_string().contains("no run"), "{e}");
    let e = reader.proposal_card("i-runless").expect_err("its card");
    assert!(e.to_string().contains("no run"), "{e}");
    // A step-run-less item with a run is read, with no step run.
    c.execute_batch(&format!(
        "INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, title, body, created_at) VALUES ('i-stepless', 'proposal', 'open', 'r1', NULL, 't', 'b', '{T}');"
    ))
    .unwrap();
    let item = reader.inbox_item("i-stepless").unwrap().expect("read");
    assert_eq!(item.step_run_id, None);
    assert_eq!(item.run_id, "r1");
}
