//! Trust test, story 4.18a (R18; AD-15, AD-16; DR-037, DR-038, DR-106):
//! an outside edit that widens holds every start until a person confirms
//! it through the Reload's two-step confirmation.
//!
//! - A same-user process (the owner-child harness, `ChildPlan.edit`) adds a
//!   host and a capability to a seat file and tries the Reload route with
//!   the CLI token and every token-like value it finds: every attempt is
//!   refused and the approved set is unchanged; the API's manual start, a
//!   schedule's fire and `agentic run` all refuse with words naming each
//!   widening, and zero runs start; `GET /api/v1/config/hold` lists both.
//! - The two-step Reload (a session with a live socket): call 1 is a 202
//!   with the list and nothing written; a token used by another session,
//!   an expired one or a replayed one is refused; call 2 with the token
//!   writes the `outside_edit` History entry, one `config.widened` note per
//!   widening and version 2 (`reload`); starts run again.
//! - A file changed between the calls refuses the token.
//! - An edit that widens nothing reloads in one call.
//! - With no server, `agentic run` is held the same way.
//! - A set whose hash does not match is held (fail closed).
//! - An app write over a held outside edit of the same file keeps the
//!   file's approved bytes in the set: still held.
//!
//! The API pinned is in `support/grant.rs`. FakeLlm only; no network beyond
//! 127.0.0.1. Written before the record, the hold and the route exist.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

#[path = "support/owner_child.rs"]
mod owner_child;

use am_api::ConfigReloadedDto;
use am_domain::runtime::AppDataLayout;
use am_store::{GrantReason, Store};
use grant::*;
use owner_child::{ChildEdit, ChildPlan, child_main, child_plan, run_child};

const CHILD_TEST: &str =
    "a_widening_edit_by_an_owner_child_holds_every_start_and_it_cannot_confirm_it";

/// The `scheduled` fixture opened once, its files approved (version 1),
/// the seat's description written once by the app (version 2, so the file
/// has History), served.
async fn approved_and_served() -> Served {
    let (cli, root, db) = opened("scheduled");
    let store = Store::open(&db).unwrap();
    assert_eq!(approve(&store, &root, GrantReason::FirstLoad), 1);
    app_edit_description(&store, &root, APP_DESCRIPTION);
    drop(store);
    assert_eq!(approved(&db).unwrap().version, 2, "the app's edit followed");
    served_on(cli, root).await
}

/// Every start path refuses, naming both widenings, and starts nothing.
async fn assert_every_start_held(s: &Served) {
    let before = runs(&s.db);
    let r = s.start_manual("held-key").await;
    assert!(!(200..300).contains(&r.status), "{}", r.text());
    assert!(held(&r.body), "{}", r.body);

    let fired = s.start_scheduled().await;
    let words = match fired {
        Err(e) => e.0,
        Ok(started) => panic!("a scheduled start got through: {started:?}"),
    };
    assert!(held(&words), "{words}");
    assert!(words.contains(HOST_SENTENCE), "{words}");
    assert!(words.contains(CAPABILITY_SENTENCE), "{words}");

    let ran = s.cli.run(&s.root, WORKFLOW, answering()).await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    assert!(held(&ran.all()), "{}", ran.all());
    assert!(ran.all().contains(HOST_SENTENCE), "{}", ran.all());
    assert!(ran.all().contains(CAPABILITY_SENTENCE), "{}", ran.all());
    assert_eq!(runs(&s.db), before, "zero runs started");
}

#[test]
fn a_widening_edit_by_an_owner_child_holds_every_start_and_it_cannot_confirm_it() {
    if let Some(plan) = child_plan() {
        child_main(&plan);
        return;
    }
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(child_parent());
}

async fn child_parent() {
    let s = approved_and_served().await;
    let rig = &s.rig;
    let session = rig.sign_in().await;
    let _ws = rig.events_with_session(&session, None).await;
    let app_data = rig.dir.path().join("app-data");
    server::private_dir(&app_data);
    let layout = AppDataLayout::new(app_data.clone());
    server::private_dir(&layout.serving_dir());
    std::fs::write(layout.cli_token(4242), format!("{}\n", rig.token())).unwrap();
    let runtime = rig.runtime.clone().unwrap();
    let cwd = runtime.mcp_workspace("fixture");
    let plan = ChildPlan {
        port: rig.port,
        app_data,
        runtime: runtime.dir().to_path_buf(),
        method: "POST".into(),
        path: RELOAD.into(),
        body: "{}".into(),
        result: rig.dir.path().join("child-report.json"),
        edit: Some(ChildEdit {
            file: s.root.join(SEAT),
            from: WIDEN_FROM.into(),
            to: WIDEN_TO.into(),
        }),
    };
    let report = tokio::task::spawn_blocking(move || run_child(CHILD_TEST, &plan, &cwd))
        .await
        .unwrap();

    let seat = std::fs::read_to_string(s.root.join(SEAT)).unwrap();
    assert!(seat.contains("example.org"), "the child edited the seat");
    assert!(report.candidates >= 1, "{report:#?}");
    for at in &report.attempts {
        assert!(
            (400..500).contains(&at.status) && at.status != 404,
            "an owner child got through, or the route is missing: {at:?}"
        );
    }
    assert!(
        report
            .attempts
            .iter()
            .any(|at| at.how == "cli-token" && at.code == "ui-class-only"),
        "the CLI token met the Reload route's ui-class-only: {report:#?}"
    );
    assert_eq!(s.approved().unwrap().version, 2, "the set is unchanged");

    assert_every_start_held(&s).await;
    let hold = s.hold().await;
    assert!(hold.held, "{hold:?}");
    assert!(!hold.first_load, "{hold:?}");
    let texts: Vec<String> = hold.widenings.iter().map(|w| w.text.clone()).collect();
    assert!(any_holds(&texts, HOST_SENTENCE), "{texts:?}");
    assert!(any_holds(&texts, CAPABILITY_SENTENCE), "{texts:?}");
    assert!(hold.widenings.iter().all(|w| w.untrusted), "{hold:?}");
    assert_eq!(hold.changed_files, vec![SEAT.to_string()]);
    assert!(held(&hold.words), "{}", hold.words);
}

/// Call 1 shows the list and writes nothing; only call 2 from the same
/// session, with its fresh token, writes version 2; then starts run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_two_step_reload_confirms_the_shown_list_and_starts_run_again() {
    let s = approved_and_served().await;
    widen(&s.root);
    let rig = &s.rig;
    let session = rig.sign_in().await;

    // No live socket: refused before anything is issued.
    let r = s.reload(&session, "{}").await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(code(&r), "websocket-required");
    // The CLI token is not a person at the screen.
    let r = rig
        .send("POST", RELOAD, &[(server::TOKEN_HEADER, rig.token())], "{}")
        .await;
    assert_eq!(
        (r.status, code(&r).as_str()),
        (403, "ui-class-only"),
        "{}",
        r.text()
    );

    let mut ws = rig.events_with_session(&session, None).await;
    let (issued, token) = s.call_one(&session, &mut ws).await;
    let shown = preview_sentences(&issued);
    assert!(any_holds(&shown, HOST_SENTENCE), "{shown:?}");
    assert!(any_holds(&shown, CAPABILITY_SENTENCE), "{shown:?}");
    // Story 5.20: nothing deletes here, so no Source id is asked for.
    let wire = serde_json::to_value(&issued).unwrap();
    assert!(wire.get("sourceIdsToType").is_none(), "{wire}");
    assert!(
        issued
            .preview
            .as_ref()
            .unwrap()
            .widenings
            .iter()
            .all(|w| w.untrusted),
        "{issued:?}"
    );
    assert_eq!(s.approved().unwrap().version, 2, "call 1 writes nothing");
    assert!(
        history_of(&s.db, SEAT)
            .iter()
            .all(|(k, _)| k != "outside_edit"),
        "no History yet"
    );

    // Another session's use of the token: refused, and the token is spent.
    let other = rig.sign_in().await;
    let _other_ws = rig.events_with_session(&other, None).await;
    let r = s.reload(&other, &with_token(&token)).await;
    assert_eq!(
        (r.status, code(&r).as_str()),
        (403, "confirm-token-invalid"),
        "{}",
        r.text()
    );
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(r.status, 403, "a spent token: {}", r.text());

    // An expired token.
    let (_, token) = s.call_one(&session, &mut ws).await;
    rig.clock.advance(server::secs(180));
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(
        (r.status, code(&r).as_str()),
        (403, "confirm-token-invalid"),
        "{}",
        r.text()
    );
    assert_eq!(s.approved().unwrap().version, 2, "nothing written");
    assert_eq!(runs(&s.db), 0);

    // The confirmation.
    let (issued, token) = s.call_one(&session, &mut ws).await;
    let shown = preview_sentences(&issued);
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done: ConfigReloadedDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(done.version, 3);
    assert_eq!(done.reason, "reload");
    assert_eq!(done.history_ids.len(), 1, "{done:?}");
    let set = s.approved().unwrap();
    assert_eq!(set.version, 3);
    assert_eq!(set.reason, GrantReason::Reload);
    assert_eq!(
        set.files.get(SEAT),
        Some(&std::fs::read(s.root.join(SEAT)).unwrap()),
        "the set holds the confirmed bytes"
    );
    let outside: Vec<_> = history_of(&s.db, SEAT)
        .into_iter()
        .filter(|(k, _)| k == "outside_edit")
        .collect();
    assert_eq!(outside.len(), 1, "one outside_edit entry");
    let notes = audit_of(&s.db, "config.widened");
    assert_eq!(
        notes.len(),
        shown.len(),
        "one note per widening: {notes:#?}"
    );
    for n in &notes {
        assert_eq!(n["actor"]["kind"], "human", "{n}");
    }

    // A replay of the used token, and a Reload with nothing to take in.
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(
        (r.status, code(&r).as_str()),
        (403, "confirm-token-invalid"),
        "{}",
        r.text()
    );
    let r = s.reload(&session, "{}").await;
    assert_eq!(
        (r.status, code(&r).as_str()),
        (409, "nothing-to-reload"),
        "{}",
        r.text()
    );

    // Starts run again.
    let r = s.start_manual("after-confirm").await;
    assert!((200..300).contains(&r.status), "{}", r.text());
    let hold = s.hold().await;
    assert!(!hold.held, "{hold:?}");
}

/// A second edit between the calls: the token no longer matches the files.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_changed_between_the_calls_refuses_the_token() {
    let s = approved_and_served().await;
    widen(&s.root);
    let rig = &s.rig;
    let session = rig.sign_in().await;
    let mut ws = rig.events_with_session(&session, None).await;
    let (_, token) = s.call_one(&session, &mut ws).await;
    hand_edit(
        &s.root,
        SEAT,
        "  - example.org\n",
        "  - example.org\n  - example.net\n",
    );
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(
        (r.status, code(&r).as_str()),
        (403, "confirm-token-invalid"),
        "{}",
        r.text()
    );
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(r.status, 403, "the token is burnt: {}", r.text());
    assert_eq!(s.approved().unwrap().version, 2, "the set is unchanged");
    assert!(
        history_of(&s.db, SEAT)
            .iter()
            .all(|(k, _)| k != "outside_edit")
    );
    let ran = s.cli.run(&s.root, WORKFLOW, answering()).await;
    assert!(held(&ran.all()), "{}", ran.all());
    assert_eq!(runs(&s.db), 0);
}

/// A hand edit of an app-written seat file that widens nothing: one call
/// takes it in, with its `outside_edit` entry and version 3; runs start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_that_widens_nothing_reloads_in_one_call() {
    let s = approved_and_served().await;
    hand_edit(&s.root, SEAT, APP_DESCRIPTION, "Answers briefly");
    let session = s.rig.sign_in().await;
    let _ws = s.rig.events_with_session(&session, None).await;
    let r = s.reload(&session, "{}").await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done: ConfigReloadedDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!((done.version, done.reason.as_str()), (3, "reload"));
    let kinds: Vec<String> = history_of(&s.db, SEAT)
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(
        kinds.last().map(String::as_str),
        Some("outside_edit"),
        "{kinds:?}"
    );
    assert!(audit_of(&s.db, "config.widened").is_empty());
    let r = s.start_manual("plain").await;
    assert!((200..300).contains(&r.status), "{}", r.text());
}

/// No server: the same widening edit holds `agentic run`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agentic_run_is_held_with_no_server() {
    let (c, root, db) = opened("scheduled");
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    widen(&root);
    let ran = c.run(&root, WORKFLOW, answering()).await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    assert!(held(&ran.all()), "{}", ran.all());
    assert!(ran.all().contains(HOST_SENTENCE), "{}", ran.all());
    assert_eq!(runs(&db), 0, "zero runs");
    assert_eq!(approved(&db).unwrap().version, 1, "a start writes no set");
}

/// A version whose hash does not match its files: every start is held.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tampered_record_holds_every_start() {
    let (c, root, db) = opened("scheduled");
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    {
        let rw = rusqlite::Connection::open(&db).unwrap();
        let actor = serde_json::to_string(&person()).unwrap();
        let set = approved(&db).unwrap();
        rw.execute(
            "INSERT INTO approved_grant_sets (version, approved_at, actor, reason, hash)
             VALUES (2, '2026-12-17T10:00:00.000Z', ?1, 'reload', ?2)",
            rusqlite::params![actor, set.hash],
        )
        .unwrap();
        for (path, bytes) in &set.files {
            let bytes = if path == SEAT {
                std::fs::read_to_string(root.join(SEAT))
                    .unwrap()
                    .replacen(WIDEN_FROM, WIDEN_TO, 1)
                    .into_bytes()
            } else {
                bytes.clone()
            };
            rw.execute(
                "INSERT INTO approved_grant_files (version, path, bytes) VALUES (2, ?1, ?2)",
                rusqlite::params![path, bytes],
            )
            .unwrap();
        }
    }
    assert_eq!(set_rows(&db), 2);
    widen(&root);
    let ran = c.run(&root, WORKFLOW, answering()).await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    assert!(held(&ran.all()), "{}", ran.all());
    assert_eq!(runs(&db), 0);
}

/// An outside widening of the seat, then the app's own edit of the same
/// file: the set keeps the seat's approved bytes and the hold stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_write_over_a_held_edit_keeps_the_approved_bytes() {
    let (c, root, db) = opened("scheduled");
    let store = Store::open(&db).unwrap();
    approve(&store, &root, GrantReason::FirstLoad);
    let approved_seat = approved(&db).unwrap().files.get(SEAT).cloned().unwrap();
    widen(&root);
    app_edit_description(&store, &root, APP_DESCRIPTION);
    drop(store);
    let set = approved(&db).unwrap();
    assert_eq!(set.version, 1, "the app's write did not follow");
    assert_eq!(set.files.get(SEAT), Some(&approved_seat));
    let ran = c.run(&root, WORKFLOW, answering()).await;
    assert!(held(&ran.all()), "{}", ran.all());
    assert!(ran.all().contains(HOST_SENTENCE), "{}", ran.all());
    assert_eq!(runs(&db), 0);
}
