//! Epic 4 story 1, DR-241 (ticket verify (6); plan matrix row
//! "Interrupted"; owner answer (3); AD-8, AD-18 as amended 2026-12-12): the
//! workflow's previous run was killed mid-step, so it is unfinished, not
//! queued, not waiting on a person and driven by no process. The next fire
//! starts nothing and resumes nothing; it logs and audits the skip and
//! raises one Failure item (kind proposed, owner to confirm) on the run's
//! latest step run, naming the schedule in words, the run, `agentic
//! resume` and `agentic stop` (which stops everything and is undone by its
//! release command). A second skipped fire for the same run is logged and
//! audited only: the store keeps one notice per (trigger, run). Resolving
//! the notice moves nothing; the run stays interrupted until a person's
//! resume.
//!
//! Kills are in process (`support/resume.rs`). API pinned in
//! `support/schedule.rs`. FakeClock and FakeLlm only. Written before the
//! loop exists (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/resume.rs"]
mod resume_rig;

#[path = "support/schedule.rs"]
mod schedule;

use am_domain::{Decision, HumanActor, InboxKind, REVIEWER_HAT, Taint};
use am_store::{InboxItemRow, NewInboxItem, Reader, WriteCommand};
use am_testkit::FakeClock;
use resume_rig::{Brain, step_is, two_step};
use schedule::*;
use support::*;

/// The Failure items of `run`.
fn notices(db: &std::path::Path, run: &str) -> Vec<InboxItemRow> {
    Reader::open(db)
        .unwrap()
        .inbox_items(run)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect()
}

/// Verify (6) end to end: a kill mid-step; two fires skipped; one notice
/// with the words the owner asked for; nothing resumed or started; the
/// notice resolved by the person moves nothing; the person's resume then
/// finishes the run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fire_skipped_for_an_interrupted_run_raises_one_notice_and_resumes_nothing() {
    let logs = capture();
    let s = shared();
    let brain = Brain::new().arc();
    let killed_plan = two_step(brain.clone());
    let run = resume_rig::kill_when(&s.db, &killed_plan, None, |r| {
        step_is(r, "draft", "running")
    })
    .await;
    let calls_at_kill = brain.calls();
    let steps_at_kill = journal(&s.db).shape();
    let draft = resume_rig::latest(&s.db, "draft");

    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8)]);
    let driver = FakeDriver::new(&s.db).with(two_step(Brain::new().arc()));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    let id = entry(&s.db, WF, 0).id;
    resume_trigger(&s.store, &id, MONDAY);

    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;
    driver.settle();

    assert_eq!(runs_of(&s.db, WF).len(), 1, "no run started");
    assert_eq!(brain.calls(), calls_at_kill, "no call");
    assert_eq!(journal(&s.db).shape(), steps_at_kill, "no step moved");
    let r = Reader::open(&s.db).unwrap().run(&run).unwrap().unwrap();
    assert_eq!(r.status, "running", "still interrupted");
    let skipped = skips(&s.db);
    assert_eq!(skipped.len(), 1, "{skipped:#?}");
    assert_eq!(skipped[0]["target"], id.as_str());
    assert!(names(&skipped[0], &run), "{}", skipped[0]);
    assert!(!skip_lines(&logs, &id).is_empty(), "{}", logs.text());

    let items = notices(&s.db, &run);
    assert_eq!(items.len(), 1, "one notice: {items:#?}");
    let n = &items[0];
    assert_eq!(n.status, "open");
    assert_eq!(
        n.step_run_id.as_deref(),
        Some(&draft.id[..]),
        "on the run's latest step run"
    );
    let words = format!("{}\n{}", n.title, n.body.words());
    for want in [
        "Every Tuesday at 08:00",
        run.as_str(),
        "agentic resume",
        "agentic stop",
        "stops everything",
        "release",
        // Story 4.3 (DR-318): the commands work only once `agentic serve`
        // has been stopped, and the notice says so.
        "agentic serve",
        "stopped first",
    ] {
        assert!(words.contains(want), "`{want}` in the notice:\n{words}");
    }

    // The next week's fire: skipped and audited again, no second notice.
    clock.set("2026-12-22T08:00:00Z");
    tick(&mut l).await;
    driver.settle();
    assert_eq!(skips(&s.db).len(), 2);
    assert_eq!(
        notices(&s.db, &run).len(),
        1,
        "one notice per run per schedule"
    );
    assert_eq!(runs_of(&s.db, WF).len(), 1);
    assert_eq!(brain.calls(), calls_at_kill);

    // The person resolves the notice: nothing moves.
    let decision = Decision::allowed_for(InboxKind::Failure)[0];
    s.store
        .writer()
        .resolve_inbox_item(
            HumanActor::new("owner", REVIEWER_HAT),
            &n.id,
            decision,
            None,
        )
        .unwrap_or_else(|e| panic!("the owner resolves the notice: {e}"));
    assert_eq!(journal(&s.db).shape(), steps_at_kill);
    assert_eq!(
        Reader::open(&s.db)
            .unwrap()
            .run(&run)
            .unwrap()
            .unwrap()
            .status,
        "running"
    );
    assert!(step_is(&Reader::open(&s.db).unwrap(), "draft", "running"));

    // Only the person's resume finishes it.
    let resumed = resume_rig::resumed(&s.db, &run, &killed_plan).await;
    assert_eq!(resumed.outcome.status, "succeeded", "{resumed:?}");
}

/// A run waiting on a person is not interrupted: the skip is audited, and
/// no notice is raised.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fire_skipped_for_a_run_waiting_on_a_person_raises_no_notice() {
    let s = shared();
    let waiting = am_engine::run::run_plan(
        &s.store,
        owner(),
        "manual",
        &plan(vec![
            step("draft", texts(&["drafted"])),
            gate("approve", never()),
        ]),
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(waiting.status, "waiting_human");
    let open_before = journal(&s.db).items;

    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8)]);
    let driver = FakeDriver::new(&s.db).with(one_step(never()));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_trigger(&s.store, &entry(&s.db, WF, 0).id, MONDAY);
    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;
    driver.settle();

    assert_eq!(skips(&s.db).len(), 1);
    assert_eq!(
        journal(&s.db).items,
        open_before,
        "no notice, nothing resolved"
    );
    assert_eq!(runs_of(&s.db, WF).len(), 1);
}

/// The store keeps one notice per (trigger, run): a second `ScheduleNotice`
/// for the same pair writes no second item, whatever it answers.
#[tokio::test]
async fn the_store_keeps_one_notice_per_trigger_and_run() {
    let s = shared();
    let brain = Brain::new().arc();
    let run = resume_rig::kill_when(&s.db, &two_step(brain), None, |r| {
        step_is(r, "draft", "running")
    })
    .await;
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8)]);
    let mut l = schedule_loop(&s.store, &clock, FakeDriver::new(&s.db), &config);
    tick(&mut l).await;
    let id = entry(&s.db, WF, 0).id;
    let notice = |n: u32| WriteCommand::ScheduleNotice {
        trigger_id: id.clone(),
        run_id: run.clone(),
        item: NewInboxItem {
            id: am_store::new_id(),
            kind: InboxKind::Failure,
            payload: None,
            taint: Taint::Clean,
            title: format!("The schedule could not start a run ({n})"),
            body: "A test notice.".into(),
            max_returns: None,
        },
    };
    s.store
        .writer()
        .exec(scheduler(), notice(1))
        .unwrap_or_else(|e| panic!("the first notice: {e}"));
    let _ = s.store.writer().exec(scheduler(), notice(2));
    assert_eq!(notices(&s.db, &run).len(), 1);
}
