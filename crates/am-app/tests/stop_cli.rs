//! Epic 3 story 11 at the CLI (AD-8, AD-9, AD-10, AD-19, AD-20, AD-24,
//! AD-25, AD-28; the owner's answers of 2026-12-02: Q1 a graceful SIGTERM
//! only, never a force-kill, a dead holder's run cancelled directly; Q2
//! release only on the journal's proof; a run waiting at a gate cancelled
//! and its item closed "run cancelled"): `agentic stop [--project <folder>]`.
//!
//! On stream copies of `fixtures/projects/resume` (`relay`: `draft` writes
//! one row with `table_write`, then answers; `check` is one turn),
//! `fixtures/projects/hand-offs` (`gated`: `draft`, the gate `approve`,
//! `publish`) and a written overflow project (3.10's, as `gate_cli.rs`'s
//! `overflow` module writes it, on the recorded LM Studio and Ollama
//! fixtures), every model behind am-testkit's `FakeLlm` and the `fixed`
//! providers. A process that holds the project is a child re-executed from
//! this test binary ([`child_entry`]), which runs the same
//! `am_app::cli::run`, `resume` or `gate` the binary runs, or just holds the
//! project (opened as `agentic run` opens it) and counts the SIGTERMs it
//! gets; a dead holder is one SIGKILLed while its call streams.
//!
//! What these tests pin (tester, 2026-12-02; the plan's D9 to D14 and its
//! Code Map, "Names the red-run tests compile against"):
//!
//! ```text
//! am_app::cli::stop(args: &[String], ctx: StopContext, out, err) -> i32   // unchanged in shape
//! am_app::cli::{run, resume, gate}                                         // unchanged in shape;
//!     run and resume install the stop watcher (SIGINT, SIGTERM, SIGHUP, SIGQUIT)
//! agentic stop:
//!     a live holder on this Mac (lock held, record read twice the same, pid
//!     alive, no `serving/<pid>` record) with a run running, waiting or
//!     queued: one SIGTERM, never SIGKILL; waits (10 s in all) for the
//!     holder's runs to finish and its lock to be released, then the direct
//!     path; a holder that has not ended: named, "it was asked to stop; it
//!     has not ended; nothing more was done", exit 1
//!     direct path (no live holder): `StopRun` for each interrupted and
//!     waiting run, `CancelQueuedRun` for each queued one; prints
//!     `run <id> cancelled` and `item <id> closed: run cancelled`; exit 0
//!     nothing at all: "agentic: nothing is running in <project>: no run is
//!     running, waiting, queued or interrupted", exit 0
//!     `agentic serve` holding: never signalled; story 4.1: asked through
//!     the stop request alone to stop the runs it drives and (story 4.4)
//!     start nothing on its own until `agentic stop --release`; exit 1 only
//!     while it has not taken the request (a
//!     run still unfinished once it took it is named "not yet ended", exit 0)
//!     another Mac, or a record that cannot be read: no signal, worded, exit 1
//!     `agentic stop extra`: a usage line, exit 2
//! a stopped `agentic run` / `resume`: `run <id> cancelled` and "stopped at
//!     a safe point (<by>); its rows, journal and Inbox items are kept;
//!     nothing is resumed", exit 1; <by> is `agentic stop` (SIGTERM) or
//!     `interrupt` (SIGINT, SIGHUP, SIGQUIT)
//! agentic gate <closed item>: "item <id> was closed: its run was cancelled
//!     by `agentic stop`; it cannot be decided", exit 1; never listed as open
//! CallRow.sent: Option<String>          // "no" | "yes" | None (pre-0019)
//! InboxItemRow.closed: Option<String>   // "run_cancelled"
//! InboxItemRow.closed_at / closed_by: Option<String>
//! am_testkit::crash::CrashChild::pid(&self) -> u32
//! CrashChild::wait_exit(&mut self, within: Duration) -> Option<ExitStatus>
//! CrashChild::is_alive(&mut self) -> bool
//! ```
//!
//! No network, no real model. Written before the stop exists (tester,
//! 2026-12-02).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{GateContext, RunContext, StopContext, gate, stop};
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_config::ModelRef;
use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, ChatRequest, Decision, EgressClient, EventSink,
    HumanActor, InboxKind, LlmProvider, ModelCapabilities, ProviderError, QuestionChoice,
    REVIEWER_HAT, RuntimeLayout, SecretString, StopReason, Terminal, TerminalError,
};
use am_engine::limits::ExecLimits;
use am_store::{InboxItemRow, Reader, RunRow};
use am_testkit::crash::CrashChild;
use am_testkit::{FakeEgress, FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use first_load::run;

const CLOCK: &str = "2026-12-02T09:00:00Z";
const HOME: &str = "AM_APP_STOP_CHILD_HOME";
const ROOT: &str = "AM_APP_STOP_CHILD_ROOT";
const MARKER: &str = "AM_APP_STOP_CHILD_MARKER";
const MODE: &str = "AM_APP_STOP_CHILD_MODE";
const WITHIN: Duration = Duration::from_secs(60);
const INSERT: &str = r#"{"table":"entries","data":{"ref":"r-1","title":"one"}}"#;
const DRAFT_1: &str = "the version to review";
/// D11's words when there is nothing to stop.
const NOTHING: &str = "nothing is running in";
const NOTHING_TAIL: &str = "no run is running, waiting, queued or interrupted";
/// D10's words for a holder that has not ended.
const NOT_ENDED: &str = "it was asked to stop; it has not ended; nothing more was done";
/// D13's words for a closed item.
const CLOSED_WORDS: &str =
    "was closed: its run was cancelled by `agentic stop`; it cannot be decided";
/// D14's words for a stopped `agentic run` or `resume`.
const STOPPED_AT: &str = "stopped at a safe point";
#[cfg(target_os = "macos")]
const STILL_STOPPING: &str = "agentic: Stopping safely, please wait…\n";
const KEPT: &str = "its rows, journal and Inbox items are kept; nothing is resumed";

// ------------------------------------------------------------ the rig

struct Env {
    dir: tempfile::TempDir,
    home: PathBuf,
    places: Places,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = places_of(&home);
    Env { dir, home, places }
}

fn places_of(home: &Path) -> Places {
    Places::under(&home.join("Library/Application Support"), home)
}

#[derive(Debug, Clone)]
struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl Ran {
    fn all(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }

    fn says(&self, line: &str) -> bool {
        self.out.lines().any(|l| l.trim() == line)
    }
}

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

fn scripted(turns: Vec<ScriptedTurn>) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(turns))
}

fn texts(turns: &[&str]) -> Arc<FakeLlm> {
    scripted(turns.iter().map(|t| ScriptedTurn::text(*t)).collect())
}

type Providers = am_app::cli::Providers;

fn local(llm: Arc<FakeLlm>) -> Providers {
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

fn context(places: &Places, llm: &Arc<FakeLlm>) -> RunContext {
    RunContext {
        places: places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(local(llm.clone())),
        clock: am_testkit::FakeClock::at(CLOCK),
        limits: ExecLimits::new(),
        raw_stream: None,
    }
}

fn gate_context(places: &Places, term: Box<dyn Terminal>, providers: Providers) -> GateContext {
    GateContext {
        places: places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: term,
        providers: am_app::cli::fixed(providers),
        clock: am_testkit::FakeClock::at(CLOCK),
        limits: ExecLimits::new(),
        raw_stream: None,
    }
}

fn ran_of(code: i32, out: Vec<u8>, err: Vec<u8>) -> Ran {
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

/// Sends `signal` (`TERM`, `INT`) to `pid` with `/bin/kill`.
fn send(signal: &str, pid: u32) {
    let ok = std::process::Command::new("/bin/kill")
        .arg(format!("-{signal}"))
        .arg(pid.to_string())
        .status()
        .unwrap()
        .success();
    assert!(ok, "kill -{signal} {pid}");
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
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv, context(&self.places, llm), &mut out, &mut err).await;
        ran_of(code, out, err)
    }

    async fn resume(&self, root: &Path, llm: &Arc<FakeLlm>) -> Ran {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::cli::resume(
            &project_args(root),
            context(&self.places, llm),
            &mut out,
            &mut err,
        )
        .await;
        ran_of(code, out, err)
    }

    /// `agentic gate [args] --project <root>` on `term`.
    async fn gate(&self, root: &Path, args: &[&str], term: &FakeTerminal, p: Providers) -> Ran {
        let mut argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        argv.extend(project_args(root));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = gate(
            &argv,
            gate_context(&self.places, Box::new(term.clone()), p),
            &mut out,
            &mut err,
        )
        .await;
        ran_of(code, out, err)
    }

    fn stop_argv(&self, argv: &[String]) -> Ran {
        let ctx = StopContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = stop(argv, ctx, &mut out, &mut err);
        ran_of(code, out, err)
    }

    fn stop(&self, root: &Path) -> Ran {
        self.stop_argv(&project_args(root))
    }

    fn layout(&self, root: &Path) -> RuntimeLayout {
        let id = am_config::read_company(root).unwrap().project_id.unwrap();
        self.places.base.project(&id)
    }

    fn reader(&self, root: &Path) -> Reader {
        Reader::open(&self.layout(root).state_db()).unwrap()
    }

    fn run_row(&self, root: &Path, id: &str) -> RunRow {
        self.reader(root).run(id).unwrap().unwrap()
    }

    fn item(&self, root: &Path, id: &str) -> InboxItemRow {
        self.reader(root).inbox_item(id).unwrap().unwrap()
    }

    /// The one unfinished, not queued run.
    fn unfinished(&self, root: &Path) -> String {
        let runs: Vec<RunRow> = self
            .reader(root)
            .unfinished_runs()
            .unwrap()
            .into_iter()
            .filter(|r| r.status != "queued")
            .collect();
        assert_eq!(runs.len(), 1, "{runs:#?}");
        runs[0].id.clone()
    }

    fn audit(&self, root: &Path, action: &str) -> Vec<String> {
        let mut out = Vec::new();
        self.reader(root).export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .filter(|l| l.contains(&format!("\"action\":\"{action}\"")))
            .map(str::to_string)
            .collect()
    }

    /// Opens the project in process, as `agentic run` opens it.
    fn open(&self, root: &Path) -> am_app::runtime::Opened {
        let req = OpenRequest {
            root: root.to_path_buf(),
            confirm_move: false,
            take_over: false,
        };
        open_project(
            &self.places,
            &FakeProjectIdentity::new("Test Mac"),
            &req,
            &mut NoPrompt,
        )
        .unwrap()
    }

    /// A child of this test binary in `mode` on `root` (see
    /// [`child_entry`]); its marker is written at its hold point.
    fn child(&self, root: &Path, mode: &str) -> Holder {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let marker = self.dir.path().join(format!("hold-{n}"));
        let child = CrashChild::spawn(
            "child_entry",
            &[
                (HOME, self.home.to_string_lossy().into_owned()),
                (ROOT, root.to_string_lossy().into_owned()),
                (MARKER, marker.to_string_lossy().into_owned()),
                (MODE, mode.to_string()),
            ],
        );
        let mut holder = Holder { child, marker };
        holder.wait_marker();
        holder
    }

    /// `agentic run <workflow>` in a child, SIGKILLed while its call `n`
    /// streams: a dead holder with its stale lock record.
    fn killed_mid_stream(&self, root: &Path, workflow: &str, n: usize) -> String {
        let mut holder = self.child(root, &format!("run:{workflow}:{n}"));
        holder.child.kill_when(&holder.marker, WITHIN);
        self.unfinished(root)
    }
}

/// A child process that holds the project.
struct Holder {
    child: CrashChild,
    marker: PathBuf,
}

impl Holder {
    fn wait_marker(&mut self) {
        let started = Instant::now();
        while !self.marker.exists() {
            assert!(
                self.child.is_alive() || self.marker.exists(),
                "the child ended before its hold point"
            );
            assert!(started.elapsed() < WITHIN, "the child never held");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn pid(&self) -> u32 {
        self.child.pid()
    }

    /// The SIGTERMs a holding child counted (0 when none came).
    fn sigterms(&self) -> usize {
        std::fs::read_to_string(self.marker.with_extension("sigterm"))
            .ok()
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0)
    }

    /// What the command in the child printed, once it ended.
    fn done(&mut self, within: Duration) -> Ran {
        let status = self.child.wait_exit(within);
        assert!(status.is_some(), "the child ended within {within:?}");
        let text = std::fs::read_to_string(self.marker.with_extension("done"))
            .expect("the child wrote what its command printed");
        let (code, rest) = text.split_once('\n').unwrap();
        let (out, err) = rest.split_once("\n--err--\n").unwrap();
        Ran {
            code: code.parse().unwrap(),
            out: out.to_string(),
            err: err.to_string(),
        }
    }

    /// Kills a child that is still holding (the end of a test).
    fn kill(mut self) {
        self.child.kill_when(&self.marker, WITHIN);
    }
}

/// A terminal of the child's `agentic gate` that waits at its prompt until
/// a SIGTERM comes, then answers as the real terminal does (an interrupt):
/// the D9 promise that `agentic gate` ends gracefully on SIGTERM.
struct WaitingTerminal {
    marker: PathBuf,
    term: Arc<AtomicBool>,
    rx: Mutex<std::sync::mpsc::Receiver<()>>,
}

impl Terminal for WaitingTerminal {
    fn interactive(&self) -> bool {
        true
    }
    fn show(&mut self, _text: &str) {}
    fn read_line(&mut self, _timeout: Option<Duration>) -> Result<String, TerminalError> {
        if !self.term.load(Ordering::SeqCst) {
            let _ = std::fs::write(&self.marker, b"prompt");
            let _ = self.rx.lock().unwrap().recv();
        }
        Err(TerminalError::Interrupted)
    }
    fn discard_typed_ahead(&mut self) {}
    fn read_secret(&mut self) -> Result<SecretString, TerminalError> {
        Err(TerminalError::Interrupted)
    }
    fn interrupted(&mut self) -> bool {
        self.term.load(Ordering::SeqCst)
    }
}

/// A provider whose cancelled call does not return until `<marker>.release`
/// exists, so its run stays stopping (`<marker>.cancelled` says the cancel
/// reached it). The wait blocks the run's thread, past the engine's grace.
struct HeldStop {
    inner: Arc<FakeLlm>,
    marker: PathBuf,
}

impl LlmProvider for HeldStop {
    fn reports_off_this_mac(&self, model: &str) -> bool {
        self.inner.reports_off_this_mac(model)
    }
    fn account_id(&self) -> String {
        self.inner.account_id()
    }
    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.inner.capabilities(model)
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        self.inner.check_file_parts(request)
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let call = self.inner.stream(request, cancel.clone(), sink);
        let marker = self.marker.clone();
        Box::pin(async move {
            // The call under this one watches the same cancel, which lands
            // from the stop watcher's thread: it can end on it before this
            // double has seen it, so its end is held too (DR-344).
            let ended = tokio::select! {
                biased;
                () = cancel.cancelled() => None,
                outcome = call => Some(outcome),
            };
            if let Some(outcome) = ended
                && !cancel.is_cancelled()
            {
                return outcome;
            }
            let _ = std::fs::write(marker.with_extension("cancelled"), b"cancelled");
            let started = Instant::now();
            while !marker.with_extension("release").exists() && started.elapsed() < WITHIN {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(ChatOutcome {
                text: String::new(),
                tool_calls: vec![],
                usage: None,
                stop: StopReason::Cancelled,
                reasoning_chars: 0,
            })
        })
    }
}

/// A cancel that lands from another thread just after [`HeldStop`] looked
/// for it and before the call under it did: not yet cancelled for the first
/// future asked for, cancelled for every later one.
#[derive(Default)]
struct LandsMidPoll {
    asked: AtomicUsize,
}

impl CancelSignal for LandsMidPoll {
    fn is_cancelled(&self) -> bool {
        self.asked.load(Ordering::SeqCst) > 1
    }
    fn cancelled(&self) -> BoxFuture<()> {
        if self.asked.fetch_add(1, Ordering::SeqCst) == 0 {
            Box::pin(std::future::pending())
        } else {
            Box::pin(std::future::ready(()))
        }
    }
}

/// The double itself (DR-344): the stop watcher cancels from its own thread,
/// so the call under [`HeldStop`] can be the first to see it. The call is
/// still held, and still says the cancel reached it.
#[tokio::test]
async fn the_held_call_is_held_when_the_cancel_lands_during_its_poll() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    std::fs::write(marker.with_extension("release"), b"go").unwrap();
    let held = HeldStop {
        inner: scripted(vec![
            ScriptedTurn::text("never finished").hang_after(1, &marker),
        ]),
        marker: marker.clone(),
    };
    let request = ChatRequest {
        model: "model".into(),
        system: vec![],
        messages: vec![],
        tools: vec![],
        max_output_tokens: 1,
        context_window: am_domain::CheckedWindow::no_window_checked(),
    };

    let outcome = held
        .stream(
            request,
            Arc::new(LandsMidPoll::default()),
            Arc::new(am_testkit::CollectEvents::default()),
        )
        .await
        .unwrap();

    assert_eq!(outcome.stop, StopReason::Cancelled);
    assert!(
        marker.with_extension("cancelled").exists(),
        "the call ended on the cancel without being held"
    );
}

/// Runs only inside the re-executed child; a no-op in a normal test run.
///
/// - `run:<workflow>:<n>`: `agentic run <workflow>` whose call n hangs after
///   one delta (the marker); `draft` asks for `table_write` on call 1 of
///   `relay`.
/// - `resume:<n>`: `agentic resume` whose call n so hangs.
/// - `run-held-stop`: `agentic run relay` whose first call hangs and, once
///   cancelled, waits to be released ([`HeldStop`]).
/// - `gate`: `agentic gate` waiting at its first prompt (the marker) until a
///   SIGTERM comes.
/// - `hold` / `hold-serve`: the project opened and held, every SIGTERM
///   counted (`<marker>.sigterm`) and ignored; `hold-serve` also records
///   `serving/<pid>` as `agentic serve` does.
/// - Review round 1 (R2, R3, R4): `hold` writes no mark (not stoppable);
///   `hold-run` marks its lock record `run`, stoppable; `hold-run-nameless`
///   does so with an empty Mac name; `hold-serve` and `hold-serve-record`
///   mark it `serve` (the latter with no `serving/<pid>` record).
/// - `gate-go` (R12): `agentic gate` approves the waiting item, and the run
///   it continues hangs in its call (the marker).
///
/// A command's exit code and output go to `<marker>.done`.
#[test]
fn child_entry() {
    let Ok(home) = std::env::var(HOME) else {
        return;
    };
    let root = PathBuf::from(std::env::var(ROOT).unwrap());
    let marker = PathBuf::from(std::env::var(MARKER).unwrap());
    let mode = std::env::var(MODE).unwrap();
    let places = places_of(Path::new(&home));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let done = |code: i32, out: Vec<u8>, err: Vec<u8>| {
        let text = format!(
            "{code}\n{}\n--err--\n{}",
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&err)
        );
        std::fs::write(marker.with_extension("done"), text).unwrap();
    };
    let mut parts = mode.split(':');
    match parts.next().unwrap() {
        what @ ("run" | "resume") => {
            let (workflow, n) = if what == "run" {
                (parts.next().unwrap().to_string(), parts.next().unwrap())
            } else {
                (String::new(), parts.next().unwrap())
            };
            let n: usize = n.parse().unwrap();
            let mut turns: Vec<ScriptedTurn> = Vec::new();
            for i in 1..n {
                turns.push(if workflow == "relay" && i == 1 {
                    ScriptedTurn::text("recording").tool_call("table_write", INSERT)
                } else {
                    ScriptedTurn::text(format!("answer {i}"))
                });
            }
            turns.push(ScriptedTurn::text("never finished").hang_after(1, &marker));
            let llm = scripted(turns);
            let (code, out, err) = rt.block_on(async {
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let code = if what == "run" {
                    let mut argv = vec![workflow.clone()];
                    argv.extend(project_args(&root));
                    run(&argv, context(&places, &llm), &mut out, &mut err).await
                } else {
                    am_app::cli::resume(
                        &project_args(&root),
                        context(&places, &llm),
                        &mut out,
                        &mut err,
                    )
                    .await
                };
                (code, out, err)
            });
            done(code, out, err);
        }
        "run-held-stop" => {
            let llm = scripted(vec![
                ScriptedTurn::text("never finished").hang_after(1, &marker),
            ]);
            let held: Arc<dyn LlmProvider> = Arc::new(HeldStop {
                inner: llm.clone(),
                marker: marker.clone(),
            });
            let providers: Providers = Arc::new(move |_: &ModelRef| Ok(held.clone()));
            let ctx = RunContext {
                providers: am_app::cli::fixed(providers),
                ..context(&places, &llm)
            };
            let (code, out, err) = rt.block_on(async {
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let mut argv = vec!["relay".to_string()];
                argv.extend(project_args(&root));
                let code = run(&argv, ctx, &mut out, &mut err).await;
                (code, out, err)
            });
            done(code, out, err);
        }
        "gate" => {
            let (code, out, err) = rt.block_on(async {
                let term = Arc::new(AtomicBool::new(false));
                let (tx, rx) = std::sync::mpsc::channel();
                let mut sig =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                        .unwrap();
                let seen = term.clone();
                tokio::spawn(async move {
                    while sig.recv().await.is_some() {
                        seen.store(true, Ordering::SeqCst);
                        let _ = tx.send(());
                    }
                });
                let t = WaitingTerminal {
                    marker: marker.clone(),
                    term,
                    rx: Mutex::new(rx),
                };
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let code = gate(
                    &project_args(&root),
                    gate_context(&places, Box::new(t), local(texts(&["never"]))),
                    &mut out,
                    &mut err,
                )
                .await;
                (code, out, err)
            });
            done(code, out, err);
        }
        "gate-go" => {
            // Review R12: `agentic gate` approves the waiting item, then
            // its continued run's call hangs after one delta (the marker).
            let llm = scripted(vec![ScriptedTurn::text("never").hang_after(1, &marker)]);
            let (code, out, err) = rt.block_on(async {
                let t = FakeTerminal::new();
                t.line("a");
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let code = gate(
                    &project_args(&root),
                    gate_context(&places, Box::new(t), local(llm)),
                    &mut out,
                    &mut err,
                )
                .await;
                (code, out, err)
            });
            done(code, out, err);
        }
        what @ ("hold" | "hold-run" | "hold-run-nameless" | "hold-serve" | "hold-serve-record") => {
            rt.block_on(async {
                let req = OpenRequest {
                    root: root.clone(),
                    confirm_move: false,
                    take_over: false,
                };
                // Review R4: `hold-run-nameless` records an empty Mac name.
                let mac = if what == "hold-run-nameless" {
                    ""
                } else {
                    "Test Mac"
                };
                let opened =
                    open_project(&places, &FakeProjectIdentity::new(mac), &req, &mut NoPrompt)
                        .unwrap();
                let mut sig =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                        .unwrap();
                // Review R2, R3: the marks a holder writes once its SIGTERM
                // handler is in place (here: the counting one above).
                match what {
                    "hold-run" | "hold-run-nameless" => {
                        am_store::mark_holder(&opened.layout, am_store::HolderRole::Run).unwrap();
                    }
                    "hold-serve" | "hold-serve-record" => {
                        am_store::mark_holder(&opened.layout, am_store::HolderRole::Serve).unwrap();
                    }
                    _ => {}
                }
                if what == "hold-serve" {
                    am_app::runtime::record_serving(&places.app_data, 1).unwrap();
                }
                let counted = marker.with_extension("sigterm");
                std::fs::write(&marker, b"holding").unwrap();
                let mut n = 0usize;
                while sig.recv().await.is_some() {
                    n += 1;
                    std::fs::write(&counted, n.to_string()).unwrap();
                }
            });
        }
        other => panic!("unknown child mode {other}"),
    }
}

/// R1 of `gated` waits at its gate (in process): its id and its Review item's.
async fn waiting(env: &Env, root: &Path, llm: &Arc<FakeLlm>) -> (String, String) {
    let ran = env.run(root, "gated", llm).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let line = ran
        .out
        .lines()
        .find(|l| l.starts_with("run "))
        .unwrap_or_else(|| panic!("no run line: {}", ran.all()));
    let words: Vec<&str> = line.split_whitespace().collect();
    assert_eq!(words.get(2), Some(&"waiting_human"), "{line}");
    let run = words[1].to_string();
    let item = env
        .reader(root)
        .inbox_items(&run)
        .unwrap()
        .into_iter()
        .find(|i| i.status == "open")
        .expect("its Review item")
        .id;
    (run, item)
}

/// The run's calls are all settled, none left `reserved` in the ledger.
fn assert_no_open_reservation(env: &Env, root: &Path, run: &str) {
    let reader = env.reader(root);
    let calls = reader.calls_for_run(run).unwrap();
    assert!(calls.iter().all(|c| c.settled), "{calls:#?}");
    let ledger = reader.ledger_for_run(run).unwrap();
    assert!(
        ledger.iter().all(|l| l.state != "reserved"),
        "no reservation is left open: {ledger:#?}"
    );
}

/// A run cancelled at a gate: its step `waiting_human → cancelled`, the run
/// `cancelled`, the item closed `run_cancelled` by a person, with no
/// decision added and the rest of the item as it was.
fn assert_cancelled_at_its_gate(env: &Env, root: &Path, run: &str, before: &InboxItemRow) {
    assert_eq!(env.run_row(root, run).status, "cancelled");
    let step = env
        .reader(root)
        .steps(run)
        .unwrap()
        .into_iter()
        .find(|s| Some(s.id.as_str()) == before.step_run_id.as_deref())
        .unwrap();
    assert_eq!(step.status, "cancelled", "{step:?}");
    let item = env.item(root, &before.id);
    assert_eq!(item.closed.as_deref(), Some("run_cancelled"), "{item:?}");
    assert!(item.closed_at.is_some(), "{item:?}");
    let by = item.closed_by.clone().unwrap_or_default();
    assert!(by.contains("owner"), "closed by the person: {by}");
    assert_eq!(item.kind, before.kind);
    assert_eq!(item.title, before.title);
    assert_eq!(item.body.words(), before.body.words());
    assert_eq!(item.taint, before.taint);
    assert_eq!(item.payload, before.payload);
    assert_eq!(item.status, before.status, "a close is no resolution");
    assert_eq!(item.decision, before.decision);
    assert_eq!(item.note, before.note);
    assert_eq!(item.resolved_by, before.resolved_by);
    assert_no_open_reservation(env, root, run);
    let closed = env.audit(root, "inbox.closed");
    assert!(
        closed
            .iter()
            .any(|l| l.contains(&before.id) && l.contains("run_cancelled")),
        "{closed:#?}"
    );
}

// ------------------------------------------------------------ C1, row 1

/// C1, the ticket's verify (row 1): `agentic run relay` streams `draft`'s
/// second turn in a child holding the project; `agentic stop` sends it one
/// SIGTERM; within 1 s of the stop starting the step has finished
/// `cancelled`, the run is `cancelled`, the call is settled at its
/// reservation (it was marked sent, so it is never released), the row
/// turn 1 wrote and the journal remain; stop prints `run <id> cancelled`
/// and exits 0; the child's `agentic run` says where it stopped and exits 1.
// Review R5 (AD-47): the stop watcher and the signal are macOS only.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn agentic_stop_during_a_fakellm_stream_ends_it_within_one_second() {
    let env = env();
    let root = env.copy_of("resume");
    let mut holder = env.child(&root, "run:relay:2");
    let run_id = env.unfinished(&root);
    let open: Vec<String> = env
        .reader(&root)
        .calls_for_run(&run_id)
        .unwrap()
        .into_iter()
        .filter(|c| !c.settled)
        .map(|c| c.id)
        .collect();
    assert_eq!(open.len(), 1);

    let t0 = jiff::Timestamp::now();
    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped.says(&format!("run {run_id} cancelled")),
        "{}",
        stopped.all()
    );
    let reader = env.reader(&root);
    let steps = reader.steps(&run_id).unwrap();
    assert_eq!(steps.len(), 2, "the journal keeps every step: {steps:#?}");
    let draft = steps.iter().find(|s| s.step_key == "draft").unwrap();
    assert_eq!(draft.status, "cancelled");
    let finished: jiff::Timestamp = draft.finished_at.as_deref().unwrap().parse().unwrap();
    let took = finished.duration_since(t0);
    assert!(
        took < jiff::SignedDuration::from_secs(1),
        "the step ended {took:?} after the stop started"
    );
    let check = steps.iter().find(|s| s.step_key == "check").unwrap();
    assert_eq!(check.status, "queued", "a later step never starts");
    assert_eq!(env.run_row(&root, &run_id).status, "cancelled");
    let call = reader
        .calls_for_run(&run_id)
        .unwrap()
        .into_iter()
        .find(|c| c.id == open[0])
        .unwrap();
    assert!(call.settled);
    assert_eq!(call.sent.as_deref(), Some("yes"), "{call:?}");
    assert_ne!(call.status, "released", "a sent call is never released");
    let ledger = reader
        .ledger_for_run(&run_id)
        .unwrap()
        .into_iter()
        .find(|l| l.model_call_id == open[0])
        .unwrap();
    assert_eq!(ledger.settled_micro_usd, Some(ledger.reserved_micro_usd));
    assert_no_open_reservation(&env, &root, &run_id);
    assert_eq!(
        reader.table_rows_of("entries").unwrap().len(),
        1,
        "rows kept"
    );
    let cancelled = env.audit(&root, "run.cancelled");
    assert_eq!(cancelled.len(), 1, "{cancelled:#?}");
    assert!(
        cancelled[0].contains("agentic stop") && cancelled[0].contains("running"),
        "{}",
        cancelled[0]
    );

    let ran = holder.done(Duration::from_secs(10));
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.says(&format!("run {run_id} cancelled")),
        "{}",
        ran.all()
    );
    assert!(
        ran.all().contains(STOPPED_AT)
            && ran.all().contains("agentic stop")
            && ran.all().contains(KEPT),
        "{}",
        ran.all()
    );
    assert!(
        !am_store::lock_is_held(&env.layout(&root)),
        "the holder ended and freed the project"
    );
}

// ------------------------------------------------------------ C2, rows 21, 30

/// C2 (rows 21 and 30): with nothing holding the project and nothing to
/// stop, `agentic stop` prints that nothing is running and exits 0; a
/// project never opened and one with only a finished run say the same; an
/// extra argument is a usage error (exit 2) and nothing is opened.
#[tokio::test]
async fn with_nothing_holding_the_project_stop_prints_nothing_is_running_and_exits_0() {
    let env = env();
    let root = env.copy_of("hand-offs");

    let mut extra = vec!["extra".to_string()];
    extra.extend(project_args(&root));
    let usage = env.stop_argv(&extra);
    assert_eq!(usage.code, 2, "{}", usage.all());
    assert!(usage.err.contains("usage: agentic stop"), "{}", usage.all());

    let fresh = env.stop(&root);
    assert_eq!(fresh.code, 0, "{}", fresh.all());
    assert!(
        fresh.out.contains(NOTHING) && fresh.out.contains(NOTHING_TAIL),
        "{}",
        fresh.all()
    );

    let llm = texts(&[DRAFT_1, "published"]);
    let (run_id, item) = waiting(&env, &root, &llm).await;
    let t = FakeTerminal::new();
    t.line("a");
    let decided = env.gate(&root, &[], &t, local(llm.clone())).await;
    assert_eq!(decided.code, 0, "{}", decided.all());
    assert_eq!(env.run_row(&root, &run_id).status, "succeeded");

    let after = env.stop(&root);
    assert_eq!(after.code, 0, "{}", after.all());
    assert!(
        after.out.contains(NOTHING) && after.out.contains(NOTHING_TAIL),
        "{}",
        after.all()
    );
    assert!(!after.out.contains("cancelled"), "{}", after.all());
    assert_eq!(env.run_row(&root, &run_id).status, "succeeded");
    assert_eq!(env.item(&root, &item).closed, None);
}

// ------------------------------------------------------------ C3, row 17

/// C3 (row 17): after a stop mid-stream, `agentic resume` resumes nothing
/// and sends no call; the call rows are as the stop left them.
// Review R5 (AD-47): the stop watcher and the signal are macOS only.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn stop_then_resume_sends_no_call() {
    let env = env();
    let root = env.copy_of("resume");
    let mut holder = env.child(&root, "run:relay:2");
    let run_id = env.unfinished(&root);
    let stopped = env.stop(&root);
    assert_eq!(stopped.code, 0, "{}", stopped.all());
    let _ = holder.done(Duration::from_secs(10));
    let calls_before = env.reader(&root).calls_for_run(&run_id).unwrap();

    let llm = texts(&["never"]);
    let resumed = env.resume(&root, &llm).await;

    assert_eq!(llm.calls(), 0, "{}", resumed.all());
    assert!(
        !resumed.out.contains(&run_id),
        "a cancelled run is not resumed: {}",
        resumed.all()
    );
    assert_eq!(
        env.reader(&root).calls_for_run(&run_id).unwrap(),
        calls_before
    );
    assert_eq!(env.run_row(&root, &run_id).status, "cancelled");
}

// ------------------------------------------------------------ C4, row 13

/// C4 (row 13): a run waiting on its gate's Review, with no process
/// holding the project: `agentic stop` cancels it directly as the owner
/// (`run <id> cancelled`, `item <id> closed: run cancelled`, exit 0): the
/// gate step `waiting_human → cancelled`, the run `cancelled`, the item
/// closed `run_cancelled` with no decision. Then `agentic gate <item>`
/// refuses it in D13's words (exit 1), `agentic gate` lists nothing to
/// decide, and nothing changes: no `inbox.resolved` entry, no model call.
#[tokio::test]
async fn stop_cancels_a_run_waiting_on_an_approval_and_gate_refuses_it_in_words() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let llm = texts(&[DRAFT_1, "never published"]);
    let (run_id, item) = waiting(&env, &root, &llm).await;
    let before = env.item(&root, &item);

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped.says(&format!("run {run_id} cancelled")),
        "{}",
        stopped.all()
    );
    assert!(
        stopped.says(&format!("item {item} closed: run cancelled")),
        "{}",
        stopped.all()
    );
    assert_cancelled_at_its_gate(&env, &root, &run_id, &before);
    let cancelled = env.audit(&root, "run.cancelled");
    assert!(
        cancelled
            .iter()
            .any(|l| l.contains(&run_id) && l.contains("waiting") && l.contains("owner")),
        "{cancelled:#?}"
    );

    let t = FakeTerminal::new();
    t.line("a");
    let by_id = env.gate(&root, &[&item], &t, local(llm.clone())).await;
    assert_eq!(by_id.code, 1, "{}", by_id.all());
    assert!(
        by_id.all().contains(&format!("item {item} {CLOSED_WORDS}")),
        "{}",
        by_id.all()
    );
    let t = FakeTerminal::new();
    t.line("a");
    let listed = env.gate(&root, &[], &t, local(llm.clone())).await;
    assert!(
        !t.shown().contains(&item) && !listed.out.contains(&item),
        "a closed item is not listed: {}\n{}",
        listed.all(),
        t.shown()
    );
    assert_eq!(llm.calls(), 1, "only the draft was ever sent");
    let after = env.item(&root, &item);
    assert_eq!(after.decision, None);
    assert_eq!(after.status, before.status);
    assert!(env.audit(&root, "inbox.resolved").is_empty());
    assert_eq!(env.run_row(&root, &run_id).status, "cancelled");
}

/// Epic connectors-sources story 47 (DR-629): a run waits at its gate and
/// the stop cannot be saved. The run is cancelled, the exit code is 1, and
/// the last line says that the stop is not saved and what starts at the next
/// `agentic serve`, never that nothing starts until a release. A saved stop
/// says what it always said, byte for byte.
#[tokio::test]
async fn an_unsaved_stop_of_a_waiting_run_never_says_that_it_holds() {
    for saved in [false, true] {
        let env = env();
        let root = env.copy_of("hand-offs");
        let (run_id, item) = waiting(&env, &root, &texts(&[DRAFT_1])).await;
        if !saved {
            rusqlite::Connection::open(env.layout(&root).state_db())
                .unwrap()
                .execute_batch(
                    "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
                     BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
                )
                .unwrap();
        }

        let stopped = env.stop(&root);

        let named = format!("run {run_id} cancelled\nitem {item} closed: run cancelled\n");
        let last = if saved {
            "agentic: Stopped 1 running workflow and paused 0 schedules; nothing starts on its own until `agentic stop --release` (a run you start yourself runs, only that run)\n"
        } else {
            "agentic: Stopped 1 running workflow and cancelled 0 queued runs, but this stop is not saved: active schedules and any run still in the queue start again with the next `agentic serve`. Run `agentic stop` again before that\n"
        };
        assert_eq!(stopped.out, format!("{named}{last}"), "{}", stopped.err);
        assert_eq!(stopped.code, i32::from(!saved), "{}", stopped.all());
        assert!(
            saved || !stopped.all().contains("--release"),
            "{}",
            stopped.all()
        );
        assert_eq!(env.run_row(&root, &run_id).status, "cancelled");
    }
}

// ------------------------------------------------------------ overflow

/// 3.10's overflow project, as `gate_cli.rs`'s `overflow` module writes it.
mod overflow {
    use super::*;

    pub fn project(env: &Env) -> PathBuf {
        let root = env.dir.path().join("projects").join("overflow");
        let mut body = String::from("Answer briefly.\n");
        while body.len() < 8_100 {
            body.push_str("Keep every answer short and plain, one idea a line.\n");
        }
        for (rel, text) in [
            (
                "company.yaml".to_string(),
                "schema_version: 2\nname: Overflow\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n".to_string(),
            ),
            (
                "seats/alpha.md".to_string(),
                format!("---\nschema_version: 2\nname: Alpha\nrole: Writer\nteam: core\nmodel:\n  account: local-lmstudio\n  model: google/gemma-4-e4b\nfallback:\n  - account: local-ollama\n    model: qwen3.5:4b\n---\n{body}"),
            ),
            (
                "workflows/big.yaml".to_string(),
                "schema_version: 2\nname: Big\nteam: core\nsteps:\n  - id: only\n    seat: alpha\n    instruction: Count from one to three.\n    max_tokens: 31000\n".to_string(),
            ),
        ] {
            let path = root.join(&rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        root.canonicalize().unwrap()
    }

    /// The recorded servers (LM Studio's load fails; Ollama has the
    /// fallback loaded at 131072).
    pub fn servers() -> Arc<FakeEgress> {
        let egress = FakeEgress::new();
        egress.respond(
            "http://127.0.0.1:1234/api/v1/models/load",
            am_testkit::FakeResponse::json(500, "{}"),
        );
        egress.replay(
            "http://127.0.0.1:1234/api/v1/models",
            "lmstudio/models_loaded.json",
        );
        egress.replay("http://127.0.0.1:11434/api/tags", "ollama/tags.json");
        egress.replay(
            "http://127.0.0.1:11434/api/ps",
            "ollama/ps_loaded_large.json",
        );
        egress.replay(
            "http://127.0.0.1:11434/api/show",
            "ollama/show_num_ctx_128k.json",
        );
        egress
    }

    pub fn providers(lms: Arc<FakeLlm>, oll: Arc<FakeLlm>) -> Providers {
        Arc::new(move |m: &ModelRef| match m.account.as_str() {
            "local-lmstudio" => Ok(lms.clone() as Arc<dyn LlmProvider>),
            "local-ollama" => Ok(oll.clone() as Arc<dyn LlmProvider>),
            other => Err(format!("no provider for {other}")),
        })
    }

    fn run_ctx(env: &Env, p: Providers, egress: &Arc<FakeEgress>) -> RunContext {
        RunContext {
            places: env.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: am_app::cli::fixed_with_discovery(
                p,
                egress.clone() as Arc<dyn EgressClient>,
            ),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: ExecLimits::new(),
            raw_stream: None,
        }
    }

    /// `agentic run big`, which waits on its overflow Question: the run's
    /// id and the Question's.
    pub async fn waiting(
        env: &Env,
        root: &Path,
        p: Providers,
        egress: &Arc<FakeEgress>,
    ) -> (String, String) {
        let mut argv = vec!["big".to_string()];
        argv.extend(project_args(root));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv, run_ctx(env, p, egress), &mut out, &mut err).await;
        let ran = ran_of(code, out, err);
        assert_eq!(ran.code, 0, "{}", ran.all());
        assert!(ran.out.contains("waiting_human"), "{}", ran.all());
        let run_id = env.unfinished(root);
        let q = env
            .reader(root)
            .inbox_items(&run_id)
            .unwrap()
            .into_iter()
            .find(|i| i.kind == InboxKind::Question)
            .expect("the overflow's Question")
            .id;
        (run_id, q)
    }

    /// `agentic gate [args]` with the discovery fixtures.
    pub async fn gate(
        env: &Env,
        root: &Path,
        args: &[&str],
        term: &FakeTerminal,
        p: Providers,
        egress: &Arc<FakeEgress>,
    ) -> Ran {
        let mut argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        argv.extend(project_args(root));
        let ctx = GateContext {
            places: env.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            providers: am_app::cli::fixed_with_discovery(
                p,
                egress.clone() as Arc<dyn EgressClient>,
            ),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: ExecLimits::new(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = super::gate(&argv, ctx, &mut out, &mut err).await;
        ran_of(code, out, err)
    }

    /// `agentic resume` with the discovery fixtures.
    pub async fn resume(env: &Env, root: &Path, p: Providers, egress: &Arc<FakeEgress>) -> Ran {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::cli::resume(
            &project_args(root),
            run_ctx(env, p, egress),
            &mut out,
            &mut err,
        )
        .await;
        ran_of(code, out, err)
    }
}

// ------------------------------------------------------------ C5, row 14

/// C5 (row 14): a run waiting on its context-overflow Question (the
/// recorded LM Studio fixture): `agentic stop` cancels it and closes the
/// Question; `agentic gate <item>` refuses an answer in words (exit 1), the
/// overflow record is never applied, and no model is called.
#[tokio::test]
async fn stop_cancels_a_run_waiting_on_an_overflow_question_and_gate_refuses_the_answer() {
    let env = env();
    let root = overflow::project(&env);
    let egress = overflow::servers();
    let (lms, oll) = (texts(&["never"]), texts(&["never"]));
    let p = || overflow::providers(lms.clone(), oll.clone());
    let (run_id, q) = overflow::waiting(&env, &root, p(), &egress).await;
    let before = env.item(&root, &q);

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped.says(&format!("run {run_id} cancelled")),
        "{}",
        stopped.all()
    );
    assert!(
        stopped.says(&format!("item {q} closed: run cancelled")),
        "{}",
        stopped.all()
    );
    assert_cancelled_at_its_gate(&env, &root, &run_id, &before);

    let t = FakeTerminal::new();
    t.line("answer");
    t.line("f");
    t.line("");
    let refused = overflow::gate(&env, &root, &[&q], &t, p(), &egress).await;
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused.all().contains(&format!("item {q} {CLOSED_WORDS}")),
        "{}",
        refused.all()
    );
    let item = env.item(&root, &q);
    assert_eq!((item.decision, item.choice), (None, None));
    let record = env.reader(&root).overflow_for_item(&q).unwrap().unwrap();
    assert_eq!(record.applied_at, None, "never applied");
    assert_eq!((lms.calls(), oll.calls()), (0, 0));
    assert!(env.reader(&root).calls_for_run(&run_id).unwrap().is_empty());
}

// ------------------------------------------------------------ C6, row 15

/// C6 (row 15): a Question answered (Use fallback) but not applied yet:
/// `agentic stop` cancels the run and closes the item, which keeps its
/// answer and choice; the answer is never applied (`applied_at` stays
/// empty), and neither `agentic resume` nor `agentic gate` sends a call.
#[tokio::test]
async fn stop_closes_an_answered_but_unapplied_question_and_nothing_is_sent() {
    let env = env();
    let root = overflow::project(&env);
    let egress = overflow::servers();
    let (lms, oll) = (texts(&["never"]), texts(&["never"]));
    let p = || overflow::providers(lms.clone(), oll.clone());
    let (run_id, q) = overflow::waiting(&env, &root, p(), &egress).await;
    {
        let opened = env.open(&root);
        opened
            .store
            .writer()
            .answer_question(
                HumanActor::new("owner", REVIEWER_HAT),
                &q,
                QuestionChoice::UseFallback,
                None,
            )
            .unwrap();
    }
    let before = env.item(&root, &q);
    assert_eq!(before.decision, Some(Decision::Answer));

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped.says(&format!("run {run_id} cancelled")),
        "{}",
        stopped.all()
    );
    assert!(
        stopped.says(&format!("item {q} closed: run cancelled")),
        "{}",
        stopped.all()
    );
    assert_eq!(env.run_row(&root, &run_id).status, "cancelled");
    let item = env.item(&root, &q);
    assert_eq!(item.closed.as_deref(), Some("run_cancelled"));
    assert_eq!(item.decision, Some(Decision::Answer), "the answer is kept");
    assert_eq!(item.choice, Some(QuestionChoice::UseFallback));
    assert_eq!(item.resolved_by, before.resolved_by);
    let record = env.reader(&root).overflow_for_item(&q).unwrap().unwrap();
    assert_eq!(record.applied_at, None, "never applied");
    assert_no_open_reservation(&env, &root, &run_id);

    let resumed = overflow::resume(&env, &root, p(), &egress).await;
    assert!(!resumed.out.contains(&run_id), "{}", resumed.all());
    let t = FakeTerminal::new();
    t.line("a");
    let _ = overflow::gate(&env, &root, &[], &t, p(), &egress).await;
    assert_eq!((lms.calls(), oll.calls()), (0, 0), "nothing is sent");
    let record = env.reader(&root).overflow_for_item(&q).unwrap().unwrap();
    assert_eq!(record.applied_at, None);
    assert!(env.reader(&root).calls_for_run(&run_id).unwrap().is_empty());
}

// ------------------------------------------------------------ C7, row 16

/// C7 (row 16): `agentic gate` holds the project, waiting at its prompt on
/// the run's Review; `agentic stop` sends it one SIGTERM; the gate ends
/// writing nothing (no decision, exit 1); then stop's direct path cancels
/// the waiting run and closes its item (exit 0).
// Review R5 (AD-47): the stop watcher and the signal are macOS only.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn stop_asks_a_gate_waiting_at_a_prompt_to_end_then_closes_its_item() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let llm = texts(&[DRAFT_1]);
    let (run_id, item) = waiting(&env, &root, &llm).await;
    let before = env.item(&root, &item);
    let mut holder = env.child(&root, "gate");

    let stopped = env.stop(&root);

    let ended = holder.done(Duration::from_secs(10));
    assert_eq!(ended.code, 1, "{}", ended.all());
    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped.says(&format!("run {run_id} cancelled")),
        "{}",
        stopped.all()
    );
    assert!(
        stopped.says(&format!("item {item} closed: run cancelled")),
        "{}",
        stopped.all()
    );
    assert_cancelled_at_its_gate(&env, &root, &run_id, &before);
    assert!(
        env.audit(&root, "inbox.resolved").is_empty(),
        "the gate wrote no decision"
    );
}

// ------------------------------------------------------------ C8, row 25

/// C8 (row 25), as the owner answered on 2026-12-02 ("Any other signal,
/// including Ctrl-C ... leaves the run interrupted and resumable, as in
/// 3.9, and prints how to resume or stop it"): Ctrl-C (SIGINT) in `agentic
/// run` while `draft` streams leaves the run interrupted; nothing is made
/// final; the command says how to resume or stop it and exits 1.
// Review R5 (AD-47): the stop watcher and the signal are macOS only.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn ctrl_c_in_agentic_run_leaves_the_run_interrupted_and_says_how_to_go_on() {
    let env = env();
    let root = env.copy_of("resume");
    let mut holder = env.child(&root, "run:relay:2");
    let run_id = env.unfinished(&root);

    send("INT", holder.pid());
    let ran = holder.done(Duration::from_secs(10));

    assert_interrupted(&env, &root, &run_id, &ran);
}

/// DR-250 (owner, 2026-12-13): a second Ctrl-C while the run is stopping
/// prints one line and changes nothing else. The child's call does not
/// answer its cancel until the test releases it, so the run stays stopping
/// while the further signals arrive.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_second_ctrl_c_while_agentic_run_is_stopping_says_so_and_changes_nothing() {
    let env = env();
    let root = env.copy_of("resume");
    let mut holder = env.child(&root, "run-held-stop");
    let run_id = env.unfinished(&root);
    let release = holder.marker.with_extension("release");
    let said = |holder: &Holder| holder.child.output().matches(STILL_STOPPING).count();
    let wait_said = |holder: &Holder, n: usize| {
        let started = Instant::now();
        while said(holder) < n {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "line {n} never came: {}",
                holder.child.output()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    send("INT", holder.pid());
    let started = Instant::now();
    while !holder.marker.with_extension("cancelled").exists() {
        assert!(started.elapsed() < WITHIN, "the call was never cancelled");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(said(&holder), 0, "the first Ctrl-C prints no such line");
    send("INT", holder.pid());
    wait_said(&holder, 1);
    send("INT", holder.pid());
    wait_said(&holder, 2);
    assert!(holder.child.is_alive(), "no force-quit");

    std::fs::write(&release, b"go").unwrap();
    let ran = holder.done(Duration::from_secs(10));

    assert_interrupted(&env, &root, &run_id, &ran);
}

// ------------------------------------------------------------ C9, row 22

/// C9 (row 22): R1 (`relay`, interrupted by a kill) is resumed by
/// `agentic resume` in a child that holds the project while R2 waits
/// queued behind it; `agentic stop` sends the child one SIGTERM: R1 is
/// cancelled by the holder at its safe point and the holder starts nothing
/// more; the project is freed, and stop's direct path cancels R2.
// Review R5 (AD-47): the stop watcher and the signal are macOS only.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_stopped_holder_frees_the_project_and_stop_cancels_the_queued_runs() {
    let env = env();
    let root = env.copy_of("resume");
    let r1 = env.killed_mid_stream(&root, "relay", 2);
    let queued = env.run(&root, "relay", &texts(&["never"])).await;
    assert_eq!(queued.code, 0, "{}", queued.all());
    let r2 = env
        .reader(&root)
        .runs()
        .unwrap()
        .into_iter()
        .find(|r| r.status == "queued")
        .expect("R2 queued behind R1")
        .id;
    let mut holder = env.child(&root, "resume:1");

    let stopped = env.stop(&root);

    let ended = holder.done(Duration::from_secs(10));
    assert_eq!(ended.code, 1, "{}", ended.all());
    assert!(
        ended.says(&format!("run {r1} cancelled")),
        "{}",
        ended.all()
    );
    assert!(!ended.out.contains(&r2), "R2 never starts: {}", ended.all());
    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped.says(&format!("run {r2} cancelled")),
        "{}",
        stopped.all()
    );
    assert_eq!(env.run_row(&root, &r1).status, "cancelled");
    assert_eq!(env.run_row(&root, &r2).status, "cancelled");
    assert!(env.reader(&root).steps(&r2).unwrap().is_empty());
    assert_no_open_reservation(&env, &root, &r1);
    assert!(!am_store::lock_is_held(&env.layout(&root)));
}

// ------------------------------------------------------------ C10, row 20

/// C10 (row 20, owner Q1): a holder that ignores SIGTERM. With a run
/// waiting, `agentic stop` sends it exactly one SIGTERM, never kills it,
/// and after 10 s names the holder ("it was asked to stop; it has not
/// ended; nothing more was done") and exits 1; the holder is still alive
/// and the waiting run is as it was.
// Review R5 (AD-47): the stop watcher and the signal are macOS only.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn stop_sends_one_sigterm_and_never_escalates() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let (run_id, item) = waiting(&env, &root, &texts(&[DRAFT_1])).await;
    // Review R2: only a holder marked stoppable is asked.
    let mut holder = env.child(&root, "hold-run");
    let pid = holder.pid();

    let t0 = Instant::now();
    let stopped = env.stop(&root);
    let took = t0.elapsed();

    assert_eq!(stopped.code, 1, "{}", stopped.all());
    assert!(stopped.all().contains(NOT_ENDED), "{}", stopped.all());
    assert!(
        stopped.all().contains(&pid.to_string()),
        "the holder is named: {}",
        stopped.all()
    );
    assert!(
        took >= Duration::from_secs(9) && took < Duration::from_secs(30),
        "it waits about 10 s, then gives up: {took:?}"
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(holder.sigterms(), 1, "exactly one SIGTERM");
    assert!(holder.child.is_alive(), "never killed, never escalated");
    assert_eq!(env.run_row(&root, &run_id).status, "running");
    assert_eq!(env.item(&root, &item).closed, None, "nothing more was done");
    holder.kill();
}

// ------------------------------------------------------------ C11, row 19

/// C11 (row 19, owner Q1): the holder was killed mid-stream and its lock
/// record is left; the lock is not held, so nothing is signalled: the run
/// is cancelled directly under the lock as the owner, its open call
/// settled at its reservation (marked sent, never released); no model is
/// called and no call row is added.
#[tokio::test]
async fn a_dead_holders_run_is_cancelled_directly_under_the_lock() {
    let env = env();
    let root = env.copy_of("resume");
    let r1 = env.killed_mid_stream(&root, "relay", 2);
    let layout = env.layout(&root);
    let stale = am_store::lock_holder(&layout).expect("the dead holder's record is left");
    assert!(!am_store::lock_is_held(&layout));
    let calls_before = env.reader(&root).calls_for_run(&r1).unwrap();
    let open = calls_before.iter().find(|c| !c.settled).unwrap().clone();

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped.says(&format!("run {r1} cancelled")),
        "{}",
        stopped.all()
    );
    assert!(
        !stopped.all().contains("asked to stop"),
        "no live holder was asked: {}",
        stopped.all()
    );
    let reader = env.reader(&root);
    assert_eq!(reader.run(&r1).unwrap().unwrap().status, "cancelled");
    let calls = reader.calls_for_run(&r1).unwrap();
    assert_eq!(calls.len(), calls_before.len(), "nothing re-sent");
    let call = calls.iter().find(|c| c.id == open.id).unwrap();
    assert!(call.settled);
    assert_eq!(call.sent.as_deref(), Some("yes"));
    assert_ne!(call.status, "released");
    let l = reader
        .ledger_for_run(&r1)
        .unwrap()
        .into_iter()
        .find(|l| l.model_call_id == open.id)
        .unwrap();
    assert_eq!(l.settled_micro_usd, Some(l.reserved_micro_usd));
    assert_no_open_reservation(&env, &root, &r1);
    let cancelled = env.audit(&root, "run.cancelled");
    assert!(
        cancelled
            .iter()
            .any(|e| e.contains(&r1) && e.contains("interrupted") && e.contains("owner")),
        "{cancelled:#?}"
    );
    let _ = stale;
}

// ------------------------------------------------------------ C12, row 23

/// C12 (row 23, D12; story 4.1, plan owner 2026-12-12: an older test this
/// story changes, realigned to the plan's Always section): `agentic serve`
/// holds the project (its `serving/<pid>` record written) while a run
/// waits: `agentic stop` never signals it; it asks the server, through the
/// stop request alone, to stop the runs it drives and start nothing until
/// it restarts, says so and what waits, and exits 1 while the request is
/// not taken (this holder never takes it); the server is still alive and
/// the run waits.
#[tokio::test]
async fn stop_never_signals_agentic_serve_and_says_what_waits() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let (run_id, item) = waiting(&env, &root, &texts(&[DRAFT_1])).await;
    let mut holder = env.child(&root, "hold-serve");
    let pid = holder.pid();

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 1, "{}", stopped.all());
    let words = stopped.all();
    assert!(
        words.contains(&format!("`agentic serve` (process {pid}) holds")),
        "{words}"
    );
    assert!(
        words.contains(&format!("run {run_id} waits on item {item}")),
        "{words}"
    );
    if !cfg!(target_os = "macos") {
        // AD-47: off macOS the server's start time cannot be read yet, so it
        // is refused in words and no request is written.
        assert!(
            words.contains("not supported on this platform yet")
                && words.contains("nothing was stopped"),
            "{words}"
        );
        assert!(!env.layout(&root).stop_request(pid).exists(), "{words}");
    } else {
        serve_was_asked(&words);
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(holder.sigterms(), 0, "the server is never signalled");
    assert!(holder.child.is_alive());
    assert_eq!(env.run_row(&root, &run_id).status, "running");
    assert_eq!(env.item(&root, &item).closed, None);
    holder.kill();
}

/// C12 on macOS: the server was asked through the stop request alone, and
/// this holder never takes it.
fn serve_was_asked(words: &str) {
    assert!(
        words.contains("no signal")
            && words.contains(
                "to stop the runs it drives at their next safe point and to start nothing on its own until `agentic stop --release`"
            ),
        "{words}"
    );
    assert!(
        words.contains("it has not taken the request yet"),
        "{words}"
    );
}

/// Story 4.1 (AD-20, RULE-11): `agentic stop` with `agentic serve` holding
/// writes the stop request for the server's process and start time, the
/// one its scheduler loop takes, and sends no signal.
#[tokio::test]
async fn stop_writes_the_request_for_agentic_serve_and_sends_no_signal() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let (run_id, _item) = waiting(&env, &root, &texts(&[DRAFT_1])).await;
    let mut holder = env.child(&root, "hold-serve");
    let pid = holder.pid();
    let layout = env.layout(&root);
    let record = am_store::lock_holder(&layout).expect("the server's lock record");

    let stopped = env.stop(&root);

    if !cfg!(target_os = "macos") {
        // AD-47: off macOS no request is written (the server's start time
        // cannot be read yet); refused in words, never a signal.
        assert_eq!(stopped.code, 1, "{}", stopped.all());
        assert!(
            stopped.all().contains("not supported on this platform yet"),
            "{}",
            stopped.all()
        );
        assert!(!layout.stop_request(pid).exists(), "{}", stopped.all());
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(holder.sigterms(), 0, "the server is never signalled");
        assert!(holder.child.is_alive());
        assert_eq!(env.run_row(&root, &run_id).status, "running");
        holder.kill();
        return;
    }
    let request = std::fs::read_to_string(layout.stop_request(pid))
        .unwrap_or_else(|e| panic!("the stop request: {e}\n{}", stopped.all()));
    assert!(request.contains(&pid.to_string()), "{request}");
    assert!(request.contains(&record.started_at), "{request}");
    assert!(request.contains(&run_id), "{request}");
    assert!(
        am_store::take_serve_stop_request(&layout, pid, &record.started_at).is_some(),
        "the server's loop takes it"
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(holder.sigterms(), 0, "the server is never signalled");
    assert!(holder.child.is_alive());
    holder.kill();
}

// ------------------------------------------------------------ C13, row 24

/// C13 (row 24): a live holder whose lock record names another Mac, or a
/// record that cannot be read: `agentic stop` sends no signal, says why in
/// words and exits 1; the waiting run is as it was.
#[tokio::test]
async fn stop_never_signals_a_holder_on_another_mac_or_a_changed_record() {
    for (case, record) in [
        ("another Mac", Some("Other Mac")),
        ("an unreadable record", None),
    ] {
        let env = env();
        let root = env.copy_of("hand-offs");
        let (run_id, _item) = waiting(&env, &root, &texts(&[DRAFT_1])).await;
        // Review R2: a stoppable holder, so only the record decides.
        let mut holder = env.child(&root, "hold-run");
        let layout = env.layout(&root);
        let forged = match record {
            Some(host) => {
                let real = am_store::lock_holder(&layout).unwrap();
                format!(
                    "pid: {}\nhost: {host}\ncommand: {}\nstarted: {}\nrole: run\nstoppable: yes\n",
                    real.pid, real.command, real.started_at
                )
            }
            None => "not a lock record\n".to_string(),
        };
        std::fs::write(layout.lock(), forged).unwrap();

        let stopped = env.stop(&root);

        assert_eq!(stopped.code, 1, "{case}: {}", stopped.all());
        assert!(
            !stopped.err.trim().is_empty() || !stopped.out.trim().is_empty(),
            "{case}: worded"
        );
        if let Some(host) = record {
            assert!(stopped.all().contains(host), "{case}: {}", stopped.all());
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(holder.sigterms(), 0, "{case}: no signal");
        assert!(holder.child.is_alive(), "{case}");
        assert_eq!(env.run_row(&root, &run_id).status, "running", "{case}");
        holder.kill();
    }
}

// ------------------------------------------------------------ C14

/// C14 (D9): a live holder on this Mac while nothing is running, waiting
/// or queued (one run finished): `agentic stop` sends no signal and prints
/// that nothing is running. Story 4.4: the holder keeps the store, so Stop
/// everything cannot be persisted: said in words, exit 1, the flag unset.
#[tokio::test]
async fn stop_never_signals_a_holder_when_nothing_is_running_or_waiting() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let llm = texts(&[DRAFT_1, "published"]);
    let (run_id, _item) = waiting(&env, &root, &llm).await;
    let t = FakeTerminal::new();
    t.line("a");
    let decided = env.gate(&root, &[], &t, local(llm.clone())).await;
    assert_eq!(decided.code, 0, "{}", decided.all());
    assert_eq!(env.run_row(&root, &run_id).status, "succeeded");
    let mut holder = env.child(&root, "hold");

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 1, "{}", stopped.all());
    assert!(
        stopped.out.contains(NOTHING) && stopped.out.contains(NOTHING_TAIL),
        "{}",
        stopped.all()
    );
    assert!(
        stopped.err.contains("Stop everything was not set"),
        "{}",
        stopped.all()
    );
    assert!(env.reader(&root).global_stop().unwrap().is_none());
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(holder.sigterms(), 0, "nothing to stop, so no signal");
    assert!(holder.child.is_alive());
    holder.kill();
}

// ------------------------------------------------------------ C15, row 18

/// C15 (row 18 at the CLI): the holder is killed (SIGKILL, by the test)
/// right after it was asked to stop, so its stop may or may not have
/// committed; either way `agentic stop` then leaves the run `cancelled`
/// with no reservation open, the streamed call (marked sent) settled at
/// its reservation and never released, and nothing re-sent.
#[tokio::test]
async fn a_holder_killed_during_its_stop_leaves_a_run_stop_cancels_without_resending() {
    let env = env();
    let root = env.copy_of("resume");
    let holder = env.child(&root, "run:relay:2");
    let run_id = env.unfinished(&root);
    let open = env
        .reader(&root)
        .calls_for_run(&run_id)
        .unwrap()
        .into_iter()
        .find(|c| !c.settled)
        .unwrap();
    let calls_before = env.reader(&root).calls_for_run(&run_id).unwrap().len();

    send("TERM", holder.pid());
    holder.kill();
    let status = env.run_row(&root, &run_id).status;
    assert!(
        matches!(status.as_str(), "running" | "cancelled"),
        "resumable or final, never half: {status}"
    );
    if status == "cancelled" {
        assert_no_open_reservation(&env, &root, &run_id);
    }

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert_eq!(env.run_row(&root, &run_id).status, "cancelled");
    assert_no_open_reservation(&env, &root, &run_id);
    let calls = env.reader(&root).calls_for_run(&run_id).unwrap();
    assert_eq!(calls.len(), calls_before, "nothing re-sent");
    let call = calls.iter().find(|c| c.id == open.id).unwrap();
    assert_eq!(call.sent.as_deref(), Some("yes"));
    assert_ne!(call.status, "released", "a sent call is never released");
    let l = env
        .reader(&root)
        .ledger_for_run(&run_id)
        .unwrap()
        .into_iter()
        .find(|l| l.model_call_id == open.id)
        .unwrap();
    assert_eq!(l.settled_micro_usd, Some(l.reserved_micro_usd));
    assert!(
        env.reader(&root)
            .steps(&run_id)
            .unwrap()
            .iter()
            .all(|s| s.status != "running")
    );
}

// ------------------------------------------------------------ review round 1
//
// Story 3.11 review round 1 (manager triage, 2026-12-02): the signal path
// (R1 to R4), R9, R10 and R12. Written before the fixes (tests first).

/// Review R2's words for a holder that is not marked stoppable.
const NOT_READY: &str = "ready to be asked to stop";

/// Rewrites one `key: value` line of the lock record in place (the holder
/// keeps the lock; only the record's words change).
fn forge_record(layout: &RuntimeLayout, key: &str, value: &str) {
    let text = std::fs::read_to_string(layout.lock()).unwrap();
    let forged: String = text
        .lines()
        .map(|l| {
            if l.starts_with(&format!("{key}: ")) {
                format!("{key}: {value}\n")
            } else {
                format!("{l}\n")
            }
        })
        .collect();
    assert_ne!(forged, text, "the record has a `{key}` line");
    std::fs::write(layout.lock(), forged).unwrap();
}

/// Review R1 (trust): a copy of the project folder (the same `project_id`)
/// is not the project this Mac records. `agentic stop --project <copy>`
/// reads no lock and signals nothing; it says so and exits 1, and the run
/// held by the original goes on.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn stop_from_a_copy_of_the_project_signals_nothing() {
    let env = env();
    let root = env.copy_of("resume");
    let mut holder = env.child(&root, "run:relay:2");
    let run_id = env.unfinished(&root);
    let copy = env.dir.path().join("projects").join("resume-copy");
    am_testkit::copy_tree(&root, &copy);
    let copy = copy.canonicalize().unwrap();
    assert_eq!(
        am_config::read_company(&copy).unwrap().project_id,
        am_config::read_company(&root).unwrap().project_id,
        "two folders, one project_id"
    );

    let from_copy = env.stop(&copy);

    assert_eq!(from_copy.code, 1, "{}", from_copy.all());
    assert!(
        from_copy
            .err
            .contains("not the folder this Mac records for project"),
        "{}",
        from_copy.all()
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        holder.child.is_alive(),
        "the original's holder was not signalled"
    );
    assert_eq!(env.run_row(&root, &run_id).status, "running");

    let real = env.stop(&root);
    assert_eq!(real.code, 0, "{}", real.all());
    let _ = holder.done(Duration::from_secs(10));
}

/// Review R2: a holder whose lock record is not marked stoppable (any
/// command but a run, resume or gate whose stop watcher is in place) is
/// named and never signalled; exit 1, the waiting run as it was.
#[tokio::test]
async fn stop_never_signals_a_holder_that_is_not_stoppable() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let (run_id, item) = waiting(&env, &root, &texts(&[DRAFT_1])).await;
    let mut holder = env.child(&root, "hold");

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 1, "{}", stopped.all());
    assert!(stopped.err.contains(NOT_READY), "{}", stopped.all());
    assert!(
        stopped.err.contains(&holder.pid().to_string()),
        "the holder is named: {}",
        stopped.all()
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(holder.sigterms(), 0, "never signalled");
    assert!(holder.child.is_alive());
    assert_eq!(env.run_row(&root, &run_id).status, "running");
    assert_eq!(env.item(&root, &item).closed, None);
    holder.kill();
}

/// Review R2: `agentic run` marks its lock record `run` and stoppable once
/// its stop watcher is in place.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn agentic_run_marks_its_lock_record_stoppable_as_run() {
    let env = env();
    let root = env.copy_of("resume");
    let mut holder = env.child(&root, "run:relay:2");

    let record = am_store::lock_holder(&env.layout(&root)).unwrap();

    assert_eq!(record.pid, holder.pid());
    assert_eq!(record.role.as_deref(), Some("run"));
    assert!(record.stoppable);
    let stopped = env.stop(&root);
    assert_eq!(stopped.code, 0, "{}", stopped.all());
    let _ = holder.done(Duration::from_secs(10));
}

/// Review R3: `agentic serve` is known from its lock record even with no
/// `serving/<pid>` record (its start and end): never signalled, named as
/// the server, exit 1 while a run waits.
#[tokio::test]
async fn stop_names_serve_from_its_lock_record_without_a_serving_record() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let (run_id, _item) = waiting(&env, &root, &texts(&[DRAFT_1])).await;
    let mut holder = env.child(&root, "hold-serve-record");
    assert!(
        !env.places
            .user
            .serving_dir()
            .join(holder.pid().to_string())
            .exists()
    );

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 1, "{}", stopped.all());
    assert!(stopped.err.contains("`agentic serve`"), "{}", stopped.all());
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(holder.sigterms(), 0, "serve is never signalled");
    assert!(holder.child.is_alive());
    assert_eq!(env.run_row(&root, &run_id).status, "running");
    holder.kill();
}

/// Review R4: right before the signal, the holder's real start time is
/// read: a process that started after its lock record was written (a
/// reused pid, or a forged record) is never signalled; exit 1.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn stop_refuses_a_holder_whose_process_started_after_its_record() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let (run_id, _item) = waiting(&env, &root, &texts(&[DRAFT_1])).await;
    let holder = env.child(&root, "hold-run");
    forge_record(&env.layout(&root), "started", "2000-01-01T00:00:00.000Z");

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 1, "{}", stopped.all());
    assert!(
        stopped
            .err
            .contains("started after its lock record was written"),
        "{}",
        stopped.all()
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(holder.sigterms(), 0, "never signalled");
    assert_eq!(env.run_row(&root, &run_id).status, "running");
    holder.kill();
}

/// Review R4: a lock record naming pid 1, or a pid past i32, is never
/// signalled; exit 1, in words.
#[tokio::test]
async fn stop_refuses_a_lock_record_naming_pid_1_or_one_past_i32() {
    for pid in ["1", "4294967295"] {
        let env = env();
        let root = env.copy_of("hand-offs");
        let (run_id, _item) = waiting(&env, &root, &texts(&[DRAFT_1])).await;
        let holder = env.child(&root, "hold-run");
        forge_record(&env.layout(&root), "pid", pid);

        let stopped = env.stop(&root);

        assert_eq!(stopped.code, 1, "{pid}: {}", stopped.all());
        assert!(
            stopped
                .err
                .contains(&format!("process {pid} is never asked to stop")),
            "{pid}: {}",
            stopped.all()
        );
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(holder.sigterms(), 0, "{pid}: never signalled");
        assert_eq!(env.run_row(&root, &run_id).status, "running");
        holder.kill();
    }
}

/// Review R4: when this Mac's name cannot be read, no record matches it
/// (an empty name never matches an empty host); nothing is signalled,
/// exit 1.
#[tokio::test]
async fn stop_refuses_when_this_macs_name_cannot_be_read() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let (run_id, _item) = waiting(&env, &root, &texts(&[DRAFT_1])).await;
    let holder = env.child(&root, "hold-run-nameless");
    assert_eq!(am_store::lock_holder(&env.layout(&root)).unwrap().host, "");
    let identity = FakeProjectIdentity::new("Test Mac");
    identity.fail_mac_name(am_domain::IdentityError::Tool {
        tool: "scutil".into(),
        output: "no name in this test".into(),
    });
    let ctx = StopContext {
        places: env.places.clone(),
        identity: Arc::new(identity),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());

    let code = stop(&project_args(&root), ctx, &mut out, &mut err);

    let stopped = ran_of(code, out, err);
    assert_eq!(stopped.code, 1, "{}", stopped.all());
    assert!(
        stopped.err.contains("the name of this Mac cannot be read"),
        "{}",
        stopped.all()
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(holder.sigterms(), 0, "never signalled");
    assert_eq!(env.run_row(&root, &run_id).status, "running");
    holder.kill();
}

/// Review R9: after it stopped a run, `agentic stop` never also says that
/// nothing is running.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn stop_never_says_nothing_is_running_after_it_stopped_a_run() {
    let env = env();
    let root = env.copy_of("resume");
    let mut holder = env.child(&root, "run:relay:2");
    let run_id = env.unfinished(&root);

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped.says(&format!("run {run_id} cancelled")),
        "{}",
        stopped.all()
    );
    assert!(!stopped.all().contains(NOTHING), "{}", stopped.all());
    let _ = holder.done(Duration::from_secs(10));
}

/// Review R10: `agentic run` whose own start queued behind an earlier
/// queued run starts that run, which is stopped mid-stream: the command
/// prints the stopped words for it and exits 1.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn agentic_run_exits_1_when_a_queued_run_it_started_was_stopped() {
    let env = env();
    let root = env.copy_of("resume");
    let r1 = env.killed_mid_stream(&root, "relay", 2);
    let queued = env.run(&root, "relay", &texts(&["never"])).await;
    assert_eq!(queued.code, 0, "{}", queued.all());
    let r2 = env
        .reader(&root)
        .runs()
        .unwrap()
        .into_iter()
        .find(|r| r.status == "queued")
        .expect("R2 queued behind R1")
        .id;
    {
        // R1 is stopped by the owner, so R2 waits behind no active run.
        let opened = env.open(&root);
        opened
            .store
            .writer()
            .exec(
                am_domain::Actor::Human {
                    person: "owner".into(),
                    hat: "Owner".into(),
                },
                am_store::WriteCommand::StopRun {
                    run_id: r1.clone(),
                    calls: vec![],
                    by: am_store::StopBy::Direct,
                    nonce: None,
                },
            )
            .unwrap();
    }
    // The child's `agentic run relay` queues behind R2 and starts R2, whose
    // first call hangs.
    let mut holder = env.child(&root, "run:relay:1");

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    let ran = holder.done(Duration::from_secs(10));
    assert_eq!(env.run_row(&root, &r2).status, "cancelled");
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.all()
            .contains(&format!("agentic: run {r2} {STOPPED_AT} (agentic stop)")),
        "{}",
        ran.all()
    );
}

/// Review R10: `agentic resume` goes on with R1 to its end, then starts R2
/// (queued behind it), which is stopped mid-stream: the command says R2
/// was stopped and exits 1.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn agentic_resume_says_a_queued_run_it_started_was_stopped() {
    let env = env();
    let root = env.copy_of("resume");
    let r1 = env.killed_mid_stream(&root, "relay", 2);
    let queued = env.run(&root, "relay", &texts(&["never"])).await;
    assert_eq!(queued.code, 0, "{}", queued.all());
    let r2 = env
        .reader(&root)
        .runs()
        .unwrap()
        .into_iter()
        .find(|r| r.status == "queued")
        .expect("R2 queued behind R1")
        .id;
    // R1's re-sent turn and its `check` answer; R2's first call hangs.
    let mut holder = env.child(&root, "resume:3");

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    let ran = holder.done(Duration::from_secs(10));
    assert_eq!(env.run_row(&root, &r1).status, "succeeded", "{}", ran.all());
    assert_eq!(env.run_row(&root, &r2).status, "cancelled");
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.all()
            .contains(&format!("agentic: run {r2} {STOPPED_AT} (agentic stop)")),
        "{}",
        ran.all()
    );
}

/// Review R12 (with R2): `agentic stop` while `agentic gate` continues a
/// run it just approved: the gate is stoppable, the run ends `cancelled`
/// at its safe point, and the audit names the cause, `agentic stop`
/// (SIGTERM), not an interrupt.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn sigterm_while_gate_continues_a_run_is_recorded_as_agentic_stop() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let (run_id, _item) = waiting(&env, &root, &texts(&[DRAFT_1])).await;
    let mut holder = env.child(&root, "gate-go");

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    let ran = holder.done(Duration::from_secs(10));
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert_eq!(env.run_row(&root, &run_id).status, "cancelled");
    assert_no_open_reservation(&env, &root, &run_id);
    let cancelled = env.audit(&root, "run.cancelled");
    assert_eq!(cancelled.len(), 1, "{cancelled:#?}");
    assert!(
        cancelled[0].contains("\"by\":\"agentic stop\""),
        "{}",
        cancelled[0]
    );
}

// ------------------------------------------------------------ owner answer
//
// Owner, 2026-12-02 (verbatim): "Only a signal sent by agentic stop ends a
// run for good and is recorded as my stop. Any other signal, including
// Ctrl-C, SIGHUP and plain SIGTERM, leaves the run interrupted and
// resumable, as in 3.9, and prints how to resume or stop it. The stop
// marker is owner-only, tied to the run and process, and single-use. Tests
// for each." Written before the change (tests first).

/// The words a holder prints for a run left interrupted.
const KEEP_GOING: &str =
    "is kept as it was: `agentic resume` goes on with it, or `agentic stop` cancels it";

/// The holder's command ended 1, saying how to resume or stop the run; the
/// run is interrupted as 3.9 leaves one (unfinished, nothing made final,
/// no `run.cancelled`, nothing closed); `agentic stop` (no holder now) then
/// cancels it as the owner, with nothing sent.
fn assert_interrupted(env: &Env, root: &Path, run_id: &str, ran: &Ran) {
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.all().contains(&format!("run {run_id} {KEEP_GOING}")),
        "{}",
        ran.all()
    );
    let run = env.run_row(root, run_id);
    assert_eq!(run.status, "running", "{run:?}");
    assert!(run.finished_at.is_none());
    assert!(
        env.reader(root)
            .interrupted_runs()
            .unwrap()
            .iter()
            .any(|r| r.id == run_id),
        "resumable"
    );
    assert!(env.audit(root, "run.cancelled").is_empty(), "nothing final");
    assert!(env.audit(root, "inbox.closed").is_empty(), "nothing closed");
    let calls = env.reader(root).calls_for_run(run_id).unwrap().len();
    let stopped = env.stop(root);
    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert_eq!(env.run_row(root, run_id).status, "cancelled");
    assert_eq!(
        env.reader(root).calls_for_run(run_id).unwrap().len(),
        calls,
        "nothing re-sent"
    );
}

/// A marker for `pid` as `agentic stop` writes one, with `started` and
/// `runs` as the test says.
fn mark_for(env: &Env, root: &Path, pid: u32, started: &str, runs: &[&str]) {
    am_store::write_stop_request(
        &env.layout(root),
        &am_store::StopRequest {
            pid,
            started_at: started.into(),
            runs: runs.iter().map(|s| s.to_string()).collect(),
            nonce: "0f1e2d3c4b5a69788796a5b4c3d2e1f0".into(),
        },
    )
    .unwrap();
}

/// SIGHUP (a closed terminal) leaves the run interrupted.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn sighup_leaves_the_run_interrupted() {
    let env = env();
    let root = env.copy_of("resume");
    let mut holder = env.child(&root, "run:relay:2");
    let run_id = env.unfinished(&root);

    send("HUP", holder.pid());
    let ran = holder.done(Duration::from_secs(10));

    assert_interrupted(&env, &root, &run_id, &ran);
}

/// A plain SIGTERM (no marker: launchd, a logout, a `kill`) leaves the run
/// interrupted.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_plain_sigterm_leaves_the_run_interrupted() {
    let env = env();
    let root = env.copy_of("resume");
    let mut holder = env.child(&root, "run:relay:2");
    let run_id = env.unfinished(&root);

    send("TERM", holder.pid());
    let ran = holder.done(Duration::from_secs(10));

    assert_interrupted(&env, &root, &run_id, &ran);
}

/// A SIGTERM with a marker that names another pid, another start time (as
/// one left from an earlier stop would) or another run leaves the run
/// interrupted.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_sigterm_with_a_mismatched_marker_leaves_the_run_interrupted() {
    for case in ["another pid", "another start time", "another run"] {
        let env = env();
        let root = env.copy_of("resume");
        let mut holder = env.child(&root, "run:relay:2");
        let run_id = env.unfinished(&root);
        let pid = holder.pid();
        let started = am_store::lock_holder(&env.layout(&root))
            .unwrap()
            .started_at;
        match case {
            "another pid" => mark_for(&env, &root, pid + 1, &started, &[&run_id]),
            "another start time" => {
                mark_for(&env, &root, pid, "2026-01-01T00:00:00.000Z", &[&run_id])
            }
            _ => mark_for(
                &env,
                &root,
                pid,
                &started,
                &["01a2340a-0000-7000-8000-00000000beef"],
            ),
        }

        send("TERM", pid);
        let ran = holder.done(Duration::from_secs(10));

        assert_interrupted(&env, &root, &run_id, &ran);
    }
}

/// `agentic stop`'s marker is accepted once and used up: the run is final,
/// recorded as the owner's stop by `agentic stop`, and no marker is left.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn agentic_stops_marker_is_accepted_and_used_up() {
    let env = env();
    let root = env.copy_of("resume");
    let mut holder = env.child(&root, "run:relay:2");
    let run_id = env.unfinished(&root);
    let pid = holder.pid();

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    let _ = holder.done(Duration::from_secs(10));
    assert_eq!(env.run_row(&root, &run_id).status, "cancelled");
    let cancelled = env.audit(&root, "run.cancelled");
    assert_eq!(cancelled.len(), 1, "{cancelled:#?}");
    assert!(
        cancelled[0].contains("\"by\":\"agentic stop\"") && cancelled[0].contains("owner"),
        "{}",
        cancelled[0]
    );
    assert!(
        !env.layout(&root).stop_request(pid).exists(),
        "the marker is used up"
    );
    // Review round 2, N1: the request's nonce is printed by `agentic stop`
    // and recorded with the stop, so the owner's stop can be told from a
    // forged one.
    let line = stopped
        .all()
        .lines()
        .find_map(|l| l.strip_prefix("agentic: stop request ").map(str::to_string))
        .unwrap_or_else(|| panic!("the nonce is printed: {}", stopped.all()));
    let nonce = line.split_whitespace().next().unwrap().to_string();
    assert!(!nonce.is_empty());
    assert!(
        cancelled[0].contains(&format!("\"nonce\":\"{nonce}\"")),
        "{}",
        cancelled[0]
    );
}

/// The gate follows the same rule: a plain SIGTERM while it continues a run
/// leaves that run interrupted.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_plain_sigterm_while_gate_continues_a_run_leaves_it_interrupted() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let (run_id, _item) = waiting(&env, &root, &texts(&[DRAFT_1])).await;
    let mut holder = env.child(&root, "gate-go");

    send("TERM", holder.pid());
    let ran = holder.done(Duration::from_secs(10));

    assert_interrupted(&env, &root, &run_id, &ran);
}
