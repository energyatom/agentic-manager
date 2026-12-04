//! Story 2.7 ("Capability chips and Test this model"; R4, AD-31, AD-35),
//! the store slice: migration 0025 (`0025_capability_probes.sql`,
//! additive). A probe result is project state (AD-35: "capability probe
//! results"), written by a typed command with an explicit actor and its
//! `capability.probed` audit entry in one transaction. The table is
//! append-only, and the latest row per Account and model wins.
//!
//! The API pinned here (tests first, 2026-12-04):
//!
//! ```text
//! WriteCommand::RecordProbe {
//!     account_id: String,
//!     model: String,
//!     destination: String,          // "<provider> <base_url>" of the Account then
//!     tool_call_passed: bool,
//!     schema_output_passed: bool,
//!     why: Option<String>,          // the app's own words; never model text
//! }   // probed_at = the writer's now (set_writer_clock in tests);
//!     // passed = tool_call_passed && schema_output_passed
//!     // audit: action "capability.probed", target "<account> › <model>",
//!     //        args { passed: "true"|"false", tool_call: "passed"|"failed",
//!     //               schema_output: "passed"|"failed" } (no why, no content)
//!
//! am_store::ProbeRow {
//!     id: String, account_id: String, model: String, destination: String,
//!     tool_call_passed: bool, schema_output_passed: bool, passed: bool,
//!     why: Option<String>, probed_at: String,
//! }
//! Reader::latest_probes() -> Result<Vec<ProbeRow>, StoreError>
//!     // the latest row per (account_id, model), ordered by account_id, model
//! SCHEMA_VERSION == 25
//! ```
//!
//! Table `capability_probes(id, account_id, model, destination, tool_call,
//! schema_output, passed, why, probed_at)` with `tool_call` and
//! `schema_output` in ('passed','failed') and no-update / no-delete
//! triggers.
//!
//! Written before the migration exists (tests first, 2026-12-04).
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use am_domain::Actor;
use am_store::{ProbeRow, Reader, SCHEMA_VERSION, Store, StoreError, WriteCommand};
use rusqlite::Connection;

const LMSTUDIO_DEST: &str = "lmstudio http://127.0.0.1:1234/v1";

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = Store::open(&db).unwrap();
    Rig {
        _dir: dir,
        db,
        store,
    }
}

/// The writer's clock: 2026-12-04T10:00:00Z, one minute later on each read.
fn stepping_clock() {
    let base: jiff::Timestamp = "2026-12-04T10:00:00Z".parse().unwrap();
    let n = Arc::new(AtomicI64::new(0));
    am_store::testing::set_writer_clock(Some(Box::new(move || {
        let i = n.fetch_add(1, Ordering::SeqCst);
        base + jiff::SignedDuration::from_mins(i)
    })));
}

fn probe(account: &str, model: &str, tool: bool, schema: bool, why: Option<&str>) -> WriteCommand {
    WriteCommand::RecordProbe {
        account_id: account.into(),
        model: model.into(),
        destination: LMSTUDIO_DEST.into(),
        tool_call_passed: tool,
        schema_output_passed: schema,
        why: why.map(str::to_string),
    }
}

impl Rig {
    fn reader(&self) -> Reader {
        self.store.reader().unwrap()
    }

    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(owner(), cmd)
    }

    fn conn(&self) -> Connection {
        Connection::open(&self.db).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.conn().query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

fn latest(r: &Rig, account: &str, model: &str) -> Option<ProbeRow> {
    r.reader()
        .latest_probes()
        .unwrap()
        .into_iter()
        .find(|p| p.account_id == account && p.model == model)
}

/// The schema is version 25 (migration 0025 is the capability probes).
#[test]
fn schema_is_version_25_with_capability_probes() {
    assert_eq!(SCHEMA_VERSION, 25);
    let r = rig();
    assert_eq!(r.reader().schema_version().unwrap(), 25);
    assert_eq!(r.count("SELECT count(*) FROM capability_probes"), 0);
}

/// A passing probe is one row, with its destination, both parts passed,
/// `passed` set and the writer's time; and one `capability.probed` audit
/// entry by the owner, in the same transaction, naming no content.
#[test]
fn record_probe_writes_the_row_and_its_audit_entry() {
    let r = rig();
    // Set after the open: a fresh store reads the clock once per migration
    // (plan change 4).
    stepping_clock();
    let audits_before = r.count("SELECT count(*) FROM audit_log");

    r.exec(probe("local-lmstudio", "gpt-oss-20b", true, true, None))
        .unwrap();

    assert_eq!(r.count("SELECT count(*) FROM capability_probes"), 1);
    let row = latest(&r, "local-lmstudio", "gpt-oss-20b").expect("the row");
    assert_eq!(row.destination, LMSTUDIO_DEST);
    assert!(row.tool_call_passed && row.schema_output_passed && row.passed);
    assert_eq!(row.why, None);
    assert!(
        row.probed_at.starts_with("2026-12-04T10:0"),
        "{}",
        row.probed_at
    );
    assert!(row.probed_at.ends_with('Z'), "{}", row.probed_at);
    assert!(
        uuid::Uuid::parse_str(&row.id).is_ok(),
        "a UUIDv7 id: {}",
        row.id
    );

    assert_eq!(
        r.count("SELECT count(*) FROM audit_log") - audits_before,
        1,
        "exactly one audit entry"
    );
    let (actor, at, target): (String, String, String) = r
        .conn()
        .query_row(
            "SELECT actor, at, target FROM audit_log WHERE action = 'capability.probed'",
            [],
            |q| Ok((q.get(0)?, q.get(1)?, q.get(2)?)),
        )
        .unwrap();
    assert!(actor.contains("owner"), "{actor}");
    assert_eq!(at, row.probed_at, "one transaction, one time");
    assert_eq!(target, "local-lmstudio › gpt-oss-20b");
    let args = r
        .reader()
        .audit_args("capability.probed", "local-lmstudio › gpt-oss-20b")
        .unwrap();
    assert_eq!(args.len(), 1);
    assert_eq!(args[0].get("passed").map(String::as_str), Some("true"));
    assert_eq!(args[0].get("tool_call").map(String::as_str), Some("passed"));
    assert_eq!(
        args[0].get("schema_output").map(String::as_str),
        Some("passed")
    );
    assert!(!args[0].contains_key("why"), "no words in the audit");
    am_store::testing::set_writer_clock(None);
}

/// A partial pass is a failed probe: `passed` is false and the words are
/// kept; its audit says which part failed.
#[test]
fn a_partial_pass_is_stored_failed_with_its_words() {
    stepping_clock();
    let r = rig();
    r.exec(probe(
        "local-lmstudio",
        "gpt-oss-20b",
        true,
        false,
        Some("Schema output failed: the reply is not JSON."),
    ))
    .unwrap();
    let row = latest(&r, "local-lmstudio", "gpt-oss-20b").unwrap();
    assert!(row.tool_call_passed);
    assert!(!row.schema_output_passed);
    assert!(!row.passed);
    assert_eq!(
        row.why.as_deref(),
        Some("Schema output failed: the reply is not JSON.")
    );
    let args = r
        .reader()
        .audit_args("capability.probed", "local-lmstudio › gpt-oss-20b")
        .unwrap();
    assert_eq!(args[0].get("passed").map(String::as_str), Some("false"));
    assert_eq!(args[0].get("tool_call").map(String::as_str), Some("passed"));
    assert_eq!(
        args[0].get("schema_output").map(String::as_str),
        Some("failed")
    );
    am_store::testing::set_writer_clock(None);
}

/// The table is append-only: an update or a delete is refused by its
/// triggers, and the row stays as written.
#[test]
fn probe_rows_cannot_be_updated_or_deleted() {
    stepping_clock();
    let r = rig();
    r.exec(probe("local-lmstudio", "gpt-oss-20b", false, false, None))
        .unwrap();
    let c = r.conn();
    assert!(
        c.execute("UPDATE capability_probes SET passed = 1", [])
            .is_err(),
        "no update"
    );
    assert!(
        c.execute("UPDATE capability_probes SET tool_call = 'passed'", [])
            .is_err(),
        "no update"
    );
    assert!(
        c.execute("DELETE FROM capability_probes", []).is_err(),
        "no delete"
    );
    let row = latest(&r, "local-lmstudio", "gpt-oss-20b").unwrap();
    assert!(!row.passed && !row.tool_call_passed);
    am_store::testing::set_writer_clock(None);
}

/// The columns check their values: a part is `passed` or `failed`, and
/// `passed` is 0 or 1.
#[test]
fn probe_columns_check_their_values() {
    let r = rig();
    let c = r.conn();
    let bad = |tool: &str, passed: i64| {
        c.execute(
            "INSERT INTO capability_probes (id, account_id, model, destination, tool_call, schema_output, passed, why, probed_at) \
             VALUES ('0190f0f0-0000-7000-8000-000000000001', 'a', 'm', 'd', ?1, 'passed', ?2, NULL, '2026-12-04T10:00:00.000Z')",
            rusqlite::params![tool, passed],
        )
    };
    assert!(bad("maybe", 1).is_err(), "a part is passed or failed");
    assert!(bad("passed", 2).is_err(), "passed is 0 or 1");
}

/// The latest row per Account and model wins: a pass then a failure reads
/// failed; another model or Account keeps its own latest row.
#[test]
fn latest_probes_returns_the_latest_row_per_pair() {
    stepping_clock();
    let r = rig();
    r.exec(probe("local-lmstudio", "gpt-oss-20b", true, true, None))
        .unwrap();
    r.exec(probe("local-lmstudio", "other-model", true, true, None))
        .unwrap();
    r.exec(probe("bench", "gpt-oss-20b", false, false, None))
        .unwrap();
    r.exec(probe(
        "local-lmstudio",
        "gpt-oss-20b",
        false,
        true,
        Some("Tool call failed: the model answered in prose."),
    ))
    .unwrap();

    let all = r.reader().latest_probes().unwrap();
    assert_eq!(all.len(), 3, "{all:#?}");
    let keys: Vec<(String, String)> = all
        .iter()
        .map(|p| (p.account_id.clone(), p.model.clone()))
        .collect();
    assert_eq!(
        keys,
        vec![
            ("bench".to_string(), "gpt-oss-20b".to_string()),
            ("local-lmstudio".to_string(), "gpt-oss-20b".to_string()),
            ("local-lmstudio".to_string(), "other-model".to_string()),
        ],
        "ordered by Account, then model"
    );
    let lm = latest(&r, "local-lmstudio", "gpt-oss-20b").unwrap();
    assert!(!lm.passed, "the later failure wins");
    assert_eq!(
        lm.why.as_deref(),
        Some("Tool call failed: the model answered in prose.")
    );
    assert!(latest(&r, "local-lmstudio", "other-model").unwrap().passed);
    assert!(!latest(&r, "bench", "gpt-oss-20b").unwrap().passed);
    assert_eq!(
        r.count("SELECT count(*) FROM capability_probes"),
        4,
        "every probe is kept"
    );
    am_store::testing::set_writer_clock(None);
}

/// No probe yet reads empty.
#[test]
fn no_probe_reads_empty() {
    let r = rig();
    assert!(r.reader().latest_probes().unwrap().is_empty());
}
