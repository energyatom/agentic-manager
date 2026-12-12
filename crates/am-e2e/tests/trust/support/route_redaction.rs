//! Story 3.27's rig (AD-17): the canary-key tests of the routes that return
//! stored text (`rule_12_route_redaction_*.rs`). The including test declares
//! 3.2's `support/server.rs` as `mod server` and 3.4's `support/inbox.rs`
//! as `mod inbox`. A registered, non-key-shaped canary is planted by System
//! commands in a run's workflow and step keys, the draft's output and a
//! Review item's title and body; [`counts`] reads every table's row count
//! so a test shows a request rewrote nothing. No network beyond 127.0.0.1.
#![allow(dead_code)]

use std::path::Path;

use am_domain::{Actor, InboxKind, Taint};
use am_store::{AttemptWrites, NewInboxItem, StepInput, WriteCommand, new_id};

use crate::inbox::PINNED;
use crate::server::{Resp, Rig};

/// The registered secret (R6): no key prefix, so only the registry catches
/// it, the AD-17 path a model-echoed Account key takes.
pub const CANARY: &str = "canary-route-7d41c09e5b2a8f36";

/// Registers [`CANARY`] with the redaction layer (process-wide).
pub fn register() {
    am_domain::redaction::register(CANARY);
}

/// What [`plant`] made.
pub struct Planted {
    pub run: String,
    pub draft: String,
    pub approve: String,
    pub item: String,
}

/// The planted run's workflow.
pub fn workflow() -> String {
    format!("wf {CANARY}")
}

/// The planted draft's output.
pub fn output() -> String {
    format!("the draft says the key is {CANARY}")
}

pub fn title() -> String {
    format!("Review {CANARY}")
}

pub fn body() -> String {
    format!("The engine's words: {CANARY}")
}

fn sys() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

/// A run (workflow and step keys holding the canary) whose `draft` step
/// succeeded with the canary in its output and whose `approve` step waits
/// on a Review item with the canary in its title and body; the run pins the
/// rig's config ([`PINNED`]).
pub fn plant(rig: &Rig) -> Planted {
    let store = rig.store.as_ref().expect("a rig with a project");
    let w = store.writer();
    let run = new_id();
    w.exec(
        sys(),
        WriteCommand::CreateRun {
            run_id: run.clone(),
            workflow: workflow(),
            origin: "manual".into(),
            steps: vec![
                format!("draft-{CANARY}"),
                format!("approve-{CANARY}"),
                "publish".into(),
            ],
            config_hash: Some(PINNED.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![],
        },
    )
    .unwrap();
    let steps = store.reader().unwrap().steps(&run).unwrap();
    let (draft, approve) = (steps[0].id.clone(), steps[1].id.clone());
    let call = new_id();
    w.exec(
        sys(),
        WriteCommand::StartAttempt {
            step_run_id: draft.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-draft".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        },
    )
    .unwrap();
    w.exec(
        sys(),
        WriteCommand::ReserveCall {
            step_run_id: draft.clone(),
            call_id: call.clone(),
            call_seq: 1,
            price: am_domain::money::CallPrice::local(),
            rate: am_domain::money::Rate::none("EUR"),
            counted_input_tokens: 0,
            max_output_tokens: 0,
            week: "2026-11-23".into(),
            team: "core".into(),
            taint: Taint::Clean,
            purpose: am_store::CallPurpose::Turn,
            prompt: vec![],
            account: "test-account".into(),
            model: "test-model".into(),
            turn: 1,
            try_kind: am_store::TryKind::First,
            window: None,
            caps: am_store::CallCaps::none("2026-11".to_string()),
        },
    )
    .unwrap();
    w.exec(
        sys(),
        WriteCommand::SettleAndFinishStep {
            call_id: call,
            usage: None,
            step_run_id: draft.clone(),
            status: "succeeded".into(),
            output: Some(output()),
        },
    )
    .unwrap();
    let item = new_id();
    w.exec(
        sys(),
        WriteCommand::PauseStep {
            step_run_id: approve.clone(),
            inputs: vec![StepInput {
                kind: "step_output".into(),
                from_step_run: Some(draft.clone()),
                from_item: None,
                from_row: None,
                label: "step:draft@1".into(),
                taint: Taint::Clean,
            }],
            taint: Taint::Clean,
            item: NewInboxItem {
                id: item.clone(),
                kind: InboxKind::Review,
                payload: Some(draft.clone()),
                taint: Taint::Clean,
                title: title(),
                body: body(),
                max_returns: Some(2),
            },
        },
    )
    .unwrap();
    Planted {
        run,
        draft,
        approve,
        item,
    }
}

/// The project's `state.db`.
pub fn db(rig: &Rig) -> std::path::PathBuf {
    rig.runtime
        .as_ref()
        .expect("a rig with a project")
        .state_db()
}

/// The row count of every table, by name.
pub fn counts(db: &Path) -> Vec<(String, i64)> {
    let raw = rusqlite::Connection::open(db).unwrap();
    let names: Vec<String> = raw
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    names
        .into_iter()
        .map(|n| {
            let c: i64 = raw
                .query_row(&format!("SELECT COUNT(*) FROM \"{n}\""), [], |r| r.get(0))
                .unwrap();
            (n, c)
        })
        .collect()
}

/// `r` is a 200 whose body holds no piece of the canary and shows the
/// redaction marker where it stood.
pub fn assert_redacted(what: &str, r: &Resp) {
    assert_eq!(r.status, 200, "{what}: {}", r.text());
    assert!(
        !r.body.contains(CANARY) && !r.body.contains(&CANARY[..16]),
        "{what}: the canary is in the response: {}",
        r.body
    );
    assert!(
        r.body.contains(am_domain::redaction::MARKER),
        "{what}: the marker shows where the canary stood: {}",
        r.body
    );
}
