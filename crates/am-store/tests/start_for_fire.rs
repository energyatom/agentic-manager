//! Epic connectors-sources story 36 (DR-595; AD-18, AD-19): the write that
//! starts a workflow's scheduled run records its fire, or neither is
//! written, so one fire starts at most one run however the app ends.
#![forbid(unsafe_code)]

use std::path::PathBuf;

use am_domain::{Actor, DroppedFires, Fire, MissedFires};
use am_store::{Reader, Store, StoreError, WriteCommand, new_id};

const FIRST: &str = "2026-12-15T08:00:00.000Z";
const SECOND: &str = "2026-12-16T08:00:00.000Z";
const THIRD: &str = "2026-12-17T08:00:00.000Z";
const FOURTH: &str = "2026-12-18T08:00:00.000Z";

struct Rig {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
    trigger: String,
}

fn scheduler() -> Actor {
    Actor::System {
        component: "scheduler".into(),
    }
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// An active schedule of workflow `wf`, its next fire `FIRST`.
fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let r = Rig {
        _dir: dir,
        store: Store::open(&db).unwrap(),
        db,
        trigger: new_id(),
    };
    let sync = WriteCommand::SyncTrigger {
        trigger_id: r.trigger.clone(),
        workflow: "wf".into(),
        index: 0,
        cron: "0 8 * * *".into(),
        tz: "UTC".into(),
        catch_up: "all".into(),
        next_fire: Some(FIRST.into()),
    };
    r.exec(scheduler(), sync).unwrap();
    r.resume(FIRST);
    r
}

fn on_time(at: &str, next: &str) -> Fire {
    Fire {
        scheduled_for: at.into(),
        next_fire: next.into(),
        ..Fire::default()
    }
}

/// `FIRST` to `THIRD` missed: the last two run, the first is over the limit.
fn caught_up() -> Fire {
    Fire {
        missed: Some(MissedFires {
            count: 3,
            at_least: false,
            first: FIRST.into(),
            last: THIRD.into(),
        }),
        later: vec![THIRD.into()],
        dropped: Some(DroppedFires {
            first: FIRST.into(),
            count: 1,
        }),
        ..on_time(SECOND, FOURTH)
    }
}

fn create(run: &str, workflow: &str, origin: &str) -> WriteCommand {
    WriteCommand::CreateRun {
        run_id: run.into(),
        workflow: workflow.into(),
        origin: origin.into(),
        steps: vec!["work".into()],
        config_hash: None,
        accounts_sha256: None,
        destinations: vec![],
        branches: vec![],
        hand_offs: vec![],
    }
}

impl Rig {
    fn exec(&self, actor: Actor, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(actor, cmd)
    }

    fn resume(&self, next: &str) {
        let resume = WriteCommand::ResumeTrigger {
            trigger_id: self.trigger.clone(),
            next_fire: next.into(),
        };
        self.exec(owner(), resume).unwrap();
    }

    fn start(&self, start: WriteCommand, fire: Fire) -> Result<(), StoreError> {
        let cmd = WriteCommand::StartForFire {
            start: Box::new(start),
            trigger_id: self.trigger.clone(),
            fire,
        };
        self.exec(scheduler(), cmd)
    }

    fn end(&self, run: &str) {
        let finish = WriteCommand::FinishRun {
            run_id: run.into(),
            status: "cancelled".into(),
        };
        self.exec(scheduler(), finish).unwrap();
    }

    fn reader(&self) -> Reader {
        Reader::open(&self.db).unwrap()
    }

    /// The runs (oldest first) as (id, status), the recorded fires, the next
    /// fire and the audit log.
    fn state(&self) -> (Vec<(String, String)>, Vec<String>, String, String) {
        let reader = self.reader();
        let mut runs: Vec<_> = reader
            .runs()
            .unwrap()
            .into_iter()
            .map(|r| (r.id, r.status))
            .collect();
        runs.reverse();
        let fires = reader.fires(&self.trigger).unwrap();
        let next = reader.trigger(&self.trigger).unwrap().unwrap().next_fire;
        let mut audit = Vec::new();
        reader.export_audit_jsonl(&mut audit).unwrap();
        (
            runs,
            fires.into_iter().map(|f| f.scheduled_for).collect(),
            next.unwrap(),
            String::from_utf8(audit).unwrap(),
        )
    }

    /// `start` for `fire` is refused, saying `why`, and writes nothing.
    fn refuses(&self, start: WriteCommand, fire: Fire, why: &str) {
        let before = self.state();
        let refused = self.start(start, fire).unwrap_err().to_string();
        assert!(refused.contains(why), "`{why}`: {refused}");
        assert_eq!(self.state(), before, "{why}: something was written");
    }
}

#[test]
fn a_run_is_created_with_its_fire_and_the_fire_starts_no_other() {
    let r = rig();
    let run = new_id();
    r.start(create(&run, "wf", "scheduled"), on_time(FIRST, SECOND))
        .unwrap();
    let (runs, fires, next, audit) = r.state();
    assert_eq!(runs, [(run.clone(), "running".into())]);
    assert_eq!((fires, next.as_str()), (vec![FIRST.into()], SECOND));
    let at = |action: &str| audit.find(action).unwrap_or_else(|| panic!("no {action}"));
    assert!(at("run.created") < at("trigger.fired"));

    r.end(&run);
    let again = || create(&new_id(), "wf", "scheduled");
    r.refuses(again(), on_time(FIRST, SECOND), "not due any more");
    // Nor when it comes round again, the clock having been set back.
    r.resume(FIRST);
    r.refuses(again(), on_time(FIRST, SECOND), "not due any more");
    r.start(again(), on_time(SECOND, THIRD)).unwrap();
    assert_eq!(r.state().1, [FIRST, SECOND]);
}

#[test]
fn the_first_catch_up_run_commits_with_every_fire_queued_behind_it() {
    let r = rig();
    let run = new_id();
    r.start(create(&run, "wf", "catch-up"), caught_up())
        .unwrap();
    let (runs, fires, next, audit) = r.state();
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[0], (run.clone(), "running".into()));
    assert_eq!(runs[1].1, "queued");
    assert_eq!(
        (fires, next.as_str()),
        (vec![SECOND.into(), THIRD.into()], FOURTH)
    );
    assert!(audit.contains("catch_up_limit"), "{audit}");

    // None of them again, not the queued one either.
    r.end(&run);
    let cancel = WriteCommand::OwnerPauseTrigger {
        trigger_id: r.trigger.clone(),
    };
    r.exec(owner(), cancel).unwrap();
    r.resume(FIRST);
    let mut fire = caught_up();
    fire.scheduled_for = FIRST.into();
    fire.dropped = None;
    let again = create(&new_id(), "wf", "catch-up");
    r.refuses(again, fire, "not due any more");
}

/// Story 39's rule on this path: a stop that could not be saved, landing as
/// the first run starts, keeps the others from being queued behind it.
#[test]
fn a_stop_that_was_not_saved_keeps_the_later_fires_from_being_queued() {
    let r = rig();
    r.store.unsaved_stop().hold();
    let run = new_id();
    r.start(create(&run, "wf", "catch-up"), caught_up())
        .unwrap();
    let (runs, fires, next, audit) = r.state();
    assert_eq!(runs, [(run, "running".into())]);
    assert_eq!((fires, next.as_str()), (vec![SECOND.into()], FOURTH));
    assert!(audit.contains("not_active"), "{audit}");
}

#[test]
fn a_start_that_is_not_the_schedules_due_fire_writes_nothing() {
    let r = rig();
    let run = || create(&new_id(), "wf", "scheduled");
    let fire = || on_time(FIRST, SECOND);
    r.refuses(run(), on_time(FIRST, FIRST), "cannot be at");
    r.refuses(run(), Fire::default(), "names no time");
    r.refuses(create(&new_id(), "other", "scheduled"), fire(), "`other`");
    r.refuses(create(&new_id(), "wf", "manual"), fire(), "`manual`");
    r.refuses(create(&new_id(), "wf", "catch-up"), fire(), "`catch-up`");
    let queue = WriteCommand::QueueRun {
        run_id: new_id(),
        workflow: "wf".into(),
        origin: "scheduled".into(),
    };
    r.refuses(queue, fire(), "only a run's start");
    for actor in [
        owner(),
        Actor::System {
            component: "engine".into(),
        },
    ] {
        let before = r.state();
        let cmd = WriteCommand::StartForFire {
            start: Box::new(run()),
            trigger_id: r.trigger.clone(),
            fire: fire(),
        };
        r.exec(actor, cmd).unwrap_err();
        assert_eq!(r.state(), before);
    }

    // A run in the way refuses it as it refuses a scheduled create.
    let busy = new_id();
    r.exec(owner(), create(&busy, "wf", "manual")).unwrap();
    r.refuses(run(), fire(), &busy);
    r.end(&busy);

    let pause = WriteCommand::OwnerPauseTrigger {
        trigger_id: r.trigger.clone(),
    };
    r.exec(owner(), pause).unwrap();
    r.refuses(run(), fire(), "not active");
    r.resume(SECOND);
    r.refuses(run(), fire(), "not due any more");
    let stop = WriteCommand::SetGlobalStop { nonce: None };
    r.exec(owner(), stop).unwrap();
    r.resume(FIRST);
    r.refuses(run(), fire(), "Stop everything holds");
}
