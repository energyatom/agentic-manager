//! Story 12.2 trust test (AD-20, AD-39; DR-538, DR-531): Stop everything
//! pressed while a page load or a Source test gets ready means no request,
//! robots.txt included; and a load whose own ending could not be written
//! does not block its Source.
//!
//! Written before the mark is taken at the start of the request.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/egress.rs"]
mod egress;

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

#[path = "support/web.rs"]
mod web;

use std::sync::Arc;
use std::time::Duration;

use am_app::web_sources::ProjectSources;
use am_domain::Actor;
use am_server::{SourceDesk, SourceRefusal};
use am_store::WriteCommand;
use web::*;

fn desk(w: &Web) -> (ProjectSources, am_app::runtime::Opened) {
    let opened = w.env.open();
    let mut desk = ProjectSources::new(
        w.env.places.clone(),
        w.env.root.clone(),
        Arc::new(opened.store.handle()),
        egress_over(&w.transport),
    );
    desk.parser = Some(Ok(drop_rig::isolated(&w.env.helper)));
    (desk, opened)
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn words(refusal: SourceRefusal) -> String {
    match refusal {
        SourceRefusal::Terminal(why) | SourceRefusal::Refused(why) => why,
    }
}

/// Starts `asked` and leaves it where it first waits: its checks, before
/// any request. The checks run on another thread, so they never end here.
async fn begun<T>(asked: &mut am_domain::BoxFuture<T>) {
    tokio::select! {
        biased;
        _ = asked => panic!("it was answered before its checks ended"),
        () = std::future::ready(()) => {}
    }
}

fn stop(opened: &am_app::runtime::Opened) {
    let stop = WriteCommand::SetGlobalStop { nonce: None };
    opened.store.writer().exec(owner(), stop).unwrap();
}

#[tokio::test]
async fn a_stop_while_a_load_gets_ready_sends_nothing() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    let (desk, opened) = desk(&w);
    let mut asked = desk.load("listing".into());
    begun(&mut asked).await;
    stop(&opened);
    let answer = asked.await;
    // Long enough for a load that did start to ask for robots.txt.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(w.requested().is_empty(), "{:?}", w.requested());
    let why = words(answer.expect_err("the load is refused"));
    assert!(why.contains("Stop everything was pressed"), "{why}");
    assert!(w.env.reader().load_runs("listing").unwrap().is_empty());

    // The next one is a person's, after the stop: it runs (AD-20).
    assert!(desk.load("listing".into()).await.unwrap().is_some());
    desk.close().await;
}

#[tokio::test]
async fn a_stop_while_a_test_gets_ready_sends_nothing() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    let (desk, opened) = desk(&w);
    let mut asked = desk.test("listing".into());
    begun(&mut asked).await;
    stop(&opened);
    let answer = asked.await;
    assert!(w.requested().is_empty(), "{:?}", w.requested());
    let why = words(answer.expect_err("the test is refused"));
    assert!(why.contains("Stop everything was pressed"), "{why}");
}

/// DR-531: the store refuses to end the load (a full disk, say). Once it
/// writes again, the next load of the Source ends the old one and runs,
/// with no restart of the app.
#[tokio::test]
async fn a_load_whose_ending_failed_does_not_block_the_next() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    let (desk, _opened) = desk(&w);
    let db = rusqlite::Connection::open(w.env.layout.state_db()).unwrap();
    db.busy_timeout(Duration::from_secs(10)).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_ending BEFORE UPDATE OF status ON runs WHEN NEW.status <> 'running' BEGIN SELECT RAISE(ABORT, 'canary'); END;",
    )
    .unwrap();
    let first = desk.load("listing".into()).await.unwrap().unwrap();
    while w.report(&first).is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Its ending has been tried and refused by then.
    tokio::time::sleep(Duration::from_millis(500)).await;
    db.execute_batch("DROP TRIGGER no_ending").unwrap();
    let status = |id: &str| {
        let runs = w.env.reader().load_runs("listing").unwrap();
        runs.iter().find(|r| r.id == id).unwrap().status.clone()
    };
    assert_eq!(status(&first), "running", "its ending was not written");

    let second = desk
        .load("listing".into())
        .await
        .map_err(words)
        .expect("the next load runs")
        .unwrap();
    assert_eq!(status(&first), "failed", "the old one is ended");
    for _ in 0..600 {
        if status(&second) != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(status(&second), "succeeded");
}
