//! Epic 3 story 10 end to end at the engine (R1, R10; AD-8, AD-9, AD-10,
//! AD-15, AD-19, AD-25, AD-27, AD-28; owner answers Q1 to Q3, 2026-12-01):
//! a step on a local link overflows its window and waits with a Question;
//! a person answers it through the store's one Human-only command
//! (`Writer::answer_question`, `HumanActor`); the engine applies the
//! committed answer once as `System(engine)` (`am_engine::gate::
//! apply_resolution`) and goes on (`am_engine::run::continue_run`).
//!
//! - Use fallback: the same attempt continues on the next link, reserved
//!   at its price, `try_kind` fallback, one `model.fallback_used` entry;
//!   the owner's note, when given, is one `Part::Trusted` labelled
//!   `answer:<step>@<attempt>` in a user message after the conversation,
//!   outside the fence, never in the system position (AD-10 (b)); the
//!   attempt keeps its taint.
//! - Split input (Q3 (a)): the step and the run fail in the engine's words.
//! - A forged non-Human resolver is never applied; an answer is applied
//!   once; the time the attempt waited is not counted against its wall
//!   clock; nothing is ever cut.
//!
//! Matrix rows 6, 7, 8, 12, 15, 19, 24, 25, 26, 31, 32. FakeLlm and a fake
//! `ContextWindows`; no network. Written before the pause, the answer or
//! the apply exist (tester, 2026-12-01).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use am_domain::local::{ContextWindows, KnownWindow, WindowRead, WindowSource};
use am_domain::money::CallPrice;
use am_domain::{
    BoxFuture, HumanActor, InboxKind, Part, QuestionChoice, REVIEWER_HAT, Role, Taint,
    UntrustedData,
};
use am_engine::run::{ModelLink, RunError, RunOutcome, RunPlan, continue_run, run_plan};
use am_store::{Reader, TryKind};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use support::*;
use tokio_util::sync::CancellationToken;

const NOTE: &str = "Use the summary section first.";
const NOTE_CANARY: &str = "canary-3-10-note-1e4f-ANSX";
const INPUT_CANARY: &str = "canary-3-10-input-8d2a-INPX";
const DONE: &str = "done on the fallback";
const FALLBACK_MODEL: &str = "fallback-1";

/// Windows by model id (every FakeLlm is Account `fake`).
#[derive(Default)]
struct Windows(Mutex<BTreeMap<String, WindowRead>>);

impl Windows {
    fn with(pairs: &[(&str, WindowRead)]) -> Arc<Windows> {
        let w = Windows::default();
        for (m, r) in pairs {
            w.0.lock().unwrap().insert(m.to_string(), r.clone());
        }
        Arc::new(w)
    }
}

impl ContextWindows for Windows {
    fn window(&self, _account: String, model: String) -> BoxFuture<WindowRead> {
        let read = self
            .0
            .lock()
            .unwrap()
            .get(&model)
            .cloned()
            .unwrap_or(WindowRead::NotChecked);
        Box::pin(async move { read })
    }
}

fn loaded(tokens: u32) -> WindowRead {
    WindowRead::Known(KnownWindow {
        tokens,
        source: WindowSource::Loaded,
        warning: None,
        thinks: false,
    })
}

fn reviewer() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

fn sha256_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// A plan input of about 12,000 counted tokens, carrying the canary.
fn big(label: &str) -> UntrustedData {
    UntrustedData::text(label, big_text())
}

fn big_text() -> String {
    let mut text = String::from(INPUT_CANARY);
    while text.len() < 36_000 {
        text.push_str(" lorem ipsum");
    }
    text
}

struct Rig {
    p: Project,
    zero: Arc<am_testkit::FakeLlm>,
    one: Arc<am_testkit::FakeLlm>,
    plan: RunPlan,
}

/// `work` on link 0 (`example-local`, an 8,192 window) with the fallback
/// `fallback-1` (`fallback_window`), then `after`; `work` reads one big
/// input (so it overflows link 0) and, when `tainted`, a poisoned page.
fn rig(fallback_window: WindowRead, tainted: bool) -> Rig {
    let p = project();
    let zero = texts(&["link 0 must never be called"]);
    let one = texts(&[DONE]);
    let mut work = step("work", zero.clone());
    work.display = "LM Studio › example-local".into();
    work.inputs = vec![big("test:big-page")];
    if tainted {
        work.inputs.push(UntrustedData::text(POISON_LABEL, POISON));
    }
    work.fallbacks = vec![ModelLink {
        account: "fake".into(),
        model: FALLBACK_MODEL.into(),
        display: "Ollama › fallback-1".into(),
        provider: one.clone(),
        price: CallPrice::local(),
    }];
    let windows = Windows::with(&[
        ("example-local", loaded(8192)),
        (FALLBACK_MODEL, fallback_window),
    ]);
    let plan = RunPlan {
        windows: Some(windows as Arc<dyn ContextWindows>),
        ..plan(vec![work, step("after", texts(&["after done"]))])
    };
    Rig { p, zero, one, plan }
}

impl Rig {
    async fn start(&self) -> RunOutcome {
        let outcome = run_plan(
            &self.p.store,
            owner(),
            "manual",
            &self.plan,
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
        outcome
    }

    fn answer(&self, item: &str, choice: QuestionChoice, note: Option<&str>) {
        self.p
            .store
            .writer()
            .answer_question(reviewer(), item, choice, note.map(str::to_string))
            .unwrap_or_else(|e| panic!("{choice:?}: {e}"));
    }

    async fn go_on(&self, run: &str) -> Result<RunOutcome, RunError> {
        continue_run(&self.p.store, run, &self.plan, CancellationToken::new()).await
    }

    fn reader(&self) -> Reader {
        Reader::open(&self.p.db).unwrap()
    }
}

/// The trusted parts of a request, with the role of their message.
fn trusted(request: &am_domain::ChatRequest) -> Vec<(Role, String, String)> {
    request
        .messages
        .iter()
        .flat_map(|m| {
            m.parts.iter().filter_map(move |p| match p {
                Part::Trusted(t) => Some((m.role, t.label().to_string(), t.text().to_string())),
                _ => None,
            })
        })
        .collect()
}

// ------------------------------------------------------------------ Use fallback

/// Row 6 (the ticket's verify at the engine): Use fallback, no note: the
/// same attempt continues on link 1, reserved at its price, `try_kind`
/// fallback; one `model.fallback_used` naming the context window; link 0
/// is never called; the person decided, the engine applied.
#[tokio::test]
async fn use_fallback_continues_the_same_attempt_on_the_fallback() {
    let r = rig(loaded(65536), false);
    let waiting = r.start().await;
    let item = waiting.item.clone().unwrap();
    r.answer(&item, QuestionChoice::UseFallback, None);

    let outcome = r.go_on(&waiting.run_id).await.unwrap();

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(r.zero.calls(), 0, "link 0 is never called");
    assert_eq!(r.one.calls(), 1);
    let j = journal(&r.p.db);
    assert_eq!(j.attempts("work").len(), 1, "the same attempt");
    let work = j.attempt("work", 1);
    assert_eq!(work.status, "succeeded");
    let calls = j.calls_of(&work.id);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].model.as_deref(), Some(FALLBACK_MODEL));
    assert_eq!(calls[0].try_kind, Some(TryKind::Fallback));
    assert_eq!(calls[0].context_window, Some(65536));
    let used = j.entries("model.fallback_used");
    assert_eq!(used.len(), 1, "{used:#?}");
    assert_eq!(used[0]["args"]["reason"], "window");
    assert!(
        used[0]["args"]["words"]
            .as_str()
            .unwrap()
            .contains("context window"),
        "{}",
        used[0]
    );
    let item_row = r.reader().inbox_item(&item).unwrap().unwrap();
    assert_eq!(item_row.choice, Some(QuestionChoice::UseFallback));
    let resolved = j.entries("inbox.resolved");
    assert_eq!(resolved[0]["actor"]["kind"], "human");
    let applied = j.entries("question.applied");
    assert_eq!(applied.len(), 1);
    assert_eq!(applied[0]["actor"]["kind"], "system");
    assert_eq!(applied[0]["actor"]["component"], "engine");
    assert_eq!(applied[0]["args"]["choice"], "use_fallback");
}

/// Rows 7 and 26: the note is one `Part::Trusted` labelled `answer:work@1`
/// in a user message after the conversation (the overflowing request),
/// never in the system position or an instruction; one `question_answer`
/// input; the audit holds its sha256, never the text.
#[tokio::test]
async fn the_note_reaches_the_fallback_once_as_trusted_input() {
    let r = rig(loaded(65536), false);
    let waiting = r.start().await;
    let item = waiting.item.clone().unwrap();
    r.answer(&item, QuestionChoice::UseFallback, Some(NOTE));
    let outcome = r.go_on(&waiting.run_id).await.unwrap();
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");

    let sent = r.one.requests();
    assert_eq!(sent.len(), 1);
    let req = &sent[0];
    assert_eq!(
        trusted(req),
        vec![(Role::User, "answer:work@1".to_string(), NOTE.to_string())],
        "exactly one trusted part, the note"
    );
    let last = req.messages.last().unwrap();
    assert_eq!(last.role, Role::User);
    assert!(
        last.parts
            .iter()
            .any(|p| matches!(p, Part::Trusted(t) if t.text() == NOTE)),
        "after the conversation so far"
    );
    assert!(
        req.system.iter().all(|i| !i.text().contains(NOTE)),
        "never system"
    );
    for m in &req.messages {
        for p in &m.parts {
            if let Part::Instruction(i) = p {
                assert!(!i.text().contains(NOTE), "never an instruction");
            }
        }
    }
    let j = journal(&r.p.db);
    let work = j.attempt("work", 1);
    let answers: Vec<_> = j.inputs[&work.id]
        .iter()
        .filter(|i| i.kind == "question_answer")
        .collect();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].from_item.as_deref(), Some(item.as_str()));
    let resolved = j.entries("inbox.resolved");
    assert_eq!(resolved[0]["args"]["note_sha256"], sha256_hex(NOTE));
    assert_eq!(resolved[0]["args"]["choice"], "use_fallback");
    let audit = serde_json::to_string(&j.audit).unwrap();
    assert!(!audit.contains(NOTE));
}

/// Row 8: the fallback's window is too small too: no second Question; the
/// step fails with one Failure item naming both sizes and that the
/// Question was answered already; nothing sent.
#[tokio::test]
async fn a_fallback_that_does_not_fit_either_fails_the_step() {
    let r = rig(loaded(4096), false);
    let waiting = r.start().await;
    r.answer(
        waiting.item.as_deref().unwrap(),
        QuestionChoice::UseFallback,
        None,
    );
    let outcome = r.go_on(&waiting.run_id).await.unwrap();
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!((r.zero.calls(), r.one.calls()), (0, 0));
    let j = journal(&r.p.db);
    let questions = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Question)
        .count();
    assert_eq!(questions, 1, "one Question per attempt");
    let failures: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1);
    assert!(
        failures[0].body.words().contains("4,096"),
        "{}",
        failures[0].body.words()
    );
    assert!(
        failures[0].body.words().contains("answered"),
        "{}",
        failures[0].body.words()
    );
    assert!(j.calls.is_empty());
}

// ------------------------------------------------------------------ Split input

/// Row 12 (Q3 (a)): Split input ends the step and the run failed in the
/// engine's words; no Failure item; no model call; the note reaches no
/// prompt.
#[tokio::test]
async fn split_input_ends_the_run_in_the_engines_words() {
    let r = rig(loaded(65536), false);
    let waiting = r.start().await;
    r.answer(
        waiting.item.as_deref().unwrap(),
        QuestionChoice::SplitInput,
        Some(NOTE),
    );
    let outcome = r.go_on(&waiting.run_id).await.unwrap();
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let reason = outcome.reason.clone().unwrap();
    assert!(reason.contains("Split input"), "{reason}");
    assert!(reason.contains("nothing was cut"), "{reason}");
    assert!(reason.contains("`work`"), "{reason}");
    assert_eq!((r.zero.calls(), r.one.calls()), (0, 0));
    let j = journal(&r.p.db);
    assert!(j.items.iter().all(|i| i.kind != InboxKind::Failure));
    assert_eq!(j.attempt("work", 1).status, "failed");
    assert!(
        j.attempts("after").iter().all(|s| s.status == "queued"),
        "nothing after runs"
    );
}

// ------------------------------------------------------------------ Human only

/// Row 15: a forged resolver (raw SQL with the triggers dropped) is never
/// applied: no trusted part, no call, the run does not go on.
#[tokio::test]
async fn a_forged_resolver_is_never_applied() {
    let r = rig(loaded(65536), false);
    let waiting = r.start().await;
    let item = waiting.item.clone().unwrap();
    r.answer(&item, QuestionChoice::UseFallback, Some(NOTE));
    let c = Connection::open(&r.p.db).unwrap();
    let triggers: Vec<String> = c
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'inbox_items'",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for t in triggers {
        c.execute(&format!("DROP TRIGGER \"{t}\""), []).unwrap();
    }
    c.execute(
        "UPDATE inbox_items SET resolved_by = ?2 WHERE id = ?1",
        params![item, r#"{"kind":"system","component":"engine"}"#],
    )
    .unwrap();
    drop(c);

    let applied = am_engine::gate::apply_resolution(&r.p.store.writer(), &r.reader(), &item);
    assert!(applied.is_err(), "{applied:?}");
    let went = r.go_on(&waiting.run_id).await;
    assert!(
        !matches!(&went, Ok(o) if o.status == "succeeded"),
        "{went:?}"
    );
    assert_eq!((r.zero.calls(), r.one.calls()), (0, 0));
    assert!(journal(&r.p.db).entries("question.applied").is_empty());
}

/// Row 13 at the engine: an open Question is no decision: `continue_run`
/// leaves the run waiting and writes nothing.
#[tokio::test]
async fn an_open_question_is_no_decision() {
    let r = rig(loaded(65536), false);
    let waiting = r.start().await;
    let before = journal(&r.p.db).audit.len();
    let still = r.go_on(&waiting.run_id).await.unwrap();
    assert_eq!(still.status, "waiting_human");
    assert_eq!(journal(&r.p.db).audit.len(), before, "nothing written");
    assert_eq!(r.one.calls(), 0);
}

// ------------------------------------------------------------------ once

/// Row 19: an explicit apply, then `continue_run`, then both again: one
/// marker, one input, one fallback call, the note once in it.
#[tokio::test]
async fn the_answer_is_applied_once() {
    let r = rig(loaded(65536), false);
    let waiting = r.start().await;
    let item = waiting.item.clone().unwrap();
    r.answer(&item, QuestionChoice::UseFallback, Some(NOTE));
    let applied =
        am_engine::gate::apply_resolution(&r.p.store.writer(), &r.reader(), &item).unwrap();
    assert_eq!(applied.choice, Some(QuestionChoice::UseFallback));
    let again = am_engine::gate::apply_resolution(&r.p.store.writer(), &r.reader(), &item);
    if let Err(e) = &again {
        assert!(e.to_string().contains("applied already"), "{e}");
    }
    // Review round 1, C3 (manager-approved): an applied answer is not
    // continued by `continue_run`; 3.9's resume goes on with it.
    assert!(
        r.go_on(&waiting.run_id).await.is_err(),
        "applied: resume, not continue"
    );
    let outcome = am_engine::resume::resume_run(
        &r.p.store,
        &waiting.run_id,
        &r.plan,
        CancellationToken::new(),
        owner(),
    )
    .await
    .unwrap()
    .outcome;
    assert_eq!(outcome.status, "succeeded");
    assert!(r.go_on(&waiting.run_id).await.is_err(), "the run finished");
    assert_eq!(r.one.calls(), 1);
    let j = journal(&r.p.db);
    assert_eq!(j.entries("question.applied").len(), 1);
    let work = j.attempt("work", 1);
    assert_eq!(
        j.inputs[&work.id]
            .iter()
            .filter(|i| i.kind == "question_answer")
            .count(),
        1
    );
    let notes: usize = r.one.requests()[0]
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter(|p| matches!(p, Part::Trusted(t) if t.text() == NOTE))
        .count();
    assert_eq!(notes, 1);
}

// ------------------------------------------------------------------ taint, canaries

/// Row 24: a tainted attempt's Question is tainted; the answer is clean
/// owner text but the attempt stays tainted, and the fallback request still
/// fences the poisoned input.
#[tokio::test]
async fn a_tainted_attempt_stays_tainted_after_the_answer() {
    let r = rig(loaded(65536), true);
    let waiting = r.start().await;
    let item = waiting.item.clone().unwrap();
    assert_eq!(
        r.reader().inbox_item(&item).unwrap().unwrap().taint,
        Taint::Tainted
    );
    r.answer(&item, QuestionChoice::UseFallback, Some(NOTE));
    let outcome = r.go_on(&waiting.run_id).await.unwrap();
    assert_eq!(outcome.status, "succeeded");
    let j = journal(&r.p.db);
    assert_eq!(
        j.attempt("work", 1).taint,
        Taint::Tainted,
        "taint never clears"
    );
    let req = &r.one.requests()[0];
    let fenced = carriers(req, POISON);
    assert!(!fenced.is_empty());
    assert!(
        fenced.iter().all(|p| matches!(p, Part::Untrusted(_))),
        "{fenced:#?}"
    );
    assert_eq!(trusted(req).len(), 1, "the note, and only it, is trusted");
    let calls = j.calls_of(&j.attempt("work", 1).id);
    let reserved = j.entries("model_call.reserved");
    assert!(
        reserved
            .iter()
            .any(|e| e["target"] == calls[0].id.as_str() && audited_tainted(&e["args"]["taint"])),
        "the fallback call goes out tainted"
    );
}

/// Row 25: the input's canary is in no Question, audit entry or event; the
/// note's canary is only on the item and in the fallback's trusted part.
#[tokio::test]
async fn canaries_stay_where_they_belong() {
    let r = rig(loaded(65536), false);
    let waiting = r.start().await;
    let item = waiting.item.clone().unwrap();
    let q = r.reader().inbox_item(&item).unwrap().unwrap();
    assert!(!q.title.contains(INPUT_CANARY) && !q.body.words().contains(INPUT_CANARY));
    r.answer(&item, QuestionChoice::UseFallback, Some(NOTE_CANARY));
    r.go_on(&waiting.run_id).await.unwrap();
    let j = journal(&r.p.db);
    let audit = serde_json::to_string(&j.audit).unwrap();
    assert!(!audit.contains(INPUT_CANARY));
    assert!(!audit.contains(NOTE_CANARY));
    for i in &j.items {
        assert!(!i.title.contains(NOTE_CANARY) && !i.body.words().contains(NOTE_CANARY));
    }
    for inputs in j.inputs.values() {
        assert!(inputs.iter().all(|i| !i.label.contains(NOTE_CANARY)));
    }
    let carried = carriers(&r.one.requests()[0], NOTE_CANARY);
    assert_eq!(carried.len(), 1);
    assert!(matches!(carried[0], Part::Trusted(_)));
}

// ------------------------------------------------------------------ nothing cut, wall clock

/// Row 31: every journaled prompt part of the attempt equals its source
/// byte for byte, and the fallback's fenced input is the whole input.
#[tokio::test]
async fn nothing_is_cut() {
    let r = rig(loaded(65536), false);
    let waiting = r.start().await;
    r.answer(
        waiting.item.as_deref().unwrap(),
        QuestionChoice::UseFallback,
        None,
    );
    r.go_on(&waiting.run_id).await.unwrap();
    let j = journal(&r.p.db);
    let work = j.attempt("work", 1);
    let page = j.prompt[&work.id]
        .iter()
        .find(|p| p.label == "test:big-page")
        .expect("journaled");
    assert_eq!(page.text.as_deref(), Some(big_text().as_str()));
    let fenced = carriers(&r.one.requests()[0], INPUT_CANARY);
    assert_eq!(fenced.len(), 1);
    assert_eq!(part_text(&fenced[0]), big_text());
}

/// Row 32: the attempt waits two hours (FakeClock) before the answer; the
/// wait is not counted against its 10-minute wall clock.
#[tokio::test]
async fn the_wait_does_not_count_against_the_wall_clock() {
    let mut r = rig(loaded(65536), false);
    let clock = am_testkit::FakeClock::at(CLOCK);
    r.plan.clock = clock.clone();
    let waiting = r.start().await;
    clock.advance(jiff::SignedDuration::from_hours(2));
    r.answer(
        waiting.item.as_deref().unwrap(),
        QuestionChoice::UseFallback,
        None,
    );
    let outcome = r.go_on(&waiting.run_id).await.unwrap();
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(r.one.calls(), 1);
}

/// Review round 1, S5: the owner's note is recorded in the prompt journal
/// of the first call after it is applied: one `trusted` part labelled
/// `answer:work@1` under that call's sequence, holding no text (the note is
/// stored once, on its item, AD-43), and on no later call.
#[tokio::test]
async fn the_note_is_journaled_with_the_first_call_after_it() {
    let r = rig(loaded(65536), false);
    let waiting = r.start().await;
    r.answer(
        waiting.item.as_deref().unwrap(),
        QuestionChoice::UseFallback,
        Some(NOTE_CANARY),
    );
    let outcome = r.go_on(&waiting.run_id).await.unwrap();
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&r.p.db);
    let work = j.attempt("work", 1);
    let call = &j.calls_of(&work.id)[0];
    let parts: Vec<_> = j.prompt[&work.id]
        .iter()
        .filter(|p| p.label == "answer:work@1")
        .collect();
    assert_eq!(parts.len(), 1, "{parts:#?}");
    assert_eq!(parts[0].call_seq, call.call_seq);
    assert_eq!(parts[0].kind, am_store::PromptKind::Trusted);
    assert_eq!(parts[0].taint, Taint::Clean);
    assert_eq!(parts[0].text, None, "the note stays on its item");
    let c = Connection::open(&r.p.db).unwrap();
    let copies: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM prompt_parts WHERE text LIKE ?1",
            params![format!("%{NOTE_CANARY}%")],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(copies, 0);
}
