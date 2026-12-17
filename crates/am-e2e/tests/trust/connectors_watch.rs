//! Story 4.32 (4.7b) trust test (AD-39, AD-30): `agentic serve` watches
//! each Local Repository Source's drop folder (notify, plus a periodic
//! rescan, debounced) and starts story 4.7's loads itself; the API reports,
//! per Source, the files waiting, the held files, any hidden
//! `.loaded-<sha256>` file a crash mid-cleanup left, and the last load's
//! time, counts and failures.
//!
//! - a file dropped while the watch runs is loaded once, with no manual
//!   start (the rescan set far off, so the folder watch alone starts it);
//!   a kept file is never loaded again by later rescans;
//! - a file dropped while the watch was stopped is loaded by the rescan
//!   at its start;
//! - `GET /api/v1/sources/{id}/status` reports what is waiting and the last
//!   load; an unknown Source is 404.
//!
//! The watch is am-app's `drop_watch`, run in process on the drop-folder
//! fixture with the tests' extract child. No network beyond 127.0.0.1, no
//! model. Written before the watch exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

#[path = "support/server.rs"]
mod server;

use std::sync::Arc;
use std::time::{Duration, Instant};

use am_app::drop_watch::{DropWatch, WatchParts};
use am_app::runtime::Opened;
use am_domain::Clock;
use am_server::{AppState, FixtureRoute, bind, router_with_fixture, serve_router};
use am_testkit::FakeClock;
use drop_rig::{Env, isolated, sha256};
use server::{Rig, T0, TOKEN_HEADER, any_envelope};

/// The watch on `opened`, its rescan every `rescan`.
fn watch(env: &Env, opened: &Opened, rescan: Duration) -> DropWatch {
    watch_with(env, opened, rescan, Ok(isolated(&env.helper)))
}

/// [`watch`] with the extract helper `extract` (a retry after 60 s).
fn watch_with(
    env: &Env,
    opened: &Opened,
    rescan: Duration,
    extract: Result<am_app::extract::IsolatedCommand, String>,
) -> DropWatch {
    watch_retrying(env, opened, rescan, extract, Duration::from_secs(60))
}

/// [`watch_with`], its first retry after `retry`.
fn watch_retrying(
    env: &Env,
    opened: &Opened,
    rescan: Duration,
    extract: Result<am_app::extract::IsolatedCommand, String>,
    retry: Duration,
) -> DropWatch {
    am_app::drop_watch::spawn(WatchParts {
        places: env.places.clone(),
        root: env.root.clone(),
        layout: opened.layout.clone(),
        store: opened.store.handle(),
        extract,
        rescan,
        debounce: Duration::from_millis(200),
        retry,
        say: Arc::new(|_: &str| {}),
    })
}

/// Waits (at most 30 s) until `done` holds.
async fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn a_file_dropped_while_the_watch_runs_is_loaded_once() {
    let env = Env::confirmed();
    let opened = env.open();
    // Made before the watch starts, so the folder watch has its folder.
    drop_rig::private_dir(&env.drop_dir("kept"));
    let w = watch(&env, &opened, Duration::from_secs(3_600));
    tokio::time::sleep(Duration::from_millis(500)).await;
    env.put("kept", "dropped.txt", b"dropped while serving\n");
    until("the load of dropped.txt", || env.records("kept").len() == 1).await;
    // Later events and rescans never load the kept file again.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(env.records("kept").len(), 1);
    assert_eq!(env.reader().processed_files("kept").unwrap().len(), 1);
    assert_eq!(env.reader().load_runs("kept").unwrap().len(), 1);
    w.stop().await;
}

#[tokio::test]
async fn a_file_dropped_while_the_watch_was_stopped_is_loaded_by_the_rescan() {
    let env = Env::confirmed();
    let opened = env.open();
    let w = watch(&env, &opened, Duration::from_millis(300));
    tokio::time::sleep(Duration::from_millis(500)).await;
    w.stop().await;
    env.put("drops", "while-stopped.txt", b"dropped while stopped\n");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        env.records("drops").is_empty(),
        "nothing loads while stopped"
    );
    let w = watch(&env, &opened, Duration::from_millis(300));
    until("the rescan's load", || env.records("drops").len() == 1).await;
    // Archived after its load: nothing left to load, so no other load.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(env.reader().load_runs("drops").unwrap().len(), 1);
    assert_eq!(
        env.names(&env.archive_dir("drops")),
        vec!["while-stopped.txt"]
    );
    w.stop().await;
}

/// A server on `opened` whose status route reads through am-app's port,
/// and the sender that stops it.
async fn status_rig(env: &Env, opened: &Opened) -> (Rig, tokio::sync::oneshot::Sender<()>) {
    let dir = tempfile::tempdir().unwrap();
    let clock = FakeClock::at(T0);
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port)
        .clock(clock.clone() as Arc<dyn Clock>)
        .project_db(opened.layout.state_db())
        .project_writer(opened.store.writer())
        .source_status(Arc::new(am_app::sources::ProjectSourceStatus::new(
            env.places.clone(),
            env.root.clone(),
            opened.layout.clone(),
            opened.store.handle(),
        )))
        .build();
    let fixture = FixtureRoute::new();
    let router = router_with_fixture(state.clone(), fixture.clone());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = serve_router(listener, router, async move {
            let _ = stopped.await;
        })
        .await;
    });
    let rig = Rig {
        state,
        port,
        clock,
        fixture,
        store: Some(opened.store.handle()),
        runtime: Some(opened.layout.clone()),
        dir,
    };
    (rig, stop)
}

async fn status(rig: &Rig, source: &str) -> serde_json::Value {
    let r = rig
        .get(
            &format!("/api/v1/sources/{source}/status"),
            &[(TOKEN_HEADER, rig.token())],
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    serde_json::from_str(&r.body).unwrap()
}

#[tokio::test]
async fn the_status_route_reports_files_waiting_and_the_last_load() {
    let env = Env::confirmed();
    env.put("kept", "a.txt", b"first\n");
    env.put("kept", "b.txt", b"second\n");
    let ran = {
        let opened = env.open();
        let (rig, stop) = status_rig(&env, &opened).await;
        let before = status(&rig, "kept").await;
        assert_eq!(before["filesWaiting"], 2, "{before}");
        assert!(before["lastLoad"].is_null(), "{before}");
        let r = rig
            .get(
                "/api/v1/sources/nowhere/status",
                &[(TOKEN_HEADER, rig.token())],
            )
            .await;
        assert_eq!(r.status, 404, "{}", r.text());
        any_envelope(&r, 404);
        let _ = stop.send(());
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(rig);
        drop(opened);
        // A corrupt PDF fails; its load is the last one.
        env.put("kept", "broken.pdf", b"%PDF-1.7 not really a pdf");
        env.load("kept").await
    };
    assert_eq!(ran.code, 1, "{}", ran.all());
    // A hidden file a crash mid-cleanup left.
    let leftover = format!(".loaded-{}", sha256(b"left behind\n"));
    std::fs::write(env.drop_dir("kept").join(&leftover), b"left behind\n").unwrap();

    let opened = env.open();
    let (rig, _stop) = status_rig(&env, &opened).await;
    let after = status(&rig, "kept").await;
    assert_eq!(after["filesWaiting"], 0, "{after}");
    let last = &after["lastLoad"];
    assert_eq!(last["runId"], ran.run_id(), "{after}");
    assert_eq!(last["status"], "failed", "{after}");
    assert_eq!(last["loaded"], 2, "{after}");
    assert_eq!(last["failed"], 1, "{after}");
    assert!(
        last["startedAt"].as_str().is_some_and(|t| t.ends_with('Z')),
        "{after}"
    );
    assert!(last["finishedAt"].as_str().is_some(), "{after}");
    assert_eq!(after["leftovers"], serde_json::json!([leftover]), "{after}");
}

/// Review round 1, item 3: a file over the Source's `max_bytes_per_load`
/// can never be taken as it is, so it is not waiting and the watch starts
/// no load for it however often it looks; the status says why.
#[tokio::test]
async fn a_file_over_the_byte_limit_is_not_waiting_and_starts_no_load() {
    let env = Env::confirmed();
    let yaml = env.root.join("sources/kept.yaml");
    let text = std::fs::read_to_string(&yaml).unwrap();
    std::fs::write(&yaml, format!("{text}limits:\n  max_bytes_per_load: 16\n")).unwrap();
    env.put("kept", "large.txt", &[b'x'; 64]);
    // Review round 2, finding 3: told too large from its size alone,
    // before any hashing (it cannot even be read).
    let unread = env.put("kept", "unreadable.txt", &[b'y'; 64]);
    std::fs::set_permissions(&unread, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    let opened = env.open();
    let (rig, _stop) = status_rig(&env, &opened).await;
    let now = status(&rig, "kept").await;
    assert_eq!(now["filesWaiting"], 0, "{now}");
    assert_eq!(now["tooLarge"], 2, "{now}");
    let w = watch(&env, &opened, Duration::from_millis(200));
    tokio::time::sleep(Duration::from_secs(2)).await;
    w.stop().await;
    assert!(env.reader().load_runs("kept").unwrap().is_empty());
}

/// Review round 1, item 3: a load that took nothing (here the parser
/// cannot be isolated, a failure tried again later) starts no other load
/// on later looks while the folder is as it was, and raises one Failure
/// item, not one per look; a new file starts a load at once.
#[tokio::test]
async fn a_load_that_took_nothing_waits_for_the_folder_to_change() {
    let env = Env::confirmed();
    env.put("kept", "a.txt", b"words the parser never reads\n");
    let opened = env.open();
    let w = watch_with(
        &env,
        &opened,
        Duration::from_millis(200),
        Err("the parser cannot be isolated on this Mac".into()),
    );
    until("the first load", || {
        env.reader().load_runs("kept").unwrap().len() == 1
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let runs = env.reader().load_runs("kept").unwrap();
    assert_eq!(runs.len(), 1, "no load per look");
    let failures = runs
        .iter()
        .flat_map(|r| env.items(&r.id))
        .filter(|i| i.kind == am_domain::InboxKind::Failure)
        .count();
    assert_eq!(failures, 1);
    // The folder changes: a load starts, and takes the new file.
    env.put("kept", "picture.png", &drop_rig::png("watch"));
    until("the second load", || env.records("kept").len() == 1).await;
    assert_eq!(env.reader().load_runs("kept").unwrap().len(), 2);
    w.stop().await;
}

/// The load runs of `source` and the Failure items they raised.
fn loads_and_failures(env: &Env, source: &str) -> (usize, usize) {
    let runs = env.reader().load_runs(source).unwrap();
    let failures = runs
        .iter()
        .flat_map(|r| env.items(&r.id))
        .filter(|i| i.kind == am_domain::InboxKind::Failure)
        .count();
    (runs.len(), failures)
}

/// Review round 2, finding 1: a new file whose first load fails for a
/// cause outside it (no isolated parser) is tried again after the retry
/// wait, each wait twice the last (here 300 ms, 600 ms, 1.2 s), never at
/// every look.
#[tokio::test]
async fn a_new_file_that_fails_for_a_cause_outside_it_is_tried_again() {
    let env = Env::confirmed();
    env.put("kept", "a.txt", b"words the parser cannot read yet\n");
    let opened = env.open();
    let w = watch_retrying(
        &env,
        &opened,
        Duration::from_millis(100),
        Err("the parser cannot be isolated on this Mac".into()),
        Duration::from_millis(300),
    );
    until("a second try", || loads_and_failures(&env, "kept").0 >= 2).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    w.stop().await;
    let (loads, failures) = loads_and_failures(&env, "kept");
    assert!((2..=4).contains(&loads), "{loads} loads: tries back off");
    assert_eq!(failures, loads, "one Failure item per try");
}

/// Review round 2, finding 2: things no load ever takes (a subfolder, a
/// link) beside a file that failed for a cause outside it start no load
/// at each rescan; the retry waits its turn.
#[tokio::test]
async fn what_no_load_takes_does_not_start_a_load_at_every_rescan() {
    let env = Env::confirmed();
    env.put("kept", "a.txt", b"words the parser cannot read yet\n");
    std::fs::create_dir(env.drop_dir("kept").join("inner")).unwrap();
    std::os::unix::fs::symlink(
        env.drop_dir("kept").join("a.txt"),
        env.drop_dir("kept").join("link.txt"),
    )
    .unwrap();
    let opened = env.open();
    let w = watch_with(
        &env,
        &opened,
        Duration::from_millis(100),
        Err("the parser cannot be isolated on this Mac".into()),
    );
    until("the first load", || loads_and_failures(&env, "kept").0 == 1).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    w.stop().await;
    assert_eq!(loads_and_failures(&env, "kept"), (1, 1));
}
