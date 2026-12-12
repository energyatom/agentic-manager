//! The store half of epic 3 story 20, "Seats save documents with
//! write_document" (AD-8, AD-10, AD-24, AD-25, AD-29, AD-35 as amended
//! 2026-12-01; plan matrix rows 3 to 6 (the source choice), 14, 15, 18, 19
//! and 20; Decisions Decision 2, D3, D4 and D6).
//!
//! - Migration 0017 adds `document_writes` (one append-only record per
//!   successful `write_document` call, keyed by step run and call sequence,
//!   holding the checked Markdown once) and `document_versions.
//!   source_call_seq` (NULL: the attempt's output, 3.21), and admits a
//!   `write_document` engine result on its tool call's row.
//! - `Writer::apply_document_write(actor, DocumentWrite)` is the one
//!   command: the attempt's own Seat, a `running` attempt, an `issued`
//!   `write_document` call with this id at the key, the attempt's journaled
//!   `writes_document`, Markdown that passes the document check. In one
//!   transaction: the record, the call `succeeded` with result kind
//!   `engine` and label `tool:write_document`, and `document.written` (ids,
//!   the call sequence, the bytes, the taint; never the Markdown, no hash of
//!   it). A key that holds this write writes nothing and answers `Ok`; any
//!   other write at the key is refused.
//! - The finish (`SettleAndFinishDocumentStep`) picks the version's source
//!   itself: the attempt's record with the highest call sequence, else the
//!   output with 3.21's check. The version copies nothing; its taint is the
//!   attempt's committed taint at the finish.
//! - Readers: `document_write_receipt` (data-free), `has_document_write`,
//!   and the Markdown reader `document_version_text`.
//!
//! The API pinned here (tester, 2026-12-01; the plan's Code Map):
//!
//! ```text
//! am_domain::documents::DocumentWrite { tool_call_id, step_run_id, call_seq, document_id,
//!     markdown, taint }
//! am_store::Writer::apply_document_write(&self, actor: Actor, write: DocumentWrite)
//!     -> Result<(), StoreError>          (a refusal: StoreError::DocumentRefused(words))
//! am_store::Reader::document_write_receipt(&self, step_run_id: &str, call_seq: i64)
//!     -> Result<Option<DocumentWriteReceipt { tool_call_id, document_id, call_seq }>, StoreError>
//! am_store::Reader::has_document_write(&self, step_run_id: &str) -> Result<bool, StoreError>
//! am_store::Reader::document_version_text(&self, version_id: &str)
//!     -> Result<Option<String>, StoreError>
//! am_store::DocumentVersionRecord::source_call_seq: Option<i64>
//! am_store::SCHEMA_VERSION == 17
//! ```
//!
//! Written before migration 0017 or any of it exists.
#![forbid(unsafe_code)]

use std::path::PathBuf;

use am_domain::documents::DocumentWrite;
use am_domain::{Actor, InboxKind, Taint};
use am_store::audit::sha256_hex;
use am_store::{
    AttemptWrites, CallPurpose, DocumentVersionRecord, InboxItemRow, NewInboxItem, Reader,
    SCHEMA_VERSION, StepRow, Store, StoreError, ToolCallRow, WriteCommand, new_id,
};
use rusqlite::{Connection, OpenFlags, params};
use serde_json::Value;
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
const SEAT: &str = "seat-writer";
const DOCUMENT: &str = "summary-note";
const OTHER_DOCUMENT: &str = "other-note";
const TOOL: &str = "write_document";

/// Canaries no audit entry, receipt or version row may hold (AD-25).
const CANARY_ONE: &str = "canary-doc-write-one-71c";
const CANARY_TWO: &str = "canary-doc-write-two-a90";

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

fn audited_clean(arg: &Value) -> bool {
    arg == &Value::from(0) || arg == &Value::Bool(false)
}

fn audited_tainted(arg: &Value) -> bool {
    arg == &Value::from(1) || arg == &Value::Bool(true)
}

fn number(arg: &Value) -> Option<i64> {
    arg.as_i64()
        .or_else(|| arg.as_str().and_then(|s| s.parse().ok()))
}

fn md(canary: &str) -> String {
    format!("# Summary\n\nThree entries were recorded. {canary}\n")
}

// ------------------------------------------------------------------ the rig

#[derive(Debug, Clone)]
struct Run {
    id: String,
    uuid: Uuid,
}

#[derive(Debug, Clone)]
struct Attempt {
    run: Run,
    key: String,
    id: String,
}

impl Attempt {
    fn actor(&self) -> Actor {
        Actor::Seat {
            seat: SEAT.into(),
            run: self.run.uuid,
            step: self.key.clone(),
        }
    }
}

/// What a refused command must leave as it was.
#[derive(Debug, PartialEq)]
struct State {
    records: i64,
    versions: Vec<DocumentVersionRecord>,
    steps: Vec<StepRow>,
    tool_calls: Vec<ToolCallRow>,
    items: Vec<InboxItemRow>,
    audit: usize,
}

struct Rig {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
    run: Run,
}

fn rig_with(steps: &[&str]) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = Store::open(&db).unwrap();
    let uuid = Uuid::now_v7();
    let id = uuid.to_string();
    store
        .writer()
        .exec(
            engine(),
            WriteCommand::CreateRun {
                run_id: id.clone(),
                workflow: "wf".into(),
                origin: "manual".into(),
                steps: steps.iter().map(|s| s.to_string()).collect(),
                config_hash: Some(HASH.into()),
                accounts_sha256: None,
                destinations: Vec::new(),
                branches: vec![],
                hand_offs: vec![],
            },
        )
        .unwrap();
    Rig {
        _dir: dir,
        db,
        store,
        run: Run { id, uuid },
    }
}

fn rig() -> Rig {
    rig_with(&["summarise", "check"])
}

impl Rig {
    fn reader(&self) -> Reader {
        self.store.reader().unwrap()
    }

    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
    }

    fn latest(&self, key: &str) -> StepRow {
        self.reader()
            .steps(&self.run.id)
            .unwrap()
            .into_iter()
            .filter(|s| s.step_key == key)
            .max_by_key(|s| s.attempt)
            .unwrap_or_else(|| panic!("no step {key}"))
    }

    fn step(&self, id: &str) -> StepRow {
        self.reader()
            .steps(&self.run.id)
            .unwrap()
            .into_iter()
            .find(|s| s.id == id)
            .unwrap()
    }

    /// Starts the latest attempt of `key`, versioning `document`.
    fn begin(&self, key: &str, document: Option<&str>, taint: Taint) -> Attempt {
        let row = self.latest(key);
        self.exec(WriteCommand::StartAttempt {
            step_run_id: row.id.clone(),
            inputs: vec![],
            taint,
            prompt: vec![],
            writes: AttemptWrites {
                seat: SEAT.into(),
                table: None,
                document: document.map(str::to_string),
            },
            started_at: am_store::now(),
        })
        .unwrap();
        Attempt {
            run: self.run.clone(),
            key: key.into(),
            id: row.id,
        }
    }

    /// Reserves the attempt's next model call with `taint` (a tainted call
    /// raises the attempt's committed taint): its id.
    fn reserve(&self, a: &Attempt, taint: Taint) -> String {
        let call = new_id();
        let seq = self.reader().calls_for_step(&a.id).unwrap().len() as i64 + 1;
        self.exec(WriteCommand::ReserveCall {
            step_run_id: a.id.clone(),
            call_id: call.clone(),
            call_seq: seq,
            price: am_domain::money::CallPrice::local(),
            rate: am_domain::money::Rate::none("EUR"),
            counted_input_tokens: 0,
            max_output_tokens: 0,
            week: "2026-11-23".into(),
            team: "core".into(),
            taint,
            purpose: CallPurpose::Turn,
            prompt: vec![],
            account: "test-account".into(),
            model: "test-model".into(),
            turn: seq,
            try_kind: am_store::TryKind::First,
            window: None,
            caps: am_store::CallCaps::none("2026-11".to_string()),
        })
        .unwrap();
        call
    }

    /// A tool call of `tool` journaled with `status` at `seq`: its id.
    fn record(&self, a: &Attempt, seq: i64, tool: &str, status: &str) -> String {
        let id = new_id();
        self.exec(WriteCommand::RecordToolCall {
            tool_call_id: id.clone(),
            step_run_id: a.id.clone(),
            call_seq: seq,
            tool: tool.into(),
            status: status.into(),
        })
        .unwrap();
        id
    }

    fn issue(&self, a: &Attempt, seq: i64) -> String {
        self.record(a, seq, TOOL, "issued")
    }

    fn apply(&self, actor: Actor, write: DocumentWrite) -> Result<(), StoreError> {
        self.store.writer().apply_document_write(actor, write)
    }

    /// Issues call `seq` and writes `markdown` as the attempt's seat.
    fn write(&self, a: &Attempt, seq: i64, markdown: &str) -> String {
        let call = self.issue(a, seq);
        self.apply(a.actor(), doc_write(a, seq, &call, DOCUMENT, markdown))
            .unwrap();
        call
    }

    /// Finishes the document attempt with `output` on a fresh reserved call
    /// of `taint`, raising a clean Draft: the version's and item's ids.
    fn finish(
        &self,
        a: &Attempt,
        output: &str,
        taint: Taint,
    ) -> Result<(String, String), StoreError> {
        let call = self.reserve(a, taint);
        let version = new_id();
        let item = new_id();
        let expected = self
            .reader()
            .latest_document_version(DOCUMENT)
            .unwrap()
            .unwrap_or(0)
            + 1;
        self.exec(WriteCommand::SettleAndFinishDocumentStep {
            call_id: call,
            usage: None,
            step_run_id: a.id.clone(),
            output: output.into(),
            version_id: version.clone(),
            document_id: DOCUMENT.into(),
            expected_version: expected,
            item: NewInboxItem {
                id: item.clone(),
                kind: InboxKind::Draft,
                payload: Some(a.id.clone()),
                taint: Taint::Clean,
                title: format!("Draft: {DOCUMENT}"),
                body: "A new version was saved. Drafts only.".into(),
                max_returns: None,
            },
        })?;
        Ok((version, item))
    }

    fn versions(&self) -> Vec<DocumentVersionRecord> {
        self.reader().document_versions(DOCUMENT).unwrap()
    }

    fn audit(&self) -> Vec<Value> {
        let mut out = Vec::new();
        self.reader().export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn entries(&self, action: &str) -> Vec<Value> {
        self.audit()
            .into_iter()
            .filter(|e| e["action"] == action)
            .collect()
    }

    fn raw(&self) -> Connection {
        let c = Connection::open(&self.db).unwrap();
        c.pragma_update(None, "foreign_keys", "ON").unwrap();
        c
    }

    fn count(&self, sql: &str) -> i64 {
        let c = Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        c.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn records(&self) -> i64 {
        self.count("SELECT COUNT(*) FROM document_writes")
    }

    fn state(&self) -> State {
        let reader = self.reader();
        let steps = reader.steps(&self.run.id).unwrap();
        let tool_calls = steps
            .iter()
            .flat_map(|s| reader.tool_calls(&s.id).unwrap())
            .collect();
        State {
            records: self.records(),
            versions: self.versions(),
            steps,
            tool_calls,
            items: reader.inbox_items(&self.run.id).unwrap(),
            audit: self.audit().len(),
        }
    }
}

fn doc_write(a: &Attempt, seq: i64, call: &str, document: &str, markdown: &str) -> DocumentWrite {
    DocumentWrite {
        tool_call_id: call.into(),
        step_run_id: a.id.clone(),
        call_seq: seq,
        document_id: document.into(),
        markdown: markdown.into(),
        taint: Taint::Clean,
    }
}

// ------------------------------------------------------------------ tests

/// Migration 0017: schema 17; `document_writes` holds the plan's columns;
/// `document_versions` gains `source_call_seq`.
#[test]
fn migration_0017_adds_document_writes_and_the_source_column() {
    let r = rig();
    // Story 3.10 adds migration 0018 on top.
    const { assert!(SCHEMA_VERSION >= 17) };
    let c = r.raw();
    let columns = |table: &str| -> Vec<String> {
        let mut s = c
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .unwrap();
        s.query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(|x| x.unwrap())
            .collect()
    };
    let writes = columns("document_writes");
    for col in [
        "tool_call_id",
        "step_run_id",
        "call_seq",
        "document_id",
        "markdown",
        "bytes",
        "taint",
        "created_at",
    ] {
        assert!(writes.contains(&col.to_string()), "{col}: {writes:?}");
    }
    assert!(
        columns("document_versions").contains(&"source_call_seq".to_string()),
        "the version's source"
    );
}

/// Rows 2 and 18: a write commits its record (the call's key, the
/// document, the Markdown once, its bytes, taint 0), finishes the call
/// `succeeded` with result kind `engine` and label `tool:write_document`,
/// and is audited `document.written` with the ids, the call sequence, the
/// bytes and the taint, never the Markdown or its hash. The receipt holds
/// no text; `has_document_write` says yes; no version is made yet.
#[test]
fn a_write_commits_its_record_and_finishes_its_call() {
    let r = rig();
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
    assert!(!r.reader().has_document_write(&a.id).unwrap());
    let markdown = md(CANARY_ONE);

    let call = r.write(&a, 1, &markdown);

    assert_eq!(r.records(), 1);
    let c = r.raw();
    let (doc, text, bytes, taint): (String, String, i64, i64) = c
        .query_row(
            "SELECT document_id, markdown, bytes, taint FROM document_writes WHERE step_run_id = ?1 AND call_seq = 1",
            params![a.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        (doc.as_str(), text.as_str(), bytes, taint),
        (DOCUMENT, markdown.as_str(), markdown.len() as i64, 0)
    );
    let calls = r.reader().tool_calls(&a.id).unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, call);
    assert_eq!(calls[0].status, "succeeded");
    assert_eq!(calls[0].result_kind.as_deref(), Some("engine"));
    assert_eq!(
        calls[0].result_label.as_deref(),
        Some("tool:write_document")
    );
    assert_eq!(
        calls[0].result_text, None,
        "the record holds the text, once"
    );

    let receipt = r
        .reader()
        .document_write_receipt(&a.id, 1)
        .unwrap()
        .expect("a receipt");
    assert_eq!(receipt.tool_call_id, call);
    assert_eq!(receipt.document_id, DOCUMENT);
    assert_eq!(receipt.call_seq, 1);
    assert!(!format!("{receipt:?}").contains(CANARY_ONE));
    assert_eq!(r.reader().document_write_receipt(&a.id, 2).unwrap(), None);
    assert!(r.reader().has_document_write(&a.id).unwrap());
    assert!(r.versions().is_empty(), "the write makes no version");

    let written = r.entries("document.written");
    assert_eq!(written.len(), 1, "{written:#?}");
    let e = &written[0];
    assert_eq!(
        serde_json::from_value::<Actor>(e["actor"].clone()).ok(),
        Some(a.actor())
    );
    let text = e.to_string();
    assert!(text.contains(DOCUMENT), "{text}");
    assert_eq!(number(&e["args"]["call_seq"]), Some(1));
    assert_eq!(number(&e["args"]["bytes"]), Some(markdown.len() as i64));
    assert!(audited_clean(&e["args"]["taint"]), "{e}");
    let export = serde_json::to_string(&r.audit()).unwrap();
    assert!(!export.contains(CANARY_ONE), "no Markdown in the audit");
    assert!(
        !export.contains(&sha256_hex(&markdown)),
        "no hash of the Markdown in the audit"
    );
}

/// Row 18 (AD-8 as amended): the same write at its key again writes nothing
/// and answers `Ok`; the same key with another tool call id, another actor
/// or another document is refused with nothing changed.
#[test]
fn a_write_is_idempotent_by_step_run_and_call_sequence() {
    let r = rig();
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
    let markdown = md(CANARY_ONE);
    let call = r.write(&a, 1, &markdown);
    let before = r.state();

    r.apply(a.actor(), doc_write(&a, 1, &call, DOCUMENT, &markdown))
        .expect("the same write again is a replay");
    assert_eq!(r.state(), before, "a replay writes nothing");

    let other_seat = Actor::Seat {
        seat: "seat-other".into(),
        run: a.run.uuid,
        step: a.key.clone(),
    };
    for (what, actor, write) in [
        (
            "another tool call id",
            a.actor(),
            doc_write(&a, 1, &new_id(), DOCUMENT, &markdown),
        ),
        (
            "another actor",
            other_seat,
            doc_write(&a, 1, &call, DOCUMENT, &markdown),
        ),
        (
            "another document",
            a.actor(),
            doc_write(&a, 1, &call, OTHER_DOCUMENT, &markdown),
        ),
        (
            "other Markdown at the key",
            a.actor(),
            doc_write(&a, 1, &call, DOCUMENT, &md(CANARY_TWO)),
        ),
    ] {
        assert!(r.apply(actor, write).is_err(), "{what}: refused");
        assert_eq!(r.state(), before, "{what}: nothing changed");
    }
}

/// Row 19: the writer's own checks. Each is refused in words (never quoting
/// the Markdown), with nothing written: a non-Seat actor; another seat; an
/// attempt that is not `running`; no call at the key; a `table_write` call
/// at the key; an issued call with another id; a refused call; a document
/// other than the attempt's `writes_document`; an attempt that journaled
/// no document; empty, whitespace-only, NUL-bearing and over-1-MiB
/// Markdown.
#[test]
fn the_writer_refuses_every_write_outside_its_rules() {
    let r = rig_with(&["summarise", "plain", "later"]);
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
    let plain = r.begin("plain", None, Taint::Clean);
    let call = r.issue(&a, 1);
    let table_call = r.record(&a, 2, "table_write", "issued");
    let refused_call = r.record(&a, 3, TOOL, "refused");
    let plain_call = r.issue(&plain, 1);
    let queued = r.latest("later");
    let queued_attempt = Attempt {
        run: r.run.clone(),
        key: "later".into(),
        id: queued.id.clone(),
    };
    let markdown = md(CANARY_ONE);
    let big = format!("{CANARY_ONE}{}", "x".repeat(1024 * 1024));
    let before = r.state();

    let cases: Vec<(&str, Actor, DocumentWrite)> = vec![
        (
            "the engine as actor",
            engine(),
            doc_write(&a, 1, &call, DOCUMENT, &markdown),
        ),
        (
            "a person as actor",
            Actor::Human {
                person: "owner".into(),
                hat: "Owner".into(),
            },
            doc_write(&a, 1, &call, DOCUMENT, &markdown),
        ),
        (
            "another seat",
            Actor::Seat {
                seat: "seat-other".into(),
                run: a.run.uuid,
                step: a.key.clone(),
            },
            doc_write(&a, 1, &call, DOCUMENT, &markdown),
        ),
        (
            "an attempt that is not running",
            queued_attempt.actor(),
            doc_write(&queued_attempt, 1, &call, DOCUMENT, &markdown),
        ),
        (
            "no call at the key",
            a.actor(),
            doc_write(&a, 9, &call, DOCUMENT, &markdown),
        ),
        (
            "a table_write call at the key",
            a.actor(),
            doc_write(&a, 2, &table_call, DOCUMENT, &markdown),
        ),
        (
            "an issued call with another id",
            a.actor(),
            doc_write(&a, 1, &new_id(), DOCUMENT, &markdown),
        ),
        (
            "a refused call",
            a.actor(),
            doc_write(&a, 3, &refused_call, DOCUMENT, &markdown),
        ),
        (
            "another document",
            a.actor(),
            doc_write(&a, 1, &call, OTHER_DOCUMENT, &markdown),
        ),
        (
            "an attempt that journaled no document",
            plain.actor(),
            doc_write(&plain, 1, &plain_call, DOCUMENT, &markdown),
        ),
        (
            "empty Markdown",
            a.actor(),
            doc_write(&a, 1, &call, DOCUMENT, ""),
        ),
        (
            "whitespace only",
            a.actor(),
            doc_write(&a, 1, &call, DOCUMENT, " \n\t "),
        ),
        (
            "a NUL",
            a.actor(),
            doc_write(&a, 1, &call, DOCUMENT, &format!("{CANARY_ONE}\u{0}x")),
        ),
        (
            "over 1 MiB",
            a.actor(),
            doc_write(&a, 1, &call, DOCUMENT, &big),
        ),
    ];
    for (what, actor, write) in cases {
        let refused = r.apply(actor, write).expect_err(what);
        let words = refused.to_string();
        assert!(
            !words.contains(CANARY_ONE),
            "{what}: quotes the Markdown: {words:.300}"
        );
        assert!(words.len() < 2000, "{what}: {} bytes of words", words.len());
        assert_eq!(r.state(), before, "{what}: nothing changed");
    }
}

/// Row 19 (the raw forms): an insert straight into `document_writes` of a
/// document other than the attempt's `writes_document` is aborted by a
/// trigger; a record is never updated or deleted.
#[test]
fn triggers_abort_the_raw_forms() {
    let r = rig();
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
    r.write(&a, 1, &md(CANARY_ONE));
    let stray = r.issue(&a, 2);
    let c = r.raw();

    let insert = c.execute(
        "INSERT INTO document_writes (tool_call_id, step_run_id, call_seq, document_id, markdown, bytes, taint, created_at) VALUES (?1, ?2, 2, ?3, '# x', 3, 0, '2026-12-01T10:00:00.000Z')",
        params![stray, a.id, OTHER_DOCUMENT],
    );
    assert!(insert.is_err(), "another document is aborted: {insert:?}");
    for sql in [
        "UPDATE document_writes SET markdown = '# changed'",
        "UPDATE document_writes SET taint = 0",
        "DELETE FROM document_writes",
    ] {
        assert!(c.execute(sql, []).is_err(), "append-only: {sql}");
    }
    assert_eq!(r.records(), 1);
}

/// Rows 3 and 4 (D4: the writer picks the source): two writes, then a
/// final message F: one version whose source is call 2, whose bytes are
/// M2's, whose text (`document_version_text`) is M2; the step's output
/// stays F; `document_versions` holds no text; M2 is stored once.
/// `document.versioned` names its source (`call` and the call sequence).
#[test]
fn the_finish_versions_the_last_write_by_call_sequence() {
    let r = rig();
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
    let (m1, m2) = (md(CANARY_ONE), md(CANARY_TWO));
    r.write(&a, 1, &m1);
    r.write(&a, 2, &m2);
    let final_message = "Saved the summary.";

    let (version_id, _item) = r.finish(&a, final_message, Taint::Clean).unwrap();

    let versions = r.versions();
    assert_eq!(versions.len(), 1, "{versions:#?}");
    let v = &versions[0];
    assert_eq!(v.id, version_id);
    assert_eq!(v.source_call_seq, Some(2));
    assert_eq!(v.bytes, m2.len() as i64);
    assert_eq!(v.taint, Taint::Clean);
    assert_eq!(
        r.reader()
            .document_version_text(&version_id)
            .unwrap()
            .as_deref(),
        Some(m2.as_str())
    );
    let step = r.step(&a.id);
    assert_eq!(step.status, "succeeded");
    assert_eq!(step.output.as_deref(), Some(final_message));
    assert_eq!(
        r.count(&format!(
            "SELECT COUNT(*) FROM document_writes WHERE markdown LIKE '%{CANARY_TWO}%'"
        )),
        1,
        "M2 once"
    );
    let row_text: String = r
        .raw()
        .query_row(
            "SELECT id || document_id || version || run_id || attempt || step_run_id || taint || bytes || created_at || COALESCE(source_call_seq, '') FROM document_versions",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!row_text.contains(CANARY_TWO), "the version copies nothing");
    let versioned = r.entries("document.versioned");
    assert_eq!(versioned.len(), 1);
    let text = versioned[0].to_string();
    assert!(text.contains("call"), "names its source: {text}");
    assert_eq!(number(&versioned[0]["args"]["call_seq"]), Some(2), "{text}");
    assert!(!text.contains(CANARY_TWO), "{text}");
}

/// Rows 5 and 6: after a write, an empty final message still succeeds and
/// a valid one does not replace the write: both version the call.
#[test]
fn the_final_message_never_replaces_a_write() {
    for final_message in ["", "# A different document\n\nIn the final message.\n"] {
        let r = rig();
        let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
        let m = md(CANARY_ONE);
        r.write(&a, 1, &m);

        let (version_id, _) = r
            .finish(&a, final_message, Taint::Clean)
            .unwrap_or_else(|e| panic!("{final_message:?}: the finish succeeds: {e}"));

        let v = &r.versions()[0];
        assert_eq!(v.source_call_seq, Some(1), "{final_message:?}");
        assert_eq!(
            r.reader()
                .document_version_text(&version_id)
                .unwrap()
                .as_deref(),
            Some(m.as_str())
        );
        assert_eq!(r.step(&a.id).output.as_deref(), Some(final_message));
    }
}

/// Row 7: with no write, 3.21 is unchanged: the version's source is the
/// output (`source_call_seq` NULL) and its text the final message; an
/// empty final message is still refused.
#[test]
fn with_no_write_the_output_is_the_version() {
    let r = rig();
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
    let f = "# The note\n\nfrom the final message\n";
    let (version_id, _) = r.finish(&a, f, Taint::Clean).unwrap();
    let v = &r.versions()[0];
    assert_eq!(v.source_call_seq, None);
    assert_eq!(
        r.reader()
            .document_version_text(&version_id)
            .unwrap()
            .as_deref(),
        Some(f)
    );
    assert!(!r.reader().has_document_write(&a.id).unwrap());

    let r = rig();
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
    assert!(r.finish(&a, "", Taint::Clean).is_err(), "3.21's check");
    assert!(r.versions().is_empty());
}

/// Rows 14 and 15 (Decision 2): the version's taint is the attempt's committed
/// taint at the finish, never the write's at call time. A clean write
/// followed by a tainted call in the same attempt (no later write) gives a
/// version and Draft of taint 1 while the record stays taint 0; a tainted
/// attempt's write records taint 1.
#[test]
fn the_version_takes_the_attempts_taint_at_the_finish() {
    let r = rig();
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
    r.write(&a, 1, &md(CANARY_ONE));

    let (_, item) = r.finish(&a, "done", Taint::Tainted).unwrap();

    let v = &r.versions()[0];
    assert_eq!(v.source_call_seq, Some(1));
    assert_eq!(v.taint, Taint::Tainted, "taint at the finish");
    let draft = r.reader().inbox_item(&item).unwrap().unwrap();
    assert_eq!(draft.taint, Taint::Tainted);
    assert_eq!(
        r.count("SELECT taint FROM document_writes"),
        0,
        "the record keeps the write's own taint"
    );

    let r = rig();
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Tainted);
    r.write(&a, 1, &md(CANARY_ONE));
    assert_eq!(r.count("SELECT taint FROM document_writes"), 1);
    let written = r.entries("document.written");
    assert!(
        audited_tainted(&written[0]["args"]["taint"]),
        "{}",
        written[0]
    );
    r.finish(&a, "done", Taint::Clean).unwrap();
    assert_eq!(r.versions()[0].taint, Taint::Tainted);
}

/// Row 20: a raw version insert whose `source_call_seq` names no record of
/// its step run and document, or not the newest one, is aborted.
#[test]
fn a_raw_version_must_name_its_newest_record() {
    let r = rig();
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
    r.write(&a, 1, &md(CANARY_ONE));
    r.write(&a, 2, &md(CANARY_TWO));
    let c = r.raw();
    for (what, seq) in [("no record", 7), ("not the newest", 1)] {
        let insert = c.execute(
            "INSERT INTO document_versions (id, document_id, version, run_id, attempt, step_run_id, taint, bytes, created_at, source_call_seq) VALUES (?1, ?2, 1, ?3, 1, ?4, 0, 10, '2026-12-01T10:00:00.000Z', ?5)",
            params![new_id(), DOCUMENT, r.run.id, a.id, seq],
        );
        assert!(insert.is_err(), "{what}: aborted: {insert:?}");
    }
    assert!(r.versions().is_empty());
}

/// Row 16: a failed attempt keeps its record and gets no version; row 17:
/// the next attempt of the same step versions its own write.
#[test]
fn a_failed_attempt_keeps_its_record_and_adds_no_version() {
    let r = rig();
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
    r.write(&a, 1, &md(CANARY_ONE));
    let call = r.reserve(&a, Taint::Clean);
    r.exec(WriteCommand::FailWithItem {
        step_run_id: a.id.clone(),
        settle: Some(am_store::CallSettlement {
            call_id: call,
            usage: None,
        }),
        output: None,
        item: NewInboxItem {
            id: new_id(),
            kind: InboxKind::Failure,
            payload: Some(a.id.clone()),
            taint: Taint::Clean,
            title: "Failure".into(),
            body: "The step failed.".into(),
            max_returns: None,
        },
    })
    .expect("the attempt fails");
    assert!(r.versions().is_empty(), "no version");
    assert_eq!(r.records(), 1, "the record stays");
    assert_eq!(r.step(&a.id).status, "failed");
}

/// Review round 1, R2 (defence in depth): a record whose own taint is 1
/// under an attempt whose committed taint is 0 at the finish gives a
/// version of taint 1 (and so its Draft); a raw version below its record's
/// taint is aborted.
#[test]
fn the_version_takes_at_least_its_records_taint() {
    let r = rig();
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
    let call = r.issue(&a, 1);
    r.apply(
        a.actor(),
        DocumentWrite {
            taint: Taint::Tainted,
            ..doc_write(&a, 1, &call, DOCUMENT, &md(CANARY_ONE))
        },
    )
    .unwrap();
    assert_eq!(r.count("SELECT taint FROM document_writes"), 1);
    assert_eq!(r.step(&a.id).taint, Taint::Clean, "the attempt stays clean");

    let (_, item) = r.finish(&a, "done", Taint::Clean).unwrap();

    assert_eq!(r.versions()[0].taint, Taint::Tainted);
    let draft = r.reader().inbox_item(&item).unwrap().unwrap();
    assert_eq!(draft.taint, Taint::Tainted);

    // The raw form: a version naming a tainted record with taint 0.
    let r = rig();
    let a = r.begin("summarise", Some(DOCUMENT), Taint::Clean);
    let call = r.issue(&a, 1);
    let m = md(CANARY_ONE);
    r.apply(
        a.actor(),
        DocumentWrite {
            taint: Taint::Tainted,
            ..doc_write(&a, 1, &call, DOCUMENT, &m)
        },
    )
    .unwrap();
    let c = r.raw();
    c.execute(
        "UPDATE step_runs SET status = 'succeeded', output = 'done', finished_at = '2026-12-01T10:00:00.000Z' WHERE id = ?1",
        params![a.id],
    )
    .unwrap();
    let insert = c.execute(
        "INSERT INTO document_versions (id, document_id, version, run_id, attempt, step_run_id, taint, bytes, created_at, source_call_seq) VALUES (?1, ?2, 1, ?3, 1, ?4, 0, ?5, '2026-12-01T10:00:00.000Z', 1)",
        params![new_id(), DOCUMENT, r.run.id, a.id, m.len() as i64],
    );
    assert!(insert.is_err(), "below its record's taint: {insert:?}");
}

/// Review round 1, R1: a version-16 database holding a 3.21 version (from
/// its attempt's output) and its Draft migrates to 17 unchanged: the row
/// is the same with `source_call_seq` NULL, its text is still the output,
/// and the Draft still names the attempt whose version shows it.
#[test]
fn a_3_21_version_survives_migration_0017() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    am_store::testing::database_at_version(&db, 16).unwrap();
    let output = "# The note\n\nfrom the final message\n";
    {
        let c = Connection::open(&db).unwrap();
        c.pragma_update(None, "foreign_keys", "ON").unwrap();
        c.execute_batch(&format!(
            r#"
            INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
              VALUES ('r1', 'wf', 'manual', 'running', '2026-11-30T10:00:00.000Z', '2026-11-30T10:00:00.000Z', 'h');
            INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
              VALUES ('s1', 'r1', 'summarise', 0, 1, 'queued', NULL, 0, '2026-11-30T10:00:00.000Z');
            UPDATE step_runs SET status = 'running', seat = '{SEAT}', writes_document = '{DOCUMENT}',
              started_at = '2026-11-30T10:00:01.000Z', updated_at = '2026-11-30T10:00:01.000Z' WHERE id = 's1';
            UPDATE step_runs SET status = 'succeeded', output = '{}',
              finished_at = '2026-11-30T10:00:02.000Z', updated_at = '2026-11-30T10:00:02.000Z' WHERE id = 's1';
            INSERT INTO document_versions (id, document_id, version, run_id, attempt, step_run_id, taint, bytes, created_at)
              VALUES ('v1', '{DOCUMENT}', 1, 'r1', 1, 's1', 0, {}, '2026-11-30T10:00:02.000Z');
            INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, payload, taint, title, body, created_at)
              VALUES ('i1', 'draft', 'open', 'r1', 's1', 's1', 0, 'Draft: {DOCUMENT} version 1', 'A new version was saved.', '2026-11-30T10:00:02.000Z');
            "#,
            output.replace('\'', "''"),
            output.len()
        ))
        .unwrap();
    }
    let before: Vec<String> = {
        let c = Connection::open(&db).unwrap();
        let row: String = c
            .query_row(
                "SELECT id || '|' || document_id || '|' || version || '|' || run_id || '|' || attempt || '|' || step_run_id || '|' || taint || '|' || bytes || '|' || created_at FROM document_versions",
                [],
                |r| r.get(0),
            )
            .unwrap();
        vec![row]
    };

    let store = Store::open(&db).unwrap();

    let reader = store.reader().unwrap();
    let versions = reader.document_versions(DOCUMENT).unwrap();
    assert_eq!(versions.len(), 1);
    let v = &versions[0];
    assert_eq!(v.source_call_seq, None);
    assert_eq!(
        vec![format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}",
            v.id,
            v.document_id,
            v.version,
            v.run_id,
            v.attempt,
            v.step_run_id,
            i64::from(v.taint.is_tainted()),
            v.bytes,
            v.created_at
        )],
        before,
        "the row is unchanged"
    );
    assert_eq!(
        reader.document_version_text("v1").unwrap().as_deref(),
        Some(output)
    );
    let draft = reader.inbox_item("i1").unwrap().expect("the Draft stays");
    assert_eq!(draft.kind, InboxKind::Draft);
    let payload = draft.payload.as_deref().expect("its attempt");
    let shown = reader
        .document_version_of(payload)
        .unwrap()
        .expect("the Draft's version");
    assert_eq!(
        reader.document_version_text(&shown.id).unwrap().as_deref(),
        Some(output),
        "the Draft still shows the old output"
    );
}
