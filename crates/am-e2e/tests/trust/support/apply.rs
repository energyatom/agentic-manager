//! Story 4.33b's rig (apply, Undo, start my own edit): a server on a real
//! project (a copy of `fixtures/projects/valid`, its runtime folder beside
//! it) with the project's writer, a pin check and am-app's Proposal
//! applier. Needs `../engine/support/mod.rs` as `crate::support`,
//! `support/server.rs` as `crate::server`, `support/inbox.rs` as
//! `crate::inbox`, `support/confirm.rs` as `crate::confirm` and
//! `support/proposal.rs` as `crate::proposal`.
//!
//! The API these tests pin (tester, 2026-12-16; the plan's Code Map):
//!
//! ```text
//! am_app::proposal_apply::applier_with(root, &Store, snapshot: Arc<dyn Fn() -> Result<String, String> + Send + Sync>)
//!     -> Arc<dyn am_server::ProposalApplier>
//! am_server::AppStateBuilder::proposal_applier(Arc<dyn ProposalApplier>)
//! POST /api/v1/inbox/{id}/resolve {"decision":"apply"}                    -> 202 ConfirmIssuedDto { .., preview: Some(ApplyPreviewDto) }
//! POST /api/v1/inbox/{id}/resolve {"decision":"apply","confirmToken":T}   -> 200 ProposalAppliedDto { itemId, proposalId, historyId }
//! POST /api/v1/inbox/{id}/undo-apply {}  /  {"confirmToken":T}             -> 202 / 200 ProposalUndoneDto { itemId, proposalId, historyId, undoneEntryId }
//! POST /api/v1/inbox/{id}/own-edit {}                                      -> 200 OwnEditDto { patches: UntrustedTextDto, taintedOrigin, words }
//! am_store::Reader::proposal_application(proposal_id) -> Option<ProposalApplication { history_id, item_id, .. }>
//! ```
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_domain::{Clock, RuntimeLayout};
use am_engine::run::run_plan;
use am_server::{AppState, FixtureRoute, PinCheck, bind, router_with_fixture, serve_router};
use am_store::{ProposalRow, Store};
use am_testkit::FakeClock;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::confirm::confirm_frame;
use crate::inbox::{FakePin, resolve};
use crate::proposal::{proposals, proposer, proposing};
use crate::server::{Resp, Rig, Session, T0, Ws, private_dir};
use crate::support::{HASH, owner, plan, poisoned, step};

/// The seat file the Proposals edit.
pub const SEAT: &str = "seats/alpha.md";

/// A served real project with the applier.
pub struct Applying {
    pub rig: Rig,
    pub root: PathBuf,
    /// What the applier's snapshot check gives now (`HASH`: the runs' pin).
    pub snapshot: Arc<Mutex<Result<String, String>>>,
}

impl Applying {
    pub fn store(&self) -> &Store {
        self.rig.store.as_ref().expect("a project")
    }

    pub fn db(&self) -> PathBuf {
        self.rig.runtime.as_ref().unwrap().state_db()
    }

    pub fn seat(&self) -> Vec<u8> {
        std::fs::read(self.root.join(SEAT)).unwrap()
    }

    /// A config writer of the project over its History (the owner's own
    /// edits in the tests).
    pub fn writer(&self) -> am_config::ConfigWriter {
        let history = Arc::new(am_store::StoreConfigHistory::new(self.store()).unwrap());
        am_config::ConfigWriter::open(&self.root, history).unwrap()
    }

    pub fn set_snapshot(&self, now: Result<String, String>) {
        *self.snapshot.lock().unwrap() = now;
    }
}

/// The rig, with or without the applier.
pub async fn applying_with(applier: bool) -> Applying {
    if applier {
        rig_with(|root, store, snapshot| {
            let now = snapshot.clone();
            Some(am_app::proposal_apply::applier_with(
                root,
                store,
                Arc::new(move || now.lock().unwrap().clone()),
            ))
        })
        .await
    } else {
        rig_with(|_, _, _| None).await
    }
}

/// Story 4.17: the rig with the applier `make` gives (a fake one, to show
/// what the route does with the widening list it is handed).
pub async fn rig_with(
    make: impl FnOnce(
        &Path,
        &Store,
        &Arc<Mutex<Result<String, String>>>,
    ) -> Option<Arc<dyn am_server::ProposalApplier>>,
) -> Applying {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    std::fs::create_dir(&root).unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/projects/valid");
    am_testkit::copy_tree(&fixture, &root);
    let clock = FakeClock::at(T0);
    let (listener, port) = bind(0).await.unwrap();
    let rt = dir.path().join("rt");
    private_dir(&rt);
    let layout = RuntimeLayout::at(rt);
    let store = Store::open(&layout.state_db()).unwrap();
    let snapshot = Arc::new(Mutex::new(Ok(HASH.to_string())));
    let mut builder = AppState::builder(port)
        .clock(clock.clone() as Arc<dyn Clock>)
        .project_db(layout.state_db())
        .project_writer(store.writer())
        .pin_check(FakePin::new(HASH) as Arc<dyn PinCheck>);
    if let Some(applier) = make(&root, &store, &snapshot) {
        builder = builder.proposal_applier(applier);
    }
    let state = builder.build();
    let fixture = FixtureRoute::new();
    let router = router_with_fixture(state.clone(), fixture.clone());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    Applying {
        rig: Rig {
            state,
            port,
            clock,
            fixture,
            store: Some(store),
            runtime: Some(layout),
            dir,
        },
        root,
        snapshot,
    }
}

pub async fn applying() -> Applying {
    applying_with(true).await
}

/// `propose_change` arguments with `patches` (a JSON list).
pub fn args_with(patches: Value) -> String {
    json!({"patches": patches, "summary": "Raise the per-run budget."}).to_string()
}

/// One patch of [`SEAT`] setting `budget.per_run` to `value`.
pub fn seat_patch(value: Value) -> Value {
    json!([{"file": SEAT, "ops": [
        {"op": "set", "path": ["budget", "per_run"], "value": value}
    ]}])
}

/// A run whose one step (poisoned when `tainted`) proposed `patches`.
pub async fn proposed_with(a: &Applying, patches: Value, tainted: bool) -> ProposalRow {
    let llm = proposer(&[args_with(patches)]);
    let mut s = proposing(step("a", llm));
    if tainted {
        s = poisoned(s);
    }
    let outcome = run_plan(
        a.store(),
        owner(),
        "manual",
        &plan(vec![s]),
        CancellationToken::new(),
    )
    .await
    .expect("the run is journaled");
    let mut all = proposals(a.store(), &outcome.run_id);
    assert_eq!(all.len(), 1, "{outcome:?} {all:#?}");
    all.remove(0)
}

/// An ordinary Proposal setting the seat's `budget.per_run` to 2.
pub async fn proposed(a: &Applying) -> ProposalRow {
    proposed_with(a, seat_patch(json!(2)), false).await
}

pub const APPLY: &str = r#"{"decision":"apply"}"#;

pub fn apply_with(token: &str) -> String {
    json!({"decision": "apply", "confirmToken": token}).to_string()
}

pub fn undo_path(id: &str) -> String {
    format!("/api/v1/inbox/{id}/undo-apply")
}

pub fn own_edit_path(id: &str) -> String {
    format!("/api/v1/inbox/{id}/own-edit")
}

/// A UI-class POST to `path` with `body`.
pub async fn post(rig: &Rig, s: &Session, path: &str, body: &str) -> Resp {
    let mut h = s.auth();
    h.push(("Origin", rig.origin()));
    rig.send("POST", path, &h, body).await
}

pub fn undo_with(token: &str) -> String {
    json!({"confirmToken": token}).to_string()
}

/// Call 1 of `body`'s exchange on `path`: the 202 and the token from `ws`.
pub async fn first_call(
    rig: &Rig,
    s: &Session,
    ws: &mut Ws,
    path: &str,
    body: &str,
) -> (Value, String) {
    let r = post(rig, s, path, body).await;
    assert_eq!(r.status, 202, "{}", r.text());
    let issued: Value = serde_json::from_str(&r.body).unwrap();
    let frame = confirm_frame(ws, Duration::from_secs(5))
        .await
        .expect("the confirm.token frame on the asking socket");
    let token = frame["data"]["token"].as_str().unwrap().to_string();
    (issued, token)
}

/// Call 1 of an apply of `item`.
pub async fn issue_apply(rig: &Rig, s: &Session, ws: &mut Ws, item: &str) -> (Value, String) {
    first_call(rig, s, ws, &crate::inbox::resolve_path(item), APPLY).await
}

/// Both calls of an apply of `item`: the 200's body.
pub async fn apply(rig: &Rig, s: &Session, ws: &mut Ws, item: &str) -> Value {
    let (_, token) = issue_apply(rig, s, ws, item).await;
    let r = resolve(rig, s, item, &apply_with(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    serde_json::from_str(&r.body).unwrap()
}

/// What an apply writes: the seat's bytes, every History entry and pending
/// intent, every item's status and decision.
#[derive(Debug, PartialEq)]
pub struct Written {
    pub seat: Vec<u8>,
    pub history: usize,
    pub intents: usize,
    pub items: Vec<(String, String, Option<String>)>,
}

pub fn written(a: &Applying) -> Written {
    let c = rusqlite::Connection::open(a.db()).unwrap();
    let count =
        |sql: &str| -> usize { c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap() as usize };
    let mut st = c
        .prepare("SELECT id, status, decision FROM inbox_items ORDER BY id")
        .unwrap();
    let items = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    Written {
        seat: a.seat(),
        history: count("SELECT COUNT(*) FROM config_history"),
        intents: count("SELECT COUNT(*) FROM config_intents"),
        items,
    }
}

/// The envelope's `details` field.
pub fn details(r: &Resp) -> Value {
    let v: Value = serde_json::from_str(&r.body).unwrap();
    v["details"].clone()
}

/// The project root of `a` as a path (for the writer's own checks).
pub fn root(a: &Applying) -> &Path {
    &a.root
}
