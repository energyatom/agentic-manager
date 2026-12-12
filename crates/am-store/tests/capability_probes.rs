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
//!     files: Vec<FileProbe>,        // story 2.9 (pinned below)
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
//! SCHEMA_VERSION == 25 (26 since story 2.9)
//! ```
//!
//! Table `capability_probes(id, account_id, model, destination, tool_call,
//! schema_output, passed, why, probed_at)` with `tool_call` and
//! `schema_output` in ('passed','failed') and no-update / no-delete
//! triggers.
//!
//! Written before the migration exists (tests first, 2026-12-04).
//!
//! Story 2.9 ("Models take files"; AD-31, AD-35) extends it with migration
//! 0026 (`0026_file_probes.sql`): one row per probed file chip, written by
//! the same `RecordProbe` in the same transaction with the same
//! `probed_at`. The API pinned (tests first, 2026-12-04):
//!
//! ```text
//! am_store::FileProbe { chip: String, passed: bool, why: Option<String> }
//!     // chip "pdf" | "images" | "office" | "audio"
//! WriteCommand::RecordProbe { .., files: Vec<FileProbe> }
//!     // audit args gain one key per file row: <chip> = "passed" | "failed"
//! am_store::FileProbeRow {
//!     id: String, account_id: String, model: String, destination: String,
//!     chip: String, passed: bool, why: Option<String>, probed_at: String,
//! }   // Debug, Clone, PartialEq, Eq
//! Reader::latest_file_probes() -> Result<Vec<FileProbeRow>, StoreError>
//!     // the latest row per (account_id, model, chip), ordered by
//!     // account_id, model, chip
//! SCHEMA_VERSION == 26
//! ```
//!
//! Table `capability_file_probes(id, account_id, model, destination, chip,
//! passed, why, probed_at)`, `chip` in ('pdf','images','office','audio'),
//! `passed` in (0,1), with no-update and no-delete triggers.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use am_domain::Actor;
use am_store::{
    FileProbe, FileProbeRow, ProbeRow, Reader, SCHEMA_VERSION, Store, StoreError, WriteCommand,
};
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
        // Story 2.9: no file part probed.
        files: Vec::new(),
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

/// The schema is version 25 (migration 0025 is the capability probes;
/// story 2.9 adds 0026, the file probes, so it now reads 26).
#[test]
fn schema_is_version_25_with_capability_probes() {
    // Story 4.22 adds 0027 (what a review is shown).
    // Story 4.28 adds 0030 (untrusted words); story 4.1 adds 0031 (schedules).
    assert_eq!(SCHEMA_VERSION, 35);
    let r = rig();
    assert_eq!(r.reader().schema_version().unwrap(), 35);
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

// ------------------------------------------------------------ story 2.9

fn file(chip: &str, passed: bool, why: Option<&str>) -> FileProbe {
    FileProbe {
        chip: chip.into(),
        passed,
        why: why.map(str::to_string),
    }
}

fn probe_with_files(account: &str, model: &str, files: Vec<FileProbe>) -> WriteCommand {
    WriteCommand::RecordProbe {
        account_id: account.into(),
        model: model.into(),
        destination: LMSTUDIO_DEST.into(),
        tool_call_passed: true,
        schema_output_passed: true,
        why: None,
        files,
    }
}

fn latest_file(r: &Rig, account: &str, model: &str, chip: &str) -> Option<FileProbeRow> {
    r.reader()
        .latest_file_probes()
        .unwrap()
        .into_iter()
        .find(|p| p.account_id == account && p.model == model && p.chip == chip)
}

/// Migration 0026: the file probe table exists and is empty.
#[test]
fn schema_is_version_26_with_file_probes() {
    // Story 4.22 adds 0027 (what a review is shown).
    // Story 4.28 adds 0030 (untrusted words); story 4.1 adds 0031 (schedules).
    assert_eq!(SCHEMA_VERSION, 35);
    let r = rig();
    assert_eq!(r.reader().schema_version().unwrap(), 35);
    assert_eq!(r.count("SELECT count(*) FROM capability_file_probes"), 0);
    assert!(r.reader().latest_file_probes().unwrap().is_empty());
}

/// Row "File probe pass": `RecordProbe` with file rows writes the probe
/// row, one file row per chip and one audit entry, in one transaction with
/// one time; the audit args name each chip's result and no words.
#[test]
fn record_probe_writes_its_file_rows_and_their_audit_args() {
    let r = rig();
    stepping_clock();
    let audits_before = r.count("SELECT count(*) FROM audit_log");

    r.exec(probe_with_files(
        "local-lmstudio",
        "gpt-oss-20b",
        vec![
            file("images", true, None),
            file(
                "pdf",
                false,
                Some("Reads PDF failed: the reply did not name the word in the file."),
            ),
        ],
    ))
    .unwrap();

    assert_eq!(r.count("SELECT count(*) FROM capability_probes"), 1);
    assert_eq!(r.count("SELECT count(*) FROM capability_file_probes"), 2);
    let probe = latest(&r, "local-lmstudio", "gpt-oss-20b").unwrap();
    let images = latest_file(&r, "local-lmstudio", "gpt-oss-20b", "images").expect("images");
    let pdf = latest_file(&r, "local-lmstudio", "gpt-oss-20b", "pdf").expect("pdf");
    assert!(images.passed);
    assert_eq!(images.why, None);
    assert!(!pdf.passed);
    assert_eq!(
        pdf.why.as_deref(),
        Some("Reads PDF failed: the reply did not name the word in the file.")
    );
    for row in [&images, &pdf] {
        assert_eq!(row.destination, LMSTUDIO_DEST);
        assert_eq!(row.probed_at, probe.probed_at, "the same probed_at");
        assert!(uuid::Uuid::parse_str(&row.id).is_ok(), "{}", row.id);
    }
    assert!(
        latest_file(&r, "local-lmstudio", "gpt-oss-20b", "office").is_none(),
        "an unprobed chip has no row"
    );

    assert_eq!(
        r.count("SELECT count(*) FROM audit_log") - audits_before,
        1,
        "still exactly one audit entry"
    );
    let at: String = r
        .conn()
        .query_row(
            "SELECT at FROM audit_log WHERE action = 'capability.probed'",
            [],
            |q| q.get(0),
        )
        .unwrap();
    assert_eq!(at, probe.probed_at, "one transaction, one time");
    let args = r
        .reader()
        .audit_args("capability.probed", "local-lmstudio › gpt-oss-20b")
        .unwrap();
    assert_eq!(args.len(), 1);
    assert_eq!(args[0].get("images").map(String::as_str), Some("passed"));
    assert_eq!(args[0].get("pdf").map(String::as_str), Some("failed"));
    assert!(!args[0].contains_key("office"), "{:?}", args[0]);
    assert!(!args[0].contains_key("audio"), "{:?}", args[0]);
    assert!(!args[0].contains_key("why"), "no words in the audit");
    for v in args[0].values() {
        assert!(!v.contains("reply"), "no words in the audit: {v}");
    }
    am_store::testing::set_writer_clock(None);
}

/// A probe with no file rows writes none, and its audit args stay 2.7's.
#[test]
fn record_probe_without_files_writes_no_file_row() {
    let r = rig();
    r.exec(probe("local-lmstudio", "gpt-oss-20b", true, true, None))
        .unwrap();
    assert_eq!(r.count("SELECT count(*) FROM capability_file_probes"), 0);
    let args = r
        .reader()
        .audit_args("capability.probed", "local-lmstudio › gpt-oss-20b")
        .unwrap();
    let mut keys: Vec<&str> = args[0].keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, vec!["passed", "schema_output", "tool_call"]);
}

/// The file probe table is append-only, and its columns check their values.
#[test]
fn file_probe_rows_are_append_only_and_checked() {
    let r = rig();
    r.exec(probe_with_files(
        "local-lmstudio",
        "gpt-oss-20b",
        vec![file("images", false, Some("Reads images failed: x."))],
    ))
    .unwrap();
    let c = r.conn();
    assert!(
        c.execute("UPDATE capability_file_probes SET passed = 1", [])
            .is_err(),
        "no update"
    );
    assert!(
        c.execute("DELETE FROM capability_file_probes", []).is_err(),
        "no delete"
    );
    assert!(
        !latest_file(&r, "local-lmstudio", "gpt-oss-20b", "images")
            .unwrap()
            .passed
    );
    let bad = |chip: &str, passed: i64| {
        c.execute(
            "INSERT INTO capability_file_probes (id, account_id, model, destination, chip, passed, why, probed_at) \
             VALUES ('0190f0f0-0000-7000-8000-000000000009', 'a', 'm', 'd', ?1, ?2, NULL, '2026-12-04T10:00:00.000Z')",
            rusqlite::params![chip, passed],
        )
    };
    assert!(
        bad("video", 1).is_err(),
        "a chip is pdf, images, office or audio"
    );
    assert!(bad("pdf", 2).is_err(), "passed is 0 or 1");
}

/// The latest row per Account, model and chip wins: a later probe of one
/// chip replaces only that chip's latest; another chip, model or Account
/// keeps its own; every row is kept.
#[test]
fn latest_file_probes_returns_the_latest_row_per_chip() {
    stepping_clock();
    let r = rig();
    r.exec(probe_with_files(
        "local-lmstudio",
        "gpt-oss-20b",
        vec![file("images", true, None), file("pdf", true, None)],
    ))
    .unwrap();
    r.exec(probe_with_files(
        "local-lmstudio",
        "other-model",
        vec![file("images", true, None)],
    ))
    .unwrap();
    r.exec(probe_with_files(
        "local-lmstudio",
        "gpt-oss-20b",
        vec![file(
            "images",
            false,
            Some("Reads images failed: the reply did not name the word in the file."),
        )],
    ))
    .unwrap();

    let all = r.reader().latest_file_probes().unwrap();
    let keys: Vec<(String, String, String)> = all
        .iter()
        .map(|p| (p.account_id.clone(), p.model.clone(), p.chip.clone()))
        .collect();
    assert_eq!(
        keys,
        vec![
            (
                "local-lmstudio".into(),
                "gpt-oss-20b".into(),
                "images".into()
            ),
            ("local-lmstudio".into(), "gpt-oss-20b".into(), "pdf".into()),
            (
                "local-lmstudio".into(),
                "other-model".into(),
                "images".into()
            ),
        ],
        "ordered by Account, model, chip"
    );
    assert!(
        !latest_file(&r, "local-lmstudio", "gpt-oss-20b", "images")
            .unwrap()
            .passed,
        "the later failure wins"
    );
    assert!(
        latest_file(&r, "local-lmstudio", "gpt-oss-20b", "pdf")
            .unwrap()
            .passed,
        "another chip keeps its own latest"
    );
    assert!(
        latest_file(&r, "local-lmstudio", "other-model", "images")
            .unwrap()
            .passed
    );
    assert_eq!(r.count("SELECT count(*) FROM capability_file_probes"), 4);
    am_store::testing::set_writer_clock(None);
}
