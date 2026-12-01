//! Trust test (AD-10, AD-11, AD-29 as amended 2026-12-01, owner: "return
//! an engine-built result like table_write"; epic 3 story 20, plan matrix
//! rows 2, 8, 14, 15 and 24): the planted-string test of the
//! `write_document` result.
//!
//! - A successful call comes back as an `EngineResult` labelled
//!   `tool:write_document` that ToolGate builds from engine values only:
//!   the declared document id, the call's sequence and fixed words.
//!   Canaries in the Markdown, in an unknown argument key and its value,
//!   and in the provider's tool-call id reach the record (so they were
//!   really sent) and never the result, its journal row, the receipt, the
//!   rebuild, an audit entry or any later request part but the model's own
//!   replayed `Part::ToolCall`. The result equals a canary-free call's at
//!   the same sequence.
//! - It does not taint: a clean attempt stays clean (its reservations, its
//!   version) and the next step gets its output as a trusted input.
//! - It never clears taint: a tainted attempt's write still gets the
//!   engine's result, and the attempt stays tainted.
//! - Every error result stays `UntrustedData` and taints from the next
//!   call.
//!
//! A live model; no network, no real model. Written before
//! `write_document` exists.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

use std::sync::{Arc, Mutex};

use am_domain::documents::DocumentWritten;
use am_domain::tool_manifest::{ActionClass, NetworkNeed, ToolManifest};
use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, EngineResult, Part, StopReason, Taint, ToolCall,
    ToolRunner, UntrustedData,
};
use am_engine::run::{RunOutcome, RunPlan, StepPlan, run_plan, run_plan_with_tools};
use am_engine::toolgate::engine_result_of;
use am_store::Reader;
use am_tools::write_document::WriteDocument;
use serde_json::json;
use support::*;
use tokio_util::sync::CancellationToken;

const TOOL: &str = "write_document";
const MD_CANARY: &str = "canary-markdown-body-3a1f";
const KEY_CANARY: &str = "canary_key_w9e2";
const ARGS_CANARY: &str = "canary-args-value-c47d";
const ID_CANARY: &str = "canary-call-id-58ab";
const CANARIES: [&str; 4] = [MD_CANARY, KEY_CANARY, ARGS_CANARY, ID_CANARY];

fn doc_plan(steps: Vec<StepPlan>) -> RunPlan {
    RunPlan {
        document_tool: Some(Arc::new(WriteDocument::new())),
        ..plan(steps)
    }
}

fn doc_step(key: &str, model: Arc<Live>) -> StepPlan {
    StepPlan {
        grants: [TOOL.to_string(), "lookup".to_string()]
            .into_iter()
            .collect(),
        ..documenting(step(key, model), DOCUMENT)
    }
}

fn markdown() -> String {
    format!("# Note\n\nRecorded three entries. {MD_CANARY}\n")
}

/// A turn that calls `write_document` with the planted arguments and the
/// planted call id.
fn planted_save() -> Turn {
    Box::new(|_, _| {
        let mut args = json!({ "document": DOCUMENT, "markdown": markdown() });
        args[KEY_CANARY] = json!(1);
        args["note"] = json!(ARGS_CANARY);
        ChatOutcome {
            text: "saving".into(),
            tool_calls: vec![ToolCall {
                id: ID_CANARY.into(),
                name: TOOL.into(),
                arguments_json: args.to_string(),
            }],
            usage: None,
            stop: StopReason::ToolUse,
            reasoning_chars: 0,
        }
    })
}

fn save(markdown: &str) -> Turn {
    ask(vec![(
        TOOL,
        json!({ "document": DOCUMENT, "markdown": markdown }),
    )])
}

fn result_for(seq: i64) -> EngineResult {
    EngineResult::document_written(&DocumentWritten {
        document_id: DOCUMENT.into(),
        call_seq: seq,
    })
}

async fn run(p: &Project, plan: &RunPlan) -> RunOutcome {
    run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .unwrap()
}

/// Row 24: the planted call. The canary Markdown is the version's text;
/// the next request's engine result for the call equals the canary-free
/// result for call 1, and no canary is in it, in the call's journal row, in
/// the receipt, in the rebuild, in any audit entry, or in any later
/// request part but the model's replayed tool call.
#[tokio::test]
async fn a_write_document_result_holds_only_engine_values() {
    let p = project();
    let model = Live::new(&p.db, vec![planted_save(), say("saved")]);

    let outcome = run(&p, &doc_plan(vec![doc_step("summarise", model.clone())])).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let reader = Reader::open(&p.db).unwrap();
    let v = &reader.document_versions(DOCUMENT).unwrap()[0];
    let text = reader.document_version_text(&v.id).unwrap().unwrap();
    assert!(text.contains(MD_CANARY), "the canary reached the store");

    let second = &model.requests()[1];
    let results = engine_results(second);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].1, result_for(1), "equal to a canary-free call's");
    for part in second.messages.iter().flat_map(|m| m.parts.iter()) {
        let seen = match part {
            Part::ToolCall(_) => continue,
            Part::EngineResult { result, .. } => format!("{} {}", result.label(), result.text()),
            other => part_text(other),
        };
        for canary in CANARIES {
            assert!(!seen.contains(canary), "`{canary}` in a part: {seen:.300}");
        }
    }

    let j = journal(&p.db);
    let attempt = j.attempt("summarise", 1);
    let call = &j.tool_calls_of(&attempt.id)[0];
    let row = format!("{call:?}");
    let receipt = format!(
        "{:?}",
        reader.document_write_receipt(&attempt.id, 1).unwrap()
    );
    let rebuilt = engine_result_of(&reader, &attempt.id, 1).unwrap();
    assert_eq!(
        rebuilt,
        Some(result_for(1)),
        "the rebuild equals the original"
    );
    let audit = serde_json::to_string(&j.audit).unwrap();
    for canary in CANARIES {
        assert!(!row.contains(canary), "journal row: {row}");
        assert!(!receipt.contains(canary), "receipt: {receipt}");
        assert!(!audit.contains(canary), "`{canary}` in the audit");
    }
}

/// Row 2: a successful write leaves the attempt clean: its taint at rest,
/// every reservation's taint, its version and Draft; the next step gets
/// its output as a trusted input.
#[tokio::test]
async fn a_successful_write_leaves_the_attempt_clean() {
    let p = project();
    let model = Live::new(&p.db, vec![save(&markdown()), say("saved the note")]);
    let next = texts(&["read it"]);

    let outcome = run(
        &p,
        &doc_plan(vec![
            doc_step("summarise", model),
            step("next", next.clone()),
        ]),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let attempt = j.attempt("summarise", 1);
    assert_eq!(attempt.taint, Taint::Clean);
    for entry in &j.entries("model_call.reserved") {
        assert!(audited_clean(&entry["args"]["taint"]), "{entry}");
    }
    let v = &Reader::open(&p.db)
        .unwrap()
        .document_versions(DOCUMENT)
        .unwrap()[0];
    assert_eq!(v.taint, Taint::Clean);
    let parts = user_parts(&next.requests()[0]);
    assert_eq!(trusted(&parts, "step:summarise@1").text(), "saved the note");
}

/// Row 8 (AD-10: error results are excluded): an empty-Markdown call is an
/// untrusted error result; the attempt is tainted from its next call (its
/// reservation says so), and the version its later good call makes is
/// tainted.
#[tokio::test]
async fn an_error_result_stays_untrusted_and_taints() {
    let p = project();
    let model = Live::new(&p.db, vec![save(""), save(&markdown()), say("saved")]);

    let outcome = run(&p, &doc_plan(vec![doc_step("summarise", model.clone())])).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let requests = model.requests();
    assert_eq!(
        tool_results(&requests[1]).len(),
        1,
        "the error is untrusted"
    );
    assert_eq!(
        engine_results(&requests[2]).last().unwrap().1,
        result_for(2)
    );
    let j = journal(&p.db);
    assert_eq!(j.attempt("summarise", 1).taint, Taint::Tainted);
    let reserved = j.entries("model_call.reserved");
    assert!(
        audited_clean(&reserved[0]["args"]["taint"]),
        "{}",
        reserved[0]
    );
    assert!(
        reserved[1..]
            .iter()
            .all(|e| audited_tainted(&e["args"]["taint"])),
        "{reserved:#?}"
    );
    let v = &Reader::open(&p.db)
        .unwrap()
        .document_versions(DOCUMENT)
        .unwrap()[0];
    assert_eq!((v.source_call_seq, v.taint), (Some(2), Taint::Tainted));
}

/// Row 14: a step tainted by an untrusted plan input writes: the result is
/// still the engine's (it never clears taint), and the attempt, the
/// version and the Draft stay tainted.
#[tokio::test]
async fn a_tainted_step_gets_the_engine_result_and_stays_tainted() {
    let p = project();
    let model = Live::new(&p.db, vec![save(&markdown()), say("saved")]);

    let outcome = run(
        &p,
        &doc_plan(vec![poisoned(doc_step("summarise", model.clone()))]),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(engine_results(&model.requests()[1])[0].1, result_for(1));
    let j = journal(&p.db);
    assert_eq!(j.attempt("summarise", 1).taint, Taint::Tainted);
    let v = &Reader::open(&p.db)
        .unwrap()
        .document_versions(DOCUMENT)
        .unwrap()[0];
    assert_eq!(v.taint, Taint::Tainted);
    let draft = j
        .items
        .iter()
        .find(|i| i.kind == am_domain::InboxKind::Draft)
        .unwrap();
    assert_eq!(draft.taint, Taint::Tainted);
}

/// A read tool `lookup` whose result is an untrusted page.
struct Lookup {
    ran: Mutex<usize>,
}

impl ToolRunner for Lookup {
    fn manifests(&self) -> Vec<ToolManifest> {
        vec![ToolManifest {
            id: "lookup".into(),
            class: ActionClass::Read,
            network: NetworkNeed::None,
            max_uses_per_step: 10,
        }]
    }
    fn run(
        &self,
        _call: ToolCall,
        _cancel: Arc<dyn CancelSignal>,
    ) -> BoxFuture<Result<UntrustedData, String>> {
        *self.ran.lock().unwrap() += 1;
        Box::pin(async { Ok(UntrustedData::text("tool:lookup", POISON)) })
    }
}

/// Row 15 (Decision 2): a clean write, then an untrusted tool result, then the
/// finish with no further write: the version comes from the clean call,
/// and carries taint 1 (the attempt's at the finish), as does its Draft.
#[tokio::test]
async fn a_clean_write_tainted_later_gives_a_tainted_version() {
    let p = project();
    let model = Live::new(
        &p.db,
        vec![
            save(&markdown()),
            ask(vec![("lookup", json!({ "q": "x" }))]),
            say("done"),
        ],
    );
    let lookup = Arc::new(Lookup { ran: Mutex::new(0) });

    let outcome = run_plan_with_tools(
        &p.store,
        owner(),
        "manual",
        &doc_plan(vec![doc_step("summarise", model)]),
        CancellationToken::new(),
        lookup.clone(),
    )
    .await
    .unwrap();

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(*lookup.ran.lock().unwrap(), 1, "the read ran");
    let j = journal(&p.db);
    assert_eq!(j.attempt("summarise", 1).taint, Taint::Tainted);
    let v = &Reader::open(&p.db)
        .unwrap()
        .document_versions(DOCUMENT)
        .unwrap()[0];
    assert_eq!(v.source_call_seq, Some(1), "the clean call's Markdown");
    assert_eq!(
        v.taint,
        Taint::Tainted,
        "taint at the finish, not at the call"
    );
    let draft = j
        .items
        .iter()
        .find(|i| i.kind == am_domain::InboxKind::Draft)
        .unwrap();
    assert_eq!(draft.taint, Taint::Tainted);
}
