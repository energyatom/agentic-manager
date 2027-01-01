//! Story 4.11b's rig (AD-15, AD-16, AD-38; R12): a department or template
//! recorded as an import Proposal by `agentic import` (run in process with
//! an interactive `FakeTerminal`), then applied only through the UI-class
//! route with the confirm token. Needs `../engine/support/mod.rs` as
//! `crate::support` and `support/server.rs` as `crate::server`.
//!
//! The API these tests pin (the part b plan's Code Map):
//!
//! ```text
//! am_app::cli::DepartmentContext { places, identity: Arc<dyn ProjectIdentity>, terminal, extract, caps }
//! am_app::cli::import(args, ctx, out, err).await -> i32
//!     an appliable import into a project opened on this Mac: prints the diff and
//!     "import Proposal <id>", records it (exact bytes), writes nothing to the project
//! am_app::import_apply::applier(root: &Path, store: &am_store::Store, knowledge: PathBuf)
//!     -> Arc<dyn am_server::ImportApplier>
//! am_server::AppStateBuilder::import_applier(self, Arc<dyn am_server::ImportApplier>) -> Self
//!
//! GET  /api/v1/imports              (CLI class, read) -> 200 Vec<am_api::ImportProposalDto>
//!      ImportProposalDto { id, createdAt, source: UntrustedTextDto, files: Vec<String>, applied: bool,
//!                        unreadable: Option<String> /* round 1: a record failing its checks, by id */ }
//! POST /api/v1/imports/{id}/apply   (UI class: session cookie, X-AM-CSRF, served Origin)
//!   body am_api::ImportApplyBody { confirm_token: Option<String> }     // {} or {"confirmToken": T}
//!   call 1           -> 202 ConfirmIssuedDto { preview: Some(ApplyPreviewDto { diff, words, widenings }) },
//!                       nothing written; one `confirm.token` frame on the session's live socket
//!   with the token   -> 200 am_api::ImportAppliedDto { id, historyIds, seedFiles, pausedSchedules }
//!                       the token's decision is `import#<plan fingerprint>`, recomputed from the
//!                       stored bytes at call 2: another plan -> 403 `confirm-token-invalid`
//!   the CLI token    -> 403 `ui-class-only`
//!   unknown id       -> 404 `import-not-found`; applied already -> 409 `import-applied`
//! ```
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use am_api::ConfirmIssuedDto;
use am_app::cli::DepartmentContext;
use am_domain::Clock;
use am_server::{AppState, FixtureRoute, bind, router_with_fixture, serve_router};
use am_store::Store;
use am_testkit::{FakeClock, FakeProjectIdentity, FakeTerminal};
use serde_json::{Value, json};

use crate::server::{Resp, Rig, Session, Ws, private_dir};
use crate::support::{CLOCK, Cli};

pub const IMPORTS: &str = "/api/v1/imports";

pub fn apply_path(id: &str) -> String {
    format!("{IMPORTS}/{id}/apply")
}

pub fn repo(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

/// The sample company's template folder and the fixture that names its
/// ids (kept out of `crates/`, AD-23).
pub fn sample() -> (PathBuf, Value) {
    let text = std::fs::read_to_string(repo("fixtures/templates/sample.json")).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    let folder = repo(&format!(
        "templates/samples/{}",
        v["sample"].as_str().unwrap()
    ));
    (folder, v)
}

pub fn blank_template() -> PathBuf {
    repo("templates/departments/blank")
}

/// Every file and folder under `root` (links not followed) with its bytes.
pub fn tree(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    if !root.exists() {
        return out;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            if e.file_type().unwrap().is_dir() {
                out.insert(rel, None);
                stack.push(p);
            } else {
                out.insert(rel, Some(std::fs::read(&p).unwrap()));
            }
        }
    }
    out
}

/// Every regular file under `root`.
pub fn files_of(root: &Path) -> BTreeMap<String, Vec<u8>> {
    tree(root)
        .into_iter()
        .filter_map(|(k, v)| v.map(|b| (k, b)))
        .collect()
}

pub fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

/// `tree(root)` without the one runtime file a project may hold.
pub fn project_tree(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    let mut t = tree(root);
    t.remove(am_domain::runtime::OPEN_MARKER);
    t
}

/// What `agentic import` printed.
#[derive(Debug)]
pub struct Ran {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Ran {
    pub fn all(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }
}

/// `agentic import <source> --project <root>` with an interactive
/// terminal (what a pty gives), in process.
pub async fn import_cli(cli: &Cli, source: &Path, root: &Path) -> Ran {
    import_cli_with(cli, source, root, Err("no zip in this test".into())).await
}

/// [`import_cli`] with the zip's reader `extract`.
pub async fn import_cli_with(
    cli: &Cli,
    source: &Path,
    root: &Path,
    extract: Result<am_app::extract::IsolatedCommand, String>,
) -> Ran {
    let ctx = DepartmentContext {
        places: cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        extract,
        caps: am_extract::ExtractCaps::default(),
    };
    let argv = vec![
        source.to_string_lossy().into_owned(),
        "--project".into(),
        root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::import(&argv, ctx, &mut out, &mut err).await;
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

/// The one import Proposal recorded in the project at `root`.
pub fn recorded(cli: &Cli, root: &Path) -> am_store::ImportProposal {
    let all = am_store::Reader::open(&cli.db(root))
        .unwrap()
        .import_proposals()
        .unwrap();
    assert_eq!(all.len(), 1, "one import Proposal");
    all.into_iter().next().unwrap()
}

/// A project opened once, with an import Proposal of `source` recorded.
pub async fn opened_with(cli: &Cli, project: &Path, source: &Path) -> (PathBuf, String) {
    let root = cli.dir.path().join("projects").join(
        project
            .file_name()
            .expect("a named folder")
            .to_string_lossy()
            .into_owned(),
    );
    crate::support::copy_files(project, &root);
    let root = root.canonicalize().unwrap();
    cli.open_once(&root);
    let before = project_tree(&root);
    let ran = import_cli(cli, source, &root).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        project_tree(&root),
        before,
        "the import CLI writes nothing to the project"
    );
    let id = recorded(cli, &root).id;
    assert!(ran.out.contains(&id), "the id is printed: {}", ran.all());
    (root, id)
}

/// The sample's first team exported from a copy of the sample into a
/// folder, with one seat's and one workflow's description edited so that
/// the import replaces both: (folder, seat path, workflow id).
pub fn edited_department(cli: &Cli, template: &Path, team: &str) -> (PathBuf, String, String) {
    let source_root = cli.dir.path().join("source");
    crate::support::copy_files(template, &source_root);
    let exported = am_config::department::export(&source_root, team)
        .unwrap_or_else(|e| panic!("{e}"))
        .files;
    let out = cli.dir.path().join("department");
    for (path, bytes) in &exported {
        let at = out.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, bytes).unwrap();
    }
    let edit = |rel: &str| {
        let text = std::fs::read_to_string(out.join(rel)).unwrap();
        let edited = text.replacen("description: ", "description: Imported. ", 1);
        assert_ne!(edited, text, "{rel} has a description");
        std::fs::write(out.join(rel), edited).unwrap();
    };
    let seat = exported
        .keys()
        .find(|k| k.starts_with("seats/"))
        .expect("a seat")
        .clone();
    edit(&seat);
    let workflow = exported
        .keys()
        .find_map(|k| {
            k.strip_prefix("workflows/")
                .and_then(|w| w.strip_suffix(".yaml"))
        })
        .expect("the department has a workflow")
        .to_string();
    edit(&format!("workflows/{workflow}.yaml"));
    (out, seat, workflow)
}

/// A trigger's state.
pub fn trigger_state(store: &Store, id: &str) -> String {
    store.reader().unwrap().trigger(id).unwrap().unwrap().state
}

/// A served project holding am-app's import applier.
pub struct Served {
    pub root: PathBuf,
    pub db: PathBuf,
    pub knowledge: PathBuf,
    pub store: Arc<Store>,
    pub rig: Rig,
}

pub async fn served(cli: &Cli, root: &Path) -> Served {
    let db = cli.db(root);
    let layout = cli.layout(root).expect("opened once");
    let store = Arc::new(Store::open(&db).unwrap());
    let clock = FakeClock::at(CLOCK);
    let applier = am_app::import_apply::applier(root, &store, layout.knowledge_dir(), Vec::new());
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port)
        .clock(clock.clone() as Arc<dyn Clock>)
        .project_db(db.clone())
        .project_writer(store.writer())
        .import_applier(applier)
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
        runtime: Some(layout.clone()),
        dir,
    };
    Served {
        root: root.to_path_buf(),
        db,
        knowledge: layout.knowledge_dir(),
        store,
        rig,
    }
}

impl Served {
    /// A UI-class POST of the apply route with `s`.
    pub async fn apply(&self, s: &Session, id: &str, body: &str) -> Resp {
        let mut h = s.auth();
        h.push(("Origin", self.rig.origin()));
        self.rig.send("POST", &apply_path(id), &h, body).await
    }

    /// Call 1: the 202's answer and the token read from `ws`.
    pub async fn call_one(&self, s: &Session, ws: &mut Ws, id: &str) -> (ConfirmIssuedDto, String) {
        let r = self.apply(s, id, "{}").await;
        assert_eq!(r.status, 202, "{}", r.text());
        let issued: ConfirmIssuedDto = serde_json::from_str(&r.body).unwrap();
        let frame = confirm_frame(ws, Duration::from_secs(5))
            .await
            .expect("the confirm.token frame on the asking socket");
        let token = frame["data"]["token"].as_str().unwrap().to_string();
        (issued, token)
    }

    pub fn history_count(&self) -> i64 {
        let c = rusqlite::Connection::open(&self.db).unwrap();
        c.query_row("SELECT COUNT(*) FROM config_history", [], |r| r.get(0))
            .unwrap()
    }
}

/// The body of call 2.
pub fn with_token(token: &str) -> String {
    json!({"confirmToken": token}).to_string()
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
