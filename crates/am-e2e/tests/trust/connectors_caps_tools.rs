//! Story 12.2 trust test (AD-11; DR-546): how often one step may call a
//! tool. The seat's `tool_limits` win over the project's
//! `max_uses_per_step` in `tools.yaml`, which wins over the built-in
//! default; the call past the limit is refused by ToolGate and audited.
//!
//! `agentic run` on copies of `fixtures/projects/rows-documents`, with
//! `write_document` (5 uses by default). FakeLlm only. Written before either
//! limit reaches a run.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

use std::path::Path;
use std::sync::Arc;

use am_domain::LlmProvider;
use am_testkit::{FakeLlm, ScriptedTurn};
use serde_json::json;
use support::*;

const TOOL: &str = "write_document";
const SWITCH_OFF: &str = "capabilities:\n  tables:\n    on: true\n";

/// The project with Write documents on, the seat's own limit and the
/// project's.
fn limited(cli: &Cli, seat: Option<u32>, project: Option<u32>) -> std::path::PathBuf {
    let root = cli.copy_of("rows-documents");
    let file = root.join("seats/writer.md");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(SWITCH_OFF));
    let mut on = format!("{SWITCH_OFF}  write_documents:\n    on: true\n");
    let entry = |n: u32| format!("  - id: {TOOL}\n    max_uses_per_step: {n}\n");
    if let Some(n) = seat {
        on.push_str(&format!("tool_limits:\n{}", entry(n)));
    }
    std::fs::write(&file, text.replacen(SWITCH_OFF, &on, 1)).unwrap();
    if let Some(n) = project {
        let tools = format!("schema_version: 2\nbuiltin:\n{}", entry(n));
        std::fs::write(root.join("tools.yaml"), tools).unwrap();
    }
    root
}

/// `summarise` saves the document `saves` times, then finishes.
async fn statuses(cli: &Cli, root: &Path, saves: u32) -> (Vec<String>, Vec<serde_json::Value>) {
    let mut turns = vec![
        ScriptedTurn::text("nothing to record"),
        ScriptedTurn::text("Nothing was recorded."),
    ];
    for n in 1..=saves {
        let args = json!({"document": DOCUMENT, "markdown": format!("# Saved {n}\n")});
        turns.push(ScriptedTurn::text("saving").tool_call(TOOL, &args.to_string()));
    }
    turns.push(ScriptedTurn::text("Saved it."));
    let llm = Arc::new(FakeLlm::new(turns));
    let ran = cli
        .run(root, "record", local(llm as Arc<dyn LlmProvider>))
        .await;
    assert!(ran.out.contains("run "), "the run starts: {}", ran.all());
    let j = journal(&cli.db(root));
    let step = j.attempt("summarise", 1);
    let calls = j.tool_calls_of(&step.id);
    (
        calls.iter().map(|c| c.status.clone()).collect(),
        j.entries("toolgate.refused"),
    )
}

#[track_caller]
fn refused_at(limit: u32, got: &(Vec<String>, Vec<serde_json::Value>)) {
    let (calls, refusals) = got;
    let limit = limit as usize;
    assert_eq!(calls.len(), limit + 1, "{calls:?}");
    assert_eq!(calls[limit], "refused", "{calls:?}");
    assert!(calls[..limit].iter().all(|s| s != "refused"), "{calls:?}");
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    let outcome = refusals[0]["outcome"].as_str().unwrap_or_default();
    assert!(
        outcome.contains(&format!("its limit of {limit} uses per step")),
        "{outcome}"
    );
}

#[tokio::test]
async fn the_call_past_the_seats_limit_is_refused_and_audited() {
    let cli = cli();
    let root = limited(&cli, Some(3), None);
    refused_at(3, &statuses(&cli, &root, 4).await);
}

#[tokio::test]
async fn the_projects_tool_limit_reaches_the_gate() {
    let cli = cli();
    let root = limited(&cli, None, Some(1));
    refused_at(1, &statuses(&cli, &root, 2).await);
}

#[tokio::test]
async fn the_seats_limit_wins_over_the_projects() {
    let cli = cli();
    let root = limited(&cli, Some(2), Some(1));
    refused_at(2, &statuses(&cli, &root, 3).await);
}
