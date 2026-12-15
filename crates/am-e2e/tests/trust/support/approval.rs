//! Shared rig of epic 4 story 8's RULE-10 trust tests ("External-effect
//! calls wait for your approval"; AD-8, AD-10, AD-11, AD-15, AD-20, AD-24,
//! AD-25, AD-28). Needs `../engine/support/mod.rs` as `crate::support`.
//!
//! The API these tests pin (tester, 2026-12-15; the story plan's Shape).
//! The implementer builds exactly these names:
//!
//! ```text
//! am_domain::Decision::{ApproveOnce /* "approve_once" */, Deny /* "deny" */}
//!     Decision::allowed_for(InboxKind::Approval) == [ApproveOnce, Deny]
//! am_domain::ToolRunner::host(&self, tool: &str) -> Option<String>      // default None
//! am_testkit::ExternalTool                // external-effect, the only one; tests only
//!     NAME = "fixture_send", HOST = "effect.invalid"
//!     new() -> Arc<ExternalTool>; recording(file: PathBuf) -> Arc<ExternalTool>
//!         (appends each run's arguments, one line); parked(marker: PathBuf) -> Arc<..>
//!         (writes the marker, then parks for ever before any effect)
//!     calls(&self) -> Vec<String>          // the arguments of each run, as received
//! am_store::ToolApprovalRow { id, item_id, run_id, step_run_id, tool_call_id: String,
//!     call_seq: i64, tool: String, host: Option<String>, arguments_json: String,
//!     size_bytes: i64, first_record: Option<String>, status: String
//!     /* held | approved | denied | running | done | returned */ }   // Debug, Clone
//! am_store::Reader::tool_approval(&self, item_id) -> Result<Option<ToolApprovalRow>, _>
//! am_store::Reader::tool_approvals(&self, run_id) -> Result<Vec<ToolApprovalRow>, _>
//! am_store::Writer::approve_once(&self, by: HumanActor, item_id: &str) -> Result<(), StoreError>
//!     // the item resolved `approve_once`, the row `approved`, the step `running`;
//!     // refused (nothing written) on a resolved item, a non-Approval, Stop everything held
//! Writer::resolve_inbox_item(by, item, Decision::Deny, None)  // the Deny: row `denied`,
//!     // the call journaled failed (untrusted words), the step `running`
//! Writer::resolve_inbox_item(by, item, Decision::ApproveOnce, _) -> refused
//! am_engine::approval::ApprovalTools        // shipped(): the binary's (no runner tool)
//! am_engine::run::approval_tools_with(runner: Arc<dyn ToolRunner>) -> ApprovalTools // tests
//! am_engine::approval::run_approved(writer: &Writer, db: &Path, tools: &ApprovalTools,
//!     item_id: &str, cancel: Arc<dyn CancelSignal>) -> Result<(), StoreError>
//!     // runs the stored arguments once through ToolGate; refused unless `approved`,
//!     // while Stop everything holds, or once the run ended
//! am_server::AppStateBuilder::approval_tools(self, ApprovalTools) -> Self
//! am_api::InboxItemDetailDto { .., approval: Option<ApprovalPayloadDto> }
//! am_api::ApprovalPayloadDto { tool, host: Option<String>, arguments_json: String,
//!     size_bytes: i64, first_record: Option<String>, status: String }   // camelCase
//! POST /api/v1/inbox/{id}/resolve {"decision":"approve_once"} -> 202 ConfirmIssuedDto,
//!     then with "confirmToken" -> 200; {"decision":"deny"} -> 200
//! ```
//!
//! No network, no real model. Written before the API exists.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::sync::Arc;

use am_domain::{HumanActor, InboxKind};
use am_engine::run::{RunOutcome, RunPlan, StepPlan, run_plan_with_tools};
use am_store::{InboxItemRow, Store, ToolApprovalRow};
use am_testkit::{ExternalTool, FakeLlm, ScriptedTurn};
use tokio_util::sync::CancellationToken;

use crate::support::{owner, plan, step};

/// Arguments as a model sent them: odd spacing, a key order no serialiser
/// would choose, an escaped and a raw non-ASCII character, a nested array.
/// Approve once must run exactly these bytes.
pub const ARGS: &str = "{ \"to\" :\"someone@effect.invalid\",\"records\":[{\"n\":1,\"t\":\"caf\\u00e9 é\"},{\"n\":2}] ,\"z\":0}";

/// The first record [`ARGS`] holds: the first element of its first
/// top-level array, as its exact bytes.
pub const FIRST: &str = "{\"n\":1,\"t\":\"caf\\u00e9 é\"}";

/// What the model says after the call's result.
pub const DONE: &str = "The call is finished.";

/// The person who decides in these tests.
pub fn person() -> HumanActor {
    HumanActor::new("owner", "Owner")
}

/// A model that asks for the external tool once with `args`, then says
/// [`DONE`].
pub fn sender(args: &str) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("").tool_call(ExternalTool::NAME, args),
        ScriptedTurn::text(DONE),
    ]))
}

/// A model that asks for the external tool on every turn.
pub fn always_sending(args: &str) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("").tool_call(ExternalTool::NAME, args),
    ]))
}

/// The step `send` on `llm`, granted the external tool.
pub fn send_step(llm: Arc<FakeLlm>) -> StepPlan {
    StepPlan {
        grants: BTreeSet::from([ExternalTool::NAME.to_string()]),
        ..step("send", llm)
    }
}

/// A one-step plan of [`send_step`].
pub fn send_plan(llm: Arc<FakeLlm>) -> RunPlan {
    plan(vec![send_step(llm)])
}

/// Runs `plan` with `tool` as the test runner.
pub async fn run_with(store: &Store, plan: &RunPlan, tool: Arc<ExternalTool>) -> RunOutcome {
    run_plan_with_tools(
        store,
        owner(),
        "manual",
        plan,
        CancellationToken::new(),
        tool,
    )
    .await
    .expect("the run is journaled")
}

/// The Approval item of `run` (exactly one).
pub fn approval_item(store: &Store, run: &str) -> InboxItemRow {
    let items: Vec<_> = store
        .reader()
        .unwrap()
        .inbox_items(run)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == InboxKind::Approval)
        .collect();
    assert_eq!(items.len(), 1, "one Approval item: {items:#?}");
    items.into_iter().next().unwrap()
}

/// The approval row of `item`.
pub fn approval_of(store: &Store, item: &str) -> ToolApprovalRow {
    store
        .reader()
        .unwrap()
        .tool_approval(item)
        .unwrap()
        .expect("the approval row")
}

/// A run held at its external call: the run's id and its Approval item.
pub async fn held(store: &Store, args: &str, tool: Arc<ExternalTool>) -> (String, InboxItemRow) {
    let plan = send_plan(sender(args));
    let outcome = run_with(store, &plan, tool).await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let item = approval_item(store, &outcome.run_id);
    (outcome.run_id, item)
}

/// The status of the run's first attempt of step `send`.
pub fn send_status(store: &Store, run: &str) -> String {
    store
        .reader()
        .unwrap()
        .steps(run)
        .unwrap()
        .into_iter()
        .find(|s| s.step_key == "send")
        .expect("the attempt")
        .status
}

/// Every tool call journaled for `run`.
pub fn tool_calls(store: &Store, run: &str) -> Vec<am_store::ToolCallRow> {
    let reader = store.reader().unwrap();
    let mut out = Vec::new();
    for s in reader.steps(run).unwrap() {
        out.extend(reader.tool_calls(&s.id).unwrap());
    }
    out
}
