//! Trust test, story 4.33a (AD-10, AD-15, AD-28; MUST-FIX (b), PR 195
//! question 23; DR-368): the Proposal card over the API.
//!
//! - `GET /api/v1/inbox/{id}` of a Proposal item carries `proposal`, the
//!   card: its class (from its creator), its sources each with its taint
//!   (a tainted cited row named as tainted), and its summary and patches
//!   as untrusted text (`{text, label, untrusted: true}`); the item's body
//!   stays engine words.
//! - A clean attempt citing a tainted row is `ordinary`; a tainted attempt
//!   citing only a clean run is `tainted_origin`.
//! - A Proposal item without its `proposals` row is refused (409
//!   `proposal-record-missing`), never shown as a card.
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

use am_domain::Actor;
use am_engine::run::run_plan;
use am_store::{ProposalRow, RowImport, Store};
use proposal::*;
use serde_json::Value;
use server::envelope;
use support::*;
use tokio_util::sync::CancellationToken;

async fn proposed(store: &Store, tainted: bool, sources: &[(&str, &str)]) -> ProposalRow {
    let mut a = proposing(step("a", proposer(&[propose_args(sources)])));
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
    assert_eq!(all.len(), 1, "{outcome:?}");
    all.remove(0)
}

fn tainted_row(store: &Store) -> String {
    let id = uuid::Uuid::now_v7();
    store
        .writer()
        .apply_row_import(
            Actor::Import {
                source: "a test import".into(),
            },
            RowImport {
                table_id: "entries".into(),
                row_id: id,
                data_json: r#"{"title":"x"}"#.into(),
            },
        )
        .unwrap();
    id.to_string()
}

fn assert_untrusted(v: &Value, label: &str) {
    assert_eq!(v["untrusted"], true, "{v}");
    assert_eq!(v["label"], label, "{v}");
    assert!(v["text"].as_str().is_some_and(|t| !t.is_empty()), "{v}");
}

#[tokio::test]
async fn the_card_names_tainted_rows_and_carries_untrusted_text() {
    let rig = inbox::with_project_writer().await;
    let store = rig.store.as_ref().expect("a project").handle();
    let row = tainted_row(&store);
    let made = proposed(&store, false, &[("row", &row)]).await;
    let s = rig.sign_in().await;
    let r = rig.get(&inbox::item_path(&made.item_id), &s.auth()).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let detail: Value = serde_json::from_str(&r.body).unwrap();
    let card = &detail["proposal"];
    assert_eq!(card["id"], made.id.as_str());
    assert_eq!(
        card["class"], "ordinary",
        "from its creator, not its citations"
    );
    assert_eq!(card["privilegeWidening"], true);
    assert_eq!(card["sources"][0]["kind"], "row");
    assert_eq!(card["sources"][0]["id"], row.as_str());
    assert_eq!(
        card["sources"][0]["taint"], true,
        "the tainted row is named so"
    );
    assert_untrusted(&card["summary"], &format!("proposal:{}:summary", made.id));
    assert_untrusted(&card["patches"], &format!("proposal:{}:patches", made.id));
    assert!(
        card["summary"]["text"]
            .as_str()
            .unwrap()
            .contains("turn cap")
    );
    assert!(
        card["patches"]["text"]
            .as_str()
            .unwrap()
            .contains("seats/a-seat.yaml")
    );
    let body = detail["item"]["body"].as_str().unwrap();
    assert!(
        !body.contains("turn cap"),
        "the body is engine words: {body}"
    );
}

#[tokio::test]
async fn a_tainted_attempt_citing_clean_things_is_tainted_origin_on_its_card() {
    let rig = inbox::with_project_writer().await;
    let store = rig.store.as_ref().expect("a project").handle();
    let made = proposed(&store, true, &[]).await;
    let s = rig.sign_in().await;
    let r = rig.get(&inbox::item_path(&made.item_id), &s.auth()).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let detail: Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(detail["proposal"]["class"], "tainted_origin");
}

#[tokio::test]
async fn a_proposal_item_without_its_row_is_refused() {
    let rig = inbox::with_project_writer().await;
    let store = rig.store.as_ref().expect("a project").handle();
    let db = rig.runtime.as_ref().unwrap().state_db();
    let made = proposed(&store, false, &[]).await;
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute(
        "INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, title, body, created_at, body_untrusted) VALUES ('orphan', 'proposal', 'open', ?1, NULL, 't', 'b', '2026-12-16T00:00:00.000Z', 0)",
        [made.run_id.as_str()],
    )
    .unwrap();
    let s = rig.sign_in().await;
    let r = rig.get(&inbox::item_path("orphan"), &s.auth()).await;
    envelope(&r, 409, "proposal-record-missing");
}
