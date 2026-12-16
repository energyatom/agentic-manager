//! Epic 4 story 10, part 1 (AD-10, AD-15, AD-28; plan matrix rows
//! "Dismiss" and "Apply refused" at the CLI): `agentic gate` shows a
//! Proposal item, in process through `am_app::cli::gate` with am-testkit's
//! `FakeTerminal`, on stream copies of `fixtures/projects/hand-offs`. The
//! Proposal is raised by the store's own `RaiseProposal`, as the running
//! attempt's seat.
//!
//! - The item is shown with its title and body; a tainted-origin one adds
//!   the line "Made by a step that read untrusted content, so it can never
//!   be applied; dismiss it, or start your own edit from it in the app.";
//!   an ordinary one does not.
//! - `d` records the Dismiss as a person; `a`, `apply`, `approve` and
//!   Review's keys write nothing (Dismiss and skip only).
//!
//! Story 4.33a (T14): a step-run-less item (a person's re-proposal) is
//! shown, saying a person re-proposed it; an ordinary Proposal points to
//! the app ("Only a signed-in app window can apply or re-propose it (Inbox); Dismiss works
//! here."); still Dismiss only.
//!
//! No network, no real model. Written before the API exists (tester,
//! 2026-12-15; 4.33a's tests 2026-12-16).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_app::cli::{GateContext, gate};
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_config::ModelRef;
use am_domain::proposal::ProposalArgs;
use am_domain::{Actor, Decision, LlmProvider, RuntimeLayout, Taint};
use am_store::{Reader, StepInput, WriteCommand, new_id};
use am_testkit::{FakeProjectIdentity, FakeTerminal};

type Providers = Arc<dyn Fn(&ModelRef) -> Result<Arc<dyn LlmProvider>, String> + Send + Sync>;

const SEAT: &str = "first";
const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
const TAINTED_LINE: &str = "Made by a step that read untrusted content, so it can never be applied; dismiss it, or start your own edit from it in the app.";
const TITLE: &str = "A proposed change waits for you";
const ORDINARY_LINE: &str =
    "Only a signed-in app window can apply or re-propose it (Inbox); Dismiss works here.";
const REPROPOSED: &str = "re-proposed by a person";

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

    /// A run of `gated` whose `draft` (tainted or not) proposed a change:
    /// the Proposal item's id.
    fn proposed(&self, root: &Path, taint: Taint) -> String {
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
        let uuid = uuid::Uuid::now_v7();
        let run = uuid.to_string();
        w.exec(
            engine(),
            WriteCommand::CreateRun {
                run_id: run.clone(),
                workflow: "gated".into(),
                origin: "manual".into(),
                steps: vec!["draft".into(), "approve".into(), "publish".into()],
                config_hash: Some(HASH.into()),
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
        let inputs = if taint.is_tainted() {
            vec![StepInput {
                kind: "untrusted".into(),
                from_step_run: None,
                from_item: None,
                from_row: None,
                label: "test:poisoned-page".into(),
                taint: Taint::Tainted,
            }]
        } else {
            vec![]
        };
        w.exec(
            engine(),
            WriteCommand::StartAttempt {
                step_run_id: draft.clone(),
                inputs,
                taint,
                prompt: vec![],
                writes: am_store::AttemptWrites {
                    seat: SEAT.into(),
                    table: None,
                    document: None,
                },
                started_at: am_store::now(),
            },
        )
        .unwrap();
        w.exec(
            engine(),
            WriteCommand::ReserveCall {
                step_run_id: draft.clone(),
                call_id: new_id(),
                call_seq: 1,
                price: am_domain::money::CallPrice::local(),
                rate: am_domain::money::Rate::none("EUR"),
                counted_input_tokens: 0,
                max_output_tokens: 0,
                week: "2026-11-23".into(),
                team: "core".into(),
                taint,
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
        let call = new_id();
        w.exec(
            engine(),
            WriteCommand::RecordToolCall {
                tool_call_id: call.clone(),
                step_run_id: draft.clone(),
                call_seq: 1,
                tool: "propose_change".into(),
                status: "issued".into(),
            },
        )
        .unwrap();
        let args: ProposalArgs = am_store::parse_proposal_args(
            r#"{"patches":[{"file":"seats/first.yaml","ops":[{"op":"set","path":["limits","max_turns"],"value":3}]}],"summary":"Raise the turn cap."}"#,
        )
        .unwrap();
        w.exec(
            Actor::Seat {
                seat: SEAT.into(),
                run: uuid,
                step: "draft".into(),
            },
            WriteCommand::RaiseProposal {
                step_run_id: draft,
                tool_call_id: call,
                call_seq: 1,
                proposal_id: new_id(),
                args,
                snapshot_hash: HASH.into(),
                receipt: "Proposal recorded.".into(),
            },
        )
        .unwrap();
        let item = opened.store.reader().unwrap().proposals(&run).unwrap()[0]
            .item_id
            .clone();
        drop(w);
        drop(opened);
        item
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
async fn the_gate_shows_a_tainted_origin_proposal_with_its_line() {
    let env = env();
    let root = env.copy();
    let item = env.proposed(&root, Taint::Tainted);
    let t = FakeTerminal::new();
    t.line("s");
    let ran = env.gate(&root, &t).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    for needle in [item.as_str(), TITLE, TAINTED_LINE] {
        assert!(
            ran.shown.contains(needle),
            "shows {needle:?}: {}",
            ran.all()
        );
    }
    assert_eq!(
        env.reader(&root).inbox_item(&item).unwrap().unwrap().status,
        "open"
    );
}

#[tokio::test]
async fn an_ordinary_proposal_has_no_tainted_origin_line() {
    let env = env();
    let root = env.copy();
    let item = env.proposed(&root, Taint::Clean);
    let t = FakeTerminal::new();
    t.line("s");
    let ran = env.gate(&root, &t).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.shown.contains(TITLE), "{}", ran.all());
    assert!(ran.shown.contains(&item), "{}", ran.all());
    assert!(!ran.shown.contains(TAINTED_LINE), "{}", ran.all());
}

#[tokio::test]
async fn dismiss_is_recorded_from_the_gate_as_a_person() {
    for taint in [Taint::Tainted, Taint::Clean] {
        let env = env();
        let root = env.copy();
        let item = env.proposed(&root, taint);
        let t = FakeTerminal::new();
        t.line("d");
        let ran = env.gate(&root, &t).await;
        assert_eq!(ran.code, 0, "{taint:?}: {}", ran.all());
        let it = env.reader(&root).inbox_item(&item).unwrap().unwrap();
        assert_eq!(it.status, "resolved", "{taint:?}: {}", ran.all());
        assert_eq!(it.decision, Some(Decision::Dismiss));
        assert!(
            it.resolved_by
                .as_deref()
                .is_some_and(|a| a.contains("\"kind\":\"human\"")),
            "{taint:?}"
        );
    }
}

#[tokio::test]
async fn apply_and_other_kinds_keys_write_nothing_in_the_gate() {
    for taint in [Taint::Tainted, Taint::Clean] {
        let env = env();
        let root = env.copy();
        let item = env.proposed(&root, taint);
        for typed in ["a", "apply", "approve", "approve_once", "r", "j", "deny"] {
            let t = FakeTerminal::new();
            t.line(typed);
            let ran = env.gate(&root, &t).await;
            let it = env.reader(&root).inbox_item(&item).unwrap().unwrap();
            assert_eq!(it.status, "open", "{taint:?} {typed}: {}", ran.all());
        }
    }
}

/// Story 4.33a (T14): an ordinary Proposal points to the app.
#[tokio::test]
async fn an_ordinary_proposal_points_to_the_app() {
    let env = env();
    let root = env.copy();
    let item = env.proposed(&root, Taint::Clean);
    let t = FakeTerminal::new();
    t.line("s");
    let ran = env.gate(&root, &t).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.shown.contains(&item), "{}", ran.all());
    assert!(ran.shown.contains(ORDINARY_LINE), "{}", ran.all());
    let env2 = self::env();
    let root2 = env2.copy();
    env2.proposed(&root2, Taint::Tainted);
    let t = FakeTerminal::new();
    t.line("s");
    let ran = env2.gate(&root2, &t).await;
    assert!(!ran.shown.contains(ORDINARY_LINE), "{}", ran.all());
}

/// Story 4.33a (T14): a person's re-proposal (an item with no step run) is
/// shown and dismissed like any Proposal; apply keys write nothing.
#[tokio::test]
async fn a_step_run_less_item_is_shown_and_still_dismiss_only() {
    let env = env();
    let root = env.copy();
    let old = env.proposed(&root, Taint::Clean);
    let item = {
        let store = am_store::Store::open(&env.layout(&root).state_db()).unwrap();
        let id = store
            .writer()
            .repropose(
                am_domain::HumanActor::new("owner", am_domain::REVIEWER_HAT),
                &old,
                HASH,
            )
            .expect("a person re-proposes");
        store
            .reader()
            .unwrap()
            .proposal(&id)
            .unwrap()
            .unwrap()
            .item_id
    };
    assert_eq!(
        env.reader(&root)
            .inbox_item(&item)
            .unwrap()
            .unwrap()
            .step_run_id,
        None
    );
    for typed in ["a", "apply", "approve"] {
        let t = FakeTerminal::new();
        t.line(typed);
        let ran = env.gate(&root, &t).await;
        assert!(ran.shown.contains(&item), "{typed}: {}", ran.all());
        assert!(ran.shown.contains(REPROPOSED), "{typed}: {}", ran.all());
        assert_eq!(
            env.reader(&root).inbox_item(&item).unwrap().unwrap().status,
            "open",
            "{typed}"
        );
    }
    let t = FakeTerminal::new();
    t.line("d");
    let ran = env.gate(&root, &t).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let it = env.reader(&root).inbox_item(&item).unwrap().unwrap();
    assert_eq!(it.decision, Some(Decision::Dismiss), "{}", ran.all());
}
