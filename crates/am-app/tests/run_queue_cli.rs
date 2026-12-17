//! Epic 3 story 8, the queue of manual starts at the CLI (AD-8, AD-16,
//! AD-19, AD-20; owner Q6 and its 2026-12-01 addition; matrix row 13 and
//! acceptance criterion 7): on stream copies of `fixtures/projects/hand-offs`
//! (`gated`: `draft`, the gate `approve`, `publish`, every model on
//! `local-lmstudio`), with am-testkit's `FakeLlm` behind the `fixed`
//! providers and `FakeTerminal`.
//!
//! - `agentic run gated` while run R1 of `gated` waits at its gate creates
//!   run R2 `queued`, prints `run <R2> queued behind run <R1>` and exits 0.
//! - `agentic status` shows R2 as `queued` and the run it waits behind.
//! - When R1 ends (here through `agentic gate`), the same process starts
//!   the oldest queued run, on the config as it is then (its snapshot is
//!   pinned when it starts).
//! - `agentic stop --project <folder>` cancels a queued run (it never
//!   starts); since story 3.11 it also cancels a run waiting on a person
//!   and closes its item "run cancelled"; with nothing to stop it says
//!   nothing is running.
//!
//! What these tests pin, beyond `gate_cli.rs`:
//!
//! ```text
//! RunContext { .., limits: Arc<ExecLimits> }  GateContext { .., limits: Arc<ExecLimits> }
//! am_app::cli::StopContext { places: Places, identity: Arc<dyn ProjectIdentity> }
//! am_app::cli::stop(args: &[String], ctx: StopContext, out, err) -> i32
//!     args: [--project <folder>]; exit 0 when it stopped what there was
//! ```
//!
//! No network, no real model. Written before the queue exists (tester,
//! 2026-12-01).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{GateContext, RunContext, StopContext, gate, status, stop};
use am_app::runtime::Places;
use am_config::ModelRef;
use am_domain::{LlmProvider, RuntimeLayout};
use am_engine::limits::ExecLimits;
use am_store::{Reader, RunRow};
use am_testkit::{FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use first_load::run;

const CLOCK: &str = "2026-12-01T09:00:00Z";

struct Env {
    dir: tempfile::TempDir,
    places: Places,
    /// One registry for every command of the test (one process).
    limits: Arc<ExecLimits>,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env {
        dir,
        places,
        limits: ExecLimits::new(),
    }
}

#[derive(Debug)]
struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl Ran {
    fn all(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }
}

fn texts(turns: &[&str]) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(
        turns.iter().map(|t| ScriptedTurn::text(*t)).collect(),
    ))
}

fn local(llm: Arc<FakeLlm>) -> am_app::cli::Providers {
    Arc::new(move |model: &ModelRef| {
        if model.account == "local-lmstudio" {
            Ok(llm.clone() as Arc<dyn LlmProvider>)
        } else {
            Err(format!("no provider for Account {}", model.account))
        }
    })
}

fn project_args(root: &Path) -> Vec<String> {
    vec!["--project".to_string(), root.to_string_lossy().into_owned()]
}

impl Env {
    fn copy_of(&self, fixture: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(fixture);
        am_testkit::copy_tree(&am_testkit::fixture(&format!("projects/{fixture}")), &root);
        root.canonicalize().unwrap()
    }

    async fn run(&self, root: &Path, workflow: &str, llm: &Arc<FakeLlm>) -> Ran {
        let mut argv = vec![workflow.to_string()];
        argv.extend(project_args(root));
        let ctx = RunContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: am_app::cli::fixed(local(llm.clone())),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: self.limits.clone(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    async fn gate(&self, root: &Path, term: &FakeTerminal, llm: &Arc<FakeLlm>) -> Ran {
        let ctx = GateContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            providers: am_app::cli::fixed(local(llm.clone())),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: self.limits.clone(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = gate(&project_args(root), ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn status(&self, root: &Path) -> Ran {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = status(&project_args(root), &self.places, &mut out, &mut err);
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn stop(&self, root: &Path) -> Ran {
        let ctx = StopContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = stop(&project_args(root), ctx, &mut out, &mut err);
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn reader(&self, root: &Path) -> Reader {
        let id = am_config::read_company(root).unwrap().project_id.unwrap();
        let layout: RuntimeLayout = self.places.base.project(&id);
        Reader::open(&layout.state_db()).unwrap()
    }

    fn run_row(&self, root: &Path, id: &str) -> RunRow {
        self.reader(root).run(id).unwrap().unwrap()
    }
}

/// The `run <id> <status…>` line's words.
fn run_words(ran: &Ran) -> Vec<String> {
    ran.out
        .lines()
        .find(|l| l.starts_with("run "))
        .unwrap_or_else(|| panic!("no run line: {}", ran.all()))
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// R1 of `gated` waits at its gate: its id.
async fn waiting(env: &Env, root: &Path, llm: &Arc<FakeLlm>) -> String {
    let ran = env.run(root, "gated", llm).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let w = run_words(&ran);
    assert_eq!(w[2], "waiting_human", "{}", ran.all());
    w[1].clone()
}

/// A second start queues: `run <R2> queued behind run <R1>`.
async fn queued(env: &Env, root: &Path, llm: &Arc<FakeLlm>, behind: &str) -> String {
    let ran = env.run(root, "gated", llm).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let w = run_words(&ran);
    let line = w.join(" ");
    assert_eq!(
        line,
        format!("run {} queued behind run {behind}", w[1]),
        "{}",
        ran.all()
    );
    w[1].clone()
}

/// Row 13 and AC 7 (Q6): with R1 waiting at its gate, a second `agentic
/// run gated` prints `run <R2> queued behind run <R1>`, exits 0 and calls
/// no model; R2 is `queued` with no snapshot pinned yet; `agentic status`
/// shows R2 as queued and names R1.
#[tokio::test]
async fn a_second_start_queues_and_status_shows_it() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let llm = texts(&["the version to review", "prepared"]);
    let r1 = waiting(&env, &root, &llm).await;

    let r2 = queued(&env, &root, &llm, &r1).await;

    assert_eq!(llm.calls(), 1, "only R1's draft");
    let row = env.run_row(&root, &r2);
    assert_eq!(row.status, "queued");
    assert_eq!(row.config_hash, None);
    let shown = env.status(&root);
    assert_eq!(shown.code, 0, "{}", shown.all());
    let line = shown
        .out
        .lines()
        .find(|l| l.starts_with(&r2))
        .unwrap_or_else(|| panic!("R2's line: {}", shown.out));
    assert!(line.contains("queued"), "{line}");
    assert!(line.contains(&r1), "names the run it waits behind: {line}");
}

/// AC 7 (Q6): when R1's gate is approved and R1 ends, the same `agentic
/// gate` process starts R2, which runs its draft and waits at its own gate.
#[tokio::test]
async fn the_queued_run_starts_when_the_first_ends() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let llm = texts(&["first draft", "first published", "second draft"]);
    let r1 = waiting(&env, &root, &llm).await;
    let r2 = queued(&env, &root, &llm, &r1).await;
    let t = FakeTerminal::new();
    t.line("a");
    t.line("s");

    let ran = env.gate(&root, &t, &llm).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(
        ran.out.lines().any(|l| l == format!("run {r1} succeeded")),
        "{}",
        ran.all()
    );
    assert!(
        ran.out
            .lines()
            .any(|l| l == format!("run {r2} waiting_human")),
        "{}",
        ran.all()
    );
    assert_eq!(llm.calls(), 3, "R1's two steps and R2's draft");
    let row = env.run_row(&root, &r2);
    assert_eq!(row.status, "running");
    assert_eq!(row.config_hash, env.run_row(&root, &r1).config_hash);
}

/// Owner Q6 addition: a queued run re-checks the config when it actually
/// starts. R2 is queued; then the draft step's instruction changes; the
/// owner rejects R1 (which needs no snapshot check), R1 ends, and R2
/// starts pinned to the new snapshot, not R1's.
#[tokio::test]
async fn the_queued_run_pins_the_config_it_starts_on() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let llm = texts(&["first draft", "second draft"]);
    let r1 = waiting(&env, &root, &llm).await;
    let r2 = queued(&env, &root, &llm, &r1).await;
    let path = root.join("workflows/gated.yaml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace(
            "Write the first version.",
            "Write the first version, briefly.",
        ),
    )
    .unwrap();
    let now = am_config::load(&root)
        .unwrap()
        .snapshot
        .unwrap()
        .hash()
        .to_string();
    let t = FakeTerminal::new();
    t.line("j");
    t.line("reject");
    t.line("s");

    let ran = env.gate(&root, &t, &llm).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let first = env.run_row(&root, &r1);
    assert_ne!(first.status, "running", "R1 ended: {first:?}");
    let second = env.run_row(&root, &r2);
    assert_eq!(second.status, "running", "{}", ran.all());
    assert_eq!(second.config_hash.as_deref(), Some(now.as_str()));
    assert_ne!(second.config_hash, first.config_hash);
}

/// Owner Q6 addition, rewritten by story 3.11 (the owner's answer of
/// 2026-12-02: a run waiting at a gate is cancelled and its item closed
/// "run cancelled"): `agentic stop` cancels the queued run R2 (it never
/// starts) and R1, which waits on a person, and closes R1's Review; each is
/// named on stdout. Afterwards `agentic gate` has nothing to decide, R2
/// never starts and no model is called.
#[tokio::test]
async fn stop_cancels_a_queued_run() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let llm = texts(&["first draft", "first published", "never"]);
    let r1 = waiting(&env, &root, &llm).await;
    let r2 = queued(&env, &root, &llm, &r1).await;
    let item = env
        .reader(&root)
        .inbox_items(&r1)
        .unwrap()
        .into_iter()
        .find(|i| i.status == "open")
        .expect("R1's Review")
        .id;

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    for line in [
        format!("run {r1} cancelled"),
        format!("item {item} closed: run cancelled"),
        format!("run {r2} cancelled"),
    ] {
        assert!(
            stopped.out.lines().any(|l| l.trim() == line),
            "{line}: {}",
            stopped.all()
        );
    }
    assert_eq!(env.run_row(&root, &r2).status, "cancelled");
    assert_eq!(env.run_row(&root, &r1).status, "cancelled");
    let closed = env.reader(&root).inbox_item(&item).unwrap().unwrap();
    assert_eq!(closed.closed.as_deref(), Some("run_cancelled"));
    assert_eq!(closed.decision, None);
    let line = env
        .status(&root)
        .out
        .lines()
        .find(|l| l.starts_with(&r2))
        .map(str::to_string)
        .unwrap();
    assert!(line.contains("cancelled"), "{line}");

    let t = FakeTerminal::new();
    t.line("a");
    let ran = env.gate(&root, &t, &llm).await;
    assert!(!ran.out.contains(&r2), "R2 never starts: {}", ran.all());
    assert_eq!(llm.calls(), 1, "only R1's draft was ever sent");
    assert_eq!(env.run_row(&root, &r1).status, "cancelled");
    assert_eq!(env.run_row(&root, &r2).status, "cancelled");
}

/// `agentic stop` with nothing queued, rewritten by story 3.11: the run
/// that waits on a person is cancelled and its item closed (plan decision 2, D11), each
/// named on stdout; a second `agentic stop` then has nothing to stop and
/// says so in D11's words, changing nothing.
#[tokio::test]
async fn stop_with_nothing_queued_says_so() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let llm = texts(&["first draft"]);
    let r1 = waiting(&env, &root, &llm).await;

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped
            .out
            .lines()
            .any(|l| l.trim() == format!("run {r1} cancelled")),
        "{}",
        stopped.all()
    );
    assert!(
        stopped
            .out
            .lines()
            .any(|l| l.starts_with("item ") && l.ends_with(" closed: run cancelled")),
        "{}",
        stopped.all()
    );
    assert_eq!(env.run_row(&root, &r1).status, "cancelled");

    let again = env.stop(&root);

    assert_eq!(again.code, 0, "{}", again.all());
    assert!(
        again.out.contains("nothing is running in")
            && again
                .out
                .contains("no run is running, waiting, queued or interrupted"),
        "says nothing was stopped: {}",
        again.all()
    );
    assert_eq!(env.run_row(&root, &r1).status, "cancelled");
}

// ------------------------------------------------------- review round 2
//
// Story 3.8 review round 2 (the manager's triage, 2026-12-01): R1, R7 and
// R12 at the CLI. Written before the fixes (tester, 2026-12-01).

impl Env {
    /// `agentic gate --project <root>` on `term` with `providers`.
    async fn gate_with(
        &self,
        root: &Path,
        term: &FakeTerminal,
        providers: am_app::cli::Providers,
    ) -> Ran {
        let ctx = GateContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            providers: am_app::cli::fixed(providers),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: self.limits.clone(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = gate(&project_args(root), ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn failure_bodies(&self, root: &Path, run: &str) -> Vec<String> {
        self.reader(root)
            .inbox_items(run)
            .unwrap()
            .into_iter()
            .filter(|i| i.kind == am_domain::InboxKind::Failure)
            .map(|i| i.body.words().to_string())
            .collect()
    }
}

/// Review round 2, R12 then R1 (owner Q6, AD-16, AD-19): R2 is queued
/// behind R1. `company.yaml`, which the app wrote, is then edited outside
/// the app; when R1 ends (rejected through `agentic gate`), R2's start
/// re-checks the config through the real path and is refused: R2 stays
/// `queued` and calls no model. With the file put back, a new `agentic run
/// gated` does not start ahead of R2: R2 (the oldest queued run) starts
/// first, and the new start queues behind it (`run <R3> queued behind run
/// <R2>`).
#[tokio::test]
async fn an_outside_edit_keeps_the_queued_run_queued_and_it_keeps_its_place() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let llm = texts(&["first draft", "second draft", "never"]);
    let r1 = waiting(&env, &root, &llm).await;
    let r2 = queued(&env, &root, &llm, &r1).await;
    let company = root.join("company.yaml");
    let written = std::fs::read_to_string(&company).unwrap();
    assert!(
        written.contains("project_id:"),
        "the app wrote company.yaml"
    );
    std::fs::write(
        &company,
        written.replace("name: Hand-offs", "name: Hand-offs, edited"),
    )
    .unwrap();
    let t = FakeTerminal::new();
    t.line("j");
    t.line("reject");
    t.line("s");

    let ran = env.gate(&root, &t, &llm).await;

    assert_ne!(
        env.run_row(&root, &r1).status,
        "running",
        "R1 ended: {}",
        ran.all()
    );
    assert_eq!(
        env.run_row(&root, &r2).status,
        "queued",
        "an outside edit refuses the start and leaves R2 queued: {}",
        ran.all()
    );
    assert!(
        ran.err.contains("changed on disk outside the app"),
        "{}",
        ran.all()
    );
    assert_eq!(llm.calls(), 1, "only R1's draft");

    std::fs::write(&company, &written).unwrap();
    let again = env.run(&root, "gated", &llm).await;

    assert_eq!(again.code, 0, "{}", again.all());
    assert_eq!(
        env.run_row(&root, &r2).status,
        "running",
        "the oldest queued run starts first: {}",
        again.all()
    );
    let w = run_words(&again);
    assert_ne!(w[1], r2, "{}", again.all());
    assert_eq!(
        w.join(" "),
        format!("run {} queued behind run {r2}", w[1]),
        "the new start queues behind R2: {}",
        again.all()
    );
    assert_eq!(env.run_row(&root, &w[1]).status, "queued");
}

/// Review round 2, R12 (owner Q6: a queued run re-checks its caps when it
/// starts, through `next_queued` and `plan_of`): R2 is queued; then the
/// workflow's draft step gets `limits: { wall_clock: 30s }`; when R1 ends,
/// R2 starts on that config, and its draft (a model that never answers)
/// fails at the new wall-clock cap of 30 s, not the 600 s it had when it
/// was queued.
#[tokio::test(start_paused = true)]
async fn a_cap_changed_while_queued_applies_when_the_run_starts() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("first draft"),
        ScriptedTurn::hang(),
    ]));
    let r1 = waiting(&env, &root, &llm).await;
    let r2 = queued(&env, &root, &llm, &r1).await;
    let path = root.join("workflows/gated.yaml");
    let text = std::fs::read_to_string(&path).unwrap();
    let capped = text.replace(
        "    instruction: Write the first version.\n",
        "    instruction: Write the first version.\n    limits: { wall_clock: 30s }\n",
    );
    assert_ne!(capped, text);
    std::fs::write(&path, capped).unwrap();
    let t = FakeTerminal::new();
    t.line("j");
    t.line("reject");
    t.line("s");

    let ran = env.gate(&root, &t, &llm).await;

    let second = env.run_row(&root, &r2);
    assert_eq!(second.status, "failed", "{}", ran.all());
    let bodies = env.failure_bodies(&root, &r2);
    assert_eq!(bodies.len(), 1, "{bodies:#?}\n{}", ran.all());
    assert!(
        bodies[0].contains("wall_clock") && bodies[0].contains("30s"),
        "the new cap applies: {}",
        bodies[0]
    );
}

/// A model that answers with text until call `at`, where the owner presses
/// Ctrl-C on the terminal and the call waits until it is cancelled.
struct CtrlCOnCall {
    term: FakeTerminal,
    at: usize,
    calls: std::sync::atomic::AtomicUsize,
}

impl LlmProvider for CtrlCOnCall {
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        false
    }
    fn account_id(&self) -> String {
        "local-lmstudio".into()
    }
    fn capabilities(&self, _model: &str) -> am_domain::ModelCapabilities {
        am_domain::ModelCapabilities::default()
    }
    fn check_file_parts(
        &self,
        _request: &am_domain::ChatRequest,
    ) -> Result<(), am_domain::ProviderError> {
        Ok(())
    }
    fn stream(
        &self,
        _request: am_domain::ChatRequest,
        cancel: Arc<dyn am_domain::CancelSignal>,
        _sink: Arc<dyn am_domain::EventSink>,
    ) -> am_domain::BoxFuture<Result<am_domain::ChatOutcome, am_domain::ProviderError>> {
        let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let interrupt = n >= self.at;
        if interrupt {
            self.term.interrupt();
        }
        Box::pin(async move {
            if interrupt {
                cancel.cancelled().await;
                return Ok(am_domain::ChatOutcome {
                    text: String::new(),
                    tool_calls: vec![],
                    usage: None,
                    stop: am_domain::StopReason::Cancelled,
                    reasoning_chars: 0,
                });
            }
            Ok(am_domain::ChatOutcome {
                text: "prepared".into(),
                tool_calls: vec![],
                usage: None,
                stop: am_domain::StopReason::EndTurn,
                reasoning_chars: 0,
            })
        })
    }
}

/// Review round 2, R7 (AD-20): a queued run that `agentic gate` starts
/// after the run it waited behind ends (`queued_after`) is cancelled by a
/// Ctrl-C on the terminal, as the run of the decision is (`go_on`). R1's
/// gate is approved and R1 ends; R2 starts and its draft is in flight when
/// the owner presses Ctrl-C: R2 stops, left interrupted (owner answer of
/// 2026-12-02), and the command exits 1. (Without it
/// the draft waits for ever; the test gives up after 30 s.)
#[tokio::test(start_paused = true)]
async fn an_interrupt_cancels_a_queued_run_the_gate_started() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let llm = texts(&["first draft"]);
    let r1 = waiting(&env, &root, &llm).await;
    let r2 = queued(&env, &root, &llm, &r1).await;
    let t = FakeTerminal::new();
    t.line("a");
    // Call 1 in the gate is R1's publish; call 2 is R2's draft.
    let model = Arc::new(CtrlCOnCall {
        term: t.clone(),
        at: 2,
        calls: std::sync::atomic::AtomicUsize::new(0),
    });
    let provider: Arc<dyn LlmProvider> = model.clone();
    let providers: am_app::cli::Providers = Arc::new(move |m: &ModelRef| {
        if m.account == "local-lmstudio" {
            Ok(provider.clone())
        } else {
            Err(format!("no provider for {}", m.account))
        }
    });

    let ran = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        env.gate_with(&root, &t, providers),
    )
    .await
    .expect("the interrupt stops the queued run; without it its call never ends");

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert_eq!(env.run_row(&root, &r1).status, "succeeded");
    assert_eq!(model.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    // Story 3.11, owner answer 2026-12-02: a Ctrl-C is not `agentic
    // stop`'s marked stop, so R2 is left interrupted and resumable (as 3.9
    // leaves a killed run), never `failed` and never made final; the
    // command says how to go on with it.
    let r2_row = env.run_row(&root, &r2);
    assert_eq!(r2_row.status, "running", "R2 interrupted: {}", ran.all());
    assert!(r2_row.finished_at.is_none());
    assert!(
        ran.all().contains(&format!(
            "run {r2} is kept as it was: `agentic resume` goes on with it, or `agentic stop` cancels it"
        )),
        "{}",
        ran.all()
    );
}
