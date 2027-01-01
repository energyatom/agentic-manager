//! Story 4.18a's rig (AD-15, AD-16; R18): the approved grant set and the
//! hold. A fixture copied and opened once on this Mac (engine support's
//! `Cli`), the owner's approval through the store's one typed command, a
//! hand edit, and a served project holding am-app's run driver and the
//! Reload confirmation. Needs `../engine/support/mod.rs` as
//! `crate::support` and `support/server.rs` as `crate::server`.
//!
//! The API these tests pin (tester, 2026-12-17; the plan's Code Map and
//! Boundaries), beside `crates/am-store/tests/grant_set.rs` and
//! `crates/am-config/tests/held_widenings.rs`:
//!
//! ```text
//! am_store::{GrantApproval, GrantReason, ApprovedGrantSet}; Writer::approve_grant_set(Actor, GrantApproval) -> Result<u32, StoreError> (only Actor::Human)
//! am_store::Reader::approved_grant_set() -> Result<Option<ApprovedGrantSet>, StoreError>
//! am_config::{grant_files, snapshot_of_files, held_widenings}
//!
//! am_app::grant_hold::HOLD_FIX: &str = "Review it in the app (Reload) before anything runs"
//! am_app::grant_hold::check(store: &am_store::Store, root: &Path, snapshot: &am_config::ConfigSnapshot,
//!     not_done: &str) -> Result<(), String>
//!     // Err: words naming each widening's sentence, then HOLD_FIX and `not_done`;
//!     // a set that cannot be read (a hash that does not match) holds too
//! am_app::grant_hold::reloader(places: &am_app::runtime::Places, root: &Path,
//!     store: Arc<am_store::Store>, project_id: &str) -> Arc<dyn am_server::ConfigReloader>
//! am_server::AppStateBuilder::config_reloader(self, Arc<dyn am_server::ConfigReloader>) -> Self
//! the hold refuses (before any run row): run::planned_on (ServeDriver: manual, scheduled,
//!     catch-up, queued, triggered), run::start (`agentic run`), sources::load
//!     (`agentic sources load`), drop_watch's loads; refusal words contain HOLD_FIX
//!     and every held widening's sentence; the check runs right after the snapshot is
//!     built, before providers, Accounts or the plan are read, so it is the refusal shown
//!
//! POST /api/v1/config/reload    (UI class: session cookie, X-AM-CSRF, served Origin)
//!   body am_api::ReloadBody { confirm_token: Option<String> }          // camelCase: {} or {"confirmToken": T}
//!   nothing widens       -> 200 am_api::ConfigReloadedDto { version: u32, reason: String, history_ids: Vec<String> }
//!   something widens     -> 202 am_api::ConfirmIssuedDto { .., preview: Some(ApplyPreviewDto { diff, words, widenings }) },
//!                           nothing written; one `confirm.token` frame on the asking session's live socket only
//!                           (no live socket of that session: 409 `websocket-required`)
//!   with the token       -> 200 ConfigReloadedDto (reason "reload", or "first_load" when no set existed);
//!                           the token's decision is `reload#<files hash>#<fingerprint>`: replayed, expired
//!                           (> 2 min, server clock), another session's, or a file changed since call 1
//!                           -> 403 `confirm-token-invalid`, nothing written, the token consumed
//!   the CLI token        -> 403 `ui-class-only`
//!   nothing to take in   -> 409 `nothing-to-reload`
//!   another project_id   -> 409 `identity-change`; a config with errors -> 422 `config-invalid`
//! GET /api/v1/config/hold       (CLI class, read)
//!   200 am_api::ConfigHoldDto { held: bool, first_load: bool, widenings: Vec<UntrustedTextDto>,
//!       changed_files: Vec<String>, words: String }                   // camelCase
//! ```
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use am_api::{ConfigHoldDto, ConfirmIssuedDto};
use am_app::cli::RunContext;
use am_config::ModelRef;
use am_domain::{
    Actor, Clock, HumanActor, LlmProvider, RunDriver, RunDriverError, RunStartRequest, RunStarted,
};
use am_server::{AppState, FixtureRoute, bind, router_with_fixture, serve_router};
use am_store::{ApprovedGrantSet, GrantApproval, GrantReason, Reader, Store};
use am_testkit::{FakeClock, FakeProjectIdentity, FakeTerminal};
use serde_json::{Value, json};

use crate::server::{Resp, Rig, Session, TOKEN_HEADER, Ws, private_dir};
use crate::support::{CLOCK, Cli, Providers, texts};

pub const RELOAD: &str = "/api/v1/config/reload";
pub const HOLD: &str = "/api/v1/config/hold";
pub const RUNS: &str = "/api/v1/runs";
/// The words every hold refusal carries.
pub const HOLD_WORDS: &str = "Review it in the app (Reload)";

/// The `scheduled` fixture's seat and workflow.
pub const SEAT: &str = "seats/alpha.md";
pub const WORKFLOW: &str = "hello";
/// The hand edit that widens: a host and a capability, put at the top of
/// the seat's front matter.
pub const WIDEN_FROM: &str = "---\n";
pub const WIDEN_TO: &str = "---\nallowed_hosts:\n  - example.org\ncapabilities:\n  web_search:\n    on: true\n    provider: builtin\n";
/// The classifier's sentences for that edit.
pub const HOST_SENTENCE: &str = "Lets seat alpha reach example.org.";
pub const CAPABILITY_SENTENCE: &str = "Switches web_search on for seat alpha";
/// The description the app writes into the seat, so the file has History
/// (an outside change is judged against it).
pub const APP_DESCRIPTION: &str = "Answers the one step in one line";

pub fn person() -> Actor {
    HumanActor::new("owner", "Owner").into()
}

/// Whether `text` is a hold refusal.
pub fn held(text: &str) -> bool {
    text.contains(HOLD_WORDS)
}

/// The owner approves the files on disk now, through the store's one
/// typed command (the test's own confirmation of a first load).
pub fn approve(store: &Store, root: &Path, reason: GrantReason) -> u32 {
    store
        .writer()
        .approve_grant_set(
            person(),
            GrantApproval {
                reason,
                files: am_config::grant_files(root),
                outside_edits: Vec::new(),
                widened: Vec::new(),
            },
        )
        .expect("the owner approves the files")
}

/// [`approve`] of a project opened once through `cli`, as a first load.
pub fn confirm_first_load(cli: &Cli, root: &Path) -> u32 {
    let store = Store::open(&cli.db(root)).unwrap();
    approve(&store, root, GrantReason::FirstLoad)
}

pub fn approved(db: &Path) -> Option<ApprovedGrantSet> {
    Reader::open(db).unwrap().approved_grant_set().unwrap()
}

/// The approved sets' rows, read raw (they count even when a hash does
/// not match).
pub fn set_rows(db: &Path) -> i64 {
    let c = rusqlite::Connection::open(db).unwrap();
    c.query_row("SELECT COUNT(*) FROM approved_grant_sets", [], |r| r.get(0))
        .unwrap()
}

pub fn runs(db: &Path) -> usize {
    Reader::open(db).unwrap().runs().unwrap().len()
}

/// The History entries of `file`, oldest first: (kind, after bytes).
pub fn history_of(db: &Path, file: &str) -> Vec<(String, Vec<u8>)> {
    let c = rusqlite::Connection::open(db).unwrap();
    let mut st = c
        .prepare("SELECT kind, after_bytes FROM config_history WHERE file = ?1 ORDER BY seq")
        .unwrap();
    st.query_map([file], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// The audit entries of `action`.
pub fn audit_of(db: &Path, action: &str) -> Vec<Value> {
    crate::support::journal(db).entries(action)
}

/// A hand edit: the first `from` in `rel` becomes `to`.
pub fn hand_edit(root: &Path, rel: &str, from: &str, to: &str) {
    let path = root.join(rel);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{rel} has no `{from}`:\n{text}");
    std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

/// The widening hand edit of [`SEAT`].
pub fn widen(root: &Path) {
    hand_edit(root, SEAT, WIDEN_FROM, WIDEN_TO);
}

/// The app's own edit of the seat's description (a person's, through the
/// config writer over the project's History).
pub fn app_edit_description(store: &Store, root: &Path, to: &str) {
    let history = Arc::new(am_store::StoreConfigHistory::new(store).unwrap());
    let writer = am_config::ConfigWriter::open(root, history).unwrap();
    writer
        .apply(
            crate::support::owner(),
            am_config::ConfigEdit {
                file: SEAT.into(),
                ops: vec![am_config::EditOp::Set {
                    path: vec!["description".into()],
                    value: json!(to),
                }],
                body: None,
            },
        )
        .expect("the app's edit of the description");
}

/// A fresh model for every step on the fixtures' `local-lmstudio`, which
/// answers one line; any other Account is refused in words.
pub fn answering() -> Providers {
    Arc::new(|model: &ModelRef| {
        if model.account == "local-lmstudio" {
            Ok(texts(&["Hello."]) as Arc<dyn LlmProvider>)
        } else {
            Err(format!(
                "the test has no provider for Account {}",
                model.account
            ))
        }
    })
}

/// No provider at all (a start that gets past the hold fails in words).
pub fn refusing() -> Providers {
    Arc::new(|model: &ModelRef| {
        Err(format!(
            "the test has no provider for Account {}",
            model.account
        ))
    })
}

/// `fixtures/projects/<fixture>` copied and opened once: the Cli, the
/// root and the database.
pub fn opened(fixture: &str) -> (Cli, PathBuf, PathBuf) {
    let cli = crate::support::cli();
    let root = cli.copy_of(fixture);
    cli.open_once(&root);
    let db = cli.db(&root);
    (cli, root, db)
}

// ------------------------------------------------------------- the server

/// A served project: am-app's run driver and Reload confirmation.
pub struct Served {
    pub cli: Cli,
    pub root: PathBuf,
    pub db: PathBuf,
    pub store: Arc<Store>,
    pub driver: Arc<dyn RunDriver>,
    pub rig: Rig,
}

pub async fn served_on(cli: Cli, root: PathBuf) -> Served {
    let db = cli.db(&root);
    let layout = cli.layout(&root).expect("opened once");
    let project_id = am_config::read_company(&root)
        .unwrap()
        .project_id
        .expect("an id");
    let store = Arc::new(Store::open(&db).unwrap());
    let clock = FakeClock::at(CLOCK);
    let ctx = RunContext {
        places: cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(answering()),
        clock: clock.clone(),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let hold = store.unsaved_stop();
    let driver: Arc<dyn RunDriver> =
        am_app::serve_driver::ServeDriver::holding(ctx, root.clone(), store.clone(), hold);
    let reloader = am_app::grant_hold::reloader(&cli.places, &root, store.clone(), &project_id);
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port)
        .clock(clock.clone() as Arc<dyn Clock>)
        .project_db(db.clone())
        .project_writer(store.writer())
        .run_driver(driver.clone())
        .config_updater(am_app::config_update::updater(
            &root,
            &store,
            reloader.clone(),
            Vec::new(),
        ))
        .config_reloader(reloader)
        .build();
    let fixture = FixtureRoute::new();
    let router = router_with_fixture(state.clone(), fixture.clone());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    let dir = tempfile::tempdir().unwrap();
    private_dir(&dir.path().join("rt"));
    let rig = Rig {
        state,
        port,
        clock,
        fixture,
        store: Some(Store::open(&db).unwrap()),
        runtime: Some(layout),
        dir,
    };
    Served {
        cli,
        root,
        db,
        store,
        driver,
        rig,
    }
}

impl Served {
    /// A manual start over the API with the CLI token.
    pub async fn start_manual(&self, key: &str) -> Resp {
        self.rig
            .send(
                "POST",
                RUNS,
                &[(TOKEN_HEADER, self.rig.token())],
                &json!({"workflow": WORKFLOW, "idempotencyKey": key}).to_string(),
            )
            .await
    }

    /// A schedule's fire, through the driver the scheduler uses.
    pub async fn start_scheduled(&self) -> Result<RunStarted, RunDriverError> {
        self.driver
            .start(RunStartRequest::Scheduled {
                workflow: WORKFLOW.into(),
                trigger_id: "hold-test".into(),
                fire: Default::default(),
            })
            .await
    }

    /// `GET /api/v1/config/hold` with the CLI token.
    pub async fn hold(&self) -> ConfigHoldDto {
        let r = self
            .rig
            .get(HOLD, &[(TOKEN_HEADER, self.rig.token())])
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        assert!(r.body.contains("\"firstLoad\""), "camelCase: {}", r.body);
        serde_json::from_str(&r.body).unwrap_or_else(|e| panic!("{e}: {}", r.body))
    }

    /// A UI-class POST of the Reload route with `s`.
    pub async fn reload(&self, s: &Session, body: &str) -> Resp {
        let mut h = s.auth();
        h.push(("Origin", self.rig.origin()));
        self.rig.send("POST", RELOAD, &h, body).await
    }

    /// Call 1 of a widening Reload: the 202's answer and the token read
    /// from `ws` (the session's live socket).
    pub async fn call_one(&self, s: &Session, ws: &mut Ws) -> (ConfirmIssuedDto, String) {
        let r = self.reload(s, "{}").await;
        assert_eq!(r.status, 202, "{}", r.text());
        let issued: ConfirmIssuedDto = serde_json::from_str(&r.body).unwrap();
        let frame = confirm_frame(ws, Duration::from_secs(5))
            .await
            .expect("the confirm.token frame on the asking socket");
        assert!(frame.get("seq").is_none(), "a private frame: {frame}");
        let token = frame["data"]["token"].as_str().unwrap().to_string();
        (issued, token)
    }

    pub fn approved(&self) -> Option<ApprovedGrantSet> {
        approved(&self.db)
    }
}

/// The body of call 2.
pub fn with_token(token: &str) -> String {
    json!({"confirmToken": token}).to_string()
}

/// The widening sentences a preview shows.
pub fn preview_sentences(issued: &ConfirmIssuedDto) -> Vec<String> {
    issued
        .preview
        .as_ref()
        .expect("a Reload's preview")
        .widenings
        .iter()
        .map(|w| w.text.clone())
        .collect()
}

/// Whether one of `texts` holds `needle`.
pub fn any_holds(texts: &[String], needle: &str) -> bool {
    texts.iter().any(|t| t.contains(needle))
}

/// Reads text frames until one is `{"kind":"confirm.token",..}`.
pub async fn confirm_frame(ws: &mut Ws, wait: Duration) -> Option<Value> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        let (op, payload) = ws.next_frame(left).await?;
        match op {
            0x1 => {
                let v: Value = serde_json::from_slice(&payload).unwrap();
                if v["kind"] == "confirm.token" {
                    return Some(v);
                }
            }
            0x8 => return None,
            _ => {}
        }
    }
}

/// The error envelope's `code`.
pub fn code(r: &Resp) -> String {
    serde_json::from_str::<Value>(&r.body)
        .ok()
        .and_then(|v| v["code"].as_str().map(str::to_string))
        .unwrap_or_default()
}

/// An approval's files for a bare check (`grant_files` of `root`).
pub fn files_now(root: &Path) -> BTreeMap<String, Vec<u8>> {
    am_config::grant_files(root)
}

/// The project at `root` loaded as it is on disk.
pub fn snapshot_now(root: &Path) -> am_config::ConfigSnapshot {
    am_config::snapshot_of_files(root, am_config::grant_files(root))
        .unwrap()
        .snapshot
        .expect("the project loads with no error")
}

pub fn system() -> Actor {
    Actor::System {
        component: "test".into(),
    }
}
