//! Trust test, RULE-10 (epic 4 story 8; AD-8, AD-10, AD-11, AD-15, AD-20,
//! AD-25, AD-28): an external-effect tool call never runs before a person's
//! Approve once.
//!
//! - ToolGate reads the class from the tool's manifest: the call of an
//!   external-effect tool becomes one Approval item whose payload is the
//!   tool, its host, the exact arguments (byte for byte), their size and
//!   the first record; the step waits (`waiting_human`) and nothing ran.
//!   The audit holds the arguments' hash and size, never the arguments.
//! - A tainted step's call is held the same way, its item tainted.
//! - Approve once (the person's typed store command) then runs exactly the
//!   stored bytes once through ToolGate; the run goes on with `agentic
//!   resume` and the model gets the result.
//! - Deny: the call is never run; the model gets a tool error and the step
//!   goes on.
//! - Neither `resolve_inbox_item` with Approve once (it needs the app's
//!   confirmation) nor an Approve or Dismiss decides an Approval; no engine
//!   actor runs a held call.
//! - Stop everything holds: Approve once and the run of an approved call
//!   are refused while it is set.
//! - An attempt asks one approval: a second external-effect call in it
//!   fails the step with a Failure item, nothing run.
//!
//! Engine level, FakeLlm only. Written before the code exists.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/approval.rs"]
mod approval;

use std::sync::Arc;

use am_domain::{CancelSignal, Decision, InboxKind, Taint};
use am_engine::approval::run_approved;
use am_engine::run::approval_tools_with;
use am_store::WriteCommand;
use am_testkit::{ExternalTool, FakeLlm, ScriptedTurn};
use approval::*;
use support::{audit, owner, poisoned, project};
use tokio_util::sync::CancellationToken;

struct Never;

impl CancelSignal for Never {
    fn is_cancelled(&self) -> bool {
        false
    }
    fn cancelled(&self) -> am_domain::BoxFuture<()> {
        Box::pin(std::future::pending())
    }
}

fn never() -> Arc<dyn CancelSignal> {
    Arc::new(Never)
}

/// Resumes the run on a model that says [`DONE`], with `tool`.
async fn resume_done(p: &support::Project, run: &str, tool: Arc<ExternalTool>) -> String {
    let plan = send_plan(Arc::new(FakeLlm::new(vec![ScriptedTurn::text(DONE)])));
    am_engine::resume::resume_run_probed(
        &p.store,
        run,
        &plan,
        CancellationToken::new(),
        owner(),
        Some(tool),
        Arc::new(|_| {}),
    )
    .await
    .expect("the resume is journaled")
    .outcome
    .status
}

#[test]
fn no_built_in_tool_is_external_effect_and_propose_change_is_local_write() {
    use am_domain::tool_manifest::{ActionClass, builtin_tools};
    let tools = builtin_tools();
    let external: Vec<_> = tools
        .iter()
        .filter(|m| m.class == ActionClass::ExternalEffect)
        .map(|m| m.id.clone())
        .collect();
    assert!(
        external.is_empty(),
        "v1 registers no external-effect tool: {external:?}"
    );
    let propose = tools
        .iter()
        .find(|m| m.id == "propose_change")
        .expect("propose_change is registered");
    assert_eq!(propose.class, ActionClass::LocalWrite);
}

#[test]
fn an_approval_takes_approve_once_or_deny_only() {
    assert_eq!(
        Decision::allowed_for(InboxKind::Approval),
        &[Decision::ApproveOnce, Decision::Deny]
    );
    assert_eq!(Decision::ApproveOnce.as_str(), "approve_once");
    assert_eq!(Decision::Deny.as_str(), "deny");
}

#[tokio::test]
async fn an_external_effect_call_waits_with_its_exact_payload_and_nothing_runs() {
    let p = project();
    let tool = ExternalTool::new();
    let (run, item) = held(&p.store, ARGS, tool.clone()).await;

    assert!(tool.calls().is_empty(), "nothing ran before Approve once");
    assert_eq!(send_status(&p.store, &run), "waiting_human");
    assert_eq!(item.status, "open");
    assert!(item.title.contains(ExternalTool::NAME), "{item:?}");
    let a = approval_of(&p.store, &item.id);
    assert_eq!(a.tool, ExternalTool::NAME);
    assert_eq!(a.host.as_deref(), Some(ExternalTool::HOST));
    assert_eq!(a.arguments_json, ARGS, "byte for byte");
    assert_eq!(a.size_bytes, ARGS.len() as i64);
    assert_eq!(a.first_record.as_deref(), Some(FIRST));
    assert_eq!(a.status, "held");
    assert_eq!(a.run_id, run);
    // No call ran or finished.
    assert!(
        tool_calls(&p.store, &run)
            .iter()
            .all(|c| c.tool != ExternalTool::NAME || c.status != "succeeded"),
        "{:#?}",
        tool_calls(&p.store, &run)
    );
    // Audit: the hold with ids, size and hash; never the arguments.
    let entries = audit(&p.store.reader().unwrap());
    let held: Vec<_> = entries
        .iter()
        .filter(|e| e["action"] == "approval.held")
        .collect();
    assert_eq!(held.len(), 1, "{entries:#?}");
    assert_eq!(held[0]["actor"]["kind"], "system");
    let log = serde_json::to_string(&entries).unwrap();
    assert!(!log.contains("someone@effect.invalid"), "{log}");
}

#[tokio::test]
async fn a_tainted_steps_call_is_held_and_its_item_tainted() {
    let p = project();
    let tool = ExternalTool::new();
    let plan = support::plan(vec![poisoned(send_step(sender(ARGS)))]);
    let outcome = run_with(&p.store, &plan, tool.clone()).await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let item = approval_item(&p.store, &outcome.run_id);
    assert_eq!(item.taint, Taint::Tainted);
    assert!(tool.calls().is_empty());
    assert_eq!(approval_of(&p.store, &item.id).arguments_json, ARGS);
}

#[tokio::test]
async fn approve_once_runs_the_stored_bytes_once_and_the_run_goes_on() {
    let p = project();
    let tool = ExternalTool::new();
    let (run, item) = held(&p.store, ARGS, tool.clone()).await;

    p.store
        .writer()
        .approve_once(person(), &item.id)
        .expect("Approve once");
    let it = p
        .store
        .reader()
        .unwrap()
        .inbox_item(&item.id)
        .unwrap()
        .unwrap();
    assert_eq!(it.decision, Some(Decision::ApproveOnce));
    assert!(
        it.resolved_by
            .as_deref()
            .is_some_and(|a| a.contains("\"kind\":\"human\""))
    );
    assert_eq!(approval_of(&p.store, &item.id).status, "approved");
    assert!(tool.calls().is_empty(), "the store command runs nothing");

    run_approved(
        &p.store.writer(),
        &p.db,
        &approval_tools_with(tool.clone()),
        &item.id,
        never(),
    )
    .await
    .expect("the approved call runs");
    assert_eq!(tool.calls(), vec![ARGS.to_string()], "byte-identical, once");
    assert_eq!(approval_of(&p.store, &item.id).status, "done");
    let calls: Vec<_> = tool_calls(&p.store, &run)
        .into_iter()
        .filter(|c| c.tool == ExternalTool::NAME)
        .collect();
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0].status, "succeeded");
    assert_eq!(calls[0].result_kind.as_deref(), Some("untrusted"));

    // A second run of the same approval is refused: nothing runs twice.
    let again = run_approved(
        &p.store.writer(),
        &p.db,
        &approval_tools_with(tool.clone()),
        &item.id,
        never(),
    )
    .await;
    assert!(again.is_err(), "run once only");
    assert_eq!(tool.calls().len(), 1);

    assert_eq!(resume_done(&p, &run, tool.clone()).await, "succeeded");
    assert_eq!(tool.calls().len(), 1, "the resume never replays it");
}

#[tokio::test]
async fn deny_never_runs_the_call_and_the_model_gets_a_tool_error() {
    let p = project();
    let tool = ExternalTool::new();
    let (run, item) = held(&p.store, ARGS, tool.clone()).await;

    p.store
        .writer()
        .resolve_inbox_item(person(), &item.id, Decision::Deny, None)
        .expect("Deny");
    assert_eq!(approval_of(&p.store, &item.id).status, "denied");
    assert_eq!(send_status(&p.store, &run), "running");
    let calls: Vec<_> = tool_calls(&p.store, &run)
        .into_iter()
        .filter(|c| c.tool == ExternalTool::NAME)
        .collect();
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0].status, "failed");
    assert!(
        calls[0]
            .result_text
            .as_deref()
            .is_some_and(|t| t.contains("denied")),
        "{calls:#?}"
    );
    // A denied call is never run.
    assert!(
        run_approved(
            &p.store.writer(),
            &p.db,
            &approval_tools_with(tool.clone()),
            &item.id,
            never(),
        )
        .await
        .is_err()
    );
    assert_eq!(resume_done(&p, &run, tool.clone()).await, "succeeded");
    assert!(tool.calls().is_empty(), "never run");
}

#[tokio::test]
async fn no_other_decision_or_actor_resolves_an_approval() {
    let p = project();
    let tool = ExternalTool::new();
    let (run, item) = held(&p.store, ARGS, tool.clone()).await;
    let w = p.store.writer();
    for d in [
        Decision::ApproveOnce,
        Decision::Approve,
        Decision::Dismiss,
        Decision::Reject,
        Decision::Return,
    ] {
        assert!(
            w.resolve_inbox_item(person(), &item.id, d, None).is_err(),
            "{d:?} is refused"
        );
    }
    // No write command resolves it (`approve_once` takes a `HumanActor` by
    // type, a compile-fail doctest in am-store); a held call is never run without the approval.
    assert!(
        run_approved(
            &w,
            &p.db,
            &approval_tools_with(tool.clone()),
            &item.id,
            never()
        )
        .await
        .is_err()
    );
    assert_eq!(approval_of(&p.store, &item.id).status, "held");
    assert_eq!(send_status(&p.store, &run), "waiting_human");
    assert!(tool.calls().is_empty());
}

#[tokio::test]
async fn stop_everything_holds_an_approval_and_an_approved_call() {
    let p = project();
    let tool = ExternalTool::new();
    let (_run, item) = held(&p.store, ARGS, tool.clone()).await;
    // A second workflow's run (one active run per workflow).
    let mut second = send_plan(sender(ARGS));
    second.workflow = "wf-second".into();
    let outcome = run_with(&p.store, &second, tool.clone()).await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let item2 = approval_item(&p.store, &outcome.run_id);
    let w = p.store.writer();
    w.approve_once(person(), &item2.id).unwrap();

    w.exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
        .unwrap();
    assert!(w.approve_once(person(), &item.id).is_err());
    assert_eq!(approval_of(&p.store, &item.id).status, "held");
    assert!(
        run_approved(
            &w,
            &p.db,
            &approval_tools_with(tool.clone()),
            &item2.id,
            never()
        )
        .await
        .is_err()
    );
    assert_eq!(approval_of(&p.store, &item2.id).status, "approved");
    assert!(tool.calls().is_empty());
}

#[tokio::test]
async fn a_second_external_call_in_one_attempt_fails_the_step() {
    let p = project();
    let tool = ExternalTool::new();
    let plan = send_plan(always_sending(ARGS));
    let outcome = run_with(&p.store, &plan, tool.clone()).await;
    assert_eq!(outcome.status, "waiting_human");
    let item = approval_item(&p.store, &outcome.run_id);
    let w = p.store.writer();
    w.approve_once(person(), &item.id).unwrap();
    run_approved(
        &w,
        &p.db,
        &approval_tools_with(tool.clone()),
        &item.id,
        never(),
    )
    .await
    .unwrap();

    let again = send_plan(always_sending(ARGS));
    let status = am_engine::resume::resume_run_probed(
        &p.store,
        &outcome.run_id,
        &again,
        CancellationToken::new(),
        owner(),
        Some(tool.clone()),
        Arc::new(|_| {}),
    )
    .await
    .expect("journaled")
    .outcome
    .status;
    assert_eq!(status, "failed");
    assert_eq!(tool.calls().len(), 1, "the second call never ran");
    let items = p
        .store
        .reader()
        .unwrap()
        .inbox_items(&outcome.run_id)
        .unwrap();
    assert!(
        items.iter().any(|i| i.kind == InboxKind::Failure),
        "{items:#?}"
    );
}
