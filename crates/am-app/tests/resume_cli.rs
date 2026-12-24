//! Epic 3 story 9 at the CLI (AD-8, AD-9, AD-15, AD-16, AD-19, AD-20; owner
//! answers of 2026-12-01: Q1 to Q6 as recommended; the owner's five points):
//! `agentic resume [--project <folder>]` on an interactive terminal resumes
//! every interrupted run in the foreground, then starts the queued runs the
//! dead process would have started; `agentic status` shows each resume's
//! record and names an interrupted run; `agentic stop` cancels one (Q6);
//! `agentic run` queues behind one and names it.
//!
//! On stream copies of `fixtures/projects/resume` (`relay`: `draft`
//! writes one row with `table_write`, then answers; `check` is one turn)
//! and `fixtures/projects/hand-offs` (`gated`), every model on
//! `local-lmstudio` behind am-testkit's `FakeLlm` and the `fixed`
//! providers, with `FakeTerminal`. A kill is a child process re-executed
//! from this test binary ([`child_entry`], which runs the same
//! `am_app::cli::run` or `resume` the binary runs) and SIGKILLed while its
//! call streams; the shipped `agentic` wires no fake model, so only AC8
//! runs the real binary.
//!
//! What these tests pin (tester, 2026-12-01; the plan's Code Map):
//!
//! ```text
//! am_app::cli::resume(args: &[String], ctx: RunContext, out, err).await -> i32
//!     args: [--project <folder>]; exit codes as `agentic run`'s
//!     prints, per resumed run: `Resumed after restart · lost N in-flight
//!     call(s) (<amount>)` or `Resumed after restart · nothing lost`, then
//!     `run <id> <status>`; then a `run <id> <status>` line per queued run
//!     it starts
//! ScriptedTurn::text(..).hang_after(n: usize, marker: &Path)
//!     streams n deltas, writes the marker, then waits until cancelled
//! am_testkit::crash::CrashChild::spawn(test, env) / kill_when(marker, within)
//! ```
//!
//! No network, no real model. Written before resume exists (tester,
//! 2026-12-01).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

#[path = "support/account_desk.rs"]
mod account_desk;
#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{RunContext, StopContext, status, stop};
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_config::ModelRef;
use am_domain::{Decision, HumanActor, InboxKind, LlmProvider, REVIEWER_HAT, RuntimeLayout};
use am_engine::limits::ExecLimits;
use am_store::{Reader, RunRow};
use am_testkit::crash::CrashChild;
use am_testkit::{FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use first_load::run;

const CLOCK: &str = "2026-12-01T09:00:00Z";
const HOME: &str = "AM_APP_RESUME_CHILD_HOME";
const ROOT: &str = "AM_APP_RESUME_CHILD_ROOT";
const MARKER: &str = "AM_APP_RESUME_CHILD_MARKER";
const MODE: &str = "AM_APP_RESUME_CHILD_MODE";
const WORKFLOW: &str = "AM_APP_RESUME_CHILD_WORKFLOW";
const WITHIN: Duration = Duration::from_secs(60);
const RECORD: &str = "Resumed after restart";
const INSERT: &str = r#"{"table":"entries","data":{"ref":"r-1","title":"one"}}"#;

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

    /// The `run <id> …` lines' words.
    fn run_lines(&self) -> Vec<Vec<String>> {
        self.out
            .lines()
            .filter(|l| l.starts_with("run "))
            .map(|l| l.split_whitespace().map(str::to_string).collect())
            .collect()
    }

    fn says_run(&self, id: &str, status: &str) -> bool {
        self.out.lines().any(|l| l == format!("run {id} {status}"))
    }
}

fn scripted(turns: Vec<ScriptedTurn>) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(turns))
}

fn texts(turns: &[&str]) -> Arc<FakeLlm> {
    scripted(turns.iter().map(|t| ScriptedTurn::text(*t)).collect())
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
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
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

    fn layout(&self, root: &Path) -> RuntimeLayout {
        let id = am_config::read_company(root).unwrap().project_id.unwrap();
        self.places.base.project(&id)
    }

    fn db(&self, root: &Path) -> PathBuf {
        self.layout(root).state_db()
    }

    fn reader(&self, root: &Path) -> Reader {
        Reader::open(&self.db(root)).unwrap()
    }

    fn run_row(&self, root: &Path, id: &str) -> RunRow {
        self.reader(root).run(id).unwrap().unwrap()
    }

    /// The one unfinished, not queued run.
    fn interrupted(&self, root: &Path) -> String {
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

    /// `agentic <mode> <workflow>` in a child process on `root`, SIGKILLed
    /// while its call `n` streams (after one delta). `mode` is `run` or
    /// `resume`.
    fn kill_mid_stream(&self, root: &Path, workflow: &str, mode: &str, n: usize) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n_marker = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let marker = self.dir.path().join(format!("hold-{n_marker}"));
        let mut child = CrashChild::spawn(
            "child_entry",
            &[
                (HOME, self.home.to_string_lossy().into_owned()),
                (ROOT, root.to_string_lossy().into_owned()),
                (MARKER, marker.to_string_lossy().into_owned()),
                (MODE, format!("{mode}:{n}")),
                (WORKFLOW, workflow.to_string()),
            ],
        );
        child.kill_when(&marker, WITHIN);
    }

    /// The lines of `agentic status` from run `id`'s line to the next run's.
    fn block(&self, root: &Path, id: &str) -> Vec<String> {
        let shown = self.status(root);
        assert_eq!(shown.code, 0, "{}", shown.all());
        let ids: Vec<String> = self
            .reader(root)
            .runs()
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        let lines: Vec<&str> = shown.out.lines().collect();
        let start = lines
            .iter()
            .position(|l| l.starts_with(id))
            .unwrap_or_else(|| panic!("no line for {id}: {}", shown.out));
        let end = lines[start + 1..]
            .iter()
            .position(|l| {
                ids.iter()
                    .any(|other| other != id && l.starts_with(other.as_str()))
            })
            .map(|i| start + 1 + i)
            .unwrap_or(lines.len());
        lines[start..end].iter().map(|l| l.to_string()).collect()
    }
}

/// Runs only inside the re-executed child; a no-op in a normal test run.
/// Mode `run:<n>`: `agentic run <workflow>` whose call n hangs after one
/// delta (`draft` asks for `table_write` on call 1 of `relay`). Mode
/// `resume:<n>`: `agentic resume` whose call n so hangs.
#[test]
fn child_entry() {
    let Ok(home) = std::env::var(HOME) else {
        return;
    };
    let root = PathBuf::from(std::env::var(ROOT).unwrap());
    let marker = PathBuf::from(std::env::var(MARKER).unwrap());
    let workflow = std::env::var(WORKFLOW).unwrap();
    let mode = std::env::var(MODE).unwrap();
    let (what, n) = mode.split_once(':').unwrap();
    let n: usize = n.parse().unwrap();
    let mut turns: Vec<ScriptedTurn> = Vec::new();
    for i in 1..n {
        turns.push(if workflow == "relay" && what == "run" && i == 1 {
            ScriptedTurn::text("recording").tool_call("table_write", INSERT)
        } else {
            ScriptedTurn::text(format!("answer {i}"))
        });
    }
    turns.push(ScriptedTurn::text("never finished").hang_after(1, &marker));
    let llm = scripted(turns);
    let places = places_of(Path::new(&home));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let code = rt.block_on(async {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        match what {
            "run" => {
                let mut argv = vec![workflow.clone()];
                argv.extend(project_args(&root));
                run(&argv, context(&places, &llm), &mut out, &mut err).await
            }
            _ => {
                am_app::cli::resume(
                    &project_args(&root),
                    context(&places, &llm),
                    &mut out,
                    &mut err,
                )
                .await
            }
        }
    });
    println!("child ended: {code}");
}

/// `relay` killed while `draft`'s second turn streams: its run id.
async fn killed_two_step(env: &Env, root: &Path) -> String {
    env.kill_mid_stream(root, "relay", "run", 2);
    env.interrupted(root)
}

/// What `relay` answers after a kill in `draft`'s second turn.
fn rest_of_two_step() -> Arc<FakeLlm> {
    texts(&["Recorded r-1.", "Checked."])
}

// ------------------------------------------------------------ AC2

/// AC2 (outermost surface): `agentic run relay` killed while `draft`'s
/// second turn streams; `agentic resume` takes the dead process's lock over,
/// prints `Resumed after restart · lost 1 in-flight call (<amount>)` and
/// `run <id> succeeded`; `agentic status` shows the same line under the run.
#[tokio::test]
async fn resume_after_a_kill_mid_stream_prints_the_record_and_succeeds() {
    let env = env();
    let root = env.copy_of("resume");
    let r1 = killed_two_step(&env, &root).await;
    let before = env.block(&root, &r1);
    assert!(
        before.iter().any(|l| l.contains("interrupted")
            && l.contains("agentic resume")
            && l.contains("agentic stop")),
        "status names the interrupted run: {before:#?}"
    );

    let llm = rest_of_two_step();
    let ran = env.resume(&root, &llm).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let record = ran
        .out
        .lines()
        .find(|l| l.starts_with(RECORD))
        .unwrap_or_else(|| panic!("the record line: {}", ran.all()));
    assert!(
        record.starts_with("Resumed after restart · lost 1 in-flight call (")
            && record.ends_with(')'),
        "{record}"
    );
    assert!(ran.says_run(&r1, "succeeded"), "{}", ran.all());
    assert_eq!(llm.calls(), 2, "draft's turn 2 again, then check");
    let block = env.block(&root, &r1);
    assert!(block.iter().any(|l| l.trim() == record), "{block:#?}");
    assert!(
        !block.iter().any(|l| l.contains("interrupted")),
        "{block:#?}"
    );
    assert_eq!(env.reader(&root).table_rows_of("entries").unwrap().len(), 1);
    assert_eq!(env.run_row(&root, &r1).status, "succeeded");
}

// ------------------------------------------------------------ AC9, P1

/// AC9 and matrix row 30 (P1): after a kill mid-stream and `agentic
/// resume`, every move into `queued` on that project's `state.db` is
/// refused in its trigger's words: from `running`, `waiting_human`,
/// `succeeded`, `failed`, `cancelled`, `looped_back` and a started
/// `waiting_branches`; the resumed attempt kept its row and moved only
/// `running → succeeded`.
#[tokio::test]
async fn guard_refuses_every_move_back_to_queued_after_resume() {
    let env = env();
    let root = env.copy_of("resume");
    let r1 = killed_two_step(&env, &root).await;
    let draft_at_kill = env.reader(&root).steps(&r1).unwrap().remove(0);
    assert_eq!(draft_at_kill.status, "running");
    let ran = env.resume(&root, &rest_of_two_step()).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let db = env.db(&root);
    let conn = rusqlite::Connection::open(&db).unwrap();

    for from in [
        "running",
        "waiting_human",
        "succeeded",
        "failed",
        "cancelled",
        "looped_back",
    ] {
        conn.execute_batch("BEGIN").unwrap();
        conn.execute(
            "UPDATE step_runs SET status = ?1 WHERE id = ?2",
            rusqlite::params![from, draft_at_kill.id],
        )
        .unwrap();
        let refused = conn.execute(
            "UPDATE step_runs SET status = 'queued' WHERE id = ?1",
            rusqlite::params![draft_at_kill.id],
        );
        conn.execute_batch("ROLLBACK").unwrap();
        let words = refused
            .expect_err(&format!("{from} → queued is refused"))
            .to_string();
        assert!(
            words.contains("an attempt never goes back to queued"),
            "{from}: {words}"
        );
    }
    conn.execute_batch("BEGIN").unwrap();
    conn.execute(
        "INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at) VALUES ('branch', ?1, 'check', 1, 2, 'queued', NULL, 0, '2026-12-01T09:00:00.000Z')",
        rusqlite::params![r1],
    )
    .unwrap();
    conn.execute(
        "UPDATE step_runs SET started_at = '2026-12-01T09:00:01.000Z' WHERE id = 'branch'",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE step_runs SET status = 'waiting_branches' WHERE id = 'branch'",
        [],
    )
    .unwrap();
    let refused = conn.execute(
        "UPDATE step_runs SET status = 'queued' WHERE id = 'branch'",
        [],
    );
    conn.execute_batch("ROLLBACK").unwrap();
    let words = refused.expect_err("a started waiting_branches").to_string();
    assert!(
        words.contains("only an attempt that never started goes back to queued"),
        "{words}"
    );

    let draft = env.reader(&root).steps(&r1).unwrap().remove(0);
    assert_eq!(draft.id, draft_at_kill.id, "the same row");
    assert_eq!(draft.attempt, 1);
    assert_eq!(draft.status, "succeeded");
    assert_eq!(draft.started_at, draft_at_kill.started_at);
    // Review round 2, R8: the status trail the audit holds for the
    // attempt (each step entry naming it, in order) is exactly its start
    // and its one move, `running → succeeded`: resume added no move.
    let mut audit = Vec::new();
    env.reader(&root).export_audit_jsonl(&mut audit).unwrap();
    let field = |line: &str, key: &str| -> Option<String> {
        let at = line.find(&format!("\"{key}\":\""))? + key.len() + 4;
        Some(line[at..].split('"').next()?.to_string())
    };
    let trail: Vec<String> = String::from_utf8(audit)
        .unwrap()
        .lines()
        .filter(|l| l.contains(&draft.id))
        .filter_map(|l| {
            let action = field(l, "action")?;
            if !action.contains("step.") {
                return None;
            }
            Some(match action.as_str() {
                "step.started" => "running".to_string(),
                "step.waiting" => "waiting_human".to_string(),
                "step.looped_back" => "looped_back".to_string(),
                other => field(l, "status").unwrap_or_else(|| format!("? {other}")),
            })
        })
        .collect();
    assert_eq!(
        trail,
        vec!["running".to_string(), "succeeded".to_string()],
        "the only moves of the resumed attempt"
    );
}

// ------------------------------------------------------------ AC10, P2

/// AC10 (P2) and review round 2, R1 and R8: killed mid-stream in `draft`'s
/// turn 2, then killed again during that turn's re-send by a second
/// `agentic resume`; the last `agentic resume` does not send turn 2 a third
/// time (Q2 holds per turn): the run fails in words. Each lost call is
/// settled once at its reservation, each re-send had its own new
/// reservation, each served try settled at its reserved terms from its own
/// usage (never compared with itself), and no ledger row is `reserved`.
#[tokio::test]
async fn a_lost_call_is_settled_once_and_its_resend_reserved_anew() {
    let env = env();
    let root = env.copy_of("resume");
    let r1 = killed_two_step(&env, &root).await;
    env.kill_mid_stream(&root, "relay", "resume", 1);

    let llm = rest_of_two_step();
    let ran = env.resume(&root, &llm).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.says_run(&r1, "failed"), "{}", ran.all());
    assert_eq!(llm.calls(), 0, "turn 2 is not sent a third time");
    let reader = env.reader(&root);
    let calls = reader.calls_for_run(&r1).unwrap();
    let ledger = reader.ledger_for_run(&r1).unwrap();
    assert_eq!(ledger.len(), calls.len(), "each try its own reservation");
    let lost: Vec<_> = calls.iter().filter(|c| c.status == "lost").collect();
    assert_eq!(lost.len(), 2, "{calls:#?}");
    assert!(lost.iter().all(|c| c.turn == Some(2)), "{calls:#?}");
    assert!(ledger.iter().all(|l| l.state == "settled"), "{ledger:#?}");
    for l in &ledger {
        let c = calls.iter().find(|c| c.id == l.model_call_id).unwrap();
        let (usd, company) = if c.status == "lost" || c.left_reason.is_some() {
            (l.reserved_micro_usd, l.reserved_micro_company)
        } else {
            served_at_terms(l, c)
        };
        assert_eq!(l.settled_micro_usd, Some(usd), "{c:?} {l:?}");
        assert_eq!(l.settled_micro_company, company, "{c:?} {l:?}");
    }
    let records = reader.resumes(&r1).unwrap();
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|r| r.lost.len() == 1));
}

/// What a served try settles at: its reserved terms (the ledger row's
/// prices and rate) applied to its own usage; a try that reported no usage
/// settles at its reservation only on this Mac, where both are 0 (AD-9).
fn served_at_terms(l: &am_store::LedgerRow, c: &am_store::CallRow) -> (i64, Option<i64>) {
    let local = l.local == Some(true);
    let (Some(input), Some(output)) = (c.input_tokens, c.output_tokens) else {
        assert!(
            local && l.reserved_micro_usd == 0,
            "a served try off this Mac keeps its usage: {c:?} {l:?}"
        );
        return (0, l.reserved_micro_company.map(|_| 0));
    };
    let price = am_domain::money::CallPrice {
        input_micro_usd_per_mtok: l.input_micro_usd_per_mtok.unwrap_or(0),
        output_micro_usd_per_mtok: l.output_micro_usd_per_mtok.unwrap_or(0),
        local,
    };
    let rate = am_domain::money::Rate {
        currency: l.currency.clone().unwrap_or_default(),
        company_micro_per_usd: l.company_micro_per_usd,
        snapshot: l.rate_snapshot.clone(),
        prices_updated: l.prices_updated.clone(),
    };
    let money = am_domain::money::cost(&price, &rate, input as u64, output as u64).unwrap();
    (
        money.usd_micro,
        l.reserved_micro_company.map(|_| money.company_micro),
    )
}

// ------------------------------------------------------------ AC11, P3

/// AC11 and row 33 (P3): a run that waits at its gate is not interrupted:
/// `agentic resume` leaves it, and the gate attempt has exactly one Review
/// item, still open.
#[tokio::test]
async fn an_open_item_comes_back_once() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let llm = texts(&["the version to review"]);
    let ran = env.run(&root, "gated", &llm).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let r1 = ran.run_lines()[0][1].clone();

    let resumed = env.resume(&root, &texts(&["never"])).await;

    assert_eq!(resumed.code, 0, "{}", resumed.all());
    assert!(
        !resumed.out.contains(RECORD),
        "nothing to resume: {}",
        resumed.all()
    );
    let items = env.reader(&root).inbox_items(&r1).unwrap();
    let reviews: Vec<_> = items
        .iter()
        .filter(|i| i.kind == InboxKind::Review)
        .collect();
    assert_eq!(reviews.len(), 1, "{items:#?}");
    assert_eq!(reviews[0].status, "open");
    assert!(env.reader(&root).resumes(&r1).unwrap().is_empty());
}

/// AC11 and row 34 (P3): killed while `draft` streams, so the gate attempt
/// is `queued`: `agentic resume` re-issues `draft`, the gate raises one
/// Review item, and a second `agentic resume` raises none.
#[tokio::test]
async fn a_queued_gate_raises_one_item() {
    let env = env();
    let root = env.copy_of("hand-offs");
    env.kill_mid_stream(&root, "gated", "run", 1);
    let r1 = env.interrupted(&root);

    let first = env.resume(&root, &texts(&["the version to review"])).await;
    let second = env.resume(&root, &texts(&["never"])).await;

    assert_eq!(first.code, 0, "{}", first.all());
    assert!(first.says_run(&r1, "waiting_human"), "{}", first.all());
    assert_eq!(second.code, 0, "{}", second.all());
    let items = env.reader(&root).inbox_items(&r1).unwrap();
    let reviews: Vec<_> = items
        .iter()
        .filter(|i| i.kind == InboxKind::Review)
        .collect();
    assert_eq!(reviews.len(), 1, "{items:#?}");
    assert_eq!(env.reader(&root).resumes(&r1).unwrap().len(), 1);
}

/// Waits `gated` at its gate and records `decision` on its Review item as
/// the API's resolve does (the store's Human-only resolve), not applied:
/// the run's id.
async fn decided(env: &Env, root: &Path, decision: Decision, note: Option<&str>) -> String {
    let ran = env
        .run(root, "gated", &texts(&["the version to review"]))
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let r1 = ran.run_lines()[0][1].clone();
    let item = env
        .reader(root)
        .inbox_items(&r1)
        .unwrap()
        .into_iter()
        .find(|i| i.kind == InboxKind::Review)
        .unwrap()
        .id;
    let (store, _) = am_store::open_runtime(&env.layout(root), "Test Mac".into()).unwrap();
    store
        .writer()
        .resolve_inbox_item(
            HumanActor::new("owner", REVIEWER_HAT),
            &item,
            decision,
            note.map(str::to_string),
        )
        .unwrap();
    r1
}

/// AC11 and row 35 (P3): an approve recorded through the API before the
/// kill is applied once by `agentic resume`; a second `agentic resume` finds
/// nothing to apply and changes nothing.
#[tokio::test]
async fn a_recorded_decision_is_applied_once() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let r1 = decided(&env, &root, Decision::Approve, None).await;

    let llm = texts(&["prepared"]);
    let first = env.resume(&root, &llm).await;
    let before = env.reader(&root).steps(&r1).unwrap();
    let second = env.resume(&root, &texts(&["never"])).await;

    assert_eq!(first.code, 0, "{}", first.all());
    assert!(first.says_run(&r1, "succeeded"), "{}", first.all());
    assert_eq!(llm.calls(), 1, "publish only");
    assert_eq!(second.code, 0, "{}", second.all());
    assert!(
        !second.out.contains(&r1),
        "nothing to apply: {}",
        second.all()
    );
    assert_eq!(env.reader(&root).steps(&r1).unwrap(), before);
    let mut audit = Vec::new();
    env.reader(&root).export_audit_jsonl(&mut audit).unwrap();
    let gate = before.iter().find(|s| s.step_key == "approve").unwrap();
    let applied = String::from_utf8(audit)
        .unwrap()
        .lines()
        .filter(|l| l.contains("\"action\":\"step.finished\"") && l.contains(&gate.id))
        .count();
    assert_eq!(applied, 1, "applied once");
}

// ------------------------------------------------------------ AC5

/// AC5 (DR-147): a return recorded through the API and not applied:
/// `agentic resume` applies it and drives the run to its next gate (the
/// producer's new attempt, then the gate waits again with a new Review).
#[tokio::test]
async fn a_gate_resolved_through_the_api_goes_on_after_resume() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let r1 = decided(&env, &root, Decision::Return, Some("Shorter, please.")).await;

    let llm = texts(&["the shorter version"]);
    let ran = env.resume(&root, &llm).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.says_run(&r1, "waiting_human"), "{}", ran.all());
    assert_eq!(llm.calls(), 1, "the returned draft once");
    let steps = env.reader(&root).steps(&r1).unwrap();
    assert!(
        steps
            .iter()
            .any(|s| s.step_key == "draft" && s.attempt == 2 && s.status == "succeeded"),
        "{steps:#?}"
    );
    let open: Vec<_> = env
        .reader(&root)
        .inbox_items(&r1)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == InboxKind::Review && i.status == "open")
        .collect();
    assert_eq!(open.len(), 1);
}

// ------------------------------------------------------------ AC4, rows 22 to 24

/// AC4 and rows 22 and 24 (DR-238): `agentic run relay` while R1 is
/// interrupted queues R2 (AD-19) and names R1 and both ways out; `agentic
/// resume` resumes R1 and, once it ends, starts R2 on the config as it is
/// then.
#[tokio::test]
async fn a_run_queued_behind_an_interrupted_run_starts_after_it_resumes() {
    let env = env();
    let root = env.copy_of("resume");
    let r1 = killed_two_step(&env, &root).await;

    let queued = env.run(&root, "relay", &texts(&["never"])).await;

    assert_eq!(queued.code, 0, "{}", queued.all());
    let w = &queued.run_lines()[0];
    let r2 = w[1].clone();
    assert_eq!(
        w.join(" "),
        format!("run {r2} queued behind run {r1}"),
        "{}",
        queued.all()
    );
    assert!(queued.all().contains("agentic resume"), "{}", queued.all());
    assert!(queued.all().contains("agentic stop"), "{}", queued.all());
    assert_eq!(env.run_row(&root, &r2).status, "queued");

    let llm = scripted(vec![
        ScriptedTurn::text("Recorded r-1."),
        ScriptedTurn::text("Checked."),
        ScriptedTurn::text("recording").tool_call(
            "table_write",
            r#"{"table":"entries","data":{"ref":"r-2","title":"two"}}"#,
        ),
        ScriptedTurn::text("Recorded r-2."),
        ScriptedTurn::text("Checked again."),
    ]);
    let ran = env.resume(&root, &llm).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.says_run(&r1, "succeeded"), "{}", ran.all());
    assert!(ran.says_run(&r2, "succeeded"), "{}", ran.all());
    let now = am_config::load(&root)
        .unwrap()
        .snapshot
        .unwrap()
        .hash()
        .to_string();
    assert_eq!(
        env.run_row(&root, &r2).config_hash.as_deref(),
        Some(now.as_str())
    );
    assert_eq!(llm.calls(), 5);
}

/// AC4 with the config changed and rows 19 and 22's refusal (AD-16): the
/// interrupted run is held in words naming both hashes and `agentic stop`;
/// nothing is written: its call stays open, the queued run stays queued and
/// no model is called. Exit 1.
#[tokio::test]
async fn a_changed_config_holds_the_interrupted_run_and_its_queue() {
    let env = env();
    let root = env.copy_of("resume");
    let r1 = killed_two_step(&env, &root).await;
    let queued = env.run(&root, "relay", &texts(&["never"])).await;
    let r2 = queued.run_lines()[0][1].clone();
    let pinned = env.run_row(&root, &r1).config_hash.unwrap();
    let path = root.join("workflows/relay.yaml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("Check what was recorded.", "Check it twice."),
    )
    .unwrap();
    let now = am_config::load(&root)
        .unwrap()
        .snapshot
        .unwrap()
        .hash()
        .to_string();
    let calls_before = env.reader(&root).calls_for_run(&r1).unwrap();

    let llm = texts(&["never"]);
    let ran = env.resume(&root, &llm).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.err.contains(&pinned),
        "names the pinned hash: {}",
        ran.all()
    );
    assert!(
        ran.err.contains(&now),
        "names the files' hash: {}",
        ran.all()
    );
    assert!(ran.err.contains("agentic stop"), "{}", ran.all());
    assert_eq!(llm.calls(), 0);
    assert_eq!(env.reader(&root).calls_for_run(&r1).unwrap(), calls_before);
    assert_eq!(env.run_row(&root, &r1).status, "running");
    assert_eq!(env.run_row(&root, &r2).status, "queued");
    assert!(env.reader(&root).resumes(&r1).unwrap().is_empty());
}

/// Row 23 (DR-238): R1 ended (here rejected and applied through the store,
/// as a dead process would have left it) and R2 still queued: `agentic
/// resume` starts R2.
#[tokio::test]
async fn a_queued_run_whose_active_run_ended_starts() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let first = env.run(&root, "gated", &texts(&["first draft"])).await;
    let r1 = first.run_lines()[0][1].clone();
    let second = env.run(&root, "gated", &texts(&["never"])).await;
    let r2 = second.run_lines()[0][1].clone();
    assert_eq!(env.run_row(&root, &r2).status, "queued");
    {
        let (store, _) = am_store::open_runtime(&env.layout(&root), "Test Mac".into()).unwrap();
        let item = store
            .reader()
            .unwrap()
            .inbox_items(&r1)
            .unwrap()
            .into_iter()
            .find(|i| i.kind == InboxKind::Review)
            .unwrap()
            .id;
        store
            .writer()
            .resolve_inbox_item(
                HumanActor::new("owner", REVIEWER_HAT),
                &item,
                Decision::Reject,
                None,
            )
            .unwrap();
        let reader = store.reader().unwrap();
        am_engine::gate::apply_resolution(&store.writer(), &reader, &item).unwrap();
    }
    assert_eq!(env.run_row(&root, &r1).status, "failed");

    let llm = texts(&["second draft"]);
    let ran = env.resume(&root, &llm).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.says_run(&r2, "waiting_human"), "{}", ran.all());
    assert_eq!(llm.calls(), 1);
}

// ------------------------------------------------------------ AC7, Q6

/// AC7 and row 25 (Q6): `agentic stop` on an interrupted run settles its
/// open call lost at its reservation, cancels its steps and the run, and
/// sends nothing; `agentic status` shows it cancelled.
#[tokio::test]
async fn stop_cancels_an_interrupted_run_and_sends_nothing() {
    let env = env();
    let root = env.copy_of("resume");
    let r1 = killed_two_step(&env, &root).await;
    let open: Vec<String> = env
        .reader(&root)
        .calls_for_run(&r1)
        .unwrap()
        .into_iter()
        .filter(|c| !c.settled)
        .map(|c| c.id)
        .collect();
    assert_eq!(open.len(), 1);

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped
            .out
            .lines()
            .any(|l| l.contains(&r1) && l.contains("cancelled")),
        "{}",
        stopped.all()
    );
    let reader = env.reader(&root);
    assert_eq!(reader.run(&r1).unwrap().unwrap().status, "cancelled");
    let call = reader
        .calls_for_run(&r1)
        .unwrap()
        .into_iter()
        .find(|c| c.id == open[0])
        .unwrap();
    assert_eq!(call.status, "lost");
    let l = reader
        .ledger_for_run(&r1)
        .unwrap()
        .into_iter()
        .find(|l| l.model_call_id == open[0])
        .unwrap();
    assert_eq!(l.settled_micro_usd, Some(l.reserved_micro_usd));
    assert!(
        reader
            .steps(&r1)
            .unwrap()
            .iter()
            .all(|s| s.status != "running")
    );
    assert_eq!(
        reader.calls_for_run(&r1).unwrap().len(),
        2,
        "nothing re-sent"
    );
    let resumed = env.resume(&root, &texts(&["never"])).await;
    assert!(
        !resumed.out.contains(&r1),
        "a cancelled run is not resumed: {}",
        resumed.all()
    );
}

// ------------------------------------------------------------ AC13, P5

/// AC13 and row 38 (P5): killed right after `table_write`'s transaction
/// committed (the kill lands in `draft`'s second call, after the write):
/// `agentic resume` does not repeat it: one row, one after-image.
#[tokio::test]
async fn a_committed_table_write_is_not_repeated() {
    let env = env();
    let root = env.copy_of("resume");
    let r1 = killed_two_step(&env, &root).await;
    let rows = env.reader(&root).table_rows_of("entries").unwrap();
    assert_eq!(rows.len(), 1, "the write committed before the kill");
    let history = env
        .reader(&root)
        .row_history_of("entries", &rows[0].row_id)
        .unwrap();
    assert_eq!(history.len(), 1);

    let ran = env.resume(&root, &rest_of_two_step()).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.says_run(&r1, "succeeded"), "{}", ran.all());
    let reader = env.reader(&root);
    let after = reader.table_rows_of("entries").unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].row_id, rows[0].row_id);
    assert_eq!(after[0].version, rows[0].version);
    assert_eq!(
        reader
            .row_history_of("entries", &rows[0].row_id)
            .unwrap()
            .len(),
        1
    );
}

// ------------------------------------------------------------ row 20

/// Row 20 (AD-15 *Key use*, DR-092): a run on this Mac's keyless Account,
/// killed in its call (here: the run's future dropped while the request
/// hangs, which leaves the journal as a kill does); the Accounts file then
/// changes (the Account is moved). `agentic resume` holds the run in words
/// naming the pinned and the current Accounts hashes; nothing is sent or
/// written. Exit 1.
#[tokio::test]
async fn a_changed_accounts_file_holds_the_run() {
    use account_desk::accounts;
    use am_app::cli::{AccountsContext, RunEgress};
    use am_domain::net::EgressDirectory;
    use am_domain::{AuditSink, EgressClient, SecretStore};
    use am_testkit::{FakeEgress, FakeResponse, FakeSecretStore};

    let env = env();
    let keychain = FakeSecretStore::new();
    let accounts_cmd = |args: Vec<&'static str>, typed: Vec<&'static str>| {
        let places = env.places.clone();
        let keychain = keychain.clone();
        async move {
            let term = FakeTerminal::new();
            for t in typed {
                term.line(t);
            }
            let factory: am_app::accounts::EgressFactory =
                Arc::new(|_d: Arc<dyn EgressDirectory>, _a: Arc<dyn AuditSink>| {
                    FakeEgress::new() as Arc<dyn EgressClient>
                });
            let ctx = AccountsContext {
                places,
                identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
                terminal: Box::new(term),
                secrets: keychain,
                egress: factory,
            };
            let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = accounts(&argv, ctx, &mut out, &mut err).await;
            assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
        }
    };
    accounts_cmd(
        vec![
            "add",
            "llama",
            "--provider",
            "openai-compatible",
            "--base-url",
            "http://127.0.0.1:8080/v1",
            "--no-key",
        ],
        vec!["llama"],
    )
    .await;
    let root = env.dir.path().join("projects").join("keyless");
    for (rel, text) in [
        (
            "company.yaml",
            "schema_version: 2\nname: Keyless\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n",
        ),
        (
            "seats/alpha.md",
            "---\nschema_version: 2\nname: Alpha\nrole: Writer\nteam: core\nmodel:\n  account: llama\n  model: small\n---\nAnswer in one line.\n",
        ),
        (
            "workflows/once.yaml",
            "schema_version: 2\nname: Once\nteam: core\nsteps:\n  - id: answer\n    seat: alpha\n    instruction: Say hello.\n",
        ),
    ] {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let root = root.canonicalize().unwrap();
    let egress = FakeEgress::new();
    egress.respond("127.0.0.1:8080", FakeResponse::json(200, "{}").hanging());
    let maker: RunEgress = {
        let egress = egress.clone();
        Arc::new(
            move |_d: Arc<dyn EgressDirectory>,
                  _s: Arc<dyn SecretStore>,
                  _a: Arc<dyn AuditSink>| { egress.clone() as Arc<dyn EgressClient> },
        )
    };
    let ctx = |maker: &RunEgress| RunContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::wired_providers(maker.clone()),
        clock: am_testkit::FakeClock::at(CLOCK),
        limits: ExecLimits::new(),
        raw_stream: None,
    };
    {
        let mut argv = vec!["once".to_string()];
        argv.extend(project_args(&root));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let running = run(&argv, ctx(&maker), &mut out, &mut err);
        tokio::select! {
            code = running => panic!("the run ended ({code}): {}", String::from_utf8_lossy(&err)),
            _ = async {
                while egress.requests().is_empty() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            } => {}
        }
    }
    let r1 = env.interrupted(&root);
    let pinned = env
        .run_row(&root, &r1)
        .accounts_sha256
        .expect("the run pinned the Accounts file");
    accounts_cmd(
        vec!["change", "llama", "--base-url", "http://127.0.0.1:8081/v1"],
        vec!["llama", "yes"],
    )
    .await;
    let now = {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(
            std::fs::read(env.places.user.accounts_file()).unwrap(),
        ))
    };
    assert_ne!(pinned, now);
    let sent = egress.requests().len();
    let calls_before = env.reader(&root).calls_for_run(&r1).unwrap();

    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::resume(&project_args(&root), ctx(&maker), &mut out, &mut err).await;
    let all = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );

    assert_eq!(code, 1, "{all}");
    assert!(
        all.contains(&pinned),
        "names the pinned Accounts hash: {all}"
    );
    assert!(all.contains(&now), "names the current Accounts hash: {all}");
    assert_eq!(egress.requests().len(), sent, "nothing sent");
    assert_eq!(env.reader(&root).calls_for_run(&r1).unwrap(), calls_before);
    assert!(env.reader(&root).resumes(&r1).unwrap().is_empty());
}

// ------------------------------------------- story 4.25, verify (7)

/// Story 4.25 (AD-19 *Per-call limit*): a `call_timeouts` edit after the run
/// was killed in its call holds the run: nothing is sent or written. The
/// hand edit also leaves the listed Account unconfirmed, which is refused
/// first, in those words.
#[tokio::test]
async fn an_edited_call_timeouts_holds_the_interrupted_run() {
    use account_desk::accounts;
    use am_app::cli::{AccountsContext, RunEgress};
    use am_domain::net::EgressDirectory;
    use am_domain::{AuditSink, EgressClient, SecretStore};
    use am_testkit::{FakeEgress, FakeResponse, FakeSecretStore};

    let env = env();
    let keychain = FakeSecretStore::new();
    let accounts_cmd = |args: Vec<&'static str>, typed: Vec<&'static str>| {
        let places = env.places.clone();
        let keychain = keychain.clone();
        async move {
            let term = FakeTerminal::new();
            for t in typed {
                term.line(t);
            }
            let factory: am_app::accounts::EgressFactory =
                Arc::new(|_d: Arc<dyn EgressDirectory>, _a: Arc<dyn AuditSink>| {
                    FakeEgress::new() as Arc<dyn EgressClient>
                });
            let ctx = AccountsContext {
                places,
                identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
                terminal: Box::new(term),
                secrets: keychain,
                egress: factory,
            };
            let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = accounts(&argv, ctx, &mut out, &mut err).await;
            assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
        }
    };
    accounts_cmd(
        vec![
            "add",
            "llama",
            "--provider",
            "openai-compatible",
            "--base-url",
            "http://127.0.0.1:8080/v1",
            "--no-key",
        ],
        vec!["llama"],
    )
    .await;
    let root = env.dir.path().join("projects").join("keyless");
    for (rel, text) in [
        (
            "company.yaml",
            "schema_version: 2\nname: Keyless\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n",
        ),
        (
            "seats/alpha.md",
            "---\nschema_version: 2\nname: Alpha\nrole: Writer\nteam: core\nmodel:\n  account: llama\n  model: small\n---\nAnswer in one line.\n",
        ),
        (
            "workflows/once.yaml",
            "schema_version: 2\nname: Once\nteam: core\nsteps:\n  - id: answer\n    seat: alpha\n    instruction: Say hello.\n",
        ),
    ] {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let root = root.canonicalize().unwrap();
    let egress = FakeEgress::new();
    egress.respond("127.0.0.1:8080", FakeResponse::json(200, "{}").hanging());
    let maker: RunEgress = {
        let egress = egress.clone();
        Arc::new(
            move |_d: Arc<dyn EgressDirectory>,
                  _s: Arc<dyn SecretStore>,
                  _a: Arc<dyn AuditSink>| { egress.clone() as Arc<dyn EgressClient> },
        )
    };
    let ctx = |maker: &RunEgress| RunContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::wired_providers(maker.clone()),
        clock: am_testkit::FakeClock::at(CLOCK),
        limits: ExecLimits::new(),
        raw_stream: None,
    };
    {
        let mut argv = vec!["once".to_string()];
        argv.extend(project_args(&root));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let running = run(&argv, ctx(&maker), &mut out, &mut err);
        tokio::select! {
            code = running => panic!("the run ended ({code}): {}", String::from_utf8_lossy(&err)),
            _ = async {
                while egress.requests().is_empty() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            } => {}
        }
    }
    let r1 = env.interrupted(&root);
    let pinned = env
        .run_row(&root, &r1)
        .accounts_sha256
        .expect("the run pinned the Accounts file");
    let file = env.places.user.accounts_file();
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{text}call_timeouts:\n  llama: 20m\n")).unwrap();
    let now = {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(
            std::fs::read(env.places.user.accounts_file()).unwrap(),
        ))
    };
    assert_ne!(pinned, now);
    let sent = egress.requests().len();
    let calls_before = env.reader(&root).calls_for_run(&r1).unwrap();

    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::resume(&project_args(&root), ctx(&maker), &mut out, &mut err).await;
    let all = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );

    assert_eq!(code, 1, "{all}");
    assert!(all.contains("accounts.yaml was changed on disk"), "{all}");
    assert!(all.contains("the run stays interrupted"), "{all}");
    assert_eq!(egress.requests().len(), sent, "nothing sent");
    assert_eq!(env.reader(&root).calls_for_run(&r1).unwrap(), calls_before);
    assert!(env.reader(&root).resumes(&r1).unwrap().is_empty());
}

// ------------------------------------------------------------ row 26

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

/// Row 26: while another process holds the project's lock, `agentic
/// resume` is refused naming the holder, exit 1, and the run stays as it
/// was.
#[tokio::test]
async fn a_second_process_is_refused_naming_the_holder() {
    let env = env();
    let root = env.copy_of("resume");
    let r1 = killed_two_step(&env, &root).await;
    let held = open_project(
        &env.places,
        &FakeProjectIdentity::new("Other Mac"),
        &OpenRequest {
            root: root.clone(),
            confirm_move: false,
            take_over: false,
        },
        &mut NoPrompt,
    )
    .unwrap();

    let llm = texts(&["never"]);
    let ran = env.resume(&root, &llm).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("already open"), "{}", ran.all());
    assert_eq!(llm.calls(), 0);
    drop(held);
    assert_eq!(env.run_row(&root, &r1).status, "running");
}

// ------------------------------------------------------------ AC8

/// AC8 (Q3): the real `agentic resume` with stdin not a terminal refuses in
/// words naming the terminal rule and opens nothing: the database is not
/// touched and no lock is left.
#[test]
fn the_binary_refuses_resume_without_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let support = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        dir.path().join("xdg")
    };
    let places = Places::under(&support, &home);
    let root = dir.path().join("project");
    am_testkit::copy_tree(&am_testkit::fixture("projects/resume"), &root);
    let root = root.canonicalize().unwrap();
    let identity = am_app::identity::system();
    drop(
        open_project(
            &places,
            identity.as_ref(),
            &OpenRequest {
                root: root.clone(),
                confirm_move: false,
                take_over: false,
            },
            &mut NoPrompt,
        )
        .unwrap(),
    );
    let id = am_config::read_company(&root).unwrap().project_id.unwrap();
    let layout = places.base.project(&id);
    let before = std::fs::read(layout.state_db()).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_agentic"))
        .arg("resume")
        .arg("--project")
        .arg(&root)
        .env("HOME", &home)
        .env("XDG_DATA_HOME", dir.path().join("xdg"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(b"yes\n");
    let o = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr).into_owned();

    assert_eq!(o.status.code(), Some(1), "{err}");
    assert!(err.contains("terminal"), "names the terminal rule: {err}");
    assert_eq!(
        std::fs::read(layout.state_db()).unwrap(),
        before,
        "not opened"
    );
    assert!(!am_store::lock_is_held(&layout), "no lock is left held");
}
