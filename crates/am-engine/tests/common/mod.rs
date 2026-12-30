//! Story 3.8's shared rig (retries, rate limits and the fallback chain;
//! AD-8, AD-9, AD-10, AD-19, AD-20, AD-25): a scripted provider that plays
//! one act per call (a reply, a refusal, an HTTP status with or without
//! `Retry-After`, a network cut, a hang), records when each call started
//! and ended on tokio's clock, and can run a probe at the start of each
//! call; plan builders with fallback links; pinned jitters; and the
//! journal checks every matrix row ends with ("no call settles twice").
//!
//! The API these tests pin (tester, 2026-12-01; the plan's Code Map):
//!
//! ```text
//! am_engine::limits::Jitter: Send + Sync { fn below(&self, ceiling: Duration) -> Duration }
//! am_engine::limits::ExecLimits::new() -> Arc<ExecLimits>          // drawn jitter
//! am_engine::limits::ExecLimits::with_jitter(Arc<dyn Jitter>) -> Arc<ExecLimits>
//! am_engine::run::ModelLink { account, model, display, provider, price: CallPrice }
//! StepPlan { .., display: String, fallbacks: Vec<ModelLink> }
//! RunPlan  { .., limits: Arc<ExecLimits> }
//! am_engine::run::start_queued(&Store, &RunPlan, CancellationToken)
//!     -> Result<Option<RunOutcome>, RunError>
//! am_domain::ProviderError::Http { status, body, retry_after_ms: Option<u64> }
//! am_domain::ProviderError::Network(String)
//! am_domain::ProviderError::class() -> am_domain::ErrorClass { Transient, Permanent }
//! am_store::CallRow { .., account, model: Option<String>, turn: Option<i64>,
//!     try_kind: Option<TryKind>, left_reason: Option<LeftReason>, left_words: Option<String> }
//! ```
//!
//! No network, no real model; every timing test runs on tokio's paused
//! clock.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_domain::money::{CallPrice, Rate};
use am_domain::{
    Actor, BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EventSink, InboxKind, Instruction,
    LlmProvider, ModelCapabilities, ProviderError, StopReason, StreamEvent, ToolCall, Usage,
};
use am_engine::limits::{ExecLimits, Jitter};
use am_engine::run::{HandOff, Limits, ModelLink, RunMoney, RunPlan, StepPlan};
use am_store::{CallRow, InboxItemRow, LedgerRow, Reader, RunRow, StepRow, Store};
use tokio::time::Instant;

pub const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
/// Another snapshot's hash (a queued run's config changed before it started).
pub const HASH2: &str = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";
pub const SEAT: &str = "seat-work";
/// The fake rate snapshot of the priced tests.
pub const SNAPSHOT: &str = "3f9c0a1b2c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7";

pub fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

// ------------------------------------------------------------- project

pub struct Project {
    _dir: tempfile::TempDir,
    pub db: PathBuf,
    pub store: Store,
}

pub fn project() -> Project {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = Store::open(&db).unwrap();
    Project {
        _dir: dir,
        db,
        store,
    }
}

// --------------------------------------------------------------- jitter

/// Full jitter pinned at its ceiling: each backoff is exactly
/// `min(30 s, 1 s × 2^n)`.
pub struct Ceiling;

impl Jitter for Ceiling {
    fn below(&self, ceiling: Duration) -> Duration {
        ceiling
    }
}

/// Full jitter pinned at half its ceiling.
pub struct Half;

impl Jitter for Half {
    fn below(&self, ceiling: Duration) -> Duration {
        ceiling / 2
    }
}

/// No wait at all: a retry starts at once (the waits are not under test).
pub struct Zero;

impl Jitter for Zero {
    fn below(&self, _ceiling: Duration) -> Duration {
        Duration::ZERO
    }
}

pub fn limits_with(j: impl Jitter + 'static) -> Arc<ExecLimits> {
    ExecLimits::with_jitter(Arc::new(j))
}

// ------------------------------------------------------------- scripted

/// What one call does.
#[derive(Clone)]
pub enum Act {
    /// Streams `text`, then the tool call if any, then the usage; ends with
    /// `stop`.
    Reply {
        text: String,
        tool: Option<(String, String)>,
        usage: Option<Usage>,
        stop: StopReason,
    },
    /// Fails with `ProviderError::Http`.
    Http {
        status: u16,
        retry_after_ms: Option<u64>,
        body: String,
    },
    /// Fails with `ProviderError::Network` (connect refused, reset, a body
    /// cut mid-stream).
    Network,
    /// Fails with `ProviderError::Egress` (refused before sending: blocked).
    Blocked,
    /// Fails as an adapter does on `EgressError::Keychain` (the Keychain did
    /// not give the key), the store's words being a canary.
    Keychain,
    /// Fails with `ProviderError::Protocol` (a stream error event).
    Protocol(String),
    /// Never answers; only a cancel ends it.
    Hang,
    /// Takes `d` (cancel still ends the wait), then does the act.
    After(Duration, Box<Act>),
    /// Waits for a cancel, then fails with the error act's error (review
    /// round 2, R4: a provider that answers a Stop with an error, not
    /// `Cancelled`).
    FailOnCancel(Box<Act>),
}

pub fn ok(text: &str) -> Act {
    Act::Reply {
        text: text.into(),
        tool: None,
        usage: Some(Usage {
            input_tokens: 10,
            output_tokens: 2,
        }),
        stop: StopReason::EndTurn,
    }
}

pub fn ok_usage(text: &str, input_tokens: u64, output_tokens: u64) -> Act {
    Act::Reply {
        text: text.into(),
        tool: None,
        usage: Some(Usage {
            input_tokens,
            output_tokens,
        }),
        stop: StopReason::EndTurn,
    }
}

/// A turn that asks for the fixture tool once (story 4.9, round 2: with
/// arguments a tainted attempt's search passes with).
pub fn asks_tool() -> Act {
    Act::Reply {
        text: "let me look".into(),
        tool: Some((
            am_testkit::FixtureTool::NAME.into(),
            am_testkit::FixtureTool::QUERY_ARGS.into(),
        )),
        usage: Some(Usage {
            input_tokens: 10,
            output_tokens: 2,
        }),
        stop: StopReason::ToolUse,
    }
}

/// A refusal that reports its usage (it settles its own entry).
pub fn refusal(input_tokens: u64, output_tokens: u64) -> Act {
    Act::Reply {
        text: String::new(),
        tool: None,
        usage: Some(Usage {
            input_tokens,
            output_tokens,
        }),
        stop: StopReason::Refusal,
    }
}

pub fn http(status: u16) -> Act {
    Act::Http {
        status,
        retry_after_ms: None,
        body: format!("{{\"error\":\"status {status}\"}}"),
    }
}

pub fn http_body(status: u16, body: &str) -> Act {
    Act::Http {
        status,
        retry_after_ms: None,
        body: body.into(),
    }
}

pub fn retry_after(status: u16, ms: u64) -> Act {
    Act::Http {
        status,
        retry_after_ms: Some(ms),
        body: "slow down".into(),
    }
}

pub fn after(d: Duration, act: Act) -> Act {
    Act::After(d, Box::new(act))
}

/// One call the provider saw.
#[derive(Clone)]
pub struct Seen {
    pub started: Instant,
    pub ended: Option<Instant>,
    pub request: ChatRequest,
}

type Probe = Arc<dyn Fn() + Send + Sync>;

/// A provider on one Account that plays its acts in order (the last one
/// repeats) and records every call.
pub struct Scripted {
    account: String,
    acts: Vec<Act>,
    seen: Arc<Mutex<Vec<Seen>>>,
    active: Arc<AtomicUsize>,
    most_active: Arc<AtomicUsize>,
    probe: Mutex<Option<Probe>>,
    caps: ModelCapabilities,
}

impl Scripted {
    pub fn new(account: &str, acts: Vec<Act>) -> Arc<Scripted> {
        Arc::new(Scripted {
            account: account.into(),
            acts,
            seen: Arc::new(Mutex::new(Vec::new())),
            active: Arc::new(AtomicUsize::new(0)),
            most_active: Arc::new(AtomicUsize::new(0)),
            probe: Mutex::new(None),
            caps: ModelCapabilities::default(),
        })
    }

    /// Story 2.9: as [`Scripted::new`], for a model that reads the file
    /// types `caps` says (its `check_file_parts` refuses the rest).
    pub fn reading(account: &str, acts: Vec<Act>, caps: ModelCapabilities) -> Arc<Scripted> {
        Arc::new(Scripted {
            account: account.into(),
            acts,
            seen: Arc::new(Mutex::new(Vec::new())),
            active: Arc::new(AtomicUsize::new(0)),
            most_active: Arc::new(AtomicUsize::new(0)),
            probe: Mutex::new(None),
            caps,
        })
    }

    /// Runs `probe` at the start of every call, before the act.
    pub fn probe(&self, probe: impl Fn() + Send + Sync + 'static) {
        *self.probe.lock().unwrap() = Some(Arc::new(probe));
    }

    pub fn calls(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    /// When each call started, from `t0`.
    pub fn starts(&self, t0: Instant) -> Vec<Duration> {
        self.seen()
            .iter()
            .map(|s| s.started.duration_since(t0))
            .collect()
    }

    /// The most calls this provider had in flight at once.
    pub fn most_at_once(&self) -> usize {
        self.most_active.load(Ordering::SeqCst)
    }
}

fn error_of(act: &Act) -> Option<ProviderError> {
    match act {
        Act::Http {
            status,
            retry_after_ms,
            body,
        } => Some(ProviderError::Http {
            status: *status,
            body: body.clone(),
            retry_after_ms: *retry_after_ms,
        }),
        Act::Network => Some(ProviderError::Network("connection reset by peer".into())),
        Act::Blocked => Some(ProviderError::Egress(
            "the host is not in the seat's allowed hosts".into(),
        )),
        Act::Keychain => Some(ProviderError::Egress(
            am_domain::net::EgressError::keychain("local-a", "canary-store-words").to_string(),
        )),
        Act::Protocol(m) => Some(ProviderError::Protocol(m.clone())),
        _ => None,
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

impl LlmProvider for Scripted {
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        false
    }
    fn account_id(&self) -> String {
        self.account.clone()
    }
    fn capabilities(&self, _model: &str) -> ModelCapabilities {
        self.caps
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        for (name, mt) in request.file_parts() {
            if !self.caps.reads(am_domain::FileKind::of(&mt)) {
                return Err(ProviderError::unsupported(&name, &mt, &request.model));
            }
        }
        Ok(())
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let checked = self.check_file_parts(&request);
        let probe = self.probe.lock().unwrap().clone();
        let i = {
            let mut seen = self.seen.lock().unwrap();
            seen.push(Seen {
                started: Instant::now(),
                ended: None,
                request,
            });
            seen.len() - 1
        };
        let act = self.acts[i.min(self.acts.len() - 1)].clone();
        let seen = self.seen.clone();
        let active = self.active.clone();
        let most = self.most_active.clone();
        Box::pin(async move {
            checked?;
            if let Some(p) = probe {
                p();
            }
            let now = active.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(now, Ordering::SeqCst);
            let result = play(act, cancel, sink).await;
            active.fetch_sub(1, Ordering::SeqCst);
            seen.lock().unwrap()[i].ended = Some(Instant::now());
            result
        })
    }
}

fn play(
    act: Act,
    cancel: Arc<dyn CancelSignal>,
    sink: Arc<dyn EventSink>,
) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
    Box::pin(async move {
        match act {
            Act::After(d, then) => {
                tokio::select! {
                    _ = cancel.cancelled() => Ok(cancelled()),
                    _ = tokio::time::sleep(d) => play(*then, cancel, sink).await,
                }
            }
            Act::Hang => {
                cancel.cancelled().await;
                Ok(cancelled())
            }
            Act::FailOnCancel(then) => {
                cancel.cancelled().await;
                Err(error_of(&then).expect("an error act"))
            }
            Act::Reply {
                text,
                tool,
                usage,
                stop,
            } => {
                if !text.is_empty() {
                    sink.on_event(StreamEvent::TextDelta(text.clone()));
                }
                let tool_calls: Vec<ToolCall> = tool
                    .into_iter()
                    .map(|(name, args)| ToolCall {
                        id: "call-1".into(),
                        name,
                        arguments_json: args,
                    })
                    .collect();
                for c in &tool_calls {
                    sink.on_event(StreamEvent::ToolCall(c.clone()));
                }
                if let Some(u) = usage {
                    sink.on_event(StreamEvent::Usage(u));
                }
                Ok(ChatOutcome {
                    text,
                    tool_calls,
                    usage,
                    stop,
                    reasoning_chars: 0,
                })
            }
            other => Err(error_of(&other).expect("an error act")),
        }
    })
}

// ---------------------------------------------------------------- plans

/// A model on this Mac: 0 in both currencies.
pub fn local() -> CallPrice {
    CallPrice::local()
}

/// Fake cloud terms in micro-USD per million tokens.
pub fn priced(input: i64, output: i64) -> CallPrice {
    CallPrice {
        input_micro_usd_per_mtok: input,
        output_micro_usd_per_mtok: output,
        local: false,
    }
}

/// 0.92 EUR per USD (fake), for the priced tests.
pub fn eur() -> Rate {
    Rate {
        currency: "EUR".into(),
        company_micro_per_usd: Some(920_000),
        snapshot: SNAPSHOT.into(),
        prices_updated: Some("2026-11-01".into()),
    }
}

/// Link `display` on `provider`'s Account, model `model`.
pub fn link(provider: &Arc<Scripted>, model: &str, display: &str, price: CallPrice) -> ModelLink {
    ModelLink {
        account: provider.account_id(),
        model: model.into(),
        display: display.into(),
        provider: provider.clone(),
        price,
    }
}

/// The step `key` on `seat-work`: link 0 is `provider`'s `model-0`
/// (displayed `Link Zero`) at `price`, then `fallbacks`.
pub fn step_on(
    key: &str,
    provider: &Arc<Scripted>,
    price: CallPrice,
    fallbacks: Vec<ModelLink>,
) -> StepPlan {
    StepPlan {
        key: key.into(),
        seat: SEAT.into(),
        system: vec![Instruction::authored("You are the seat of the step.")],
        instruction: Instruction::authored("Do the work."),
        inputs: vec![],
        hand_off: HandOff::Next,
        limits: Limits::default(),
        model: "model-0".into(),
        display: "Link Zero".into(),
        max_output_tokens: Some(256),
        provider: provider.clone(),
        fallbacks,
        prompt: am_engine::prompt::StepPrompt::default(),
        output_schema: None,
        grants: [am_testkit::FixtureTool::NAME.to_string()]
            .into_iter()
            .collect(),
        seat_team: "core".into(),
        table: None,
        document: None,
        row_inputs: vec![],
        price: Some(price),
        source_inputs: None,
    }
}

/// [`step_on`] with the key `work`, a local price and `fallbacks`.
pub fn step(provider: &Arc<Scripted>, fallbacks: Vec<ModelLink>) -> StepPlan {
    step_on("work", provider, local(), fallbacks)
}

pub fn wall(step: StepPlan, wall_clock: Duration) -> StepPlan {
    StepPlan {
        limits: Limits {
            wall_clock,
            ..step.limits
        },
        ..step
    }
}

pub fn iterations(step: StepPlan, n: u32) -> StepPlan {
    StepPlan {
        limits: Limits {
            iterations: n,
            ..step.limits
        },
        ..step
    }
}

/// A run of `steps` of the workflow `workflow`, with the run's money in EUR
/// at [`eur`] and the given limits registry.
pub fn plan_of(workflow: &str, steps: Vec<StepPlan>, limits: Arc<ExecLimits>) -> RunPlan {
    RunPlan {
        windows: None,
        stopped_by: owner(),
        fan_outs: vec![],
        hand_offs: vec![],
        receiving: Default::default(),
        workflow: workflow.into(),
        config_hash: HASH.into(),
        steps,
        clock: am_testkit::FakeClock::at("2026-12-01T10:00:00Z"),
        row_tool: None,
        document_tool: None,
        money: RunMoney {
            rate: eur(),
            timezone: jiff::tz::TimeZone::UTC,
            week_start: jiff::civil::Weekday::Monday,
            budgets: Default::default(),
        },
        accounts_sha256: None,
        destinations: Vec::new(),
        limits,
        reviews: vec![],
        call_limits: Default::default(),
        tool_limits: Default::default(),
    }
}

pub fn plan(steps: Vec<StepPlan>, limits: Arc<ExecLimits>) -> RunPlan {
    plan_of("wf", steps, limits)
}

// -------------------------------------------------------------- journal

/// One run's rows, through a fresh read-only connection.
pub struct Journal {
    pub run: RunRow,
    pub steps: Vec<StepRow>,
    pub calls: Vec<CallRow>,
    pub ledger: Vec<LedgerRow>,
    pub items: Vec<InboxItemRow>,
    /// The whole audit export, as JSON Lines text.
    pub audit: String,
}

pub fn journal(db: &Path, run_id: &str) -> Journal {
    let reader = Reader::open(db).unwrap();
    let run = reader.run(run_id).unwrap().expect("the run");
    let mut out = Vec::new();
    reader.export_audit_jsonl(&mut out).unwrap();
    Journal {
        steps: reader.steps(run_id).unwrap(),
        calls: reader.calls_for_run(run_id).unwrap(),
        ledger: reader.ledger_for_run(run_id).unwrap(),
        items: reader.inbox_items(run_id).unwrap(),
        audit: String::from_utf8(out).unwrap(),
        run,
    }
}

impl Journal {
    pub fn entry_of(&self, call_id: &str) -> &LedgerRow {
        let found: Vec<&LedgerRow> = self
            .ledger
            .iter()
            .filter(|l| l.model_call_id == call_id)
            .collect();
        assert_eq!(found.len(), 1, "one ledger entry for {call_id}");
        found[0]
    }

    /// The calls served by (or left on) `account`, in order.
    pub fn calls_on(&self, account: &str) -> Vec<&CallRow> {
        self.calls
            .iter()
            .filter(|c| c.account.as_deref() == Some(account))
            .collect()
    }

    pub fn failures(&self) -> Vec<&InboxItemRow> {
        self.items
            .iter()
            .filter(|i| i.kind == InboxKind::Failure)
            .collect()
    }

    /// The one Failure item of the run.
    pub fn failure(&self) -> &InboxItemRow {
        let f = self.failures();
        assert_eq!(f.len(), 1, "one Failure item: {:#?}", self.items);
        f[0]
    }

    /// The audit lines whose action is `action`.
    pub fn audit_lines(&self, action: &str) -> Vec<&str> {
        let needle = format!("\"action\":\"{action}\"");
        self.audit.lines().filter(|l| l.contains(&needle)).collect()
    }
}

/// Row 17 (AD-8): every `model_calls` row of the run is settled exactly
/// once: it is `settled`, it has one ledger entry and that entry is
/// `settled`, and the audit holds exactly one settlement entry
/// (`model_call.settled…` or `model_call.lost`) naming it; the ledger has no
/// entry without a call.
pub fn assert_settled_once(db: &Path, run_id: &str) {
    let j = journal(db, run_id);
    for c in &j.calls {
        assert!(c.settled, "call {} is settled: {c:#?}", c.id);
        assert!(c.settled_at.is_some(), "call {} has its settled_at", c.id);
        let entry = j.entry_of(&c.id);
        assert_eq!(entry.state, "settled", "{entry:#?}");
        assert!(entry.settled_micro_usd.is_some(), "{entry:#?}");
        let target = format!("\"target\":\"{}\"", c.id);
        let settlements = j
            .audit
            .lines()
            .filter(|l| l.contains(&target))
            .filter(|l| {
                l.contains("\"action\":\"model_call.settled")
                    || l.contains("\"action\":\"model_call.lost\"")
            })
            .count();
        assert_eq!(settlements, 1, "call {} settles exactly once", c.id);
    }
    assert_eq!(
        j.ledger.len(),
        j.calls.len(),
        "one ledger entry per call, none without one"
    );
}

/// The `model.fallback_used` entries on the seat, oldest first.
pub fn switches(db: &Path) -> Vec<std::collections::BTreeMap<String, String>> {
    Reader::open(db)
        .unwrap()
        .audit_args("model.fallback_used", SEAT)
        .unwrap()
}

/// How many `model_calls` rows are open (reserved, not settled) across
/// every run of the project.
pub fn open_calls(db: &Path) -> usize {
    let reader = Reader::open(db).unwrap();
    reader
        .runs()
        .unwrap()
        .iter()
        .flat_map(|r| reader.calls_for_run(&r.id).unwrap())
        .filter(|c| !c.settled)
        .count()
}

/// True when `text` names `n` as a word of its own.
pub fn names_number(text: &str, n: u64) -> bool {
    let n = n.to_string();
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w == n || w.strip_suffix(['s', 'm', 'h']).is_some_and(|d| d == n))
}
