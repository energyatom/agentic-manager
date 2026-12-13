//! Epic 4 story 15 (ticket verify, first clause; AD-10, AD-18, AD-19,
//! AD-44; plan matrix rows "the sample's three-workflow chain", "only_if", "tainted source",
//! "`agentic schedules list`"): on a copy of the sample company with its
//! own config (am-app's config source), the scheduled update's completion
//! starts the follow-up workflow, and that one's completion starts the
//! report workflow; each triggered run has origin `triggered`, and the
//! three share one chain id at depths 1, 2 and 3. A new event trigger
//! starts paused and the list reads it in words. `only_if: succeeded`
//! ignores a failed source; `any` does not. Taint never clears across a
//! trigger.
//!
//! Sample ids from `fixtures/templates/sample.json` (AD-23). FakeClock and
//! FakeLlm only. API pinned in `support/trigger.rs`. Written before the
//! event triggers exist (tester, 2026-12-13).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/schedule.rs"]
mod schedule;

#[path = "support/trigger.rs"]
mod trigger;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_domain::{ProviderError, Taint};
use am_engine::scheduler::{LoopParts, ScheduleLoop};
use am_store::Store;
use am_testkit::{FakeClock, FakeLlm, ScriptedTurn};
use schedule::*;
use support::*;
use trigger::*;

/// `agentic schedules list --project <root>`.
fn schedules_list(cli: &Cli, root: &Path) -> Ran {
    let argv = vec![
        "list".to_string(),
        "--project".to_string(),
        root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::schedules(&argv, &cli.places, &mut out, &mut err);
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

/// The loop over the project at `root` with its own config.
fn project_loop(
    root: &Path,
    store: &Arc<Store>,
    clock: &Arc<FakeClock>,
    driver: Arc<FakeDriver>,
) -> ScheduleLoop {
    ScheduleLoop::new(LoopParts {
        clock: clock.clone() as Arc<dyn am_domain::Clock>,
        store: store.clone(),
        driver,
        config: am_app::schedules::config_source(root.to_path_buf()),
        stop: None,
        project: PathBuf::from(PROJECT_FOLDER),
    })
}

/// Verify, first clause: the sample's update → follow → last chain on its own config.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sample_chain_starts_each_next_workflow_with_origin_triggered_one_chain_and_depths_one_to_three()
 {
    let (update, follow, last) = chain_ids();
    let cli = cli();
    let root = cli.copy_from(&sample_dir());
    cli.open_once(&root);
    let db = cli.db(&root);
    let store = Arc::new(Store::open(&db).unwrap());
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&db)
        .with(plan_of(&follow, "The follow-up's summary."))
        .with(plan_of(&last, "The report."));
    let mut l = project_loop(&root, &store, &clock, driver.clone());

    tick(&mut l).await;

    // Both event triggers are synced paused, from another team, and read
    // in words naming their source.
    for (wf, source) in [(&follow, &update), (&last, &follow)] {
        let e = event_entry(&db, wf);
        assert_eq!(e.state, "paused:owner", "{e:#?}");
        assert_eq!(e.event.as_deref(), Some(completed(source).as_str()));
        assert!(e.cross_team, "the sample's triggers cross teams: {e:#?}");
        assert!(e.words.starts_with("When "), "{}", e.words);
        assert!(e.words.contains(source.as_str()), "{}", e.words);
        assert!(e.resume.is_some(), "says how to resume it: {e:#?}");
    }
    let listed = schedules_list(&cli, &root);
    assert_eq!(listed.code, 0, "{}", listed.all());
    for want in [
        event_entry(&db, &follow).words,
        event_entry(&db, &last).words,
    ] {
        assert!(listed.out.contains(&want), "`{want}` in:\n{}", listed.all());
    }

    resume_all(&store, &db);
    let root_run = run_scheduled(&store, &plan_of(&update, "The update.")).await;
    tick(&mut l).await;
    tick(&mut l).await;
    tick(&mut l).await;
    driver.settle();

    let second = runs_of(&db, &follow);
    assert_eq!(second.len(), 1, "one run of the follow-up: {second:#?}");
    let third = runs_of(&db, &last);
    assert_eq!(third.len(), 1, "one run of the report: {third:#?}");
    for r in [&second[0], &third[0]] {
        assert_eq!(r.status, "succeeded", "{r:#?}");
        assert_eq!(origin_of(&db, &r.id), "triggered");
    }
    let (a, b, c) = (
        chain_of(&db, &root_run),
        chain_of(&db, &second[0].id),
        chain_of(&db, &third[0].id),
    );
    assert_eq!((a.depth, b.depth, c.depth), (1, 2, 3));
    assert_eq!(a.chain_id, b.chain_id);
    assert_eq!(b.chain_id, c.chain_id);
    assert_eq!(
        c.workflows,
        vec![update.clone(), follow.clone(), last.clone()]
    );
    assert_eq!(b.parent_run.as_deref(), Some(root_run.as_str()));
    assert_eq!(c.parent_run.as_deref(), Some(second[0].id.as_str()));
    assert_eq!(runs_of(&db, &update).len(), 1, "nothing starts the update");
}

fn steps_of_run(db: &Path, run: &str) -> Vec<am_store::StepRow> {
    am_store::Reader::open(db).unwrap().steps(run).unwrap()
}

fn failing() -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![ScriptedTurn::fail(
        ProviderError::Egress("refused by the test".into()),
    )]))
}

/// `only_if: succeeded` (the default) ignores a failed source run; `any`
/// fires on it. A changed `only_if` pauses the trigger again (Q1).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_if_succeeded_ignores_a_failed_source_and_any_fires_on_it() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&s.db).with(plan_of("wf-b", "B."));
    let config = triggers(vec![event("wf-b", &completed("wf-a"))], 3);
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);

    let failed_plan = am_engine::run::RunPlan {
        workflow: "wf-a".into(),
        ..plan(vec![step("work", failing())])
    };
    let a = run_manual(&s.store, &failed_plan).await;
    assert_eq!(runs_of(&s.db, "wf-a")[0].status, "failed", "{a}");
    tick(&mut l).await;
    assert!(
        runs_of(&s.db, "wf-b").is_empty(),
        "a failed source starts nothing"
    );

    let mut any = event("wf-b", &completed("wf-a"));
    any.only_if = "any".into();
    config.set(am_engine::scheduler::ScheduleConfig::Triggers {
        schedules: vec![],
        events: vec![any],
        max_chain_depth: 3,
    });
    tick(&mut l).await;
    assert_eq!(
        event_entry(&s.db, "wf-b").state,
        "paused:owner",
        "a changed trigger is paused again"
    );
    resume_all(&s.store, &s.db);
    run_manual(&s.store, &failed_plan).await;
    tick(&mut l).await;
    driver.settle();
    let b = runs_of(&s.db, "wf-b");
    assert_eq!(b.len(), 1, "`any` fires on a failed source: {b:#?}");
    assert_eq!(origin_of(&s.db, &b[0].id), "triggered");
}

/// AD-10: a tainted source run's event taints the run it starts: every
/// step attempt of that run starts tainted, though its own plan is clean.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tainted_source_taints_the_run_its_event_starts() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let driver = FakeDriver::new(&s.db).with(plan_of("wf-b", "B, clean plan."));
    let config = triggers(vec![event("wf-b", &completed("wf-a"))], 3);
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_all(&s.store, &s.db);

    let poisoned_plan = am_engine::run::RunPlan {
        workflow: "wf-a".into(),
        ..plan(vec![poisoned(step("work", texts(&["A read a page."])))])
    };
    let a = run_manual(&s.store, &poisoned_plan).await;
    assert!(
        steps_of_run(&s.db, &a)
            .iter()
            .all(|st| st.taint == Taint::Tainted),
        "the source is tainted"
    );
    tick(&mut l).await;
    driver.settle();

    let b = runs_of(&s.db, "wf-b");
    assert_eq!(b.len(), 1, "{b:#?}");
    assert_eq!(chain_of(&s.db, &b[0].id).taint, Taint::Tainted);
    let steps = steps_of_run(&s.db, &b[0].id);
    assert!(!steps.is_empty());
    assert!(
        steps.iter().all(|st| st.taint == Taint::Tainted),
        "taint never clears across a trigger: {steps:#?}"
    );
}
