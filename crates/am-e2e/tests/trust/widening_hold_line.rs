//! Trust test, story 4.18b (owner, 2026-12-17, PR 213's verify-only lows;
//! AD-16): the hold line (`agentic serve`'s startup line and `GET
//! /api/v1/config/hold`, both the reloader's `hold()`) fails closed.
//!
//! - A waiting migration: `held: true` and the words that say so, pinned
//!   exactly ("The project waits for a config migration (<file> from
//!   schema_version 1 to 2)"). Review round 2 of PR 213 added the words
//!   without a test that fails when they go.
//! - The migration listing fails (`am_config::migration_offers` errs: the
//!   project folder is gone): `migration_offers(..).unwrap_or_default()`
//!   read that as "no migration waits". It must hold and name the error:
//!   "cannot tell whether a config migration waits".
//!
//! The API used is in `support/grant.rs`. Written before the fix.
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

const WORKFLOW_FILE: &str = "workflows/hello.yaml";

fn hold_of(cli: &support::Cli, root: &Path, db: &Path) -> Arc<dyn am_server::ConfigReloader> {
    let project_id = am_config::read_company(root)
        .unwrap()
        .project_id
        .expect("an id");
    am_app::grant_hold::reloader(
        &cli.places,
        root,
        Arc::new(Store::open(db).unwrap()),
        &project_id,
    )
}

fn read(reloader: &Arc<dyn am_server::ConfigReloader>) -> ConfigHoldDto {
    reloader.hold().expect("the hold reads")
}

#[test]
fn the_migration_hold_says_which_file_waits_and_its_versions() {
    let (cli, root, db) = opened("scheduled");
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    hand_edit(
        &root,
        WORKFLOW_FILE,
        "schema_version: 2\n",
        "schema_version: 1\n",
    );
    let hold = read(&hold_of(&cli, &root, &db));
    assert!(hold.held, "{hold:?}");
    assert!(hold.widenings.is_empty(), "{hold:?}");
    assert!(
        hold.words.starts_with(
            "The project waits for a config migration (workflows/hello.yaml from schema_version 1 to 2)"
        ),
        "{}",
        hold.words
    );
    assert!(
        hold.words
            .contains("nothing runs on config a person has not accepted"),
        "{}",
        hold.words
    );
}

#[test]
fn a_migration_listing_that_fails_holds_and_names_the_error() {
    let (cli, root, db) = opened("scheduled");
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    let reloader = hold_of(&cli, &root, &db);
    assert!(!read(&reloader).held, "nothing is held before");

    // The project folder goes: the migration listing cannot be read.
    let gone = root.with_file_name("gone");
    std::fs::rename(&root, &gone).unwrap();
    let hold = read(&reloader);
    assert!(hold.held, "{hold:?}");
    assert!(
        hold.words
            .contains("cannot tell whether a config migration waits"),
        "the listing's error is named: {}",
        hold.words
    );
    assert!(
        hold.words.contains(&root.display().to_string()),
        "{}",
        hold.words
    );
}
