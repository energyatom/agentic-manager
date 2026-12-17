//! Trust test, story 4.18a, review round 1 of PR 213, finding 5 (LOW;
//! AD-16): while the project's config has errors nothing starts, so the
//! hold must not say "not held". `GET /api/v1/config/hold` and the startup
//! line of `agentic serve` (both read the reloader's `hold()`) say
//! `held: true`, with words naming the config error.
//!
//! Pinned (tester, review round 1): with a config that does not load,
//! `ConfigHoldDto { held: true, widenings: [], words }`, `words` naming the
//! error (here the unknown seat) and saying nothing runs until it is fixed;
//! `ConfigReloader::hold()` (what `agentic serve`'s startup line reads,
//! `crates/am-app/src/main.rs`) gives the same.
//!
//! The API used is in `support/grant.rs`. No model, no network beyond
//! 127.0.0.1.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

use std::sync::Arc;

use am_store::{GrantReason, Store};
use grant::*;

/// The hand edit that breaks the config: the step names a seat there is not.
const UNKNOWN_SEAT: &str = "nobody";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_config_with_errors_is_held_at_the_hold_route_and_the_startup_line() {
    let (cli, root, db) = opened("scheduled");
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    hand_edit(
        &root,
        "workflows/hello.yaml",
        "    seat: alpha\n",
        &format!("    seat: {UNKNOWN_SEAT}\n"),
    );
    assert!(
        am_config::load(&root).unwrap().snapshot.is_none(),
        "the hand edit leaves the config with an error"
    );

    // What `agentic serve` says at startup: the reloader's hold.
    let project_id = am_config::read_company(&root)
        .unwrap()
        .project_id
        .expect("an id");
    let reloader = am_app::grant_hold::reloader(
        &cli.places,
        &root,
        Arc::new(Store::open(&db).unwrap()),
        &project_id,
    );
    let startup = reloader.hold().expect("the hold reads");
    assert!(
        startup.held,
        "the startup line says held while the config has errors: {startup:?}"
    );
    assert!(startup.words.contains(UNKNOWN_SEAT), "{}", startup.words);

    // `GET /api/v1/config/hold`.
    let s = served_on(cli, root).await;
    let hold = s.hold().await;
    assert!(hold.held, "{hold:?}");
    assert!(!hold.first_load, "{hold:?}");
    assert!(hold.widenings.is_empty(), "{hold:?}");
    assert!(hold.words.contains(UNKNOWN_SEAT), "{}", hold.words);
    assert_eq!(runs(&s.db), 0);
}
