//! Trust test (AD-11, AD-29, AD-46 as amended 2026-12-01, owner Q3 as
//! changed: "write_document is granted through the capability system
//! (AD-46), not through tools:, so there is still only one permission
//! path"; epic 3 story 20, plan matrix rows 12, 30 and 31): a capability
//! that is off means its tool is absent and refused.
//!
//! - A seat that names `write_document` in `tools:` with Write documents
//!   off fails `agentic validate` with an error naming the
//!   `write_documents` capability as off, and the fix names
//!   `write_documents: { on: true }`.
//! - `agentic run` on a project whose seat has Write documents off (the
//!   default): its document step is never offered `write_document`, and a
//!   call made anyway is refused by ToolGate ("not granted"), journaled
//!   `refused`, audited `toolgate.refused`, and writes nothing; the same
//!   from a tainted step, audited with taint 1.
//! - With the capability switched on (and `tools:` not naming it), the
//!   same step is offered it and its call becomes the document's version.
//!
//! On stream copies of `fixtures/projects/rows-documents` edited in the
//! test (workflow `record`: `collect`, `plain`, then `summarise`, which
//! declares the document). FakeLlm only. Written before the capability
//! exists.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

use std::path::Path;
use std::sync::Arc;

use am_config::Severity;
use am_domain::{InboxKind, LlmProvider};
use am_engine::run::{StepPlan, run_plan};
use am_store::Reader;
use am_testkit::{FakeLlm, ScriptedTurn};
use serde_json::json;
use support::*;
use tokio_util::sync::CancellationToken;

const TOOL: &str = "write_document";
const SAVED: &str = "# Saved\n\nby the tool\n";
const SWITCH_OFF: &str = "capabilities:\n  tables:\n    on: true\n";

fn edit(root: &Path, rel: &str, from: &str, to: &str) {
    let path = root.join(rel);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{rel} has no `{from}`");
    std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

fn save_args() -> String {
    json!({ "document": DOCUMENT, "markdown": SAVED }).to_string()
}

/// The `record` run's model: `collect` and `plain` answer, then
/// `summarise` calls `write_document`, then finishes.
fn record_model() -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("nothing to record"),
        ScriptedTurn::text("Nothing was recorded."),
        ScriptedTurn::text("saving").tool_call(TOOL, &save_args()),
        ScriptedTurn::text("Saved it."),
    ]))
}

/// Row 30: naming `write_document` in `tools:` with the capability off is
/// a validate error on that line, naming the capability as off and the
/// switch as the fix; the project gives no snapshot, so no seat holds the
/// grant. With the capability on, the listing is accepted.
#[test]
fn tools_alone_grants_nothing_and_validate_says_so() {
    let cli = cli();
    let root = cli.copy_of("rows-documents");
    edit(
        &root,
        "seats/writer.md",
        SWITCH_OFF,
        &format!("{SWITCH_OFF}tools:\n  - {TOOL}\n"),
    );

    let loaded = am_config::load(&root).expect("the project folder exists");

    let errors: Vec<_> = loaded
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    let found = errors
        .iter()
        .find(|f| f.file == "seats/writer.md" && f.message.contains(TOOL))
        .unwrap_or_else(|| panic!("an error on the seat: {:#?}", loaded.findings));
    assert!(
        found
            .message
            .contains("needs the write_documents capability, which is off"),
        "{}",
        found.message
    );
    assert!(
        found.fix.contains("write_documents: { on: true }"),
        "{}",
        found.fix
    );
    assert!(loaded.snapshot.is_none(), "no snapshot, so no grant");

    edit(
        &root,
        "seats/writer.md",
        SWITCH_OFF,
        "capabilities:\n  tables:\n    on: true\n  write_documents:\n    on: true\n",
    );
    let loaded = am_config::load(&root).unwrap();
    let snap = loaded
        .snapshot
        .unwrap_or_else(|| panic!("{:#?}", loaded.findings));
    assert!(snap.seats()["writer"].grants.contains(TOOL));
}

/// Row 12 on the shipped path: Write documents off (the default; `tools:`
/// does not name it): `summarise` is never offered `write_document`; its
/// call is refused "not granted", journaled `refused`, audited
/// `toolgate.refused` (`tool:write_document run:<id> step:summarise`, taint
/// 0); no version and no Draft; the run fails.
#[tokio::test]
async fn capability_off_means_absent_and_refused_on_agentic_run() {
    let cli = cli();
    let root = cli.copy_of("rows-documents");
    let llm = record_model();

    let ran = cli
        .run(&root, "record", local(llm.clone() as Arc<dyn LlmProvider>))
        .await;

    let (run_id, status) = ran.run_line();
    assert_eq!(status, "failed", "{}", ran.all());
    let requests = llm.requests();
    assert!(
        !offered(&requests[2]).contains(&TOOL.to_string()),
        "never offered: {:?}",
        requests[2].tools
    );
    let db = cli.db(&root);
    let j = journal(&db);
    let summarise = j.attempt("summarise", 1);
    assert_eq!(summarise.status, "failed");
    let calls = j.tool_calls_of(&summarise.id);
    assert_eq!(
        calls
            .iter()
            .map(|c| (c.tool.as_str(), c.status.as_str()))
            .collect::<Vec<_>>(),
        vec![(TOOL, "refused")]
    );
    let refusals = j.entries("toolgate.refused");
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert_eq!(
        refusals[0]["target"],
        format!("tool:{TOOL} run:{run_id} step:summarise")
    );
    assert!(
        refusals[0]["outcome"]
            .as_str()
            .unwrap_or_default()
            .contains("not granted"),
        "{}",
        refusals[0]
    );
    assert!(
        audited_clean(&refusals[0]["args"]["taint"]),
        "{}",
        refusals[0]
    );
    assert!(
        Reader::open(&db)
            .unwrap()
            .document_versions(DOCUMENT)
            .unwrap()
            .is_empty(),
        "nothing written"
    );
    assert!(j.items.iter().all(|i| i.kind != InboxKind::Draft));
}

/// Row 12, tainted: a step whose seat lacks the grant, tainted by an
/// untrusted plan input, calling `write_document`, is refused and audited
/// with taint 1; nothing is written.
#[tokio::test]
async fn capability_off_refuses_a_tainted_call_too() {
    let p = project();
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("saving").tool_call(TOOL, &save_args()),
        ScriptedTurn::text("Saved it."),
    ]));
    let s = poisoned(StepPlan {
        grants: Default::default(),
        ..documenting(step("summarise", llm.clone()), DOCUMENT)
    });

    let outcome = run_plan(
        &p.store,
        owner(),
        "manual",
        &plan(vec![s]),
        CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert!(!offered(&llm.requests()[0]).contains(&TOOL.to_string()));
    let reason = outcome.reason.clone().unwrap_or_default();
    assert!(reason.contains("not granted"), "{reason}");
    let j = journal(&p.db);
    let refusals = j.entries("toolgate.refused");
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert!(
        audited_tainted(&refusals[0]["args"]["taint"]),
        "{}",
        refusals[0]
    );
    assert!(
        Reader::open(&p.db)
            .unwrap()
            .document_versions(DOCUMENT)
            .unwrap()
            .is_empty()
    );
}

/// Row 31: Write documents on, `tools:` not naming it: `summarise` is
/// offered `write_document`, its call succeeds, and the document's one
/// version is the call's Markdown (its bytes), while the step's output is
/// its final message.
#[tokio::test]
async fn capability_on_offers_it_whether_tools_names_it_or_not() {
    let cli = cli();
    let root = cli.copy_of("rows-documents");
    edit(
        &root,
        "seats/writer.md",
        SWITCH_OFF,
        "capabilities:\n  tables:\n    on: true\n  write_documents:\n    on: true\n",
    );
    let llm = record_model();

    let ran = cli
        .run(&root, "record", local(llm.clone() as Arc<dyn LlmProvider>))
        .await;

    let (_, status) = ran.run_line();
    assert_eq!(status, "succeeded", "{}", ran.all());
    assert!(offered(&llm.requests()[2]).contains(&TOOL.to_string()));
    let db = cli.db(&root);
    let j = journal(&db);
    let summarise = j.attempt("summarise", 1);
    assert_eq!(summarise.output.as_deref(), Some("Saved it."));
    assert_eq!(
        j.tool_calls_of(&summarise.id)
            .iter()
            .map(|c| (c.tool.as_str(), c.status.as_str()))
            .collect::<Vec<_>>(),
        vec![(TOOL, "succeeded")]
    );
    let versions = Reader::open(&db)
        .unwrap()
        .document_versions(DOCUMENT)
        .unwrap();
    assert_eq!(versions.len(), 1, "{versions:#?}");
    assert_eq!(versions[0].bytes, SAVED.len() as i64, "the call's Markdown");
}
