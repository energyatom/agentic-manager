//! Trust test, story 4.18a, review round 1 of PR 213, finding 7 (LOW;
//! AD-15, AD-16; R18): with an approved set and a widening outside edit,
//! every start path the earlier tests did not drive is held with zero runs
//! or loads, and its words name the widening:
//!
//! - a schedule's catch-up on wake (`ServeDriver::start(CatchUp)`);
//! - a queued run started by serve (`ServeDriver::start_queued`), for a
//!   person's queued run and an event-triggered one (origin `triggered`):
//!   each stays queued. A hand-off's queued run starts through the same
//!   `start_queued`; the store refuses a `handoff` row with no sending run
//!   and delivery, so no stand-in row is made here for it;
//! - `agentic resume`'s start of a queued run (no server): it stays queued;
//! - `agentic sources load` on a drop folder: nothing loaded, the file kept.
//!
//! These are coverage tests: the hold sits in `run::planned_on` and the
//! loads' snapshot, so they may pass already. The API used is in
//! `support/grant.rs` and `support/drop.rs`. FakeLlm only.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

use std::path::Path;
use std::sync::Arc;

use am_app::cli::RunContext;
use am_domain::{RunDriverError, RunStartRequest};
use am_store::{GrantReason, Reader, Store, WriteCommand};
use am_testkit::{FakeProjectIdentity, FakeTerminal};
use grant::*;

/// The `scheduled` fixture opened once, approved (version 1), served, then
/// widened by hand (a host and a capability on its seat).
async fn approved_served_widened() -> Served {
    let (cli, root, db) = opened("scheduled");
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    let s = served_on(cli, root).await;
    widen(&s.root);
    s
}

fn assert_held_words(words: &str) {
    assert!(held(words), "{words}");
    assert!(words.contains(HOST_SENTENCE), "{words}");
    assert!(words.contains(CAPABILITY_SENTENCE), "{words}");
}

/// A queued run of the fixture's workflow with `origin`, as the engine
/// queues one: its id.
fn queue(store: &Store, origin: &str) -> String {
    let id = am_store::new_id();
    store
        .writer()
        .exec(
            support::engine(),
            WriteCommand::QueueRun {
                run_id: id.clone(),
                workflow: WORKFLOW.into(),
                origin: origin.into(),
            },
        )
        .expect("the run is queued");
    id
}

fn status_of(db: &Path, run: &str) -> String {
    Reader::open(db).unwrap().run(run).unwrap().unwrap().status
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_catch_up_start_is_held() {
    let s = approved_served_widened().await;
    let started = s
        .driver
        .start(RunStartRequest::CatchUp {
            workflow: WORKFLOW.into(),
            trigger_id: "hold-test".into(),
            fire: Default::default(),
        })
        .await;
    let RunDriverError(words) = started.expect_err("a catch-up got through the hold");
    assert_held_words(&words);
    assert_eq!(runs(&s.db), 0, "zero runs");
}

/// Serve's start of the oldest queued run of a workflow, for a queued run
/// of `origin`: refused in the hold's words; the run stays queued.
async fn queued_start_is_held(origin: &str) {
    let s = approved_served_widened().await;
    let id = queue(&s.store, origin);
    let started = s.driver.start_queued(WORKFLOW.into()).await;
    let RunDriverError(words) = match started {
        Err(e) => e,
        Ok(got) => panic!("{origin}: a queued start got through the hold: {got:?}"),
    };
    assert_held_words(&words);
    assert_eq!(status_of(&s.db, &id), "queued", "{origin}: it stays queued");
    assert!(
        Reader::open(&s.db).unwrap().steps(&id).unwrap().is_empty(),
        "{origin}: no step written"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persons_queued_run_is_held() {
    queued_start_is_held("manual").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_event_triggered_queued_run_is_held() {
    queued_start_is_held(am_store::ORIGIN_TRIGGERED).await;
}

/// No server: `agentic resume` starts the queued runs a dead process would
/// have started; while held, the queued run stays queued and the words
/// name the widening.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agentic_resume_starts_no_queued_run_while_held() {
    let (cli, root, db) = opened("scheduled");
    let store = Store::open(&db).unwrap();
    approve(&store, &root, GrantReason::FirstLoad);
    let id = queue(&store, "manual");
    drop(store);
    widen(&root);

    let ctx = RunContext {
        places: cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(answering()),
        clock: am_testkit::FakeClock::at(support::CLOCK),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let args = vec!["--project".to_string(), root.to_string_lossy().into_owned()];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let _code = am_app::cli::resume(&args, ctx, &mut out, &mut err).await;
    let all = format!(
        "{}\n{}",
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap()
    );
    assert_held_words(&all);
    assert_eq!(status_of(&db, &id), "queued", "{all}");
    assert!(Reader::open(&db).unwrap().steps(&id).unwrap().is_empty());
}

/// `agentic sources load` on the drop folder: held, nothing loaded, the
/// dropped file left where it was.
#[tokio::test]
async fn a_sources_load_is_held() {
    const SOURCE: &str = "drops";
    // A new seat by hand with a host and a capability (the Source's own
    // seat may not get a network tool while it reads dropped files).
    const SCOUT: &str = "---\nschema_version: 2\nname: Scout\nrole: Researcher\nteam: core\nallowed_hosts:\n  - example.org\ncapabilities:\n  web_search:\n    on: true\n    provider: builtin\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nLook things up.\n";
    let env = drop_rig::Env::confirmed();
    std::fs::write(env.root.join("seats/scout.md"), SCOUT).unwrap();
    env.put(SOURCE, "one.txt", b"first dropped words\n");
    let ran = env.load(SOURCE).await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    assert!(held(&ran.all()), "{}", ran.all());
    assert!(
        ran.all().contains("Lets seat scout reach example.org."),
        "{}",
        ran.all()
    );
    assert!(env.records(SOURCE).is_empty(), "nothing loaded");
    assert_eq!(
        env.names(&env.drop_dir(SOURCE)),
        vec!["one.txt".to_string()]
    );
}
