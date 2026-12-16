//! Trust test, story 4.33a (AD-10, AD-15, AD-24, AD-28; owner,
//! 2026-12-15, questions 4 and 8): a person's re-proposal over the API.
//!
//! - `POST /api/v1/inbox/{id}/repropose` from a UI session makes a new
//!   Proposal of the same patches, never of a lower class, with no step
//!   run, `predecessor_id` the old one, the snapshot hash the server's pin
//!   check gives now; its item is open; the predecessor item is resolved
//!   `repropose` by the person (200 with both ids).
//! - A tainted-origin Proposal: 409 `proposal-tainted-origin` in words,
//!   nothing written. The CLI token alone: 403 `ui-class-only`. With no
//!   readable config: 409 `config-changed`, nothing written.
//! - The generic resolve refuses `repropose` (422 `decision-not-allowed`,
//!   nothing written).
//! - No `WriteCommand` re-proposes, and no engine source names the
//!   re-proposal.
//!
//! FakeLlm only; written before the code.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/proposal.rs"]
mod proposal;

use std::path::Path;

use am_domain::proposal::ProposalClass;
use am_domain::{Decision, Taint};
use am_engine::run::run_plan;
use am_store::{ProposalRow, Store};
use proposal::*;
use server::{Rig, Session, TOKEN_HEADER, envelope};
use support::*;
use tokio_util::sync::CancellationToken;

fn repropose_path(id: &str) -> String {
    format!("/api/v1/inbox/{id}/repropose")
}

async fn repropose(rig: &Rig, s: &Session, id: &str) -> server::Resp {
    let mut h = s.auth();
    h.push(("Origin", rig.origin()));
    rig.send("POST", &repropose_path(id), &h, "{}").await
}

/// A run whose one step (poisoned or not) proposed a change.
async fn proposed(store: &Store, tainted: bool) -> ProposalRow {
    let llm = proposer(&[propose_args(&[])]);
    let mut a = proposing(step("a", llm));
    if tainted {
        a = poisoned(a);
    }
    let outcome = run_plan(
        store,
        owner(),
        "manual",
        &plan(vec![a]),
        CancellationToken::new(),
    )
    .await
    .expect("the run is journaled");
    let mut all = proposals(store, &outcome.run_id);
    assert_eq!(all.len(), 1, "{outcome:?} {all:#?}");
    all.remove(0)
}

fn counts(db: &Path) -> (usize, usize, usize) {
    let j = journal(db);
    let c = rusqlite::Connection::open(db).unwrap();
    let proposals: i64 = c
        .query_row("SELECT COUNT(*) FROM proposals", [], |r| r.get(0))
        .unwrap();
    (
        proposals as usize,
        j.items.len(),
        j.items.iter().filter(|i| i.status == "resolved").count(),
    )
}

#[tokio::test]
async fn a_session_reproposes_an_ordinary_proposal() {
    let rig = inbox::with_project_writer().await;
    let store = rig.store.as_ref().expect("a project").handle();
    let db = rig.runtime.as_ref().unwrap().state_db();
    let made = proposed(&store, false).await;
    assert_eq!(made.class, ProposalClass::Ordinary);
    let s = rig.sign_in().await;

    let r = repropose(&rig, &s, &made.item_id).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let body: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    let new_id = body["proposalId"].as_str().expect("proposalId").to_string();
    let new_item = body["itemId"].as_str().expect("itemId").to_string();

    let reader = store.reader().unwrap();
    let n = reader.proposal(&new_id).unwrap().expect("the new Proposal");
    assert_eq!(n.item_id, new_item);
    assert_eq!(n.class, ProposalClass::Ordinary, "never lower");
    assert_eq!(n.predecessor_id.as_deref(), Some(made.id.as_str()));
    assert_eq!(n.step_run_id, None);
    assert_eq!(n.snapshot_hash, inbox::PINNED, "the pin check's hash now");
    assert_eq!(n.patches.edit_ops(), made.patches.edit_ops());
    let item = reader.inbox_item(&new_item).unwrap().unwrap();
    assert_eq!(item.status, "open");
    assert_eq!(item.step_run_id, None);
    let old = reader.inbox_item(&made.item_id).unwrap().unwrap();
    assert_eq!(old.decision, Some(Decision::Repropose));
    let reproposed = journal(&db).entries("proposal.reproposed");
    assert_eq!(reproposed.len(), 1, "{reproposed:#?}");
    assert_eq!(reproposed[0]["actor"]["kind"], "human");

    // The new item reads over the API with no step run.
    let r = rig.get(&inbox::item_path(&new_item), &s.auth()).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let detail: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert!(detail["item"]["stepRunId"].is_null(), "{detail}");
    assert_eq!(detail["proposal"]["id"], new_id.as_str());

    // Apply needs the applier, which this server has none of.
    let _ws = rig.events_with_session(&s, None).await;
    let r = inbox::resolve(&rig, &s, &new_item, r#"{"decision":"apply"}"#).await;
    envelope(&r, 409, "proposal-apply-unavailable");
}

#[tokio::test]
async fn a_tainted_origin_proposal_is_refused_in_words() {
    let rig = inbox::with_project_writer().await;
    let store = rig.store.as_ref().expect("a project").handle();
    let db = rig.runtime.as_ref().unwrap().state_db();
    let made = proposed(&store, true).await;
    assert_eq!(made.class, ProposalClass::TaintedOrigin);
    let s = rig.sign_in().await;
    let before = counts(&db);
    let r = repropose(&rig, &s, &made.item_id).await;
    let e = envelope(&r, 409, "proposal-tainted-origin");
    assert!(e.message.contains("untrusted"), "{}", e.message);
    assert_eq!(counts(&db), before, "nothing written");
    let item = store
        .reader()
        .unwrap()
        .inbox_item(&made.item_id)
        .unwrap()
        .unwrap();
    assert_eq!(item.status, "open");
    assert_eq!(item.taint, Taint::Tainted);
}

#[tokio::test]
async fn the_cli_token_a_bad_config_and_the_generic_resolve_cannot() {
    let pin = inbox::FakePin::new(inbox::PINNED);
    let rig = inbox::with_pin(Some(pin.clone())).await;
    let store = rig.store.as_ref().expect("a project").handle();
    let db = rig.runtime.as_ref().unwrap().state_db();
    let made = proposed(&store, false).await;
    let s = rig.sign_in().await;
    let before = counts(&db);

    let token = vec![(TOKEN_HEADER, rig.token())];
    let r = rig
        .send("POST", &repropose_path(&made.item_id), &token, "{}")
        .await;
    envelope(&r, 403, "ui-class-only");

    let r = inbox::resolve(&rig, &s, &made.item_id, r#"{"decision":"repropose"}"#).await;
    envelope(&r, 422, "decision-not-allowed");

    pin.set(Err("the project's config changed outside the app".into()));
    let r = repropose(&rig, &s, &made.item_id).await;
    envelope(&r, 409, "config-changed");

    assert_eq!(counts(&db), before, "nothing written");
}

#[test]
fn no_write_command_or_engine_source_reproposes() {
    let lib = std::fs::read_to_string(format!(
        "{}/../am-store/src/lib.rs",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let start = lib.find("pub enum WriteCommand {").expect("the enum");
    let body = &lib[start..];
    let body = &body[..body.find("\n}\n").unwrap()];
    assert!(!body.contains("Repropose"), "no WriteCommand re-proposes");
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../am-engine/src");
    for entry in std::fs::read_dir(engine).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        for needle in ["repropose", "Decision::Repropose"] {
            assert!(!text.contains(needle), "{} names {needle}", path.display());
        }
    }
}
