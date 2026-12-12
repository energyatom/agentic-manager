//! Epic 3 story 10, the window check in the engine (R1, R10; AD-8, AD-9,
//! AD-19, AD-27, AD-28, AD-31; owner answers Q1 to Q3, 2026-12-01; Q4 as
//! recommended): before each try on a link, the engine reads the link's
//! window through the plan's `ContextWindows` port (fresh, every try),
//! counts the request (`count::prompt_tokens`) plus the step's
//! `max_output_tokens`, and
//!
//! - fits (strictly not greater): reserves with the window, its source and
//!   its warning on the call row;
//! - over: sends nothing, reserves nothing, writes no `model_calls` row,
//!   and pauses the attempt `waiting_human` with one Question in the
//!   engine's words (both sizes, the window's source, "Nothing was sent and
//!   nothing was cut", the offered choices) and one overflow record;
//! - `Refused` (D14): leaves the link with no row, one `model.fallback_used`
//!   entry with the reason `window`, then 3.8's switch or one Failure item;
//! - `NotChecked` (a cloud link), or a plan with no port: checks nothing.
//!
//! Matrix rows 1 to 5, 9 to 11, 28b, 29b, 30b, 30c. The rig is
//! `tests/common` plus a fake `ContextWindows` here. Paused tokio time, no
//! network, no real model. Written before the check exists (tester,
//! 2026-12-01).
#![forbid(unsafe_code)]

mod common;

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use am_domain::local::{ContextWindows, KnownWindow, WindowRead, WindowSource};
use am_domain::{BoxFuture, FilePart, InboxKind, QuestionChoice, Taint, UntrustedData};
use am_engine::count::prompt_tokens;
use am_engine::run::{RunOutcome, RunPlan, StepPlan, run_plan, run_plan_with_tools};
use am_store::Reader;
use am_testkit::FixtureTool;
use common::*;
use tokio_util::sync::CancellationToken;

/// The canary a plan input carries: never in a Question's words.
const INPUT_CANARY: &str = "canary-3-10-input-77ac-WINX";

/// A `ContextWindows` that answers each (account, model) from a queue (the
/// last answer repeats) and counts the reads.
#[derive(Default)]
struct Windows {
    answers: Mutex<BTreeMap<(String, String), VecDeque<WindowRead>>>,
    reads: Mutex<Vec<(String, String)>>,
}

impl Windows {
    fn new() -> Arc<Windows> {
        Arc::new(Windows::default())
    }

    fn set(self: &Arc<Self>, account: &str, model: &str, answers: Vec<WindowRead>) -> Arc<Self> {
        self.answers
            .lock()
            .unwrap()
            .insert((account.into(), model.into()), answers.into());
        self.clone()
    }

    fn reads(&self) -> Vec<(String, String)> {
        self.reads.lock().unwrap().clone()
    }
}

impl ContextWindows for Windows {
    fn window(&self, account: String, model: String) -> BoxFuture<WindowRead> {
        self.reads
            .lock()
            .unwrap()
            .push((account.clone(), model.clone()));
        let mut answers = self.answers.lock().unwrap();
        let read = match answers.get_mut(&(account, model)) {
            Some(q) if q.len() > 1 => q.pop_front().unwrap(),
            Some(q) => q.front().cloned().unwrap_or(WindowRead::NotChecked),
            None => WindowRead::NotChecked,
        };
        Box::pin(async move { read })
    }
}

fn known(tokens: u32, source: WindowSource) -> WindowRead {
    WindowRead::Known(KnownWindow {
        tokens,
        source,
        warning: None,
        thinks: false,
    })
}

fn default_warning() -> String {
    "`model-0` on `local-lmstudio` could not be loaded (the server answered HTTP 500), so its context window is not known; it was checked against 4,096 tokens (its maximum is 262,144, never used uncapped); load the model in the server, then run the step again.".into()
}

fn with_windows(plan: RunPlan, windows: &Arc<Windows>) -> RunPlan {
    RunPlan {
        windows: Some(windows.clone() as Arc<dyn ContextWindows>),
        ..plan
    }
}

/// A plan input of about `tokens` counted tokens (3 bytes each), carrying
/// the canary.
fn big_input(tokens: usize) -> UntrustedData {
    UntrustedData::text("test:big-page", big_text(tokens))
}

fn big_text(tokens: usize) -> String {
    let mut text = String::from(INPUT_CANARY);
    while text.len() < tokens * 3 {
        text.push_str(" lorem ipsum");
    }
    text
}

async fn run(p: &Project, plan: &RunPlan) -> RunOutcome {
    run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .unwrap()
}

/// The counted tokens of link 0's first request for `step` (one run on a
/// throwaway project with nothing checked).
async fn counted(step: StepPlan) -> u64 {
    let p = project();
    let provider = Scripted::new("local-lmstudio", vec![ok("done")]);
    let s = StepPlan {
        provider: provider.clone(),
        ..step
    };
    let plan = plan(vec![s], limits_with(Zero));
    run(&p, &plan).await;
    // Review round 1, S1: the window check's count (overhead and margin).
    am_engine::count::window_tokens(&provider.seen()[0].request)
}

fn question(j: &Journal) -> &am_store::InboxItemRow {
    let q: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Question)
        .collect();
    assert_eq!(q.len(), 1, "one Question: {:#?}", j.items);
    q[0]
}

/// The step on `local-lmstudio`'s `model-0` with `fallbacks`.
fn lm_step(provider: &Arc<Scripted>, fallbacks: Vec<am_engine::run::ModelLink>) -> StepPlan {
    step(provider, fallbacks)
}

// ------------------------------------------------------------------ fits

/// Row 1: a fitting request is sent once; its call row holds the window it
/// was checked against and its source, no warning; the window was read
/// once, for link 0, before the call.
#[tokio::test(start_paused = true)]
async fn a_fitting_call_records_its_window_and_source() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("done")]);
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![known(32768, WindowSource::Loaded)],
    );
    let plan = with_windows(plan(vec![lm_step(&zero, vec![])], limits_with(Zero)), &w);

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(zero.calls(), 1);
    assert_eq!(w.reads(), vec![("local-lmstudio".into(), "model-0".into())]);
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls.len(), 1);
    assert_eq!(j.calls[0].context_window, Some(32768));
    assert_eq!(j.calls[0].context_source, Some(WindowSource::Loaded));
    assert_eq!(j.calls[0].context_warning, None);
}

/// One test per source at the engine: each is journaled as read; the
/// default's warning lands on the call row.
#[tokio::test(start_paused = true)]
async fn every_source_is_journaled_on_the_call() {
    let cases = [
        (
            known(32768, WindowSource::Loaded),
            WindowSource::Loaded,
            None,
        ),
        (
            known(8192, WindowSource::LoadedOnDemand),
            WindowSource::LoadedOnDemand,
            None,
        ),
        (
            WindowRead::Known(KnownWindow {
                tokens: 4096,
                source: WindowSource::Provider,
                warning: Some(default_warning()),
                thinks: false,
            }),
            WindowSource::Provider,
            Some(default_warning()),
        ),
        (
            WindowRead::Known(KnownWindow {
                tokens: 4096,
                source: WindowSource::Capabilities,
                warning: Some(default_warning()),
                thinks: false,
            }),
            WindowSource::Capabilities,
            Some(default_warning()),
        ),
        (
            WindowRead::Known(KnownWindow {
                tokens: 4096,
                source: WindowSource::Default,
                warning: Some(default_warning()),
                thinks: false,
            }),
            WindowSource::Default,
            Some(default_warning()),
        ),
    ];
    for (read, source, warning) in cases {
        let p = project();
        let zero = Scripted::new("local-lmstudio", vec![ok("done")]);
        let w = Windows::new().set("local-lmstudio", "model-0", vec![read.clone()]);
        let plan = with_windows(plan(vec![lm_step(&zero, vec![])], limits_with(Zero)), &w);
        let outcome = run(&p, &plan).await;
        assert_eq!(outcome.status, "succeeded", "{source:?}: {outcome:?}");
        let j = journal(&p.db, &outcome.run_id);
        assert_eq!(j.calls[0].context_source, Some(source), "{source:?}");
        assert_eq!(j.calls[0].context_warning, warning, "{source:?}");
        let reserved = j.audit_lines("model_call.reserved");
        assert!(
            reserved[0].contains(&format!("\"context_source\":\"{}\"", source.as_str())),
            "{}",
            reserved[0]
        );
        assert!(
            !reserved[0].contains("not known"),
            "never the words: {}",
            reserved[0]
        );
    }
}

/// Row 3: count + output equal to the window fits; one token less pauses.
#[tokio::test(start_paused = true)]
async fn exactly_at_the_window_fits_and_one_less_pauses() {
    let tokens = counted(step(&Scripted::new("x", vec![]), vec![])).await;
    let at = tokens as u32 + 256; // the rig's max_output_tokens
    for (window, expect) in [(at, "succeeded"), (at - 1, "waiting_human")] {
        let p = project();
        let zero = Scripted::new("local-lmstudio", vec![ok("done")]);
        let w = Windows::new().set(
            "local-lmstudio",
            "model-0",
            vec![known(window, WindowSource::Loaded)],
        );
        let plan = with_windows(plan(vec![lm_step(&zero, vec![])], limits_with(Zero)), &w);
        let outcome = run(&p, &plan).await;
        assert_eq!(outcome.status, expect, "window {window}: {outcome:?}");
    }
}

// ------------------------------------------------------------------ overflow

/// Rows 2 and 31 (the ticket's verify at the engine): nothing sent, nothing
/// reserved, no `model_calls` row; the attempt waits with one Question
/// naming both sizes, the window's source and "nothing was cut", offering
/// both choices; one overflow record; the start prompt is journaled whole.
#[tokio::test(start_paused = true)]
async fn an_overflow_sends_nothing_and_pauses_with_one_question() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("never")]);
    let one = Scripted::new("local-ollama", vec![ok("never")]);
    let mut s = lm_step(
        &zero,
        vec![link(&one, "model-1", "Ollama › model-1", local())],
    );
    s.display = "LM Studio › model-0".into();
    s.inputs = vec![big_input(12_000)];
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![known(8192, WindowSource::Loaded)],
    );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!((zero.calls(), one.calls()), (0, 0), "nothing sent");
    let j = journal(&p.db, &outcome.run_id);
    assert!(j.calls.is_empty(), "no model_calls row: {:#?}", j.calls);
    assert!(j.ledger.is_empty(), "no reservation");
    assert_eq!(j.steps[0].status, "waiting_human");
    let q = question(&j);
    assert_eq!(outcome.item.as_deref(), Some(q.id.as_str()));
    assert_eq!(
        q.choices,
        vec![QuestionChoice::SplitInput, QuestionChoice::UseFallback]
    );
    assert!(
        q.title.contains("work") && q.title.contains("LM Studio › model-0"),
        "{}",
        q.title
    );
    assert!(q.body.words().contains("8,192"), "{}", q.body.words());
    assert!(
        q.body.words().contains("256"),
        "the output tokens: {}",
        q.body.words()
    );
    assert!(
        q.body.words().contains("its loaded window"),
        "{}",
        q.body.words()
    );
    assert!(
        q.body
            .words()
            .contains("Nothing was sent and nothing was cut"),
        "{}",
        q.body.words()
    );
    assert!(
        q.body.words().contains("Ollama › model-1"),
        "names the fallback: {}",
        q.body.words()
    );
    assert!(
        q.body.words().contains("on this Mac"),
        "a local fallback: {}",
        q.body.words()
    );
    assert!(!q.title.contains(INPUT_CANARY) && !q.body.words().contains(INPUT_CANARY));
    let reader = Reader::open(&p.db).unwrap();
    let o = reader
        .overflow_of(&j.steps[0].id)
        .unwrap()
        .expect("the record");
    assert_eq!((o.turn, o.link_index, o.window), (1, 0, 8192));
    assert_eq!(o.output_tokens, 256);
    assert!(o.prompt_tokens + 256 > 8192);
    assert!(
        q.body.words().contains(&format_thousands(o.prompt_tokens)),
        "{}",
        q.body.words()
    );
    // Nothing cut: the journaled input part is the input, byte for byte.
    let parts = reader.prompt_parts(&j.steps[0].id).unwrap();
    let page = parts
        .iter()
        .find(|part| part.label == "test:big-page")
        .expect("the input part is journaled");
    assert_eq!(
        page.text.as_deref(),
        Some(big_text(12_000).as_str()),
        "whole"
    );
    assert_eq!(j.audit_lines("step.waiting").len(), 1);
    assert_eq!(j.audit_lines("inbox.created").len(), 1);
}

fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Row 29b and D15: a default window that overflows says so in the Question.
#[tokio::test(start_paused = true)]
async fn a_default_window_overflow_says_the_real_window_is_not_known() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("never")]);
    let mut s = lm_step(&zero, vec![]);
    s.inputs = vec![big_input(5_000)];
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![WindowRead::Known(KnownWindow {
            tokens: 4096,
            source: WindowSource::Default,
            warning: Some(default_warning()),
            thinks: false,
        })],
    );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "waiting_human");
    let j = journal(&p.db, &outcome.run_id);
    let q = question(&j);
    assert!(q.body.words().contains("4,096"), "{}", q.body.words());
    assert!(q.body.words().contains("not known"), "{}", q.body.words());
    assert_eq!(q.choices, vec![QuestionChoice::SplitInput], "no fallback");
}

/// Owner test 3 (second round) at the engine: a model whose load failed is
/// read as its maximum capped at 4,096, so a prompt of about 10,000 tokens
/// (between 4,096 and the model's 262,144) is never sent: no call, no row,
/// a Question naming 4,096.
#[tokio::test(start_paused = true)]
async fn a_prompt_between_4096_and_the_maximum_is_never_sent_unchecked() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("never")]);
    let mut s = lm_step(&zero, vec![]);
    s.inputs = vec![big_input(10_000)];
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![WindowRead::Known(KnownWindow {
            tokens: 4096,
            source: WindowSource::Provider,
            warning: Some(default_warning()),
            thinks: false,
        })],
    );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(zero.calls(), 0, "never sent");
    let j = journal(&p.db, &outcome.run_id);
    assert!(j.calls.is_empty() && j.ledger.is_empty());
    let q = question(&j);
    assert!(q.body.words().contains("4,096"), "{}", q.body.words());
    assert!(
        q.body.words().contains("could not be loaded"),
        "D15's words: {}",
        q.body.words()
    );
}

/// Row 5 (and D5): the window is read before every try; turn 1 fits and
/// asks a tool, the model is reloaded smaller, turn 2 overflows: the pause
/// is at turn 2 and turn 1's call is kept settled.
#[tokio::test(start_paused = true)]
async fn a_later_turn_overflows_after_a_fresh_read() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![asks_tool(), ok("never")]);
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![
            known(32768, WindowSource::Loaded),
            known(260, WindowSource::Loaded),
        ],
    );
    let plan = with_windows(plan(vec![lm_step(&zero, vec![])], limits_with(Zero)), &w);
    let outcome = run_plan_with_tools(
        &p.store,
        owner(),
        "manual",
        &plan,
        CancellationToken::new(),
        FixtureTool::new(),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(zero.calls(), 1);
    assert_eq!(w.reads().len(), 2, "read fresh before each try");
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls.len(), 1);
    assert!(j.calls[0].settled);
    let o = Reader::open(&p.db)
        .unwrap()
        .overflow_of(&j.steps[0].id)
        .unwrap()
        .unwrap();
    assert_eq!(o.turn, 2);
}

/// Row 10: no fallback: only Split input is offered.
#[tokio::test(start_paused = true)]
async fn no_fallback_offers_only_split_input() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("never")]);
    let mut s = lm_step(&zero, vec![]);
    s.inputs = vec![big_input(9_000)];
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![known(8192, WindowSource::Loaded)],
    );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    let j = journal(&p.db, &outcome.run_id);
    let q = question(&j);
    assert_eq!(q.choices, vec![QuestionChoice::SplitInput]);
    assert!(
        !q.body.words().contains("Use fallback"),
        "{}",
        q.body.words()
    );
}

/// Row 11 (3.8's Q5): a request with a file part never goes to a fallback,
/// so Use fallback is not offered.
#[tokio::test(start_paused = true)]
async fn a_file_part_offers_only_split_input() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("never")]);
    let one = Scripted::new("local-ollama", vec![ok("never")]);
    let mut s = lm_step(
        &zero,
        vec![link(&one, "model-1", "Ollama › model-1", local())],
    );
    let mut bytes = Vec::new();
    while bytes.len() < 30_000 {
        bytes.extend_from_slice(b"a line of a note\n");
    }
    s.inputs = vec![UntrustedData::file(
        "file:notes.txt@0000",
        FilePart {
            name: "notes.txt".into(),
            media_type: "text/plain".into(),
            bytes,
        },
    )];
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![known(4096, WindowSource::Loaded)],
    );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(question(&j).choices, vec![QuestionChoice::SplitInput]);
}

/// Row 15's money words (D10): a priced fallback is named "a paid Account".
#[tokio::test(start_paused = true)]
async fn a_paid_fallback_is_named_paid() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("never")]);
    let cloud = Scripted::new("cloud", vec![ok("never")]);
    let mut s = lm_step(
        &zero,
        vec![link(
            &cloud,
            "big-1",
            "Cloud › big-1",
            priced(3_000_000, 15_000_000),
        )],
    );
    s.inputs = vec![big_input(9_000)];
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![known(8192, WindowSource::Loaded)],
    );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    let j = journal(&p.db, &outcome.run_id);
    let q = question(&j);
    assert!(
        q.body.words().contains("Cloud › big-1"),
        "{}",
        q.body.words()
    );
    assert!(
        q.body.words().contains("a paid Account"),
        "{}",
        q.body.words()
    );
}

/// Row 24 at the engine: a tainted attempt's Question is tainted and says
/// so; no input text in it.
#[tokio::test(start_paused = true)]
async fn a_tainted_attempts_question_is_marked() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("never")]);
    let mut s = lm_step(&zero, vec![]);
    s.inputs = vec![big_input(9_000)];
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![known(8192, WindowSource::Loaded)],
    );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    let j = journal(&p.db, &outcome.run_id);
    let q = question(&j);
    assert_eq!(q.taint, Taint::Tainted);
    assert!(
        q.body
            .words()
            .contains("This step has read untrusted content."),
        "{}",
        q.body.words()
    );
}

// ------------------------------------------------------------------ refused (D14)

/// Row 30b: link 0's window is refused: no row, no reservation, one
/// `model.fallback_used` with the reason `window` and the read's words;
/// link 1 serves.
#[tokio::test(start_paused = true)]
async fn a_refused_window_leaves_the_link_and_switches() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("never")]);
    let one = Scripted::new("local-ollama", vec![ok("done")]);
    let words = "`local-lmstudio` is not answering, so the context window of `model-0` cannot be read, and models/capabilities.yaml gives none; nothing was sent";
    let w = Windows::new()
        .set(
            "local-lmstudio",
            "model-0",
            vec![WindowRead::Refused(words.into())],
        )
        .set(
            "local-ollama",
            "model-1",
            vec![known(32768, WindowSource::Loaded)],
        );
    let s = lm_step(
        &zero,
        vec![link(&one, "model-1", "Ollama › model-1", local())],
    );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!((zero.calls(), one.calls()), (0, 1));
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls.len(), 1, "no row for the refused link");
    assert_eq!(j.calls[0].account.as_deref(), Some("local-ollama"));
    assert_eq!(j.calls[0].context_window, Some(32768));
    let sw = switches(&p.db);
    assert_eq!(sw.len(), 1, "{sw:#?}");
    assert_eq!(sw[0]["reason"], "window");
    assert_eq!(sw[0]["from_account"], "local-lmstudio");
    assert_eq!(sw[0]["to_account"], "local-ollama");
    assert!(sw[0]["words"].contains("not answering"), "{:?}", sw[0]);
}

/// Row 30b: a refused window on the last link fails the step with one
/// Failure item naming the words; nothing reserved.
#[tokio::test(start_paused = true)]
async fn a_refused_window_on_the_last_link_fails_the_step() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("never")]);
    let words = "`local-lmstudio` is not answering, so the context window of `model-0` cannot be read, and models/capabilities.yaml gives none; nothing was sent";
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![WindowRead::Refused(words.into())],
    );
    let plan = with_windows(plan(vec![lm_step(&zero, vec![])], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(zero.calls(), 0);
    let j = journal(&p.db, &outcome.run_id);
    assert!(j.calls.is_empty() && j.ledger.is_empty());
    assert!(
        j.failure().body.words().contains("not answering"),
        "{}",
        j.failure().body.words()
    );
    assert!(j.items.iter().all(|i| i.kind != InboxKind::Question));
}

// ------------------------------------------------------------------ not checked

/// Rows 9 and 30c: a cloud link (`NotChecked`) is not window-checked, even
/// with a prompt far past any local window; its row has no window.
#[tokio::test(start_paused = true)]
async fn a_not_checked_link_is_called_whatever_its_size() {
    let p = project();
    let cloud = Scripted::new("cloud", vec![ok("done")]);
    let mut s = lm_step(&cloud, vec![]);
    s.inputs = vec![big_input(20_000)];
    let w = Windows::new(); // answers NotChecked
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls[0].context_window, None);
    assert_eq!(j.calls[0].context_source, None);
}

/// A plan with no port checks nothing (every existing plan, the golden run).
#[tokio::test(start_paused = true)]
async fn a_plan_without_windows_checks_nothing() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("done")]);
    let mut s = lm_step(&zero, vec![]);
    s.inputs = vec![big_input(20_000)];
    let plan = RunPlan {
        windows: None,
        ..plan(vec![s], limits_with(Zero))
    };
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "succeeded");
    assert_eq!(
        journal(&p.db, &outcome.run_id).calls[0].context_window,
        None
    );
}

// ------------------------------------------------------------------ review round 1

/// Review round 1, S1: the window check counts the render overhead and a
/// fixed 25% margin on the counted prompt, so text a tokenizer may read as
/// one token per byte (here punctuation and single letters) near the window
/// is never sent past it: a window that holds `prompt_tokens + output` with
/// 10% to spare pauses; one that holds `window_tokens + output` fits.
#[tokio::test(start_paused = true)]
async fn adversarial_text_near_the_window_is_checked_with_a_margin() {
    let adversarial: String = "a.b,c;d!e?f:g-".repeat(600);
    let input = || UntrustedData::text("test:dense", adversarial.clone());
    let mut probe = step(&Scripted::new("x", vec![]), vec![]);
    probe.inputs = vec![input()];
    let p0 = project();
    let provider = Scripted::new("local-lmstudio", vec![ok("done")]);
    let s = StepPlan {
        provider: provider.clone(),
        ..probe.clone()
    };
    run(&p0, &plan(vec![s], limits_with(Zero))).await;
    let request = provider.seen()[0].request.clone();
    let plain = prompt_tokens(&request);
    let checked = am_engine::count::window_tokens(&request);
    assert!(checked >= plain + plain / 4, "{checked} vs {plain}");
    let slack = plain + 256 + plain / 10;
    let fits = checked + 256;
    for (window, expect) in [(slack, "waiting_human"), (fits, "succeeded")] {
        let p = project();
        let zero = Scripted::new("local-lmstudio", vec![ok("done")]);
        let mut s = lm_step(&zero, vec![]);
        s.inputs = vec![input()];
        let w = Windows::new().set(
            "local-lmstudio",
            "model-0",
            vec![known(window as u32, WindowSource::Loaded)],
        );
        let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
        let outcome = run(&p, &plan).await;
        assert_eq!(outcome.status, expect, "window {window}: {outcome:?}");
        if expect == "waiting_human" {
            assert_eq!(zero.calls(), 0, "nothing sent");
        }
    }
}

/// Review round 1, C2: a capped or default read that overflows (no call
/// row) keeps its D13 warning on the overflow record, and the Question says
/// it in the engine's words.
#[tokio::test(start_paused = true)]
async fn an_overflowing_capped_read_keeps_its_warning() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("never")]);
    let mut s = lm_step(&zero, vec![]);
    s.inputs = vec![big_input(5_000)];
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![WindowRead::Known(KnownWindow {
            tokens: 4096,
            source: WindowSource::Default,
            warning: Some(default_warning()),
            thinks: false,
        })],
    );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "waiting_human");
    let j = journal(&p.db, &outcome.run_id);
    assert!(j.calls.is_empty());
    let o = Reader::open(&p.db)
        .unwrap()
        .overflow_of(&j.steps[0].id)
        .unwrap()
        .unwrap();
    assert_eq!(o.warning, Some(default_warning()));
    let q = question(&j);
    assert!(
        q.body.words().contains(&default_warning()),
        "{}",
        q.body.words()
    );
}

/// Review round 1, C1: link 0 is left with a call row (an error), link 1
/// overflows at the same turn and the owner answers Use fallback: the run
/// goes on at link 2 (the link after the one that did not fit), never back
/// to link 0, because only calls made after the overflow count as the
/// fallback reached.
#[tokio::test(start_paused = true)]
async fn use_fallback_after_a_left_link_goes_to_the_next_link() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![http(400), ok("never again")]);
    let one = Scripted::new("local-ollama", vec![ok("never")]);
    let two = Scripted::new("cloud", vec![ok("done on link 2")]);
    let mut s = lm_step(
        &zero,
        vec![
            link(&one, "model-1", "Ollama › model-1", local()),
            link(&two, "model-2", "Cloud › model-2", local()),
        ],
    );
    s.inputs = vec![big_input(5_000)];
    let w = Windows::new()
        .set(
            "local-lmstudio",
            "model-0",
            vec![known(65536, WindowSource::Loaded)],
        )
        .set(
            "local-ollama",
            "model-1",
            vec![known(4096, WindowSource::Loaded)],
        );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let waiting = run(&p, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    assert_eq!(zero.calls(), 1, "link 0 was tried and left");
    p.store
        .writer()
        .answer_question(
            am_domain::HumanActor::new("owner", am_domain::REVIEWER_HAT),
            waiting.item.as_deref().unwrap(),
            QuestionChoice::UseFallback,
            None,
        )
        .unwrap();
    let outcome =
        am_engine::run::continue_run(&p.store, &waiting.run_id, &plan, CancellationToken::new())
            .await
            .unwrap();
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!((zero.calls(), one.calls(), two.calls()), (1, 0, 1));
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls.len(), 2, "{:#?}", j.calls);
    assert_eq!(j.calls[1].model.as_deref(), Some("model-2"));
}

// ------------------------------------------------------------------ review round 2 (owner, 2026-12-02)

fn capped(source: WindowSource) -> WindowRead {
    WindowRead::Known(KnownWindow {
        tokens: 4096,
        source,
        warning: Some(default_warning()),
        thinks: false,
    })
}

/// Round 2, reply budget: a window capped at 4,096 (provider maximum,
/// capabilities) or the 4,096 default lowers the call's reply budget to at
/// most half of it (2,048): the request asks for 2,048, the reservation
/// journals 2,048, and the call's warning says it was lowered.
#[tokio::test(start_paused = true)]
async fn a_capped_window_lowers_the_reply_budget_to_half() {
    for source in [
        WindowSource::Provider,
        WindowSource::Capabilities,
        WindowSource::Default,
    ] {
        let p = project();
        let zero = Scripted::new("local-lmstudio", vec![ok("done")]);
        let mut s = lm_step(&zero, vec![]);
        s.max_output_tokens = Some(4000);
        let w = Windows::new().set("local-lmstudio", "model-0", vec![capped(source)]);
        let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
        let outcome = run(&p, &plan).await;
        assert_eq!(outcome.status, "succeeded", "{source:?}: {outcome:?}");
        assert_eq!(zero.seen()[0].request.max_output_tokens, 2048, "{source:?}");
        let j = journal(&p.db, &outcome.run_id);
        assert_eq!(j.ledger[0].max_output_tokens, Some(2048), "{source:?}");
        let warning = j.calls[0].context_warning.clone().unwrap();
        assert!(warning.contains("2,048"), "{source:?}: {warning}");
        assert!(warning.contains("lowered"), "{source:?}: {warning}");
    }
}

/// Round 2: a step's own smaller budget is kept as it is (the rig's 256).
#[tokio::test(start_paused = true)]
async fn a_smaller_step_budget_is_kept_at_a_capped_window() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("done")]);
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![capped(WindowSource::Default)],
    );
    let plan = with_windows(plan(vec![lm_step(&zero, vec![])], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "succeeded");
    assert_eq!(zero.seen()[0].request.max_output_tokens, 256);
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.ledger[0].max_output_tokens, Some(256));
    assert_eq!(j.calls[0].context_warning, Some(default_warning()));
}

/// Round 2: a loaded (read) window of 4,096 leaves the budget unchanged, so
/// a 4,000-token budget does not fit and the step pauses.
#[tokio::test(start_paused = true)]
async fn a_loaded_window_keeps_the_reply_budget() {
    let p = project();
    let zero = Scripted::new("local-lmstudio", vec![ok("never")]);
    let mut s = lm_step(&zero, vec![]);
    s.max_output_tokens = Some(4000);
    let w = Windows::new().set(
        "local-lmstudio",
        "model-0",
        vec![known(4096, WindowSource::Loaded)],
    );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert_eq!(zero.calls(), 0);
    let o = Reader::open(&p.db)
        .unwrap()
        .overflow_of(&journal(&p.db, &outcome.run_id).steps[0].id)
        .unwrap()
        .unwrap();
    assert_eq!(o.output_tokens, 4000);
}

// ------------------------------------------------------------------ story 4.20 (AD-31, DR-244)

/// The window the provider was handed on its `n`th request, as tokens.
fn handed(provider: &Scripted, n: usize) -> Option<u32> {
    provider.seen()[n].request.context_window.tokens()
}

/// Story 4.20 (owner Q2): the engine hands the provider the window it checked
/// the request against (`ChatRequest::context_window`), the same window the
/// call row journals; a model loaded at 32,768 is checked and sent at
/// 32,768 (before 4.20, a prompt of 10,000 tokens paused at 4,096).
#[tokio::test(start_paused = true)]
async fn the_checked_window_is_handed_to_the_provider() {
    let p = project();
    let ollama = Scripted::new("local-ollama", vec![ok("done")]);
    let mut s = lm_step(&ollama, vec![]);
    s.inputs = vec![big_input(10_000)];
    let w = Windows::new().set(
        "local-ollama",
        "model-0",
        vec![known(32768, WindowSource::Loaded)],
    );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls[0].context_window, Some(32768));
    assert_eq!(handed(&ollama, 0), Some(32768));
}

/// Owner Q2: a link that is not checked is handed no window, and a window checked
/// for one link never carries over to the next: link 0's 4,096 is not on
/// link 1's request (a cloud link), nor on a plan with no port.
#[tokio::test(start_paused = true)]
async fn a_window_is_handed_only_for_the_link_it_was_checked_on() {
    let p = project();
    let zero = Scripted::new("local-ollama", vec![http(500)]);
    let cloud = Scripted::new("cloud", vec![ok("done")]);
    let w = Windows::new().set(
        "local-ollama",
        "model-0",
        vec![known(4096, WindowSource::Loaded)],
    );
    let s = lm_step(
        &zero,
        vec![link(&cloud, "model-1", "Cloud › model-1", local())],
    );
    let checked = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &checked).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert!(zero.calls() >= 1);
    for n in 0..zero.calls() {
        assert_eq!(handed(&zero, n), Some(4096), "try {n} on link 0");
    }
    assert_eq!(cloud.calls(), 1);
    assert_eq!(handed(&cloud, 0), None, "never carried to the next link");

    let p = project();
    let plain = Scripted::new("local-ollama", vec![ok("done")]);
    let unchecked = plan(vec![lm_step(&plain, vec![])], limits_with(Zero));
    let outcome = run(&p, &unchecked).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(handed(&plain, 0), None, "no port: no window");
}

/// D5 (owner, 2026-12-04): a model with no known maximum is sent 4,096
/// (source `default`) with the reply budget halved to 2,048, and a prompt of
/// about 1,400 tokens fits at that fallback and is sent, handed 4,096.
#[tokio::test(start_paused = true)]
async fn a_prompt_of_about_1400_tokens_fits_the_4096_fallback() {
    let p = project();
    let ollama = Scripted::new("local-ollama", vec![ok("done")]);
    let mut s = lm_step(&ollama, vec![]);
    s.max_output_tokens = Some(8192);
    s.inputs = vec![big_input(1_400)];
    let prompt = prompt_tokens(&{
        let probe = Scripted::new("x", vec![ok("done")]);
        let q = project();
        let mut t = lm_step(&probe, vec![]);
        t.inputs = vec![big_input(1_400)];
        run(&q, &plan(vec![t], limits_with(Zero))).await;
        probe.seen()[0].request.clone()
    });
    assert!(
        (1_300..=1_500).contains(&prompt),
        "about 1,400 tokens: {prompt}"
    );
    let w = Windows::new().set(
        "local-ollama",
        "model-0",
        vec![WindowRead::Known(KnownWindow {
            tokens: 4096,
            source: WindowSource::Default,
            warning: Some(default_warning()),
            thinks: false,
        })],
    );
    let checked = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &checked).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(ollama.calls(), 1);
    let sent = &ollama.seen()[0].request;
    assert_eq!(sent.max_output_tokens, 2048);
    assert_eq!(handed(&ollama, 0), Some(4096));
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls[0].context_window, Some(4096));
    assert_eq!(j.ledger[0].max_output_tokens, Some(2048));
}

// ------------------------------------------------------------------ story 4.20, review round 2: one call's check

fn one_request(text_tokens: usize, max_output_tokens: u32) -> am_domain::ChatRequest {
    am_domain::ChatRequest {
        model: "model-0".into(),
        system: Vec::new(),
        messages: vec![am_domain::Message {
            role: am_domain::Role::User,
            parts: vec![am_domain::Part::Instruction(
                am_domain::Instruction::authored(big_text(text_tokens)),
            )],
        }],
        tools: Vec::new(),
        max_output_tokens,
        context_window: am_domain::CheckedWindow::no_window_checked(),
    }
}

/// `window::checked_request` (`agentic accounts test local-ollama`): a read
/// window is set as it is, with the budget kept and no warning; a capped one
/// halves the budget and says so; a request past the window, a refused
/// read and a link that is not checked are refused in words, never sent.
#[tokio::test]
async fn one_calls_check_sets_halves_or_refuses() {
    use am_engine::window::checked_request;
    let read = Windows::new().set(
        "local-ollama",
        "model-0",
        vec![known(32768, WindowSource::Loaded)],
    );
    let (req, warning) = checked_request(read.as_ref(), "local-ollama", one_request(100, 4000))
        .await
        .unwrap();
    assert_eq!(req.context_window.tokens(), Some(32768));
    assert_eq!(req.max_output_tokens, 4000);
    assert_eq!(warning, None);

    let capped = Windows::new().set(
        "local-ollama",
        "model-0",
        vec![capped(WindowSource::Default)],
    );
    let (req, warning) = checked_request(capped.as_ref(), "local-ollama", one_request(100, 4000))
        .await
        .unwrap();
    assert_eq!(req.context_window.tokens(), Some(4096));
    assert_eq!(req.max_output_tokens, 2048);
    let warning = warning.expect("the capped window and the lowered budget are said");
    assert!(
        warning.contains("2,048") && warning.contains("lowered"),
        "{warning}"
    );

    let small = Windows::new().set(
        "local-ollama",
        "model-0",
        vec![known(4096, WindowSource::Loaded)],
    );
    let over = checked_request(small.as_ref(), "local-ollama", one_request(5_000, 256)).await;
    assert!(
        matches!(&over, Err(w) if w.contains("nothing was sent") && w.contains("4,096")),
        "{over:?}"
    );

    let refused = Windows::new().set(
        "local-ollama",
        "model-0",
        vec![WindowRead::Refused("not readable; nothing was sent".into())],
    );
    let got = checked_request(refused.as_ref(), "local-ollama", one_request(10, 64)).await;
    assert_eq!(got.err().as_deref(), Some("not readable; nothing was sent"));

    let unchecked = Windows::new();
    let got = checked_request(unchecked.as_ref(), "local-ollama", one_request(10, 64)).await;
    assert!(
        matches!(&got, Err(w) if w.contains("not checked") && w.contains("nothing was sent")),
        "{got:?}"
    );
}

// ------------------------------------------------------------------ story 3.13, thinking reply budget (AD-31)

/// Story 3.13 golden-local fix (owner, 2026-12-04, verbatim: "for local
/// Accounts only, when the model reports thinking and the step sets no
/// reply budget, the default reply budget is half the window. Cloud models
/// are unchanged."): a read window whose listing says the model thinks.
fn thinking(tokens: u32, source: WindowSource) -> WindowRead {
    WindowRead::Known(KnownWindow {
        tokens,
        source,
        warning: None,
        thinks: true,
    })
}

/// The rig's step with no `max_tokens` of its own.
fn unset(provider: &Arc<Scripted>) -> StepPlan {
    StepPlan {
        max_output_tokens: None,
        ..lm_step(provider, vec![])
    }
}

/// A thinking local model on a step with no budget is sent half its
/// window (16,384 at 32,768), and the reservation journals it.
#[tokio::test(start_paused = true)]
async fn a_thinking_local_model_with_no_step_budget_gets_half_the_window() {
    let p = project();
    let ollama = Scripted::new("local-ollama", vec![ok("done")]);
    let w = Windows::new().set(
        "local-ollama",
        "model-0",
        vec![thinking(32768, WindowSource::Loaded)],
    );
    let plan = with_windows(plan(vec![unset(&ollama)], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(ollama.seen()[0].request.max_output_tokens, 16384);
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.ledger[0].max_output_tokens, Some(16384));
    assert_eq!(j.calls[0].context_window, Some(32768));
    // Review round 1: the call row says why its budget is what it is.
    let warning = j.calls[0].context_warning.clone().unwrap();
    assert!(
        warning.contains("16,384") && warning.contains("thinks"),
        "{warning}"
    );
}

/// Review round 1: a cut-off on the engine's budget names the budget sent
/// (16,384) and says the step sets no `max_tokens`, never 4,096.
#[tokio::test(start_paused = true)]
async fn a_cut_off_names_the_half_window_budget_it_was_sent_with() {
    let p = project();
    let cut = Act::Reply {
        text: "partial".into(),
        tool: None,
        usage: None,
        stop: am_domain::StopReason::MaxTokens,
    };
    let ollama = Scripted::new("local-ollama", vec![cut]);
    let w = Windows::new().set(
        "local-ollama",
        "model-0",
        vec![thinking(32768, WindowSource::Loaded)],
    );
    let plan = with_windows(plan(vec![unset(&ollama)], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let reason = outcome.reason.clone().unwrap();
    assert!(reason.contains("reply budget of 16384 tokens"), "{reason}");
    assert!(reason.contains("sets no `max_tokens`"), "{reason}");
    assert!(!reason.contains("4096"), "{reason}");
}

/// A step's own budget is kept on a thinking model.
#[tokio::test(start_paused = true)]
async fn a_step_budget_is_kept_on_a_thinking_model() {
    let p = project();
    let ollama = Scripted::new("local-ollama", vec![ok("done")]);
    let mut s = unset(&ollama);
    s.max_output_tokens = Some(1000);
    let w = Windows::new().set(
        "local-ollama",
        "model-0",
        vec![thinking(32768, WindowSource::Loaded)],
    );
    let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(ollama.seen()[0].request.max_output_tokens, 1000);
}

/// A local model that does not report thinking keeps the 4,096 default.
#[tokio::test(start_paused = true)]
async fn a_non_thinking_local_model_keeps_the_default_budget() {
    let p = project();
    let ollama = Scripted::new("local-ollama", vec![ok("done")]);
    let w = Windows::new().set(
        "local-ollama",
        "model-0",
        vec![known(32768, WindowSource::Loaded)],
    );
    let plan = with_windows(plan(vec![unset(&ollama)], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(
        ollama.seen()[0].request.max_output_tokens,
        am_engine::run::DEFAULT_MAX_OUTPUT_TOKENS
    );
    assert_eq!(am_engine::run::DEFAULT_MAX_OUTPUT_TOKENS, 4096);
}

/// A cloud call is unchanged: with a window port (its link `NotChecked`)
/// its request equals, byte for byte, the request of the same step on a
/// plan with no port, and asks for the 4,096 default.
#[tokio::test(start_paused = true)]
async fn a_cloud_call_is_unchanged_byte_for_byte() {
    let mut sent = Vec::new();
    for with_port in [false, true] {
        let p = project();
        let cloud = Scripted::new("cloud", vec![ok("done")]);
        let base = plan(vec![unset(&cloud)], limits_with(Zero));
        let plan = if with_port {
            // Even a thinking answer for some other model changes nothing.
            let w = Windows::new().set(
                "local-ollama",
                "model-0",
                vec![thinking(32768, WindowSource::Loaded)],
            );
            with_windows(base, &w)
        } else {
            RunPlan {
                windows: None,
                ..base
            }
        };
        let outcome = run(&p, &plan).await;
        assert_eq!(outcome.status, "succeeded", "{outcome:?}");
        sent.push(cloud.seen()[0].request.clone());
    }
    assert_eq!(sent[0], sent[1]);
    assert_eq!(format!("{:?}", sent[0]), format!("{:?}", sent[1]));
    assert_eq!(sent[0].max_output_tokens, 4096);
    assert_eq!(sent[0].context_window.tokens(), None);
}

/// On a capped window the thinking rule (which runs before 3.10's
/// halving) gives half of it: the 4,096 default window gives 2,048.
#[tokio::test(start_paused = true)]
async fn a_thinking_model_on_a_capped_window_gets_half_of_it() {
    let p = project();
    let ollama = Scripted::new("local-ollama", vec![ok("done")]);
    let w = Windows::new().set(
        "local-ollama",
        "model-0",
        vec![WindowRead::Known(KnownWindow {
            tokens: 4096,
            source: WindowSource::Default,
            warning: Some(default_warning()),
            thinks: true,
        })],
    );
    let plan = with_windows(plan(vec![unset(&ollama)], limits_with(Zero)), &w);
    let outcome = run(&p, &plan).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(ollama.seen()[0].request.max_output_tokens, 2048);
}

/// 3.10's overflow check still holds with the larger budget: a plan input
/// of about 16,000 tokens (about 20,000 as the check counts it, with its
/// overhead and 25% margin) fits a 32,768 window with 4,096 to reply, but
/// not with half the window, so the thinking model's step pauses with its
/// Question and nothing is sent.
#[tokio::test(start_paused = true)]
async fn the_overflow_check_holds_with_the_half_window_budget() {
    for (thinks, expect, calls) in [(false, "succeeded", 1), (true, "waiting_human", 0)] {
        let p = project();
        let ollama = Scripted::new("local-ollama", vec![ok("done")]);
        let mut s = unset(&ollama);
        s.inputs = vec![big_input(16_000)];
        let read = if thinks {
            thinking(32768, WindowSource::Loaded)
        } else {
            known(32768, WindowSource::Loaded)
        };
        let w = Windows::new().set("local-ollama", "model-0", vec![read]);
        let plan = with_windows(plan(vec![s], limits_with(Zero)), &w);
        let outcome = run(&p, &plan).await;
        assert_eq!(outcome.status, expect, "thinks {thinks}: {outcome:?}");
        assert_eq!(ollama.calls(), calls, "thinks {thinks}");
        if thinks {
            let j = journal(&p.db, &outcome.run_id);
            assert!(j.calls.is_empty(), "nothing sent: {:#?}", j.calls);
            question(&j);
        }
    }
}
