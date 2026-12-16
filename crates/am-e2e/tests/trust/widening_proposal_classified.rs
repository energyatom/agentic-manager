//! Trust test, story 4.17 (AD-15, AD-16, AD-25; DR-375; part a), T4: a
//! Proposal apply through the API is classified by the one classifier. The
//! first call's preview lists each widening as untrusted text (its subject
//! and value may be model text); the confirm token is bound to that list;
//! the second call writes one `config.widened` audit entry per widening in
//! the apply's own transaction. A narrowing Proposal lists none. A token
//! issued for one widening list never applies another: the route mints the
//! consent the writer requires only from the list it finds again.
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

use std::sync::{Arc, Mutex};

use am_api::{ProposalAppliedDto, ProposalUndoneDto};
use am_domain::Actor;
use am_domain::widening::{Widening, WideningConsent, WideningKind};
use am_server::{ApplyPreview, ApplyRefusal, ApplyRefusalKind, ProposalApplier};
use apply::*;
use serde_json::{Value, json};
use server::envelope;

/// The `config.widened` audit rows: (target, kind, file).
fn widened(a: &Applying) -> Vec<(String, String, String)> {
    let c = rusqlite::Connection::open(a.db()).unwrap();
    let mut st = c
        .prepare("SELECT target, args FROM audit_log WHERE action = 'config.widened' ORDER BY seq")
        .unwrap();
    st.query_map([], |r| {
        let target: String = r.get(0)?;
        let args: String = r.get(1)?;
        Ok((target, args))
    })
    .unwrap()
    .map(|row| {
        let (target, args) = row.unwrap();
        let args: Value = serde_json::from_str(&args).unwrap();
        (
            target,
            args["kind"].as_str().unwrap_or_default().to_string(),
            args["file"].as_str().unwrap_or_default().to_string(),
        )
    })
    .collect()
}

#[tokio::test]
async fn a_widening_proposal_lists_its_widenings_and_audits_each_on_apply() {
    let a = applying().await;
    let rig = &a.rig;
    // budget.per_run 1.5 -> 2 raises a cap.
    let made = proposed(&a).await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let (issued, token) = issue_apply(rig, &s, &mut ws, &made.item_id).await;
    let list = issued["preview"]["widenings"]
        .as_array()
        .expect("a list")
        .clone();
    assert_eq!(list.len(), 1, "{issued}");
    assert_eq!(list[0]["untrusted"], json!(true), "{issued}");
    let text = list[0]["text"].as_str().unwrap();
    assert!(text.contains("alpha") && text.contains("per_run"), "{text}");
    assert_eq!(widened(&a), Vec::new(), "call 1 writes nothing");
    let r = inbox::resolve(rig, &s, &made.item_id, &apply_with(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        widened(&a),
        vec![(
            "alpha".to_string(),
            "cap_raised".to_string(),
            SEAT.to_string()
        )]
    );
}

#[tokio::test]
async fn a_narrowing_proposal_lists_no_widening() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed_with(&a, seat_patch(json!(1)), false).await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let (issued, token) = issue_apply(rig, &s, &mut ws, &made.item_id).await;
    assert_eq!(issued["preview"]["widenings"], json!([]), "{issued}");
    let r = inbox::resolve(rig, &s, &made.item_id, &apply_with(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(widened(&a).is_empty());
}

/// An applier whose widening list changes between the two calls, and which
/// records the consent it is handed.
struct Shifting {
    checks: Mutex<usize>,
    applied: Mutex<Vec<bool>>,
}

fn one(value: &str) -> Widening {
    Widening {
        kind: WideningKind::HostAdded,
        file: "seats/alpha.md".into(),
        subject: "alpha".into(),
        value: value.into(),
        sentence: format!("Lets seat alpha reach {value}."),
    }
}

impl ProposalApplier for Shifting {
    fn check(&self, _by: Actor, _item: &str) -> Result<ApplyPreview, ApplyRefusal> {
        let mut n = self.checks.lock().unwrap();
        *n += 1;
        let host = if *n == 1 {
            "a.example.net"
        } else {
            "b.example.net"
        };
        Ok(ApplyPreview {
            diff: String::new(),
            words: "words".into(),
            widenings: vec![one(host)],
        })
    }
    fn apply(
        &self,
        _by: Actor,
        _item: &str,
        consent: &WideningConsent,
    ) -> Result<ProposalAppliedDto, ApplyRefusal> {
        self.applied
            .lock()
            .unwrap()
            .push(consent.covers(&[one("b.example.net")]));
        Err(ApplyRefusal {
            kind: ApplyRefusalKind::Failed,
            words: "not in this test".into(),
        })
    }
    fn check_undo(&self, _by: Actor, _item: &str) -> Result<ApplyPreview, ApplyRefusal> {
        unreachable!()
    }
    fn undo(
        &self,
        _by: Actor,
        _item: &str,
        _consent: &WideningConsent,
    ) -> Result<ProposalUndoneDto, ApplyRefusal> {
        unreachable!()
    }
}

#[tokio::test]
async fn a_token_for_one_widening_list_never_applies_another() {
    let fake = Arc::new(Shifting {
        checks: Mutex::new(0),
        applied: Mutex::new(Vec::new()),
    });
    let held = fake.clone();
    let a = rig_with(move |_, _, _| Some(held as Arc<dyn ProposalApplier>)).await;
    let rig = &a.rig;
    let made = proposed(&a).await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let (_, token) = issue_apply(rig, &s, &mut ws, &made.item_id).await;
    let r = inbox::resolve(rig, &s, &made.item_id, &apply_with(&token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    assert!(
        fake.applied.lock().unwrap().is_empty(),
        "the applier was never called with a consent for the new list"
    );
}
