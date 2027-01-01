//! Epic 3 story 10 across a kill -9 (AD-8, AD-10, AD-15; story 3.9's
//! resume): a Question's answer is applied exactly once whichever
//! transition the process died after, and the owner's note appears once in
//! every later request of the attempt.
//!
//! - Row 20: died after the answer committed, before the apply: `agentic
//!   resume` applies it once, then continues on the fallback.
//! - Row 21: died after the apply committed, before the fallback call: the
//!   resume rebuilds the attempt (its start prompt checked against
//!   `prompt_parts`), puts the note back at the overflow turn, calls link 1
//!   once; no second apply, no second Question.
//! - Row 22: died during the fallback call: 3.9 marks it lost and re-sends
//!   it once on link 1, not link 0, with the note once.
//! - Row 23: died just before the pause committed (the attempt started):
//!   the resume re-counts and pauses once; died after it: the run waits,
//!   and a resume leaves the open Question as it does an open gate.
//!
//! The in-process kills are 3.9's (`support/resume.rs`: the commit probe
//! panics, so nothing after the commit runs). FakeLlm, 3.9's `Brain` and a
//! fake `ContextWindows`; no network. Written before the pause, the answer
//! or the apply exist (tester, 2026-12-01).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/resume.rs"]
mod resume_rig;

use std::sync::Arc;
use std::time::Duration;

use am_domain::local::{ContextWindows, KnownWindow, WindowRead, WindowSource};
use am_domain::money::CallPrice;
use am_domain::{
    BoxFuture, HumanActor, InboxKind, Part, QuestionChoice, REVIEWER_HAT, UntrustedData,
};
use am_engine::run::{ModelLink, RunPlan};
use am_store::Reader;
use resume_rig::*;
use support::*;

const NOTE: &str = "Use the summary section first.";
const FALLBACK_MODEL: &str = "fallback-1";

struct Windows;

impl ContextWindows for Windows {
    fn window(&self, _account: String, model: String) -> BoxFuture<WindowRead> {
        let read = match model.as_str() {
            "example-local" => known(8192),
            FALLBACK_MODEL => known(65536),
            _ => WindowRead::NotChecked,
        };
        Box::pin(async move { read })
    }
}

fn known(tokens: u32) -> WindowRead {
    WindowRead::Known(KnownWindow {
        tokens,
        source: WindowSource::Loaded,
        warning: None,
        thinks: false,
    })
}

fn big() -> UntrustedData {
    let mut text = String::from("a page ");
    while text.len() < 36_000 {
        text.push_str(" lorem ipsum");
    }
    UntrustedData::text("test:big-page", text)
}

/// `check` (3.9's Brain answers it [`CHECKED`]) on link 0 `example-local`
/// (8,192, overflowed by its big input) with the fallback `fallback-1` on
/// `brain` (65,536).
fn the_plan(brain: Arc<Brain>) -> (RunPlan, Arc<am_testkit::FakeLlm>) {
    let zero = texts(&["link 0 must never be called"]);
    let mut s = step("check", zero.clone());
    s.inputs = vec![big()];
    s.fallbacks = vec![ModelLink {
        account: "brain".into(),
        model: FALLBACK_MODEL.into(),
        display: "Ollama › fallback-1".into(),
        provider: brain,
        price: CallPrice::local(),
    }];
    let plan = RunPlan {
        windows: Some(Arc::new(Windows) as Arc<dyn ContextWindows>),
        ..plan(vec![s])
    };
    (plan, zero)
}

fn answer(db: &std::path::Path, item: &str, note: Option<&str>) {
    am_store::Store::open(db)
        .unwrap()
        .writer()
        .answer_question(
            HumanActor::new("owner", REVIEWER_HAT),
            item,
            QuestionChoice::UseFallback,
            note.map(str::to_string),
        )
        .unwrap();
}

fn the_question(db: &std::path::Path) -> String {
    let j = journal(db);
    let q: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Question)
        .collect();
    assert_eq!(q.len(), 1, "one Question: {:#?}", j.items);
    q[0].id.clone()
}

fn notes_in(request: &am_domain::ChatRequest) -> usize {
    request
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter(|p| matches!(p, Part::Trusted(t) if t.text() == NOTE))
        .count()
}

/// Run to the pause (no kill).
async fn paused(p: &Project, plan: &RunPlan) -> String {
    let outcome = am_engine::run::run_plan(
        &p.store,
        owner(),
        "manual",
        plan,
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    outcome.run_id
}

/// Row 20: answered, never applied (the process died): the resume applies
/// it once and goes on on the fallback with the note once.
#[tokio::test]
async fn a_resume_applies_an_answer_the_process_never_applied() {
    let p = project();
    let brain = Brain::new().account("brain").arc();
    let (plan, zero) = the_plan(brain.clone());
    let run = paused(&p, &plan).await;
    answer(&p.db, &the_question(&p.db), Some(NOTE));

    let resumed = resumed(&p.db, &run, &plan).await;

    assert_eq!(
        status_of(&resumed.outcome),
        "succeeded",
        "{:?}",
        resumed.outcome
    );
    assert_eq!(zero.calls(), 0);
    assert_eq!(brain.calls(), 1);
    assert_eq!(notes_in(&brain.requests()[0]), 1);
    let j = journal(&p.db);
    assert_eq!(j.entries("question.applied").len(), 1);
    assert_eq!(
        j.inputs[&j.attempt("check", 1).id]
            .iter()
            .filter(|i| i.kind == "question_answer")
            .count(),
        1
    );
}

/// Row 21: applied, then died before the call: the resume rebuilds and
/// calls link 1 once with the note once; no second apply or Question.
#[tokio::test]
async fn a_resume_after_the_apply_calls_the_fallback_once() {
    let p = project();
    let brain = Brain::new().account("brain").arc();
    let (plan, zero) = the_plan(brain.clone());
    let run = paused(&p, &plan).await;
    let item = the_question(&p.db);
    answer(&p.db, &item, Some(NOTE));
    am_engine::gate::apply_resolution(&p.store.writer(), &Reader::open(&p.db).unwrap(), &item)
        .unwrap();

    let resumed = resumed(&p.db, &run, &plan).await;

    assert_eq!(
        status_of(&resumed.outcome),
        "succeeded",
        "{:?}",
        resumed.outcome
    );
    assert_eq!((zero.calls(), brain.calls()), (0, 1));
    assert_eq!(notes_in(&brain.requests()[0]), 1);
    let j = journal(&p.db);
    assert_eq!(j.entries("question.applied").len(), 1, "applied once");
    assert_eq!(
        j.items
            .iter()
            .filter(|i| i.kind == InboxKind::Question)
            .count(),
        1
    );
}

const HIDDEN: [&str; 3] = [
    "sk-Q7zcanary9",
    "vendor/sk-Q7zcanary9",
    "Q7z4canary8Kd02w9KxTm31PbV5canar",
];

/// Every model but `HIDDEN[1]` has a large window.
struct HiddenWindows;

impl ContextWindows for HiddenWindows {
    fn window(&self, _account: String, model: String) -> BoxFuture<WindowRead> {
        let read = known(if model == HIDDEN[1] { 8192 } else { 65536 });
        Box::pin(async move { read })
    }
}

fn link(model: &str, provider: Arc<dyn am_domain::LlmProvider>) -> ModelLink {
    ModelLink {
        account: "brain".into(),
        model: model.into(),
        display: String::new(),
        provider,
        price: CallPrice::local(),
    }
}

/// Story 12.67 (2) and (5): three hidden models of one Account. Link 0
/// failed, link 1 did not fit, the answer was Use fallback, and the process
/// died. The overflow's row holds its link, so the resume goes on with link
/// 2, also when it died once more in that link's call. An older row holds the
/// name itself: the new audit entry has the marker, and nothing else in the
/// database holds the name.
#[tokio::test]
async fn an_answered_overflow_of_a_hidden_model_goes_on_with_the_next_link() {
    for died_in_its_call in [false, true] {
        an_answered_overflow_goes_on(died_in_its_call).await;
    }
}

async fn an_answered_overflow_goes_on(died_in_its_call: bool) {
    let p = project();
    let zero = Brain::new().account("brain").fail_at(1, 401).arc();
    let one = Brain::new().account("brain").arc();
    let mut two = Brain::new().account("brain");
    if died_in_its_call {
        two = two.hang_before(1);
    }
    let two = two.arc();
    let mut s = step("check", zero.clone());
    s.model = HIDDEN[0].into();
    s.inputs = vec![big()];
    s.fallbacks = vec![link(HIDDEN[1], one.clone()), link(HIDDEN[2], two.clone())];
    let plan = RunPlan {
        windows: Some(Arc::new(HiddenWindows) as Arc<dyn ContextWindows>),
        ..plan(vec![s])
    };
    let run = paused(&p, &plan).await;
    assert_eq!((zero.calls(), one.calls(), two.calls()), (1, 0, 0));
    let item = the_question(&p.db);
    answer(&p.db, &item, None);
    am_engine::gate::apply_resolution(&p.store.writer(), &Reader::open(&p.db).unwrap(), &item)
        .unwrap();
    let older = rusqlite::Connection::open(&p.db).unwrap();
    drop_triggers(&older, "context_overflows");
    let n = older
        .execute("UPDATE context_overflows SET model = ?1", [HIDDEN[1]])
        .unwrap();
    assert_eq!(n, 1);
    drop(older);
    let before = journal(&p.db).entries(am_engine::run::FALLBACK_USED).len();

    if died_in_its_call {
        kill_resume_in_call(&p.db, &run, &plan, &two, None, Duration::ZERO).await;
    }
    let resumed = resumed(&p.db, &run, &plan).await;

    assert_eq!(
        status_of(&resumed.outcome),
        "succeeded",
        "{:?}",
        resumed.outcome
    );
    let calls = if died_in_its_call { 2 } else { 1 };
    assert_eq!((zero.calls(), one.calls(), two.calls()), (1, 0, calls));
    let j = journal(&p.db);
    let entries = j.entries(am_engine::run::FALLBACK_USED);
    assert_eq!(entries.len(), before + 1, "{entries:#?}");
    assert!(
        entries[before].to_string().contains("[redacted]"),
        "{entries:#?}"
    );
    let all: String = j.audit.iter().map(|e| e.to_string()).collect();
    assert!(!all.contains("Q7z"), "{all}");
    // The raw bytes, once the one row that the test wrote is gone.
    let own = rusqlite::Connection::open(&p.db).unwrap();
    let held = own
        .execute(
            "UPDATE context_overflows SET model = 'm' WHERE model = ?1",
            [HIDDEN[1]],
        )
        .unwrap();
    assert_eq!(held, 1, "the old row is as it was");
    own.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    for file in std::fs::read_dir(p.db.parent().unwrap()).unwrap() {
        let path = file.unwrap().path();
        if path.is_file() {
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                !bytes.windows(3).any(|w| w == b"Q7z"),
                "a canary in {}",
                path.display()
            );
        }
    }
}

/// Row 22: died during the fallback call: the call is marked lost and
/// re-sent once on link 1 (not link 0), the note once in each request.
#[tokio::test]
async fn a_kill_in_the_fallback_call_resends_it_on_the_fallback() {
    let p = project();
    let brain = Brain::new().account("brain").hang_before(1).arc();
    let (plan, zero) = the_plan(brain.clone());
    let run = paused(&p, &plan).await;
    answer(&p.db, &the_question(&p.db), Some(NOTE));
    kill_resume_in_call(&p.db, &run, &plan, &brain, None, Duration::ZERO).await;

    let resumed = resumed(&p.db, &run, &plan).await;

    assert_eq!(
        status_of(&resumed.outcome),
        "succeeded",
        "{:?}",
        resumed.outcome
    );
    assert_eq!(zero.calls(), 0, "never link 0");
    assert_eq!(brain.calls(), 2, "the lost call, then its re-send");
    for r in brain.requests() {
        assert_eq!(notes_in(&r), 1);
    }
    let j = journal(&p.db);
    assert_eq!(j.entries("question.applied").len(), 1);
    let calls = j.calls_of(&j.attempt("check", 1).id);
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|c| c.model.as_deref() == Some(FALLBACK_MODEL))
    );
    assert_ledger_reconciles(&p.db, &run);
}

/// Row 23, before the pause: the attempt started and the process died
/// before the pause committed: the resume re-counts and pauses once.
#[tokio::test]
async fn a_kill_before_the_pause_pauses_once_on_resume() {
    let p = project();
    let brain = Brain::new().account("brain").arc();
    let (plan, zero) = the_plan(brain.clone());
    let run = kill_when(&p.db, &plan, None, |r: &Reader| {
        step_is(r, "check", "running")
    })
    .await;

    let resumed = resumed(&p.db, &run, &plan).await;

    assert_eq!(
        status_of(&resumed.outcome),
        "waiting_human",
        "{:?}",
        resumed.outcome
    );
    assert_eq!((zero.calls(), brain.calls()), (0, 0));
    the_question(&p.db);
    let j = journal(&p.db);
    let o = Reader::open(&p.db)
        .unwrap()
        .overflow_of(&j.attempt("check", 1).id)
        .unwrap();
    assert!(o.is_some(), "one record");
    assert!(j.calls.is_empty());
}

/// Row 23, after the pause: the run waits; a resume changes nothing while
/// the Question is open.
#[tokio::test]
async fn a_kill_after_the_pause_leaves_the_question_open() {
    let p = project();
    let brain = Brain::new().account("brain").arc();
    let (plan, zero) = the_plan(brain.clone());
    let run = kill_when(&p.db, &plan, None, |r: &Reader| {
        step_is(r, "check", "waiting_human")
    })
    .await;
    let before = journal(&p.db).items.len();

    let resumed = resume(&p.db, &run, &plan).await;

    match resumed {
        Ok(r) => assert_eq!(status_of(&r.outcome), "waiting_human", "{:?}", r.outcome),
        Err(e) => assert!(
            e.to_string().contains("Inbox") || e.to_string().contains("waits"),
            "{e}"
        ),
    }
    assert_eq!((zero.calls(), brain.calls()), (0, 0));
    assert_eq!(journal(&p.db).items.len(), before);
    the_question(&p.db);
}

/// Review round 1, C3: once the answer is applied (the process died after
/// the apply, before or during the fallback call), the run is no longer one
/// `agentic gate` or `continue_run` goes on with: it is refused, naming
/// `agentic resume`, and 3.9's resume goes on (so its wall clock counts the
/// time the attempt ran after the answer).
#[tokio::test]
async fn an_applied_answer_is_resumed_not_continued() {
    let p = project();
    let brain = Brain::new().account("brain").arc();
    let (plan, zero) = the_plan(brain.clone());
    let run = paused(&p, &plan).await;
    let item = the_question(&p.db);
    answer(&p.db, &item, Some(NOTE));
    am_engine::gate::apply_resolution(&p.store.writer(), &Reader::open(&p.db).unwrap(), &item)
        .unwrap();
    let before = journal(&p.db).audit.len();

    let went = am_engine::run::continue_run(
        &p.store,
        &run,
        &plan,
        tokio_util::sync::CancellationToken::new(),
    )
    .await;

    match went {
        Err(e) => assert!(e.to_string().contains("agentic resume"), "{e}"),
        Ok(o) => panic!("continued: {o:?}"),
    }
    assert_eq!(journal(&p.db).audit.len(), before, "nothing written");
    assert_eq!(brain.calls(), 0);
    let resumed = resumed(&p.db, &run, &plan).await;
    assert_eq!(
        status_of(&resumed.outcome),
        "succeeded",
        "{:?}",
        resumed.outcome
    );
    assert_eq!((zero.calls(), brain.calls()), (0, 1));
}
