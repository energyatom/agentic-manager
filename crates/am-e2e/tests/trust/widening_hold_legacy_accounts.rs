//! Trust test, story 5.22 (AD-16 *A project that still holds
//! `models/accounts.yaml`*; AD-15 *Migrate while the project is open*): such a
//! project opens held, also when everything it grants is approved, and Reload
//! is not refused for that file alone. No confirmation lifts this hold: only
//! Migrate, or the file going, does, and any other widening still holds then.
//!
//! No model, no key, no network beyond 127.0.0.1. Written first.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

#[path = "../../../am-app/tests/support/account_desk.rs"]
mod account_desk;

use std::sync::Arc;

use am_domain::net::EgressDirectory;
use am_domain::{AuditSink, EgressClient};
use am_server::MigrateAsk;
use am_store::{GrantReason, Store};
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeSecretStore};
use grant::*;

const OLD_FILE: &str = "models/accounts.yaml";
const OLD: &str =
    "schema_version: 2\naccounts:\n  - id: cloud\n    provider: anthropic\n    secret_ref: cloud\n";
/// Where the hold's words send the person.
const CARD: &str = "Models & Costs";

fn put_old_file(root: &std::path::Path) {
    std::fs::create_dir_all(root.join("models")).unwrap();
    std::fs::write(root.join(OLD_FILE), OLD).unwrap();
}

/// Everything approved and the old file there: held for that file, naming
/// Migrate and where it is, with nothing to confirm; no run starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_approved_project_with_the_old_file_opens_held_naming_migrate() {
    let (cli, root, db) = opened("scheduled");
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    put_old_file(&root);
    let s = served_on(cli, root).await;

    let hold = s.hold().await;
    assert!(hold.held, "{hold:?}");
    assert!(hold.widenings.is_empty(), "nothing to confirm: {hold:?}");
    for part in [OLD_FILE, "Migrate", CARD] {
        assert!(hold.words.contains(part), "{part}: {}", hold.words);
    }
    assert!(!hold.words.contains("config has errors"), "{}", hold.words);
    let r = s.start_manual("old-file").await;
    assert!(r.status >= 400, "{}", r.text());
    assert!(s.start_scheduled().await.is_err());
    assert_eq!(runs(&s.db), 0);

    // Not an outside change that a Reload would take in.
    assert!(
        !hold.changed_files.iter().any(|f| f == OLD_FILE),
        "{hold:?}"
    );
}

/// A widening beside the old file: Reload shows and takes in the widening
/// alone, and the project is still held for the file until it goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reload_takes_in_a_widening_and_the_old_file_still_holds() {
    let (cli, root, db) = opened("scheduled");
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    put_old_file(&root);
    widen(&root);
    let s = served_on(cli, root).await;

    let session = s.rig.sign_in().await;
    let mut ws = s.rig.events_with_session(&session, None).await;
    let (issued, token) = s.call_one(&session, &mut ws).await;
    let shown = preview_sentences(&issued);
    assert!(any_holds(&shown, HOST_SENTENCE), "{shown:?}");
    assert!(!any_holds(&shown, OLD_FILE), "{shown:?}");
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());

    let hold = s.hold().await;
    assert!(hold.held, "the file still holds: {hold:?}");
    assert!(hold.words.contains("Migrate"), "{}", hold.words);
    assert!(history_of(&s.db, OLD_FILE).is_empty(), "never taken in");

    std::fs::remove_file(s.root.join(OLD_FILE)).unwrap();
    let hold = s.hold().await;
    assert!(!hold.held, "gone, nothing else waits: {hold:?}");
}

/// Migrate from the card with another widening waiting: the file's hold goes,
/// the widening's stays and still needs its own Reload confirmation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn migrate_lifts_only_the_old_files_hold() {
    let (cli, root, db) = opened("scheduled");
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    put_old_file(&root);
    widen(&root);
    let s = served_on(cli, root).await;
    let layout = s.cli.layout(&s.root).expect("opened once");
    let project_id = am_config::read_company(&s.root)
        .unwrap()
        .project_id
        .expect("an id");
    let sets = set_rows(&s.db);
    let desk = account_desk::desk_on(
        &s.cli.places,
        Arc::new(FakeProjectIdentity::new("Test Mac")),
        FakeSecretStore::new(),
        Arc::new(|_: Arc<dyn EgressDirectory>, _: Arc<dyn AuditSink>| {
            FakeEgress::new() as Arc<dyn EgressClient>
        }),
        account_desk::no_check(),
        Some(account_desk::reads(&s.root, &layout, &project_id, &s.store)),
    );
    let ask = || MigrateAsk {
        renames: Vec::new(),
        rollback: false,
    };

    let planned = desk.plan_migrate(ask()).unwrap_or_else(|r| panic!("{r:?}"));
    assert!(s.hold().await.words.contains("Migrate"), "only planned");
    desk.migrate(account_desk::person(), ask(), planned.binding)
        .unwrap_or_else(|r| panic!("{r:?}"));

    assert!(!s.root.join(OLD_FILE).exists());
    let hold = s.hold().await;
    assert!(hold.held, "the widening still holds: {hold:?}");
    assert!(hold.words.contains(HOST_SENTENCE), "{}", hold.words);
    assert!(!hold.words.contains("Migrate"), "{}", hold.words);
    assert!(s.start_scheduled().await.is_err());
    assert_eq!(set_rows(&s.db), sets, "a migrate approves nothing");

    let session = s.rig.sign_in().await;
    let mut ws = s.rig.events_with_session(&session, None).await;
    let (issued, token) = s.call_one(&session, &mut ws).await;
    assert!(any_holds(&preview_sentences(&issued), HOST_SENTENCE));
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let hold = s.hold().await;
    assert!(!hold.held, "{hold:?}");
}

/// Removing the file lifts only its own hold.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_widening_holds_once_the_file_is_gone() {
    let (cli, root, db) = opened("scheduled");
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    put_old_file(&root);
    widen(&root);
    let s = served_on(cli, root).await;
    std::fs::remove_file(s.root.join(OLD_FILE)).unwrap();
    let hold = s.hold().await;
    assert!(hold.held, "{hold:?}");
    assert!(hold.words.contains(HOST_SENTENCE), "{}", hold.words);
}
