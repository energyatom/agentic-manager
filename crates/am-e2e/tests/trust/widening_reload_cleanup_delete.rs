//! Trust test, story 4.18c (R18; AD-15, AD-16; owner, 2026-12-17: PR 211
//! Q1, PR 217 Q1): `cleanup: delete` is lifted behind the typed Source id.
//! A hand edit setting it after the owner's approval is held at startup
//! and at Reload, like every widening; the Reload's confirming call is
//! refused, its token used up and nothing written, unless it carries the
//! Source's id typed (`typedSourceIds`); with it, the change is taken in.
//!
//! FakeLlm only. Written before the change.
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
use serde_json::json;

const SENTENCE: &str = "Sets the Source drops to delete each dropped file permanently";

fn typed(token: &str, ids: &[&str]) -> String {
    json!({"confirmToken": token, "typedSourceIds": ids}).to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cleanup_delete_is_confirmed_only_with_the_source_id_typed() {
    let cli = support::cli();
    let root = cli.copy_of("drop-folder");
    cli.open_once(&root);
    let db = cli.db(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    hand_edit(
        root.as_path(),
        "sources/drops.yaml",
        "output:",
        "cleanup: delete\noutput:",
    );

    let s = served_on(cli, root).await;
    let hold = s.hold().await;
    assert!(hold.held, "{hold:?}");
    let session = s.rig.sign_in().await;
    let mut ws = s.rig.events_with_session(&session, None).await;

    let (issued, token) = s.call_one(&session, &mut ws).await;
    let shown = preview_sentences(&issued);
    assert!(any_holds(&shown, SENTENCE), "{shown:?}");
    assert!(
        issued.words.contains("type") && issued.words.contains("drops"),
        "call 1 asks for the Source id typed: {}",
        issued.words
    );
    // Story 5.20, security review round 1 (M2): call 1 also names the ids
    // to type as data, so the UI never reads them out of the words.
    let wire = serde_json::to_value(&issued).unwrap();
    assert_eq!(wire["sourceIdsToType"], json!(["drops"]), "{wire}");

    // The token alone: refused, nothing written, the token used up.
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(r.status, 422, "{}", r.text());
    assert_eq!(code(&r), "typed-source-id-required", "{}", r.text());
    assert!(r.body.contains("drops"), "{}", r.body);
    assert_eq!(s.approved().unwrap().version, 1, "nothing written");
    let again = s.reload(&session, &typed(&token, &["drops"])).await;
    assert_eq!(again.status, 403, "the token is used up: {}", again.text());

    // Another id typed: refused the same way.
    let (_, token) = s.call_one(&session, &mut ws).await;
    let r = s.reload(&session, &typed(&token, &["other"])).await;
    assert_eq!(r.status, 422, "{}", r.text());
    assert_eq!(s.approved().unwrap().version, 1, "nothing written");

    // The id typed: taken in.
    let (_, token) = s.call_one(&session, &mut ws).await;
    let r = s.reload(&session, &typed(&token, &["drops"])).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(s.approved().unwrap().version, 2);
    assert!(!s.hold().await.held);
}

/// The copy, approved, then hand-edited to `cleanup: delete`, and served.
async fn deleting() -> Served {
    let cli = support::cli();
    let root = cli.copy_of("drop-folder");
    cli.open_once(&root);
    let db = cli.db(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    hand_edit(
        root.as_path(),
        "sources/drops.yaml",
        "output:",
        "cleanup: delete\noutput:",
    );
    served_on(cli, root).await
}

fn project_id(root: &std::path::Path) -> String {
    am_config::read_company(root)
        .unwrap()
        .project_id
        .expect("an id")
        .to_string()
}

fn held_notices(s: &Served) -> Vec<am_store::NoticeRow> {
    s.store
        .reader()
        .unwrap()
        .open_notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == am_store::NOTICE_CONFIG_HELD)
        .collect()
}

/// Review round 1 of PR 219 (item 1): a token that is not valid (stale,
/// another session's, made up) is a 403 that repeats nothing, even when the
/// Source id is not typed; the typed-id check runs only after the token is
/// taken.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_that_is_not_valid_is_a_403_before_the_typed_id_check() {
    let s = deleting().await;
    let session = s.rig.sign_in().await;
    let mut ws = s.rig.events_with_session(&session, None).await;
    let (_, _token) = s.call_one(&session, &mut ws).await;
    let r = s.reload(&session, &with_token("not-a-token")).await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert!(!r.body.contains("drops"), "{}", r.body);
    assert_eq!(s.approved().unwrap().version, 1, "nothing written");
}

/// Review round 1 of PR 219 (item 3): the reloader itself refuses a
/// Reload that sets `cleanup: delete` without that Source id typed, with
/// nothing written, whatever route calls it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reloader_itself_refuses_an_untyped_source_id() {
    let s = deleting().await;
    let reloader = am_app::grant_hold::reloader(
        &s.cli.places,
        &s.root,
        s.store.clone(),
        &project_id(&s.root),
    );
    let preview = reloader.check().unwrap_or_else(|r| panic!("{}", r.words));
    let refused = reloader.reload(
        grant::person(),
        &preview.files_hash,
        &preview.widenings,
        &["other".to_string()],
    );
    let Err(refusal) = refused else {
        panic!("taken in without the typed id");
    };
    assert_eq!(refusal.kind, am_server::ReloadRefusalKind::UntypedSource);
    assert!(refusal.words.contains("drops"), "{}", refusal.words);
    assert_eq!(s.approved().unwrap().version, 1, "nothing written");
    reloader
        .reload(
            grant::person(),
            &preview.files_hash,
            &preview.widenings,
            &["drops".to_string()],
        )
        .unwrap_or_else(|r| panic!("{}", r.words));
    assert_eq!(s.approved().unwrap().version, 2);
}

/// Review round 1 of PR 219 (item 2 and the serve seam): serve's startup
/// says the hold and puts one `config_held` notice in the Inbox; saying it
/// again keeps one; the person's confirmed Reload lifts the hold and, once
/// a fresh hold says not held, closes it (verify of the round-1 commit).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn serve_startup_raises_one_notice_and_the_confirmed_reload_closes_it() {
    let s = deleting().await;
    let reloader = am_app::grant_hold::reloader(
        &s.cli.places,
        &s.root,
        s.store.clone(),
        &project_id(&s.root),
    );
    let mut said: Vec<String> = Vec::new();
    am_app::grant_hold::announce_hold(reloader.as_ref(), &s.store, &mut |l: &str| {
        said.push(l.to_string())
    });
    am_app::grant_hold::announce_hold(reloader.as_ref(), &s.store, &mut |l: &str| {
        said.push(l.to_string())
    });
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].starts_with("agentic: held:"), "{said:?}");
    let open = held_notices(&s);
    assert_eq!(open.len(), 1, "{open:?}");

    let session = s.rig.sign_in().await;
    let mut ws = s.rig.events_with_session(&session, None).await;
    let (_, token) = s.call_one(&session, &mut ws).await;
    let r = s.reload(&session, &typed(&token, &["drops"])).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(held_notices(&s).is_empty(), "the hold's notice is closed");
    let closed = s
        .store
        .reader()
        .unwrap()
        .notice(&open[0].id)
        .unwrap()
        .unwrap();
    assert_eq!(closed.status, "dismissed");
    assert!(
        closed
            .dismissed_by
            .as_deref()
            .unwrap_or("")
            .contains("owner"),
        "{closed:?}"
    );
}

fn reloader_of(s: &Served) -> Arc<dyn am_server::ConfigReloader> {
    am_app::grant_hold::reloader(
        &s.cli.places,
        &s.root,
        s.store.clone(),
        &project_id(&s.root),
    )
}

fn announce(s: &Served, reloader: &dyn am_server::ConfigReloader) -> Vec<String> {
    let mut said = Vec::new();
    am_app::grant_hold::announce_hold(reloader, &s.store, &mut |l: &str| said.push(l.to_string()));
    said
}

/// Verify of PR 219's round-1 commit (MEDIUM, way b): the approval records
/// the files as the Reload looked at them; an edit on disk after that look
/// leaves the project held, so the approval leaves the notice open, and
/// the hold's words refresh it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_approval_of_files_edited_since_leaves_the_notice_open() {
    let cli = support::cli();
    let root = cli.copy_of("drop-folder");
    cli.open_once(&root);
    let db = cli.db(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    let looked = am_config::grant_files(&root);
    hand_edit(
        root.as_path(),
        "sources/drops.yaml",
        "output:",
        "cleanup: delete\noutput:",
    );
    let s = served_on(cli, root).await;
    let reloader = reloader_of(&s);
    let said = announce(&s, reloader.as_ref());
    let open = held_notices(&s);
    assert_eq!(open.len(), 1, "{said:?}");

    s.store
        .writer()
        .approve_grant_set(
            grant::person(),
            am_store::GrantApproval {
                reason: GrantReason::Reload,
                files: looked,
                outside_edits: Vec::new(),
                widened: Vec::new(),
            },
        )
        .unwrap();
    let hold = reloader.hold().unwrap();
    assert!(hold.held, "the edit after the look still holds: {hold:?}");
    assert_eq!(
        held_notices(&s).len(),
        1,
        "the approval does not close the notice of a hold that stands"
    );
    announce(&s, reloader.as_ref());
    let still = held_notices(&s);
    assert_eq!(still.len(), 1);
    assert_eq!(still[0].id, open[0].id);
}

/// Verify of PR 219's round-1 commit (MEDIUM, way c): while a config
/// migration waits, a person's Reload leaves the project held, so the
/// notice stays open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_migration_keeps_the_notice_open_through_a_reload() {
    let cli = support::cli();
    let root = cli.copy_of("scheduled");
    cli.open_once(&root);
    let db = cli.db(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    hand_edit(
        &root,
        "workflows/hello.yaml",
        "schema_version: 2\n",
        "schema_version: 1\n",
    );
    let s = served_on(cli, root).await;
    let reloader = reloader_of(&s);
    let said = announce(&s, reloader.as_ref());
    assert_eq!(held_notices(&s).len(), 1, "{said:?}");
    // An older file is a load error, so the Reload is refused before any
    // approval: an approval cannot go through while a migration waits.
    let Err(refused) = reloader.check() else {
        panic!("a Reload was offered while a migration waits");
    };
    assert!(refused.words.contains("errors"), "{}", refused.words);
    let r = reloader.reload(grant::person(), "", &[], &[]);
    assert!(r.is_err(), "nothing is taken in");
    assert_eq!(s.approved().unwrap().version, 1, "nothing written");
    assert!(reloader.hold().unwrap().held);
    assert_eq!(held_notices(&s).len(), 1, "the notice stays open");
}

/// A Reload by anyone but a person is refused and leaves the notice open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reload_by_the_app_is_refused_and_leaves_the_notice() {
    let s = deleting().await;
    let reloader = reloader_of(&s);
    announce(&s, reloader.as_ref());
    assert_eq!(held_notices(&s).len(), 1);
    let preview = reloader.check().unwrap_or_else(|r| panic!("{}", r.words));
    let r = reloader.reload(
        am_domain::Actor::System {
            component: "server".into(),
        },
        &preview.files_hash,
        &preview.widenings,
        &["drops".to_string()],
    );
    assert!(r.is_err(), "the app does not confirm a Reload");
    assert_eq!(s.approved().unwrap().version, 1, "nothing written");
    assert_eq!(held_notices(&s).len(), 1, "the notice stays open");
}

/// The body stays strict: a misspelt field is refused before anything is
/// looked at.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_body_field_is_still_refused() {
    let cli = support::cli();
    let root = cli.copy_of("drop-folder");
    cli.open_once(&root);
    let db = cli.db(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    hand_edit(
        root.as_path(),
        "sources/drops.yaml",
        "output:",
        "cleanup: delete\noutput:",
    );
    let s = served_on(cli, root).await;
    let session = s.rig.sign_in().await;
    let r = s
        .reload(&session, &json!({"typedSourceId": "drops"}).to_string())
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
}
