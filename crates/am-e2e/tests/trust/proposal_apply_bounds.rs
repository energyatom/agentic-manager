//! Trust test, story 4.33b (AD-15, AD-16; DR-369; owner, 2026-12-15:
//! single-file Proposals only, no file-creating Proposal): at apply, a
//! Proposal is refused in words, with nothing written, when its file is
//! not a config file am-config owns, does not exist, is an Accounts file,
//! or its op touches `company.yaml`'s `project_id`; one naming two files
//! is refused offering "Start my own edit from this".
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

use apply::*;
use serde_json::json;
use server::envelope;

#[tokio::test]
async fn targets_outside_the_approved_shape_are_refused_in_words() {
    let a = applying().await;
    let rig = &a.rig;
    std::fs::write(a.root.join("notes.txt"), "plain notes\n").unwrap();
    let cases = [
        (
            "a file am-config does not own",
            json!([{"file": "notes.txt", "ops": [
            {"op": "set", "path": ["x"], "value": 1}]}]),
        ),
        (
            "a missing file (a create)",
            json!([{"file": "seats/zeta.md", "ops": [
            {"op": "set", "path": ["name"], "value": "Zeta"}]}]),
        ),
        (
            "the old Accounts file",
            json!([{"file": "models/accounts.yaml", "ops": [
            {"op": "set", "path": ["accounts"], "value": []}]}]),
        ),
        (
            "the project's identity",
            json!([{"file": "company.yaml", "ops": [
            {"op": "set", "path": ["project_id"], "value": "0190aaaa-0000-7000-8000-000000000000"}]}]),
        ),
    ];
    let s = rig.sign_in().await;
    let _ws = rig.events_with_session(&s, None).await;
    for (what, patches) in cases {
        let made = proposed_with(&a, patches, false).await;
        let was = written(&a);
        let r = inbox::resolve(rig, &s, &made.item_id, APPLY).await;
        let e = envelope(&r, 422, "proposal-target-refused");
        assert!(
            e.message.contains("Nothing was written"),
            "{what}: {}",
            e.message
        );
        assert_eq!(written(&a), was, "{what}");
    }
    assert!(
        !a.root.join("seats/zeta.md").exists(),
        "no file was created"
    );
}

#[tokio::test]
async fn a_proposal_naming_two_files_is_refused_offering_my_own_edit() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed_with(
        &a,
        json!([
            {"file": SEAT, "ops": [{"op": "set", "path": ["budget", "per_run"], "value": 2}]},
            {"file": "seats/beta.md", "ops": [{"op": "set", "path": ["budget", "per_run"], "value": 2}]}
        ]),
        false,
    )
    .await;
    let s = rig.sign_in().await;
    let _ws = rig.events_with_session(&s, None).await;
    let was = written(&a);
    let r = inbox::resolve(rig, &s, &made.item_id, APPLY).await;
    let e = envelope(&r, 422, "proposal-multi-file");
    assert!(
        e.message.contains("Start my own edit from this"),
        "{}",
        e.message
    );
    assert_eq!(details(&r)["ownEditOffered"], true, "{}", r.body);
    assert_eq!(written(&a), was);

    // The offer works: the pre-filled patch, nothing written.
    let r = post(rig, &s, &own_edit_path(&made.item_id), "{}").await;
    assert_eq!(r.status, 200, "{}", r.text());
    let own: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(own["patches"]["untrusted"], true);
    assert!(
        own["patches"]["text"]
            .as_str()
            .unwrap()
            .contains("seats/beta.md")
    );
    assert_eq!(written(&a), was);
}

/// PR 201 review L5: a Proposal record with no run whose item has a run is
/// refused in words (409 `proposal-no-run`) on read, apply and own edit,
/// never as a 500; nothing is written.
#[tokio::test]
async fn a_run_less_proposal_record_is_refused_in_words() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed(&a).await;
    let c = rusqlite::Connection::open(a.db()).unwrap();
    c.execute_batch(&format!(
        "PRAGMA foreign_keys = OFF;
         INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, title, body, created_at) VALUES ('i-runless', 'proposal', 'open', '{run}', NULL, 't', 'b', '{at}');
         INSERT INTO proposals (id, item_id, run_id, step_run_id, call_seq, created_by, class, patches_json, summary, privilege_widening, sources_json, snapshot_hash, created_at) VALUES ('p-runless', 'i-runless', NULL, NULL, NULL, '{{}}', 'ordinary', '[]', 's', 1, '[]', 'h', '{at}');",
        run = made.run_id,
        at = made.created_at,
    ))
    .unwrap();
    let s = rig.sign_in().await;
    let _ws = rig.events_with_session(&s, None).await;
    let was = written(&a);
    let r = rig.get(&inbox::item_path("i-runless"), &s.auth()).await;
    let e = envelope(&r, 409, "proposal-no-run");
    assert!(e.message.contains("has no run"), "{}", e.message);
    let r = inbox::resolve(rig, &s, "i-runless", APPLY).await;
    envelope(&r, 409, "proposal-no-run");
    let r = post(rig, &s, &own_edit_path("i-runless"), "{}").await;
    envelope(&r, 409, "proposal-no-run");
    assert_eq!(written(&a), was);
}

// ------------------------------------------------------------ round 2

/// A text no refusal or debug print may echo (it stands for model text).
const MODEL_CANARY: &str = "zq-model-canary-7f3a";

/// Round 2, L4: a refusal's words never echo model text (the file name and
/// path segments a Proposal names), and an `ApplyPreview`'s Debug never
/// prints its diff.
#[tokio::test]
async fn refusals_never_echo_model_text() {
    let a = applying().await;
    let rig = &a.rig;
    let s = rig.sign_in().await;
    let _ws = rig.events_with_session(&s, None).await;
    for patches in [
        json!([{"file": format!("notes-{MODEL_CANARY}.txt"), "ops": [
            {"op": "set", "path": ["x"], "value": 1}]}]),
        json!([{"file": format!("seats/{MODEL_CANARY}.md"), "ops": [
            {"op": "set", "path": ["name"], "value": "x"}]}]),
        json!([{"file": SEAT, "ops": [
            {"op": "set", "path": ["budget", MODEL_CANARY, "deeper"], "value": 1}]}]),
    ] {
        let made = proposed_with(&a, patches.clone(), false).await;
        let r = inbox::resolve(rig, &s, &made.item_id, APPLY).await;
        assert!(r.status >= 400, "{patches}: {}", r.text());
        assert!(
            !r.body.contains(MODEL_CANARY),
            "{patches}: the refusal echoes model text: {}",
            r.body
        );
    }
    let preview = am_server::ApplyPreview {
        diff: MODEL_CANARY.into(),
        words: "w".into(),
        widenings: Vec::new(),
    };
    let shown = format!("{preview:?}");
    assert!(!shown.contains(MODEL_CANARY), "{shown}");
    assert!(shown.contains("ApplyPreview"), "{shown}");
}

/// Round 2, L5: two patches naming one file are refused in words that say
/// so (not "changes 1 files"), still offering my own edit.
#[tokio::test]
async fn two_patches_of_one_file_are_refused_in_true_words() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed_with(
        &a,
        json!([
            {"file": SEAT, "ops": [{"op": "set", "path": ["budget", "per_run"], "value": 2}]},
            {"file": SEAT, "ops": [{"op": "set", "path": ["budget", "per_week"], "value": 9}]}
        ]),
        false,
    )
    .await;
    let s = rig.sign_in().await;
    let _ws = rig.events_with_session(&s, None).await;
    let was = written(&a);
    let r = inbox::resolve(rig, &s, &made.item_id, APPLY).await;
    let e = envelope(&r, 422, "proposal-multi-file");
    assert!(!e.message.contains("1 files"), "{}", e.message);
    assert!(e.message.contains("separate changes"), "{}", e.message);
    assert_eq!(details(&r)["ownEditOffered"], true, "{}", r.body);
    assert_eq!(written(&a), was);
}

/// Round 2, L3: an item still open whose run was cancelled by a path that
/// did not close it offers no apply or re-propose, and apply is refused.
#[tokio::test]
async fn an_open_item_of_a_cancelled_run_offers_no_apply() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed(&a).await;
    rusqlite::Connection::open(a.db())
        .unwrap()
        .execute(
            "UPDATE runs SET status = 'cancelled' WHERE id = ?1",
            rusqlite::params![made.run_id],
        )
        .unwrap();
    let s = rig.sign_in().await;
    let _ws = rig.events_with_session(&s, None).await;
    let r = rig.get(&inbox::item_path(&made.item_id), &s.auth()).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let item: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    let mut actions: Vec<String> =
        serde_json::from_value(item["proposal"]["actions"].clone()).unwrap();
    actions.sort();
    assert_eq!(actions, vec!["dismiss", "own_edit"], "{}", r.body);
    let was = written(&a);
    let r = inbox::resolve(rig, &s, &made.item_id, APPLY).await;
    envelope(&r, 409, "run-cancelled");
    assert_eq!(written(&a), was);
}
