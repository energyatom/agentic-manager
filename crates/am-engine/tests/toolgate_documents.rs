//! Epic 3 story 20 (AD-10, AD-11, AD-29, AD-46 as amended 2026-12-01; plan
//! matrix rows 1, 10, 11, 12, 13, 18 (the port), 24 (unit) and 27;
//! Decisions D5 and D7): ToolGate's `write_document` path.
//!
//! - Offered only to a step that declares `document:` and whose seat's
//!   grants hold `write_document` (the Write documents capability's one
//!   tool); the spec is the document tool's for that one id.
//! - Admitted only when granted, the step declares a document, and the
//!   call's `document`, when it is text, names it; a missing or non-string
//!   `document`, a missing `markdown` or arguments that are no JSON object
//!   are admitted, so the tool words them (D5). Each refusal is audited
//!   `toolgate.refused` with the call's taint, worded from config ids only.
//! - Run: the tool prepares the Markdown; ToolGate writes it through the
//!   `DocumentWriter` port (the one caller) as the attempt's Seat and
//!   builds the `EngineResult` itself from engine values (the declared id
//!   and the call sequence); a tool refusal or the port's refusal is words
//!   for the model (`GateError::Tool`), a store failure stops the step.
//! - A gate with no document writer refuses `write_document` in words (D7);
//!   `draft_message` and `workspace_write` stay refused by class.
//! - The engine's implementation of the port over the store answers a
//!   replay with the first write and refuses anything else at the key; the
//!   result is rebuilt by `engine_result_of` from the store's receipt.
//!
//! The API pinned here (tester, 2026-12-01; the plan's Code Map):
//!
//! ```text
//! am_domain::documents::{DocumentWriter, DocumentWrite, DocumentWritten, DocumentWriteError,
//!     DocumentTool, PreparedDocument}
//! DocumentWriter::record_document(&self, actor: Actor, write: DocumentWrite)
//!     -> Result<DocumentWritten, DocumentWriteError>
//! am_engine::toolgate::ToolGate::with_documents(self, writer: Arc<dyn DocumentWriter>,
//!     tool: Arc<dyn DocumentTool>) -> ToolGate
//! am_engine::toolgate::StepTools { grants, seat_team, table, document: Option<String> }
//! am_engine::document_writer::StoreDocumentWriter::new(store: &Store) -> StoreDocumentWriter
//! am_engine::toolgate::engine_result_of(reader, step_run_id, call_seq) (dispatches on the
//!     journaled tool)
//! ```
//!
//! Through ToolGate's own API with test-local fakes; no network. Written
//! before any of it exists.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use am_domain::documents::{
    DocumentTool, DocumentWrite, DocumentWriteError, DocumentWriter, DocumentWritten,
    PreparedDocument,
};
use am_domain::rows::{RowWrite, RowWriteError, RowWriter, RowWritten};
use am_domain::{Actor, CancelSignal, EngineResult, Taint, ToolCall, ToolSpec};
use am_engine::TokenSignal;
use am_engine::document_writer::StoreDocumentWriter;
use am_engine::toolgate::{
    CallPlace, GateError, GateOutput, StepTools, ToolGate, engine_result_of,
};
use am_store::{AttemptWrites, Store, WriteCommand, new_id};
use am_testkit::CollectAudit;
use tokio_util::sync::CancellationToken;

const DOCUMENT: &str = "summary-note";
const OTHER: &str = "other-note";
const TOOL: &str = "write_document";
/// What the fake tool prepares from any good call.
const PREPARED: &str = "# Prepared\n\nthe tool's checked Markdown\n";

fn seat() -> Actor {
    static RUN: std::sync::OnceLock<uuid::Uuid> = std::sync::OnceLock::new();
    Actor::Seat {
        seat: "seat-work".into(),
        run: *RUN.get_or_init(uuid::Uuid::now_v7),
        step: "work".into(),
    }
}

fn cancel() -> Arc<dyn CancelSignal> {
    TokenSignal::signal(CancellationToken::new())
}

fn facts(grants: &[&str], document: Option<&str>) -> StepTools {
    StepTools {
        grants: grants
            .iter()
            .map(|g| g.to_string())
            .collect::<BTreeSet<String>>(),
        seat_team: "core".into(),
        table: None,
        document: document.map(str::to_string),
        // Story 4.9: the step's recorded URLs and instruction words.
        net: Default::default(),
    }
}

fn place_at(seq: i64, taint: Taint) -> CallPlace {
    CallPlace {
        step_run_id: "step-run-1".into(),
        call_seq: seq,
        tool_call_id: "tool-call-1".into(),
        taint,
    }
}

fn place() -> CallPlace {
    place_at(1, Taint::Clean)
}

fn doc_call(args: &str) -> ToolCall {
    ToolCall {
        id: "call-1".into(),
        name: TOOL.into(),
        arguments_json: args.into(),
    }
}

fn good_call() -> ToolCall {
    doc_call(&format!(
        r##"{{"document":"{DOCUMENT}","markdown":"# Note"}}"##
    ))
}

/// A row writer never meant to be called.
struct NoRows;
impl RowWriter for NoRows {
    fn write_row(&self, _: Actor, _: RowWrite) -> Result<RowWritten, RowWriteError> {
        Err(RowWriteError::Failed("this test writes no row".into()))
    }
}

/// A document-writer port that records what it is asked and answers as
/// told (or with the engine's answer for the asked write).
struct Docs {
    asked: Mutex<Vec<(Actor, DocumentWrite)>>,
    answer: Option<Result<DocumentWritten, DocumentWriteError>>,
}

impl Docs {
    fn ok() -> Arc<Docs> {
        Arc::new(Docs {
            asked: Mutex::new(vec![]),
            answer: None,
        })
    }
    fn answering(answer: Result<DocumentWritten, DocumentWriteError>) -> Arc<Docs> {
        Arc::new(Docs {
            asked: Mutex::new(vec![]),
            answer: Some(answer),
        })
    }
    fn asked(&self) -> Vec<(Actor, DocumentWrite)> {
        self.asked.lock().unwrap().clone()
    }
}

impl DocumentWriter for Docs {
    fn record_document(
        &self,
        actor: Actor,
        write: DocumentWrite,
    ) -> Result<DocumentWritten, DocumentWriteError> {
        let answer = self.answer.clone().unwrap_or_else(|| {
            Ok(DocumentWritten {
                document_id: write.document_id.clone(),
                call_seq: write.call_seq,
            })
        });
        self.asked.lock().unwrap().push((actor, write));
        answer
    }
}

/// A document tool: a spec from the id; `prepare` gives [`PREPARED`], or
/// refuses arguments holding `"bad"` in its own words.
struct Tool;
impl DocumentTool for Tool {
    fn spec(&self, document_id: &str) -> ToolSpec {
        ToolSpec {
            name: TOOL.into(),
            description: format!("Saves a draft of {document_id}."),
            input_schema_json: format!(
                r#"{{"type":"object","properties":{{"document":{{"enum":["{document_id}"]}}}}}}"#
            ),
        }
    }
    fn prepare(
        &self,
        arguments_json: &str,
        _document_id: &str,
    ) -> Result<PreparedDocument, String> {
        if arguments_json.contains("\"bad\"") {
            Err("the call's `markdown` is empty".into())
        } else {
            Ok(PreparedDocument {
                markdown: PREPARED.into(),
            })
        }
    }
}

/// A row tool (test-local: am-engine does not depend on am-tools) whose
/// spec names the declared table, so a gate can offer `table_write`; it
/// prepares nothing, since these tests write no row.
struct RowSpec;
impl am_domain::rows::RowTool for RowSpec {
    fn spec(&self, table: &am_domain::rows::DeclaredTable) -> ToolSpec {
        ToolSpec {
            name: "table_write".into(),
            description: format!("Writes a row of {}.", table.id),
            input_schema_json: r#"{"type":"object"}"#.into(),
        }
    }
    fn prepare(
        &self,
        _arguments_json: &str,
        _table: &am_domain::rows::DeclaredTable,
    ) -> Result<am_domain::rows::PreparedRow, String> {
        Err("this test writes no row".into())
    }
}

fn gate(docs: Arc<Docs>, audit: Arc<CollectAudit>) -> ToolGate {
    ToolGate::shipped(Arc::new(NoRows), Some(Arc::new(RowSpec)), audit)
        .with_documents(docs, Arc::new(Tool))
}

/// Row 1: offered only with the grant and the declaration; the spec is the
/// tool's for the declared id; with a table and the Tables grant too, both
/// tools are offered.
#[test]
fn write_document_is_offered_only_with_the_grant_and_a_declared_document() {
    let g = gate(Docs::ok(), CollectAudit::new());
    assert_eq!(
        g.offered(&facts(&[TOOL], Some(DOCUMENT))),
        vec![Tool.spec(DOCUMENT)]
    );
    let names =
        |s: &StepTools| -> Vec<String> { g.offered(s).into_iter().map(|t| t.name).collect() };
    assert!(!names(&facts(&[TOOL], None)).contains(&TOOL.to_string()));
    assert!(!names(&facts(&[], Some(DOCUMENT))).contains(&TOOL.to_string()));
    let both = StepTools {
        table: Some(am_domain::rows::DeclaredTable {
            id: "entries".into(),
            team: "core".into(),
            columns: vec![],
        }),
        ..facts(&["table_read", "table_write", TOOL], Some(DOCUMENT))
    };
    let mut with_table = names(&both);
    with_table.sort();
    assert_eq!(
        with_table,
        vec!["table_write".to_string(), TOOL.to_string()]
    );
}

/// Rows 10, 11 and 12: not granted, no document declared and another
/// document id are refused, each audited `toolgate.refused` (the Seat, the
/// tool, the run and the step, the call's taint) and worded from config ids
/// only; the port is never asked. Clean and tainted alike.
#[test]
fn refusals_are_audited_with_the_calls_taint_and_config_ids_only() {
    const CANARY: &str = "canary-doc-id-0f3";
    for taint in [Taint::Clean, Taint::Tainted] {
        let at = place_at(1, taint);
        let flag = if taint.is_tainted() { "1" } else { "0" };
        for (what, step, call, words) in [
            (
                "not granted",
                facts(&[], Some(DOCUMENT)),
                good_call(),
                vec![TOOL, "not granted", "seat-work"],
            ),
            (
                "no document declared",
                facts(&[TOOL], None),
                good_call(),
                vec!["declares no document", "work"],
            ),
            (
                "another document id",
                facts(&[TOOL], Some(DOCUMENT)),
                doc_call(&format!(r##"{{"document":"{OTHER}","markdown":"# x"}}"##)),
                vec![DOCUMENT],
            ),
            (
                "a canary document id",
                facts(&[TOOL], Some(DOCUMENT)),
                doc_call(&format!(r##"{{"document":"{CANARY}","markdown":"# x"}}"##)),
                vec![DOCUMENT],
            ),
            (
                "another id in other case",
                facts(&[TOOL], Some(DOCUMENT)),
                doc_call(r##"{"document":"SUMMARY-NOTE","markdown":"# x"}"##),
                vec![DOCUMENT],
            ),
        ] {
            let audit = CollectAudit::new();
            let docs = Docs::ok();
            let g = gate(docs.clone(), audit.clone());
            let refused = g
                .admit(&seat(), &step, &at, &call)
                .expect_err(&format!("{what} ({taint:?})"));
            for w in &words {
                assert!(refused.contains(w), "{what}: names `{w}`: {refused}");
            }
            assert!(!refused.contains(CANARY), "{what}: {refused}");
            assert!(
                !refused.contains(OTHER),
                "{what}: names config ids only: {refused}"
            );
            let events = audit.events();
            assert_eq!(events.len(), 1, "{what}: {events:#?}");
            let e = &events[0];
            assert_eq!(e.action, "toolgate.refused");
            assert_eq!(e.actor, seat());
            assert!(
                e.target.starts_with("tool:write_document run:"),
                "{}",
                e.target
            );
            assert!(e.target.ends_with(" step:work"), "{}", e.target);
            assert_eq!(
                e.args.get("taint").map(String::as_str),
                Some(flag),
                "{what}"
            );
            let seen = format!("{} {} {:?}", e.target, e.outcome, e.args);
            assert!(
                !seen.contains(CANARY) && !seen.contains(OTHER),
                "{what}: {seen}"
            );
            assert!(docs.asked().is_empty(), "{what}: the port is never asked");
        }
    }
}

/// D5 (row 13): a call whose `document` is missing or no string, or whose
/// arguments are no JSON object, is admitted; the tool words it. A granted,
/// declared, well-named call is admitted.
#[test]
fn malformed_arguments_are_admitted_for_the_tool_to_word() {
    let audit = CollectAudit::new();
    let g = gate(Docs::ok(), audit.clone());
    // Seven calls in all: spread over two step runs so each stays within
    // the manifest's 5 uses per step (row 28).
    let second = CallPlace {
        step_run_id: "step-run-2".into(),
        ..place()
    };
    for (i, args) in [
        r##"{"markdown":"# x"}"##.to_string(),
        r##"{"document":7,"markdown":"# x"}"##.to_string(),
        format!(r##"{{"document":"{DOCUMENT}"}}"##),
        format!(r##"{{"document":"{DOCUMENT}","markdown":7}}"##),
        "not json at all".to_string(),
        format!(r##"["{DOCUMENT}"]"##),
    ]
    .into_iter()
    .enumerate()
    {
        let at = if i % 2 == 0 { place() } else { second.clone() };
        let admitted = g.admit(
            &seat(),
            &facts(&[TOOL], Some(DOCUMENT)),
            &at,
            &doc_call(&args),
        );
        assert!(admitted.is_ok(), "{args}: admitted: {admitted:?}");
    }
    assert!(
        g.admit(
            &seat(),
            &facts(&[TOOL], Some(DOCUMENT)),
            &place(),
            &good_call()
        )
        .is_ok()
    );
    assert!(
        audit
            .events()
            .iter()
            .all(|e| e.action != "toolgate.refused")
    );
}

/// Rows 2, 14 and 24 (unit): a run writes through the port once, as the
/// Seat, at the call's key, with the tool's prepared Markdown and the
/// call's taint, and comes back as the engine's result for the declared id
/// and the call sequence, clean or tainted. Canaries in the Markdown, an
/// unknown argument and the provider's call id never reach the result,
/// which equals the result of a canary-free call at the same sequence.
#[tokio::test]
async fn a_write_runs_through_the_port_and_returns_the_engines_result() {
    for taint in [Taint::Clean, Taint::Tainted] {
        let docs = Docs::ok();
        let g = gate(docs.clone(), CollectAudit::new());
        let call = ToolCall {
            id: "canary-call-id-6d0".into(),
            name: TOOL.into(),
            arguments_json: format!(
                r##"{{"document":"{DOCUMENT}","markdown":"canary-md-2c4","canary_key_9b":"canary-arg-77e"}}"##
            ),
        };
        let permit = g
            .admit(
                &seat(),
                &facts(&[TOOL], Some(DOCUMENT)),
                &place_at(4, taint),
                &call,
            )
            .expect("admitted");

        let ran = g.run(permit, cancel()).await;

        let result = match ran {
            Ok(GateOutput::Engine(r)) => r,
            other => panic!("{taint:?}: an engine result: {other:?}"),
        };
        let expected = EngineResult::document_written(&DocumentWritten {
            document_id: DOCUMENT.into(),
            call_seq: 4,
        });
        assert_eq!(result, expected, "{taint:?}");
        assert_eq!(result.label(), "tool:write_document");
        for canary in [
            "canary-call-id-6d0",
            "canary-md-2c4",
            "canary_key_9b",
            "canary-arg-77e",
        ] {
            assert!(
                !result.text().contains(canary),
                "{canary}: {}",
                result.text()
            );
            assert!(!result.label().contains(canary));
        }
        let asked = docs.asked();
        assert_eq!(asked.len(), 1, "{asked:#?}");
        let (actor, write) = &asked[0];
        assert_eq!(actor, &seat());
        assert_eq!(
            (
                write.tool_call_id.as_str(),
                write.step_run_id.as_str(),
                write.call_seq,
                write.document_id.as_str(),
                write.markdown.as_str(),
                write.taint
            ),
            ("tool-call-1", "step-run-1", 4, DOCUMENT, PREPARED, taint)
        );
    }
}

/// Row 8 and AD-10: errors stay untrusted. The tool's refusal is words for
/// the model without asking the port; the port's refusal is words too; a
/// store failure stops the step. None is an engine result.
#[tokio::test]
async fn errors_come_back_as_words_never_as_an_engine_result() {
    let step = facts(&[TOOL], Some(DOCUMENT));

    let docs = Docs::ok();
    let g = gate(docs.clone(), CollectAudit::new());
    let bad = doc_call(&format!(
        r##"{{"document":"{DOCUMENT}","markdown":"bad","x":"bad"}}"##
    ));
    let permit = g.admit(&seat(), &step, &place(), &bad).unwrap();
    match g.run(permit, cancel()).await {
        Err(GateError::Tool(words)) => assert!(words.contains("markdown"), "{words}"),
        other => panic!("the tool's words: {other:?}"),
    }
    assert!(docs.asked().is_empty(), "a bad call never reaches the port");

    let g = gate(
        Docs::answering(Err(DocumentWriteError::Refused(
            "the step is not running".into(),
        ))),
        CollectAudit::new(),
    );
    let permit = g.admit(&seat(), &step, &place(), &good_call()).unwrap();
    assert!(matches!(
        g.run(permit, cancel()).await,
        Err(GateError::Tool(_))
    ));

    let g = gate(
        Docs::answering(Err(DocumentWriteError::Failed("disk full".into()))),
        CollectAudit::new(),
    );
    let permit = g.admit(&seat(), &step, &place(), &good_call()).unwrap();
    assert!(matches!(
        g.run(permit, cancel()).await,
        Err(GateError::Store(_))
    ));
}

/// D7: a gate built without a document writer refuses `write_document` in
/// words (at admission or at run), and nothing reports success. Row 27:
/// `draft_message` and `workspace_write`, granted, stay refused by class.
#[tokio::test]
async fn without_a_document_writer_and_for_other_local_write_tools_it_is_refused() {
    let bare = ToolGate::shipped(Arc::new(NoRows), None, CollectAudit::new());
    match bare.admit(
        &seat(),
        &facts(&[TOOL], Some(DOCUMENT)),
        &place(),
        &good_call(),
    ) {
        Err(words) => assert!(words.contains(TOOL), "{words}"),
        Ok(permit) => assert!(
            bare.run(permit, cancel()).await.is_err(),
            "a gate with no writer never succeeds"
        ),
    }

    for id in ["draft_message", "workspace_write"] {
        let g = gate(Docs::ok(), CollectAudit::new());
        let call = ToolCall {
            id: "call-1".into(),
            name: id.into(),
            arguments_json: "{}".into(),
        };
        let refused = g
            .admit(&seat(), &facts(&[id], Some(DOCUMENT)), &place(), &call)
            .expect_err("refused by class");
        assert!(
            refused.contains(id) && refused.contains("local-write"),
            "{id}: {refused}"
        );
    }
}

// ------------------------------------------------- the port over the store

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

/// A store with one running attempt of `work` versioning [`DOCUMENT`] and
/// one issued `write_document` call at sequence 1: (store, step run, call
/// id, the attempt's seat).
fn store_with_an_issued_call(dir: &tempfile::TempDir) -> (Store, String, String, Actor) {
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let run = uuid::Uuid::now_v7();
    let w = store.writer();
    w.exec(
        engine(),
        WriteCommand::CreateRun {
            run_id: run.to_string(),
            workflow: "wf".into(),
            origin: "manual".into(),
            steps: vec!["work".into()],
            config_hash: None,
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![],
        },
    )
    .unwrap();
    let step_run = store.reader().unwrap().steps(&run.to_string()).unwrap()[0]
        .id
        .clone();
    w.exec(
        engine(),
        WriteCommand::StartAttempt {
            step_run_id: step_run.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-work".into(),
                table: None,
                document: Some(DOCUMENT.into()),
            },
            started_at: am_store::now(),
        },
    )
    .unwrap();
    let call = new_id();
    w.exec(
        engine(),
        WriteCommand::RecordToolCall {
            tool_call_id: call.clone(),
            step_run_id: step_run.clone(),
            call_seq: 1,
            tool: TOOL.into(),
            status: "issued".into(),
        },
    )
    .unwrap();
    let actor = Actor::Seat {
        seat: "seat-work".into(),
        run,
        step: "work".into(),
    };
    (store, step_run, call, actor)
}

/// Row 18 (the engine half): the port's `record_document` twice with one
/// key and one write commits one record and answers equally; the same key
/// with another tool call id, actor or document is refused (nothing
/// written). The result is rebuilt by `engine_result_of` from the receipt,
/// equal to the engine's own; a call that wrote nothing rebuilds none.
#[test]
fn the_store_port_is_idempotent_and_the_result_is_rebuilt_from_the_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let (store, step_run, call, actor) = store_with_an_issued_call(&dir);
    let port = StoreDocumentWriter::new(&store);
    let write = DocumentWrite {
        tool_call_id: call.clone(),
        step_run_id: step_run.clone(),
        call_seq: 1,
        document_id: DOCUMENT.into(),
        markdown: "# Note\n\ncanary-port-md-12a\n".into(),
        taint: Taint::Clean,
    };

    let first = port
        .record_document(actor.clone(), write.clone())
        .expect("written");
    let again = port
        .record_document(actor.clone(), write.clone())
        .expect("a replay");

    assert_eq!(first, again);
    assert_eq!(
        first,
        DocumentWritten {
            document_id: DOCUMENT.into(),
            call_seq: 1
        }
    );
    let other_actor = Actor::Seat {
        seat: "seat-other".into(),
        run: uuid::Uuid::now_v7(),
        step: "work".into(),
    };
    for (what, a, w) in [
        (
            "another tool call id",
            actor.clone(),
            DocumentWrite {
                tool_call_id: new_id(),
                ..write.clone()
            },
        ),
        ("another actor", other_actor, write.clone()),
        (
            "another document",
            actor.clone(),
            DocumentWrite {
                document_id: OTHER.into(),
                ..write.clone()
            },
        ),
    ] {
        assert!(port.record_document(a, w).is_err(), "{what}: refused");
    }
    let reader = store.reader().unwrap();
    assert_eq!(reader.tool_calls(&step_run).unwrap()[0].status, "succeeded");
    assert_eq!(
        engine_result_of(&reader, &step_run, 1).unwrap(),
        Some(EngineResult::document_written(&first))
    );
    assert_eq!(engine_result_of(&reader, &step_run, 2).unwrap(), None);
}
