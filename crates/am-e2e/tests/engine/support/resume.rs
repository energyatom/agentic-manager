//! Shared rig of epic 3 story 9's engine and taint tests (crash resume after
//! kill -9; AD-8, AD-9, AD-10, AD-16, AD-19, AD-20). Included by path from
//! `resume_attempt.rs`, `resume_kill_transitions.rs` and
//! `taint_resume_inputs.rs` only, next to `support/mod.rs` (which it uses as
//! `crate::support`), so the other engine targets do not compile it.
//!
//! - [`Brain`]: a model that answers from the request it is given, never
//!   from a script position, so a step answers the same way whether its
//!   attempt is fresh or resumed: `draft` asks for its tool until the request
//!   carries `tool_turns` results, then answers [`DRAFTED`]; `check`
//!   answers [`CHECKED`]. It can hang (before any event, or after some
//!   deltas), fail with an HTTP status, think (reasoning deltas) and report
//!   usage; it writes a marker file when it hangs (for a child process).
//! - In-process kills: [`kill_when`] runs a plan with the test-only commit
//!   probe and panics in the probe right after the first commit whose
//!   journal satisfies a predicate (nothing after it runs, no cleanup: the
//!   journal is what a kill -9 leaves); [`kill_in_call`] aborts the run
//!   while its model call hangs.
//!
//! The engine API these helpers pin (tester, 2026-12-01; the plan's Code
//! Map):
//!
//! ```text
//! am_engine::run::CommitProbe = Arc<dyn Fn(u64) + Send + Sync>
//!     called in the driver's own task right after each journal commit of
//!     the drive (every write command and every row write), with the count
//!     from 1; never inside a spawned or blocking task
//! am_engine::run::run_plan_probed(store, started_by, origin, plan, cancel,
//!     tools: Option<Arc<dyn ToolRunner>>, probe: CommitProbe) -> Result<RunOutcome, RunError>
//! am_engine::resume::resume_run(store, run_id, plan, cancel, by: Actor) -> Result<Resumed, RunError>
//! am_engine::resume::resume_run_probed(store, run_id, plan, cancel, by: Actor,
//!     tools: Option<Arc<dyn ToolRunner>>, probe: CommitProbe) -> Result<Resumed, RunError>
//!     (review round 2, R2: `by` is the person who resumes; any other
//!     actor is refused)
//! am_engine::resume::Resumed { outcome: RunOutcome, resume_id: String, lost: Vec<String> }
//! ```
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_domain::money::{CallPrice, Rate};
use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EventSink, LlmProvider, ModelCapabilities,
    Part, ProviderError, StopReason, StreamEvent, ToolCall, ToolRunner, Usage,
};
use am_engine::resume::Resumed;
use am_engine::run::{CommitProbe, RunError, RunMoney, RunOutcome, RunPlan, StepPlan};
use am_store::{Reader, Store};
use tokio_util::sync::CancellationToken;

use crate::support::*;

/// The final answer of `draft`, after its tool turns.
pub const DRAFTED: &str = "Recorded the entry r-1 titled one.";
/// The answer of `check`.
pub const CHECKED: &str = "The entry r-1 is recorded.";
/// The words a hanging call streams before it hangs (never at rest).
pub const PARTIAL: &str = "PARTIAL-STREAM-CANARY-5c1e ";
/// The panic message of an in-process kill.
pub const KILLED: &str = "killed here (story 3.9 test probe)";
/// Each served turn's usage.
pub const USAGE: (u64, u64) = (1_000, 100);

/// The cloud terms every priced step of this rig reserves at.
pub fn cloud() -> CallPrice {
    CallPrice {
        input_micro_usd_per_mtok: 3_000_000,
        output_micro_usd_per_mtok: 15_000_000,
        local: false,
    }
}

/// A company in EUR (0.92 per USD, fake), on UTC, weeks from Monday.
pub fn eur_money() -> RunMoney {
    RunMoney {
        rate: Rate {
            currency: "EUR".into(),
            company_micro_per_usd: Some(920_000),
            snapshot: "b".repeat(64),
            prices_updated: Some("2026-11-20".into()),
        },
        timezone: jiff::tz::TimeZone::UTC,
        week_start: jiff::civil::Weekday::Monday,
        budgets: Default::default(),
    }
}

/// `step` priced at [`cloud`] terms.
pub fn priced(step: StepPlan) -> StepPlan {
    StepPlan {
        price: Some(cloud()),
        max_output_tokens: Some(1_024),
        ..step
    }
}

/// The engine twin of the `relay` fixture: `draft` writes one row of
/// `entries` with `table_write`, then answers; `check` is a single turn.
/// Both on `brain`, priced, in EUR.
pub fn two_step(brain: Arc<Brain>) -> RunPlan {
    RunPlan {
        money: eur_money(),
        ..plan(vec![
            priced(writing(step("draft", brain.clone()))),
            priced(step("check", brain)),
        ])
    }
}

/// `table_write`'s insert of the one row the rig records.
pub fn the_insert() -> serde_json::Value {
    insert(serde_json::json!({ "ref": "r-1", "title": "one" }))
}

// ------------------------------------------------------------------ the model

#[derive(Clone)]
enum Hang {
    /// At this call (1-based), before any event.
    Before(usize),
    /// At this call, after this many deltas.
    After(usize, usize),
}

/// A model that answers from the request (see the module docs).
pub struct Brain {
    account: String,
    tool: String,
    tool_turns: usize,
    hang: Mutex<Option<Hang>>,
    fails: Mutex<Vec<(usize, u16)>>,
    retry_after: Mutex<Option<u64>>,
    marker: Option<PathBuf>,
    thinking: Option<String>,
    delay: Duration,
    calls: AtomicUsize,
    requests: Mutex<Vec<ChatRequest>>,
    hung_count: AtomicUsize,
}

impl Brain {
    pub fn new() -> Brain {
        Brain {
            account: "brain".into(),
            tool: "table_write".into(),
            tool_turns: 1,
            hang: Mutex::new(None),
            fails: Mutex::new(Vec::new()),
            retry_after: Mutex::new(None),
            marker: None,
            thinking: None,
            delay: Duration::ZERO,
            calls: AtomicUsize::new(0),
            requests: Mutex::new(Vec::new()),
            hung_count: AtomicUsize::new(0),
        }
    }

    pub fn arc(self) -> Arc<Brain> {
        Arc::new(self)
    }

    pub fn account(mut self, id: &str) -> Brain {
        self.account = id.into();
        self
    }

    /// `draft` asks for `tool` (with `FixtureTool::QUERY_ARGS`, or the rig's
    /// insert for `table_write`).
    pub fn tool(mut self, tool: &str) -> Brain {
        self.tool = tool.into();
        self
    }

    /// `draft` asks for its tool on this many turns before it answers.
    pub fn tool_turns(mut self, n: usize) -> Brain {
        self.tool_turns = n;
        self
    }

    /// Call `call` (1-based) hangs before any event.
    pub fn hang_before(self, call: usize) -> Brain {
        *self.hang.lock().unwrap() = Some(Hang::Before(call));
        self
    }

    /// Call `call` streams `deltas` deltas of [`PARTIAL`], then hangs.
    pub fn hang_after(self, call: usize, deltas: usize) -> Brain {
        *self.hang.lock().unwrap() = Some(Hang::After(call, deltas));
        self
    }

    /// Call `call` fails with HTTP `status` (503: transient; 401: not).
    pub fn fail_at(self, call: usize, status: u16) -> Brain {
        self.fails.lock().unwrap().push((call, status));
        self
    }

    /// Each failure of [`Brain::fail_at`] asks to wait `ms` before a retry
    /// (`Retry-After`; review round 2, R9).
    pub fn retry_after(self, ms: u64) -> Brain {
        *self.retry_after.lock().unwrap() = Some(ms);
        self
    }

    /// The marker file written when a call hangs.
    pub fn marker(mut self, path: &Path) -> Brain {
        self.marker = Some(path.to_path_buf());
        self
    }

    /// Every turn streams `canary` as reasoning before it answers (DR-221).
    pub fn thinking(mut self, canary: &str) -> Brain {
        self.thinking = Some(canary.into());
        self
    }

    /// Every served turn waits this long first.
    pub fn delay(mut self, d: Duration) -> Brain {
        self.delay = d;
        self
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    pub fn requests(&self) -> Vec<ChatRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// Waits until a call hangs.
    pub async fn hangs(&self) {
        while self.hung_count.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn answer(&self, request: &ChatRequest) -> ChatOutcome {
        let text = request
            .messages
            .iter()
            .flat_map(|m| m.parts.iter())
            .map(part_text)
            .collect::<Vec<_>>()
            .join("\n");
        let results = request
            .messages
            .iter()
            .flat_map(|m| m.parts.iter())
            .filter(|p| matches!(p, Part::EngineResult { .. } | Part::ToolResult { .. }))
            .count();
        let usage = Some(Usage {
            input_tokens: USAGE.0,
            output_tokens: USAGE.1,
        });
        if text.contains(&instruction_of("draft")) && results < self.tool_turns {
            // Story 4.9, round 2: a turn after a tool result is tainted, so
            // a runner tool is asked for with a search of the step's
            // instruction words (`FixtureTool::searching` passes it).
            let args = if self.tool == "table_write" {
                the_insert().to_string()
            } else {
                am_testkit::FixtureTool::QUERY_ARGS.to_string()
            };
            return ChatOutcome {
                text: "recording".into(),
                tool_calls: vec![ToolCall {
                    id: format!("call-{}", results + 1),
                    name: self.tool.clone(),
                    arguments_json: args,
                }],
                usage,
                stop: StopReason::ToolUse,
                reasoning_chars: self.thinking.as_ref().map_or(0, |t| t.len() as u64),
            };
        }
        let answer = if text.contains(&instruction_of("draft")) {
            DRAFTED
        } else {
            CHECKED
        };
        ChatOutcome {
            text: answer.into(),
            tool_calls: vec![],
            usage,
            stop: StopReason::EndTurn,
            reasoning_chars: self.thinking.as_ref().map_or(0, |t| t.len() as u64),
        }
    }
}

fn cancelled() -> ChatOutcome {
    ChatOutcome {
        text: String::new(),
        tool_calls: vec![],
        usage: None,
        stop: StopReason::Cancelled,
        reasoning_chars: 0,
    }
}

impl LlmProvider for Brain {
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        false
    }
    fn account_id(&self) -> String {
        self.account.clone()
    }
    fn capabilities(&self, _model: &str) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    fn check_file_parts(&self, _request: &ChatRequest) -> Result<(), ProviderError> {
        Ok(())
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        self.requests.lock().unwrap().push(request.clone());
        let hang = self.hang.lock().unwrap().clone();
        let fail = self
            .fails
            .lock()
            .unwrap()
            .iter()
            .find(|(at, _)| *at == n)
            .map(|(_, s)| *s);
        let out = self.answer(&request);
        let retry_after_ms = *self.retry_after.lock().unwrap();
        let thinking = self.thinking.clone();
        let delay = self.delay;
        let deltas = match hang {
            Some(Hang::Before(at)) if at == n => Some(0),
            Some(Hang::After(at, d)) if at == n => Some(d),
            _ => None,
        };
        if deltas.is_some() {
            self.hung_count.fetch_add(1, Ordering::SeqCst);
        }
        let marker = self.marker.clone();
        Box::pin(async move {
            if let Some(status) = fail {
                return Err(ProviderError::Http {
                    status,
                    body: String::new(),
                    retry_after_ms,
                });
            }
            if let Some(canary) = &thinking {
                sink.on_event(StreamEvent::ReasoningDelta(canary.clone()));
            }
            if let Some(d) = deltas {
                for _ in 0..d {
                    sink.on_event(StreamEvent::TextDelta(PARTIAL.into()));
                }
                if let Some(m) = &marker {
                    std::fs::write(m, b"hung").unwrap();
                }
                cancel.cancelled().await;
                return Ok(cancelled());
            }
            if !delay.is_zero() {
                tokio::select! {
                    _ = cancel.cancelled() => return Ok(cancelled()),
                    _ = tokio::time::sleep(delay) => {}
                }
            }
            for w in out.text.split_inclusive(' ') {
                sink.on_event(StreamEvent::TextDelta(w.to_string()));
            }
            for c in &out.tool_calls {
                sink.on_event(StreamEvent::ToolCall(c.clone()));
            }
            if let Some(u) = out.usage {
                sink.on_event(StreamEvent::Usage(u));
            }
            Ok(out)
        })
    }
}

// ------------------------------------------------------------------ kills

/// A probe that does nothing.
pub fn no_probe() -> CommitProbe {
    Arc::new(|_n: u64| {})
}

/// The id of the one run in `db`.
pub fn the_run(db: &Path) -> String {
    let runs = Reader::open(db).unwrap().runs().unwrap();
    assert_eq!(runs.len(), 1, "{runs:#?}");
    runs[0].id.clone()
}

/// Runs `plan` (with `tools`, if any) on a store at `db` and kills it right
/// after the first commit whose journal satisfies `when`: the probe panics,
/// so nothing after that commit runs (the journal is what a kill -9 at that
/// point leaves). Panics when the run ends without reaching the hold.
/// Returns the run's id.
pub async fn kill_when(
    db: &Path,
    plan: &RunPlan,
    tools: Option<Arc<dyn ToolRunner>>,
    when: impl Fn(&Reader) -> bool + Send + Sync + 'static,
) -> String {
    let db_path = db.to_path_buf();
    let probe_db = db.to_path_buf();
    let plan = plan.clone();
    let probe: CommitProbe = Arc::new(move |_n: u64| {
        let reader = Reader::open(&probe_db).unwrap();
        if when(&reader) {
            panic!("{KILLED}");
        }
    });
    let local = tokio::task::LocalSet::new();
    let ended = local
        .run_until(async move {
            tokio::task::spawn_local(async move {
                let store = Store::open(&db_path).unwrap();
                am_engine::run::run_plan_probed(
                    &store,
                    owner(),
                    "manual",
                    &plan,
                    CancellationToken::new(),
                    tools,
                    probe,
                )
                .await
                .map(|o| o.status)
            })
            .await
        })
        .await;
    match ended {
        Err(e) if e.is_panic() => {}
        other => panic!("the run never reached the hold: {other:?}"),
    }
    the_run(db)
}

/// Runs `plan` on a store at `db` and aborts it while `brain`'s call hangs
/// (a kill during the call: nothing after the hang runs). Returns the
/// run's id.
pub async fn kill_in_call(db: &Path, plan: &RunPlan, brain: &Arc<Brain>) -> String {
    kill_in_call_with(db, plan, brain, None).await
}

pub async fn kill_in_call_with(
    db: &Path,
    plan: &RunPlan,
    brain: &Arc<Brain>,
    tools: Option<Arc<dyn ToolRunner>>,
) -> String {
    kill_in_call_lingering(db, plan, brain, tools, Duration::ZERO).await
}

/// [`kill_in_call_with`], killed `linger` after the call hangs (the call ran
/// that long before the kill; review round 2, R1).
pub async fn kill_in_call_lingering(
    db: &Path,
    plan: &RunPlan,
    brain: &Arc<Brain>,
    tools: Option<Arc<dyn ToolRunner>>,
    linger: Duration,
) -> String {
    let db_path = db.to_path_buf();
    let plan = plan.clone();
    let local = tokio::task::LocalSet::new();
    let brain = brain.clone();
    local
        .run_until(async move {
            let handle = tokio::task::spawn_local(async move {
                let store = Store::open(&db_path).unwrap();
                am_engine::run::run_plan_probed(
                    &store,
                    owner(),
                    "manual",
                    &plan,
                    CancellationToken::new(),
                    tools,
                    no_probe(),
                )
                .await
                .map(|o| o.status)
            });
            tokio::select! {
                _ = brain.hangs() => {}
                _ = tokio::time::sleep(Duration::from_secs(60)) => panic!("the call never hung"),
            }
            tokio::time::sleep(linger).await;
            handle.abort();
            assert!(handle.await.unwrap_err().is_cancelled());
        })
        .await;
    the_run(db)
}

/// Resumes `run` on a fresh store at `db` with `plan` (and `tools`, if
/// any) and kills that resume `linger` after `brain`'s call hangs (a second
/// kill, during the resumed drive; review round 2, R1 and R4).
pub async fn kill_resume_in_call(
    db: &Path,
    run: &str,
    plan: &RunPlan,
    brain: &Arc<Brain>,
    tools: Option<Arc<dyn ToolRunner>>,
    linger: Duration,
) {
    let db_path = db.to_path_buf();
    let plan = plan.clone();
    let run = run.to_string();
    let local = tokio::task::LocalSet::new();
    let brain = brain.clone();
    local
        .run_until(async move {
            let handle = tokio::task::spawn_local(async move {
                let store = Store::open(&db_path).unwrap();
                am_engine::resume::resume_run_probed(
                    &store,
                    &run,
                    &plan,
                    CancellationToken::new(),
                    owner(),
                    tools,
                    no_probe(),
                )
                .await
                .map(|r| r.outcome.status)
            });
            tokio::select! {
                _ = brain.hangs() => {}
                _ = tokio::time::sleep(Duration::from_secs(60)) => panic!("the resumed call never hung"),
            }
            tokio::time::sleep(linger).await;
            handle.abort();
            assert!(handle.await.unwrap_err().is_cancelled());
        })
        .await;
}

/// Resumes `run` on a fresh store at `db` with `plan` (the shipped tools).
pub async fn resume(db: &Path, run: &str, plan: &RunPlan) -> Result<Resumed, RunError> {
    let store = Store::open(db).unwrap();
    am_engine::resume::resume_run(&store, run, plan, CancellationToken::new(), owner()).await
}

/// [`resume`] with a test runner's tools.
pub async fn resume_with(
    db: &Path,
    run: &str,
    plan: &RunPlan,
    tools: Arc<dyn ToolRunner>,
) -> Result<Resumed, RunError> {
    let store = Store::open(db).unwrap();
    am_engine::resume::resume_run_probed(
        &store,
        run,
        plan,
        CancellationToken::new(),
        owner(),
        Some(tools),
        no_probe(),
    )
    .await
}

/// [`resume`], expecting an outcome.
pub async fn resumed(db: &Path, run: &str, plan: &RunPlan) -> Resumed {
    resume(db, run, plan)
        .await
        .unwrap_or_else(|e| panic!("resume of {run}: {e}"))
}

/// A run's whole outcome, as the engine reported it.
pub fn status_of(outcome: &RunOutcome) -> &str {
    outcome.status.as_str()
}

// ------------------------------------------------------------------ the journal

/// The step attempt `key` (its latest attempt) as committed.
pub fn latest(db: &Path, key: &str) -> am_store::StepRow {
    let j = journal(db);
    j.attempts(key)
        .last()
        .cloned()
        .unwrap_or_else(|| panic!("no attempt of {key}: {:#?}", j.steps))
}

/// Whether the latest attempt of `key` has `status`.
pub fn step_is(reader: &Reader, key: &str, status: &str) -> bool {
    reader
        .runs()
        .unwrap()
        .first()
        .map(|run| {
            reader
                .steps(&run.id)
                .unwrap()
                .into_iter()
                .filter(|s| s.step_key == key)
                .max_by_key(|s| s.attempt)
                .is_some_and(|s| s.status == status)
        })
        .unwrap_or(false)
}

/// Drops the triggers of `table`, so a test can write a row as an older
/// version left it.
pub fn drop_triggers(c: &rusqlite::Connection, table: &str) {
    let named: Vec<String> = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger' AND tbl_name = ?1")
        .unwrap()
        .query_map([table], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for name in named {
        c.execute_batch(&format!("DROP TRIGGER {name}")).unwrap();
    }
}

/// Every model call of the one run, and of `key`'s attempts.
pub fn calls_of_step(reader: &Reader, key: &str) -> Vec<am_store::CallRow> {
    let Some(run) = reader.runs().unwrap().into_iter().next() else {
        return vec![];
    };
    let ids: Vec<String> = reader
        .steps(&run.id)
        .unwrap()
        .into_iter()
        .filter(|s| s.step_key == key)
        .map(|s| s.id)
        .collect();
    reader
        .calls_for_run(&run.id)
        .unwrap()
        .into_iter()
        .filter(|c| ids.contains(&c.step_run_id))
        .collect()
}

/// Every tool call of `key`'s attempts.
pub fn tools_of_step(reader: &Reader, key: &str) -> Vec<am_store::ToolCallRow> {
    let Some(run) = reader.runs().unwrap().into_iter().next() else {
        return vec![];
    };
    reader
        .steps(&run.id)
        .unwrap()
        .into_iter()
        .filter(|s| s.step_key == key)
        .flat_map(|s| reader.tool_calls(&s.id).unwrap())
        .collect()
}

/// AD-8 and P2: every ledger row settled, each served try at its reserved
/// terms from [`USAGE`], each lost try and each try with no usage at its
/// reservation, in USD and the
/// company currency; the settled totals are their sum.
pub fn assert_ledger_reconciles(db: &Path, run: &str) {
    let reader = Reader::open(db).unwrap();
    let calls = reader.calls_for_run(run).unwrap();
    let ledger = reader.ledger_for_run(run).unwrap();
    assert_eq!(ledger.len(), calls.len(), "one entry per try");
    let money = eur_money();
    let (mut usd, mut company) = (0i64, 0i64);
    for l in &ledger {
        // AD-9 (story 3.10): each try at its own link's price, as its
        // reservation journaled it (a local link settles at 0).
        let price = CallPrice {
            input_micro_usd_per_mtok: l
                .input_micro_usd_per_mtok
                .unwrap_or(cloud().input_micro_usd_per_mtok),
            output_micro_usd_per_mtok: l
                .output_micro_usd_per_mtok
                .unwrap_or(cloud().output_micro_usd_per_mtok),
            local: l.local.unwrap_or(false),
        };
        let served = am_domain::money::cost(&price, &money.rate, USAGE.0, USAGE.1).unwrap();
        assert_eq!(l.state, "settled", "no reservation left open: {l:?}");
        let call = calls.iter().find(|c| c.id == l.model_call_id).unwrap();
        // A lost try (Q1) and a try that was left with no usage (AD-9,
        // story 3.8: a transient failure) settle at their reservation; a
        // served try at its reserved terms from its usage. Review round 2,
        // R8: a served try (not lost, never left) always has its usage; one
        // whose usage was dropped and settled at its reservation is a
        // finding, never accepted.
        let left = call.left_reason.is_some();
        let (want_usd, want_company) =
            if call.status == "lost" || (left && call.input_tokens.is_none()) {
                (l.reserved_micro_usd, l.reserved_micro_company.unwrap())
            } else {
                assert_eq!(
                    (call.input_tokens, call.output_tokens),
                    (Some(USAGE.0 as i64), Some(USAGE.1 as i64)),
                    "a served try keeps its usage: {call:?}"
                );
                (served.usd_micro, served.company_micro)
            };
        assert_eq!(l.settled_micro_usd, Some(want_usd), "{call:?}");
        assert_eq!(l.settled_micro_company, Some(want_company), "{call:?}");
        usd += want_usd;
        company += want_company;
    }
    let total_usd: i64 = ledger.iter().map(|l| l.settled_micro_usd.unwrap()).sum();
    let total_company: i64 = ledger
        .iter()
        .map(|l| l.settled_micro_company.unwrap())
        .sum();
    assert_eq!((total_usd, total_company), (usd, company));
}

/// Story 3.12: the store writer's clock follows this test's paused tokio
/// clock (`#[tokio::test(start_paused = true)]`), so the journal's times, and
/// with them the wall clock a resumed attempt has used, are the virtual times
/// the test sets, whatever the load on the machine. The writer thread reads
/// the clock inside the runtime's context. Call it first, inside the test's
/// runtime.
pub fn writer_clock_on_paused_time() {
    let handle = tokio::runtime::Handle::current();
    let base = jiff::Timestamp::now();
    let t0 = tokio::time::Instant::now();
    am_store::testing::set_writer_clock(Some(Box::new(move || {
        let _in_runtime = handle.enter();
        let since = tokio::time::Instant::now() - t0;
        base + jiff::SignedDuration::try_from(since).expect("a short test")
    })));
}
