//! Trust test, story 4.18a, review round 2 of PR 213, finding L5 (LOW;
//! AD-16): starts are refused while a config migration waits, and while a
//! non-widening outside change of an app-written file waits for Reload,
//! so the hold must not say "not held" then. `GET /api/v1/config/hold`
//! and the startup line of `agentic serve` (both read the reloader's
//! `hold()`) say `held: true`, with words naming the reason.
//!
//! Pinned (tester, review round 2):
//! - a migration waits (a config file older than this app's
//!   `schema_version`, offered by `am_config::migration_offers`):
//!   `held: true`, `widenings: []`, `words` naming the file and saying a
//!   migration waits (the word "migrat"). An older file is also a load
//!   error (`checks.rs`: "the file waits for its migration"), so the
//!   config-error hold of review round 1 already covers this case: this
//!   test passes before the fix and guards it as a regression test.
//! - a non-widening outside change of an app-written file waits for
//!   Reload: `held: true`, `widenings: []`, `words` naming the file and
//!   Reload, never "Nothing is held".
//!
//! The API used is in `support/grant.rs`. No model, no network beyond
//! 127.0.0.1. Written before the fix.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

use std::path::Path;
use std::sync::Arc;

use am_api::ConfigHoldDto;
use am_store::{GrantReason, Store};
use grant::*;

/// The workflow file the migration case steps back one version.
const WORKFLOW_FILE: &str = "workflows/hello.yaml";

/// The reloader's `hold()`: what `agentic serve` says at startup.
fn startup_hold(cli: &support::Cli, root: &Path, db: &Path) -> ConfigHoldDto {
    let project_id = am_config::read_company(root)
        .unwrap()
        .project_id
        .expect("an id");
    let reloader = am_app::grant_hold::reloader(
        &cli.places,
        root,
        Arc::new(Store::open(db).unwrap()),
        &project_id,
    );
    reloader.hold().expect("the hold reads")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_migration_is_held_at_the_hold_route_and_the_startup_line() {
    let (cli, root, db) = opened("scheduled");
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    hand_edit(
        &root,
        WORKFLOW_FILE,
        "schema_version: 2\n",
        "schema_version: 1\n",
    );
    let offers = am_config::migration_offers(&root).unwrap();
    assert!(
        offers.iter().any(|o| o.file == WORKFLOW_FILE),
        "the hand edit leaves a migration waiting: {offers:?}"
    );

    let startup = startup_hold(&cli, &root, &db);
    assert!(
        startup.held,
        "the startup line says held while a migration waits: {startup:?}"
    );
    assert!(startup.widenings.is_empty(), "{startup:?}");
    assert!(startup.words.contains("migrat"), "{}", startup.words);
    assert!(startup.words.contains(WORKFLOW_FILE), "{}", startup.words);

    let s = served_on(cli, root).await;
    let hold = s.hold().await;
    assert!(hold.held, "{hold:?}");
    assert!(hold.words.contains("migrat"), "{}", hold.words);
    assert!(hold.words.contains(WORKFLOW_FILE), "{}", hold.words);
    assert_eq!(runs(&s.db), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_non_widening_outside_change_waiting_for_reload_is_held() {
    let (cli, root, db) = opened("scheduled");
    {
        let store = Store::open(&db).unwrap();
        approve(&store, &root, GrantReason::FirstLoad);
        app_edit_description(&store, &root, APP_DESCRIPTION);
    }
    hand_edit(&root, SEAT, APP_DESCRIPTION, "Answers briefly");
    assert!(
        am_config::load(&root).unwrap().snapshot.is_some(),
        "the config still loads (not the config-error hold)"
    );

    let startup = startup_hold(&cli, &root, &db);
    assert!(
        startup.held,
        "the startup line says held while an outside change waits for Reload: {startup:?}"
    );
    assert!(startup.widenings.is_empty(), "widens nothing: {startup:?}");
    assert!(startup.words.contains(SEAT), "{}", startup.words);
    assert!(startup.words.contains("Reload"), "{}", startup.words);
    assert!(
        !startup.words.contains("Nothing is held"),
        "{}",
        startup.words
    );

    let s = served_on(cli, root).await;
    let hold = s.hold().await;
    assert!(hold.held, "{hold:?}");
    assert!(hold.widenings.is_empty(), "{hold:?}");
    assert!(hold.words.contains(SEAT), "{}", hold.words);
    assert!(hold.words.contains("Reload"), "{}", hold.words);
    assert_eq!(runs(&s.db), 0);
}
