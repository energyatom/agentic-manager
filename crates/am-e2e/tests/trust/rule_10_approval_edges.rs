//! Trust test, RULE-10 (epic 4 story 8, review round 1; AD-8, AD-10,
//! AD-11, AD-20): the edges of an approved external-effect call.
//!
//! - H1: the person's wait (the Approval item, from its hold to its
//!   decision) is not counted against the attempt's wall clock: a call
//!   approved or denied long after the step's cap still goes on, on resume.
//! - M1: a stop of the run returns an approved or running call to the
//!   Inbox in the same transaction (the call failed with the returned words,
//!   the approval `returned`, one Failure item that says it may or may not
//!   have taken effect); Stop everything while the tool runs returns it the
//!   same way.
//! - M2: the approving gate runs the call only to the host that was shown.
//! - L2: a call that succeeded but whose result cannot be journaled is
//!   recorded succeeded with the engine's words, never failed.
//! - L3: an external-effect call whose tool names no host is never held:
//!   the model gets a tool error and the step goes on.
//!
//! Engine level, FakeLlm only; the writer's clock is moved for H1. Written
//! before the code (review round 1).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/approval.rs"]
mod approval;

use std::sync::Arc;
use std::time::Duration;

use am_domain::{CancelSignal, Decision, InboxKind};
use am_engine::approval::run_approved;
use am_engine::run::approval_tools_with;
use am_store::{StopBy, WriteCommand};
use am_testkit::{ExternalTool, FakeLlm, ScriptedTurn};
use approval::*;
use support::{owner, project};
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

/// A cancel signal a test fires.
struct Token(CancellationToken);

impl CancelSignal for Token {
    fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }
    fn cancelled(&self) -> am_domain::BoxFuture<()> {
        let t = self.0.clone();
        Box::pin(async move { t.cancelled().await })
    }
}

fn engine() -> am_domain::Actor {
    am_domain::Actor::System {
        component: "engine".into(),
    }
}

/// Resumes the run on a model that says [`DONE`], with `tool`.
async fn resume_done(
    p: &support::Project,
    run: &str,
    tool: Arc<ExternalTool>,
) -> am_engine::run::RunOutcome {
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
}

/// The writer's clock, `minutes` ahead of the wall clock from now on.
fn writer_clock_ahead(minutes: i64) {
    am_store::testing::set_writer_clock(Some(Box::new(move || {
        jiff::Timestamp::now() + jiff::SignedDuration::from_mins(minutes)
    })));
}

/// The one Failure item of `run`.
fn failure_of(p: &support::Project, run: &str) -> am_store::InboxItemRow {
    let items: Vec<_> = p
        .store
        .reader()
        .unwrap()
        .inbox_items(run)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(items.len(), 1, "one Failure item: {items:#?}");
    items.into_iter().next().unwrap()
}

/// The call came back: the approval `returned`, one Failure item naming
/// the tool, the host and the Approval item and saying `said`, and the
/// call journaled failed with a result containing `result`.
fn returned_as(p: &support::Project, run: &str, item: &str, said: &str, result: &str) {
    assert_eq!(approval_of(&p.store, item).status, "returned");
    let failure = failure_of(p, run);
    let words = format!("{} {}", failure.title, failure.body.words());
    for needle in [ExternalTool::NAME, ExternalTool::HOST, item, said] {
        assert!(words.contains(needle), "names {needle:?}: {words}");
    }
    let call = tool_calls(&p.store, run)
        .into_iter()
        .find(|c| c.tool == ExternalTool::NAME)
        .expect("the call is journaled");
    assert_eq!(call.status, "failed");
    let text = call.result_text.unwrap_or_default();
    assert!(text.contains(result), "{result:?} in {text}");
}

/// A begun call came back: it may or may not have taken effect.
fn assert_returned(p: &support::Project, run: &str, item: &str) {
    returned_as(
        p,
        run,
        item,
        "may or may not have taken effect",
        am_store::RETURNED,
    );
}

/// Review round 2: a call returned before it began did not run, and says so.
fn assert_returned_unrun(p: &support::Project, run: &str, item: &str) {
    returned_as(p, run, item, "did not run", am_store::RETURNED_UNRUN);
    let failure = failure_of(p, run);
    assert!(
        !failure.body.words().contains("may or may not"),
        "{}",
        failure.body.words()
    );
}

// ------------------------------------------------------------------ H1

#[tokio::test]
async fn an_approve_once_decided_past_the_wall_clock_still_goes_on() {
    let p = project();
    let tool = ExternalTool::new();
    let (run, item) = held(&p.store, ARGS, tool.clone()).await;
    // The person decides 20 minutes later: twice the step's 10 minutes.
    writer_clock_ahead(20);
    p.store.writer().approve_once(person(), &item.id).unwrap();
    run_approved(
        &p.store.writer(),
        &p.db,
        &approval_tools_with(tool.clone()),
        &item.id,
        never(),
    )
    .await
    .unwrap();
    let outcome = resume_done(&p, &run, tool.clone()).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(tool.calls().len(), 1);
}

#[tokio::test]
async fn a_deny_decided_past_the_wall_clock_still_goes_on() {
    let p = project();
    let tool = ExternalTool::new();
    let (run, item) = held(&p.store, ARGS, tool.clone()).await;
    writer_clock_ahead(20);
    p.store
        .writer()
        .resolve_inbox_item(person(), &item.id, Decision::Deny, None)
        .unwrap();
    let outcome = resume_done(&p, &run, tool.clone()).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert!(tool.calls().is_empty());
}

// ------------------------------------------------------------------ M1

fn stop(p: &support::Project, run: &str) {
    p.store
        .writer()
        .exec(
            owner(),
            WriteCommand::StopRun {
                run_id: run.to_string(),
                calls: vec![],
                by: StopBy::Direct,
                nonce: None,
            },
        )
        .expect("the stop");
}

#[tokio::test]
async fn a_stop_returns_an_approved_call_to_the_inbox() {
    let p = project();
    let tool = ExternalTool::new();
    let (run, item) = held(&p.store, ARGS, tool.clone()).await;
    p.store.writer().approve_once(person(), &item.id).unwrap();
    stop(&p, &run);
    assert_returned_unrun(&p, &run, &item.id);
    let r = p.store.reader().unwrap().run(&run).unwrap().unwrap();
    assert_eq!(r.status, "cancelled");
    // Nothing runs it after the stop.
    let ran = run_approved(
        &p.store.writer(),
        &p.db,
        &approval_tools_with(tool.clone()),
        &item.id,
        never(),
    )
    .await;
    assert!(ran.is_err());
    assert!(tool.calls().is_empty());
}

#[tokio::test]
async fn a_stop_returns_a_running_call_and_a_late_finish_is_refused() {
    let p = project();
    let tool = ExternalTool::new();
    let (run, item) = held(&p.store, ARGS, tool.clone()).await;
    p.store.writer().approve_once(person(), &item.id).unwrap();
    p.store
        .writer()
        .exec(
            engine(),
            WriteCommand::BeginApprovedCall {
                item_id: item.id.clone(),
            },
        )
        .unwrap();
    stop(&p, &run);
    assert_returned(&p, &run, &item.id);
    let late = p.store.writer().exec(
        engine(),
        WriteCommand::FinishApprovedCall {
            item_id: item.id.clone(),
            status: "succeeded".into(),
            result: None,
        },
    );
    assert!(late.is_err(), "a returned call is not finished again");
    assert_returned(&p, &run, &item.id);
}

#[tokio::test]
async fn stop_everything_while_the_tool_runs_returns_the_call() {
    let p = project();
    let tool = ExternalTool::until_cancelled();
    let (run, item) = held(&p.store, ARGS, ExternalTool::new()).await;
    p.store.writer().approve_once(person(), &item.id).unwrap();
    let token = CancellationToken::new();
    let task = {
        let (writer, db, tool, id, token) = (
            p.store.writer(),
            p.db.clone(),
            tool.clone(),
            item.id.clone(),
            token.clone(),
        );
        tokio::spawn(async move {
            run_approved(
                &writer,
                &db,
                &approval_tools_with(tool),
                &id,
                Arc::new(Token(token)),
            )
            .await
        })
    };
    for _ in 0..500 {
        if !tool.calls().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(tool.calls().len(), 1, "the effect happened");
    p.store
        .writer()
        .exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
        .unwrap();
    token.cancel();
    let _ = task.await.unwrap();
    // Review round 2: the tool's own words are kept as the call's result.
    returned_as(
        &p,
        &run,
        &item.id,
        "may or may not have taken effect",
        "the fixture send was cancelled",
    );
    let r = p.store.reader().unwrap().run(&run).unwrap().unwrap();
    assert_eq!(r.status, "failed");
}

// ------------------------------------------------------------------ M2

#[tokio::test]
async fn the_approving_gate_never_runs_the_call_to_another_host() {
    let p = project();
    let (_run, item) = held(&p.store, ARGS, ExternalTool::new()).await;
    p.store.writer().approve_once(person(), &item.id).unwrap();
    let elsewhere = ExternalTool::with_host(Some("elsewhere.invalid"));
    let ran = run_approved(
        &p.store.writer(),
        &p.db,
        &approval_tools_with(elsewhere.clone()),
        &item.id,
        never(),
    )
    .await;
    let words = ran.expect_err("refused").to_string();
    assert!(words.contains("elsewhere.invalid"), "{words}");
    assert!(elsewhere.calls().is_empty());
    assert_eq!(approval_of(&p.store, &item.id).status, "approved");
}

// ------------------------------------------------------------------ L2

#[tokio::test]
async fn a_result_too_big_to_journal_is_recorded_succeeded() {
    let p = project();
    let big = "x".repeat(1_048_577);
    let tool = ExternalTool::returning(big);
    let (run, item) = held(&p.store, ARGS, ExternalTool::new()).await;
    p.store.writer().approve_once(person(), &item.id).unwrap();
    run_approved(
        &p.store.writer(),
        &p.db,
        &approval_tools_with(tool.clone()),
        &item.id,
        never(),
    )
    .await
    .unwrap();
    assert_eq!(tool.calls().len(), 1);
    assert_eq!(approval_of(&p.store, &item.id).status, "done");
    let call = tool_calls(&p.store, &run)
        .into_iter()
        .find(|c| c.tool == ExternalTool::NAME)
        .unwrap();
    assert_eq!(call.status, "succeeded", "a real effect is never failed");
    let words = call.result_text.expect("the engine's words");
    assert!(words.len() < 1000 && words.contains("succeeded"), "{words}");
}

// ------------------------------------------------------------------ L3

#[tokio::test]
async fn a_call_whose_tool_names_no_host_is_a_tool_error_not_an_approval() {
    let p = project();
    let tool = ExternalTool::with_host(None);
    let outcome = run_with(&p.store, &send_plan(sender(ARGS)), tool.clone()).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let items = p
        .store
        .reader()
        .unwrap()
        .inbox_items(&outcome.run_id)
        .unwrap();
    assert!(
        items.iter().all(|i| i.kind != InboxKind::Approval),
        "{items:#?}"
    );
    assert!(
        p.store
            .reader()
            .unwrap()
            .tool_approvals(&outcome.run_id)
            .unwrap()
            .is_empty()
    );
    let call = tool_calls(&p.store, &outcome.run_id)
        .into_iter()
        .find(|c| c.tool == ExternalTool::NAME)
        .expect("journaled");
    assert_eq!(call.status, "failed");
    assert!(
        call.result_text
            .as_deref()
            .is_some_and(|t| t.contains("names no host")),
        "{call:#?}"
    );
    assert!(tool.calls().is_empty());
}

// ------------------------------------------------------------- round 2

/// Review round 2: a runner that declares its tool twice.
struct Twice(Arc<ExternalTool>);

impl am_domain::ToolRunner for Twice {
    fn manifests(&self) -> Vec<am_domain::tool_manifest::ToolManifest> {
        let mut m = self.0.manifests();
        m.extend(self.0.manifests());
        m
    }
    fn host(&self, tool: &str) -> Option<String> {
        self.0.host(tool)
    }
    fn run(
        &self,
        call: am_domain::ToolCall,
        cancel: Arc<dyn CancelSignal>,
    ) -> am_domain::BoxFuture<Result<am_domain::UntrustedData, String>> {
        self.0.run(call, cancel)
    }
}

#[tokio::test]
async fn a_tool_declared_twice_is_not_runnable() {
    let p = project();
    let (_run, item) = held(&p.store, ARGS, ExternalTool::new()).await;
    let tool = ExternalTool::new();
    let tools = approval_tools_with(Arc::new(Twice(tool.clone())));
    let held = approval_of(&p.store, &item.id);
    assert!(am_engine::approval::check_runnable(&tools, &held).is_err());
    p.store.writer().approve_once(person(), &item.id).unwrap();
    let ran = run_approved(&p.store.writer(), &p.db, &tools, &item.id, never()).await;
    assert!(ran.is_err());
    assert!(tool.calls().is_empty());
}

/// Review round 2: the run's pin is checked again when the call runs; a
/// call whose pin no longer holds is returned unrun, never run.
#[tokio::test]
async fn a_pin_that_no_longer_holds_at_run_time_returns_the_call_unrun() {
    let p = project();
    let tool = ExternalTool::new();
    let (run, item) = held(&p.store, ARGS, ExternalTool::new()).await;
    p.store.writer().approve_once(person(), &item.id).unwrap();
    let tools =
        approval_tools_with(tool.clone()).with_run_check(Arc::new(|_run: &am_store::RunRow| {
            Err("the project's config changed".to_string())
        }));
    let _ = run_approved(&p.store.writer(), &p.db, &tools, &item.id, never()).await;
    assert!(tool.calls().is_empty(), "never run");
    assert_returned_unrun(&p, &run, &item.id);
}
