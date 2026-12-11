//! Engine test, the ticket's verify (AD-8, AD-10, AD-11, AD-29, AD-35,
//! AD-43, AD-46 as amended 2026-12-01; epic 3 story 20, plan matrix rows 2
//! to 7, 9 (the step's half), 16, 17 and 28): a step that declares
//! `document: D`, whose seat holds the Write documents capability's
//! `write_document`, saves its document through ToolGate.
//!
//! - It is offered exactly am-tools' `write_document` spec for D.
//! - A call commits one record (call journaled `issued`, then `succeeded`
//!   with result kind `engine`), comes back as the engine's result (D, the
//!   call's sequence, fixed words), and leaves the attempt clean.
//! - The finish makes one version of D from the last successful call by
//!   call sequence (or from the final message when there was none, 3.21
//!   unchanged), with one Draft; the version references the call's record
//!   and copies nothing; the step's output stays its final message, which
//!   may then be empty.
//! - Bad Markdown is an untrusted error result that writes nothing; a tool
//!   turn whose journaled reply passes 3.9's 1 MiB limit fails the step
//!   before the tool runs, in words naming the 1 MiB limit, and writes
//!   nothing; an attempt that fails after a write adds no version; a later
//!   attempt (a loop-back) adds the next version.
//! - The sixth call in an attempt passes the manifest's limit of 5 and is
//!   refused; the step fails.
//!
//! API pinned (tester, 2026-12-01; the plan's Code Map): `RunPlan.
//! document_tool: Option<Arc<dyn DocumentTool>>`, `am_tools::write_document::
//! WriteDocument`, `EngineResult::document_written(&DocumentWritten)`,
//! `DocumentVersionRecord.source_call_seq`, `Reader::document_version_text`.
//!
//! No network, no real model. Written before any of it exists.
#![forbid(unsafe_code)]

mod support;

use std::sync::Arc;

use am_domain::documents::{DocumentTool, DocumentWritten};
use am_domain::{EngineResult, InboxKind, Taint};
use am_engine::run::{RunOutcome, RunPlan, StepPlan, run_plan};
use am_store::{DocumentVersionRecord, Reader};
use am_tools::write_document::WriteDocument;
use serde_json::{Value, json};
use support::*;
use tokio_util::sync::CancellationToken;

const TOOL: &str = "write_document";
const WRITE_DOC_LABEL: &str = "tool:write_document";
const M1: &str = "# Summary\n\n- the first draft canary-m1-4a7\n";
const M2: &str = "# Summary\n\n- the second draft canary-m2-b19\n";
const FINAL: &str = "Saved the summary note.";

/// [`plan`] with am-tools' `write_document` as the document tool, as
/// `agentic run` wires it (am-app).
fn doc_plan(steps: Vec<StepPlan>) -> RunPlan {
    RunPlan {
        document_tool: Some(Arc::new(WriteDocument::new())),
        ..plan(steps)
    }
}

/// `step` declaring [`DOCUMENT`], its seat granted `write_document` (Write
/// documents on).
fn doc_step(key: &str, model: Arc<Live>) -> StepPlan {
    StepPlan {
        grants: [TOOL.to_string()].into_iter().collect(),
        ..documenting(step(key, model), DOCUMENT)
    }
}

fn save_args(markdown: &str) -> Value {
    json!({ "document": DOCUMENT, "markdown": markdown })
}

/// A turn that saves `markdown` with one `write_document` call.
fn save(markdown: &str) -> Turn {
    ask(vec![(TOOL, save_args(markdown))])
}

async fn run(p: &Project, plan: &RunPlan) -> RunOutcome {
    run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .unwrap()
}

fn versions_of(db: &std::path::Path) -> Vec<DocumentVersionRecord> {
    Reader::open(db)
        .unwrap()
        .document_versions(DOCUMENT)
        .unwrap()
}

fn text_of_version(db: &std::path::Path, v: &DocumentVersionRecord) -> String {
    Reader::open(db)
        .unwrap()
        .document_version_text(&v.id)
        .unwrap()
        .unwrap_or_else(|| panic!("version {} has a text", v.version))
}

fn result_for(seq: i64) -> EngineResult {
    EngineResult::document_written(&DocumentWritten {
        document_id: DOCUMENT.into(),
        call_seq: seq,
    })
}

/// How many times `needle` is stored in the journal's text columns that
/// could hold a document (the record, the outputs, the versions).
fn stored_count(db: &std::path::Path, needle: &str) -> i64 {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let like = format!("%{needle}%");
    let q = |sql: &str| -> i64 { c.query_row(sql, [&like], |r| r.get(0)).unwrap() };
    q("SELECT COUNT(*) FROM document_writes WHERE markdown LIKE ?1")
        + q("SELECT COUNT(*) FROM step_runs WHERE output LIKE ?1")
        + q("SELECT COUNT(*) FROM tool_calls WHERE COALESCE(result_text, '') LIKE ?1")
}

/// Rows 2 and 3, the verify: the step is offered exactly the spec for D;
/// its call is journaled `succeeded` with result kind `engine` and label
/// `tool:write_document`; the next request holds the engine's result for D
/// and call 1 and no untrusted tool result; the attempt stays clean; one
/// version of D (source call 1, its bytes, taint 0) whose text is the
/// call's Markdown, stored once (not on the output); the output is the
/// final message; one open clean Draft whose words hold no Markdown;
/// `document.written` audited with no Markdown.
#[tokio::test]
async fn a_write_then_a_finish_leaves_one_version_from_the_call() {
    let p = project();
    let model = Live::new(&p.db, vec![save(M1), say(FINAL)]);

    let outcome = run(&p, &doc_plan(vec![doc_step("summarise", model.clone())])).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    let spec = WriteDocument::new().spec(DOCUMENT);
    for (n, r) in requests.iter().enumerate() {
        assert_eq!(r.tools, vec![spec.clone()], "request {n}");
    }
    let results = engine_results(&requests[1]);
    assert_eq!(results.len(), 1, "{:#?}", requests[1].messages);
    assert_eq!(results[0].1, result_for(1));
    assert_eq!(results[0].1.label(), WRITE_DOC_LABEL);
    assert!(tool_results(&requests[1]).is_empty(), "no untrusted result");

    let j = journal(&p.db);
    let attempt = j.attempt("summarise", 1);
    assert_eq!(attempt.status, "succeeded");
    assert_eq!(
        attempt.taint,
        Taint::Clean,
        "a write leaves the attempt clean"
    );
    assert_eq!(attempt.output.as_deref(), Some(FINAL));
    let calls = j.tool_calls_of(&attempt.id);
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(
        (
            calls[0].tool.as_str(),
            calls[0].status.as_str(),
            calls[0].call_seq,
            calls[0].result_kind.as_deref(),
            calls[0].result_label.as_deref()
        ),
        (TOOL, "succeeded", 1, Some("engine"), Some(WRITE_DOC_LABEL))
    );

    let versions = versions_of(&p.db);
    assert_eq!(versions.len(), 1, "{versions:#?}");
    let v = &versions[0];
    assert_eq!(
        (
            v.version,
            v.attempt,
            v.step_run_id.as_str(),
            v.taint,
            v.bytes,
            v.source_call_seq
        ),
        (
            1,
            1,
            attempt.id.as_str(),
            Taint::Clean,
            M1.len() as i64,
            Some(1)
        )
    );
    assert_eq!(text_of_version(&p.db, v), M1);
    assert_eq!(stored_count(&p.db, "canary-m1-4a7"), 1, "M stored once");

    let drafts: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Draft)
        .collect();
    assert_eq!(drafts.len(), 1, "{:#?}", j.items);
    assert_eq!(drafts[0].status, "open");
    assert_eq!(drafts[0].taint, Taint::Clean);
    assert_eq!(drafts[0].payload.as_deref(), Some(attempt.id.as_str()));
    let words = format!("{}\n{}", drafts[0].title, drafts[0].body.words());
    assert!(
        !words.contains("canary-m1-4a7"),
        "engine words only: {words}"
    );

    assert_eq!(j.entries("document.written").len(), 1);
    let export = serde_json::to_string(&j.audit).unwrap();
    assert!(
        !export.contains("canary-m1-4a7"),
        "no Markdown in the audit"
    );
}

/// Row 4: two calls in one attempt leave one version holding the second.
#[tokio::test]
async fn two_writes_leave_one_version_holding_the_second() {
    let p = project();
    let model = Live::new(&p.db, vec![save(M1), save(M2), say(FINAL)]);

    let outcome = run(&p, &doc_plan(vec![doc_step("summarise", model.clone())])).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let versions = versions_of(&p.db);
    assert_eq!(versions.len(), 1, "{versions:#?}");
    assert_eq!(versions[0].source_call_seq, Some(2));
    assert_eq!(text_of_version(&p.db, &versions[0]), M2);
    let results = engine_results(&model.requests()[2]);
    assert_eq!(
        results.iter().map(|(_, r)| r.clone()).collect::<Vec<_>>(),
        vec![result_for(1), result_for(2)]
    );
}

/// Rows 5 and 6: after a write, an empty final message still succeeds
/// (output ""), and a valid final message does not replace the call's
/// Markdown.
#[tokio::test]
async fn the_final_message_never_replaces_the_write() {
    for final_message in ["", "# Another document\n\nin the final message\n"] {
        let p = project();
        let model = Live::new(&p.db, vec![save(M1), say(final_message)]);

        let outcome = run(&p, &doc_plan(vec![doc_step("summarise", model)])).await;

        assert_eq!(
            outcome.status, "succeeded",
            "{final_message:?}: {outcome:?}"
        );
        let attempt = journal(&p.db).attempt("summarise", 1);
        assert_eq!(attempt.output.as_deref(), Some(final_message));
        let versions = versions_of(&p.db);
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].source_call_seq, Some(1));
        assert_eq!(text_of_version(&p.db, &versions[0]), M1);
    }
}

/// Row 7: a document step that makes no call still versions its final
/// message as 3.21 does (source the output).
#[tokio::test]
async fn a_step_with_no_call_versions_its_final_message() {
    let p = project();
    let model = Live::new(&p.db, vec![say(M2)]);

    let outcome = run(&p, &doc_plan(vec![doc_step("summarise", model)])).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let versions = versions_of(&p.db);
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].source_call_seq, None);
    assert_eq!(text_of_version(&p.db, &versions[0]), M2);
}

/// Row 8 (the verify): empty, whitespace-only and NUL-bearing Markdown each
/// come back as an untrusted error result (`tool:write_document`) naming
/// the rule, the call `failed`, and write nothing; the attempt is tainted
/// from then on, so the version its final message makes is tainted.
#[tokio::test]
async fn bad_markdown_is_an_untrusted_error_that_writes_nothing() {
    for (what, markdown, rule) in [
        ("empty", "", "empty"),
        ("whitespace", "  \n\t ", "empty"),
        ("a NUL", "# Note canary-nul-e2e\u{0}x", "NUL"),
    ] {
        let p = project();
        let model = Live::new(&p.db, vec![save(markdown), say("# Fallback note\n")]);

        let outcome = run(&p, &doc_plan(vec![doc_step("summarise", model.clone())])).await;

        assert_eq!(outcome.status, "succeeded", "{what}: {outcome:?}");
        let second = &model.requests()[1];
        assert!(
            engine_results(second).is_empty(),
            "{what}: no engine result"
        );
        let errors = tool_results(second);
        assert_eq!(errors.len(), 1, "{what}");
        assert_eq!(errors[0].1.label(), WRITE_DOC_LABEL, "{what}");
        let words = text_of(&errors[0].1);
        assert!(words.contains(rule), "{what}: names the rule: {words}");
        assert!(!words.contains("canary-nul-e2e"), "{what}: {words}");
        let j = journal(&p.db);
        let attempt = j.attempt("summarise", 1);
        let calls = j.tool_calls_of(&attempt.id);
        assert_eq!(calls[0].status, "failed", "{what}");
        assert_eq!(calls[0].result_kind.as_deref(), Some("untrusted"), "{what}");
        assert_eq!(
            attempt.taint,
            Taint::Tainted,
            "{what}: an error result taints"
        );
        assert!(j.entries("document.written").is_empty(), "{what}");
        assert!(
            !Reader::open(&p.db)
                .unwrap()
                .has_document_write(&attempt.id)
                .unwrap(),
            "{what}: no record"
        );
        let v = &versions_of(&p.db)[0];
        assert_eq!(v.source_call_seq, None, "{what}: from the final message");
        assert_eq!(v.taint, Taint::Tainted, "{what}");
    }
}

/// Row 9 (owner Q2, the verify): Markdown over 1 MiB: the tool turn's
/// journaled reply passes 3.9's 1 MiB entry limit, so the step fails
/// before the tool runs, in words naming the 1 MiB limit; nothing is
/// written: no record, no version, no Draft, no succeeded call.
#[tokio::test]
async fn markdown_over_1_mib_fails_the_step_naming_the_limit() {
    let p = project();
    let big = "x".repeat(1024 * 1024 + 1);
    let model = Live::new(&p.db, vec![save(&big), say(FINAL)]);

    let outcome = run(&p, &doc_plan(vec![doc_step("summarise", model)])).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let reason = outcome.reason.clone().unwrap_or_default();
    assert!(
        reason.contains("1 MiB"),
        "names the 1 MiB limit: {reason:.400}"
    );
    let j = journal(&p.db);
    let attempt = j.attempt("summarise", 1);
    assert_eq!(attempt.status, "failed");
    assert!(
        j.tool_calls_of(&attempt.id)
            .iter()
            .all(|t| t.status != "succeeded"),
        "the tool never ran"
    );
    assert!(versions_of(&p.db).is_empty());
    assert!(j.entries("document.written").is_empty());
    assert!(
        !Reader::open(&p.db)
            .unwrap()
            .has_document_write(&attempt.id)
            .unwrap()
    );
    assert!(j.items.iter().all(|i| i.kind != InboxKind::Draft));
}

/// Rows 16 and 28: an attempt that writes on every turn passes the
/// manifest's limit of 5 uses: the sixth call is refused and audited, the
/// step fails; the five records stay, naming the failed attempt; no
/// version and no Draft.
#[tokio::test]
async fn an_attempt_that_fails_after_writes_adds_no_version() {
    let p = project();
    let model = Live::new(&p.db, vec![save(M1)]);
    let step = StepPlan {
        limits: am_engine::run::Limits {
            iterations: 10,
            tool_calls: 20,
            ..Default::default()
        },
        ..doc_step("summarise", model)
    };

    let outcome = run(&p, &doc_plan(vec![step])).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let j = journal(&p.db);
    let attempt = j.attempt("summarise", 1);
    let calls = j.tool_calls_of(&attempt.id);
    let statuses: Vec<&str> = calls.iter().map(|c| c.status.as_str()).collect();
    assert_eq!(
        statuses,
        [
            "succeeded",
            "succeeded",
            "succeeded",
            "succeeded",
            "succeeded",
            "refused"
        ],
        "{calls:#?}"
    );
    let refusals = j.entries("toolgate.refused");
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert!(versions_of(&p.db).is_empty(), "a failed attempt adds none");
    assert!(j.items.iter().all(|i| i.kind != InboxKind::Draft));
    assert!(
        Reader::open(&p.db)
            .unwrap()
            .has_document_write(&attempt.id)
            .unwrap()
    );
    assert!(
        Reader::open(&p.db)
            .unwrap()
            .document_write_receipt(&attempt.id, 5)
            .unwrap()
            .is_some(),
        "the records stay"
    );
}

/// Row 17: `check` loops back to `summarise` once; attempt 1 writes M1 and
/// attempt 2 writes M2: version 1 from attempt 1's call, version 2 from
/// attempt 2's call, each with its own Draft.
#[tokio::test]
async fn a_loop_back_attempt_adds_the_next_version_from_its_own_call() {
    let p = project();
    let model = Live::new(&p.db, vec![save(M1), say("one"), save(M2), say("two")]);
    let check = texts(&[r#"{"reasons":["shorter"]}"#, r#"{"reasons":[]}"#]);
    let plan = doc_plan(vec![
        doc_step("summarise", model),
        looping("check", check, "summarise", 1),
    ]);

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let (one, two) = (j.attempt("summarise", 1), j.attempt("summarise", 2));
    let versions = versions_of(&p.db);
    assert_eq!(versions.len(), 2, "{versions:#?}");
    assert_eq!(
        (
            versions[0].step_run_id.as_str(),
            versions[0].source_call_seq
        ),
        (one.id.as_str(), Some(1))
    );
    assert_eq!(
        (
            versions[1].step_run_id.as_str(),
            versions[1].source_call_seq
        ),
        (two.id.as_str(), Some(1))
    );
    assert_eq!(text_of_version(&p.db, &versions[0]), M1);
    assert_eq!(text_of_version(&p.db, &versions[1]), M2);
    assert_eq!(
        j.items
            .iter()
            .filter(|i| i.kind == InboxKind::Draft)
            .count(),
        2
    );
}

/// Row 1 (offered): a step with no `document:`, or a seat without the
/// grant, is never offered `write_document`; with both a table and a
/// document, both tools are offered.
#[tokio::test]
async fn it_is_offered_only_with_the_grant_and_the_declaration() {
    for (what, step_of) in [
        (
            "no document declared",
            Box::new(|m: Arc<Live>| StepPlan {
                document: None,
                ..doc_step("summarise", m)
            }) as Box<dyn Fn(Arc<Live>) -> StepPlan>,
        ),
        (
            "no grant",
            Box::new(|m: Arc<Live>| StepPlan {
                grants: Default::default(),
                ..doc_step("summarise", m)
            }),
        ),
    ] {
        let p = project();
        let model = Live::new(&p.db, vec![say("# A note\n")]);
        run(&p, &doc_plan(vec![step_of(model.clone())])).await;
        assert!(
            !offered(&model.requests()[0]).contains(&TOOL.to_string()),
            "{what}: never offered"
        );
    }

    let p = project();
    let model = Live::new(&p.db, vec![say("# A note\n")]);
    let both = StepPlan {
        grants: ["table_read", "table_write", TOOL]
            .into_iter()
            .map(String::from)
            .collect(),
        table: Some(entries()),
        ..doc_step("summarise", model.clone())
    };
    run(&p, &doc_plan(vec![both])).await;
    let mut names = offered(&model.requests()[0]);
    names.sort();
    assert_eq!(names, vec!["table_write".to_string(), TOOL.to_string()]);
}

/// Review round 1, R3: a good save, then an empty one, in one attempt: the
/// second call is an untrusted error result, and the version is the first
/// save's (source call 1, text M1).
#[tokio::test]
async fn a_failed_save_after_a_good_one_keeps_the_good_one() {
    let p = project();
    let model = Live::new(&p.db, vec![save(M1), save(""), say(FINAL)]);

    let outcome = run(&p, &doc_plan(vec![doc_step("summarise", model.clone())])).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let third = &model.requests()[2];
    assert_eq!(
        engine_results(third).len(),
        1,
        "the engine's result answers call 1 only"
    );
    let errors = tool_results(third);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].1.label(), WRITE_DOC_LABEL);
    assert!(text_of(&errors[0].1).contains("empty"));
    let j = journal(&p.db);
    let attempt = j.attempt("summarise", 1);
    let calls = j.tool_calls_of(&attempt.id);
    assert_eq!(calls[0].status, "succeeded");
    assert_eq!(calls[1].status, "failed");
    let versions = versions_of(&p.db);
    assert_eq!(versions.len(), 1, "{versions:#?}");
    assert_eq!(versions[0].source_call_seq, Some(1));
    assert_eq!(text_of_version(&p.db, &versions[0]), M1);
}
