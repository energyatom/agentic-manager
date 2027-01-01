//! Trust test, RULE-11 (epic 4 story 3; AD-8, AD-15, AD-28; plan matrix
//! row "No raise path but Human"; acceptance "when a cap is raised or a
//! schedule resumed, the actor is `Actor::Human` and the change is audited
//! with it"):
//!
//! - the writer's command set is known: a new `WriteCommand` fails this
//!   test until it is classified here;
//! - every command that pauses or resumes a schedule, stops at a budget or
//!   records a refusal, driven with the scheduler, the engine, the server,
//!   a seat and the Assistant, resumes no schedule and raises no cap, with
//!   nothing written; the engine's `pause_trigger` / `resume_trigger`
//!   refuse them too;
//! - Raise once and Leave stopped take a `HumanActor` by type, and the only
//!   code that writes a `budget_raises` row or sets a schedule `active` is
//!   the Human-only handler.
//!
//! API pinned in `support/budget_ask.rs`. Written before the API exists
//! (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

#[path = "support/budget_ask.rs"]
mod budget_ask;

use am_domain::Actor;
use am_store::{CallCaps, WriteCommand};
use budget::{WEEK, breach_of, no_caps, rig};
use budget_ask::*;
use budget_run::{trigger, trigger_states};
use support::{journal, owner, project};

/// Every non-Human actor the app has.
fn others() -> Vec<Actor> {
    vec![
        Actor::System {
            component: "scheduler".into(),
        },
        Actor::System {
            component: "engine".into(),
        },
        Actor::System {
            component: "server".into(),
        },
        Actor::Seat {
            seat: "seat-a".into(),
            run: uuid::Uuid::now_v7(),
            step: "work".into(),
        },
        Actor::Assistant {
            proposal: uuid::Uuid::now_v7(),
        },
    ]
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

/// The commands after story 4.3. The three new ones: `StopAtBudgetAgain`
/// (System; ends an attempt, raises nothing), `OwnerPauseTrigger` (Human;
/// pauses), `RecordRefusal` (System(server); audit only). None resumes a
/// schedule but `ResumeTrigger` (Human only); none raises a cap (Raise
/// once is `Writer::raise_once`, typed Human).
/// Story 4.7 adds `Load` (a Local Repository load: `Begin` by its caller,
/// every other step System-only; it raises a Failure item and a cleanup
/// notice, never resumes a schedule or raises a cap).
/// Story 5.9 adds `StopAtBudget` (System; ends an attempt whose seat stops
/// at its own cap, raises no Budget ask and no cap).
/// Story 12.25 adds `Service` (a paid service's use: System only; ends a
/// load at a cap with a Budget ask, never raises a cap or resumes a
/// schedule).
const KNOWN: &[&str] = &[
    "Load",
    "Service",
    "CreateRun",
    "StartStep",
    "StartAttempt",
    "ReserveCall",
    "PauseForBudget",
    "StopAtBudgetAgain",
    "StopAtBudget",
    "ReserveAssistantCall",
    "SettleAssistantCall",
    "SettleCall",
    "LeftWords",
    "CallCut",
    "MarkLost",
    "FinishStep",
    "SettleAndFinishStep",
    "SettleAndFinishDocumentStep",
    "SettleAndLoopBack",
    "PauseStep",
    "FailWithItem",
    "RecordToolCall",
    "FinishToolCall",
    "FailBeforeStart",
    "ApplyResolution",
    "PauseForOverflow",
    "ApplyAnswer",
    "QueueRun",
    "StartQueuedRun",
    "StartQueuedBranchedRun",
    "DeliverHandOff",
    "RefuseHandOff",
    "RefuseUnshownReview",
    "RefuseDelivery",
    "RefuseQueuedRun",
    "BeginFanOut",
    "MeetJoin",
    "EndJoin",
    "EndFanOut",
    "RetryBranches",
    "StartReview",
    "CommitReview",
    "RaiseReviewItem",
    "ExpireReview",
    "RecordReviewShown",
    "FailReview",
    "CancelQueuedRun",
    "RecordResume",
    "CancelInterruptedRun",
    "StopRun",
    "SettleDroppedCall",
    "MarkSent",
    "RecordOfferedTools",
    "FinishRun",
    "UpsertTrigger",
    "RecordFire",
    "SyncTrigger",
    "PauseTrigger",
    "OwnerPauseTrigger",
    "RemoveTrigger",
    "ResumeTrigger",
    "SkipFire",
    "ScheduleNotice",
    "ClaimRunStartKey",
    "RaiseNotice",
    "PauseWithNotice",
    "DismissNotice",
    "RecordProbe",
    "RecordRefusal",
    "Audit",
    // Story 4.18b: BeginConfigIntent and CommitConfigEntry are crate-private
    // (the store's own `Command`), reached only through `StoreConfigHistory`
    // and `UserStore`'s ConfigHistory; review round 1 of PR 217 made
    // ReconcileConfigIntent crate-private too.
    "DropConfigIntent",
    // Story 4.4: Stop everything, set and released by a person only; the
    // release resumes no schedule (rule_11_stop_flag).
    "SetGlobalStop",
    "ReleaseGlobalStop",
    // Story 4.5: System records a catch-up; it resumes no schedule, raises
    // no cap, and queues nothing for a paused schedule.
    "RecordCatchUp",
    "SkipCatchUp",
    // Story 12.36: the scheduler's create of a run with the fire it is for,
    // refused unless the schedule is active; it resumes none and raises no
    // cap.
    "StartForFire",
    // Story 4.15: System syncs an event trigger (it never sets one active:
    // a new or widened one starts `paused:owner`); a person alone resumes
    // one, and one from another department only confirmed
    // (trigger_chain_refusals, widening_cross_team_trigger).
    "SyncEventTrigger",
    "ResumeEventTrigger",
    // Story 4.8: the engine holds an external-effect call, begins and
    // finishes an approved one, and returns one a restart cut (all
    // System); none resumes a schedule or raises a cap (Approve once is
    // `Writer::approve_once`, typed Human; rule_10_*).
    "HoldExternalCall",
    "BeginApprovedCall",
    "FinishApprovedCall",
    "ReturnApprovedCall",
    // Story 4.10: the running attempt's own seat raises a Proposal and its
    // item (never System, Human or Assistant); it resumes no schedule and
    // raises no cap, and no command applies or resolves one
    // (proposal_human_only).
    "RaiseProposal",
    // Story 4.18c (verify of PR 219's round-1 commit): a person's confirmed
    // Reload closes the hold notice once a fresh hold says not held; Human
    // only, it resumes no schedule and raises no cap (run_path_hold_notice).
    "CloseHeldNotice",
    // Story 4.18d: a capability probe's call on a paid key, reserved and
    // settled in `probe_spend`; Human only (the probe is the owner's
    // command), it resumes no schedule and raises no cap
    // (rule_11_budget_probe).
    "ReserveProbeCall",
    "SettleProbeCall",
    // Story 5.16: a person completes a step of the first-run wizard; Human
    // only (am-store's `wizard_steps`), it resumes no schedule and raises no
    // cap.
    "CompleteWizardStep",
    // Epic org-seats-ui story 7: a run's start with its estimate, in one
    // transaction; the start's own command decides who may send it, and the
    // estimate resumes no schedule and writes no cap (rule_11_estimate).
    "StartEstimated",
];

/// A new writer command fails here until it is classified (does it resume
/// a schedule or raise a cap? then it needs its Human-only test).
#[test]
fn every_writer_command_is_classified() {
    let mut got = write_commands();
    got.sort();
    let mut want: Vec<String> = KNOWN.iter().map(|s| s.to_string()).collect();
    want.sort();
    let new: Vec<&String> = got.iter().filter(|c| !want.contains(c)).collect();
    let gone: Vec<&String> = want.iter().filter(|c| !got.contains(c)).collect();
    assert!(
        new.is_empty() && gone.is_empty(),
        "unclassified commands {new:?}; expected but missing {gone:?}"
    );
}

/// Pause and resume of a schedule: every non-Human actor is refused
/// through the writer commands and the engine's helpers, the schedule rows
/// and the audit log unchanged; a person's pause takes `active` to
/// `paused:owner`, audited as the person with reason owner.
#[test]
fn no_actor_but_a_person_pauses_or_resumes_a_schedule() {
    let p = project();
    let active = trigger(&p.store, "wf", 0, true);
    let paused = trigger(&p.store, "wf", 1, false);
    let states = trigger_states(&p.db);
    let before = journal(&p.db).audit;
    let now: jiff::Timestamp = "2026-11-24T10:00:00Z".parse().unwrap();
    for actor in others() {
        let w = p.store.writer();
        assert!(
            w.exec(
                actor.clone(),
                WriteCommand::ResumeTrigger {
                    trigger_id: paused.clone(),
                    next_fire: "2026-12-01T08:00:00Z".into(),
                },
            )
            .is_err(),
            "{actor:?} resumed"
        );
        assert!(
            w.exec(
                actor.clone(),
                WriteCommand::OwnerPauseTrigger {
                    trigger_id: active.clone(),
                },
            )
            .is_err(),
            "{actor:?} paused as the owner"
        );
        assert!(
            am_engine::scheduler::resume_trigger(&p.store, actor.clone(), &paused, now).is_err(),
            "{actor:?} resumed (engine)"
        );
        assert!(
            am_engine::scheduler::pause_trigger(&p.store, actor.clone(), &active).is_err(),
            "{actor:?} paused (engine)"
        );
    }
    assert_eq!(trigger_states(&p.db), states);
    assert_eq!(journal(&p.db).audit, before, "nothing written");

    am_engine::scheduler::pause_trigger(&p.store, owner(), &active).expect("the person pauses");
    assert_eq!(trigger_states(&p.db)[&active], "paused:owner");
    let last = journal(&p.db).audit.last().cloned().unwrap();
    assert_eq!(last["action"], "trigger.paused", "{last}");
    assert_eq!(last["actor"]["kind"], "human", "{last}");
    assert_eq!(last["args"]["reason"], "owner", "{last}");
}

/// Caps: with an open Budget ask, the budget commands driven by every
/// non-Human actor raise nothing and resolve nothing; `RecordRefusal` is
/// the server's alone and writes only its audit entry.
#[test]
fn no_command_from_another_actor_raises_a_cap_or_answers_a_budget_ask() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let caps = || CallCaps {
        run: Some(50_000),
        ..no_caps()
    };
    let (b, _) = breach_of(r.reserve(&step, 100_000, WEEK, caps()));
    let item = r.pause_at(&run, &step, b.clone());
    let before = r.audit();
    for actor in others() {
        let w = r.store.writer();
        let _ = w.exec(
            actor.clone(),
            WriteCommand::StopAtBudgetAgain {
                step_run_id: step.clone(),
                breach: b.clone(),
                item: ask_item("work"),
            },
        );
        let _ = w.exec(
            actor.clone(),
            WriteCommand::PauseForBudget {
                step_run_id: step.clone(),
                breach: b.clone(),
                item: ask_item("work"),
                start: None,
            },
        );
        assert!(r.raises().is_empty(), "{actor:?}");
        assert_eq!(r.item(&item).status, "open", "{actor:?}");
        assert_eq!(r.status_of_step(&run, &step), "waiting_human", "{actor:?}");
    }
    assert_eq!(r.audit(), before, "nothing written");

    let refusal = || WriteCommand::RecordRefusal {
        method: "POST".into(),
        path: "/api/v1/inbox/{id}/resolve".into(),
        code: "ui-class-only".into(),
    };
    for actor in [owner(), others()[3].clone(), others()[4].clone()] {
        assert!(
            r.store.writer().exec(actor.clone(), refusal()).is_err(),
            "{actor:?} recorded a refusal"
        );
    }
    r.store
        .writer()
        .exec(
            Actor::System {
                component: "server".into(),
            },
            refusal(),
        )
        .expect("the server records its refusal");
    let after = r.audit();
    assert_eq!(after.len(), before.len() + 1);
    assert_eq!(after.last().unwrap()["action"], "api.refused");
    assert!(r.raises().is_empty());
    assert_eq!(r.item(&item).status, "open");
}

/// Strips `//` comments from Rust source lines.
fn code_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.split("//").next().unwrap().to_string())
        .collect()
}

fn store_sources() -> Vec<(String, String)> {
    let dir = format!("{}/../am-store/src", env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "rs") {
            out.push((
                p.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read_to_string(&p).unwrap(),
            ));
        }
    }
    out
}

/// Raise once and Leave stopped take a person by type (their
/// `compile_fail` doctests hold the rest); one place writes a raise row
/// and one place sets a schedule `active`.
#[test]
fn only_human_typed_handlers_raise_a_cap_or_resume_a_schedule() {
    let lib = std::fs::read_to_string(format!(
        "{}/../am-store/src/lib.rs",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    for method in ["pub fn raise_once(", "pub fn leave_stopped("] {
        let at = lib
            .find(method)
            .unwrap_or_else(|| panic!("Writer has {method}"));
        let sig: String = lib[at..].chars().take_while(|c| *c != '{').collect();
        assert!(
            sig.contains("by: HumanActor"),
            "{method} takes a person: {sig}"
        );
        let before = &lib[..at];
        let doc = &before[before.rfind("\n\n").unwrap_or(0)..];
        assert!(
            doc.contains("compile_fail"),
            "{method} has its compile_fail doctest"
        );
    }
    let mut inserts = Vec::new();
    let mut actives = Vec::new();
    for (file, text) in store_sources() {
        for l in code_lines(&text) {
            if l.contains("INSERT INTO budget_raises") {
                inserts.push(file.clone());
            }
            if l.contains("params!") && l.contains("ACTIVE") {
                actives.push(file.clone());
            }
            if l.contains("SET state = 'active'") {
                actives.push(file.clone());
            }
        }
    }
    assert_eq!(inserts, vec!["budget.rs".to_string()], "one raise writer");
    assert_eq!(
        actives,
        vec!["schedule.rs".to_string()],
        "one resume writer"
    );
}
