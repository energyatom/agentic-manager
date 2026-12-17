//! Trust test, story 4.18a (R18; AD-16; Sofia REPLAN 2026-11-21, second
//! batch: "an apply never creates the first approved grant set and a
//! `project_id` write records History and audit only, so a project whose id
//! is minted on first open, restored, opened on a second Mac or copied is
//! held once"): a fixture copy with no `project_id` is given one by its
//! first open, and is still held; the mint writes no approved set, and
//! neither does a later app edit; once the owner confirms, it runs.
//!
//! The API pinned is in `support/grant.rs`. FakeLlm only. Written before
//! the record and the hold exist.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

use am_store::{GrantReason, Store};
use grant::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_id_less_copy_is_held_after_its_first_open_minted_the_id() {
    let cli = support::cli();
    let root = cli.copy_of("scheduled");
    assert_eq!(
        am_config::read_company(&root).unwrap().project_id,
        None,
        "the fixture has no id"
    );
    cli.open_once(&root);
    assert!(
        am_config::read_company(&root).unwrap().project_id.is_some(),
        "the first open minted the id"
    );
    let db = cli.db(&root);
    assert_eq!(set_rows(&db), 0, "the mint writes no approved set");
    assert!(approved(&db).is_none());
    assert!(
        !history_of(&db, "company.yaml").is_empty(),
        "the mint is recorded in History"
    );

    let ran = cli.run(&root, WORKFLOW, answering()).await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    assert!(held(&ran.all()), "{}", ran.all());
    assert_eq!(runs(&db), 0, "zero runs");

    // The app's own edit of a file never creates the first set.
    let store = Store::open(&db).unwrap();
    app_edit_description(&store, &root, APP_DESCRIPTION);
    assert_eq!(set_rows(&db), 0, "an apply never creates the first set");
    let ran = cli.run(&root, WORKFLOW, answering()).await;
    assert!(held(&ran.all()), "{}", ran.all());
    assert_eq!(runs(&db), 0);

    // Confirmed once by the owner, it runs.
    approve(&store, &root, GrantReason::FirstLoad);
    drop(store);
    let ran = cli.run(&root, WORKFLOW, answering()).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(!held(&ran.all()), "{}", ran.all());
    assert_eq!(runs(&db), 1);
}
