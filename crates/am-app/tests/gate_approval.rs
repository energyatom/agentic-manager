//! Epic 4 story 8 (AD-8, AD-15, AD-28; RULE-10): `agentic gate` shows an
//! Approval item, in process through `am_app::cli::gate` with am-testkit's
//! `FakeTerminal`, on stream copies of `fixtures/projects/hand-offs`. The
//! hold is made by the engine's own store command (a run of `gated` whose
//! step `draft` asked for an external-effect call).
//!
//! - The item is shown with the tool, its host, the size, the first record
//!   and the exact arguments (fenced as untrusted data), and the words
//!   "Approve it in the app": Approve once is the app's alone.
//! - `deny` records the Deny as a person: the item resolved `deny`, the
//!   approval `denied`, the step `running`; the call never ran.
//! - `a`, `approve`, `approve_once` and Review's keys write nothing.
//!
//! No network, no real model. Written before the API exists (tester,
//! 2026-12-15).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_app::cli::{GateContext, gate};
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_config::ModelRef;
use am_domain::{Actor, Decision, InboxKind, LlmProvider, RuntimeLayout, Taint};
use am_store::{HeldCall, NewInboxItem, Reader, WriteCommand, new_id};
use am_testkit::{FakeProjectIdentity, FakeTerminal};

type Providers = Arc<dyn Fn(&ModelRef) -> Result<Arc<dyn LlmProvider>, String> + Send + Sync>;

const TOOL: &str = "fixture_send";
const HOST: &str = "effect.invalid";
const ARGS: &str = "{\"to\":\"someone@effect.invalid\",\"records\":[{\"n\":1},{\"n\":2}]}";

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

#[derive(Debug)]
struct Ran {
    code: i32,
    out: String,
    err: String,
    shown: String,
}

impl Ran {
    fn all(&self) -> String {
        format!("{}\n{}\n{}", self.shown, self.out, self.err)
    }
}

struct Env {
    dir: tempfile::TempDir,
    places: Places,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env { dir, places }
}

impl Env {
    fn copy(&self) -> PathBuf {
        let root = self.dir.path().join("projects").join("hand-offs");
        am_testkit::copy_tree(&am_testkit::fixture("projects/hand-offs"), &root);
        root.canonicalize().unwrap()
    }

    fn layout(&self, root: &Path) -> RuntimeLayout {
        let id = am_config::read_company(root)
            .unwrap()
            .project_id
            .expect("opened once");
        self.places.base.project(&id)
    }

    fn reader(&self, root: &Path) -> Reader {
        Reader::open(&self.layout(root).state_db()).unwrap()
    }

    /// A run of `gated` whose `draft` holds one external call: the run and
    /// the Approval item's ids.
    fn held(&self, root: &Path) -> (String, String) {
        let opened = open_project(
            &self.places,
            &FakeProjectIdentity::new("Test Mac"),
            &OpenRequest {
                root: root.to_path_buf(),
                confirm_move: false,
                take_over: false,
            },
            &mut NoPrompt,
        )
        .unwrap();
        let w = opened.store.writer();
        let run = new_id();
        w.exec(
            engine(),
            WriteCommand::CreateRun {
                run_id: run.clone(),
                workflow: "gated".into(),
                origin: "manual".into(),
                steps: vec!["draft".into(), "approve".into(), "publish".into()],
                config_hash: None,
                accounts_sha256: None,
                destinations: Vec::new(),
                branches: vec![],
                hand_offs: vec![],
            },
        )
        .unwrap();
        let draft = opened.store.reader().unwrap().steps(&run).unwrap()[0]
            .id
            .clone();
        w.exec(
            engine(),
            WriteCommand::StartAttempt {
                step_run_id: draft.clone(),
                inputs: vec![],
                taint: Taint::Clean,
                prompt: vec![],
                writes: am_store::AttemptWrites {
                    seat: "first".into(),
                    table: None,
                    document: None,
                },
                started_at: am_store::now(),
            },
        )
        .unwrap();
        let item = new_id();
        w.exec(
            engine(),
            WriteCommand::HoldExternalCall {
                step_run_id: draft,
                call: HeldCall {
                    tool_call_id: new_id(),
                    call_seq: 1,
                    model_call_id: "call-1".into(),
                    tool: TOOL.into(),
                    host: Some(HOST.into()),
                    arguments_json: ARGS.into(),
                },
                item: NewInboxItem {
                    id: item.clone(),
                    kind: InboxKind::Approval,
                    payload: None,
                    taint: Taint::Clean,
                    title: format!("Approve the call of {TOOL}?"),
                    body: format!("Step `draft` asks to call {TOOL} on {HOST}. Nothing was run."),
                    max_returns: None,
                },
            },
        )
        .unwrap();
        drop(w);
        drop(opened);
        (run, item)
    }

    async fn gate(&self, root: &Path, term: &FakeTerminal) -> Ran {
        let providers: Providers = Arc::new(|_| Err("no model in this test".to_string()));
        let ctx = GateContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            providers: am_app::cli::fixed(providers),
            clock: am_testkit::FakeClock::at("2026-11-25T09:00:00Z"),
            limits: am_engine::limits::ExecLimits::new(),
            raw_stream: None,
        };
        let argv = vec!["--project".to_string(), root.to_string_lossy().into_owned()];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = gate(&argv, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
            shown: term.shown(),
        }
    }
}

#[tokio::test]
async fn the_gate_shows_the_payload_and_says_approve_it_in_the_app() {
    let env = env();
    let root = env.copy();
    let (run, item) = env.held(&root);
    let t = FakeTerminal::new();
    t.line("s");
    let ran = env.gate(&root, &t).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    for needle in [
        item.as_str(),
        TOOL,
        HOST,
        "someone@effect.invalid",
        "{\"n\":1}",
        &format!("{} bytes", ARGS.len()),
        "Approve it in the app",
        "untrusted",
    ] {
        assert!(
            ran.shown.contains(needle),
            "shows {needle:?}: {}",
            ran.all()
        );
    }
    let r = env.reader(&root);
    assert_eq!(r.inbox_item(&item).unwrap().unwrap().status, "open");
    assert_eq!(r.steps(&run).unwrap()[0].status, "waiting_human");
}

#[tokio::test]
async fn deny_is_recorded_from_the_gate_as_a_person() {
    let env = env();
    let root = env.copy();
    let (run, item) = env.held(&root);
    let t = FakeTerminal::new();
    t.line("deny");
    let ran = env.gate(&root, &t).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let r = env.reader(&root);
    let it = r.inbox_item(&item).unwrap().unwrap();
    assert_eq!(it.decision, Some(Decision::Deny), "{}", ran.all());
    assert!(
        it.resolved_by
            .as_deref()
            .is_some_and(|a| a.contains("\"kind\":\"human\""))
    );
    assert_eq!(r.tool_approval(&item).unwrap().unwrap().status, "denied");
    assert_eq!(r.steps(&run).unwrap()[0].status, "running");
}

#[tokio::test]
async fn approve_words_write_nothing_in_the_gate() {
    let env = env();
    let root = env.copy();
    let (_run, item) = env.held(&root);
    for typed in ["a", "approve", "approve_once", "r", "j", "d"] {
        let t = FakeTerminal::new();
        t.line(typed);
        let ran = env.gate(&root, &t).await;
        let r = env.reader(&root);
        assert_eq!(
            r.inbox_item(&item).unwrap().unwrap().status,
            "open",
            "{typed}: {}",
            ran.all()
        );
        assert_eq!(r.tool_approval(&item).unwrap().unwrap().status, "held");
    }
}
