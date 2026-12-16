//! Epic 4 story 23, "Every step is told today's date", at the engine
//! (AD-27 Today line, amended 2026-12-05; matrix rows 1, 1b, 3, 4, 6, 6b
//! and 6c).
//!
//! - Every step attempt's request (a plain step, a fan-out branch, a
//!   fan-in, an AI review) carries exactly one system part whose text is
//!   `Today is <YYYY-MM-DD> (<IANA zone>, UTC<±HH:MM>).`, as its last system
//!   part (the step instruction follows, first in the user message). Its
//!   journal row is slot `today`, kind instruction, label `Today`, taint 0,
//!   with the line as its text.
//! - A repair call reuses the attempt's system parts (the same one line);
//!   its own journaled parts are only `reply` and `repair`.
//! - The date is the run clock's instant at the attempt's start, in the
//!   company zone (`RunPlan.money.timezone`); `started_at` is that instant
//!   (milliseconds), never the writer's clock. A new attempt (a loop-back,
//!   a review return, a step after a resume) reads the clock anew.
//! - Resume re-assembles at the journaled `started_at`: the re-sent
//!   request keeps the original date; an attempt journaled with no `today`
//!   part resumes with none; a resumed AI review whose check fails, or
//!   whose `started_at` cannot be read, fails its gate with code `resume`.
//!
//! Generic ids only (AD-23). FakeLlm and FakeClock; no network. Written
//! before the Today line exists (tests first, 2026-12-05).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/fanout.rs"]
mod fanout;

#[path = "support/review.rs"]
mod review;

#[path = "support/resume.rs"]
mod resume_rig;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, ChatRequest, Clock, EventSink, Instruction, LlmProvider,
    ModelCapabilities, Part, ProviderError, Taint,
};
use am_engine::run::{RunPlan, StepPlan};
use am_store::{
    AttemptWrites, NewPromptPart, PromptKind, PromptPartRow, PromptSlot, Store, WriteCommand,
};
use am_testkit::{FakeClock, FakeLlm, ScriptedTurn};
use handoff::drive;
use review::{
    PRODUCER, ai_flow, approve, drafts, returned, review_key, reviews_of, says_in_turn, verdicts,
};
use support::*;

/// The company zone of these runs.
const ZONE: &str = "Asia/Kolkata";

/// The run clock's first instant: 15:30 in Kolkata on 2026-11-24.
const T0: &str = "2026-11-24T10:00:00Z";
/// The same instant as the journal writes it (milliseconds).
const T0_MS: &str = "2026-11-24T10:00:00.000Z";
/// After midnight in Kolkata (00:30 on 2026-11-25), still 2026-11-24 in UTC.
const T1: &str = "2026-11-24T19:00:00Z";
const T1_MS: &str = "2026-11-24T19:00:00.000Z";

/// The line at [`T0`] in [`ZONE`].
const LINE_T0: &str = "Today is 2026-11-24 (Asia/Kolkata, UTC+05:30).";
/// The line at [`T1`] in [`ZONE`].
const LINE_T1: &str = "Today is 2026-11-25 (Asia/Kolkata, UTC+05:30).";

fn zone() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::get(ZONE).unwrap()
}

/// `base` on `clock`, in [`ZONE`].
fn in_zone(base: RunPlan, clock: &Arc<FakeClock>) -> RunPlan {
    let mut money = base.money.clone();
    money.timezone = zone();
    RunPlan {
        clock: clock.clone(),
        money,
        ..base
    }
}

/// The store writer's clock follows `clock` (the resume tests: the journal's
/// times and the attempt's `started_at` on one clock).
fn writer_follows(clock: &Arc<FakeClock>) {
    let c = clock.clone();
    am_store::testing::set_writer_clock(Some(Box::new(move || c.now())));
}

/// The system parts of `request` that are a Today line.
fn today_lines(request: &ChatRequest) -> Vec<String> {
    request
        .system
        .iter()
        .map(|i| i.text().to_string())
        .filter(|t| t.starts_with("Today is "))
        .collect()
}

/// Row 1 on a request: exactly one Today system part, `line`, the last
/// system part; the step instruction (first user part) follows it; no
/// other part of the request is a Today line.
fn assert_one_today(request: &ChatRequest, line: &str, what: &str) {
    assert_eq!(
        today_lines(request),
        [line],
        "{what}: {:#?}",
        request.system
    );
    assert_eq!(
        request.system.last().map(|i| i.text()),
        Some(line),
        "{what}: the Today line is the last system part"
    );
    for m in &request.messages {
        for p in &m.parts {
            if let Part::Instruction(i) = p {
                assert!(
                    !i.text().starts_with("Today is "),
                    "{what}: no Today line outside the system parts: {p:?}"
                );
            }
        }
    }
}

/// Row 1 on the journal: the attempt's own prompt (`call_seq` 0) holds
/// exactly one `today` row, `line`, kind instruction, label `Today`, taint
/// 0, right before the first `step` row and after every other system row.
fn assert_today_row(j: &Journal, step_run_id: &str, line: &str, what: &str) {
    let own: Vec<PromptPartRow> = j
        .parts_of(step_run_id)
        .into_iter()
        .filter(|p| p.call_seq == 0)
        .collect();
    let todays: Vec<&PromptPartRow> = own.iter().filter(|p| p.slot == PromptSlot::Today).collect();
    assert_eq!(todays.len(), 1, "{what}: {own:#?}");
    let t = todays[0];
    assert_eq!(
        (t.kind, t.label.as_str(), t.taint, t.text.as_deref()),
        (PromptKind::Instruction, "Today", Taint::Clean, Some(line)),
        "{what}"
    );
    let at = own
        .iter()
        .position(|p| p.slot == PromptSlot::Today)
        .unwrap();
    let step_at = own
        .iter()
        .position(|p| p.slot == PromptSlot::Step)
        .expect("a step row");
    assert_eq!(at + 1, step_at, "{what}: right before the step instruction");
    for p in &own[..at] {
        assert_eq!(p.kind, PromptKind::Instruction, "{what}: {p:?}");
    }
    assert!(
        own.iter()
            .all(|p| p.slot == PromptSlot::Today || p.label != "Today"),
        "{what}: no other part is labelled Today"
    );
}

/// A provider that moves `clock` to `to` when its `at`-th call (1-based)
/// starts, then plays its `FakeLlm`'s next turn (a clock that crosses
/// midnight during a step's call).
struct Tick {
    llm: Arc<FakeLlm>,
    clock: Arc<FakeClock>,
    at: usize,
    to: &'static str,
    calls: Mutex<usize>,
}

impl Tick {
    fn new(llm: Arc<FakeLlm>, clock: &Arc<FakeClock>, at: usize, to: &'static str) -> Arc<Tick> {
        Arc::new(Tick {
            llm,
            clock: clock.clone(),
            at,
            to,
            calls: Mutex::new(0),
        })
    }
}

impl LlmProvider for Tick {
    fn reports_off_this_mac(&self, model: &str) -> bool {
        self.llm.reports_off_this_mac(model)
    }
    fn account_id(&self) -> String {
        self.llm.account_id()
    }
    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.llm.capabilities(model)
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        self.llm.check_file_parts(request)
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let mut n = self.calls.lock().unwrap();
        *n += 1;
        if *n == self.at {
            self.clock.set(self.to);
        }
        self.llm.stream(request, cancel, sink)
    }
}

fn fresh_db() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    (dir, db)
}

// ------------------------------------------------------------ rows 1 and 3

/// Rows 1 and 3: a plain step whose seat fills every system slot carries
/// one Today line in its zone, last of its system parts (after the saved
/// links), before the step instruction; the journal row matches; the
/// attempt stays clean; `started_at` is the run clock's instant.
#[tokio::test]
async fn a_plain_step_is_told_the_date_in_the_company_zone() {
    let p = project();
    let clock = FakeClock::at(T0);
    let llm = texts(&["done"]);
    let prompt = am_engine::prompt::StepPrompt::default()
        .with_goal(labelled("Goal", "keep it plain"))
        .with_memory("m1", labelled("Memory:m1", "a memory"))
        .with_saved_links(labelled(
            "Saved links",
            &am_engine::prompt::link_list(&[(
                "Home".to_string(),
                "https://example.org/".to_string(),
            )]),
        ));
    let plan = in_zone(
        plan(vec![with_prompt(step("one", llm.clone()), prompt)]),
        &clock,
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "succeeded", "{out:?}");
    let request = llm.requests()[0].clone();
    assert_one_today(&request, LINE_T0, "plain step");
    assert!(
        request.system[request.system.len() - 2]
            .text()
            .contains("https://example.org/"),
        "the saved links come right before it: {:#?}",
        request.system
    );
    assert!(
        matches!(&user_parts(&request)[0], Part::Instruction(i) if i.text() == instruction_of("one")),
        "the step instruction follows, first in the user message"
    );
    let j = journal(&p.db);
    let row = j.attempt("one", 1);
    assert_today_row(&j, &row.id, LINE_T0, "plain step");
    assert_eq!(
        j.labels_of(&row.id),
        [
            "Role instructions",
            "Goal",
            "Memory:m1",
            "Saved links",
            "Today",
            "Step instruction"
        ]
    );
    assert_eq!(row.taint, Taint::Clean, "the Today line never taints");
    assert_eq!(row.started_at.as_deref(), Some(T0_MS));
}

/// Row 3 via the engine: the zone of the run (`RunPlan.money.timezone`)
/// decides the date and the offset. The same instant in UTC is still the
/// day before in New York, and UTC is written `UTC+00:00`.
#[tokio::test]
async fn the_zone_of_the_run_decides_the_date() {
    for (zone_name, instant, line) in [
        (
            "America/New_York",
            "2026-12-05T03:00:00Z",
            "Today is 2026-12-04 (America/New_York, UTC-05:00).",
        ),
        (
            "Asia/Kolkata",
            "2026-12-05T20:00:00Z",
            "Today is 2026-12-06 (Asia/Kolkata, UTC+05:30).",
        ),
        (
            "UTC",
            "2026-12-05T06:30:00Z",
            "Today is 2026-12-05 (UTC, UTC+00:00).",
        ),
    ] {
        let p = project();
        let llm = texts(&["done"]);
        let mut plan = plan(vec![step("one", llm.clone())]);
        plan.clock = FakeClock::at(instant);
        plan.money.timezone = jiff::tz::TimeZone::get(zone_name).unwrap();

        let out = drive(&p.store, &plan).await;

        assert_eq!(out.status, "succeeded", "{zone_name}: {out:?}");
        assert_one_today(&llm.requests()[0], line, zone_name);
        let j = journal(&p.db);
        assert_today_row(&j, &j.attempt("one", 1).id, line, zone_name);
    }
}

/// Review round 1 (story 4.23): a run zone with no IANA name (a fixed
/// offset) is never stated as a fallback: the step does not start, no
/// model call is made, and the run's reason says why in words with the
/// zone's offset.
#[tokio::test]
async fn a_zone_with_no_name_fails_the_step_before_any_call() {
    let p = project();
    let llm = texts(&["done"]);
    let mut plan = plan(vec![step("one", llm.clone())]);
    plan.clock = FakeClock::at("2026-12-05T06:30:00Z");
    plan.money.timezone =
        jiff::tz::TimeZone::fixed(jiff::tz::Offset::from_seconds(5 * 3600 + 1800).unwrap());

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "failed", "{out:?}");
    let reason = out.reason.clone().unwrap_or_default();
    assert!(reason.contains("no IANA name"), "{reason}");
    assert!(reason.contains("UTC+05:30"), "{reason}");
    assert!(!reason.contains("TimeZone("), "{reason}");
    assert!(llm.requests().is_empty(), "no model call");
    let j = journal(&p.db);
    assert_eq!(
        j.attempt("one", 1).status,
        "queued",
        "the attempt never started"
    );
}

/// Row 1: a plain step, each fan-out branch and the fan-in each carry the
/// one Today line, and journal it.
#[tokio::test]
async fn a_fan_out_branch_and_its_fan_in_are_told_the_date() {
    let p = project();
    let clock = FakeClock::at(T0);
    let first = fanout::answers(fanout::FIRST_SAYS);
    let models: Vec<Arc<FakeLlm>> = fanout::SEATS
        .iter()
        .map(|s| fanout::answers(&fanout::says(s)))
        .collect();
    let gather = fanout::answers(fanout::GATHERED);
    let mut base = fanout::three(
        [models[0].clone(), models[1].clone(), models[2].clone()],
        fanout::all(&fanout::SEATS),
        gather.clone(),
    );
    base.steps[0] = step(fanout::FIRST, first.clone());
    let plan = in_zone(base, &clock);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "succeeded", "{out:?}");
    assert_one_today(&first.requests()[0], LINE_T0, "plain step");
    for (seat, model) in fanout::SEATS.iter().zip(&models) {
        assert_one_today(&model.requests()[0], LINE_T0, seat);
    }
    assert_one_today(&gather.requests()[0], LINE_T0, "fan-in");
    let j = journal(&p.db);
    assert_today_row(&j, &j.attempt(fanout::FIRST, 1).id, LINE_T0, "plain step");
    for seat in fanout::SEATS {
        assert_today_row(&j, &fanout::branch_row(&j, seat).id, LINE_T0, seat);
    }
    assert_today_row(&j, &fanout::gather_row(&j).id, LINE_T0, "fan-in");
}

/// Row 1: an AI review's request carries the one Today line and journals
/// it, as the step it reviews does.
#[tokio::test]
async fn an_ai_review_is_told_the_date() {
    let p = project();
    let clock = FakeClock::at(T0);
    let producer = drafts();
    let checker = says_in_turn(&[approve()]);
    let plan = in_zone(ai_flow(producer.clone(), checker.clone(), 2), &clock);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    assert_one_today(&producer.requests()[0], LINE_T0, "producer");
    assert_one_today(&checker.requests()[0], LINE_T0, "review");
    let j = journal(&p.db);
    assert_today_row(&j, &j.attempt(PRODUCER, 1).id, LINE_T0, "producer");
    let review = &reviews_of(&j, PRODUCER)[0];
    assert_today_row(&j, &review.id, LINE_T0, "review");
    assert_eq!(review.started_at.as_deref(), Some(T0_MS));
}

// ------------------------------------------------------------ row 1b

/// The repair call's own journaled parts (`call_seq` > 0).
fn repair_rows(j: &Journal, step_run_id: &str) -> Vec<PromptPartRow> {
    j.parts_of(step_run_id)
        .into_iter()
        .filter(|p| p.call_seq > 0)
        .collect()
}

/// Row 1b: a step's schema repair and a review's repair each still carry
/// exactly one Today system part (the attempt's own); the repair's own
/// journaled parts are only its `reply` and its `repair`.
#[tokio::test]
async fn a_repair_carries_the_same_one_line_and_journals_none() {
    // A step.
    let p = project();
    let clock = FakeClock::at(T0);
    let llm = texts(&["plain prose, not the schema", r#"{"line":"ok"}"#]);
    let plan = in_zone(
        plan(vec![with_schema(step("write", llm.clone()), line_schema())]),
        &clock,
    );
    let out = drive(&p.store, &plan).await;
    assert_eq!(out.status, "succeeded", "{out:?}");
    let requests = llm.requests();
    assert_eq!(requests.len(), 2, "the turn and its repair");
    assert_one_today(&requests[0], LINE_T0, "turn");
    assert_one_today(&requests[1], LINE_T0, "repair");
    assert_eq!(
        requests[1].system, requests[0].system,
        "the same system parts"
    );
    let j = journal(&p.db);
    let id = j.attempt("write", 1).id;
    assert_today_row(&j, &id, LINE_T0, "step");
    let own = repair_rows(&j, &id);
    assert_eq!(
        own.iter().map(|p| p.slot).collect::<Vec<_>>(),
        [PromptSlot::Reply, PromptSlot::Repair],
        "{own:#?}"
    );

    // A review.
    let p = project();
    let clock = FakeClock::at(T0);
    let checker = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("this is not a verdict"),
        ScriptedTurn::text(approve()),
    ]));
    let plan = in_zone(ai_flow(drafts(), checker.clone(), 2), &clock);
    let out = drive(&p.store, &plan).await;
    assert_eq!(out.status, "waiting_human", "{out:?}");
    let requests = checker.requests();
    assert_eq!(requests.len(), 2, "the review and its repair");
    assert_one_today(&requests[0], LINE_T0, "review turn");
    assert_one_today(&requests[1], LINE_T0, "review repair");
    let j = journal(&p.db);
    let review = &reviews_of(&j, PRODUCER)[0];
    assert_today_row(&j, &review.id, LINE_T0, "review");
    assert_eq!(
        repair_rows(&j, &review.id)
            .iter()
            .map(|p| p.slot)
            .collect::<Vec<_>>(),
        [PromptSlot::Reply, PromptSlot::Repair]
    );
}

// ------------------------------------------------------------ row 4

/// Row 4, loop-back: the clock crosses midnight in the zone during the
/// checker's first call; the producer's new attempt and the checker's new
/// attempt are told the new date. Each attempt's line is the date of its
/// own `started_at` in the zone, and `started_at` is the run clock's
/// instant, not the writer's clock.
#[tokio::test]
async fn a_loop_back_after_midnight_is_told_the_new_date() {
    let p = project();
    let clock = FakeClock::at(T0);
    let draft = texts(&["version one", "version two"]);
    let check = Tick::new(
        texts(&[r#"{"reasons":["tighten it"]}"#, r#"{"reasons":[]}"#]),
        &clock,
        1,
        T1,
    );
    let plan = in_zone(
        plan(vec![
            step("draft", draft.clone()),
            looping("check", check.clone(), "draft", 1),
        ]),
        &clock,
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "succeeded", "{out:?}");
    let j = journal(&p.db);
    for (key, n, line, started) in [
        ("draft", 1, LINE_T0, T0_MS),
        ("check", 1, LINE_T0, T0_MS),
        ("draft", 2, LINE_T1, T1_MS),
        ("check", 2, LINE_T1, T1_MS),
    ] {
        let row = j.attempt(key, n);
        let what = format!("{key}@{n}");
        assert_today_row(&j, &row.id, line, &what);
        assert_eq!(row.started_at.as_deref(), Some(started), "{what}");
    }
    let drafts = draft.requests();
    assert_one_today(&drafts[0], LINE_T0, "draft@1");
    assert_one_today(&drafts[1], LINE_T1, "draft@2");
    for row in &j.steps {
        let started: jiff::Timestamp = row.started_at.as_deref().unwrap().parse().unwrap();
        let line = am_domain::today::today_line(started, &zone()).unwrap();
        let own = j
            .parts_of(&row.id)
            .into_iter()
            .find(|p| p.slot == PromptSlot::Today)
            .unwrap();
        assert_eq!(own.text.as_deref(), Some(line.text()), "{}", row.step_key);
    }
}

/// Row 4, review return: the clock crosses midnight during the reviewer's
/// first call (a return); the producer's new attempt and the next review
/// are told the new date.
#[tokio::test]
async fn a_review_return_after_midnight_is_told_the_new_date() {
    let p = project();
    let clock = FakeClock::at(T0);
    let producer = drafts();
    let checker = Tick::new(
        says_in_turn(&[returned("lead with the decision"), approve()]),
        &clock,
        1,
        T1,
    );
    let plan = in_zone(ai_flow(producer.clone(), checker.clone(), 1), &clock);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    let reviews = reviews_of(&j, PRODUCER);
    assert_eq!(reviews.len(), 2, "{:#?}", j.shape());
    assert_today_row(&j, &j.attempt(PRODUCER, 1).id, LINE_T0, "producer@1");
    assert_today_row(&j, &reviews[0].id, LINE_T0, "review@1");
    assert_today_row(&j, &j.attempt(PRODUCER, 2).id, LINE_T1, "producer@2");
    assert_today_row(&j, &reviews[1].id, LINE_T1, "review@2");
    assert_eq!(j.attempt(PRODUCER, 2).started_at.as_deref(), Some(T1_MS));
    assert_one_today(&producer.requests()[1], LINE_T1, "producer@2");
}

// ------------------------------------------------------------ rows 6, 6b, 6c

/// `draft` then `check`, both on texts, in the zone, on `clock`.
fn two_texts(clock: &Arc<FakeClock>, draft: Arc<FakeLlm>, check: Arc<FakeLlm>) -> RunPlan {
    in_zone(
        plan(vec![step("draft", draft), step("check", check)]),
        clock,
    )
}

/// Rows 6 and 6c: killed after `draft` started (its prompt journaled, no
/// call); the clock passes midnight; resumed: the re-sent request keeps the
/// original date (the check part by part passes), no second Today row is
/// journaled, `started_at` is unchanged; the next attempt (`check`) is a
/// new one and is told the new date.
#[tokio::test]
async fn a_resumed_step_keeps_its_date_and_the_next_step_gets_the_new_one() {
    let (_dir, db) = fresh_db();
    let clock = FakeClock::at(T0);
    writer_follows(&clock);
    let run = resume_rig::kill_when(
        &db,
        &two_texts(&clock, texts(&["one"]), texts(&["two"])),
        None,
        |r| {
            resume_rig::step_is(r, "draft", "running")
                && resume_rig::calls_of_step(r, "draft").is_empty()
        },
    )
    .await;
    let before = journal(&db);
    let draft_before = before.attempt("draft", 1);
    assert_today_row(&before, &draft_before.id, LINE_T0, "draft before");

    clock.set(T1);
    let draft = texts(&["one"]);
    let check = texts(&["two"]);
    let done =
        resume_rig::resumed(&db, &run, &two_texts(&clock, draft.clone(), check.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert_one_today(&draft.requests()[0], LINE_T0, "resumed draft");
    let j = journal(&db);
    let after = j.attempt("draft", 1);
    assert_eq!(after.started_at, draft_before.started_at, "started_at kept");
    assert_eq!(
        j.parts_of(&after.id)
            .into_iter()
            .filter(|p| p.call_seq == 0)
            .collect::<Vec<_>>(),
        before
            .parts_of(&draft_before.id)
            .into_iter()
            .filter(|p| p.call_seq == 0)
            .collect::<Vec<_>>(),
        "the prompt is not journaled twice"
    );
    // Row 6c.
    assert_one_today(&check.requests()[0], LINE_T1, "the next attempt");
    let next = j.attempt("check", 1);
    assert_today_row(&j, &next.id, LINE_T1, "the next attempt");
    assert_eq!(next.started_at.as_deref(), Some(T1_MS));
}

/// Row 6b: an attempt journaled with no `today` part (a start from before
/// the slot) resumes with no Today line, and its check passes; the next
/// attempt is told the date.
#[tokio::test]
async fn an_attempt_journaled_without_a_today_part_resumes_without_one() {
    let (_dir, db) = fresh_db();
    let clock = FakeClock::at(T0);
    writer_follows(&clock);
    let store = Store::open(&db).unwrap();
    let run = am_store::new_id();
    let w = store.writer();
    w.exec(
        engine(),
        WriteCommand::CreateRun {
            run_id: run.clone(),
            workflow: "wf".into(),
            origin: "manual".into(),
            steps: vec!["draft".into(), "check".into()],
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![],
        },
    )
    .unwrap();
    let draft_id = store.reader().unwrap().steps(&run).unwrap()[0].id.clone();
    let instruction = |slot: PromptSlot, label: &str, text: String| NewPromptPart {
        slot,
        kind: PromptKind::Instruction,
        label: label.into(),
        taint: Taint::Clean,
        text: Some(text),
    };
    w.exec(
        engine(),
        WriteCommand::StartAttempt {
            step_run_id: draft_id.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![
                instruction(
                    PromptSlot::Role,
                    "Role instructions",
                    "You are the seat of step draft.".into(),
                ),
                instruction(
                    PromptSlot::Step,
                    "Step instruction",
                    instruction_of("draft"),
                ),
            ],
            writes: AttemptWrites {
                seat: "seat-draft".into(),
                table: None,
                document: None,
            },
            started_at: T0.parse().unwrap(),
        },
    )
    .unwrap();
    drop(store);

    clock.set(T1);
    let draft = texts(&["one"]);
    let check = texts(&["two"]);
    let done =
        resume_rig::resumed(&db, &run, &two_texts(&clock, draft.clone(), check.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    let sent = draft.requests();
    assert_eq!(sent.len(), 1);
    assert!(today_lines(&sent[0]).is_empty(), "{:#?}", sent[0].system);
    assert_eq!(sent[0].system.len(), 1, "the role alone, as journaled");
    let j = journal(&db);
    assert!(
        j.parts_of(&draft_id)
            .iter()
            .all(|p| p.slot != PromptSlot::Today),
        "no Today row was added"
    );
    assert_one_today(&check.requests()[0], LINE_T1, "the next attempt");
    assert_today_row(&j, &j.attempt("check", 1).id, LINE_T1, "the next attempt");
}

/// Kills an AI-reviewed run right after its review attempt started (no
/// review call yet). Returns the run's id.
async fn kill_at_the_review(db: &Path, plan: &RunPlan) -> String {
    let key = review_key(PRODUCER);
    resume_rig::kill_when(db, plan, None, move |r| {
        resume_rig::step_is(r, &key, "running") && resume_rig::calls_of_step(r, &key).is_empty()
    })
    .await
}

/// Row 6, a killed AI review: resumed after midnight, its request keeps
/// the original date and the review goes on.
#[tokio::test]
async fn a_resumed_review_keeps_its_date() {
    let (_dir, db) = fresh_db();
    let clock = FakeClock::at(T0);
    writer_follows(&clock);
    let run = kill_at_the_review(
        &db,
        &in_zone(ai_flow(drafts(), says_in_turn(&[approve()]), 2), &clock),
    )
    .await;

    clock.set(T1);
    let checker = says_in_turn(&[approve()]);
    let done = resume_rig::resumed(
        &db,
        &run,
        &in_zone(ai_flow(drafts(), checker.clone(), 2), &clock),
    )
    .await;

    assert_eq!(done.outcome.status, "waiting_human", "{:?}", done.outcome);
    assert_eq!(checker.calls(), 1);
    assert_one_today(&checker.requests()[0], LINE_T0, "resumed review");
    let j = journal(&db);
    let reviews = reviews_of(&j, PRODUCER);
    assert_eq!(reviews.len(), 1);
    assert_today_row(&j, &reviews[0].id, LINE_T0, "resumed review");
    assert_eq!(reviews[0].started_at.as_deref(), Some(T0_MS));
}

/// Row 6, a resumed review whose re-assembled prompt is not the journaled
/// one: the gate fails through the review's failure, code `resume`, in
/// words naming the prompt; no call is made.
#[tokio::test]
async fn a_resumed_review_whose_prompt_differs_fails_with_code_resume() {
    let (_dir, db) = fresh_db();
    let clock = FakeClock::at(T0);
    writer_follows(&clock);
    let run = kill_at_the_review(
        &db,
        &in_zone(ai_flow(drafts(), says_in_turn(&[approve()]), 2), &clock),
    )
    .await;

    let checker = says_in_turn(&[approve()]);
    let mut changed = in_zone(ai_flow(drafts(), checker.clone(), 2), &clock);
    let reviewer: &mut StepPlan = changed.reviews[0].reviewer.as_mut().unwrap();
    reviewer.instruction = Instruction::authored("Review something else.");
    let done = resume_rig::resumed(&db, &run, &changed).await;

    assert_eq!(done.outcome.status, "failed", "{:?}", done.outcome);
    assert_eq!(checker.calls(), 0, "no call");
    let reason = done.outcome.reason.clone().unwrap_or_default();
    assert!(reason.contains("prompt"), "names the prompt: {reason}");
    let v = verdicts(&db, &run);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].code.as_deref(), Some("resume"), "{v:#?}");
}

/// Row 6, a resumed review whose `started_at` cannot be read: it fails the
/// same way, code `resume`, and no call is made.
#[tokio::test]
async fn a_resumed_review_with_no_readable_start_fails_with_code_resume() {
    let (_dir, db) = fresh_db();
    let clock = FakeClock::at(T0);
    writer_follows(&clock);
    let run = kill_at_the_review(
        &db,
        &in_zone(ai_flow(drafts(), says_in_turn(&[approve()]), 2), &clock),
    )
    .await;
    let review_id = reviews_of(&journal(&db), PRODUCER)[0].id.clone();
    // The store's own trigger keeps a start time set once, so the damage
    // is done by hand around it (the trigger is made again as it was).
    let conn = rusqlite::Connection::open(&db).unwrap();
    let set_once: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = 'step_runs_started_at_set_once'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    conn.execute("DROP TRIGGER step_runs_started_at_set_once", [])
        .unwrap();
    conn.execute(
        "UPDATE step_runs SET started_at = 'not a time' WHERE id = ?1",
        [&review_id],
    )
    .unwrap();
    conn.execute(&set_once, []).unwrap();
    drop(conn);

    let checker = says_in_turn(&[approve()]);
    let done = resume_rig::resumed(
        &db,
        &run,
        &in_zone(ai_flow(drafts(), checker.clone(), 2), &clock),
    )
    .await;

    assert_eq!(done.outcome.status, "failed", "{:?}", done.outcome);
    assert_eq!(checker.calls(), 0, "no call");
    let v = verdicts(&db, &run);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].code.as_deref(), Some("resume"), "{v:#?}");
}
