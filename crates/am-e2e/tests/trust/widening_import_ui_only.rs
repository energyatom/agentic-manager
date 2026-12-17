//! Trust test, story 4.11b (R12; AD-15, AD-16; owner, 2026-12-17: there is
//! no terminal confirmation): only the UI confirm token applies an import.
//!
//! - `agentic import` with an interactive terminal (what a pty satisfies),
//!   run twice: the project is byte-identical and has no History entry;
//!   only the import Proposal is recorded.
//! - The CLI token on the apply route: 403 `ui-class-only`, nothing written.
//! - A token issued to another session: 403 `confirm-token-invalid`,
//!   nothing written.
//!
//! The API pinned is in `support/import.rs`. No model, no network.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/import.rs"]
mod import;

use import::*;
use server::TOKEN_HEADER;

#[tokio::test]
async fn a_terminal_never_applies_and_only_the_sessions_token_does() {
    let cli = support::cli();
    let (template, _) = sample();
    let (root, id) = opened_with(&cli, &blank_template(), &template).await;
    let before = project_tree(&root);
    // Opening the copy once gave it its id (one History entry); nothing
    // after that writes config.
    let history = |root: &std::path::Path| -> i64 {
        rusqlite::Connection::open(cli.db(root))
            .unwrap()
            .query_row("SELECT COUNT(*) FROM config_history", [], |r| r.get(0))
            .unwrap()
    };
    let opened = history(&root);

    // A second run of the CLI with a terminal: recorded again, never applied.
    let ran = import_cli(&cli, &template, &root).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(project_tree(&root), before);
    let all = am_store::Reader::open(&cli.db(&root))
        .unwrap()
        .import_proposals()
        .unwrap();
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|p| p.applied.is_none()));

    let p = served(&cli, &root).await;
    assert_eq!(p.history_count(), opened, "no History: nothing was written");

    // The CLI token is refused by the UI-class guard.
    let r = p
        .rig
        .send(
            "POST",
            &apply_path(&id),
            &[(TOKEN_HEADER, p.rig.token())],
            "{}",
        )
        .await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert_eq!(code(&r), "ui-class-only");
    assert_eq!(project_tree(&root), before);

    // A token issued to one session is refused for another.
    let a = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&a, None).await;
    let (_, token) = p.call_one(&a, &mut ws, &id).await;
    let b = p.rig.sign_in().await;
    let _ws_b = p.rig.events_with_session(&b, None).await;
    let r = p.apply(&b, &id, &with_token(&token)).await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert_eq!(code(&r), "confirm-token-invalid");
    assert_eq!(project_tree(&root), before);
    assert_eq!(p.history_count(), opened);
}
