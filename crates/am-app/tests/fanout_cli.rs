//! Epic 3 story 14 at the CLI (AD-8, AD-15, AD-20, AD-40; DR-245; owner
//! answers 2026-12-02, Q1 to Q3; D11, D14; plan C1 to C5):
//!
//! - `agentic validate` over the Company A sample prints no fan-out
//!   warning, and `agentic run` of its update workflow (a fan-out of four
//!   seats declaring the sample's table, no fan-in) is no longer refused:
//!   every branch runs (ids read from `fixtures/templates/sample.json`,
//!   AD-23);
//! - on a written project (`fanned`: `spread` over `alpha`, `beta` and
//!   `gamma`, then the fan-in `gather` on `lead`, `on_branch_failure:
//!   ask`), `agentic gate` lists the fan-in Question and takes its choices
//!   by their ids: `continue_with_finished` runs the fan-in on the finished
//!   branches; `retry_branches` re-runs only the failed branch;
//! - `agentic stop` mid fan-out ends every branch within one second (a
//!   child of this test binary runs `agentic run`; macOS only, as 3.11's
//!   signal tests);
//! - a kill mid fan-out, then `agentic resume`, completes the run.
//!
//! Every model is am-testkit's `FakeLlm`, one per model id (one per seat),
//! behind the `fixed` providers. No network, no real model. Written before
//! the run graph exists (tester, 2026-12-02).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{GateContext, RunContext, StopContext, gate, stop};
use am_app::runtime::Places;
use am_config::ModelRef;
use am_domain::{InboxKind, LlmProvider, ProviderError, QuestionChoice, RuntimeLayout};
use am_engine::limits::ExecLimits;
use am_store::{InboxItemRow, Reader, StepRow};
use am_testkit::crash::CrashChild;
use am_testkit::{FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use first_load::run;

const CLOCK: &str = "2026-12-02T09:00:00Z";
const HOME: &str = "AM_APP_FANOUT_CHILD_HOME";
const ROOT: &str = "AM_APP_FANOUT_CHILD_ROOT";
const MARKER: &str = "AM_APP_FANOUT_CHILD_MARKER";
const WITHIN: Duration = Duration::from_secs(60);
const BRANCHES: [&str; 3] = ["alpha", "beta", "gamma"];
const GATHERED: &str = "The branches agree.";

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

    fn run_id(&self) -> String {
        let line = self
            .out
            .lines()
            .find(|l| l.starts_with("run "))
            .unwrap_or_else(|| panic!("no run line: {}", self.all()));
        line.split_whitespace().nth(1).unwrap().to_string()
    }
}

fn ran_of(code: i32, out: Vec<u8>, err: Vec<u8>) -> Ran {
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

fn texts(turns: &[&str]) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(
        turns.iter().map(|t| ScriptedTurn::text(*t)).collect(),
    ))
}

fn failing() -> ScriptedTurn {
    ScriptedTurn::fail(ProviderError::Http {
        status: 400,
        body: "bad request".into(),
        retry_after_ms: None,
    })
}

/// The model of seat `seat` in [`fanned`]: `example-<seat>`.
fn model_of(seat: &str) -> String {
    format!("example-{seat}")
}

/// Providers that serve each model id with its own `FakeLlm`.
fn by_model(models: Vec<(String, Arc<FakeLlm>)>) -> am_app::cli::Providers {
    Arc::new(move |m: &ModelRef| {
        models
            .iter()
            .find(|(id, _)| *id == m.model)
            .map(|(_, l)| l.clone() as Arc<dyn LlmProvider>)
            .ok_or_else(|| format!("no provider for {} {}", m.account, m.model))
    })
}

/// Providers that serve each Account with its own `FakeLlm`.
fn by_account(accounts: Vec<(&'static str, Arc<FakeLlm>)>) -> am_app::cli::Providers {
    Arc::new(move |m: &ModelRef| {
        accounts
            .iter()
            .find(|(id, _)| *id == m.account)
            .map(|(_, l)| l.clone() as Arc<dyn LlmProvider>)
            .ok_or_else(|| format!("no provider for {}", m.account))
    })
}

/// The models of `fanned`'s seats: the three branches, then `lead`.
fn seats_on(branches: [Arc<FakeLlm>; 3], lead: Arc<FakeLlm>) -> am_app::cli::Providers {
    let mut models: Vec<(String, Arc<FakeLlm>)> = BRANCHES
        .iter()
        .zip(branches)
        .map(|(s, l)| (model_of(s), l))
        .collect();
    models.push((model_of("lead"), lead));
    by_model(models)
}

fn run_ctx(places: &Places, providers: am_app::cli::Providers) -> RunContext {
    RunContext {
        places: places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(providers),
        clock: am_testkit::FakeClock::at(CLOCK),
        limits: ExecLimits::new(),
        raw_stream: None,
    }
}

fn project_args(root: &Path) -> Vec<String> {
    vec!["--project".to_string(), root.to_string_lossy().into_owned()]
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A written project: team `core`; seats `alpha`, `beta`, `gamma` and
/// `lead`, each on its own model of `local-lmstudio`; workflow `fanned`.
fn fanned(env: &Env) -> PathBuf {
    let root = env.dir.path().join("projects").join("fanned");
    write(
        &root,
        "company.yaml",
        "schema_version: 2\nname: Fanned\ndescription: A synthetic fan-out project (epic 3 story 14).\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n",
    );
    for seat in BRANCHES.iter().chain(["lead"].iter()) {
        write(
            &root,
            &format!("seats/{seat}.md"),
            &format!(
                "---\nschema_version: 2\nname: {seat}\nrole: Analyst\nteam: core\nmodel:\n  account: local-lmstudio\n  model: {}\n---\nDo your share of the work.\n",
                model_of(seat)
            ),
        );
    }
    write(
        &root,
        "workflows/fanned.yaml",
        "schema_version: 2\nname: Fanned\nteam: core\nsteps:\n  - id: spread\n    seats:\n      - alpha\n      - beta\n      - gamma\n    instruction: Work on your share.\n  - id: gather\n    seat: lead\n    instruction: Gather the branch outputs.\n    join:\n      from: spread\n      wait: all\n      on_branch_failure: ask\n",
    );
    root.canonicalize().unwrap()
}

impl Env {
    async fn run(&self, root: &Path, workflow: &str, p: am_app::cli::Providers) -> Ran {
        let mut argv = vec![workflow.to_string()];
        argv.extend(project_args(root));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv, run_ctx(&self.places, p), &mut out, &mut err).await;
        ran_of(code, out, err)
    }

    async fn resume(&self, root: &Path, p: am_app::cli::Providers) -> Ran {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::cli::resume(
            &project_args(root),
            run_ctx(&self.places, p),
            &mut out,
            &mut err,
        )
        .await;
        ran_of(code, out, err)
    }

    async fn gate(&self, root: &Path, term: &FakeTerminal, p: am_app::cli::Providers) -> Ran {
        let ctx = GateContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            providers: am_app::cli::fixed(p),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: ExecLimits::new(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = gate(&project_args(root), ctx, &mut out, &mut err).await;
        ran_of(code, out, err)
    }

    fn stop(&self, root: &Path) -> Ran {
        let ctx = StopContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = stop(&project_args(root), ctx, &mut out, &mut err);
        ran_of(code, out, err)
    }

    fn layout(&self, root: &Path) -> RuntimeLayout {
        let id = am_config::read_company(root).unwrap().project_id.unwrap();
        self.places.base.project(&id)
    }

    fn reader(&self, root: &Path) -> Reader {
        Reader::open(&self.layout(root).state_db()).unwrap()
    }

    fn steps(&self, root: &Path, run: &str) -> Vec<StepRow> {
        self.reader(root).steps(run).unwrap()
    }

    fn items(&self, root: &Path, run: &str) -> Vec<InboxItemRow> {
        self.reader(root).inbox_items(run).unwrap()
    }

    /// `agentic run fanned` in a child of this test binary, whose branch
    /// calls stream one delta and hang (the marker is written once one
    /// hangs).
    fn child_run(&self, root: &Path) -> (CrashChild, PathBuf) {
        let marker = self.dir.path().join("hung");
        let child = CrashChild::spawn(
            "child_entry",
            &[
                (HOME, self.home.to_string_lossy().into_owned()),
                (ROOT, root.to_string_lossy().into_owned()),
                (MARKER, marker.to_string_lossy().into_owned()),
            ],
        );
        (child, marker)
    }
}

fn branch_of<'a>(steps: &'a [StepRow], seat: &str) -> Vec<&'a StepRow> {
    let mut v: Vec<&StepRow> = steps
        .iter()
        .filter(|s| s.step_key == "spread" && s.branch_key.as_deref() == Some(seat))
        .collect();
    v.sort_by_key(|s| s.attempt);
    v
}

fn wait_for(path: &Path, child: &mut CrashChild) {
    let started = std::time::Instant::now();
    while !path.exists() {
        assert!(
            child.is_alive() || path.exists(),
            "the child ended before it hung"
        );
        assert!(started.elapsed() < WITHIN, "the child never hung");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Runs only inside the re-executed child; a no-op in a normal test run:
/// `agentic run fanned` whose every branch call streams one delta, writes
/// the marker and hangs until cancelled.
#[test]
fn child_entry() {
    let Ok(home) = std::env::var(HOME) else {
        return;
    };
    let root = PathBuf::from(std::env::var(ROOT).unwrap());
    let marker = PathBuf::from(std::env::var(MARKER).unwrap());
    let places = places_of(Path::new(&home));
    let hanging = |m: &Path| {
        Arc::new(FakeLlm::new(vec![
            ScriptedTurn::text("never finished").hang_after(1, m),
        ]))
    };
    let providers = seats_on(
        [hanging(&marker), hanging(&marker), hanging(&marker)],
        texts(&["never"]),
    );
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (code, out, err) = rt.block_on(async {
        let mut argv = vec!["fanned".to_string()];
        argv.extend(project_args(&root));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv, run_ctx(&places, providers), &mut out, &mut err).await;
        (code, out, err)
    });
    let text = format!(
        "{code}\n{}\n--err--\n{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    std::fs::write(marker.with_extension("done"), text).unwrap();
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

// ------------------------------------------------------------ C1

/// C1 (D11; matrix rows 15 and 19): `agentic validate --template` over the
/// Company A sample exits 0 with no warning (none naming story 3.14), and
/// `agentic run` of its update workflow is no longer refused: exit 0, `run
/// <id> succeeded`, one succeeded branch per seat of the update step (in
/// the sample's order), and nothing in the output names story 3.14. (Its
/// ids are found from the sample's files, never spelled here.)
#[tokio::test]
async fn agentic_run_of_f2_update_is_no_longer_refused_and_validate_prints_no_fan_out_warning() {
    // The one sample under templates/samples/ (its ids stay out of
    // crates/, AD-23): its update workflow is the one whose last step is a
    // fan-out declaring a table.
    let samples: Vec<PathBuf> = std::fs::read_dir(repo().join("templates/samples"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("company.yaml").is_file())
        .collect();
    assert_eq!(samples.len(), 1, "{samples:?}");
    let sample = samples[0].clone();
    let loaded = am_config::load(&sample).unwrap();
    let snap = loaded.snapshot.expect("the sample loads");
    let (update, seats) = snap
        .workflows()
        .iter()
        .find_map(|(id, w)| {
            w.steps
                .last()
                .filter(|s| s.fan_out && s.table.is_some())
                .map(|s| (id.clone(), s.seats.clone()))
        })
        .expect("the update workflow: a last fan-out step with a table");
    let env = env();
    let root = env.dir.path().join("projects").join("sample");
    am_testkit::copy_tree(&sample, &root);
    let root = root.canonicalize().unwrap();

    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::validate(
        &[
            "--template".to_string(),
            root.to_string_lossy().into_owned(),
        ],
        &mut out,
        &mut err,
    );
    let out = String::from_utf8(out).unwrap();
    assert_eq!(code, 0, "{out}{}", String::from_utf8_lossy(&err));
    assert!(!out.contains(": warning: "), "no warning: {out}");
    assert!(!out.contains("3.14"), "{out}");

    let ran = env
        .run(
            &root,
            &update,
            by_account(vec![
                ("local-ollama", texts(&["Your share is processed."])),
                ("local-lmstudio", texts(&["Your share is processed."])),
            ]),
        )
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(!ran.all().contains("3.14"), "{}", ran.all());
    let run_id = ran.run_id();
    assert!(
        ran.out
            .lines()
            .any(|l| l == format!("run {run_id} succeeded")),
        "{}",
        ran.all()
    );
    let steps = env.steps(&root, &run_id);
    let branches: Vec<String> = steps.iter().filter_map(|s| s.branch_key.clone()).collect();
    assert_eq!(branches, seats, "one branch per seat, in order: {steps:#?}");
    assert!(steps.iter().all(|s| s.status == "succeeded"), "{steps:#?}");
}

// ------------------------------------------------------------ C2, C3

/// C2 (row 10): `beta` fails, `alpha` and `gamma` answer: `agentic run
/// fanned` waits (exit 0, `waiting_human`) on the fan-in Question, which it
/// names. `agentic gate` shows it with its three choices, takes `answer`,
/// `continue_with_finished` and an empty note, and goes on in the
/// foreground: `run <id> succeeded`; `lead`'s model is called once, no
/// branch again; the item records the choice and the person.
#[tokio::test]
async fn agentic_gate_answers_a_fan_in_question_continue_and_the_run_goes_on() {
    let env = env();
    let root = fanned(&env);
    let alpha = texts(&["alpha's finding"]);
    let beta = Arc::new(FakeLlm::new(vec![failing()]));
    let gamma = texts(&["gamma's finding"]);
    let lead = texts(&[GATHERED]);
    let providers = || seats_on([alpha.clone(), beta.clone(), gamma.clone()], lead.clone());

    let ran = env.run(&root, "fanned", providers()).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.out.contains("waiting_human"), "{}", ran.all());
    let run_id = ran.run_id();
    let items = env.items(&root, &run_id);
    let q: Vec<&InboxItemRow> = items
        .iter()
        .filter(|i| i.kind == InboxKind::Question)
        .collect();
    assert_eq!(q.len(), 1, "{items:#?}");
    assert!(
        ran.all().contains(&q[0].id),
        "the run names the item: {}",
        ran.all()
    );
    assert_eq!(lead.calls(), 0);

    let t = FakeTerminal::new();
    t.line("answer");
    t.line("continue_with_finished");
    t.line("");
    let ran = env.gate(&root, &t, providers()).await;

    assert_eq!(ran.code, 0, "{}\n{}", ran.all(), t.shown());
    assert!(
        ran.out
            .lines()
            .any(|l| l == format!("run {run_id} succeeded")),
        "{}",
        ran.all()
    );
    let shown = t.shown();
    for id in ["continue_with_finished", "retry_branches", "fail_run"] {
        assert!(shown.contains(id), "the choice {id} is offered: {shown}");
    }
    assert_eq!(
        (alpha.calls(), beta.calls(), gamma.calls(), lead.calls()),
        (1, 1, 1, 1)
    );
    let row = env.reader(&root).inbox_item(&q[0].id).unwrap().unwrap();
    assert_eq!(row.choice, Some(QuestionChoice::ContinueWithFinished));
    assert!(row.resolved_by.is_some());
    let steps = env.steps(&root, &run_id);
    assert_eq!(branch_of(&steps, "beta").len(), 1, "no branch re-runs");
}

/// C3 (row 11; owner Q1): `agentic gate` with `retry_branches`: only
/// `beta` runs again (attempt 2, which its model now answers); `alpha` and
/// `gamma` keep their one attempt and call; the fan-in then runs and the
/// run succeeds.
#[tokio::test]
async fn agentic_gate_retry_re_runs_only_the_failed_branch() {
    let env = env();
    let root = fanned(&env);
    let alpha = texts(&["alpha's finding"]);
    let beta = Arc::new(FakeLlm::new(vec![
        failing(),
        ScriptedTurn::text("beta's finding"),
    ]));
    let gamma = texts(&["gamma's finding"]);
    let lead = texts(&[GATHERED]);
    let providers = || seats_on([alpha.clone(), beta.clone(), gamma.clone()], lead.clone());
    let ran = env.run(&root, "fanned", providers()).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let run_id = ran.run_id();

    let t = FakeTerminal::new();
    t.line("answer");
    t.line("retry_branches");
    t.line("");
    let ran = env.gate(&root, &t, providers()).await;

    assert_eq!(ran.code, 0, "{}\n{}", ran.all(), t.shown());
    assert!(
        ran.out
            .lines()
            .any(|l| l == format!("run {run_id} succeeded")),
        "{}",
        ran.all()
    );
    assert_eq!(
        (alpha.calls(), beta.calls(), gamma.calls(), lead.calls()),
        (1, 2, 1, 1)
    );
    let steps = env.steps(&root, &run_id);
    assert_eq!(branch_of(&steps, "alpha").len(), 1);
    assert_eq!(branch_of(&steps, "gamma").len(), 1);
    let beta_rows = branch_of(&steps, "beta");
    assert_eq!(beta_rows.len(), 2);
    assert_eq!(beta_rows[1].status, "succeeded");
}

// ------------------------------------------------------------ C4, C5

/// C4 (row 25; DR-245): `agentic stop` while `agentic run fanned` (a child
/// process) has a branch call streaming: stop prints `run <id> cancelled`
/// and exits 0; every branch and the fan-in are `cancelled`, the last
/// within one second of the stop; no reservation is open; the child's run
/// says where it stopped and exits 1.
// AD-47: the stop watcher and the signal are macOS only (3.11's rule).
#[cfg(target_os = "macos")]
#[tokio::test]
async fn agentic_stop_mid_fan_out_cancels_every_branch_within_one_second() {
    let env = env();
    let root = fanned(&env);
    let (mut child, marker) = env.child_run(&root);
    wait_for(&marker, &mut child);
    let run_id = {
        let runs = env.reader(&root).unfinished_runs().unwrap();
        assert_eq!(runs.len(), 1, "{runs:#?}");
        runs[0].id.clone()
    };

    let t0 = jiff::Timestamp::now();
    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped
            .out
            .lines()
            .any(|l| l.trim() == format!("run {run_id} cancelled")),
        "{}",
        stopped.all()
    );
    let reader = env.reader(&root);
    assert_eq!(reader.run(&run_id).unwrap().unwrap().status, "cancelled");
    let steps = reader.steps(&run_id).unwrap();
    for seat in BRANCHES {
        let b = branch_of(&steps, seat);
        assert_eq!(b.len(), 1, "{seat}");
        assert!(
            b[0].status == "cancelled" || (b[0].status == "queued" && b[0].started_at.is_none()),
            "{seat}: cancelled, or still queued and never started: {:#?}",
            b[0]
        );
        if let Some(done) = b[0].finished_at.as_deref() {
            let at: jiff::Timestamp = done.parse().unwrap();
            assert!(
                at.duration_since(t0) < jiff::SignedDuration::from_secs(1),
                "{seat} ended within 1 s"
            );
        }
    }
    let gather = steps.iter().find(|s| s.step_key == "gather").unwrap();
    assert_eq!(gather.status, "cancelled");
    let calls = reader.calls_for_run(&run_id).unwrap();
    assert!(calls.iter().all(|c| c.settled), "{calls:#?}");
    let ledger = reader.ledger_for_run(&run_id).unwrap();
    assert!(ledger.iter().all(|l| l.state != "reserved"), "{ledger:#?}");
    let status = child.wait_exit(Duration::from_secs(10));
    assert!(status.is_some(), "the child ended");
    let done = std::fs::read_to_string(marker.with_extension("done")).unwrap();
    assert!(done.starts_with("1\n"), "{done}");
    assert!(done.contains(&format!("run {run_id} cancelled")), "{done}");
}

/// C5 (rows 28 and 29): `agentic run fanned` in a child, SIGKILLed while a
/// branch call streams; `agentic resume` then completes the run: exit 0,
/// `run <id> succeeded`, every branch succeeded with one attempt, the fan-in
/// read all three, and no reservation is open.
#[tokio::test]
async fn kill_mid_fan_out_then_agentic_resume_completes() {
    let env = env();
    let root = fanned(&env);
    let (mut child, marker) = env.child_run(&root);
    child.kill_when(&marker, WITHIN);
    let run_id = {
        let runs = env.reader(&root).unfinished_runs().unwrap();
        assert_eq!(runs.len(), 1, "{runs:#?}");
        runs[0].id.clone()
    };
    let lead = texts(&[GATHERED]);
    let providers = seats_on(
        [
            texts(&["alpha's finding"]),
            texts(&["beta's finding"]),
            texts(&["gamma's finding"]),
        ],
        lead.clone(),
    );

    let ran = env.resume(&root, providers).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(
        ran.out
            .lines()
            .any(|l| l == format!("run {run_id} succeeded")),
        "{}",
        ran.all()
    );
    let steps = env.steps(&root, &run_id);
    for seat in BRANCHES {
        let b = branch_of(&steps, seat);
        assert_eq!(b.len(), 1, "{seat}: one attempt");
        assert_eq!(b[0].status, "succeeded", "{seat}");
    }
    assert_eq!(lead.calls(), 1);
    let reader = env.reader(&root);
    assert!(
        reader
            .calls_for_run(&run_id)
            .unwrap()
            .iter()
            .all(|c| c.settled)
    );
    assert!(
        reader
            .ledger_for_run(&run_id)
            .unwrap()
            .iter()
            .all(|l| l.state != "reserved")
    );
}

// ------------------------------------------------------------ review round 2 (item 5)
//
// Manager triage 2026-12-02, round 2 (the plan's "Round 2"): written
// before the fix and seen failing (the plan's "Round 2 red run").

/// The calls of `alpha`, `beta`, `gamma` and `lead`, in that order.
type Calls = (usize, usize, usize, usize);

/// Round 2, item 5 (owner Q1: Retry re-checks config when pressed; AD-16):
/// the project's config changes after `agentic gate` loaded and checked the
/// run's plan (here while its providers are built, after the pin check)
/// and before the Retry is applied. The Retry is re-checked on the
/// project's config as it is just before `RetryBranches`, not on the hash
/// loaded with the plan: it is refused and nothing changes: no branch is
/// retried, no model is called again, the fan-in still waits on its
/// Question and the answer stays unapplied.
#[tokio::test]
async fn a_retry_applied_after_the_project_config_changed_is_refused_and_nothing_changes() {
    let env = env();
    let root = fanned(&env);
    let alpha = texts(&["alpha's finding"]);
    let beta = Arc::new(FakeLlm::new(vec![
        failing(),
        ScriptedTurn::text("beta's finding"),
    ]));
    let gamma = texts(&["gamma's finding"]);
    let lead = texts(&[GATHERED]);
    let providers = || seats_on([alpha.clone(), beta.clone(), gamma.clone()], lead.clone());
    let ran = env.run(&root, "fanned", providers()).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let run_id = ran.run_id();
    let item = env
        .items(&root, &run_id)
        .into_iter()
        .find(|i| i.kind == InboxKind::Question)
        .expect("the fan-in Question");

    // The first provider the gate builds changes the project's config:
    // after the gate read the snapshot and checked it against the pin.
    let inner = providers();
    let changed_root = root.clone();
    let calls_then: Arc<std::sync::Mutex<Option<Calls>>> = Arc::new(std::sync::Mutex::new(None));
    let seen = calls_then.clone();
    let (a, b, g, l) = (alpha.clone(), beta.clone(), gamma.clone(), lead.clone());
    let changing: am_app::cli::Providers = Arc::new(move |m: &ModelRef| {
        let mut then = seen.lock().unwrap();
        if then.is_none() {
            *then = Some((a.calls(), b.calls(), g.calls(), l.calls()));
            write(
                &changed_root,
                "seats/lead.md",
                &format!(
                    "---\nschema_version: 2\nname: lead\nrole: Analyst\nteam: core\nmodel:\n  account: local-lmstudio\n  model: {}\n---\nGather the work, changed after the gate loaded its plan.\n",
                    model_of("lead")
                ),
            );
        }
        inner(m)
    });
    let t = FakeTerminal::new();
    t.line("answer");
    t.line("retry_branches");
    t.line("");
    let ran = env.gate(&root, &t, changing).await;

    assert_eq!(
        *calls_then.lock().unwrap(),
        Some((1, 1, 1, 0)),
        "the config changed before the Retry's calls: {}",
        ran.all()
    );
    let steps = env.steps(&root, &run_id);
    assert_eq!(
        branch_of(&steps, "beta").len(),
        1,
        "no branch is retried: {}\n{}",
        ran.all(),
        t.shown()
    );
    assert_eq!(
        (alpha.calls(), beta.calls(), gamma.calls(), lead.calls()),
        (1, 1, 1, 0),
        "no model is called again"
    );
    let gather = steps
        .iter()
        .filter(|s| s.step_key == "gather")
        .max_by_key(|s| s.attempt)
        .unwrap();
    assert_eq!(gather.status, "waiting_human", "{}", ran.all());
    let q = env
        .items(&root, &run_id)
        .into_iter()
        .find(|i| i.id == item.id)
        .unwrap();
    assert_eq!(q.choice, Some(QuestionChoice::RetryBranches));
    assert_eq!(q.closed, None, "the answer stays unapplied");
}
