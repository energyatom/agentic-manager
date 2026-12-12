//! Trust test, epic 4 story 1 (ticket verify (4); plan matrix row "System
//! actor"; AD-8, AD-15, AD-24, AD-28): a scheduled fire carries
//! `Actor::System { component: "scheduler" }`. It may start a run, and it
//! is refused, with nothing written, everywhere it could reach a person's
//! decision:
//!
//! - resolve an Inbox item: `Writer::resolve_inbox_item` takes a
//!   `HumanActor` (type-fenced; `inbox_resolve_human_only` holds the
//!   rest), and a loop tick over a run waiting on a person resolves
//!   nothing;
//! - resume a run: `am_engine::resume::resume_run` refuses any non-Human
//!   actor, nothing written;
//! - resume a schedule: `WriteCommand::ResumeTrigger` and
//!   `am_engine::scheduler::resume_trigger` refuse a System actor (and a
//!   Seat or the Assistant), the trigger row and the audit log unchanged;
//! - raise a cap: no writer command raises a cap (story 4.3 raises one only
//!   through the Human-typed `Writer::raise_once`): this test fails when
//!   one appears without a test of its own.
//!
//! The loop's source names no resume, resolve or person. API pinned in
//! `../engine/support/schedule.rs`. Written before the loop exists
//! (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/schedule.rs"]
mod schedule;

use am_domain::Actor;
use am_store::{Reader, WriteCommand};
use am_testkit::FakeClock;
use schedule::*;
use support::*;
use tokio_util::sync::CancellationToken;

/// A synced trigger of [`WF`], paused for the owner; its id.
async fn one_trigger(s: &Shared) -> String {
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8)]);
    let mut l = schedule_loop(&s.store, &clock, FakeDriver::new(&s.db), &config);
    tick(&mut l).await;
    entry(&s.db, WF, 0).id
}

/// `System(scheduler)` starts a run: the scheduled create is committed with
/// the scheduler as its actor.
#[tokio::test]
async fn the_scheduler_may_start_a_run() {
    let p = project();
    let out = am_engine::run::run_plan(
        &p.store,
        scheduler(),
        "scheduled",
        &one_step(texts(&["done"])),
        CancellationToken::new(),
    )
    .await
    .expect("the scheduler starts a run");
    assert_eq!(out.status, "succeeded");
    assert_eq!(created_by(&p.db, &out.run_id), scheduler_json());
    assert_eq!(
        Reader::open(&p.db)
            .unwrap()
            .run_origin(&out.run_id)
            .unwrap()
            .unwrap()
            .origin,
        "scheduled"
    );
}

/// Resume a schedule: refused for the scheduler, a seat and the
/// Assistant, through the writer command and the engine's helper, with
/// the trigger row and the audit log unchanged; the person's resume is
/// taken (and audited as the person).
#[tokio::test]
async fn a_system_actor_never_resumes_a_schedule() {
    let s = shared();
    let id = one_trigger(&s).await;
    let before = journal(&s.db).audit;
    let row = Reader::open(&s.db).unwrap().trigger(&id).unwrap().unwrap();
    let others = [
        scheduler(),
        engine(),
        Actor::Seat {
            seat: "seat-a".into(),
            run: uuid::Uuid::now_v7(),
            step: "work".into(),
        },
        Actor::Assistant {
            proposal: uuid::Uuid::now_v7(),
        },
    ];
    for actor in others {
        let refused = s.store.writer().exec(
            actor.clone(),
            WriteCommand::ResumeTrigger {
                trigger_id: id.clone(),
                next_fire: FIRST_FIRE.into(),
            },
        );
        assert!(refused.is_err(), "{actor:?} resumed a schedule");
        let refused = am_engine::scheduler::resume_trigger(
            &s.store,
            actor.clone(),
            &id,
            MONDAY.parse().unwrap(),
        );
        assert!(refused.is_err(), "{actor:?} resumed a schedule (engine)");
    }
    assert_eq!(
        Reader::open(&s.db).unwrap().trigger(&id).unwrap().unwrap(),
        row
    );
    assert_eq!(journal(&s.db).audit, before, "nothing was written");

    resume_trigger(&s.store, &id, MONDAY);
    assert_eq!(entry(&s.db, WF, 0).state, "active");
    let last = journal(&s.db).audit.last().cloned().unwrap();
    assert_eq!(last["actor"]["kind"], "human", "{last}");
}

/// Resume a run: the scheduler's resume of an interrupted run is refused
/// with nothing written.
#[tokio::test]
async fn a_system_actor_never_resumes_a_run() {
    let p = project();
    let run = am_store::new_id();
    p.store
        .writer()
        .exec(
            owner(),
            WriteCommand::CreateRun {
                run_id: run.clone(),
                workflow: WF.into(),
                origin: "manual".into(),
                steps: vec!["work".into()],
                config_hash: Some(HASH.into()),
                accounts_sha256: None,
                destinations: vec![],
                branches: vec![],
                hand_offs: vec![],
            },
        )
        .unwrap();
    let before = journal(&p.db);
    let refused = am_engine::resume::resume_run(
        &p.store,
        &run,
        &one_step(never()),
        CancellationToken::new(),
        scheduler(),
    )
    .await;
    assert!(refused.is_err(), "the scheduler resumed a run");
    let after = journal(&p.db);
    assert_eq!(after.shape(), before.shape());
    assert_eq!(after.audit, before.audit);
}

/// Resolve an Inbox item: a run waits at a person's gate; ticks of the
/// loop at a fire time (skipped: the workflow has an unfinished run) leave
/// its Review item open and unresolved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_loop_tick_never_resolves_an_inbox_item() {
    let s = shared();
    let waiting = am_engine::run::run_plan(
        &s.store,
        owner(),
        "manual",
        &plan(vec![
            step("draft", texts(&["drafted"])),
            gate("approve", never()),
        ]),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(waiting.status, "waiting_human");
    let item = waiting.item.clone().unwrap();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8)]);
    let driver = FakeDriver::new(&s.db).with(one_step(never()));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_trigger(&s.store, &entry(&s.db, WF, 0).id, MONDAY);
    for at in ["2026-12-15T08:00:00Z", "2026-12-22T08:00:00Z"] {
        clock.set(at);
        tick(&mut l).await;
    }
    driver.settle();
    let it = Reader::open(&s.db)
        .unwrap()
        .inbox_item(&item)
        .unwrap()
        .unwrap();
    assert_eq!(it.status, "open");
    assert!(it.resolved_by.is_none() && it.decision.is_none());
    assert!(journal(&s.db).entries("inbox.resolved").is_empty());
}

/// The variant names of `am_store::WriteCommand`, read from its source.
fn write_commands() -> Vec<String> {
    let path = format!("{}/../am-store/src/lib.rs", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path).unwrap();
    let start = text.find("pub enum WriteCommand {").expect("the enum");
    let body = &text[start..];
    let end = body.find("\n}\n").unwrap();
    body[..end]
        .lines()
        .filter_map(|l| {
            let name = l.strip_prefix("    ")?;
            let first = name.chars().next()?;
            if !first.is_ascii_uppercase() {
                return None;
            }
            Some(name.split([' ', '{', ',', '(']).next().unwrap().to_string())
        })
        .collect()
}

/// Raise a cap: no writer command raises a cap. Story 4.3 raises a cap
/// only through `Writer::raise_once` (typed `HumanActor`) and adds
/// `StopAtBudgetAgain` (System; raises nothing), `OwnerPauseTrigger`
/// (Human; pauses) and `RecordRefusal` (System(server); audit only); each
/// has its refusal test in `rule_11_no_engine_raise_or_resume.rs`, which
/// also fails on any unclassified command (AD-15: only a Human raises a
/// cap).
#[test]
fn no_writer_command_raises_a_cap() {
    let commands = write_commands();
    for known in [
        "ResumeTrigger",
        "OwnerPauseTrigger",
        "StopAtBudgetAgain",
        "RecordRefusal",
    ] {
        assert!(
            commands.contains(&known.to_string()),
            "{known}: {commands:?}"
        );
    }
    let caps: Vec<&String> = commands
        .iter()
        .filter(|c| c.contains("Cap") || c.contains("RaiseOnce") || c.contains("BudgetRaise"))
        .collect();
    assert!(
        caps.is_empty(),
        "a cap command without its refusal test: {caps:?}"
    );
}

/// The scheduler's code (comments and literals left out) names no resume
/// of a run, no resolve and no person.
#[test]
fn the_loop_names_no_resume_resolve_or_person() {
    let path = format!(
        "{}/../am-engine/src/scheduler.rs",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(path).unwrap();
    let code: String = text
        .lines()
        .map(|l| l.split("//").next().unwrap())
        .map(|l| {
            let mut out = String::new();
            let mut in_str = false;
            for c in l.chars() {
                if c == '"' {
                    in_str = !in_str;
                } else if !in_str {
                    out.push(c);
                }
            }
            out
        })
        .collect::<Vec<_>>()
        .join("\n");
    for banned in [
        "resume_run",
        "continue_run",
        "resolve_inbox_item",
        "HumanActor",
        "Actor::Human",
        "ApplyAnswer",
        "ApplyResolution",
    ] {
        assert!(!code.contains(banned), "the scheduler names `{banned}`");
    }
    assert!(
        code.contains("ScheduleLoop"),
        "the loop lives in scheduler.rs"
    );
}
