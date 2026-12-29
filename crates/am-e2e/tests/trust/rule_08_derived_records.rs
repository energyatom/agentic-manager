//! Trust test, RULE-8, content made from a dropped file (story 4.32, 4.7b,
//! review round 1, items 1, 2 and 5; AD-10, AD-39, AD-43).
//!
//! Until the two-step folder confirmation exists (story 4.17), anything
//! whose inputs trace back through the journal to a `record` edge reaches
//! only a model on this Mac:
//!
//! - a later step on a cloud model (or with a cloud fallback) does not
//!   start: its Failure says why, zero bytes are sent, no file name;
//! - so with a cloud reviewer of the record step's hand-off, a cloud
//!   receiver of its hand-off in another run, and a cloud step reading
//!   rows the record step wrote;
//! - on this Mac the same steps run (the control).
//!
//! Item 2: a loop-back's or a person's Return's new attempt of the step
//! reads exactly the records its earlier attempt read, never newer ones.
//!
//! Item 5 (until story 4.9): an attempt that holds or derives from a
//! record is offered no tool that could send data off this Mac, and a call
//! to one is refused in words naming story 4.9.
//!
//! FakeLlm only; no network, no real model. Written before the trace.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/handoff.rs"]
mod handoff;

#[path = "../engine/support/review.rs"]
mod review;

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

use std::sync::Arc;

use am_domain::money::{CallPrice, Rate};
use am_domain::{Decision, HumanActor, Part, REVIEWER_HAT};
use am_engine::run::{
    ModelLink, RunMoney, RunOutcome, RunPlan, SourceInputs, StepPlan, continue_run, run_plan,
    run_plan_with_tools,
};
use am_store::HandOffPayload;
use am_testkit::{FakeLlm, FixtureTool, ScriptedTurn};
use drop_rig::{Env, sha256};
use support::*;
use tokio_util::sync::CancellationToken;

const SOURCE: &str = "drops";
const TAG: &str = "derived-canary-5e21";
const NAME: &str = "dropped-note.txt";

fn words() -> Vec<u8> {
    format!("dropped words {TAG}\n").into_bytes()
}

fn record(name: &str, bytes: &[u8]) -> String {
    format!("source:{SOURCE}/{name}@{}", sha256(bytes))
}

/// `step` reading the Source `drops` through the record copies of `env`.
fn consuming(env: &Env, step: StepPlan) -> StepPlan {
    StepPlan {
        seat: "keeper".into(),
        source_inputs: Some(SourceInputs {
            sources: vec![SOURCE.into()],
            files: Arc::new(am_connectors::RecordCopies::new(&env.layout)),
            max_records: None,
        }),
        ..step
    }
}

fn cloud() -> CallPrice {
    CallPrice {
        input_micro_usd_per_mtok: 3_000_000,
        output_micro_usd_per_mtok: 15_000_000,
        local: false,
    }
}

/// `step` on a cloud Account's model.
fn on_cloud(step: StepPlan) -> StepPlan {
    StepPlan {
        price: Some(cloud()),
        max_output_tokens: Some(1_024),
        ..step
    }
}

/// The money of a run with a cloud step: EUR at a fake rate.
fn eur() -> RunMoney {
    RunMoney {
        rate: Rate {
            currency: "EUR".into(),
            company_micro_per_usd: Some(920_000),
            snapshot: "c".repeat(64),
            prices_updated: Some("2026-11-20".into()),
        },
        timezone: jiff::tz::TimeZone::UTC,
        week_start: jiff::civil::Weekday::Monday,
        budgets: Default::default(),
    }
}

fn priced(mut p: RunPlan) -> RunPlan {
    p.money = eur();
    p
}

/// One text file dropped and loaded.
async fn dropped(env: &Env) {
    env.put(SOURCE, NAME, &words());
    let ran = env.load(SOURCE).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.records(SOURCE).len(), 1, "{}", ran.all());
}

async fn run(env: &Env, p: &RunPlan) -> RunOutcome {
    let opened = env.open();
    run_plan(
        &opened.store,
        owner(),
        "manual",
        p,
        CancellationToken::new(),
    )
    .await
    .unwrap()
}

/// The Failure item's title and body of `env`'s journal.
fn failure_words(env: &Env) -> String {
    let j = journal(&env.layout.state_db());
    let failure = j
        .items
        .iter()
        .rev()
        .find(|i| i.kind == am_domain::InboxKind::Failure)
        .expect("a Failure item");
    format!("{} {}", failure.title, failure.body.words())
}

/// The refusal: the two-step confirmation, zero bytes, the record's hash
/// and never its name or text.
fn refused_in_words(words: &str) {
    assert!(words.contains("two-step"), "{words}");
    assert!(words.contains("0 bytes"), "{words}");
    assert!(words.contains(&sha256(&words_bytes())[..12]), "{words}");
    assert!(!words.contains(NAME), "{words}");
    assert!(!words.contains(TAG), "{words}");
}

fn words_bytes() -> Vec<u8> {
    words()
}

/// The labels of the record parts of `request`.
fn record_labels(request: &am_domain::ChatRequest) -> Vec<String> {
    let mut out: Vec<String> = request
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter_map(|p| match p {
            Part::Untrusted(d) if d.label().starts_with("source:") => Some(d.label().to_string()),
            _ => None,
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

// ------------------------------------------------------------ item 1

/// The record step on this Mac, then a step on a cloud model reading its
/// output: the second does not start and nothing is sent to it.
#[tokio::test]
async fn a_later_cloud_step_never_gets_what_a_record_step_made() {
    let env = Env::confirmed();
    dropped(&env).await;
    let read = texts(&[&format!("a summary that quotes {TAG}")]);
    let pass = texts(&["must not be called"]);
    let p = priced(plan(vec![
        consuming(&env, step("read", read.clone())),
        on_cloud(step("pass", pass.clone())),
    ]));
    let outcome = run(&env, &p).await;
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(read.calls(), 1);
    assert_eq!(pass.calls(), 0, "zero bytes to the cloud step");
    refused_in_words(&failure_words(&env));
}

/// A step on this Mac with a cloud fallback is refused too.
#[tokio::test]
async fn a_later_step_with_a_cloud_fallback_is_refused_too() {
    let env = Env::confirmed();
    dropped(&env).await;
    let read = texts(&["a summary"]);
    let own = texts(&["must not be called"]);
    let fallback = texts(&["must not be called either"]);
    let later = StepPlan {
        fallbacks: vec![ModelLink {
            account: "cloudy".into(),
            model: "cloud-model".into(),
            display: "Cloudy › cloud-model".into(),
            provider: fallback.clone(),
            price: cloud(),
        }],
        ..step("pass", own.clone())
    };
    let p = priced(plan(vec![
        consuming(&env, step("read", read.clone())),
        later,
    ]));
    let outcome = run(&env, &p).await;
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(own.calls() + fallback.calls(), 0);
}

/// The control: on this Mac the later step runs and reads the output.
#[tokio::test]
async fn on_this_mac_the_later_step_runs() {
    let env = Env::confirmed();
    dropped(&env).await;
    let read = texts(&["a summary"]);
    let pass = texts(&["passed on"]);
    let p = plan(vec![
        consuming(&env, step("read", read.clone())),
        step("pass", pass.clone()),
    ]);
    let outcome = run(&env, &p).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(pass.calls(), 1);
}

/// An AI reviewer on a cloud model of the record step's hand-off is never
/// called: the gate fails in words.
#[tokio::test]
async fn a_cloud_reviewer_never_sees_a_record_steps_hand_off() {
    use review::{GATE, PRODUCER, ai_review, with_review};
    let env = Env::confirmed();
    dropped(&env).await;
    let read = texts(&["a draft made from the drop"]);
    let checker = texts(&[&review::approve()]);
    let mut gate_review = ai_review(PRODUCER, checker.clone(), 2, None);
    gate_review.reviewer = gate_review.reviewer.map(on_cloud);
    let p = priced(with_review(
        plan(vec![
            consuming(&env, step(PRODUCER, read.clone())),
            handoff::received(gate(GATE, never())),
        ]),
        handoff::into_step(PRODUCER, GATE, &[OTHER_TEAM], HandOffPayload::Output),
        gate_review,
    ));
    let outcome = run(&env, &p).await;
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(read.calls(), 1);
    assert_eq!(checker.calls(), 0, "zero bytes to the cloud reviewer");
    refused_in_words(&failure_words(&env));
}

/// PR 187 verify check: an AI reviewer on a local server's cloud model
/// (`local-ollama`, priced as on this Mac, with a `:cloud` tag) of the
/// record step's hand-off is refused the same way, with nothing sent.
#[tokio::test]
async fn a_reviewer_on_a_local_servers_cloud_model_never_sees_a_record_steps_hand_off() {
    use review::{GATE, PRODUCER, ai_review, with_review};
    let env = Env::confirmed();
    dropped(&env).await;
    let read = texts(&["a draft made from the drop"]);
    let checker = texts(&[&review::approve()]);
    let mut gate_review = ai_review(PRODUCER, checker.clone(), 2, None);
    gate_review.reviewer = gate_review.reviewer.map(|r| StepPlan {
        model: "deepseek-v3.1:671b-cloud".into(),
        price: Some(CallPrice::local()),
        ..r
    });
    let p = priced(with_review(
        plan(vec![
            consuming(&env, step(PRODUCER, read.clone())),
            handoff::received(gate(GATE, never())),
        ]),
        handoff::into_step(PRODUCER, GATE, &[OTHER_TEAM], HandOffPayload::Output),
        gate_review,
    ));
    let outcome = run(&env, &p).await;
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(read.calls(), 1);
    assert_eq!(checker.calls(), 0, "zero bytes to the forwarding reviewer");
    refused_in_words(&failure_words(&env));
}

/// A hand-off of the record step's output into another workflow's run,
/// received there by a step on a cloud model: that step does not start.
#[tokio::test]
async fn a_cloud_receiver_in_another_run_never_gets_it() {
    use handoff::{SENDER, TAKER};
    let env = Env::confirmed();
    dropped(&env).await;
    let send = texts(&["a finding made from the drop"]);
    let sending = handoff::sending_to_workflow(
        consuming(&env, step(SENDER, send.clone())),
        None,
        HandOffPayload::Output,
    );
    let opened = env.open();
    let sent = handoff::drive(&opened.store, &sending).await;
    assert_eq!(sent.status, "succeeded", "{sent:?}");
    // Delivered at the sending commit: the receiving run is queued.
    assert_eq!(handoff::receiver_runs(&env.layout.state_db()).len(), 1);
    let take = texts(&["must not be called"]);
    let receiving = priced(handoff::receiving(vec![on_cloud(step(
        TAKER,
        take.clone(),
    ))]));
    let got = handoff::start_receiver(&opened.store, &receiving)
        .await
        .expect("the receiving run starts");
    assert_eq!(got.status, "failed", "{got:?}");
    assert_eq!(take.calls(), 0, "zero bytes to the cloud receiver");
    refused_in_words(&failure_words(&env));
}

/// Rows the record step wrote, read by a later step on a cloud model: the
/// later step does not start.
#[tokio::test]
async fn rows_a_record_step_wrote_never_reach_a_cloud_step() {
    let env = Env::confirmed();
    dropped(&env).await;
    let read = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("recording").tool_call(
            "table_write",
            &insert(serde_json::json!({ "ref": TAG })).to_string(),
        ),
        ScriptedTurn::text("recorded"),
    ]));
    let use_ = texts(&["must not be called"]);
    let p = priced(plan(vec![
        consuming(&env, writing(step("read", read.clone()))),
        on_cloud(writing(step("use", use_.clone()))),
    ]));
    let outcome = run(&env, &p).await;
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(rows_of(&env.layout.state_db(), TABLE).len(), 1);
    assert_eq!(use_.calls(), 0, "zero bytes to the cloud step");
    refused_in_words(&failure_words(&env));
}

// ------------------------------------------------------------ item 2

const AGAIN: &str = r#"{"reasons":["read it again"]}"#;
const DONE: &str = r#"{"reasons":[]}"#;

/// A loop-back's new attempt of the record step reads the records the
/// first attempt read (its cursor moved at the first attempt's commit).
#[tokio::test]
async fn a_loop_back_re_runs_the_step_with_the_records_it_read() {
    let env = Env::confirmed();
    dropped(&env).await;
    let read = texts(&["first reading", "second reading"]);
    let check = texts(&[AGAIN, DONE]);
    let p = plan(vec![
        consuming(&env, step("read", read.clone())),
        looping("check", check.clone(), "read", 1),
    ]);
    let outcome = run(&env, &p).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let requests = read.requests();
    assert_eq!(requests.len(), 2);
    let want = vec![record(NAME, &words())];
    assert_eq!(record_labels(&requests[0]), want);
    assert_eq!(record_labels(&requests[1]), want, "the same records again");
    let j = journal(&env.layout.state_db());
    let edges = |n| {
        j.inputs[&j.attempt("read", n).id]
            .iter()
            .filter(|i| i.kind == "record")
            .map(|i| i.label.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(edges(1), want);
    assert_eq!(edges(2), want);
    let last = env.records(SOURCE).last().unwrap().seq;
    assert_eq!(
        env.reader().source_cursor("wf", "read", SOURCE).unwrap(),
        last
    );
}

/// A person's Return re-runs the record step with exactly the records its
/// first attempt read: a record loaded meanwhile is not among them.
#[tokio::test]
async fn a_return_re_runs_the_step_with_its_records_and_no_newer_one() {
    let env = Env::confirmed();
    dropped(&env).await;
    let read = texts(&["first reading", "second reading"]);
    let p = plan(vec![
        consuming(&env, step("read", read.clone())),
        gate("approve", never()),
    ]);
    let waiting = run(&env, &p).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    // A newer file is dropped and loaded while the run waits.
    env.put(SOURCE, "later.txt", b"a later drop\n");
    let later = env.load(SOURCE).await;
    assert_eq!(later.code, 0, "{}", later.all());
    assert_eq!(env.records(SOURCE).len(), 2, "{}", later.all());
    let item = waiting.item.clone().unwrap();
    let opened = env.open();
    opened
        .store
        .writer()
        .resolve_inbox_item(
            HumanActor::new("owner", REVIEWER_HAT),
            &item,
            Decision::Return,
            Some("read it again".into()),
        )
        .unwrap();
    {
        let reader = opened.store.reader().unwrap();
        am_engine::gate::apply_resolution(&opened.store.writer(), &reader, &item).unwrap();
    }
    let again = continue_run(&opened.store, &waiting.run_id, &p, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(again.status, "waiting_human", "{again:?}");
    let requests = read.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(record_labels(&requests[1]), vec![record(NAME, &words())]);
}

// ------------------------------------------------------------ item 5

/// The record step and the step after it, each granted a tool that is not
/// one of this Mac's built-in local tools: neither is offered it, and a
/// call to it is refused in words naming story 4.9; the tool never runs.
#[tokio::test]
async fn an_attempt_that_holds_or_derives_from_a_record_gets_no_off_mac_tool() {
    let env = Env::confirmed();
    dropped(&env).await;
    let grant: std::collections::BTreeSet<String> =
        [FixtureTool::NAME.to_string()].into_iter().collect();
    let read = texts(&["a summary"]);
    let use_ = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("looking").tool_call(FixtureTool::NAME, "{}"),
        ScriptedTurn::text("done"),
    ]));
    let p = plan(vec![
        StepPlan {
            grants: grant.clone(),
            ..consuming(&env, step("read", read.clone()))
        },
        StepPlan {
            grants: grant,
            ..step("use", use_.clone())
        },
    ]);
    let tool = FixtureTool::new();
    let opened = env.open();
    let outcome = run_plan_with_tools(
        &opened.store,
        owner(),
        "manual",
        &p,
        CancellationToken::new(),
        tool.clone(),
    )
    .await
    .unwrap();
    assert!(offered(&read.requests()[0]).is_empty(), "the record step");
    assert!(offered(&use_.requests()[0]).is_empty(), "the derived step");
    assert_eq!(tool.calls(), 0, "the tool never ran");
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let why = outcome.reason.clone().unwrap_or_default();
    assert!(why.contains("4.9"), "{why}");
}

// ------------------------------------------------------------ round 2

/// Review round 2, finding 6: a local server's cloud model (Ollama names
/// them with a `-cloud` or `:cloud` tag) forwards the prompt off this Mac
/// though its endpoint is loopback. The record step on one, and a later
/// step with one as a fallback, are refused like a cloud Account's model.
#[tokio::test]
async fn a_local_servers_cloud_model_gets_no_record_and_nothing_made_from_one() {
    let env = Env::confirmed();
    dropped(&env).await;
    let forwarded = texts(&["must not be called"]);
    let p = plan(vec![StepPlan {
        model: "gpt-oss:120b-cloud".into(),
        ..consuming(&env, step("read", forwarded.clone()))
    }]);
    let outcome = run(&env, &p).await;
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(forwarded.calls(), 0, "zero bytes to the forwarding model");
    refused_in_words(&failure_words(&env));

    let env = Env::confirmed();
    dropped(&env).await;
    let read = texts(&["a summary"]);
    let own = texts(&["must not be called"]);
    let fallback = texts(&["must not be called either"]);
    let later = StepPlan {
        fallbacks: vec![ModelLink {
            account: "local-ollama".into(),
            model: "deepseek-v3.1:cloud".into(),
            display: "Ollama › deepseek-v3.1:cloud".into(),
            provider: fallback.clone(),
            price: CallPrice::local(),
        }],
        ..step("pass", own.clone())
    };
    let p = plan(vec![consuming(&env, step("read", read.clone())), later]);
    let outcome = run(&env, &p).await;
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(own.calls() + fallback.calls(), 0);
}
