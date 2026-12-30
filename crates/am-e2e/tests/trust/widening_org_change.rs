//! Trust test (story 5.10; AD-15, AD-16; DR-545, owner, 2026-12-30): a
//! change of the org chart that widens, and an Undo that gives access back,
//! take two calls and the single-use token sent on the session's own socket.
//! Through the real routes, the real desk and the real config writer: without
//! that token, with a used one, one of another change, or the CLI's, no file
//! is made, moved, put back or deleted.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/account_card.rs"]
mod card;
#[path = "support/egress.rs"]
mod net;
#[path = "support/rule_12.rs"]
mod rule12;
#[path = "support/server.rs"]
mod server;

use std::sync::{Arc, Mutex};

use am_app::config_edit;
use am_app::org_desk::{OrgDeskParts, desk};
use am_app::runtime::Opened;
use am_domain::Clock;
use am_server::{AppState, bind, router, serve_router};
use am_testkit::{FakeClock, FakeSecretStore};
use card::{Card, with};
use rule12::{Env, Recording};
use serde_json::{Value, json};
use server::T0;

const CHANGE: &str = "/api/v1/org/change";
const UNDO: &str = "/api/v1/config/undo";
const FAR: &str = "seats/far.md";

async fn serve(env: &Env, opened: &Opened) -> Card {
    let store = Arc::new(opened.store.handle());
    let editor = config_edit::open_on_this_mac(&env.places, &env.root, &store);
    let clock = FakeClock::at(T0);
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port)
        .clock(clock.clone() as Arc<dyn Clock>)
        .config_editor(editor.clone())
        .org_desk(desk(OrgDeskParts {
            root: env.root.clone(),
            editor,
        }))
        .build();
    let app = router(state.clone());
    tokio::spawn(async move {
        let _ = serve_router(listener, app, std::future::pending()).await;
    });
    Card {
        port,
        state,
        clock,
        store: Recording::new(&FakeSecretStore::new()),
        seen: Mutex::new(Vec::new()),
    }
}

/// A new seat on a cloud Account the person picked.
fn far(name: &str) -> Value {
    json!({ "change": {
        "kind": "create-seat", "name": name, "role": "writer", "team": "core",
        "reportsTo": null, "model": { "account": "cloud", "model": "example-large" },
    } })
}

#[tokio::test]
async fn a_widening_change_and_a_widening_undo_need_the_sessions_own_token() {
    let env = rule12::env();
    let opened = env.open();
    let app = serve(&env, &opened).await;
    let mut me = app.browser().await;
    let has = || env.root.join(FAR).exists();

    // The create: not in one call, not with another change's token, not by
    // the CLI's; then with its own, once.
    let (first, token) = app.ask(&mut me, CHANGE, &far("Far")).await;
    assert!(first.body.contains("Account cloud"), "{}", first.body);
    let confirmed = |body: Value, token: &str| with(body, json!({ "confirmToken": token }));
    let r = app
        .post(&me, CHANGE, &confirmed(far("Other"), &token))
        .await;
    assert_eq!(r.status, 403, "{}", r.body);
    let r = app.post(&me, CHANGE, &confirmed(far("Far"), &token)).await;
    assert_eq!(r.status, 403, "burnt by the wrong change: {}", r.body);
    assert_ne!(app.cli(CHANGE, &far("Far")).await.status, 200);
    assert!(!has() && !env.root.join("seats/other.md").exists());
    let (_, token) = app.ask(&mut me, CHANGE, &far("Far")).await;
    let r = app.post(&me, CHANGE, &confirmed(far("Far"), &token)).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let made = std::fs::read(env.root.join(FAR)).unwrap();

    // The removal takes access away: one call. Its Undo gives it back.
    let r = app.get(&me, "/api/v1/seats/far/removal").await;
    let removal: Value = serde_json::from_str(&r.body).unwrap();
    let remove = json!({ "change": {
        "kind": "remove-seat", "seat": "far", "beforeSha256": removal["beforeSha256"],
    } });
    let r = app.post(&me, CHANGE, &remove).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(!has());
    let (first, undo) = app.ask(&mut me, UNDO, &json!({})).await;
    assert!(first.body.contains("Account cloud"), "{}", first.body);
    let r = app.post(&me, UNDO, &confirmed(json!({}), &token)).await;
    assert_eq!(r.status, 403, "a used token: {}", r.body);
    assert!(!has());
    let r = app.post(&me, UNDO, &confirmed(json!({}), &undo)).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(std::fs::read(env.root.join(FAR)).unwrap(), made);
}
