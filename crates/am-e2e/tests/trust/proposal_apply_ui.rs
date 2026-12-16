//! Trust test, story 4.33b (AD-10, AD-15, AD-16, AD-28; owner, 2026-12-15):
//! a Proposal applied by a person from a UI session, and undone.
//!
//! - Call 1 of `apply` writes nothing and answers 202 with the preview (the
//!   diff as untrusted text); call 2 with the token writes one `edit`
//!   History entry by the person, bound to that Proposal (its application
//!   names exactly that entry), resolves the item `apply` and audits
//!   `proposal.applied` (no text).
//! - Undo is one step: one `undo` entry naming the applied entry, the
//!   file's bytes as before; a second Undo is refused.
//! - The CLI token alone is 403 `ui-class-only` on every route; a server
//!   without the applier answers 409 `proposal-apply-unavailable`; nothing
//!   is written.
//! - A person's Stop closes the run's open Proposal items, and apply of a
//!   stopped run's Proposal is refused (4.33a builder question 3).
//!
//! FakeLlm only; written before the code.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/confirm.rs"]
mod confirm;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

#[path = "support/proposal.rs"]
mod proposal;

#[path = "support/apply.rs"]
mod apply;

use am_domain::{Decision, HistoryKind};
use apply::*;
use serde_json::json;
use server::{TOKEN_HEADER, envelope};
use support::journal;

#[tokio::test]
async fn a_session_applies_a_proposal_as_one_bound_history_entry_and_undoes_it() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed(&a).await;
    let before = a.seat();
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;

    // Call 1: the preview, nothing written.
    let was = written(&a);
    let (issued, token) = issue_apply(rig, &s, &mut ws, &made.item_id).await;
    assert_eq!(written(&a), was, "call 1 writes nothing");
    let diff = &issued["preview"]["diff"];
    assert_eq!(diff["untrusted"], true, "{issued}");
    assert!(
        diff["text"].as_str().is_some_and(|d| d.contains("per_run")),
        "{issued}"
    );

    // Call 2: the write.
    let r = inbox::resolve(rig, &s, &made.item_id, &apply_with(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let applied: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    let history_id = applied["historyId"]
        .as_str()
        .expect("historyId")
        .to_string();
    assert_eq!(applied["proposalId"], made.id.as_str());
    assert_ne!(a.seat(), before, "the file holds the change");
    assert!(String::from_utf8_lossy(&a.seat()).contains("per_run: 2"));

    let reader = a.store().reader().unwrap();
    let entries = reader.config_history(Some(SEAT)).unwrap();
    assert_eq!(entries.len(), 1, "one History entry: {entries:#?}");
    let entry = &entries[0];
    assert_eq!(entry.id, history_id);
    assert_eq!(entry.kind, HistoryKind::Edit);
    assert!(matches!(entry.actor, am_domain::Actor::Human { .. }));
    assert!(entry.at.as_str() >= made.created_at.as_str());
    let app = reader
        .proposal_application(&made.id)
        .unwrap()
        .expect("the application");
    assert_eq!(app.history_id, history_id, "bound to its own change");
    assert_eq!(app.item_id, made.item_id);
    let item = reader.inbox_item(&made.item_id).unwrap().unwrap();
    assert_eq!(item.decision, Some(Decision::Apply));
    let j = journal(&a.db());
    let audited = j.entries("proposal.applied");
    assert_eq!(audited.len(), 1, "{audited:#?}");
    assert_eq!(audited[0]["actor"]["kind"], "human");
    let text = serde_json::to_string(&audited).unwrap();
    assert!(!text.contains("Raise the per-run budget"), "no summary");

    // The card shows the application.
    let r = rig.get(&inbox::item_path(&made.item_id), &s.auth()).await;
    let detail: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(detail["proposal"]["appliedHistoryId"], history_id.as_str());
    let actions = detail["proposal"]["actions"].to_string();
    assert!(actions.contains("undo"), "{actions}");
    assert!(!actions.contains("\"apply\""), "{actions}");

    // A second apply: the item was resolved.
    let r = inbox::resolve(rig, &s, &made.item_id, APPLY).await;
    envelope(&r, 409, "item-resolved");

    // Undo, in one step (two calls).
    let path = undo_path(&made.item_id);
    let was = written(&a);
    let (_, token) = first_call(rig, &s, &mut ws, &path, "{}").await;
    assert_eq!(written(&a), was, "Undo's call 1 writes nothing");
    let r = post(rig, &s, &path, &undo_with(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let undone: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(undone["undoneEntryId"], history_id.as_str());
    assert_eq!(a.seat(), before, "the bytes as before");
    let entries = a
        .store()
        .reader()
        .unwrap()
        .config_history(Some(SEAT))
        .unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].kind, HistoryKind::Undo);
    assert_eq!(entries[1].ref_entry.as_deref(), Some(history_id.as_str()));
    let r = rig.get(&inbox::item_path(&made.item_id), &s.auth()).await;
    let detail: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(
        detail["proposal"]["undoneHistoryId"],
        entries[1].id.as_str()
    );

    // A second Undo is refused.
    let r = post(rig, &s, &path, "{}").await;
    envelope(&r, 409, "proposal-undone");
}

#[tokio::test]
async fn the_cli_token_and_a_server_without_the_applier_write_nothing() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed(&a).await;
    let was = written(&a);
    let token = vec![(TOKEN_HEADER, rig.token())];
    for (path, body) in [
        (inbox::resolve_path(&made.item_id), APPLY.to_string()),
        (
            inbox::resolve_path(&made.item_id),
            apply_with(&"a".repeat(64)),
        ),
        (undo_path(&made.item_id), "{}".to_string()),
        (own_edit_path(&made.item_id), "{}".to_string()),
    ] {
        let r = rig.send("POST", &path, &token, &body).await;
        envelope(&r, 403, "ui-class-only");
    }
    assert_eq!(written(&a), was);

    let b = applying_with(false).await;
    let made = proposed(&b).await;
    let s = b.rig.sign_in().await;
    let _ws = b.rig.events_with_session(&s, None).await;
    let was = written(&b);
    let r = inbox::resolve(&b.rig, &s, &made.item_id, APPLY).await;
    let e = envelope(&r, 409, "proposal-apply-unavailable");
    assert!(e.message.contains("Nothing was written"), "{}", e.message);
    assert_eq!(written(&b), was);
}

#[tokio::test]
async fn a_stop_closes_open_proposal_items_and_a_stopped_runs_proposal_is_not_applied() {
    let a = applying().await;
    let rig = &a.rig;
    // A run that waits at a person's gate after its first step proposed.
    let llm = proposal::proposer(&[args_with(seat_patch(json!(2)))]);
    let first = proposal::proposing(support::step("a", llm));
    let gate = support::gate("b", support::never());
    let outcome = am_engine::run::run_plan(
        a.store(),
        support::owner(),
        "manual",
        &support::plan(vec![first, gate]),
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let made = proposal::proposals(a.store(), &outcome.run_id).remove(0);
    let s = rig.sign_in().await;
    // A re-proposal's item, on the same run.
    let r = post(
        rig,
        &s,
        &format!("/api/v1/inbox/{}/repropose", made.item_id),
        "{}",
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let again: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    let again_item = again["itemId"].as_str().unwrap().to_string();

    a.store()
        .writer()
        .exec(
            support::owner(),
            am_store::WriteCommand::StopRun {
                run_id: outcome.run_id.clone(),
                calls: vec![],
                by: am_store::StopBy::Direct,
                nonce: None,
            },
        )
        .unwrap();
    let item = a
        .store()
        .reader()
        .unwrap()
        .inbox_item(&again_item)
        .unwrap()
        .unwrap();
    assert_eq!(item.closed.as_deref(), Some("run_cancelled"), "{item:?}");

    let _ws = rig.events_with_session(&s, None).await;
    let was = written(&a);
    let r = inbox::resolve(rig, &s, &again_item, APPLY).await;
    envelope(&r, 409, "run-cancelled");
    assert_eq!(written(&a), was);
}
