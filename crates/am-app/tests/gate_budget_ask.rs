//! Epic 4 story 3 (AD-8, AD-9, AD-15, AD-28; plan matrix row "Leave
//! stopped (CLI)"): `agentic gate` decides a Budget ask, in process through
//! `am_app::cli::gate` with am-testkit's `FakeTerminal`, on stream copies of
//! `fixtures/projects/hand-offs`. The ask is made by the engine's own
//! store commands (a run of `gated` whose step `draft`, on seat `first`,
//! stopped at a cap).
//!
//! - The ask is shown with its body and where to raise the cap: "Raise it
//!   once in the app, or raise the cap in <file> (`<key>`)": a seat's
//!   breach names its seat file and `budget.per_run|per_week|per_month`; a
//!   run or workflow breach names the workflow's file and
//!   `caps.per_run|scheduled_per_run|per_week|per_month`; the company week
//!   names `company.yaml` and `budget.per_week`; a step or call breach says
//!   there is no config key yet.
//! - The prompt offers Leave stopped (`l`) and skip only: Raise once is the
//!   app's (no CLI path). `l` resolves the item `leave_stopped` as a
//!   person, the step still `waiting_human`; exit 0.
//! - Piped stdin is refused before anything is read (as for every item).
//!
//! No network, no real model. Written before the API exists (tester,
//! 2026-12-12).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_app::cli::{GateContext, gate};
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_config::ModelRef;
use am_domain::{Actor, Decision, InboxKind, LlmProvider, RuntimeLayout, Taint};
use am_store::{
    BreachKind, CapBreach, CapScope, CapUnit, NewInboxItem, Reader, WriteCommand, new_id,
};
use am_testkit::{FakeProjectIdentity, FakeTerminal};

type Providers = Arc<dyn Fn(&ModelRef) -> Result<Arc<dyn LlmProvider>, String> + Send + Sync>;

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

    /// A run of `gated` whose `draft` (seat `first`) stopped at a breach of
    /// `scope` with one Budget ask: the run and the ask's ids.
    fn budget_ask(&self, root: &Path, scope: CapScope) -> (String, String) {
        self.budget_ask_as(root, scope, CapUnit::Money)
    }

    /// Story 4.31: the same, for a breach of `unit` (a count cap's key and
    /// period are the run).
    fn budget_ask_as(&self, root: &Path, scope: CapScope, unit: CapUnit) -> (String, String) {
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
        let (key, period) = match scope {
            _ if unit == CapUnit::Count => (run.clone(), run.clone()),
            CapScope::SeatWeek => ("first".to_string(), "2026-11-23".to_string()),
            CapScope::CompanyWeek => (String::new(), "2026-11-23".to_string()),
            CapScope::Run | CapScope::Step => (run.clone(), run.clone()),
            CapScope::WorkflowMonth => ("gated".to_string(), "2026-11".to_string()),
            _ => ("gated".to_string(), "2026-11-23".to_string()),
        };
        let item = new_id();
        w.exec(
            engine(),
            WriteCommand::PauseForBudget {
                step_run_id: draft,
                breach: CapBreach {
                    scope,
                    scope_key: key,
                    period,
                    spend_micro: 0,
                    reservation_micro: 100_000,
                    cap_micro: 50_000,
                    currency: "EUR".into(),
                    kind: BreachKind::Over,
                    workflows: vec!["gated".into()],
                    unit,
                },
                item: NewInboxItem {
                    id: item.clone(),
                    kind: InboxKind::BudgetAsk,
                    payload: None,
                    taint: Taint::Clean,
                    title: "Step draft stopped at its budget".into(),
                    body: "Step `draft` stopped at its budget. Nothing was called.".into(),
                    max_returns: None,
                },
                start: None,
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

    fn item(&self, root: &Path, id: &str) -> am_store::InboxItemRow {
        self.reader(root).inbox_item(id).unwrap().unwrap()
    }

    fn draft_status(&self, root: &Path, run: &str) -> String {
        self.reader(root).steps(run).unwrap()[0].status.clone()
    }
}

/// `l` records Leave stopped as a person: the item resolved
/// `leave_stopped`, the step still waiting, `inbox.resolved` audited as a
/// person; the ask was shown with its body and where to raise the cap.
#[tokio::test]
async fn leave_stopped_is_recorded_from_the_gate() {
    let env = env();
    let root = env.copy();
    let (run, item) = env.budget_ask(&root, CapScope::SeatWeek);
    let t = FakeTerminal::new();
    t.line("l");

    let ran = env.gate(&root, &t).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    for needle in [
        item.as_str(),
        "Nothing was called",
        "Raise it once in the app",
        "seats/first.md",
        "budget.per_week",
    ] {
        assert!(
            ran.shown.contains(needle),
            "shows {needle:?}: {}",
            ran.all()
        );
    }
    let it = env.item(&root, &item);
    assert_eq!(it.status, "resolved", "{it:?}");
    assert_eq!(it.decision, Some(Decision::LeaveStopped));
    assert!(
        it.resolved_by
            .as_deref()
            .is_some_and(|a| a.contains("\"kind\":\"human\"")),
        "{it:?}"
    );
    assert_eq!(env.draft_status(&root, &run), "waiting_human");
    assert!(
        env.reader(&root).budget_raises().unwrap().is_empty(),
        "the gate never raises a cap"
    );
}

/// Where to raise, by scope: the workflow's file for a run or workflow
/// cap, `company.yaml` for the company week, no key for a step cap.
#[tokio::test]
async fn the_gate_says_where_to_raise_each_scope() {
    // Owner answer Q3 (2026-12-12): and how far a raise reaches, with the
    // period's last day (`am_store::raise_once_reach`).
    let cases: [(CapScope, &[&str]); 4] = [
        (
            CapScope::Run,
            &["workflows/gated.yaml", "caps.per_run", "this run only"],
        ),
        (
            CapScope::WorkflowMonth,
            &[
                "workflows/gated.yaml",
                "caps.per_month",
                "all runs of the workflow `gated`",
                "until the end of 2026-11-30",
            ],
        ),
        (
            CapScope::CompanyWeek,
            &[
                "company.yaml",
                "budget.per_week",
                "all runs in the company",
                "until the end of 2026-11-29",
            ],
        ),
        (CapScope::Step, &["no config key yet", "this run only"]),
    ];
    for (scope, needles) in cases {
        let env = env();
        let root = env.copy();
        let (_run, item) = env.budget_ask(&root, scope);
        let t = FakeTerminal::new();
        t.line("s");
        let ran = env.gate(&root, &t).await;
        assert_eq!(ran.code, 0, "{scope:?}: {}", ran.all());
        assert!(
            ran.shown.contains("Raise it once in the app"),
            "{scope:?}: {}",
            ran.all()
        );
        for needle in needles {
            assert!(
                ran.shown.contains(needle),
                "{scope:?} names {needle:?}: {}",
                ran.all()
            );
        }
        assert_eq!(env.item(&root, &item).status, "open", "skip writes nothing");
    }
}

/// The prompt offers Leave stopped and skip only: Review's keys and any
/// raise word write nothing; the item stays open.
#[tokio::test]
async fn the_gate_offers_no_raise_and_no_review_choice() {
    let env = env();
    let root = env.copy();
    let (run, item) = env.budget_ask(&root, CapScope::SeatWeek);
    for typed in ["a", "r", "raise", "raise_once", "j"] {
        let t = FakeTerminal::new();
        t.line(typed);
        let ran = env.gate(&root, &t).await;
        assert!(
            !ran.shown.contains("Type a to approve"),
            "{typed}: {}",
            ran.all()
        );
        let it = env.item(&root, &item);
        assert_eq!(it.status, "open", "{typed}: {}", ran.all());
        assert_eq!(env.draft_status(&root, &run), "waiting_human");
    }
    assert!(env.reader(&root).budget_raises().unwrap().is_empty());
}

/// Piped stdin: refused naming the terminal; nothing read or written.
#[tokio::test]
async fn piped_stdin_decides_nothing() {
    let env = env();
    let root = env.copy();
    let (_run, item) = env.budget_ask(&root, CapScope::SeatWeek);
    let t = FakeTerminal::piped();
    t.line("l");
    let ran = env.gate(&root, &t).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("terminal"), "{}", ran.all());
    assert_eq!(t.reads(), 0);
    assert_eq!(env.item(&root, &item).status, "open");
}

/// Story 4.31: a count cap names its key in the workflow's file and says it
/// is not raised once.
#[tokio::test]
async fn the_gate_names_the_count_caps_keys_and_offers_no_raise_once() {
    for (scope, key) in [
        (CapScope::Call, "caps.max_calls_per_run"),
        (CapScope::Step, "caps.max_steps_per_run"),
    ] {
        let env = env();
        let root = env.copy();
        let (_run, _item) = env.budget_ask_as(&root, scope, CapUnit::Count);
        let t = FakeTerminal::new();
        t.line("s");
        let ran = env.gate(&root, &t).await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        for needle in ["workflows/gated.yaml", key, "cannot be raised once"] {
            assert!(
                ran.shown.contains(needle),
                "{scope:?} shows {needle:?}: {}",
                ran.all()
            );
        }
        assert!(
            !ran.shown.contains("Raise it once in the app"),
            "{}",
            ran.all()
        );
    }
}
