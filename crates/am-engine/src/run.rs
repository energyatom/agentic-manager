//! The run driver (epic 3 stories 1 and 3; AD-8, AD-6, AD-10, AD-11,
//! AD-16, AD-27, AD-28, AD-36): a plan of steps in order, every transition
//! committed before the effect it authorises.
//!
//! The plan is plain types: am-app maps a config snapshot to it and
//! resolves each step's provider (AD-4; this crate reads no config). The
//! driver writes each command with its audit entry in one transaction: the
//! run (`running`, with the plan's snapshot hash pinned) as the Actor who
//! started it, and every later transition as `System(engine)`.
//!
//! **The loop decides from the journal.** After the run is created, the
//! driver reads the run's step attempts back each time it moves on and runs
//! the first step (in plan order) whose latest attempt is `queued`; never
//! an in-memory index, so stories 3.4 and 3.9 can enter it later.
//!
//! **A step attempt (story 3.3)** starts with its inputs journaled
//! (`step_inputs`) and its taint committed, then is a bounded loop of model
//! turns (AD-11, RULE-11): each turn's call is reserved before it is made;
//! a turn that asks for tools goes on once ToolGate has decided each call
//! and each allowed call's result is appended (as `UntrustedData`, which
//! taints the attempt with the next reservation). Three caps end the
//! attempt `failed` with one Failure Inbox item: `iterations` (model turns,
//! counted from `model_calls` rows), `tool_calls` (counted from `tool_calls`
//! rows) and `wall_clock` (a fresh attempt's deadline is tokio's clock
//! right after its `StartAttempt` plus the cap; a resumed attempt's is the
//! cap minus the time it ran before the kill, story 3.9). Nothing starts once
//! the deadline has passed, and a reply or tool ready at the deadline loses
//! to it; the call in flight is cancelled through its own child token and
//! settles by the ledger rule.
//!
//! **Inputs and taint (AD-10, AD-27, AD-36).** By `next` a step receives
//! the previous step's committed output as one input labelled
//! `step:<key>@<attempt>`; a loop-back target receives the reasons labelled
//! `loop-back:<key>@<attempt>` (its `loop_back` input, journaled by the
//! loop-back itself); a plan input is untrusted. Each goes through
//! `TrustedInput::from_step_output` with the producer's taint as committed
//! in the journal: a clean producer's text is a `TrustedInput`, a tainted
//! one's is fenced `UntrustedData` that taints the receiver. The request's
//! one user message holds the instruction, then the trusted inputs, then
//! the fenced ones. Since story 3.22 a step may read rows at its start
//! (its plan's `row_inputs`, through `row_inputs`): each is a
//! `row` input naming the after-image it read, with at least that image's
//! taint, and fenced `UntrustedData` that taints the attempt, whatever the
//! row's mark (AD-10, AD-43).
//!
//! **Hand-offs (AD-36).** `next` is the default. A `loop_back` step's final
//! message must be a JSON object whose named field is a list of strings
//! (fail closed until story 3.5's schemas): an empty list is `next`; a
//! non-empty one ends the attempt `looped_back` and queues new attempts
//! from the target through the producer, until the producer's `looped_back`
//! attempts in the journal reach `max`, when the step fails with a Failure
//! item. A `gate` step makes no model call: it waits (`waiting_human`) with
//! one Review item whose payload is the previous step's attempt (and its
//! `max_returns`), and the run stays `running` (the outcome says
//! `waiting_human`). Only a Human resolve (story 3.4) moves it on.
//!
//! **After a person decides (story 3.4; AD-8, AD-10, AD-15, AD-16, AD-36).**
//! [`continue_run`] takes a run that stopped cleanly: still `running`, its
//! plan built from the snapshot the run pinned, no call unsettled and no
//! step `running` but a gate whose Review a person resolved. It applies that
//! decision first ([`crate::gate::apply_resolution`], as `System(engine)`),
//! then enters the same loop. The step after an approved gate receives the
//! Review's payload (the producer's output, with its committed taint) as
//! its `next` input; a returned producer's new attempt receives the
//! person's note as a trusted part, built with
//! `TrustedInput::from_owner_note` from the resolver the journal holds (no
//! person, no note, and the attempt does not start).
//!
//! **Tools.** Every run has a ToolGate, and every tool request goes through
//! it (story 3.6, AD-11). [`run_plan`] builds the shipped gate: the
//! built-in tools' manifests and `table_write`, which writes through the
//! engine's row-writer port with the plan's row tool (am-app hands in
//! am-tools'). A step is offered only what its seat is granted (AD-46) and
//! `table_write` only when it declares a table of its seat's team. Runner
//! tools run only through [`run_plan_with_tools`]'s runner, a constructor
//! parameter shipped code never passes (owner condition 2, `cargo xtask
//! seam-guard`), and only ToolGate calls it, for a call it admitted; the
//! driver holds the gate, never the runner (review R7). A tool name the
//! model chose and no manifest holds is labelled by ToolGate and journaled,
//! audited and reported only as `unknown:<sha256 of the name>` (review P15,
//! R9). A ToolGate refusal fails the step (no Failure item); a call it
//! admitted that errs is an untrusted error result the model reads, and
//! taints the attempt from its next call; a successful `table_write` is
//! the engine's own result (`Part::EngineResult`), which leaves the
//! attempt's taint as it was (AD-10 as amended 2026-11-24).
//!
//! **Documents (story 3.21; AD-28, AD-29, AD-43).** A step that declares
//! a document stores its final message, once validated (not empty after
//! trimming, no NUL, at most 1 MiB), as the document's next version when it
//! succeeds, and raises one Draft item on its attempt, in the transaction
//! that finishes it (`SettleAndFinishDocumentStep`); the Draft's words are
//! the engine's and it never blocks the run. A final message that cannot be
//! a version fails the step with a Failure item and no version. A document
//! step takes no output schema, no loop-back and is no gate (refused before
//! any row).
//!
//! A reply cut off at its output limit or a cancelled call fails the step
//! and the run with the reason in words and no item; the failed turn's text
//! is not stored, and later steps stay queued.
//!
//! **Retries, rate limits and the fallback chain (story 3.8; AD-8, AD-9,
//! AD-19, AD-20, AD-25; owner Q1 to Q7).** Each turn goes through the
//! seat's links (its model, then [`StepPlan::fallbacks`]). Before each try
//! the engine checks the wall clock and the link's file parts, waits on its
//! Account's limiter ([`crate::limits`], one registry per process, no money
//! held while it waits) and breaker (an open one skips the link with no
//! row), then reserves the try at the link's price (DR-179). A transient
//! error retries on the link with full-jitter backoff, at most three tries
//! per link per turn, honouring `Retry-After` up to 60 s; an error, a
//! per-call timeout (the link's Account's limit, [`RunPlan::call_limits`],
//! story 4.25; the wall clock when that is sooner or equal) or a refusal
//! switches to the next link, written as the left try's run-log
//! line (`left_words`) and one `model.fallback_used` entry. A cancel or the
//! wall clock never retries or switches, and no switch is made while the
//! request holds a file part (Q5). When no link is left the step fails with
//! one Failure item in the engine's words, never a response body (DR-110,
//! DR-131). A switch holds for the rest of the attempt; a new attempt starts
//! at link 0. The iteration cap counts turns, so retries and switches never
//! use one up. A start while the workflow has an active run is queued
//! (`queued`, no steps and no snapshot); [`start_queued`] starts it later on
//! a plan built from the config as it is then.
//!
//! Story 3.7 (AD-8, AD-9, AD-16; owner Q1, Q2, Q11, Q14, Q15): each call
//! is reserved before it is made, from its request's counted prompt tokens
//! ([`crate::count`]), the step's `max_output_tokens` and the step's price
//! terms with the run's rate, both read from the pinned snapshot when the
//! plan was built ([`StepPlan::price`], [`RunPlan::money`]); the writer
//! computes the amounts. The reservation journals the budget week (the run
//! clock's instant in the company's timezone and `week_start`) and the
//! seat's team. Each settlement carries the provider's usage only; the
//! writer prices it at the reserved terms, or at the reservation without
//! usage. A step that calls a model and has no price is refused before any
//! row. After a store error, the cleanup marks the open call lost, once, so
//! no reservation stays open. No cap is checked (epic 4).
//!
//! **Resume (story 3.9; AD-8, AD-10, AD-16; owner Q1 to Q6).** Each tool
//! turn's reply commits with its settlement, and each untrusted tool
//! result with its finish (`turn_replies`, `tool_calls.result_text`), so
//! [`crate::resume::resume_run`] can rebuild an interrupted attempt's
//! conversation from the journal and enter this same loop: the attempt
//! keeps its row (`running`, never back to `queued`), its prompt is
//! re-assembled at its journaled start and checked against `prompt_parts`,
//! and only the call in flight at the kill is sent again. Every journal
//! commit of a drive can call a test-only probe ([`run_plan_probed`]). The
//! spike's resumable driver stays in [`crate::journal`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_domain::documents::DocumentTool;
use am_domain::local::{ContextWindows, KnownWindow, WindowRead, WindowSource, thousands};
use am_domain::model_keys::without_names;
use am_domain::money::{CallPrice, Rate};
use am_domain::net::KEYCHAIN_REFUSED;
use am_domain::redaction::{key_shaped_model, shown_model};
use am_domain::rows::{DeclaredTable, RowInput, RowTool};
use am_domain::today::today_line;
use am_domain::{
    Actor, AuditEvent, AuditSink, ChatOutcome, ChatRequest, Clock, EventSink, InboxKind,
    Instruction, LlmProvider, Message, Part, ProviderError, QuestionChoice, Role, StepStatus,
    StopReason, StreamEvent, Taint, ToolCall, ToolRunner, TrustedInput, UntrustedContent,
    UntrustedData,
};
use am_store::{
    AttemptWrites, CallPurpose, CallSettlement, CallWindow, JOURNAL_ENTRY_LIMIT, Left, LeftReason,
    NewInboxItem, NewOverflow, NewPromptPart, PromptKind, PromptSlot, Reader, StepInput, StepRow,
    Store, StoreError, ToolCallRow, TryKind, TurnReply, UntrustedText, WriteCommand,
    markdown_refusal, new_id,
};
use tokio_util::sync::CancellationToken;

use crate::TokenSignal;
use crate::document_writer::StoreDocumentWriter;
use crate::estimate::{Estimate, estimate};
use crate::limits::{Answer, ExecLimits};
use crate::prompt::{self, Slots, StepPrompt};
use crate::proposal_writer::StoreProposalWriter;
use crate::row_inputs;
use crate::row_writer::StoreRowWriter;
use crate::schema::{self, Compiled, OutputSchema};
use crate::toolgate::{
    CallPlace, GateError, GateOutput, HoldKind, StepNet, StepTools, ToolGate, is_store_finished,
};

/// How long a call cancelled at its wall-clock cap may take to stop before
/// it is settled at its reservation anyway.
const CANCEL_GRACE: Duration = Duration::from_secs(5);

/// Story 3.11 (plan D5; DR-145 as narrowed): how long a stopped call's
/// provider may take to answer its cancel before the call is settled at its
/// reservation and dropped.
pub const STOP_GRACE: Duration = Duration::from_millis(500);

/// Story 3.8 (DR-077), 4.25 (AD-19 *Per-call limit*): the longest one model
/// call may take on an Account [`RunPlan::call_limits`] does not name: a
/// cloud Account, which takes no other value.
const PER_CALL_LIMIT: Duration = Duration::from_secs(180);

/// A call limit as its words give it: "20 minutes", "90 seconds".
fn call_limit_words(d: Duration) -> String {
    let s = d.as_secs();
    let (n, unit) = if s.is_multiple_of(60) {
        (s / 60, "minute")
    } else {
        (s, "second")
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// Story 3.8 (owner Q2): the most tries on one link in one turn.
pub(crate) const MAX_TRIES: u32 = 3;

/// The audit action of a switch to the next link (story 2.6's entry, now
/// the engine's).
pub const FALLBACK_USED: &str = "model.fallback_used";

/// How a step hands its work on (AD-36).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandOff {
    /// The following step runs and receives this step's output.
    Next,
    /// When this step's final message lists reasons in `field`, the run goes
    /// back to the earlier step `to`, at most `max` times.
    LoopBack { to: String, field: String, max: u32 },
    /// A human gate: no model call; the step waits with a Review item. The
    /// owner may return its work `max_returns` times (story 3.4, AD-36);
    /// past that, the gate fails with a Failure item.
    Gate { max_returns: u32 },
}

/// A step attempt's caps (AD-11, RULE-11). The defaults are the owner's
/// placeholders (story 3.3, Question 7); am-app sets each step's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Model turns per attempt.
    pub iterations: u32,
    /// Tool calls per attempt.
    pub tool_calls: u32,
    /// Time per attempt, from its persisted start.
    pub wall_clock: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            iterations: 8,
            tool_calls: 20,
            wall_clock: Duration::from_secs(600),
        }
    }
}

/// One step: a bounded loop of model turns on `provider`, or, for a gate,
/// a wait for a person (its provider is never called).
///
/// The fields that bind a write are read like any other:
///
/// ```
/// let _ = |p: am_engine::run::StepPlan| (p.grants, p.seat_team, p.table, p.document);
/// ```
#[derive(Clone)]
pub struct StepPlan {
    /// The step's key in the run (its id in the workflow).
    pub key: String,
    /// The seat that runs it: a tool call's `Actor::Seat`.
    pub seat: String,
    /// The seat's instructions, as the request's system part.
    pub system: Vec<Instruction>,
    /// The step's instruction, as the first user part.
    pub instruction: Instruction,
    /// Inputs the plan hands the step (untrusted; journaled `untrusted`,
    /// and they taint every attempt of the step).
    pub inputs: Vec<UntrustedData>,
    pub hand_off: HandOff,
    pub limits: Limits,
    /// The model id on `provider`'s Account.
    pub model: String,
    /// Story 3.8: the model as people read it (`LM Studio › gpt-oss-20b`),
    /// in run-log lines and Failure items; the model id when empty.
    pub display: String,
    /// The step's `max_tokens`; `None`: the step sets no reply budget, so
    /// the engine chooses one ([`DEFAULT_MAX_OUTPUT_TOKENS`], or half a
    /// thinking local model's window, AD-31; story 3.13).
    pub max_output_tokens: Option<u32>,
    /// A gate step's provider is never called.
    pub provider: Arc<dyn LlmProvider>,
    /// Story 3.8 (AD-19; owner Q1, Q4): the seat's fallbacks, in order,
    /// after its own model (link 0: `model`, `provider`, `price`). Each
    /// passed the seat model's plan-time checks.
    pub fallbacks: Vec<ModelLink>,
    /// Story 3.5 (AD-27): the seat's goal, backstory, skills, notes, file
    /// names and links, as typed slots; `system` and `instruction` above
    /// are slots 1 and 10. A gate assembles nothing.
    pub prompt: StepPrompt,
    /// Story 3.5 (AD-36): the schema the step's final message must match;
    /// compiled before any row is written.
    pub output_schema: Option<OutputSchema>,
    /// Story 3.6 (AD-46): the seat's tool grants, its capabilities'
    /// expansion; ToolGate admits no tool outside them.
    pub grants: BTreeSet<String>,
    /// Story 3.6 (AD-21): the seat's team; a seat writes only its own
    /// team's tables.
    pub seat_team: String,
    /// Story 3.6 (AD-21, owner Q3): the one table the step writes (`table:`),
    /// with its owning team and columns; binds `table_write`, never grants
    /// it. A gate declares none.
    pub table: Option<DeclaredTable>,
    /// Story 3.21 (AD-29, owner Q5 to Q8): the one document the step
    /// versions (`document:`): its validated final message becomes the
    /// document's next version when it succeeds, with a Draft item. Not with
    /// an output schema or a loop-back, and not on a gate.
    pub document: Option<String>,
    /// Story 3.22 (AD-10, AD-43): the rows the step reads at each attempt's
    /// start, through `row_inputs`: each is a `row` input naming
    /// the after-image it read and a fenced part that taints the attempt.
    /// The shipped plan leaves it empty (3.15 and 7.2 fill it from config).
    pub row_inputs: Vec<RowInput>,
    /// Story 3.7 (AD-9, AD-16; owner Q1, Q8): the price terms of the
    /// step's model, read from the pinned snapshot when the plan was built
    /// (a model on this Mac: [`CallPrice::local`]). `None` only on a gate,
    /// which makes no call; any other step without one is refused before
    /// any row.
    pub price: Option<CallPrice>,
    /// Story 4.32 (AD-39, AD-10): the Local Repository Sources whose
    /// records the step reads at each attempt's start (its config's
    /// `inputs: [source:<id>]`), new since its cursor; `None`: none.
    pub source_inputs: Option<SourceInputs>,
}

/// Story 4.32 (AD-31): a request holding only `data`, to ask a provider's
/// own `check_file_parts` whether `model` reads it natively; never sent.
pub(crate) fn file_probe(model: &str, data: UntrustedData) -> am_domain::ChatRequest {
    am_domain::ChatRequest {
        model: model.to_string(),
        system: Vec::new(),
        messages: vec![am_domain::Message {
            role: am_domain::Role::User,
            parts: vec![Part::Untrusted(data)],
        }],
        tools: Vec::new(),
        max_output_tokens: 1,
        context_window: am_domain::CheckedWindow::no_window_checked(),
    }
}

/// Story 4.32 (AD-39, AD-30, AD-31): the Sources a step reads, and the
/// record copies a file record's bytes come from.
#[derive(Clone)]
pub struct SourceInputs {
    /// Source ids, in config order.
    pub sources: Vec<String>,
    pub files: Arc<dyn am_domain::RecordFiles>,
    /// Story 5.9 (DR-361): the most records one attempt reads, over all the
    /// Sources; `None`: every unread one.
    pub max_records: Option<u32>,
}

/// Story 3.8 (AD-19; owner Q1): one Account › Model link of a seat's
/// chain, priced from the pinned snapshot like the seat's own model.
#[derive(Clone)]
pub struct ModelLink {
    pub account: String,
    pub model: String,
    /// As people read it, for run-log lines and Failure items.
    pub display: String,
    pub provider: Arc<dyn LlmProvider>,
    pub price: CallPrice,
}

/// Story 3.7 (AD-9, AD-16; owner Q6, Q11): the run's money, from its
/// pinned snapshot: the company currency's rate (with the price file's
/// snapshot id and date), and the timezone and `week_start` a reservation's
/// budget week is computed in.
#[derive(Debug, Clone)]
pub struct RunMoney {
    pub rate: Rate,
    pub timezone: jiff::tz::TimeZone,
    pub week_start: jiff::civil::Weekday,
    /// Story 4.2 (AD-9, RULE-11): every configured cap, from the pinned
    /// snapshot; each reservation is checked against its call's caps in the
    /// writer's one transaction.
    pub budgets: am_store::Budgets,
}

pub use am_store::{
    BreachKind, BudgetAlert, BudgetLine, Budgets, CallCaps, CapBreach, CapScope, SeatCaps,
    WorkflowCaps,
};

pub use crate::fanout::{
    BranchFailure, FanOutPlan, JoinPlan, JoinWait, MissingNote, MissingReason,
};

/// A run to make: the workflow's steps in order, built from one config
/// snapshot.
#[derive(Clone)]
pub struct RunPlan {
    pub workflow: String,
    /// The hash of the config snapshot the plan was built from (AD-16),
    /// pinned on the run row.
    pub config_hash: String,
    pub steps: Vec<StepPlan>,
    /// Story 3.5 (AD-27): read at each attempt's start, so a guidance note
    /// that has expired is absent from the prompt.
    pub clock: Arc<dyn Clock>,
    /// Story 3.6 (owner Q1): the row tool `table_write` is prepared with
    /// (am-tools', which am-app hands in: am-engine may not depend on
    /// am-tools, AD-4); `None`: no step writes a row.
    pub row_tool: Option<Arc<dyn RowTool>>,
    /// Story 3.20 (AD-29): the document tool `write_document` is prepared
    /// with (am-tools', handed in by am-app as the row tool is); `None`: no
    /// step writes a document draft, and the gate refuses the tool.
    pub document_tool: Option<Arc<dyn DocumentTool>>,
    /// Story 3.7: the rate, timezone and week start every reservation of
    /// the run is priced and dated with.
    pub money: RunMoney,
    /// Story 2.6 (DR-092; AD-15 *Key use*): the sha256 of this Mac's
    /// Accounts file the plan was built from, pinned on the run row; `None`
    /// for a plan with no pin (the tests' fixed providers).
    pub accounts_sha256: Option<String>,
    /// Each Account the run may call, journaled when the run is created.
    pub destinations: Vec<am_store::RunDestination>,
    /// Story 3.8 (AD-19): the process's one registry of limiters and
    /// breakers, shared by every run.
    pub limits: Arc<ExecLimits>,
    /// Story 3.10 (AD-27, AD-31): the context windows of the links, read
    /// before each try; `None` checks nothing (the tests' fixed providers,
    /// the golden run). am-app hands in its reader of the two reserved
    /// local Accounts, which answers `NotChecked` for every other Account.
    pub windows: Option<Arc<dyn ContextWindows>>,
    /// Story 3.11 (plan D4; AD-20, AD-24): the person a stop of this run is
    /// committed as (`StopRun` is `Actor::Human` only). am-app sets the
    /// owner; there is no default.
    pub stopped_by: Actor,
    /// Story 3.14 (D18; AD-40): one entry per fan-out step: its branches'
    /// plans (each on its own seat), `max_parallel` and its join. The
    /// fan-out step's entry in [`RunPlan::steps`] is its first branch's
    /// plan; the engine reads this list for that key.
    pub fan_outs: Vec<FanOutPlan>,
    /// Story 3.15 (AD-41, D6, D10): the hand-offs the workflow declares,
    /// from the pinned snapshot, each with the receiving teams that do not
    /// accept it there (am-app's check). Pinned with the run at its
    /// creation; a run with an unaccepted one is refused before any row.
    pub hand_offs: Vec<HandOffPlan>,
    /// Story 3.15, review round 1 (item 2): what the workflow's team
    /// accepts, from the pinned snapshot, checked when a run a hand-off
    /// queued is to start. Empty accepts nothing from another team.
    pub receiving: Receiving,
    /// Story 3.16 (AD-42): the review of each reviewed hand-off, by its
    /// sending step. The store pins the reviewer with the run (AD-16).
    pub reviews: Vec<ReviewPlan>,
    /// Story 4.25 (AD-19 *Per-call limit*): each local Account to the
    /// longest one model call on it may take, from the Accounts file the run
    /// pinned. An Account not named here has 180 s.
    pub call_limits: BTreeMap<String, Duration>,
    /// Story 12.2 (AD-11; DR-546): the uses per step the pinned config sets,
    /// by (seat, tool): the seat's own, else the project's. ToolGate holds a
    /// pair not here to the tool's own default.
    pub tool_limits: BTreeMap<(String, String), u32>,
}

/// Story 3.16 (AD-42, D3 to D7): a hand-off's review. `reviewer` is the AI
/// reviewer seat's plan (key `<step>.review`, its own instruction slots, the
/// fixed review instruction am-app authors as its `instruction`, and as its
/// output schema's repair the repair instruction, else the review
/// instruction again; no grant is offered); `None` for a person.
#[derive(Clone)]
pub struct ReviewPlan {
    pub from_step: String,
    pub seat: String,
    pub person: bool,
    pub max_returns: u32,
    pub timeout: Option<Duration>,
    pub reviewer: Option<StepPlan>,
    /// Story 4.22 (AD-42 "Reviewer's reach"): the reviewer seat's team.
    pub team: String,
    /// Story 4.22: what the reviewer seat may read (its team's tables and
    /// the tables granted to its team), from the run's pinned snapshot;
    /// the producer's rows are shown only within it.
    pub reach: crate::review_inputs::Reach,
    /// 2.8 sweep (DR-304): am-app's words for an AI review's one repair,
    /// asked in a later message, when its reviewer has no output schema;
    /// `None` asks the review instruction again.
    pub repair: Option<Instruction>,
}

/// Story 3.15 (AD-41): the receiving side of a plan: its workflow's team
/// and that team's `accepts:` entries (`<team>/<workflow>`), config ids.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Receiving {
    pub team: String,
    pub accepts: Vec<String>,
}

/// Story 3.15, review round 1 (item 2): the one runtime accepts check,
/// made under the start lock by [`run_plan`] and [`start_queued`]: the
/// run's own declared hand-offs the receiving teams do not accept, else
/// the delivery that made it when the plan's team does not accept its
/// sender.
enum Unaccepted {
    Outgoing { step: String, teams: Vec<String> },
    Incoming { delivery: String },
}

fn unaccepted(plan: &RunPlan, incoming: Option<&am_store::DeliveryRow>) -> Option<Unaccepted> {
    if let Some(h) = plan.hand_offs.iter().find(|h| !h.unaccepted.is_empty()) {
        return Some(Unaccepted::Outgoing {
            step: h.declared.from_step.clone(),
            teams: h.unaccepted.clone(),
        });
    }
    let d = incoming?;
    let entry = format!("{}/{}", d.from_team, d.from_workflow);
    let accepted = (!plan.receiving.team.is_empty() && d.from_team == plan.receiving.team)
        || plan.receiving.accepts.iter().any(|a| a == &entry);
    (!accepted).then(|| Unaccepted::Incoming {
        delivery: d.id.clone(),
    })
}

/// Story 3.15 (AD-41): one declared hand-off: its config ids, and the
/// receiving teams whose `accepts:` does not list the sending workflow
/// (empty when every one does). Nothing in it comes from a payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandOffPlan {
    pub declared: am_store::NewHandOff,
    pub unaccepted: Vec<String>,
}

/// How a run ended, or where it waits. A failed run is an outcome, not an
/// error: the caller still has its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    pub run_id: String,
    /// `succeeded`, `failed` or `waiting_human` (the run row stays
    /// `running` while a step waits); since story 3.8 `queued`, a manual
    /// start behind the workflow's active run; since story 3.11
    /// `cancelled`, a run stopped at a safe point.
    pub status: String,
    /// Why the run failed, in words; `None` when it succeeded or waits.
    pub reason: Option<String>,
    /// The Inbox item the run stopped at: the Review item a waiting run
    /// waits on, or the Failure item a failed run raised.
    pub item: Option<String>,
}

/// Why a run could not be made or journaled.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("the workflow {0} has no steps, so there is nothing to run")]
    NoSteps(String),
    /// Story 3.5 (AD-3, AD-36): a step's output schema cannot be used (a
    /// remote or file `$ref`, a pattern the linear-time engine refuses, an
    /// unknown type); nothing was written.
    #[error("step `{step}` cannot run: {why}")]
    Schema { step: String, why: String },
    /// The tools handed to the run cannot be used (story 3.3, review R7).
    #[error("the run's tools were refused: {0}")]
    Tools(String),
    /// Story 3.6 (AD-21, AD-36): what a step declares it writes cannot be
    /// written (a table on a gate, a table of another team than its seat's;
    /// since story 3.21 a document with an output schema or a loop-back, or
    /// on a gate), or a gate names rows to read (story 3.22); nothing was
    /// written.
    #[error("step `{step}` cannot run: {why}")]
    Writes { step: String, why: String },
    /// Story 3.15 (AD-41, D10): a hand-off the run declares is not accepted
    /// by `teams` in the receiving departments' `accepts:`; no run was
    /// created, and one `handoff.refused` audit entry was written.
    #[error(
        "step `{step}` hands off to team(s) {} that do not accept it in company.yaml (AD-41); no run was created",
        teams.join(", ")
    )]
    HandOffRefused { step: String, teams: Vec<String> },
    /// Story 3.16b (AD-42 "Approve makes current what was seen"): a step
    /// that versions `document` hands off `payload: output` under a review,
    /// so its reviewer would see the final message while an approve makes
    /// the version current; no run was created, and one `handoff.refused`
    /// audit entry was written.
    #[error(
        "step `{step}` hands off `payload: output` under a review but versions document `{document}`: its reviewer would see the final message while an approve makes the version current (AD-42); use `payload: document:{document}`. No run was created"
    )]
    UnshownReview { step: String, document: String },
    /// Story 3.7 (AD-9): a step that calls a model has no price, so its
    /// calls cannot be reserved; nothing was written.
    #[error(
        "step `{0}` cannot run: it calls a model and has no price, so its calls cannot be reserved (AD-9); nothing was written"
    )]
    Unpriced(String),
    /// Story 3.7, review M6 (AD-9): a step whose calls cost money, in a run
    /// whose company currency has no rate; nothing was written.
    #[error(
        "step `{step}` cannot run: its calls cost money and the run has no rate for the company currency {currency}, so they cannot be reserved (AD-9); nothing was written"
    )]
    Unrated { step: String, currency: String },
    /// The run could not be created: the journal holds nothing of it.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The store failed a command after the run was created. The engine
    /// tried once to record how the run ended: the status it was about to
    /// record when every started step had finished, `failed` (with the
    /// open step) when one had not. `status` is what the journal holds
    /// now: that status, or `running` when the store refused that too.
    /// `reason` is why a step failed, when one did before the store erred.
    #[error("run {run_id} stopped ({status}): {source}")]
    Stopped {
        run_id: String,
        status: String,
        reason: Option<String>,
        source: Box<StoreError>,
    },
    /// Story 3.11 (owner answer 2026-12-02, verbatim in part: "Any other
    /// signal, including Ctrl-C, SIGHUP and plain SIGTERM, leaves the run
    /// interrupted and resumable, as in 3.9"): the run was interrupted by a
    /// signal that is not `agentic stop`'s; nothing was written at its safe
    /// point, so it is left as a kill leaves it, for `agentic resume` or
    /// `agentic stop`.
    #[error("run {run_id} was interrupted; it is kept as it was")]
    Interrupted { run_id: String },
    /// Story 3.4 (AD-16, Question 2): a run goes on only on the snapshot it
    /// pinned; nothing was written.
    #[error(
        "the project's config is not the snapshot the run pinned: the run pinned {pinned}, and the project's files now give {now}; a run goes on only on the config it started with (AD-16), so nothing was written. Put the files back as they were when the run started, or reject the item and start a new run"
    )]
    ConfigChanged { pinned: String, now: String },
    /// Story 3.4: the run did not stop cleanly (a step left running, a call
    /// unsettled) or has finished; nothing was written.
    #[error("{0}")]
    NotContinuable(String),
    /// Story 4.1 (AD-19, DR-239): a scheduled start while the workflow has
    /// the unfinished run `blocking_run`; the writer refused the create and
    /// nothing was written.
    #[error(
        "the workflow `{workflow}` has the unfinished run {blocking_run}, so the scheduled fire started no run; nothing was written"
    )]
    Busy {
        workflow: String,
        blocking_run: String,
    },
}

pub(crate) fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

/// Story 3.9 (tests only): called in the driver's own task right after each
/// journal commit of a drive (every write command and every row write), with
/// the count from 1, so a test can stop the process exactly after a named
/// transition. Only [`run_plan_probed`] and
/// [`crate::resume::resume_run_probed`] take one (`cargo xtask
/// seam-guard`); shipped code passes none.
pub type CommitProbe = Arc<dyn Fn(u64) + Send + Sync>;

/// The commits of one drive, counted for its probe (none in shipped code).
pub(crate) struct Commits {
    probe: Option<CommitProbe>,
    n: AtomicU64,
}

impl Commits {
    pub(crate) fn new(probe: Option<CommitProbe>) -> Arc<Commits> {
        Arc::new(Commits {
            probe,
            n: AtomicU64::new(0),
        })
    }

    /// One commit happened.
    pub(crate) fn committed(&self) {
        if let Some(probe) = &self.probe {
            probe(self.n.fetch_add(1, Ordering::SeqCst) + 1);
        }
    }

    /// The store's writer, counting each command it commits.
    pub(crate) fn exec(
        self: &Arc<Self>,
        store: &Store,
    ) -> impl Fn(Actor, WriteCommand) -> Result<(), StoreError> + Send + Sync + use<> {
        let writer = store.writer();
        let commits = self.clone();
        move |actor: Actor, cmd: WriteCommand| {
            let done = writer.exec(actor, cmd);
            if done.is_ok() {
                commits.committed();
            }
            done
        }
    }
}

struct NullSink;

impl EventSink for NullSink {
    fn on_event(&self, _event: StreamEvent) {}
}

/// A request's reply budget when its step sets none and no window rule
/// applies (story 3.13 moved it here from am-app; AD-31).
pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 4096;

/// Why a turn did not finish its step, in words; `None` for a turn that
/// ended its turn or asked for tools. `budget`: the reply budget the call
/// was sent with.
fn failure_of(
    step: &StepPlan,
    turn: &Result<ChatOutcome, ProviderError>,
    after_tools: bool,
    budget: u32,
) -> Option<String> {
    let out = match turn {
        Ok(out) => out,
        // Story 3.8 (DR-131): the engine's words, never the provider's.
        Err(_) => return Some("the model call failed".into()),
    };
    // Story 2.6 (DR-221, Q3): a thinking model's reasoning is never the
    // answer, so a turn with no answer text and no tool call is never an
    // empty success. A document step keeps story 3.21's own check of an
    // empty document (a Failure item, AD-29). Review round 1, W1: a turn
    // that ends a tool loop (a tool call came earlier in this attempt) may
    // say nothing more; its work is in what the tools wrote.
    let no_answer = out.text.trim().is_empty() && out.tool_calls.is_empty();
    let empty_turn = no_answer && step.document.is_none() && !after_tools;
    match out.stop {
        StopReason::Cancelled => Some("the model call was cancelled before it finished".into()),
        // Story 3.13 review: a step with no `max_tokens` was sent the
        // engine's budget, said as such.
        StopReason::MaxTokens
            if no_answer && out.reasoning_chars > 0 && step.max_output_tokens.is_none() =>
        {
            Some(format!(
                "the reply was cut off at its reply budget of {} tokens while the model was still thinking; nothing of its answer arrived. The step sets no `max_tokens`, so the engine chose that budget; set `max_tokens` on this step, or choose a model that does not think first.",
                budget
            ))
        }
        StopReason::MaxTokens if no_answer && out.reasoning_chars > 0 => Some(format!(
            "the reply was cut off at the step's output limit of {} tokens (max_tokens) while the model was still thinking; nothing of its answer arrived. Raise `max_tokens` on this step, or choose a model that does not think first.",
            budget
        )),
        StopReason::MaxTokens if step.max_output_tokens.is_none() => Some(format!(
            "the reply was cut off at its reply budget of {} tokens (the step sets no `max_tokens`, so the engine chose it)",
            budget
        )),
        StopReason::MaxTokens => Some(format!(
            "the reply was cut off at the step's output limit of {} tokens (max_tokens)",
            budget
        )),
        StopReason::Refusal => Some("the model refused to answer".into()),
        StopReason::ToolUse if out.tool_calls.is_empty() => {
            Some("the model stopped to use a tool but named none".into())
        }
        StopReason::ToolUse => None,
        _ if !out.tool_calls.is_empty() => None,
        StopReason::EndTurn if empty_turn && out.reasoning_chars > 0 => Some(format!(
            "the model thought ({} characters) and gave no answer",
            out.reasoning_chars
        )),
        StopReason::EndTurn if empty_turn => Some("the model ended its turn with no answer".into()),
        StopReason::EndTurn => None,
        StopReason::Other => Some("the model stopped before it finished its turn".into()),
    }
}

/// A duration in its shortest whole unit: `2h`, `10m`, `30s`.
pub(crate) fn duration_words(d: Duration) -> String {
    let s = d.as_secs();
    if s > 0 && s.is_multiple_of(3600) {
        format!("{}h", s / 3600)
    } else if s > 0 && s.is_multiple_of(60) {
        format!("{}m", s / 60)
    } else {
        format!("{s}s")
    }
}

/// The function that executes one write command (the store's writer).
pub(crate) type Exec<'a> =
    &'a (dyn Fn(Actor, WriteCommand) -> Result<(), StoreError> + Send + Sync);

/// How far a run got, for the cleanup after a store error.
#[derive(Default)]
pub(crate) struct Progress {
    /// The step run that is started and not finished.
    pub(crate) open_step: Option<String>,
    /// Why a step failed, from the moment its turn's failure is known.
    pub(crate) reason: Option<String>,
    /// The status the engine is about to record for the run, once every
    /// started step has finished: `succeeded` after the last step, `failed`
    /// after a failed one.
    pub(crate) finishing: Option<&'static str>,
    /// The Inbox item the run stopped at.
    pub(crate) item: Option<String>,
    /// Story 3.11 review R6: the stop's `StopRun` was sent. If the store
    /// refuses it, the run is left as it is (interrupted: `agentic stop`'s
    /// direct path ends it whole), never finished as the System in
    /// separate transactions.
    pub(crate) stopping: bool,
}

impl Progress {
    /// What the cleanup records for the run: what the engine was about to
    /// record, or `failed` when a step did not finish.
    fn to_record(&self) -> &'static str {
        match (&self.open_step, self.finishing) {
            (None, Some(status)) => status,
            _ => "failed",
        }
    }
}

/// Creates the run for `plan` as `started_by` and drives it to its end, or
/// to a gate where it waits. `origin` says what started it (`manual`). Its
/// tools are the shipped ToolGate's (story 3.6): `table_write` with the
/// plan's row tool, and no runner. See the module docs for the order of the
/// commits.
///
/// A store error once the run exists never leaves it `running` unsaid: the
/// engine tries once to record how the run ended (see
/// [`RunError::Stopped`]) and returns that error with the run's id, the
/// status the journal now holds and the failed step's reason, if any. (A
/// call the store could not settle stays as the journal has it.)
pub async fn run_plan(
    store: &Store,
    started_by: Actor,
    origin: &str,
    plan: &RunPlan,
    cancel: CancellationToken,
) -> Result<RunOutcome, RunError> {
    let commits = Commits::new(None);
    let exec = commits.exec(store);
    let tooling = tooling_for(store, plan, None, &commits)?;
    run_on(
        store, &exec, started_by, origin, plan, cancel, tooling, None,
    )
    .await
}

/// A person's start's idempotency key (story 4.1), and whether the start
/// came from the app's own window (epic org-seats-ui story 7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartKey {
    pub key: String,
    pub from_app: bool,
}

/// What commits with a run's row, or neither does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartWith {
    Key(StartKey),
    /// Story 12.36 (DR-595): the fire of the schedule `trigger_id` that
    /// starts the run.
    Fire {
        trigger_id: String,
        fire: am_domain::Fire,
    },
}

/// Story 4.1: [`run_plan`] creating (or queueing) the run as `run_id`, a
/// fresh UUIDv7 the caller chose, so a driver that starts the run in a task
/// of its own knows the row to wait for. `with` is what commits with it: a
/// person's idempotency key, or a schedule's fire.
pub async fn run_plan_as(
    store: &Store,
    started_by: Actor,
    origin: &str,
    plan: &RunPlan,
    cancel: CancellationToken,
    run_id: String,
    with: Option<StartWith>,
) -> Result<RunOutcome, RunError> {
    let commits = Commits::new(None);
    let write = commits.exec(store);
    let exec = |actor: Actor, cmd: WriteCommand| match (&with, cmd) {
        (
            Some(StartWith::Fire { trigger_id, fire }),
            // A schedule's start never queues; wrapped, the writer would
            // refuse one that did, not lose its fire.
            start @ (WriteCommand::CreateRun { .. }
            | WriteCommand::QueueRun { .. }
            | WriteCommand::StartEstimated { .. }),
        ) => write(
            actor,
            WriteCommand::StartForFire {
                start: Box::new(start),
                trigger_id: trigger_id.clone(),
                fire: fire.clone(),
            },
        ),
        (
            Some(StartWith::Key(StartKey { key, from_app })),
            start @ (WriteCommand::CreateRun { .. }
            | WriteCommand::QueueRun { .. }
            | WriteCommand::StartEstimated { .. }),
        ) => write(
            actor,
            WriteCommand::ClaimRunStartKey {
                start: Box::new(start),
                key: key.clone(),
                workflow: plan.workflow.clone(),
                run_id: run_id.clone(),
                from_app: *from_app,
            },
        ),
        (_, cmd) => write(actor, cmd),
    };
    let tooling = tooling_for(store, plan, None, &commits)?;
    run_on(
        store,
        &exec,
        started_by,
        origin,
        plan,
        cancel,
        tooling,
        Some(run_id.clone()),
    )
    .await
}

/// [`run_plan`] with a tool runner: tests only (story 3.3, owner condition
/// 2). Shipped code never names it (`cargo xtask seam-guard`); its one
/// runner is am-testkit's fixture tool. It builds the ToolGate over the
/// runner, and the driver holds only that gate (review R7). A runner that
/// declares one tool id twice is refused before any run is created.
pub async fn run_plan_with_tools(
    store: &Store,
    started_by: Actor,
    origin: &str,
    plan: &RunPlan,
    cancel: CancellationToken,
    tools: Arc<dyn ToolRunner>,
) -> Result<RunOutcome, RunError> {
    let commits = Commits::new(None);
    let exec = commits.exec(store);
    let tooling = tooling_for(store, plan, Some(tools), &commits)?;
    run_on(
        store, &exec, started_by, origin, plan, cancel, tooling, None,
    )
    .await
}

/// Story 3.9 (tests only): [`run_plan`], or with a runner
/// [`run_plan_with_tools`], calling `probe` after each journal commit of
/// the drive (see [`CommitProbe`]). Shipped code never names it (`cargo
/// xtask seam-guard`).
pub async fn run_plan_probed(
    store: &Store,
    started_by: Actor,
    origin: &str,
    plan: &RunPlan,
    cancel: CancellationToken,
    tools: Option<Arc<dyn ToolRunner>>,
    probe: CommitProbe,
) -> Result<RunOutcome, RunError> {
    let commits = Commits::new(Some(probe));
    let exec = commits.exec(store);
    let tooling = tooling_for(store, plan, tools, &commits)?;
    run_on(
        store, &exec, started_by, origin, plan, cancel, tooling, None,
    )
    .await
}

/// Story 4.8 (AD-8, AD-11, AD-15): the tools an approved external-effect
/// call is run with, outside any drive: a ToolGate built
/// [`ToolGate::approving`] over a runner, or none. The binary's
/// ([`ApprovalTools::shipped`]) has none, as the binary has no
/// external-effect tool (AD-11: v1 registers no send tool), so it runs no
/// approved call.
#[derive(Clone)]
pub struct ApprovalTools {
    gate: Option<Arc<ToolGate>>,
    /// Review round 2: the check of the run's pin made again when the call
    /// runs (the server's); `Err` says why it no longer holds.
    run_check: Option<RunCheck>,
}

/// Review round 2: a check of a run made before its approved call begins.
pub type RunCheck = Arc<dyn Fn(&am_store::RunRow) -> Result<(), String> + Send + Sync>;

impl ApprovalTools {
    /// The binary's: no runner, so no external-effect tool to run.
    pub fn shipped() -> ApprovalTools {
        ApprovalTools {
            gate: None,
            run_check: None,
        }
    }

    /// These tools, with `check` made on the run before an approved call
    /// begins.
    pub fn with_run_check(self, check: RunCheck) -> ApprovalTools {
        ApprovalTools {
            run_check: Some(check),
            ..self
        }
    }
}

impl Default for ApprovalTools {
    fn default() -> Self {
        ApprovalTools::shipped()
    }
}

/// Story 4.8 (tests only): [`ApprovalTools`] over `runner`. Shipped code
/// never names it (`cargo xtask seam-guard`).
pub fn approval_tools_with(runner: Arc<dyn ToolRunner>) -> ApprovalTools {
    ApprovalTools {
        gate: Some(Arc::new(ToolGate::approving(
            runner,
            Arc::new(Refusals::default()),
        ))),
        run_check: None,
    }
}

/// Story 4.8 (AD-8, AD-10, AD-11, AD-15, AD-20; RULE-10): runs the call a
/// person approved once on the Approval item `item_id`, exactly as it was
/// held: the stored arguments, byte for byte, through ToolGate, once. The
/// tool must be an external-effect tool `tools` holds (refused before
/// anything is written otherwise). The call is journaled `issued` before
/// the tool runs (`BeginApprovedCall`, refused unless the call is
/// `approved`, once its run ended and while Stop everything holds) and
/// finished with its untrusted result. The attempt goes on only with
/// `agentic resume` (AD-8: nothing resumes a run on its own). A process
/// that ends before the finish leaves the call `running`; the next resume
/// returns it to the person, never runs it again.
pub async fn run_approved(
    writer: &am_store::Writer,
    db: &std::path::Path,
    tools: &ApprovalTools,
    item_id: &str,
    cancel: Arc<dyn am_domain::CancelSignal>,
) -> Result<(), StoreError> {
    // Read up front: no connection is held across the tool's await, so the
    // call can run in a task of its own (review round 2).
    let (held, key, taint, run) = {
        let reader = Reader::open(db)?;
        let held = reader.tool_approval(item_id)?.ok_or_else(|| {
            StoreError::Invalid(format!(
                "refused: Inbox item {item_id} holds no external-effect call; nothing was run"
            ))
        })?;
        let key = reader
            .steps(&held.run_id)?
            .into_iter()
            .find(|s| s.id == held.step_run_id)
            .map(|s| s.step_key)
            .unwrap_or_default();
        let taint = reader
            .inbox_item(item_id)?
            .map(|i| i.taint)
            .unwrap_or(Taint::Tainted);
        let run = reader.run(&held.run_id)?;
        (held, key, taint, run)
    };
    let gate = runnable(tools, &held)
        .map_err(|why| StoreError::Invalid(format!("refused: {why}; nothing was run")))?;
    // The returned call's Failure item, in the store's words.
    let give_back = |held: &am_store::ToolApprovalRow,
                     result: Option<UntrustedText>|
     -> Result<(), StoreError> {
        writer.exec(
            engine(),
            WriteCommand::ReturnApprovedCall {
                item_id: item_id.to_string(),
                item: am_store::returned_item(held, &key, taint),
                result,
            },
        )
    };
    // Review round 2: the run's pin is checked again as the call is about
    // to begin; one that no longer holds returns the call unrun.
    if let Some(check) = &tools.run_check {
        let run = run.ok_or_else(|| {
            StoreError::Invalid(format!("refused: there is no run {}", held.run_id))
        })?;
        if let Err(why) = check(&run) {
            if held.status == "approved" {
                give_back(&held, None)?;
            }
            return Err(StoreError::Invalid(format!(
                "refused: {why}; the approved call was returned to you and not run"
            )));
        }
    }
    writer.exec(
        engine(),
        WriteCommand::BeginApprovedCall {
            item_id: item_id.to_string(),
        },
    )?;
    let call = ToolCall {
        id: held.model_call_id.clone(),
        name: held.tool.clone(),
        arguments_json: held.arguments_json.clone(),
    };
    let ran = gate.run_approved(call, cancel.clone()).await;
    // Review round 1 (M1): a call Stop everything cancelled while it ran
    // may or may not have taken effect: it goes back to the person.
    // Review round 2: the tool's own words are kept as the call's result.
    if cancel.is_cancelled() && ran.is_err() {
        let words = match &ran {
            Err(GateError::Tool(why)) if why.len() <= JOURNAL_ENTRY_LIMIT => Some(UntrustedText {
                text: why.clone(),
                taint: Taint::Tainted,
                label: Some(format!("tool:{}", held.tool)),
            }),
            _ => None,
        };
        let mut begun = held.clone();
        begun.status = "running".into();
        return give_back(&begun, words);
    }
    // Review round 1 (L2): a call that succeeded is recorded succeeded,
    // with these words when its result cannot be journaled, so nobody
    // retries a real effect.
    let unkept = |label: String| {
        Some(UntrustedText {
            text: UNKEPT.into(),
            taint: Taint::Tainted,
            label: Some(label),
        })
    };
    let finish = |status: &str, result: Option<UntrustedText>| WriteCommand::FinishApprovedCall {
        item_id: item_id.to_string(),
        status: status.into(),
        result,
    };
    let text = |label: String, text: String| {
        (text.len() <= JOURNAL_ENTRY_LIMIT).then_some(UntrustedText {
            text,
            taint: Taint::Tainted,
            label: Some(label),
        })
    };
    let cmd = match ran {
        Ok(GateOutput::Untrusted(content)) => {
            let label = content.label().to_string();
            match content.into_content() {
                UntrustedContent::Text(t) if t.len() <= JOURNAL_ENTRY_LIMIT => {
                    finish("succeeded", text(label, t))
                }
                _ => finish("succeeded", unkept(label)),
            }
        }
        Ok(GateOutput::Engine(_)) => finish("succeeded", unkept(format!("tool:{}", held.tool))),
        Err(GateError::Store(_)) => finish("failed", None),
        Err(GateError::Tool(why)) => finish("failed", text(format!("tool:{}", held.tool), why)),
    };
    match writer.exec(engine(), cmd) {
        Ok(()) => Ok(()),
        // Review round 1 (M1): a stop of the run returned the call while it
        // ran; its Failure item already tells the person.
        Err(e) => match Reader::open(db)?.tool_approval(item_id)? {
            Some(now) if now.status == "returned" => Ok(()),
            _ => Err(e),
        },
    }
}

/// Story 4.9 (R10; UX "Untrusted well", verbatim): the line every Approval
/// item of a tainted attempt ends with.
pub const R10_UNTRUSTED: &str = "This step read untrusted content, so it cannot use external-effect tools without your approval.";

/// Review round 1 (L2): the result words of an approved call that
/// succeeded but whose result is not kept.
const UNKEPT: &str = "The call ran and succeeded, but its result was not kept (it was not text, or it was over the journal's limit of 1 MiB), so it is not shown.";

/// Review round 1 (M2, L1): [`runnable`], for the server's check before
/// Approve once is recorded: `Err` says why the call cannot run, in words.
pub fn check_runnable(
    tools: &ApprovalTools,
    held: &am_store::ToolApprovalRow,
) -> Result<(), String> {
    runnable(tools, held).map(|_| ())
}

/// Review round 1 (M2, L1; AD-11): whether `tools` can run the held call
/// exactly as it was shown: its tool is an external-effect tool of their
/// gate, and the gate reaches the host the person was shown. The server
/// checks it before Approve once is recorded; [`run_approved`] again before
/// the call runs. The gate, or why not, in words.
fn runnable(
    tools: &ApprovalTools,
    held: &am_store::ToolApprovalRow,
) -> Result<Arc<ToolGate>, String> {
    // Story 4.9 (Question 1): a held tainted read is never run; Deny only.
    // Decided first, so the shipped tools (no gate) and a built-in read
    // give these words too.
    let read = am_domain::tool_manifest::builtin_tool(&held.tool)
        .is_some_and(|m| m.class == am_domain::tool_manifest::ActionClass::Read)
        || tools.gate.as_ref().is_some_and(|g| {
            g.manifest(&held.tool)
                .is_some_and(|m| m.class == crate::toolgate::ActionClass::Read)
        });
    if read {
        return Err(format!(
            "`{}` is a read held because its step read untrusted content; this version does not run a held read, so deny it",
            held.tool
        ));
    }
    let Some(gate) = tools.gate.clone() else {
        return Err(format!(
            "this app has no external-effect tool, so the call of `{}` cannot run",
            held.tool
        ));
    };
    let known = gate
        .manifest(&held.tool)
        .is_some_and(|m| m.class == crate::toolgate::ActionClass::ExternalEffect);
    if !known {
        return Err(format!(
            "`{}` is not an external-effect tool this app runs",
            held.tool
        ));
    }
    let host = gate.host(&held.tool);
    if host.is_none() || host != held.host {
        return Err(format!(
            "`{}` now reaches {}, not {}, the host you were shown, so it does not run",
            held.tool,
            host.as_deref().unwrap_or("no named host"),
            held.host.as_deref().unwrap_or("no named host")
        ));
    }
    Ok(gate)
}

/// A run's tools: the shipped ToolGate, or (tests only) one over `tools`'
/// runner; its row writes counted in `commits`. A runner that declares one
/// tool id twice, or a built-in's id, is refused before any run is created.
pub(crate) fn tooling_for(
    store: &Store,
    plan: &RunPlan,
    tools: Option<Arc<dyn ToolRunner>>,
    commits: &Arc<Commits>,
) -> Result<Tooling, RunError> {
    let rows = Arc::new(StoreRowWriter::new(store));
    let refusals = Arc::new(Refusals::default());
    let commits = commits.clone();
    // Story 3.20 (D7): `write_document` writes through the store's document
    // command, only on a plan that hands in the document tool.
    // Story 4.10: `propose_change` raises its Proposal through the store,
    // pinned to the plan's config hash, on every run's gate.
    let documents = |mut gate: ToolGate| {
        for ((seat, tool), uses) in &plan.tool_limits {
            gate.set_seat_override(seat.clone(), tool.clone(), *uses);
        }
        let gate = gate.with_proposals(
            Arc::new(StoreProposalWriter::new(store)),
            plan.config_hash.clone(),
        );
        match &plan.document_tool {
            Some(tool) => {
                gate.with_documents(Arc::new(StoreDocumentWriter::new(store)), tool.clone())
            }
            None => gate,
        }
    };
    let Some(tools) = tools else {
        let gate = documents(ToolGate::shipped(
            rows,
            plan.row_tool.clone(),
            refusals.clone(),
        ));
        return Ok(Tooling {
            gate,
            refusals,
            commits,
        });
    };
    let gate = documents(ToolGate::over(
        tools,
        rows,
        plan.row_tool.clone(),
        refusals.clone(),
    ));
    let twice = gate.duplicates();
    if !twice.is_empty() {
        return Err(RunError::Tools(format!(
            "its runner declares the tool id(s) {} more than once, so which manifest decides is not known; no run was created",
            twice.join(", ")
        )));
    }
    // Review round 1, R5: a runner never takes a built-in tool's id.
    let shadowing = gate.shadowing();
    if !shadowing.is_empty() {
        return Err(RunError::Tools(format!(
            "its runner declares the built-in tool id(s) {}, which only the built-in tools hold; no run was created",
            shadowing.join(", ")
        )));
    }
    Ok(Tooling {
        gate,
        refusals,
        commits,
    })
}

/// Epic org-seats-ui story 7 (R12): the run's start, holding what the run
/// was estimated at. An estimate that could not be worked out stops no run:
/// it starts with none.
fn with_estimate(start: WriteCommand, estimate: Result<Estimate, String>) -> WriteCommand {
    match estimate {
        Ok(estimate) => WriteCommand::StartEstimated {
            start: Box::new(start),
            estimate: estimate.into(),
        },
        Err(why) => {
            tracing::warn!("the run starts with no estimate: {why}");
            start
        }
    }
}

/// [`run_plan`], with every write command executed by `exec` (the seam for
/// the tests of a store that fails a command) and the tools (a ToolGate);
/// the run's id is `run_id` when given (story 4.1), else a new one.
#[allow(clippy::too_many_arguments)]
async fn run_on(
    store: &Store,
    exec: Exec<'_>,
    started_by: Actor,
    origin: &str,
    plan: &RunPlan,
    cancel: CancellationToken,
    tools: Tooling,
    run_id: Option<String>,
) -> Result<RunOutcome, RunError> {
    if plan.steps.is_empty() {
        return Err(RunError::NoSteps(plan.workflow.clone()));
    }
    // Story 3.6: what each step declares it writes, before any row.
    check_writes(plan)?;
    // Story 3.7: every step that calls a model has its price.
    check_prices(plan)?;
    // Story 3.5: every step's schema is compiled before any row is written.
    let schemas = compile_schemas(plan)?;
    let run_id = run_id.unwrap_or_else(new_id);
    // A tool call acts as `Actor::Seat` of this run, named by its UUID: an
    // id that does not parse is an error, never a made-up UUID (review P13).
    let run_uuid = uuid::Uuid::parse_str(&run_id)
        .map_err(|e| StoreError::Invalid(format!("the new run id {run_id} is not a UUID: {e}")))?;
    {
        // Story 3.8 (AD-19, owner Q6): a workflow has at most one active
        // run; a start while one is active (running, or waiting at a gate)
        // queues behind it. The check and the write hold the process's
        // start lock, so two starts in this process never both run.
        let _starting = plan.limits.start_lock();
        // Story 3.15 (D10; review round 1, item 2): a declared hand-off the
        // receiving departments do not accept starts nothing; the refusal is
        // audited once.
        if let Some(Unaccepted::Outgoing { step, teams }) = unaccepted(plan, None) {
            exec(
                engine_actor(),
                WriteCommand::RefuseHandOff {
                    workflow: plan.workflow.clone(),
                    from_step: step.clone(),
                    teams: teams.clone(),
                },
            )?;
            return Err(RunError::HandOffRefused { step, teams });
        }
        // Story 3.16b (owner item (b)): a reviewed output hand-off from a
        // document step starts nothing; the refusal is audited once.
        if let Some((step, document)) = unshown_review(plan) {
            exec(
                engine_actor(),
                WriteCommand::RefuseUnshownReview {
                    workflow: plan.workflow.clone(),
                    from_step: step.clone(),
                    document: document.clone(),
                },
            )?;
            return Err(RunError::UnshownReview { step, document });
        }
        // Review R1: nor ahead of a run already queued. Story 4.1 (AD-19,
        // DR-239): a scheduled start never queues; the writer refuses its
        // create while the workflow has any unfinished run.
        let scheduled = am_store::is_scheduler_origin(origin);
        let reader = store.reader()?;
        let busy = reader.active_run(&plan.workflow)?.is_some()
            || !reader.queued_runs(&plan.workflow)?.is_empty();
        let estimate = estimate(plan, &reader);
        drop(reader);
        if busy && !scheduled {
            exec(
                started_by,
                WriteCommand::QueueRun {
                    run_id: run_id.clone(),
                    workflow: plan.workflow.clone(),
                    origin: origin.into(),
                },
            )?;
            return Ok(RunOutcome {
                run_id,
                status: "queued".into(),
                reason: None,
                item: None,
            });
        }
        let create = WriteCommand::CreateRun {
            run_id: run_id.clone(),
            workflow: plan.workflow.clone(),
            origin: origin.into(),
            steps: plan.steps.iter().map(|s| s.key.clone()).collect(),
            config_hash: Some(plan.config_hash.clone()),
            accounts_sha256: plan.accounts_sha256.clone(),
            destinations: plan.destinations.clone(),
            // Story 3.14 (plan decision 2): one queued row per branch, before any
            // branch starts.
            branches: branches_of(plan),
            // Story 3.15 (D6): the declared hand-offs, pinned with the run.
            hand_offs: hand_offs_of(plan),
        };
        let created = exec(started_by, with_estimate(create, estimate));
        match created {
            Err(StoreError::WorkflowBusy { workflow, run }) => {
                return Err(RunError::Busy {
                    workflow,
                    blocking_run: run,
                });
            }
            other => other?,
        }
    }
    let run = Run {
        exec,
        run_id: &run_id,
        run_uuid,
        plan,
        schemas: &schemas,
        cancel,
        tools: &tools,
        resuming: None,
        reader: Arc::new(Mutex::new(store.reader()?)),
        resumed_by: None,
        branch: false,
    };
    run.drive_to_outcome(Progress::default()).await
}

/// Story 3.8 (AD-19, owner Q6): starts the workflow's oldest queued run on
/// `plan`, built from the config as it is now: the run pins this plan's
/// snapshot and runs with its caps (re-checked when it starts, not when it
/// was queued), and is driven as [`run_plan`] drives a run. `Ok(None)` when
/// the workflow still has an active run, or nothing is queued; nothing is
/// written then.
pub async fn start_queued(
    store: &Store,
    plan: &RunPlan,
    cancel: CancellationToken,
) -> Result<Option<RunOutcome>, RunError> {
    if plan.steps.is_empty() {
        return Err(RunError::NoSteps(plan.workflow.clone()));
    }
    check_writes(plan)?;
    check_prices(plan)?;
    let schemas = compile_schemas(plan)?;
    let commits = Commits::new(None);
    let exec = commits.exec(store);
    let run_id = {
        let _starting = plan.limits.start_lock();
        let reader = store.reader()?;
        if reader.active_run(&plan.workflow)?.is_some() {
            return Ok(None);
        }
        let Some(queued) = reader.queued_runs(&plan.workflow)?.into_iter().next() else {
            return Ok(None);
        };
        let steps: Vec<String> = plan.steps.iter().map(|s| s.key.clone()).collect();
        // Story 3.15 (review round 1, item 2): the runtime accepts check,
        // under the start lock: a queued run that fails it is cancelled
        // with one Failure item and one `handoff.refused`, and never starts.
        // The delivery the run reads (owner, 2026-12-02: the one made into
        // it last, the final successful attempt's).
        let incoming = match reader.run_origin(&queued.id)?.and_then(|o| o.handoff_id) {
            Some(_) => reader.delivery_into_run(&queued.id)?,
            None => None,
        };
        let estimate = estimate(plan, &reader);
        drop(reader);
        if let Some(refusal) = unaccepted(plan, incoming.as_ref()) {
            let item = new_id();
            let reason = match refusal {
                Unaccepted::Incoming { delivery } => {
                    exec(
                        engine_actor(),
                        WriteCommand::RefuseDelivery {
                            delivery_id: delivery,
                            item_id: item.clone(),
                        },
                    )?;
                    "the receiving team no longer accepts the hand-off that queued it".to_string()
                }
                Unaccepted::Outgoing { step, teams } => {
                    exec(
                        engine_actor(),
                        WriteCommand::RefuseQueuedRun {
                            run_id: queued.id.clone(),
                            item_id: item.clone(),
                            from_step: step.clone(),
                            teams: teams.clone(),
                            document: None,
                            steps,
                            branches: branches_of(plan),
                        },
                    )?;
                    format!(
                        "step `{step}` hands off to team(s) {} that no longer accept it",
                        teams.join(", ")
                    )
                }
            };
            return Ok(Some(RunOutcome {
                run_id: queued.id,
                status: "cancelled".into(),
                reason: Some(reason),
                item: Some(item),
            }));
        }
        // Story 3.16b (round 2, item 1): a queued run cannot escape the
        // refusal `run_plan` makes before a start.
        if let Some((step, document)) = unshown_review(plan) {
            let item = new_id();
            exec(
                engine_actor(),
                WriteCommand::RefuseQueuedRun {
                    run_id: queued.id.clone(),
                    item_id: item.clone(),
                    from_step: step.clone(),
                    teams: Vec::new(),
                    document: Some(document.clone()),
                    steps,
                    branches: branches_of(plan),
                },
            )?;
            return Ok(Some(RunOutcome {
                run_id: queued.id,
                status: "cancelled".into(),
                reason: Some(format!(
                    "step `{step}` versions document {document} and hands off its output under a review, which is never shown that version"
                )),
                item: Some(item),
            }));
        }
        let start = if plan.fan_outs.is_empty() {
            WriteCommand::StartQueuedRun {
                run_id: queued.id.clone(),
                steps,
                config_hash: Some(plan.config_hash.clone()),
                accounts_sha256: plan.accounts_sha256.clone(),
                destinations: plan.destinations.clone(),
                hand_offs: hand_offs_of(plan),
            }
        } else {
            WriteCommand::StartQueuedBranchedRun {
                run_id: queued.id.clone(),
                steps,
                branches: branches_of(plan),
                config_hash: Some(plan.config_hash.clone()),
                accounts_sha256: plan.accounts_sha256.clone(),
                destinations: plan.destinations.clone(),
                hand_offs: hand_offs_of(plan),
            }
        };
        exec(engine(), with_estimate(start, estimate))?;
        queued.id
    };
    let run_uuid = uuid::Uuid::parse_str(&run_id)
        .map_err(|e| StoreError::Invalid(format!("the run id {run_id} is not a UUID: {e}")))?;
    let tooling = tooling_for(store, plan, None, &commits)?;
    let run = Run {
        exec: &exec,
        run_id: &run_id,
        run_uuid,
        plan,
        schemas: &schemas,
        cancel,
        tools: &tooling,
        resuming: None,
        reader: Arc::new(Mutex::new(store.reader()?)),
        resumed_by: None,
        branch: false,
    };
    run.drive_to_outcome(Progress::default()).await.map(Some)
}

/// Story 3.15 (AD-10, AD-27, AD-41, AD-43; owner Q1, Q2): the delivery
/// `d` read as one `handoff` input labelled with its own label: an
/// `output` payload is a `TrustedInput` only from an untainted producer
/// (its committed taint, as the delivery holds it), a document version is
/// fenced text, and rows are a `handoff` edge and one fenced `row` part
/// each, read as the delivery pinned them. `Ok(true)` when it cannot be
/// read: `inputs.refused` says why. Story 3.16: also the AI reviewer's one
/// read of a held delivery ([`Run::review_payload`]); story 4.22: and of a
/// producer's received hand-off a review is shown
/// (`review_inputs::shown_inputs`). The one `delivered_document_text`
/// caller (`cargo xtask check-deps`).
pub(crate) fn hand_off_input(
    reader: &Reader,
    d: &am_store::DeliveryRow,
    inputs: &mut Inputs,
) -> Result<bool, StoreError> {
    let edge = |taint: Taint| StepInput {
        kind: "handoff".into(),
        from_step_run: None,
        from_item: None,
        from_row: None,
        label: d.label.clone(),
        taint,
    };
    match d.payload_kind.as_str() {
        "output" => {
            let producer = d.payload_step_run.clone().unwrap_or_default();
            let text = reader
                .steps(&d.from_run)?
                .into_iter()
                .find(|r| r.id == producer)
                .and_then(|r| r.output)
                .unwrap_or_default();
            let part = TrustedInput::from_step_output(d.label.clone(), text, d.taint);
            inputs.add(edge(d.taint), part);
        }
        "document" => {
            // AD-29 as amended (owner, 2026-12-02): only this hand-off
            // input assembly reads a delivered version's text; it goes
            // through unparsed into the fenced slot, tainting the
            // reader, within the 1 MiB a version holds.
            let version = d.payload_document_version.clone().unwrap_or_default();
            let Some(text) = reader.delivered_document_text(&d.id)? else {
                inputs.refused = Some(format!(
                    "it reads the document version {version} a hand-off carried, and the journal holds no text for it"
                ));
                return Ok(true);
            };
            let text = match delivered_text_within_limit(text, &version) {
                Ok(text) => text,
                Err(words) => {
                    inputs.refused = Some(words);
                    return Ok(true);
                }
            };
            inputs.add(
                edge(Taint::Tainted),
                Part::from(UntrustedData::text(d.label.clone(), text)),
            );
        }
        _ => {
            let table = d.payload_table.clone().unwrap_or_default();
            let rows = reader.delivered_rows(&d.id)?;
            // The edge's own part names the rows that follow, by their
            // ids only; each row's text is its own `row` part (AD-43:
            // never stored twice).
            let reads = match row_inputs::read_delivered(reader, &table, &rows)? {
                Ok(reads) => reads,
                Err(why) => {
                    inputs.refused = Some(why);
                    return Ok(true);
                }
            };
            let named: Vec<&str> = reads.iter().map(|r| r.input.label.as_str()).collect();
            inputs.add(
                edge(Taint::Tainted),
                Part::from(UntrustedData::text(
                    d.label.clone(),
                    format!(
                        "The rows of table {table} this hand-off carries, as they were when it was sent: {}",
                        named.join(", ")
                    ),
                )),
            );
            for read in reads {
                inputs.add(read.input, Part::from(read.part));
            }
        }
    }
    Ok(false)
}

/// Story 3.15 (owner answer A, 2026-12-02: "the 1 MiB limit applies"): a
/// delivered version's text as it is, or words when it is over the bytes a
/// version may hold; never cut.
fn delivered_text_within_limit(text: String, version: &str) -> Result<String, String> {
    let limit = am_domain::documents::DOCUMENT_MAX_BYTES;
    if text.len() > limit {
        return Err(format!(
            "the document version {version} a hand-off carried is {} bytes, past the {limit} bytes (1 MiB) a version may hold, so it was not read",
            text.len()
        ));
    }
    Ok(text)
}

/// Story 3.15 (D6): the hand-offs the run pins.
/// Story 3.16b: the first reviewed `payload: output` hand-off from a step
/// that versions a document: the step and its document.
fn unshown_review(plan: &RunPlan) -> Option<(String, String)> {
    plan.hand_offs.iter().find_map(|h| {
        let d = &h.declared;
        let document = all_plans(plan)
            .find(|s| s.key == d.from_step)?
            .document
            .clone()?;
        (d.review.is_some() && d.payload == am_store::HandOffPayload::Output)
            .then(|| (d.from_step.clone(), document))
    })
}

fn hand_offs_of(plan: &RunPlan) -> Vec<am_store::NewHandOff> {
    plan.hand_offs.iter().map(|h| h.declared.clone()).collect()
}

fn engine_actor() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

/// Story 3.14 (plan decision 2): each fan-out step's branches, in declared order.
fn branches_of(plan: &RunPlan) -> Vec<am_store::NewBranch> {
    plan.fan_outs
        .iter()
        .flat_map(|f| {
            f.branches.iter().map(|b| am_store::NewBranch {
                step_key: f.step.clone(),
                branch_key: b.seat.clone(),
            })
        })
        .collect()
}

/// Story 3.14 (D18): every step plan a run may start: the steps in order,
/// and each fan-out step's branches.
fn all_plans(plan: &RunPlan) -> impl Iterator<Item = &StepPlan> {
    plan.steps
        .iter()
        .chain(plan.fan_outs.iter().flat_map(|f| f.branches.iter()))
}

/// Story 3.14 (D18): a fan-out plan names a step of the plan, its
/// branches are that step's on distinct seats (2 to 8), and its join names
/// the step right after it.
pub(crate) fn check_fan_outs(plan: &RunPlan) -> Result<(), RunError> {
    for fan in &plan.fan_outs {
        let refused = |why: String| RunError::Writes {
            step: fan.step.clone(),
            why,
        };
        let Some(i) = plan.steps.iter().position(|s| s.key == fan.step) else {
            return Err(refused("it fans out and the plan has no such step".into()));
        };
        if !(2..=8).contains(&fan.branches.len()) {
            return Err(refused(format!(
                "it fans out to {} branches, and a fan-out step has 2 to 8",
                fan.branches.len()
            )));
        }
        for (n, b) in fan.branches.iter().enumerate() {
            if b.key != fan.step || !am_domain::config_names::is_config_id(&b.seat) {
                return Err(refused(
                    "a branch is not this step's, or its seat is not a config id".into(),
                ));
            }
            if fan.branches[..n].iter().any(|o| o.seat == b.seat) {
                return Err(refused(format!("it names the seat {} twice", b.seat)));
            }
            if !matches!(b.hand_off, HandOff::Next) || b.document.is_some() {
                return Err(refused(
                    "a branch neither loops back, gates nor versions a document".into(),
                ));
            }
        }
        if let Some(join) = &fan.join
            && plan.steps.get(i + 1).is_none_or(|s| s.key != join.fan_in)
        {
            return Err(refused(format!(
                "its fan-in `{}` is not the step right after it",
                join.fan_in
            )));
        }
    }
    Ok(())
}

/// Story 3.7 (AD-9): refuses a plan, before anything is written, whose step
/// calls a model (any step but a gate) and has no price, or (review M6)
/// whose step's calls cost money when the run has no rate. Since story 3.8
/// every fallback link is held to the same rule (DR-179).
pub(crate) fn check_prices(plan: &RunPlan) -> Result<(), RunError> {
    let unrated = |step: &StepPlan| RunError::Unrated {
        step: step.key.clone(),
        currency: plan.money.rate.currency.clone(),
    };
    let no_rate = plan.money.rate.company_micro_per_usd.is_none();
    for step in all_plans(plan) {
        if matches!(step.hand_off, HandOff::Gate { .. }) {
            continue;
        }
        match &step.price {
            None => return Err(RunError::Unpriced(step.key.clone())),
            Some(price) if !price.local && no_rate => return Err(unrated(step)),
            Some(_) => {}
        }
        if no_rate && step.fallbacks.iter().any(|l| !l.price.local) {
            return Err(unrated(step));
        }
    }
    Ok(())
}

/// Story 3.6 (AD-21, AD-36): refuses a plan, before anything is written,
/// whose step declares a table on a gate (a gate makes no model call) or a
/// table of another team than its seat's (a seat writes only its own
/// team's tables); since story 3.22, a gate that names rows to read; since
/// story 3.21, a document step that is a gate, loops back or has an output
/// schema (its version is its final message as written), a document id that
/// is not a config id, a writing step with no seat, and one document
/// declared by seats of two teams. The words name config ids only.
pub(crate) fn check_writes(plan: &RunPlan) -> Result<(), RunError> {
    check_fan_outs(plan)?;
    for step in all_plans(plan) {
        let refused = |why: String| RunError::Writes {
            step: step.key.clone(),
            why,
        };
        // Story 3.12 (DR-178): a named seat and a declared table follow the
        // one config-id rule (am-domain's) a document follows, as the store
        // checks them.
        if !step.seat.trim().is_empty() && !am_domain::config_names::is_config_id(&step.seat) {
            return Err(refused(
                "it names a seat whose id is not a config id (kebab-case: lowercase letters and digits joined by hyphens); a seat is named by its config id".into(),
            ));
        }
        if let Some(table) = &step.table
            && !am_domain::config_names::is_config_id(&table.id)
        {
            return Err(refused(
                "it declares a table whose id is not a config id (kebab-case: lowercase letters and digits joined by hyphens); a table is named by its config id".into(),
            ));
        }
        // Review round 2: a step that writes names the seat that writes it.
        if (step.document.is_some() || step.table.is_some()) && step.seat.trim().is_empty() {
            return Err(refused(
                "it writes a document or a table and names no seat; a write is made by the seat that runs the step, so a writing step names one".into(),
            ));
        }
        if let Some(document) = &step.document {
            // Review round 2: the one config-id rule (am-domain's), as the
            // validator and the store apply it.
            if !am_domain::config_names::is_config_id(document) {
                return Err(refused(
                    "it declares a document whose id is not a config id (kebab-case: lowercase letters and digits joined by hyphens); a document is named by its config id".into(),
                ));
            }
            // Owner Q3: a document belongs to one team, its declaring
            // seats'.
            if let Some(first) = plan.steps.iter().find(|other| {
                other.document.as_deref() == Some(document.as_str())
                    && other.seat_team != step.seat_team
            }) {
                return Err(refused(format!(
                    "it declares the document `{document}` on a seat of team `{}`, and step `{}` declares it on a seat of team `{}`; a document belongs to one team",
                    step.seat_team, first.key, first.seat_team
                )));
            }
            if matches!(step.hand_off, HandOff::Gate { .. }) {
                return Err(refused(format!(
                    "it is a gate and declares the document `{document}`; a gate makes no model call, so it writes no document"
                )));
            }
            if matches!(step.hand_off, HandOff::LoopBack { .. }) {
                return Err(refused(format!(
                    "it declares the document `{document}` and loops back; a loop-back step's final message is its reasons, not the document's text, so a document step takes no loop_back"
                )));
            }
            if let Some(schema) = &step.output_schema {
                return Err(refused(format!(
                    "it declares the document `{document}` and the output schema `{}`; the document's version is the step's final message as written (Markdown), so a document step takes no output schema",
                    schema.id
                )));
            }
        }
        // Story 3.22 (review triage round 1, R3): no model and no person
        // sees what a gate would read, so a gate reads no row.
        if matches!(step.hand_off, HandOff::Gate { .. }) && !step.row_inputs.is_empty() {
            return Err(refused(
                "it is a gate and names rows to read; a gate makes no model call, so it reads no row".into(),
            ));
        }
        let Some(table) = &step.table else {
            continue;
        };
        if matches!(step.hand_off, HandOff::Gate { .. }) {
            return Err(refused(format!(
                "it is a gate and declares the table `{}`; a gate makes no model call, so it writes no table",
                table.id
            )));
        }
        if table.team != step.seat_team {
            return Err(refused(format!(
                "it declares the table `{}` of team `{}`, and its seat `{}` is in team `{}`; a seat writes only its own team's tables (AD-21)",
                table.id, table.team, step.seat, step.seat_team
            )));
        }
    }
    Ok(())
}

/// Story 3.4 (AD-8, AD-15, AD-16, AD-36; Question 1): goes on with the run
/// `run_id`, which stopped cleanly (at a gate a person has resolved, or
/// between steps), on `plan`, built from the snapshot the run pinned. Only
/// then: a decision a person committed on the waiting gate and the engine
/// has not applied yet is applied first, as `System(engine)`
/// ([`crate::gate::apply_resolution`]), and the run is driven from the
/// journal as [`run_plan`] drives it, to its end or the next gate.
///
/// Refused before anything is written: an unknown run, or one that has
/// finished ([`RunError::NotContinuable`]); a plan from another snapshot
/// ([`RunError::ConfigChanged`], naming both hashes); a step left
/// `running` (not a resolved gate), a model call unsettled or a tool call
/// in flight (resume is story 3.9: [`RunError::NotContinuable`]). An open
/// waiting gate is no decision: the run still waits, and nothing changes.
pub async fn continue_run(
    store: &Store,
    run_id: &str,
    plan: &RunPlan,
    cancel: CancellationToken,
) -> Result<RunOutcome, RunError> {
    if plan.steps.is_empty() {
        return Err(RunError::NoSteps(plan.workflow.clone()));
    }
    check_writes(plan)?;
    check_prices(plan)?;
    let schemas = compile_schemas(plan)?;
    let reader = store.reader()?;
    let Some(run) = reader.run(run_id)? else {
        return Err(RunError::NotContinuable(format!(
            "there is no run {run_id} in this project, so there is nothing to continue"
        )));
    };
    if run.finished_at.is_some()
        || matches!(run.status.as_str(), "succeeded" | "failed" | "cancelled")
    {
        return Err(RunError::NotContinuable(format!(
            "run {run_id} has finished ({}), so there is nothing to continue",
            run.status
        )));
    }
    // R6: the plan is the run's own workflow's.
    if plan.workflow != run.workflow {
        return Err(RunError::NotContinuable(format!(
            "run {run_id} is a run of the workflow `{}`, and the plan given is for `{}`; nothing was changed",
            run.workflow, plan.workflow
        )));
    }
    if run.config_hash.as_deref() != Some(plan.config_hash.as_str()) {
        return Err(RunError::ConfigChanged {
            pinned: run.config_hash.unwrap_or_else(|| "no snapshot".into()),
            now: plan.config_hash.clone(),
        });
    }
    // Story 4.25 (AD-19): a gate-waiting run too, before its decision is
    // applied.
    same_accounts_file(&reader, &run, plan)?;
    let decided = ready_to_go_on(&reader, run_id)?;
    let run_uuid = uuid::Uuid::parse_str(run_id)
        .map_err(|e| StoreError::Invalid(format!("the run id {run_id} is not a UUID: {e}")))?;
    let mut progress = Progress::default();
    // Story 3.10 (D8): an overflow's attempt goes on as the same row, by
    // 3.9's rebuild, with the time it waited for the person not counted.
    let mut resuming = None;
    // Story 3.11 (D5): a run stopped before it goes on never has the
    // decision applied: the stop at the top of the drive closes the item.
    let decided = decided.filter(|_| !cancel.is_cancelled());
    if let Some(item) = decided {
        // Only an unapplied answer reaches here (`ready_to_go_on`, C3).
        let question = reader.overflow_for_item(&item)?;
        let applied = crate::gate::apply_resolution(&store.writer(), &reader, &item)?;
        progress.reason = applied.reason;
        progress.item = applied.item;
        let run_failed = applied.run_failed;
        if applied.run_failed {
            progress.finishing = Some("failed");
        }
        if let Some(o) = question
            && !run_failed
        {
            // Story 4.23: the start on the writer's clock, as the
            // Question's `created_at` is (`started_at` is the engine's).
            let started = reader.start_write_of(&o.step_run_id)?;
            let used = crate::resume::between(started.as_deref(), Some(&o.created_at));
            resuming = Some(BTreeMap::from([(o.step_run_id.clone(), used)]));
        }
    }
    drop(reader);
    let commits = Commits::new(None);
    let exec = commits.exec(store);
    let tooling = tooling_for(store, plan, None, &commits)?;
    let run = Run {
        exec: &exec,
        run_id,
        run_uuid,
        plan,
        schemas: &schemas,
        cancel,
        tools: &tooling,
        resuming,
        reader: Arc::new(Mutex::new(store.reader()?)),
        resumed_by: None,
        branch: false,
    };
    run.drive_to_outcome(progress).await
}

/// AD-15 *Key use* (DR-092), AD-19 *Per-call limit*: a run goes on only on
/// the Accounts file it pinned. One that journaled destinations with no file
/// pinned "none"; one with neither has nothing to compare.
pub(crate) fn same_accounts_file(
    reader: &Reader,
    run: &am_store::RunRow,
    plan: &RunPlan,
) -> Result<(), RunError> {
    if run.accounts_sha256 == plan.accounts_sha256
        || (run.accounts_sha256.is_none() && reader.run_destinations(&run.id)?.is_empty())
    {
        return Ok(());
    }
    Err(RunError::NotContinuable(format!(
        "this Mac's Accounts file is not the one run {} pinned: the run pinned {}, and the file now gives {}; a run goes on only to the Accounts it started with (AD-15), so nothing was written. Put the Accounts back as they were, or `agentic stop` cancels the run",
        run.id,
        run.accounts_sha256.as_deref().unwrap_or("none"),
        plan.accounts_sha256.as_deref().unwrap_or("no file")
    )))
}

/// Story 3.4 (review R2): whether the run `run_id` stopped cleanly enough
/// for [`continue_run`], read-only: no step `running` but at most one gate
/// whose Review a person resolved and the engine has not applied yet (its
/// item's id is given back, to apply first), no model call unsettled and
/// no tool call in flight. `agentic gate` and the API's resolve ask it
/// before they write an approve or a return, so a decision is never
/// recorded on a run that cannot go on. Refused in words
/// ([`RunError::NotContinuable`], naming `agentic resume`, story 3.9).
pub fn ready_to_go_on(reader: &Reader, run_id: &str) -> Result<Option<String>, RunError> {
    let rows = reader.steps(run_id)?;
    let items = reader.inbox_items(run_id)?;
    let resume = |what: String| {
        RunError::NotContinuable(format!(
            "{what}: the run was interrupted, and `agentic resume` goes on with it (or `agentic stop` cancels it); nothing was changed"
        ))
    };
    let mut decided = None;
    for row in rows
        .iter()
        .filter(|r| r.status == StepStatus::Running.as_str())
    {
        // Story 3.10 (D8): or an overflow's Question a person answered and
        // the engine has not applied yet (review round 1, C3: an applied one
        // went on, so a stop after it is 3.9's resume, whose wall clock
        // counts the time the attempt ran after the answer).
        let mut resolved = None;
        for item in items
            .iter()
            .filter(|i| i.step_run_id.as_deref() == Some(row.id.as_str()) && i.status == "resolved")
        {
            let decided = match item.kind {
                InboxKind::Review => true,
                // Story 3.14 (D7, D9): a fan-in's Continue or Fail, applied
                // by its start or by the engine's apply.
                InboxKind::Question
                    if !item.choices.is_empty() && item.choices.iter().all(|c| c.is_fan_in()) =>
                {
                    row.started_at.is_none() && item.closed.is_none()
                }
                InboxKind::Question if !item.choices.is_empty() => reader
                    .overflow_for_item(&item.id)?
                    .is_some_and(|o| o.applied_at.is_none()),
                _ => false,
            };
            if decided {
                resolved = Some(item);
                break;
            }
        }
        match resolved {
            Some(item) if decided.is_none() => decided = Some(item.id.clone()),
            _ => {
                return Err(resume(format!(
                    "step `{}` attempt {} of run {run_id} was left running",
                    row.step_key, row.attempt
                )));
            }
        }
    }
    // Story 3.16: or a person's decision on a held hand-off's Review item.
    if decided.is_none() {
        decided = crate::review::unapplied_item(reader, run_id)?;
    }
    if let Some(call) = reader.calls_for_run(run_id)?.iter().find(|c| !c.settled) {
        return Err(resume(format!(
            "the model call {} of run {run_id} never settled",
            call.id
        )));
    }
    for row in &rows {
        if let Some(call) = reader
            .tool_calls(&row.id)?
            .into_iter()
            .find(|t| t.status == "issued")
        {
            return Err(resume(format!(
                "the tool call {} of step `{}` of run {run_id} was left in flight",
                call.id, row.step_key
            )));
        }
    }
    Ok(decided)
}

/// How a run's drive stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    Succeeded,
    Failed,
    /// A step waits for a person; the run row stays `running`.
    Waiting,
    /// Story 3.11: the run was stopped at a safe point (`cancelled`).
    Cancelled,
    /// Story 3.11 (owner answer 2026-12-02): an interrupt that is not the
    /// owner's stop; nothing was written, the run is left interrupted.
    Interrupted,
}

impl Ended {
    fn as_str(self) -> &'static str {
        match self {
            Ended::Succeeded => "succeeded",
            Ended::Failed => "failed",
            Ended::Waiting => StepStatus::WaitingHuman.as_str(),
            Ended::Cancelled => "cancelled",
            Ended::Interrupted => "running",
        }
    }
}

/// How one step attempt ended for the drive loop.
pub(crate) enum StepEnd {
    /// It succeeded or looped back: the loop reads the journal again.
    Moved,
    /// It failed, and the run is finished `failed`.
    Failed,
    /// It waits for a person.
    Waiting,
    /// Story 3.11: the run was stopped at a safe point; it is `cancelled`.
    Cancelled,
    /// Story 3.11 (owner answer 2026-12-02): an interrupt, not the owner's
    /// stop: nothing was written; the run is left interrupted (3.9).
    Interrupted,
    /// Story 3.14 (D5, D14): a branch stopped at its safe point by its
    /// token (a stop, or a join that no longer waits for it), writing
    /// nothing: its call in flight, for the coordinator's one write.
    Stopped(Option<am_store::StopCall>),
}

/// The tools of a run: its ToolGate (the shipped one, or the one
/// [`run_plan_with_tools`] built over a runner, the only holder and caller
/// of the runner, AD-11) and the refusals ToolGate audited (written to the
/// store after each check).
pub(crate) struct Tooling {
    gate: ToolGate,
    refusals: Arc<Refusals>,
    /// Story 3.9: the drive's count of journal writes, told of each row
    /// write (for the test-only probe).
    commits: Arc<Commits>,
}

/// What ToolGate needs of `step` (story 3.6): its seat's grants and team,
/// the table it declares and (story 3.20) the document it declares.
pub(crate) fn step_tools(step: &StepPlan) -> StepTools {
    StepTools {
        grants: step.grants.clone(),
        seat_team: step.seat_team.clone(),
        table: step.table.clone(),
        document: step.document.clone(),
        net: StepNet::default(),
    }
}

/// ToolGate's audit sink: the refusals it records, written to the store by
/// the driver right after the check.
#[derive(Default)]
struct Refusals(Mutex<Vec<AuditEvent>>);

impl AuditSink for Refusals {
    fn record(&self, event: AuditEvent) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).push(event);
    }
}

impl Refusals {
    fn take(&self) -> Vec<AuditEvent> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|p| p.into_inner()))
    }
}

/// Story 3.5 (AD-3, AD-36): each step's output schema, compiled; `None` for
/// a step that declares none. A schema that cannot be compiled refuses the
/// run in words naming the step and the schema's id.
pub(crate) fn compile_schemas(plan: &RunPlan) -> Result<Vec<Option<Compiled>>, RunError> {
    plan.steps
        .iter()
        .map(|step| {
            step.output_schema
                .as_ref()
                .map(|s| {
                    schema::compile(&s.id, &s.schema).map_err(|e| RunError::Schema {
                        step: step.key.clone(),
                        why: e.to_string(),
                    })
                })
                .transpose()
        })
        .collect()
}

/// One run being driven.
pub(crate) struct Run<'a> {
    pub(crate) exec: Exec<'a>,
    pub(crate) run_id: &'a str,
    pub(crate) run_uuid: uuid::Uuid,
    pub(crate) plan: &'a RunPlan,
    /// The compiled output schema of each plan step, by index.
    pub(crate) schemas: &'a [Option<Compiled>],
    pub(crate) cancel: CancellationToken,
    pub(crate) tools: &'a Tooling,
    /// Story 3.9: `Some` when this drive resumes an interrupted run: the
    /// wall-clock time each attempt left `running` had used before the kill
    /// (its start to its last journal write, Q4).
    pub(crate) resuming: Option<BTreeMap<String, Duration>>,
    /// Story 3.9 (DR-125): the run's one reader, read through [`Run::read`].
    /// Story 3.14: shared by the run's branches (a guard is never held
    /// across an await).
    pub(crate) reader: Arc<Mutex<Reader>>,
    /// Story 3.9, review round 2, R2: the person who resumed the run; a
    /// resumed turn's re-send is reserved in their name.
    pub(crate) resumed_by: Option<Actor>,
    /// Story 3.14 (D14, D15): this drives one fan-out branch with its own
    /// child token: a failure ends the branch only (no item, the run goes
    /// on), and a stop or a join cancel hands its call back
    /// ([`StepEnd::Stopped`]) for the coordinator's one write.
    pub(crate) branch: bool,
}

/// The latest attempt of each step key among `rows`.
fn latest(rows: &[StepRow]) -> BTreeMap<&str, &StepRow> {
    let mut out: BTreeMap<&str, &StepRow> = BTreeMap::new();
    // Story 3.14: a fan-out step's branches are read by the coordinator.
    for row in rows.iter().filter(|r| r.branch_key.is_none()) {
        let keep = out
            .get(row.step_key.as_str())
            .is_none_or(|seen| seen.attempt < row.attempt);
        if keep {
            out.insert(row.step_key.as_str(), row);
        }
    }
    out
}

/// The reasons a loop-back step's final message lists: its JSON object's
/// `field`, a list of strings, read through the one structured-output
/// reader (story 4.24, AD-36 amended 2026-12-07). Anything else is
/// refused in words.
fn reasons_in(output: &str, field: &str) -> Result<Vec<String>, String> {
    let shape = format!(
        "it declares `loop_back`, so its final message must be a JSON object whose `{field}` field is a list of strings (an empty list moves on)"
    );
    let not_json = || format!("{shape}; its final message is not JSON");
    let text = crate::structured::read(output).map_err(|_| not_json())?;
    let value: serde_json::Value =
        serde_json::from_str(text.trim_matches(crate::structured::WHITESPACE))
            .map_err(|_| not_json())?;
    let Some(object) = value.as_object() else {
        return Err(format!("{shape}; its final message is not a JSON object"));
    };
    let Some(list) = object.get(field) else {
        return Err(format!("{shape}; the object has no `{field}` field"));
    };
    let Some(items) = list.as_array() else {
        return Err(format!("{shape}; its `{field}` field is not a list"));
    };
    items
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("{shape}; an item of its `{field}` field is not text"))
        })
        .collect()
}

/// The reasons as one input's text, one per line.
fn reasons_text(reasons: &[String]) -> String {
    reasons
        .iter()
        .map(|r| format!("- {r}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Story 4.28 (DR-294): a held delivery as an AI reviewer reads it: its
/// `handoff` input, its parts in order and their text bytes.
pub(crate) type ReviewPayload = (StepInput, Vec<Part>, usize);

/// A step attempt's inputs: the rows its start journals (the previous
/// step's output, then the plan's inputs; a loop-back target's reasons are
/// journaled already, by the loop-back) and the request's parts (trusted
/// first, then fenced; within each, the previous output, the reasons, the
/// plan's inputs), with the attempt's taint.
pub(crate) struct Inputs {
    pub(crate) rows: Vec<StepInput>,
    pub(crate) trusted: Vec<Part>,
    pub(crate) fenced: Vec<Part>,
    pub(crate) taint: Taint,
    /// The previous step's attempt, by `next` (a gate's payload).
    pub(crate) previous: Option<StepRow>,
    /// Why the attempt must not start (story 3.4: a gate note no person
    /// wrote), in words.
    pub(crate) refused: Option<String>,
    /// Story 3.14 (Q3, AD-27 as amended): a fan-in's missing-branch lines,
    /// am-app's fixed `Instruction`s, each with its part's label, for the
    /// step slot right after the step instruction.
    pub(crate) missing: Vec<(String, Instruction)>,
    /// Story 4.32, review round 1: the hand-off delivery the attempt reads,
    /// where a trace to a record goes on.
    pub(crate) delivery: Option<String>,
}

impl Inputs {
    pub(crate) fn empty() -> Inputs {
        Inputs {
            rows: Vec::new(),
            trusted: Vec::new(),
            fenced: Vec::new(),
            taint: Taint::Clean,
            previous: None,
            refused: None,
            missing: Vec::new(),
            delivery: None,
        }
    }

    /// An input to journal with the attempt's start, and its part.
    fn add(&mut self, row: StepInput, part: Part) {
        self.place(row.taint, part);
        self.rows.push(row);
    }

    /// The part of an input the journal already holds for the attempt (a
    /// loop-back target's `loop_back` input), with its taint.
    fn place(&mut self, taint: Taint, part: Part) {
        self.taint = self.taint.raise(taint);
        match part {
            Part::Trusted(_) => self.trusted.push(part),
            other => self.fenced.push(other),
        }
    }
}

impl Run<'_> {
    /// Story 3.9 (DR-125): the run's one read connection, opened once per
    /// drive (never per turn on the executor). A guard is held only for a
    /// read, never across an await.
    pub(crate) fn read(&self) -> Result<std::sync::MutexGuard<'_, Reader>, StoreError> {
        Ok(self.reader.lock().unwrap_or_else(|p| p.into_inner()))
    }

    pub(crate) fn exec(&self, actor: Actor, cmd: WriteCommand) -> Result<(), StoreError> {
        // Story 3.14 review round 2 (item 4; owner Q2): a branch whose finish
        // the store refuses still settles its call from its reported usage.
        let own = match &cmd {
            WriteCommand::SettleAndFinishStep {
                call_id,
                usage: Some(u),
                ..
            } if self.branch => Some((call_id.clone(), *u)),
            _ => None,
        };
        // Story 3.15 (D8): a success commit that wrote a delivery into
        // another workflow is followed by its delivery, once.
        let succeeded = match &cmd {
            WriteCommand::FinishStep {
                step_run_id,
                status,
                ..
            }
            | WriteCommand::SettleAndFinishStep {
                step_run_id,
                status,
                ..
            } if status == "succeeded" => Some(step_run_id.clone()),
            WriteCommand::SettleAndFinishDocumentStep { step_run_id, .. } => {
                Some(step_run_id.clone())
            }
            _ => None,
        };
        let done = (self.exec)(actor, cmd);
        if let (Ok(()), Some(step_run_id)) = (&done, succeeded) {
            self.deliver_from(&step_run_id);
        }
        if let (Err(_), Some((call_id, u))) = (&done, own) {
            let release = false;
            self.settle_dropped(std::iter::once(am_store::StopCall {
                call_id,
                usage: Some(u),
                release,
            }));
        }
        done
    }

    /// Story 3.15 (D8): the pending delivery into another workflow that the
    /// attempt `step_run_id` wrote, delivered now as one queued run. A
    /// failure leaves it pending, for `agentic resume` to deliver.
    pub(crate) fn deliver_from(&self, step_run_id: &str) {
        let pending = match self.read() {
            Ok(reader) => reader
                .deliveries_of_run(self.run_id)
                .unwrap_or_default()
                .into_iter()
                .find(|d| {
                    d.from_step_run == step_run_id && d.to_step.is_none() && d.status == "pending"
                }),
            Err(_) => None,
        };
        if let Some(d) = pending
            && let Err(e) = (self.exec)(
                engine_actor(),
                WriteCommand::DeliverHandOff {
                    delivery_id: d.id.clone(),
                    run_id: new_id(),
                },
            )
        {
            // Round 2, item 2: the store commits every refusal it knows of,
            // so an error here is the store's own; said, never swallowed,
            // and `agentic resume` delivers the delivery again.
            tracing::warn!(run = %self.run_id, delivery = %d.id, "a hand-off was not delivered: {e}");
        }
    }

    /// Drives the run from `progress` and says how it ended, or where it
    /// waits. A store error once the run exists never leaves it `running`
    /// unsaid (see [`RunError::Stopped`]).
    pub(crate) async fn drive_to_outcome(
        &self,
        progress: Progress,
    ) -> Result<RunOutcome, RunError> {
        let outcome = self.drive_to_outcome_inner(progress).await;
        // Review round 2, N2: once it returns, no run is driven (a stop
        // request naming it is no longer taken).
        crate::stop::done_driving();
        outcome
    }

    async fn drive_to_outcome_inner(&self, mut progress: Progress) -> Result<RunOutcome, RunError> {
        // Story 3.11 (owner answer 2026-12-02): the run this process drives,
        // which a stop request must name.
        crate::stop::now_driving(self.run_id);
        match self.drive(&mut progress).await {
            Ok(Ended::Interrupted) => Err(RunError::Interrupted {
                run_id: self.run_id.to_string(),
            }),
            Ok(ended) => {
                // A run that already waited (continued with no decision)
                // names the item it waits on.
                if ended == Ended::Waiting && progress.item.is_none() {
                    progress.item = self.waiting_item()?;
                }
                Ok(RunOutcome {
                    run_id: self.run_id.to_string(),
                    status: ended.as_str().into(),
                    reason: progress.reason,
                    item: progress.item,
                })
            }
            Err(source) if progress.stopping => {
                // Story 3.11 review R6: nothing more is written.
                Err(RunError::Stopped {
                    run_id: self.run_id.to_string(),
                    status: "running".into(),
                    reason: progress.reason,
                    source: Box::new(source),
                })
            }
            Err(source) => {
                let to_record = progress.to_record();
                // Story 3.7 (owner Q14, DR-109): the open step's open call is
                // marked lost, once, so its reservation settles and none is
                // left open for ever.
                if let Some(step_run_id) = &progress.open_step {
                    self.settle_open_calls(step_run_id);
                }
                if let Some(step_run_id) = progress.open_step {
                    let _ = self.exec(
                        engine(),
                        WriteCommand::FinishStep {
                            step_run_id,
                            status: "failed".into(),
                            output: None,
                        },
                    );
                }
                let recorded = self.exec(
                    engine(),
                    WriteCommand::FinishRun {
                        run_id: self.run_id.to_string(),
                        status: to_record.into(),
                    },
                );
                Err(RunError::Stopped {
                    run_id: self.run_id.to_string(),
                    status: if recorded.is_ok() {
                        to_record
                    } else {
                        "running"
                    }
                    .into(),
                    reason: progress.reason,
                    source: Box::new(source),
                })
            }
        }
    }

    /// Story 3.7 (owner Q14): after a store error, each call of the step
    /// attempt `step_run_id` still open is marked lost (settled at its
    /// reservation). Best effort, like the cleanup's other commands: the
    /// store may refuse them too.
    fn settle_open_calls(&self, step_run_id: &str) {
        let open = self
            .read()
            .and_then(|r| r.calls_for_step(step_run_id))
            .map(|calls| calls.into_iter().filter(|c| !c.settled));
        for call in open.into_iter().flatten() {
            let _ = self.exec(
                engine(),
                WriteCommand::MarkLost {
                    call_id: call.id,
                    left: None,
                },
            );
        }
    }

    /// The open item a waiting step of the run waits on.
    fn waiting_item(&self) -> Result<Option<String>, StoreError> {
        let reader = self.read()?;
        let waiting: Vec<String> = reader
            .steps(self.run_id)?
            .into_iter()
            .filter(|s| s.status == StepStatus::WaitingHuman.as_str())
            .map(|s| s.id)
            .collect();
        Ok(reader
            .inbox_items(self.run_id)?
            .into_iter()
            .find(|i| {
                i.status == "open" && i.step_run_id.as_ref().is_some_and(|s| waiting.contains(s))
            })
            .map(|i| i.id))
    }

    pub(crate) fn steps(&self) -> Result<Vec<StepRow>, StoreError> {
        self.read()?.steps(self.run_id)
    }

    /// Drives the created run: each time, from the journal, the first step
    /// whose latest attempt is `queued`, until every step succeeded, one
    /// failed or one waits.
    async fn drive(&self, progress: &mut Progress) -> Result<Ended, StoreError> {
        loop {
            // Story 3.11 (plan D5): a stop before the next step (or the
            // first) is committed here, and nothing more starts.
            if self.cancel.is_cancelled() {
                return Ok(match self.stop(None, progress)? {
                    StepEnd::Interrupted => Ended::Interrupted,
                    _ => Ended::Cancelled,
                });
            }
            let rows = self.steps()?;
            let latest = latest(&rows);
            let mut next = None;
            let mut reviewing = false;
            for (i, step) in self.plan.steps.iter().enumerate() {
                // Story 3.14 (AD-40): a fan-out step's branches and its join,
                // from the journal.
                if let Some(fan) = self.fan_out_of(&step.key) {
                    match self.fan_state(i, fan, &rows)? {
                        crate::fanout::FanState::Done => continue,
                        crate::fanout::FanState::Drive => {
                            next = Some((i, None));
                            break;
                        }
                        crate::fanout::FanState::Waiting => return Ok(Ended::Waiting),
                        crate::fanout::FanState::Failed => {
                            self.finish_failed_run(progress)?;
                            return Ok(Ended::Failed);
                        }
                    }
                }
                let Some(row) = latest.get(step.key.as_str()) else {
                    return Err(StoreError::Invalid(format!(
                        "the journal of run {} holds no step `{}`, which its plan has",
                        self.run_id, step.key
                    )));
                };
                match StepStatus::parse(&row.status) {
                    // Story 3.16 (AD-42, plan decision 2): a producer whose reviewed
                    // hand-off is held waits for its review (a document
                    // producer stays `succeeded`, its delivery held).
                    Some(StepStatus::Succeeded) if self.held(row)?.is_none() => continue,
                    Some(StepStatus::Succeeded | StepStatus::WaitingReview) => {
                        next = Some((i, Some((*row).clone())));
                        reviewing = true;
                        break;
                    }
                    Some(StepStatus::Queued) => {
                        next = Some((i, Some((*row).clone())));
                        break;
                    }
                    // Story 3.14 (D7, D9): a fan-in a person answered that
                    // never started: Continue starts it; Fail is applied.
                    Some(StepStatus::Running) if row.started_at.is_none() => {
                        if let Some((item, QuestionChoice::FailRun)) = self.fan_in_answer(row)? {
                            let applied = {
                                let reader = self.read()?;
                                crate::gate::apply_resolution_with(self.exec, &reader, &item)?
                            };
                            progress.reason = applied.reason;
                            progress.finishing = Some("failed");
                            return Ok(Ended::Failed);
                        }
                        next = Some((i, Some((*row).clone())));
                        break;
                    }
                    // Story 3.9: the attempt a kill left running goes on as
                    // the same row (AD-8 has no edge back to `queued`).
                    Some(StepStatus::Running) if self.resuming.is_some() => {
                        next = Some((i, Some((*row).clone())));
                        break;
                    }
                    Some(StepStatus::WaitingHuman) => return Ok(Ended::Waiting),
                    Some(StepStatus::Failed | StepStatus::Cancelled) => {
                        self.finish_failed_run(progress)?;
                        return Ok(Ended::Failed);
                    }
                    _ => {
                        return Err(StoreError::Invalid(format!(
                            "step `{}` attempt {} of run {} is {}, and this version does not resume a run from there",
                            row.step_key, row.attempt, self.run_id, row.status
                        )));
                    }
                }
            }
            let Some((i, row)) = next else {
                progress.finishing = Some("succeeded");
                self.finish_run("succeeded")?;
                return Ok(Ended::Succeeded);
            };
            let ran = match row {
                Some(row) if reviewing => self.drive_review(i, &row, progress).await?,
                None => {
                    let fan = self.fan_out_of(&self.plan.steps[i].key).ok_or_else(|| {
                        StoreError::Invalid(format!(
                            "step `{}` is no fan-out step",
                            self.plan.steps[i].key
                        ))
                    })?;
                    self.drive_fan_out(i, fan, progress).await?
                }
                Some(row)
                    if row.status == StepStatus::Running.as_str() && row.started_at.is_some() =>
                {
                    self.resume_step(i, &row, &rows, progress).await?
                }
                Some(row) => self.run_step(i, &row, &rows, progress).await?,
            };
            match ran {
                StepEnd::Moved => continue,
                StepEnd::Failed => return Ok(Ended::Failed),
                StepEnd::Waiting => return Ok(Ended::Waiting),
                StepEnd::Cancelled => return Ok(Ended::Cancelled),
                StepEnd::Interrupted => return Ok(Ended::Interrupted),
                StepEnd::Stopped(_) => {
                    return Err(StoreError::Invalid(format!(
                        "run {} stopped a step as a branch, and its drive drives no branch",
                        self.run_id
                    )));
                }
            }
        }
    }

    /// Story 3.9 (row 11): a run whose failed step's finish committed and
    /// whose own did not, finished `failed` on resume.
    fn finish_failed_run(&self, progress: &mut Progress) -> Result<(), StoreError> {
        if self.resuming.is_some()
            && self
                .read()?
                .run(self.run_id)?
                .is_some_and(|r| r.finished_at.is_none())
        {
            progress.finishing = Some("failed");
            self.finish_run("failed")?;
        }
        Ok(())
    }

    /// Story 3.14 (D18): the plan of step `i`'s attempt `row`: a fan-out
    /// branch's own (its seat's), or the step's.
    /// Review round 1 (item 6): a branch whose seat the plan does not
    /// have is refused, never run on another plan.
    pub(crate) fn plan_of(&self, i: usize, row: &StepRow) -> Result<&StepPlan, StoreError> {
        let step = &self.plan.steps[i];
        match (&row.branch_key, self.fan_out_of(&step.key)) {
            (None, _) => Ok(step),
            (Some(seat), fan) => fan
                .and_then(|f| f.branches.iter().find(|b| &b.seat == seat))
                .ok_or_else(|| {
                    StoreError::Invalid(format!(
                        "the plan of run {} has no branch {seat} of step `{}`",
                        self.run_id, step.key
                    ))
                }),
        }
    }

    fn finish_run(&self, status: &str) -> Result<(), StoreError> {
        self.exec(
            engine(),
            WriteCommand::FinishRun {
                run_id: self.run_id.into(),
                status: status.into(),
            },
        )
    }

    /// Story 4.32, review round 1 (item 1; AD-10, AD-43; until story
    /// 4.17): `inputs` of step `i`'s attempt `row`, refused when the step
    /// runs a model or fallback off this Mac and they trace back through
    /// the journal to a Source record (a gate makes no model call).
    fn refuse_made_from_records(
        &self,
        i: usize,
        row: &StepRow,
        mut inputs: Inputs,
    ) -> Result<Inputs, StoreError> {
        let step = self.plan_of(i, row)?;
        if inputs.refused.is_none() && !matches!(step.hand_off, HandOff::Gate { .. }) {
            let seeds = am_store::TraceSeeds {
                step_runs: std::iter::once(row.id.clone())
                    .chain(inputs.rows.iter().filter_map(|r| r.from_step_run.clone()))
                    .collect(),
                deliveries: inputs.delivery.iter().cloned().collect(),
                rows: inputs.rows.iter().filter_map(|r| r.from_row).collect(),
            };
            inputs.refused = crate::source_inputs::made_from_records(&*self.read()?, step, &seeds)?;
        }
        Ok(inputs)
    }

    /// Step `i`'s inputs for its attempt `row`, from the journal `rows`:
    /// every producer's text and taint as committed (AD-10: never
    /// recomputed). Every early return is a refusal.
    pub(crate) fn inputs_of(
        &self,
        i: usize,
        row: &StepRow,
        rows: &[StepRow],
    ) -> Result<Inputs, StoreError> {
        let mut inputs = Inputs::empty();
        let latest = latest(rows);
        // Story 3.14 (D17, AD-27, AD-43): a fan-in receives each finished
        // branch's output as its own input, labelled `branch:<seat>` in the
        // fan-out's declared order (a `TrustedInput` only from a clean
        // branch), and each missing branch as an edge and a fixed line.
        if let Some(fan) = i
            .checked_sub(1)
            .and_then(|p| self.fan_out_of(&self.plan.steps[p].key))
            .filter(|f| f.join.is_some())
        {
            self.branch_inputs(fan, rows, &mut inputs)?;
            if inputs.refused.is_some() {
                return Ok(inputs);
            }
        }
        // `next`: the previous step's latest attempt, which succeeded; across
        // an approved gate, the output that gate's Review carried (story
        // 3.4, Decision 4: the producer's attempt, with its committed taint).
        let after_fan_out = i
            .checked_sub(1)
            .is_some_and(|p| self.fan_out_of(&self.plan.steps[p].key).is_some());
        // Story 3.15 (AD-41, D4): a step a hand-off delivers into reads the
        // delivered payload instead of its previous step's output.
        let delivered = self.delivery_into(i, &mut inputs)?;
        inputs.delivery = delivered.as_ref().map(|d| d.id.clone());
        match delivered {
            Some(d) if self.hand_off_input(&d, &mut inputs)? => return Ok(inputs),
            None if inputs.refused.is_some() => return Ok(inputs),
            _ => {}
        }
        let handed = self.receives_hand_off(i)?;
        if let Some(prev) = i
            .checked_sub(1)
            .filter(|_| !after_fan_out && !handed)
            .and_then(|p| self.previous_output(p, &latest, rows).transpose())
            .transpose()?
        {
            inputs.previous = Some(prev.clone());
            let prev = &prev;
            if let Some(output) = &prev.output {
                let label = format!("step:{}@{}", prev.step_key, prev.attempt);
                let part =
                    TrustedInput::from_step_output(label.clone(), output.clone(), prev.taint);
                inputs.add(
                    StepInput {
                        kind: "step_output".into(),
                        from_step_run: Some(prev.id.clone()),
                        from_item: None,
                        from_row: None,
                        label,
                        taint: prev.taint,
                    },
                    part,
                );
            }
        }
        // A loop-back target's new attempt: the producer's reasons, from the
        // `loop_back` input the loop-back journaled for it (AD-43: the edge
        // is stored once).
        let journaled = self.read()?.step_inputs(&row.id)?;
        for producer in journaled
            .iter()
            .filter(|input| input.kind == "loop_back")
            .filter_map(|input| input.from_step_run.as_ref())
            .filter_map(|id| rows.iter().find(|r| &r.id == id))
        {
            let field = self
                .plan
                .steps
                .iter()
                .find_map(|s| match &s.hand_off {
                    HandOff::LoopBack { field, .. } if s.key == producer.step_key => {
                        Some(field.as_str())
                    }
                    _ => None,
                })
                .unwrap_or("reasons");
            let output = producer.output.clone().unwrap_or_default();
            let text = reasons_in(&output, field)
                .map(|reasons| reasons_text(&reasons))
                .unwrap_or(output);
            let label = format!("loop-back:{}@{}", producer.step_key, producer.attempt);
            let part = TrustedInput::from_step_output(label, text, producer.taint);
            inputs.place(producer.taint, part);
        }
        // Story 3.4 (AD-10 (b), AD-27, AD-43): a returned producer's new
        // attempt receives the person's note, from the `gate_note` input
        // the apply journaled for it: trusted only through
        // `from_owner_note` with the resolver the journal holds, after the
        // other trusted inputs and before the fence. It neither adds nor
        // clears taint.
        for input in journaled.iter().filter(|input| input.kind == "gate_note") {
            match self.gate_note(input)? {
                Ok(note) => inputs.place(Taint::Clean, Part::Trusted(note)),
                Err(why) => {
                    inputs.refused = Some(why);
                    return Ok(inputs);
                }
            }
        }
        // Story 3.16 (D8, AD-10 (a)): a returned producer's new attempt reads
        // its reviewer's note from the return verdict its input names, with
        // at least the reviewer's committed taint (a tainted reviewer's note
        // is fenced and taints the reader).
        let notes: Vec<&StepInput> = journaled
            .iter()
            .filter(|input| input.kind == "review_note")
            .collect();
        if !notes.is_empty() {
            let verdicts = self.read()?.verdicts_of_run(self.run_id)?;
            for input in notes {
                // Story 4.26: an AI verdict's (a person's return on an
                // escalated gate is a `gate_note`, never a review note).
                let found = verdicts.iter().find(|v| {
                    v.verdict == "return"
                        && v.review_step_run_id.is_some()
                        && rows.iter().any(|r| {
                            r.id == v.producer_step_run_id
                                && input.label
                                    == format!("review-note:{}@{}", r.step_key, r.attempt)
                        })
                });
                let Some(v) = found else {
                    inputs.refused = Some(format!(
                        "its review note `{}` names no return verdict of this run",
                        input.label
                    ));
                    return Ok(inputs);
                };
                let taint = input.taint.raise(v.taint);
                let note = v.note.clone().unwrap_or_default();
                let part = TrustedInput::from_step_output(input.label.clone(), note, taint);
                inputs.place(taint, part);
            }
        }
        // Story 3.22 (AD-10, AD-43): the rows the plan names, read now from
        // their committed after-images through the one read site. Each is a
        // `row` edge and a fenced part; reading any row taints the attempt,
        // whatever the row's mark. A row the table does not hold stops the
        // attempt before it starts, in words naming only store ids.
        // Story 4.21 (AD-36, *Declared-table rows*): then the rows of the
        // step's declared table, when it lies within the seat's team grant
        // (ToolGate's offer test: its own team's table, `table_write`
        // granted): listed now for a fresh attempt, as journaled for a
        // resumed one, a row the plan names read once; at most 1 MiB of row
        // text, refused in words before any row is loaded or cut.
        let step_plan = self.plan_of(i, row)?;
        let mut rows_read = step_plan.row_inputs.clone();
        // Story 3.9 (R5): a resumed attempt reads the images it read. Only
        // a started attempt is resumed: a fan-in a person's Continue moved
        // to `running` has no start yet and reads its rows fresh (story
        // 4.21, review round 2).
        let at = (row.status == StepStatus::Running.as_str() && row.started_at.is_some())
            .then_some(&journaled[..]);
        if let Some(table) = declared_table_read(step_plan) {
            // Rows the attempt already reads (the slot's, a hand-off's
            // delivered rows) are not read twice.
            let mut named = rows_read.clone();
            named.extend(row_inputs::rows_already_read(&inputs.rows));
            match row_inputs::declared_rows(&*self.read()?, table, &named, at)? {
                Ok(more) => rows_read.extend(more),
                Err(why) => {
                    inputs.refused = Some(why);
                    return Ok(inputs);
                }
            }
        }
        if !rows_read.is_empty() {
            match row_inputs::read_rows(&*self.read()?, &rows_read, at)?
                .and_then(|reads| row_inputs::within_bound(&reads).map(|()| reads))
            {
                Ok(reads) => {
                    for read in reads {
                        inputs.taint = inputs.taint.raise(Taint::Tainted);
                        inputs.add(read.input, Part::from(read.part));
                    }
                }
                Err(why) => {
                    inputs.refused = Some(why);
                    return Ok(inputs);
                }
            }
        }
        // Story 4.32 (AD-39, AD-10): the records of the step's Sources new
        // since its cursor (as journaled, on a resume); each fenced, each a
        // `record` edge, each tainting the attempt. A record that could
        // reach a cloud model stops the attempt before it starts.
        if let Some(sources) = &step_plan.source_inputs {
            let read = crate::source_inputs::read(
                &*self.read()?,
                (&self.plan.workflow, self.run_id),
                step_plan,
                sources,
                at,
            )?;
            match read {
                Ok(records) => {
                    for record in records {
                        inputs.taint = inputs.taint.raise(Taint::Tainted);
                        let mut parts = record.parts.into_iter();
                        if let Some(first) = parts.next() {
                            inputs.add(record.input, first);
                        }
                        for part in parts {
                            inputs.place(Taint::Tainted, part);
                        }
                    }
                }
                Err(why) => {
                    inputs.refused = Some(why);
                    return Ok(inputs);
                }
            }
        }
        // Story 4.15 (AD-10): a run a tainted trigger or hand-off chain
        // started runs every attempt tainted (the store raises it too).
        if let Some(chain) = self.read()?.run_chain(self.run_id)? {
            inputs.taint = inputs.taint.raise(chain.taint);
        }
        // The plan's own inputs: untrusted, so every attempt is tainted.
        // Their parts are the assembler's (it fences them last, after the
        // produced ones); only their rows are journaled here.
        for data in &self.plan_of(i, row)?.inputs {
            inputs.taint = inputs.taint.raise(Taint::Tainted);
            inputs.rows.push(StepInput {
                kind: "untrusted".into(),
                from_step_run: None,
                from_item: None,
                from_row: None,
                label: data.label().to_string(),
                taint: Taint::Tainted,
            });
        }
        self.refuse_made_from_records(i, row, inputs)
    }

    /// Story 3.14 (D17): the fan-in's inputs from the branches of `fan`: a `branch_output` input per succeeded branch (its latest
    /// attempt, with its committed taint) and a `branch_missing` edge per
    /// other branch with am-app's fixed line for its reason. Never a branch's
    /// text in a line (Q3).
    fn branch_inputs(
        &self,
        fan: &FanOutPlan,
        rows: &[StepRow],
        inputs: &mut Inputs,
    ) -> Result<(), StoreError> {
        let latest = crate::fanout::latest_branches(rows, &fan.step);
        let notes = fan
            .join
            .as_ref()
            .map(|j| &j.missing_notes[..])
            .unwrap_or(&[]);
        for b in &fan.branches {
            let Some(branch) = latest.get(b.seat.as_str()) else {
                continue;
            };
            let label = format!("branch:{}", b.seat);
            if branch.status == StepStatus::Succeeded.as_str()
                && let Some(output) = &branch.output
            {
                let part =
                    TrustedInput::from_step_output(label.clone(), output.clone(), branch.taint);
                inputs.add(
                    StepInput {
                        kind: "branch_output".into(),
                        from_step_run: Some(branch.id.clone()),
                        from_item: None,
                        from_row: None,
                        label,
                        taint: branch.taint,
                    },
                    part,
                );
                continue;
            }
            let reason = crate::fanout::missing_reason(branch);
            let Some(note) = notes
                .iter()
                .find(|n| n.seat == b.seat && Some(n.reason) == reason)
            else {
                inputs.refused = Some(format!(
                    "the plan holds no line for the missing branch {label}, so the fan-in cannot name it"
                ));
                return Ok(());
            };
            inputs.rows.push(StepInput {
                kind: "branch_missing".into(),
                from_step_run: Some(branch.id.clone()),
                from_item: None,
                from_row: None,
                label: label.clone(),
                taint: Taint::Clean,
            });
            inputs
                .missing
                .push((format!("missing:{label}"), note.text.clone()));
        }
        Ok(())
    }

    /// The output step `p` hands the next step by `next`: its latest
    /// attempt when that succeeded; for an approved gate, the attempt its
    /// Review item carried (story 3.4, Decision 4). `None` when there is
    /// none.
    /// Story 3.15: whether step `i` reads a hand-off: the target of a
    /// declared into-step hand-off, or the first step of a run a hand-off
    /// started.
    fn receives_hand_off(&self, i: usize) -> Result<bool, StoreError> {
        let key = &self.plan.steps[i].key;
        if self
            .plan
            .hand_offs
            .iter()
            .any(|h| h.declared.to_step.as_deref() == Some(key.as_str()))
        {
            return Ok(true);
        }
        if i == 0 {
            return Ok(self
                .read()?
                .run_origin(self.run_id)?
                .is_some_and(|o| o.handoff_id.is_some()));
        }
        Ok(false)
    }

    /// Story 3.15: the delivery step `i` reads: `None` when it reads none,
    /// or (`inputs.refused` set) when it is missing.
    fn delivery_into(
        &self,
        i: usize,
        inputs: &mut Inputs,
    ) -> Result<Option<am_store::DeliveryRow>, StoreError> {
        let key = self.plan.steps[i].key.as_str();
        let reader = self.read()?;
        let from_step = self
            .plan
            .hand_offs
            .iter()
            .find(|h| h.declared.to_step.as_deref() == Some(key))
            .map(|h| h.declared.from_step.clone());
        let delivery = match from_step {
            Some(from) => reader
                .deliveries_of_run(self.run_id)?
                .into_iter()
                .rfind(|d| {
                    d.from_step == from
                        && d.to_step.as_deref() == Some(key)
                        && matches!(d.status.as_str(), "pending" | "delivered")
                        && d.review.as_deref() != Some("held")
                }),
            // Owner, 2026-12-02: the run's one hand-off carries the final
            // successful attempt's payload: the delivery made into it last.
            None if i == 0 => match reader.run_origin(self.run_id)?.and_then(|o| o.handoff_id) {
                Some(_) => reader.delivery_into_run(self.run_id)?,
                None => return Ok(None),
            },
            None => return Ok(None),
        };
        let Some(d) = delivery else {
            // Review round 1, item 3: a hand-off refused at its sending
            // commit fails the receiving step in words.
            let refused = reader
                .deliveries_of_run(self.run_id)?
                .into_iter()
                .any(|d| d.to_step.as_deref() == Some(key) && d.status == "refused");
            inputs.refused = Some(if refused {
                format!(
                    "the hand-off into step `{key}` was refused when its sending step finished (its Failure item says why), so nothing was delivered"
                )
            } else {
                format!(
                    "it reads the hand-off delivered into step `{key}`, and the journal holds none"
                )
            });
            return Ok(None);
        };
        Ok(Some(d))
    }

    /// Story 3.16 (D5, owner Q5): the payload of the held delivery `d` an AI
    /// reviewer reads, through the one hand-off input assembly: its
    /// `handoff` input, its parts and their text bytes. Story 4.28 (DR-294):
    /// a rows payload is its edge part, then each row's own fenced part as
    /// the assembly made it (its id and version outside the fence). `Err`
    /// in words when it cannot be read.
    pub(crate) fn review_payload(
        &self,
        d: &am_store::DeliveryRow,
    ) -> Result<Result<ReviewPayload, String>, StoreError> {
        let mut inputs = Inputs::empty();
        if self.hand_off_input(d, &mut inputs)? {
            return Ok(Err(inputs.refused.unwrap_or_default()));
        }
        if inputs.fenced.len() > 1 {
            for part in &inputs.fenced {
                // Review round 2, item 5c: a part that is not text is
                // refused (the gate fails, code `payload`), never dropped.
                let Part::Untrusted(u) = part else {
                    return Ok(Err(format!("the hand-off {} is not text", d.label)));
                };
                let am_domain::UntrustedContent::Text(_) = u.content() else {
                    return Ok(Err(format!("the hand-off {} is not text", d.label)));
                };
            }
        }
        let parts: Vec<Part> = inputs.trusted.into_iter().chain(inputs.fenced).collect();
        // Story 4.22: the payload's text bytes, counted toward the 1 MiB a
        // review is shown.
        let bytes = parts
            .iter()
            .map(|part| match part {
                Part::Trusted(t) => t.text().len(),
                Part::Untrusted(u) => match u.content() {
                    am_domain::UntrustedContent::Text(t) => t.len(),
                    am_domain::UntrustedContent::File(_) => 0,
                },
                _ => 0,
            })
            .sum();
        match inputs.rows.into_iter().next() {
            Some(row) if !parts.is_empty() => Ok(Ok((row, parts, bytes))),
            _ => Ok(Err(format!("the hand-off {} carries nothing", d.label))),
        }
    }

    /// Story 3.15 (AD-10, AD-27, AD-41, AD-43; owner Q1, Q2): the delivery
    /// `d` read as one `handoff` input labelled with its own label: an
    /// `output` payload is a `TrustedInput` only from an untainted producer
    /// (its committed taint, as the delivery holds it), a document version
    /// is fenced text, and rows are a `handoff` edge and one fenced `row`
    /// part each, read as the delivery pinned them. `Ok(true)` when it
    /// cannot be read: `inputs.refused` says why. Story 3.16: also the AI
    /// reviewer's one read of a held delivery ([`Run::review_payload`]).
    fn hand_off_input(
        &self,
        d: &am_store::DeliveryRow,
        inputs: &mut Inputs,
    ) -> Result<bool, StoreError> {
        hand_off_input(&*self.read()?, d, inputs)
    }

    fn previous_output(
        &self,
        p: usize,
        latest: &BTreeMap<&str, &StepRow>,
        rows: &[StepRow],
    ) -> Result<Option<StepRow>, StoreError> {
        let step = &self.plan.steps[p];
        let Some(prev) = latest
            .get(step.key.as_str())
            .filter(|row| row.status == StepStatus::Succeeded.as_str())
        else {
            return Ok(None);
        };
        if !matches!(step.hand_off, HandOff::Gate { .. }) {
            return Ok(Some((*prev).clone()));
        }
        let payload = self
            .read()?
            .inbox_items(self.run_id)?
            .into_iter()
            .find(|item| {
                item.step_run_id.as_deref() == Some(prev.id.as_str())
                    && item.kind == InboxKind::Review
            })
            .and_then(|item| item.payload);
        Ok(payload.and_then(|id| rows.iter().find(|r| r.id == id).cloned()))
    }

    /// The trusted part of a `gate_note` input (story 3.4, AD-10 (b)): the
    /// note on the item it names, trusted only through
    /// `TrustedInput::from_owner_note` with the resolver as committed in
    /// `resolved_by`. `Err` (in words) when the item holds no note or no
    /// person resolved it: the attempt must not start.
    fn gate_note(&self, input: &StepInput) -> Result<Result<TrustedInput, String>, StoreError> {
        let Some(item_id) = &input.from_item else {
            return Ok(Err(format!(
                "its gate note `{}` names no Inbox item",
                input.label
            )));
        };
        let Some(item) = self.read()?.inbox_item(item_id)? else {
            return Ok(Err(format!(
                "its gate note names the Inbox item {item_id}, which does not exist"
            )));
        };
        // The resolver as committed (AD-10 (b)): never recomputed.
        let resolver = item.resolver();
        let (Some(resolver), Some(note)) = (resolver, item.note) else {
            return Ok(Err(format!(
                "its gate note's Inbox item {item_id} holds no note from a person"
            )));
        };
        match TrustedInput::from_owner_note(input.label.clone(), note, &resolver) {
            Some(trusted) => Ok(Ok(trusted)),
            None => Ok(Err(format!(
                "its gate note's Inbox item {item_id} was resolved by {}, not by a person, so the note is not trusted and the step does not start (AD-10)",
                resolver.describe()
            ))),
        }
    }

    /// Story 4.23 (AD-27 Today line): an attempt's start, read once from
    /// the run's clock and cut to milliseconds (the journal's precision),
    /// so the instant the prompt is assembled at is exactly the one
    /// `StartAttempt` journals as `started_at`.
    pub(crate) fn attempt_start(&self) -> jiff::Timestamp {
        let read = self.plan.clock.now();
        jiff::Timestamp::from_millisecond(read.as_millisecond()).unwrap_or(read)
    }

    /// Story 4.23 (AD-27 Today line): the attempt's one date line, at its
    /// start `at` in the company zone from the pinned snapshot, built by
    /// am-domain's one constructor. A zone with no IANA name is an error in
    /// words naming it, never a fallback.
    pub(crate) fn today_at(&self, at: jiff::Timestamp) -> Result<Instruction, String> {
        let zone = &self.plan.money.timezone;
        today_line(at, zone).map_err(|e| {
            format!(
                "{e} (the run's zone is UTC{} at this attempt's start, with no name)",
                zone.to_offset(at)
            )
        })
    }

    /// What ToolGate needs of `step` for its started attempt `row`. Story
    /// 4.32, review round 1 (item 5; until story 4.9): an attempt that
    /// holds or derives from a Source record (traced through the journal)
    /// keeps only the grants that keep a record on this Mac and in the
    /// journal, so it is offered no other tool.
    pub(crate) fn step_facts(
        &self,
        step: &StepPlan,
        row: &StepRow,
    ) -> Result<StepTools, StoreError> {
        let mut facts = step_tools(step);
        let keeps = am_domain::tool_manifest::keeps_records_on_this_mac;
        if facts.grants.iter().all(|g| keeps(g)) {
            return Ok(facts);
        }
        let seeds = am_store::TraceSeeds {
            step_runs: vec![row.id.clone()],
            ..Default::default()
        };
        if !self.read()?.records_upstream(&seeds)?.is_empty() {
            facts.grants.retain(|g| keeps(g));
        }
        Ok(facts)
    }

    /// Step `i`'s attempt `row` does not start: the run stops with one
    /// Failure item in the engine's words (`why`), never an input's text,
    /// and the attempt stays queued.
    fn fail_before_start(
        &self,
        step: &StepPlan,
        row: &StepRow,
        why: &str,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        progress.reason = Some(format!("step `{}` did not start: {why}", step.key));
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Failure,
            payload: None,
            taint: Taint::Clean,
            title: format!("Step {} did not start", step.key),
            body: format!(
                "Step `{}` did not start, so the run failed: {why}. Step run {} stays queued.",
                step.key, row.id
            ),
            max_returns: None,
        };
        let item_id = item.id.clone();
        progress.finishing = Some("failed");
        self.exec(
            engine(),
            WriteCommand::FailBeforeStart {
                step_run_id: row.id.clone(),
                item,
            },
        )?;
        progress.item = Some(item_id);
        Ok(StepEnd::Failed)
    }

    /// Runs step `i`'s queued attempt `row` to its end, or to its gate.
    pub(crate) async fn run_step(
        &self,
        i: usize,
        row: &StepRow,
        rows: &[StepRow],
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let step = self.plan_of(i, row)?;
        // Story 3.22 (review triage round 1, R7; AD-8, AD-43): the rows a
        // step reads are read before its start commits, and the store
        // refuses an edge whose after-image is no longer its row's current
        // one (`RowRefused`). The inputs are then read again and the start
        // tried once more; a second refusal fails the step in words.
        let mut tries = 0;
        let (system, user, ad11, taint) = loop {
            tries += 1;
            let inputs = self.inputs_of(i, row, rows)?;
            if let Some(why) = &inputs.refused {
                // Fail closed (AD-10): an attempt whose gate note no person
                // wrote, or whose rows cannot be read (a row the table does
                // not hold, or one named twice), never starts (story 3.4,
                // review R5; story 3.22).
                return self.fail_before_start(step, row, why, progress);
            }
            if let HandOff::Gate { max_returns } = step.hand_off {
                return self.pause_at_gate(step, row, inputs, max_returns, progress);
            }
            let Inputs {
                rows: journaled,
                trusted,
                fenced,
                taint,
                missing,
                ..
            } = inputs;
            // Story 3.5 (AD-27): the one assembler builds the request's parts
            // in AD-27's order, and the journal's record of each, read at the
            // attempt's start (the clock once per try). Story 3.14: a
            // fan-in's missing-branch lines follow the step instruction.
            // Story 4.23 (AD-27 Today line): that one instant is also the
            // Today line's and the attempt's journaled `started_at`.
            let started_at = self.attempt_start();
            let today = match self.today_at(started_at) {
                Ok(line) => line,
                Err(why) => return self.fail_before_start(step, row, &why, progress),
            };
            let assembled = prompt::with_missing(
                prompt::assemble(
                    Slots {
                        role: step.system.clone(),
                        prompt: step.prompt.clone(),
                        step: step.instruction.clone(),
                        trusted,
                        produced_untrusted: fenced,
                        plan_inputs: step.inputs.clone(),
                        today: Some(today),
                    },
                    started_at,
                ),
                missing,
            );
            // Committed before the first call (AD-8): the attempt's start,
            // its inputs, its taint and the prompt it was sent.
            let started = self.exec(
                engine(),
                WriteCommand::StartAttempt {
                    step_run_id: row.id.clone(),
                    inputs: journaled,
                    taint,
                    prompt: assembled.parts,
                    // Story 3.6 (AD-21): the attempt's seat and the one table
                    // its step declares, which the store checks every row
                    // write against.
                    // Story 3.21: and the one document it versions, which the
                    // store checks its finish against.
                    writes: AttemptWrites {
                        seat: step.seat.clone(),
                        table: step.table.as_ref().map(|t| t.id.clone()),
                        document: step.document.clone(),
                    },
                    started_at,
                },
            );
            match started {
                Ok(()) => break (assembled.system, assembled.user, assembled.ad11, taint),
                Err(StoreError::RowRefused(words))
                    if !step.row_inputs.is_empty() || declared_table_read(step).is_some() =>
                {
                    if tries < 2 {
                        continue;
                    }
                    return self.fail_before_start(
                        step,
                        row,
                        &format!(
                            "a row it reads changed while it was starting, again after it read its rows a second time ({words})"
                        ),
                        progress,
                    );
                }
                Err(e) => return Err(e),
            }
        };
        progress.open_step = Some(row.id.clone());
        // A fresh attempt's whole cap, from tokio's clock right after its
        // start committed (review P1; a resumed attempt's is what it had
        // left, story 3.9).
        let deadline = tokio::time::Instant::now() + step.limits.wall_clock;
        let attempt = Attempt {
            system,
            ad11,
            messages: vec![Message {
                role: Role::User,
                parts: user,
            }],
            carry: taint,
            after_tools: false,
            at: 0,
            deadline,
            first: None,
            answer: None,
        };
        self.turns(i, row, attempt, progress).await
    }

    /// The seat inside step `step`'s attempt, as its tool calls act.
    pub(crate) fn seat_of(&self, step: &StepPlan) -> Actor {
        Actor::Seat {
            seat: step.seat.clone(),
            run: self.run_uuid,
            step: step.key.clone(),
        }
    }

    /// Step `i`'s attempt `row`, started (or resumed, story 3.9) in the
    /// state `attempt`: its bounded loop of model turns, to its end or its
    /// gate.
    pub(crate) async fn turns(
        &self,
        i: usize,
        row: &StepRow,
        attempt: Attempt,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let step = self.plan_of(i, row)?;
        let Attempt {
            system,
            ad11,
            mut messages,
            // The taint the next reservation carries: the attempt's, then
            // tainted once an untrusted tool result is appended (an engine
            // result leaves it as it is).
            mut carry,
            // Story 2.6, W1: whether a turn of this attempt asked for a tool.
            mut after_tools,
            // Story 3.8: the link the attempt's turns start on (sticky: a
            // switch holds for the rest of the attempt; a new attempt starts
            // at 0).
            mut at,
            deadline,
            // Story 3.9: a resumed turn's number and first try.
            mut first,
            // Story 3.10 (S5): the owner's note's record, for the next call.
            mut answer,
        } = attempt;
        let seat = self.seat_of(step);
        // Story 3.6 (AD-46): what this step is offered, and ToolGate's view
        // of it; story 4.9: with the URLs and instruction words its
        // attempt's trusted parts give the tainted-read rule.
        let mut facts = self.step_facts(step, row)?;
        facts.net = StepNet::of(&ad11, &messages);
        let offered = self.tools.gate.offered(&facts);
        // Story 3.13 (AD-8): the offer is fixed for the attempt, so its
        // names are journaled once (insert-or-ignore on a resumed turn) and
        // the run's journal shows what the model was offered.
        if !offered.is_empty() {
            self.exec(
                engine(),
                WriteCommand::RecordOfferedTools {
                    step_run_id: row.id.clone(),
                    tools: offered.iter().map(|t| t.name.clone()).collect(),
                },
            )?;
        }
        // Story 3.5 (AD-36): the repair call's own parts, once the final
        // message failed its schema and a turn and time remain; `repaired`
        // once that call is reserved (at most one per attempt).
        let mut pending_repair: Option<Vec<NewPromptPart>> = None;
        let mut repaired = false;
        // Review R6: every link left in the attempt, for its Failure item.
        let mut trail: Vec<Trail> = Vec::new();
        loop {
            // Nothing starts once the deadline has passed (review P7).
            if tokio::time::Instant::now() >= deadline {
                return self.fail_with_item(
                    step,
                    row,
                    carry,
                    None,
                    None,
                    Cap::WallClock(step.limits.wall_clock),
                    progress,
                );
            }
            // Story 3.8: the turn's number in the attempt; its tries share it.
            // Story 3.9: a resumed turn keeps its number (a lost try used
            // none, Q4) and goes on from its tries so far.
            let resumed = first.take();
            let turn_no = match &resumed {
                Some(f) => f.turn,
                None => i64::from(self.turns_of(&row.id)?) + 1,
            };
            let (purpose, own_parts) = match pending_repair.take() {
                Some(parts) => (CallPurpose::Repair, parts),
                None => (CallPurpose::Turn, answer.take().into_iter().collect()),
            };
            let request = ChatRequest {
                model: step.model.clone(),
                system: system.clone(),
                messages: messages.clone(),
                // A repair call offers no tool (story 3.5, review R9): it
                // asks for one message that matches the schema.
                tools: match purpose {
                    CallPurpose::Repair => Vec::new(),
                    CallPurpose::Turn => offered.clone(),
                },
                max_output_tokens: step.max_output_tokens.unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS),
                context_window: am_domain::CheckedWindow::no_window_checked(),
            };
            // Story 3.8 (AD-8, AD-9, AD-19): the turn's tries, through the
            // seat's links; each reserved (story 3.7) before it is sent.
            let tried = self
                .try_chain(
                    step,
                    row,
                    &mut at,
                    &mut trail,
                    Turn {
                        number: turn_no,
                        request: &request,
                        carry,
                        purpose,
                        own_parts,
                        deadline,
                        start: resumed.map(|f| (f.kind, f.tries)),
                    },
                    progress,
                )
                .await?;
            let (call_id, turn, timed_out, budget) = match tried {
                Tried::Answer {
                    call_id,
                    turn,
                    timed_out,
                    budget,
                } => (call_id, turn, timed_out, budget),
                Tried::OutOfTime => {
                    return self.fail_with_item(
                        step,
                        row,
                        carry,
                        None,
                        None,
                        Cap::WallClock(step.limits.wall_clock),
                        progress,
                    );
                }
                Tried::Ended(end) => return Ok(end),
            };
            if timed_out {
                let usage = turn.as_ref().ok().and_then(|out| out.usage);
                // Story 3.5 (review R10): a final message in hand that does
                // not match its schema fails as a schema failure, with no
                // time left to repair it. A valid one, a tool request or a
                // cancelled call still loses to the deadline (P7).
                if let Ok(out) = &turn
                    && out.tool_calls.is_empty()
                    && out.stop == StopReason::EndTurn
                    && let Some((id, words)) = self.schema_findings(i, step, &out.text)
                {
                    let cap = if purpose == CallPurpose::Repair {
                        // The one repair was used and did not fix it.
                        Cap::Schema { id, words }
                    } else {
                        Cap::SchemaNoTime {
                            id,
                            words,
                            wall_clock: step.limits.wall_clock,
                        }
                    };
                    return self.fail_with_item(
                        step,
                        row,
                        carry,
                        Some(CallSettlement { call_id, usage }),
                        None,
                        cap,
                        progress,
                    );
                }
                return self.fail_with_item(
                    step,
                    row,
                    carry,
                    Some(CallSettlement { call_id, usage }),
                    None,
                    Cap::WallClock(step.limits.wall_clock),
                    progress,
                );
            }
            if let Some(why) = failure_of(step, &turn, after_tools, budget) {
                let usage = turn.as_ref().ok().and_then(|out| out.usage);
                return self.fail(step, row, Some((call_id, usage)), why, progress);
            }
            let Ok(mut out) = turn else {
                unreachable!("failure_of names every provider error");
            };
            if !out.tool_calls.is_empty() {
                after_tools = true;
            }
            // Story 3.5 (review R9): a repair call offers no tool, so a tool
            // call in its reply is an invalid final message; the step fails.
            if purpose == CallPurpose::Repair
                && !out.tool_calls.is_empty()
                && let Some(declared) = &step.output_schema
            {
                return self.fail_with_item(
                    step,
                    row,
                    carry,
                    Some(CallSettlement {
                        call_id,
                        usage: out.usage,
                    }),
                    None,
                    Cap::Schema {
                        id: declared.id.clone(),
                        words: "its reply asked for a tool, and the repair call offers none".into(),
                    },
                    progress,
                );
            }
            if out.tool_calls.is_empty() {
                // Story 3.5 (AD-36): the final message is checked against
                // the step's schema before anything reads it (a loop-back's
                // reasons included).
                // Story 4.24 (AD-36 amended 2026-12-07): a passing message
                // is the reader's text from here on (stored, handed on).
                let checked = match (&step.output_schema, self.schemas.get(i)) {
                    (Some(declared), Some(Some(compiled))) => {
                        Some((declared, schema::check(compiled, &out.text)))
                    }
                    _ => None,
                };
                let checked = match checked {
                    Some((_, Ok(json))) => {
                        out.text = json;
                        None
                    }
                    Some((declared, Err(findings))) => Some((declared, findings)),
                    None => None,
                };
                if let Some((declared, findings)) = checked {
                    let words = schema::words(&findings);
                    let settle = CallSettlement {
                        call_id: call_id.clone(),
                        usage: out.usage,
                    };
                    if repaired {
                        return self.fail_with_item(
                            step,
                            row,
                            carry,
                            Some(settle),
                            None,
                            Cap::Schema {
                                id: declared.id.clone(),
                                words,
                            },
                            progress,
                        );
                    }
                    // No time left (review R10): the repair is a model call
                    // like any other, and nothing starts past the deadline.
                    if tokio::time::Instant::now() >= deadline {
                        return self.fail_with_item(
                            step,
                            row,
                            carry,
                            Some(settle),
                            None,
                            Cap::SchemaNoTime {
                                id: declared.id.clone(),
                                words,
                                wall_clock: step.limits.wall_clock,
                            },
                            progress,
                        );
                    }
                    // The repair is a model call like any other: the
                    // iteration cap counts it (story 3.8: as turns).
                    let made = self.turns_of(&row.id)?;
                    if made >= step.limits.iterations {
                        return self.fail_with_item(
                            step,
                            row,
                            carry,
                            Some(settle),
                            None,
                            Cap::SchemaNoTurn {
                                id: declared.id.clone(),
                                words,
                                iterations: step.limits.iterations,
                            },
                            progress,
                        );
                    }
                    self.exec(
                        engine(),
                        WriteCommand::SettleCall {
                            call_id,
                            usage: out.usage,
                            left: None,
                            reply: None,
                        },
                    )?;
                    // The repair's parts: the invalid reply (the attempt's
                    // own words, carrying the attempt's taint) and the
                    // schema's repair instruction, which am-app built from
                    // config. The validation words go into no prompt.
                    pending_repair = Some(vec![
                        NewPromptPart {
                            slot: PromptSlot::Reply,
                            kind: PromptKind::Assistant,
                            label: format!("reply:{}@{}", step.key, row.attempt),
                            taint: carry,
                            text: Some(out.text.clone()),
                        },
                        NewPromptPart {
                            slot: PromptSlot::Repair,
                            kind: PromptKind::Instruction,
                            label: "repair".into(),
                            taint: Taint::Clean,
                            text: Some(declared.repair.text().to_string()),
                        },
                    ]);
                    repaired = true;
                    // The repair request (review T3): the attempt's own first
                    // user message, the invalid final text, the repair
                    // instruction. Earlier tool turns are not replayed: the
                    // repair call offers no tool, and a provider may refuse a
                    // tool block with none defined.
                    let first = messages[0].clone();
                    messages = vec![
                        first,
                        Message {
                            role: Role::Assistant,
                            parts: vec![Part::AssistantText(out.text)],
                        },
                        Message {
                            role: Role::User,
                            parts: vec![Part::Instruction(declared.repair.clone())],
                        },
                    ];
                    continue;
                }
                return self.end_turn(step, row, call_id, out, carry, progress);
            }
            // The iteration cap, from the journal: a turn that asks for
            // tools needs one more turn, which the cap may not allow (story
            // 3.8: turns, so retries and switches never use one up).
            let made = self.turns_of(&row.id)?;
            if made >= step.limits.iterations {
                return self.fail_with_item(
                    step,
                    row,
                    carry,
                    Some(CallSettlement {
                        call_id,
                        usage: out.usage,
                    }),
                    None,
                    Cap::Iterations(step.limits.iterations),
                    progress,
                );
            }
            // Story 3.9 (Q5): the tool turn's reply commits with its
            // settlement, so a resume rebuilds this turn and never sends it
            // again; its text and tool calls only (DR-221: never thinking),
            // with the attempt's taint. An entry over the journal's limit is
            // never cut short: the step fails in words (condition (c)).
            let tool_calls_json = tool_calls_json(&out.tool_calls);
            if out.text.len() > JOURNAL_ENTRY_LIMIT || tool_calls_json.len() > JOURNAL_ENTRY_LIMIT {
                let why = format!(
                    "its tool turn's reply is {} bytes, over the journal's limit of 1 MiB (1048576 bytes) per entry, so it cannot be saved for a resume; it is never cut short, its tools were not run and nothing of it was kept",
                    out.text.len().max(tool_calls_json.len())
                );
                return self.fail(step, row, Some((call_id, out.usage)), why, progress);
            }
            self.exec(
                engine(),
                WriteCommand::SettleCall {
                    call_id,
                    usage: out.usage,
                    left: None,
                    reply: Some(TurnReply {
                        text: out.text.clone(),
                        tool_calls_json,
                        taint: carry,
                    }),
                },
            )?;
            let mut results = Vec::new();
            let mut untrusted = false;
            for call in &out.tool_calls {
                // Story 3.11 (D5): a stop before each tool's admission; a
                // tool already running (an engine write) is never raced.
                if self.cancel.is_cancelled() {
                    return self.stop(None, progress);
                }
                match self
                    .tool_call(&facts, step, row, &seat, call, carry, deadline, progress)
                    .await?
                {
                    ToolEnd::Result(content) => {
                        untrusted = true;
                        results.push(Part::ToolResult {
                            call_id: call.id.clone(),
                            content,
                        });
                    }
                    ToolEnd::Engine(result) => results.push(Part::EngineResult {
                        call_id: call.id.clone(),
                        result,
                    }),
                    ToolEnd::Stopped(end) => return Ok(end),
                }
            }
            let mut said = Vec::new();
            if !out.text.is_empty() {
                said.push(Part::AssistantText(out.text.clone()));
            }
            said.extend(out.tool_calls.iter().cloned().map(Part::ToolCall));
            messages.push(Message {
                role: Role::Assistant,
                parts: said,
            });
            messages.push(Message {
                role: Role::User,
                parts: results,
            });
            // Tool results are untrusted (AD-10): the attempt is tainted,
            // committed with the next call's reservation. An engine result
            // (a successful `table_write`, AD-10 as amended 2026-11-24) is
            // built from engine values only and leaves it as it is.
            if untrusted {
                carry = Taint::Tainted;
            }
        }
    }

    /// Story 3.5: the schema's id and the findings in words when `text` does
    /// not match step `i`'s output schema; `None` when it matches or the step
    /// declares none.
    fn schema_findings(&self, i: usize, step: &StepPlan, text: &str) -> Option<(String, String)> {
        let declared = step.output_schema.as_ref()?;
        let compiled = self.schemas.get(i)?.as_ref()?;
        schema::check(compiled, text)
            .err()
            .map(|findings| (declared.id.clone(), schema::words(&findings)))
    }

    /// Story 3.8: how many turns the attempt `step_run_id` has made (its
    /// calls' distinct `turn`s; a call from before 0015 is a turn of its
    /// own), so retries and switches never use up `limits.iterations`.
    pub(crate) fn turns_of(&self, step_run_id: &str) -> Result<u32, StoreError> {
        let calls = self.read()?.calls_for_step(step_run_id)?;
        let turns: BTreeSet<(bool, i64)> = calls
            .iter()
            .map(|c| match c.turn {
                Some(t) => (true, t),
                None => (false, c.call_seq),
            })
            .collect();
        Ok(turns.len() as u32)
    }

    /// The call limit of `link`'s Account (story 4.25).
    fn call_limit(&self, link: &ModelLink) -> Duration {
        self.plan
            .call_limits
            .get(&link.account)
            .copied()
            .unwrap_or(PER_CALL_LIMIT)
    }

    /// Story 4.25: the step's own time limit as words name it: an AI
    /// review's `timeout` when that is what bounds it, else the seat's
    /// wall clock.
    fn own_limit(&self, step: &StepPlan, row: &StepRow) -> String {
        let wall = step.limits.wall_clock;
        let whose = if crate::review::is_review(row) {
            let timeout = row
                .step_key
                .strip_suffix(".review")
                .and_then(|key| self.review_of(key))
                .and_then(|r| r.timeout);
            if let Some(t) = timeout.filter(|t| *t <= wall) {
                return format!("the review's timeout of {}", duration_words(t));
            }
            "reviewer"
        } else {
            "step"
        };
        format!(
            "the {whose}'s wall_clock cap of {} (limits.wall_clock)",
            duration_words(wall)
        )
    }

    /// One model call on `link`, cancelled through its own child token at
    /// its Account's limit, or at `deadline` (the step's own limit) when
    /// that is sooner or the same; the run's token is untouched. A reply
    /// ready at the limit loses to it.
    async fn call_within(
        &self,
        link: &ModelLink,
        request: ChatRequest,
        deadline: tokio::time::Instant,
    ) -> Call {
        let child = self.cancel.child_token();
        let limit = (tokio::time::Instant::now() + self.call_limit(link)).min(deadline);
        let stream = link.provider.stream(
            request,
            TokenSignal::signal(child.clone()),
            Arc::new(NullSink),
        );
        // Story 3.11 review R8: whether the call's future was ever polled
        // (a provider may start sending only when first polled).
        let polled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut call = {
            let polled = polled.clone();
            Box::pin(async move {
                polled.store(true, std::sync::atomic::Ordering::SeqCst);
                stream.await
            })
        };
        let unpolled = || ChatOutcome {
            text: String::new(),
            tool_calls: vec![],
            usage: None,
            stop: StopReason::Cancelled,
            reasoning_chars: 0,
        };
        tokio::select! {
            biased;
            // Story 3.11 (D5): a stop cancels the call's child token with
            // the run's; the provider has `STOP_GRACE` to answer it (with
            // the usage it counted), else the call is dropped and settles
            // at its reservation. A call never polled yet is dropped
            // without being polled (review R8): nothing more is sent.
            () = self.cancel.cancelled() => {
                child.cancel();
                if !polled.load(std::sync::atomic::Ordering::SeqCst) {
                    drop(call);
                    return Call::Done(Ok(unpolled()));
                }
                match tokio::time::timeout(STOP_GRACE, call).await {
                    Ok(turn) => Call::Done(turn),
                    Err(_) => Call::Done(Ok(unpolled())),
                }
            }
            () = tokio::time::sleep_until(limit) => {
                child.cancel();
                let turn = match tokio::time::timeout(CANCEL_GRACE, call).await {
                    Ok(turn) => turn,
                    // A call that does not stop settles at its reservation.
                    Err(_) => Ok(ChatOutcome {
                        text: String::new(),
                        tool_calls: vec![],
                        usage: None,
                        stop: StopReason::Cancelled,
                        reasoning_chars: 0,
                    }),
                };
                if limit >= deadline {
                    Call::WallClock(turn)
                } else {
                    Call::TimedOut(turn.ok().and_then(|out| out.usage))
                }
            }
            turn = &mut call => Call::Done(turn),
        }
    }

    /// One tool call the model asked for: the deadline, the tool-call cap
    /// from the journal, then ToolGate's admission (uses counted per step
    /// run; story 3.6: the seat's grants, the class and, for `table_write`,
    /// the declared table), then the call journaled `issued` before ToolGate
    /// runs it, within the wall-clock `deadline`. The name is journaled and
    /// audited as ToolGate labels it. A successful `table_write` was
    /// finished by the store's row command itself (`succeeded`, its result
    /// kind `engine`): it comes back as the engine's result.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn tool_call(
        &self,
        facts: &StepTools,
        step: &StepPlan,
        row: &StepRow,
        seat: &Actor,
        call: &ToolCall,
        carry: Taint,
        deadline: tokio::time::Instant,
        progress: &mut Progress,
    ) -> Result<ToolEnd, StoreError> {
        let tools = self.tools;
        // Nothing starts once the deadline has passed (review P7).
        if tokio::time::Instant::now() >= deadline {
            let end = self.fail_with_item(
                step,
                row,
                carry,
                None,
                None,
                Cap::WallClock(step.limits.wall_clock),
                progress,
            )?;
            return Ok(ToolEnd::Stopped(end));
        }
        // The model's name for the tool, as the journal may hold it; the
        // gate labels the call it is handed itself (once).
        let name = tools.gate.label(&call.name);
        let journaled = self.read()?.tool_calls(&row.id)?;
        let used = journaled.iter().filter(|t| t.status != "refused").count() as u32;
        // AD-8: the call's key is its attempt and its sequence; its row id
        // is the one a row write names.
        let place = CallPlace {
            step_run_id: row.id.clone(),
            call_seq: journaled.len() as i64 + 1,
            tool_call_id: new_id(),
            taint: carry,
        };
        let record = |status: &str| WriteCommand::RecordToolCall {
            tool_call_id: place.tool_call_id.clone(),
            step_run_id: row.id.clone(),
            call_seq: place.call_seq,
            tool: name.clone(),
            status: status.into(),
        };
        if used >= step.limits.tool_calls {
            self.exec(engine(), record("refused"))?;
            let end = self.fail_with_item(
                step,
                row,
                carry,
                None,
                None,
                Cap::ToolCalls(step.limits.tool_calls),
                progress,
            )?;
            return Ok(ToolEnd::Stopped(end));
        }
        // Story 4.32, review round 1 (item 5): a granted tool the attempt
        // was not given, as it holds or derives from a record.
        if step.grants.contains(&name) && !facts.grants.contains(&name) {
            self.exec(engine(), record("refused"))?;
            let why = crate::source_inputs::tool_withheld(&name);
            let end = self.fail(step, row, None, why, progress)?;
            return Ok(ToolEnd::Stopped(end));
        }
        let admitted = tools.gate.admit(seat, facts, &place, call);
        self.write_refusals()?;
        let permit = match admitted {
            Ok(permit) => permit,
            Err(why) => {
                self.exec(engine(), record("refused"))?;
                let end = self.fail(step, row, None, why, progress)?;
                return Ok(ToolEnd::Stopped(end));
            }
        };
        // Story 4.8 (AD-8, AD-10, AD-11, AD-15): an external-effect call is
        // never run by the drive: it is held for a person's Approve once.
        // Story 4.9: so is a tainted read that breaks the tainted-read rule.
        if let Some(kind) = permit.hold() {
            drop(permit);
            return self.hold_external(step, row, &name, &place, call, carry, kind, progress);
        }
        // Committed before the tool runs (AD-8).
        self.exec(engine(), record("issued"))?;
        self.run_admitted(step, row, &name, &place, permit, carry, deadline, progress)
            .await
    }

    /// Story 4.8 (AD-8, AD-10, AD-11, AD-28; RULE-10): the external-effect
    /// call ToolGate admitted at `place`, held: its attempt waits with one
    /// Approval item and the call's payload exactly as the model sent it
    /// (`HoldExternalCall`); nothing runs. A fan-out branch and an AI
    /// review step never wait for a person, and an attempt asks one
    /// approval: such a call is journaled `refused` and fails the step
    /// with a Failure item, in words; it was not run.
    ///
    /// Story 4.9 (AD-11's tainted-read rule): a held tainted read (`kind`
    /// [`HoldKind::TaintedRead`]) is held the same way, shown with the host
    /// its `url` names (none for a search); every Approval item of a
    /// tainted attempt ends with the R10 line ([`R10_UNTRUSTED`]).
    #[allow(clippy::too_many_arguments)]
    fn hold_external(
        &self,
        step: &StepPlan,
        row: &StepRow,
        name: &str,
        place: &CallPlace,
        call: &ToolCall,
        carry: Taint,
        kind: HoldKind,
        progress: &mut Progress,
    ) -> Result<ToolEnd, StoreError> {
        let refuse = |why: String, progress: &mut Progress| -> Result<ToolEnd, StoreError> {
            self.exec(
                engine(),
                WriteCommand::RecordToolCall {
                    tool_call_id: place.tool_call_id.clone(),
                    step_run_id: row.id.clone(),
                    call_seq: place.call_seq,
                    tool: name.to_string(),
                    status: "refused".into(),
                },
            )?;
            if self.branch || crate::review::is_review(row) {
                return Ok(ToolEnd::Stopped(self.fail(step, row, None, why, progress)?));
            }
            progress.reason = Some(format!("step `{}` failed: {why}", step.key));
            let item = NewInboxItem {
                id: new_id(),
                kind: InboxKind::Failure,
                payload: Some(row.id.clone()),
                taint: carry,
                title: format!("Step {} could not call {name}", step.key),
                body: format!("Step `{}` failed: {why}", step.key),
                max_returns: None,
            };
            let item_id = item.id.clone();
            progress.finishing = Some("failed");
            self.exec(
                engine(),
                WriteCommand::FailWithItem {
                    step_run_id: row.id.clone(),
                    settle: None,
                    output: None,
                    item,
                },
            )?;
            progress.open_step = None;
            progress.item = Some(item_id);
            Ok(ToolEnd::Stopped(StepEnd::Failed))
        };
        if kind == HoldKind::TaintedRead {
            return self.hold_tainted_read(step, row, name, place, call, carry, refuse, progress);
        }
        // Review round 1 (L3): a call is shown with where it goes; one whose
        // tool names no host is never raised for approval. The model gets a
        // tool error, and nothing ran.
        let Some(host) = self.tools.gate.host(name) else {
            self.exec(
                engine(),
                WriteCommand::RecordToolCall {
                    tool_call_id: place.tool_call_id.clone(),
                    step_run_id: row.id.clone(),
                    call_seq: place.call_seq,
                    tool: name.to_string(),
                    status: "issued".into(),
                },
            )?;
            let words = format!(
                "The external-effect tool {name} names no host, so its call cannot be shown with where it goes and is not raised for approval; it was not run."
            );
            let content = UntrustedData::text(format!("tool:{name}"), words.clone());
            self.exec(
                engine(),
                WriteCommand::FinishToolCall {
                    tool_call_id: place.tool_call_id.clone(),
                    status: "failed".into(),
                    result: Some(UntrustedText {
                        text: words,
                        taint: Taint::Tainted,
                        label: Some(format!("tool:{name}")),
                    }),
                },
            )?;
            return Ok(ToolEnd::Result(content));
        };
        if self.branch || crate::review::is_review(row) {
            return refuse(
                format!(
                    "it asked for the external-effect tool {name}, whose call waits for your approval, and a fan-out branch or a review step never waits for a person; the call was not run"
                ),
                progress,
            );
        }
        let asked = self
            .read()?
            .tool_approvals(self.run_id)?
            .into_iter()
            .any(|a| a.step_run_id == row.id);
        if asked {
            return refuse(
                format!(
                    "it asked for a second external-effect call ({name}) in one attempt, and an attempt asks your approval once; the call was not run"
                ),
                progress,
            );
        }
        let mut body = format!(
            "Step `{}` asks to call the external-effect tool {name} on {host}. Nothing was run. Approve it once in the app to run exactly the arguments shown, once, or deny it.",
            step.key
        );
        if carry.is_tainted() {
            body.push(' ');
            body.push_str(R10_UNTRUSTED);
        }
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Approval,
            payload: None,
            taint: carry,
            title: format!("Approve the call of {name}?"),
            body,
            max_returns: None,
        };
        self.raise_hold(row, name, place, call, Some(host), item, progress)
    }

    /// Story 4.9 (AD-11's tainted-read rule): a tainted attempt's read that
    /// is not a recorded URL on an allowed host (or a search of words
    /// outside its instructions), held: on a fan-out branch or a review
    /// step, or as the attempt's second held call, it fails the step with
    /// nothing run (4.8's rules, through `refuse`); otherwise one Approval
    /// item with the exact arguments and the host its `url` names.
    #[allow(clippy::too_many_arguments)]
    fn hold_tainted_read(
        &self,
        step: &StepPlan,
        row: &StepRow,
        name: &str,
        place: &CallPlace,
        call: &ToolCall,
        carry: Taint,
        refuse: impl Fn(String, &mut Progress) -> Result<ToolEnd, StoreError>,
        progress: &mut Progress,
    ) -> Result<ToolEnd, StoreError> {
        if self.branch || crate::review::is_review(row) {
            return refuse(
                format!(
                    "it read untrusted content and asked for the read tool {name} with a URL not recorded for it on an allowed host (or a search of words outside its instructions); such a read waits for your approval, and a fan-out branch or a review step never waits for a person; the call was not run"
                ),
                progress,
            );
        }
        let asked = self
            .read()?
            .tool_approvals(self.run_id)?
            .into_iter()
            .any(|a| a.step_run_id == row.id);
        if asked {
            return refuse(
                format!(
                    "it asked for a second held call ({name}) in one attempt, and an attempt asks your approval once; the call was not run"
                ),
                progress,
            );
        }
        let host = crate::toolgate::read_host(&call.arguments_json);
        // Round 2 (MEDIUM 3): a runner's local write in a tainted attempt is
        // held too, never run.
        let read = self
            .tools
            .gate
            .manifest(name)
            .is_none_or(|m| m.class == crate::toolgate::ActionClass::Read);
        let body = if read {
            format!(
                "Step `{}` asks to call the read tool {name}. Nothing was run: the step read untrusted content, and the call is not a URL recorded for the step on an allowed host (or its search uses words outside the step's instructions). This version does not run a held read, so deny it; the exact arguments are shown. {R10_UNTRUSTED}",
                step.key
            )
        } else {
            format!(
                "Step `{}` asks to call the tool {name}, which writes outside the engine's records. Nothing was run: the step read untrusted content. This version does not run it, so deny it; the exact arguments are shown. {R10_UNTRUSTED}",
                step.key
            )
        };
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Approval,
            payload: None,
            taint: carry,
            title: if read {
                format!("Approve the read of {name}?")
            } else {
                format!("Approve the call of {name}?")
            },
            body,
            max_returns: None,
        };
        self.raise_hold(row, name, place, call, host, item, progress)
    }

    /// Story 4.8: commits the held call and its Approval item; the attempt
    /// waits.
    #[allow(clippy::too_many_arguments)]
    fn raise_hold(
        &self,
        row: &StepRow,
        name: &str,
        place: &CallPlace,
        call: &ToolCall,
        host: Option<String>,
        item: NewInboxItem,
        progress: &mut Progress,
    ) -> Result<ToolEnd, StoreError> {
        let item_id = item.id.clone();
        self.exec(
            engine(),
            WriteCommand::HoldExternalCall {
                step_run_id: row.id.clone(),
                call: am_store::HeldCall {
                    tool_call_id: place.tool_call_id.clone(),
                    call_seq: place.call_seq,
                    model_call_id: call.id.clone(),
                    tool: name.to_string(),
                    host,
                    arguments_json: call.arguments_json.clone(),
                },
                item,
            },
        )?;
        progress.open_step = None;
        progress.item = Some(item_id);
        Ok(ToolEnd::Stopped(StepEnd::Waiting))
    }

    /// Story 3.9 (AD-8, P5): a `table_write` the journal holds `issued` and
    /// whose row write never committed (its transaction holds the receipt
    /// and the finish): admitted again at its own place (step run, call
    /// sequence, tool call id) and written once; the store's key refuses a
    /// second row even across kills.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn redo_write(
        &self,
        facts: &StepTools,
        step: &StepPlan,
        row: &StepRow,
        seat: &Actor,
        call: &ToolCall,
        issued: &ToolCallRow,
        carry: Taint,
        deadline: tokio::time::Instant,
        progress: &mut Progress,
    ) -> Result<ToolEnd, StoreError> {
        // Review round 2, R10: nothing starts once the deadline has passed.
        if tokio::time::Instant::now() >= deadline {
            self.exec(
                engine(),
                WriteCommand::FinishToolCall {
                    tool_call_id: issued.id.clone(),
                    status: "failed".into(),
                    result: None,
                },
            )?;
            let end = self.fail_with_item(
                step,
                row,
                carry,
                None,
                None,
                Cap::WallClock(step.limits.wall_clock),
                progress,
            )?;
            return Ok(ToolEnd::Stopped(end));
        }
        let place = CallPlace {
            step_run_id: row.id.clone(),
            call_seq: issued.call_seq,
            tool_call_id: issued.id.clone(),
            taint: carry,
        };
        let admitted = self.tools.gate.admit(seat, facts, &place, call);
        self.write_refusals()?;
        match admitted {
            Ok(permit) => {
                self.run_admitted(
                    step,
                    row,
                    &issued.tool,
                    &place,
                    permit,
                    carry,
                    deadline,
                    progress,
                )
                .await
            }
            Err(why) => {
                self.exec(
                    engine(),
                    WriteCommand::FinishToolCall {
                        tool_call_id: issued.id.clone(),
                        status: "failed".into(),
                        result: None,
                    },
                )?;
                Ok(ToolEnd::Stopped(self.fail(step, row, None, why, progress)?))
            }
        }
    }

    /// Story 3.9: the tool uses the journal holds for the attempt `row`
    /// (but the issued call about to be written again), counted into
    /// ToolGate's per-step limits as a fresh gate would not.
    pub(crate) fn count_journaled_uses(
        &self,
        row: &StepRow,
        but: Option<&str>,
    ) -> Result<(), StoreError> {
        let journaled = self.read()?.tool_calls(&row.id)?;
        let tools: Vec<String> = journaled
            .iter()
            .filter(|t| t.status != "refused" && Some(t.id.as_str()) != but)
            .map(|t| t.tool.clone())
            .collect();
        self.tools
            .gate
            .count_uses(&self.run_uuid.to_string(), &row.id, &tools);
        Ok(())
    }

    /// Writes the refusals ToolGate audited.
    fn write_refusals(&self) -> Result<(), StoreError> {
        for event in self.tools.refusals.take() {
            self.exec(
                event.actor,
                WriteCommand::Audit {
                    action: event.action,
                    target: event.target,
                    outcome: event.outcome,
                    hash: event.hash,
                    args: event.args,
                },
            )?;
        }
        Ok(())
    }

    /// Runs a call ToolGate admitted at `place` (journaled `issued`), within
    /// the wall-clock `deadline`, and finishes it in the journal: an
    /// untrusted result (or a tool's own failure words) is journaled with
    /// the finish, tainted (story 3.9, Q5); a successful `table_write` or
    /// `write_document` was finished by the store's own command.
    #[allow(clippy::too_many_arguments)]
    async fn run_admitted(
        &self,
        step: &StepPlan,
        row: &StepRow,
        name: &str,
        place: &CallPlace,
        permit: crate::toolgate::Permit,
        carry: Taint,
        deadline: tokio::time::Instant,
        progress: &mut Progress,
    ) -> Result<ToolEnd, StoreError> {
        let tools = self.tools;
        let child = self.cancel.child_token();
        let running = tools.gate.run(permit, TokenSignal::signal(child.clone()));
        let result = if is_store_finished(name) {
            // The row or document write (or, story 4.33a, DR-367, the
            // Proposal and its call's finish) commits on the store's writer
            // before the gate answers: its outcome is reported as it is,
            // never raced.
            let written = running.await;
            if matches!(
                written,
                Ok(GateOutput::Engine(_)) | Ok(GateOutput::Untrusted(_))
            ) {
                tools.commits.committed();
            }
            Some(written)
        } else {
            // A tool done at the deadline loses to it (review P7).
            tokio::select! {
                biased;
                () = tokio::time::sleep_until(deadline) => {
                    child.cancel();
                    None
                }
                result = running => Some(result),
            }
        };
        let finish = |status: &str, result: Option<UntrustedText>| WriteCommand::FinishToolCall {
            tool_call_id: place.tool_call_id.clone(),
            status: status.into(),
            result,
        };
        // Story 3.9 (Q5): an untrusted result is journaled with the finish,
        // tainted (AD-10); one over the journal's limit is never cut short:
        // the call fails and so does the step, in words (condition (c)).
        let journaled = |content: &UntrustedData| match content.content() {
            UntrustedContent::Text(text) if text.len() > JOURNAL_ENTRY_LIMIT => Err(format!(
                "tool \"{name}\" gave a result of {} bytes, over the journal's limit of 1 MiB (1048576 bytes) per entry, so it cannot be saved for a resume; it is never cut short, and the model was not given it",
                text.len()
            )),
            UntrustedContent::Text(text) => Ok(Some(UntrustedText {
                text: text.clone(),
                taint: Taint::Tainted,
                label: Some(content.label().to_string()),
            })),
            // A file part is never journaled as text: a resume of this
            // attempt fails in words.
            UntrustedContent::File(_) => Ok(None),
        };
        match result {
            None => {
                self.exec(engine(), finish("failed", None))?;
                let end = self.fail_with_item(
                    step,
                    row,
                    carry,
                    None,
                    None,
                    Cap::WallClock(step.limits.wall_clock),
                    progress,
                )?;
                Ok(ToolEnd::Stopped(end))
            }
            // Finished `succeeded`, result kind `engine`, by the row
            // command's own transaction (AD-10 as amended).
            Some(Ok(GateOutput::Engine(result))) => Ok(ToolEnd::Engine(result)),
            // Story 4.33a (DR-367): a raised Proposal's call was finished
            // `succeeded`, with this receipt, by the Proposal's own commit.
            Some(Ok(GateOutput::Untrusted(content))) if is_store_finished(name) => {
                Ok(ToolEnd::Result(content))
            }
            Some(Ok(GateOutput::Untrusted(content))) => match journaled(&content) {
                Ok(text) => {
                    self.exec(engine(), finish("succeeded", text))?;
                    Ok(ToolEnd::Result(content))
                }
                Err(why) => {
                    self.exec(engine(), finish("failed", None))?;
                    Ok(ToolEnd::Stopped(self.fail(step, row, None, why, progress)?))
                }
            },
            Some(Err(GateError::Tool(why))) => {
                // The tool's own words are untrusted too (AD-10).
                let content = UntrustedData::text(format!("tool:{name}"), why);
                match journaled(&content) {
                    Ok(text) => {
                        self.exec(engine(), finish("failed", text))?;
                        Ok(ToolEnd::Result(content))
                    }
                    Err(why) => {
                        self.exec(engine(), finish("failed", None))?;
                        Ok(ToolEnd::Stopped(self.fail(step, row, None, why, progress)?))
                    }
                }
            }
            Some(Err(GateError::Store(why))) => {
                // A call still in flight ends `failed`; one the row command
                // finished stays as it committed.
                let open = self
                    .read()?
                    .tool_calls(&row.id)?
                    .iter()
                    .any(|t| t.id == place.tool_call_id && t.status == "issued");
                if open {
                    self.exec(engine(), finish("failed", None))?;
                }
                let why = format!("tool \"{name}\" could not finish: {why}");
                let end = self.fail(step, row, None, why, progress)?;
                Ok(ToolEnd::Stopped(end))
            }
        }
    }

    /// Story 3.7 (AD-9; owner Q1, Q2, Q11, Q15): the command that reserves
    /// the call `call_id` of `request`: the request's counted prompt tokens,
    /// its `max_output_tokens`, the serving link's price (story 3.8,
    /// DR-179) and the run's rate, the week the run's clock is in (company
    /// time) and the seat's team; and the try's Account, model, turn and
    /// kind.
    #[allow(clippy::too_many_arguments)]
    fn reservation(
        &self,
        step: &StepPlan,
        row: &StepRow,
        call_id: &str,
        call_seq: i64,
        request: &ChatRequest,
        turn: &Turn<'_>,
        link: &ModelLink,
        try_kind: TryKind,
        window: Option<CallWindow>,
    ) -> Result<WriteCommand, StoreError> {
        let price = link.price.clone();
        let money = &self.plan.money;
        // Story 3.10 (S5): a turn's own part (the owner's note's record) is
        // journaled once, with the first try that carries it.
        let mut prompt = turn.own_parts.clone();
        if turn.purpose == CallPurpose::Turn && !prompt.is_empty() {
            let journaled = self.read()?.prompt_parts(&row.id)?;
            prompt.retain(|p| !journaled.iter().any(|j| j.label == p.label));
        }
        let now = self.plan.clock.now();
        let week = am_domain::week::budget_week(now, &money.timezone, money.week_start);
        // Story 4.2 (AD-9): the caps of this call's workflow, seat and
        // company, in the month the run's clock is in (company time).
        let mut caps = money.budgets.call_caps(
            &self.plan.workflow,
            &step.seat,
            am_domain::week::budget_month(now, &money.timezone),
        );
        // Story 12.38 (AD-9): decided for this try's own link.
        caps.on_this_mac =
            crate::source_inputs::runs_here(&link.price, &link.model, &link.provider);
        Ok(WriteCommand::ReserveCall {
            step_run_id: row.id.clone(),
            call_id: call_id.to_string(),
            call_seq,
            price,
            rate: money.rate.clone(),
            counted_input_tokens: crate::count::prompt_tokens(request),
            max_output_tokens: request.max_output_tokens,
            week: week.key(),
            team: step.seat_team.clone(),
            taint: turn.carry,
            purpose: turn.purpose,
            prompt,
            account: link.account.clone(),
            model: link.model.clone(),
            turn: turn.number,
            try_kind,
            window,
            caps,
        })
    }

    /// Story 3.8 (AD-8, AD-9, AD-19, AD-20; owner Q1 to Q5): one turn's
    /// tries through the step's links, from link `*at`. Before each try:
    /// the wall clock, the link's file check (nothing reserved on a
    /// refusal, and no switch), its Account's limiter (raced against the
    /// deadline and Stop; no money held while it waits) and breaker (a
    /// skipped link has no row), then the reservation at the link's price.
    /// A transient error retries on the link with jittered backoff (at most
    /// three tries; `Retry-After` honoured and pausing the Account); an
    /// error, a per-call timeout, a refusal or an open breaker switches to
    /// the next link, written as the left try's run-log line and one
    /// `model.fallback_used` entry. A cancel or the wall clock never
    /// retries or switches. When no link is left the step fails with one
    /// Failure item in the engine's words (DR-110, DR-131).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn try_chain(
        &self,
        step: &StepPlan,
        row: &StepRow,
        at: &mut usize,
        trail: &mut Vec<Trail>,
        turn: Turn<'_>,
        progress: &mut Progress,
    ) -> Result<Tried, StoreError> {
        let links = links_of(step)?;
        let limits = &self.plan.limits;
        let deadline = turn.deadline;
        let has_file = !turn.request.file_parts().is_empty();
        // Review R2 (Q5, DR-231 across turns): a request that holds a file
        // part never goes to a fallback, even one an earlier turn reached.
        if has_file {
            *at = 0;
        }
        let mut chain = Chain {
            links: &links,
            has_file,
            file_blocked: false,
            trail,
        };
        let (mut kind, mut tries) = turn.start.clone().unwrap_or((TryKind::First, 0));
        let mut made_here = 0u32;
        // Review R9: a failed try whose run-log line waits until the engine
        // knows whether its retry was sent.
        let mut pending: Option<Pending> = None;
        loop {
            let link = &links[*at];
            let local = link.price.local;
            if tokio::time::Instant::now() >= deadline {
                self.close_pending(&mut pending, "it was not tried again")?;
                return Ok(Tried::OutOfTime);
            }
            // Story 4.20: no window unless this link's check below sets it.
            let mut request = ChatRequest {
                model: link.model.clone(),
                context_window: am_domain::CheckedWindow::no_window_checked(),
                ..turn.request.clone()
            };
            // Q5 (DR-231): a link's file check runs before its reservation;
            // a refusal reserves nothing and never switches.
            if link.provider.check_file_parts(&request).is_err() {
                self.close_pending(&mut pending, "it was not tried again")?;
                chain.trail.push(Trail {
                    display: link.display.clone(),
                    happened: "cannot read a file part of the request (its type is not one the model reads); nothing was sent".into(),
                    class: Class::File,
                });
                let end = self.chain_failed(step, row, &turn, &chain, progress)?;
                return Ok(Tried::Ended(end));
            }
            // Story 4.50 (owner, 2026-12-23, DR-183): a prompt past the
            // length its model's price holds for is refused like a file
            // the link cannot read: nothing reserved, and no switch, so a
            // long prompt never moves to a dearer model unasked.
            if !local && let Some(happened) = crate::price_tier::refusal(&request) {
                self.close_pending(&mut pending, "it was not tried again")?;
                chain.trail.push(Trail {
                    display: link.display.clone(),
                    happened,
                    class: Class::LongPrompt,
                });
                let end = self.chain_failed(step, row, &turn, &chain, progress)?;
                return Ok(Tried::Ended(end));
            }
            // Review R13: the breaker first, so a skipped link takes no
            // token and no slot.
            let Some(pass) = limits.admits(&link.account, local) else {
                self.close_pending(&mut pending, "not tried again (too many recent failures)")?;
                let leaving = Leaving {
                    reason: LeftReason::Breaker,
                    verb: "was skipped (too many recent failures)".into(),
                    audit: "the Account was skipped: too many recent failures".into(),
                    class: Class::Breaker,
                };
                match self.leave(step, row, at, &turn, &mut chain, None, leaving, progress)? {
                    Next::Go => {
                        kind = TryKind::Fallback;
                        tries = 0;
                        continue;
                    }
                    Next::End(end) => return Ok(Tried::Ended(end)),
                }
            };
            // Story 3.10 (AD-27, AD-31; plan D4, D5, D14): the link's window,
            // read fresh before each try (raced against Stop and the wall
            // clock, as a load may take a while), and the request counted
            // against it with the room the answer needs. Nothing is cut: a
            // request past the window is not sent.
            let mut checked = None;
            if let Some(windows) = &self.plan.windows {
                let read = tokio::select! {
                    biased;
                    () = self.cancel.cancelled() => {
                        // Story 3.11 (D5): nothing is reserved yet.
                        self.close_pending(&mut pending, "the run was stopped before it was tried again")?;
                        let end = self.stop(None, progress)?;
                        return Ok(Tried::Ended(end));
                    }
                    () = tokio::time::sleep_until(deadline) => {
                        self.close_pending(&mut pending, "it was not tried again")?;
                        return Ok(Tried::OutOfTime);
                    }
                    read = windows.window(link.account.clone(), link.model.clone()) => read,
                };
                match read {
                    WindowRead::NotChecked => {}
                    // D14 (owner Q4): the window cannot be read and nothing
                    // is declared: the link is left with no row and no
                    // reservation, as an open breaker's.
                    WindowRead::Refused(words) => {
                        self.close_pending(&mut pending, "it was not tried again")?;
                        let words = one_line(&words);
                        let leaving = Leaving {
                            reason: LeftReason::Window,
                            verb: format!("was not called: {words}"),
                            audit: words,
                            class: Class::LocalDown,
                        };
                        match self
                            .leave(step, row, at, &turn, &mut chain, None, leaving, progress)?
                        {
                            Next::Go => {
                                kind = TryKind::Fallback;
                                tries = 0;
                                continue;
                            }
                            Next::End(end) => return Ok(Tried::Ended(end)),
                        }
                    }
                    WindowRead::Known(mut window) => {
                        // Story 3.13 (AD-31, owner 2026-12-04): a thinking
                        // local model on a step with no reply budget gets
                        // half the window; 3.10's halving and check follow.
                        crate::window::thinking_default(
                            &mut window,
                            step.max_output_tokens.is_none(),
                            &mut request,
                        );
                        // Review round 2 (owner, 2026-12-02): a capped
                        // window halves the reply budget, said with the
                        // warning (`window::halve_for_capped`).
                        crate::window::halve_for_capped(&mut window, &mut request);
                        // Review round 1, S1: with the render overhead and
                        // a 25% margin, for the window check only.
                        let (counted, needs) = crate::window::needs(&request);
                        if needs > u64::from(window.tokens) {
                            self.close_pending(&mut pending, "it was not tried again")?;
                            let end = self.overflow(
                                step,
                                row,
                                &Overflowed {
                                    at: *at,
                                    links: &links,
                                    has_file,
                                    counted,
                                    output: request.max_output_tokens,
                                    window: &window,
                                },
                                &turn,
                                progress,
                            )?;
                            return Ok(Tried::Ended(end));
                        }
                        // Story 4.20 (AD-31, DR-244): the window this
                        // request was checked against goes with it, made
                        // here alone; an adapter that sends one (Ollama's
                        // `num_ctx`) only copies it.
                        request.context_window =
                            am_domain::CheckedWindow::engine_checked(window.tokens);
                        checked = Some(CallWindow {
                            tokens: window.tokens,
                            source: window.source,
                            warning: window.warning,
                        });
                    }
                }
            }
            let slot = tokio::select! {
                biased;
                () = self.cancel.cancelled() => {
                    // Story 3.11 (D5): nothing is reserved yet.
                    self.close_pending(&mut pending, "the run was stopped before it was tried again")?;
                    let end = self.stop(None, progress)?;
                    return Ok(Tried::Ended(end));
                }
                () = tokio::time::sleep_until(deadline) => {
                    self.close_pending(&mut pending, "it was not tried again")?;
                    return Ok(Tried::OutOfTime);
                }
                slot = limits.acquire(&link.account, local) => slot,
            };
            let call_id = new_id();
            let made = self.read()?.calls_for_step(&row.id)?.len() as i64;
            // Story 3.9 (R2): the first try of a resumed turn is the re-send
            // a person asked for, reserved in their name.
            let by = match (&turn.start, &self.resumed_by) {
                (Some(_), Some(person)) if made_here == 0 => person.clone(),
                _ => engine(),
            };
            made_here += 1;
            let reserved = self.exec(
                by,
                self.reservation(
                    step,
                    row,
                    &call_id,
                    made + 1,
                    &request,
                    &turn,
                    link,
                    kind,
                    checked,
                )?,
            );
            // Story 4.2 (AD-9, DR-240, RULE-11): a cap refused this try's
            // reservation, with nothing written: the try is not made, no
            // other try follows, and the step waits with its Budget ask.
            if let Err(StoreError::OverCap(breach)) = reserved {
                drop(slot);
                pass.record(Answer::Cancelled);
                self.close_pending(&mut pending, "it was not tried again: a cap stopped it")?;
                let end = self.budget_pause(step, row, &breach, turn.carry, None, progress)?;
                return Ok(Tried::Ended(end));
            }
            // Review round 2: any other refusal closes the pending try's
            // run-log line before the error returns.
            if let Err(e) = reserved {
                drop(slot);
                self.close_pending(&mut pending, "it was not tried again")?;
                return Err(e);
            }
            // The retry is sent now: its run-log line says so (R9).
            if let Some(p) = pending.take() {
                self.exec(
                    engine(),
                    WriteCommand::LeftWords {
                        call_id: p.call_id,
                        words: format!("{}; {}.", p.failed, p.retry),
                    },
                )?;
            }
            // Story 3.11 (D5, owner Q2): a stop that landed after the
            // reservation and before the sent mark releases the call: the
            // journal proves it was never sent.
            if self.cancel.is_cancelled() {
                drop(slot);
                pass.record(Answer::Cancelled);
                let end = self.stop(
                    Some(am_store::StopCall {
                        call_id,
                        usage: None,
                        release: true,
                    }),
                    progress,
                )?;
                return Ok(Tried::Ended(end));
            }
            // Story 3.11 (D7, AD-8): the send is journaled before the
            // provider is called.
            self.exec(
                engine(),
                WriteCommand::MarkSent {
                    call_id: call_id.clone(),
                },
            )?;
            // After the mark the send is uncertain: a stop settles the call
            // at its reservation, never releases it (Q2).
            if self.cancel.is_cancelled() {
                drop(slot);
                pass.record(Answer::Cancelled);
                let end = self.stop(
                    Some(am_store::StopCall {
                        call_id,
                        usage: None,
                        release: false,
                    }),
                    progress,
                )?;
                return Ok(Tried::Ended(end));
            }
            // Story 3.13: the budget sent, for a cut-off's words.
            let budget = request.max_output_tokens;
            let ended = self.call_within(link, request, deadline).await;
            drop(slot);
            // Review R4: after a Stop nothing is classified, retried or
            // switched; a call that answered still ends as it answered.
            // Story 3.11: the stop commits here, the call settled at the
            // usage its provider reported, else at its reservation.
            let served = matches!(&ended, Call::Done(Ok(out)) if out.stop != StopReason::Refusal && out.stop != StopReason::Cancelled);
            if self.cancel.is_cancelled() && !served {
                pass.record(Answer::Cancelled);
                let usage = match &ended {
                    Call::Done(Ok(out)) => out.usage,
                    Call::TimedOut(usage) => *usage,
                    Call::WallClock(Ok(out)) => out.usage,
                    _ => None,
                };
                let end = self.stop(
                    Some(am_store::StopCall {
                        call_id,
                        usage,
                        release: false,
                    }),
                    progress,
                )?;
                return Ok(Tried::Ended(end));
            }
            let (usage, leaving) = match ended {
                Call::WallClock(answer) => {
                    pass.record(Answer::Cancelled);
                    let limit = self.own_limit(step, row);
                    self.exec(
                        engine(),
                        WriteCommand::CallCut {
                            call_id: call_id.clone(),
                            line: Some(format!("{} was cut off at {limit}.", link.display)),
                            words: limit,
                        },
                    )?;
                    return Ok(Tried::Answer {
                        call_id,
                        turn: answer,
                        timed_out: true,
                        budget,
                    });
                }
                Call::TimedOut(usage) => {
                    pass.record(Answer::TimedOut);
                    let words = format!(
                        "timed out at this Account's call limit of {}",
                        call_limit_words(self.call_limit(link))
                    );
                    self.exec(
                        engine(),
                        WriteCommand::CallCut {
                            call_id: call_id.clone(),
                            words: words.clone(),
                            line: None,
                        },
                    )?;
                    (
                        usage,
                        Leaving {
                            reason: LeftReason::Timeout,
                            verb: words.clone(),
                            audit: words,
                            class: Class::Timeout,
                        },
                    )
                }
                // Story 3.16 (C4): a reviewer's refusal is a reply its
                // verdict grammar reads as unclear, never a switch.
                Call::Done(Ok(out))
                    if out.stop == StopReason::Refusal && !crate::review::is_review(row) =>
                {
                    pass.record(Answer::Answered);
                    (
                        out.usage,
                        Leaving {
                            reason: LeftReason::Refusal,
                            verb: "refused".into(),
                            audit: "the model refused".into(),
                            class: Class::Refusal,
                        },
                    )
                }
                Call::Done(Ok(out)) => {
                    pass.record(if out.stop == StopReason::Cancelled {
                        Answer::Cancelled
                    } else {
                        Answer::Answered
                    });
                    return Ok(Tried::Answer {
                        call_id,
                        turn: Ok(out),
                        timed_out: false,
                        budget,
                    });
                }
                Call::Done(Err(e)) => {
                    let failed = Failed::of(&e);
                    if e.class() == am_domain::ErrorClass::Transient {
                        pass.record(Answer::Transient);
                        tries += 1;
                        let after = retry_after(&e);
                        if let Some(after) = after {
                            limits.pause(&link.account, local, after);
                        }
                        let wait = limits.backoff(tries).max(after.unwrap_or_default());
                        // Review R5: a retry that cannot be sent before the
                        // wall clock is not waited for: the link is left now.
                        let in_time = tokio::time::Instant::now() + wait < deadline;
                        if tries < MAX_TRIES && in_time {
                            self.exec(
                                engine(),
                                WriteCommand::SettleCall {
                                    call_id: call_id.clone(),
                                    usage: None,
                                    left: Some(Left {
                                        reason: LeftReason::Transient,
                                        words: String::new(),
                                    }),
                                    reply: None,
                                },
                            )?;
                            pending = Some(Pending {
                                call_id,
                                failed: format!("{} {}", link.display, failed.verb),
                                retry: format!(
                                    "retried in {} (try {} of {MAX_TRIES})",
                                    seconds(wait),
                                    tries + 1
                                ),
                            });
                            // A Stop starts nothing more (AD-20); story
                            // 3.11: it is committed here.
                            tokio::select! {
                                biased;
                                () = self.cancel.cancelled() => {
                                    self.close_pending(&mut pending, "the run was stopped before it was tried again")?;
                                    let end = self.stop(None, progress)?;
                                    return Ok(Tried::Ended(end));
                                }
                                () = tokio::time::sleep(wait) => {}
                            }
                            kind = TryKind::Retry;
                            continue;
                        }
                        let mut verb = if tries < MAX_TRIES {
                            format!("{}, and no time was left to retry it", failed.verb)
                        } else {
                            format!("{} {MAX_TRIES} times", failed.verb)
                        };
                        // Owner, 2026-12-07: said where the link is left.
                        if let Some(words) = e.memory_words(&link.account) {
                            verb.push_str(&format!(" ({words})"));
                        }
                        (
                            None,
                            Leaving {
                                reason: LeftReason::Transient,
                                verb,
                                audit: failed.audit,
                                class: failed.class,
                            },
                        )
                    } else {
                        pass.record(match e {
                            ProviderError::Egress(_) | ProviderError::Unsupported { .. } => {
                                Answer::Cancelled
                            }
                            _ => Answer::Answered,
                        });
                        // Owner, 2026-12-08 (DR-131 narrowed): a
                        // `local-ollama` stream error also says what Ollama
                        // said, for a person only; the audit keeps the
                        // fixed words. Story 12.49: not for a model's name
                        // shaped as a key, which Ollama may say in part.
                        let mut verb = failed.verb;
                        if let Some(said) = e
                            .ollama_words(&link.account)
                            .filter(|_| !key_shaped_model(&link.model))
                        {
                            verb = format!(
                                "failed (its stream reported an error; Ollama said: \"{said}\")"
                            );
                        }
                        (
                            None,
                            Leaving {
                                reason: LeftReason::Error,
                                verb,
                                audit: failed.audit,
                                class: failed.class,
                            },
                        )
                    }
                }
            };
            match self.leave(
                step,
                row,
                at,
                &turn,
                &mut chain,
                Some((call_id, usage)),
                leaving,
                progress,
            )? {
                Next::Go => {
                    kind = TryKind::Fallback;
                    tries = 0;
                }
                Next::End(end) => return Ok(Tried::Ended(end)),
            }
        }
    }

    /// Review R9: the run-log line of a failed try whose retry was not sent
    /// (`tail` says why), written once; nothing when none waits.
    fn close_pending(&self, pending: &mut Option<Pending>, tail: &str) -> Result<(), StoreError> {
        if let Some(p) = pending.take() {
            self.exec(
                engine(),
                WriteCommand::LeftWords {
                    call_id: p.call_id,
                    words: format!("{}; {tail}.", p.failed),
                },
            )?;
        }
        Ok(())
    }

    /// Story 3.8: the try on link `*at` was left (or the link skipped, with
    /// no row): the switch to the next link when there is one and the
    /// request holds no file part (Q5), its run-log line on the left try
    /// and its `model.fallback_used` entry; otherwise the left try settles
    /// with its line and the step fails with its Failure item.
    #[allow(clippy::too_many_arguments)]
    fn leave(
        &self,
        step: &StepPlan,
        row: &StepRow,
        at: &mut usize,
        turn: &Turn<'_>,
        chain: &mut Chain<'_>,
        call: Option<(String, Option<am_domain::Usage>)>,
        leaving: Leaving,
        progress: &mut Progress,
    ) -> Result<Next, StoreError> {
        let from = &chain.links[*at];
        // Story 12.49: a server may say the model's name back, and the words
        // are kept; one shaped as a key is not.
        let mut leaving = leaving;
        if key_shaped_model(&from.model) {
            let name = BTreeSet::from([from.model.clone()]);
            leaving.verb = without_names(&leaving.verb, &name);
            leaving.audit = without_names(&leaving.audit, &name);
        }
        chain.trail.push(Trail {
            display: from.display.clone(),
            happened: leaving.verb.clone(),
            class: leaving.class,
        });
        let next = chain.links.get(*at + 1).filter(|_| !chain.has_file);
        let words = match next {
            Some(to) => format!(
                "{} {}; used fallback {}.",
                from.display, leaving.verb, to.display
            ),
            None if chain.has_file && *at + 1 < chain.links.len() => format!(
                "{} {}; no fallback is used for a request that holds a file.",
                from.display, leaving.verb
            ),
            None => format!("{} {}; no fallback was left.", from.display, leaving.verb),
        };
        if let Some((call_id, usage)) = call {
            self.exec(
                engine(),
                WriteCommand::SettleCall {
                    call_id,
                    usage,
                    left: Some(Left {
                        reason: leaving.reason.clone(),
                        words,
                    }),
                    reply: None,
                },
            )?;
        }
        let Some(to) = next else {
            chain.file_blocked = chain.has_file && *at + 1 < chain.links.len();
            let end = self.chain_failed(step, row, turn, chain, progress)?;
            return Ok(Next::End(end));
        };
        let reason = match leaving.reason {
            LeftReason::Transient | LeftReason::Error => "error",
            LeftReason::Timeout => "timeout",
            LeftReason::Refusal => "refusal",
            LeftReason::Breaker => "breaker",
            LeftReason::Window => "window",
        };
        self.exec(
            engine(),
            WriteCommand::Audit {
                action: FALLBACK_USED.into(),
                target: step.seat.clone(),
                outcome: "switched".into(),
                hash: None,
                args: BTreeMap::from([
                    ("from_account".into(), from.account.clone()),
                    ("from_model".into(), from.model.clone()),
                    ("to_account".into(), to.account.clone()),
                    ("to_model".into(), to.model.clone()),
                    ("reason".into(), reason.into()),
                    ("words".into(), one_line(&leaving.audit)),
                ]),
            },
        )?;
        *at += 1;
        Ok(Next::Go)
    }

    /// Story 3.8 (DR-110): the chain ended with no link left: the step
    /// fails with one Failure item saying what happened, which fallback was
    /// tried, what the step spent and the next action.
    fn chain_failed(
        &self,
        step: &StepPlan,
        row: &StepRow,
        turn: &Turn<'_>,
        chain: &Chain<'_>,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let spent = self.spent(&row.id)?;
        let cap = provider_cap(chain, spent);
        self.fail_with_item(step, row, turn.carry, None, None, cap, progress)
    }

    /// What the step attempt `step_run_id` spent: each entry's settled
    /// amount, or its reservation while open, in micro-USD and in the
    /// company currency.
    fn spent(&self, step_run_id: &str) -> Result<Spent, StoreError> {
        let reader = self.read()?;
        let calls: BTreeSet<String> = reader
            .calls_for_step(step_run_id)?
            .into_iter()
            .map(|c| c.id)
            .collect();
        let mut spent = Spent {
            usd: 0,
            company: None,
            currency: self.plan.money.rate.currency.clone(),
        };
        for entry in reader
            .ledger_for_run(self.run_id)?
            .into_iter()
            .filter(|l| calls.contains(&l.model_call_id))
        {
            spent.usd += entry.settled_micro_usd.unwrap_or(entry.reserved_micro_usd);
            if let Some(c) = entry.settled_micro_company.or(entry.reserved_micro_company) {
                *spent.company.get_or_insert(0) += c;
            }
        }
        Ok(spent)
    }

    /// A turn that ended without asking for tools: its step's hand-off.
    fn end_turn(
        &self,
        step: &StepPlan,
        row: &StepRow,
        call_id: String,
        out: ChatOutcome,
        carry: Taint,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let HandOff::LoopBack { to, field, max } = &step.hand_off else {
            return self.succeed(step, row, call_id, out, carry, progress);
        };
        // Story 4.24 (AD-36 amended 2026-12-07): the reasons are read
        // through the reader; a step with no output schema keeps its final
        // message as written (with one, the schema check already stored the
        // reader's text).
        let reasons = match reasons_in(&out.text, field) {
            Ok(reasons) => reasons,
            Err(why) => return self.fail(step, row, Some((call_id, out.usage)), why, progress),
        };
        if reasons.is_empty() {
            return self.succeed(step, row, call_id, out, carry, progress);
        }
        // The count is the journal's: this step's attempts that looped back.
        let looped = self
            .steps()?
            .iter()
            .filter(|s| s.step_key == step.key && s.status == StepStatus::LoopedBack.as_str())
            .count() as u32;
        if looped >= *max {
            return self.fail_with_item(
                step,
                row,
                carry,
                Some(CallSettlement {
                    call_id,
                    usage: out.usage,
                }),
                Some(out.text),
                Cap::LoopBack {
                    to: to.clone(),
                    max: *max,
                },
                progress,
            );
        }
        // The settlement, the attempt's end and the new attempts commit
        // together (AD-8).
        self.exec(
            engine(),
            WriteCommand::SettleAndLoopBack {
                call_id,
                usage: out.usage,
                step_run_id: row.id.clone(),
                output: out.text,
                to: to.clone(),
            },
        )?;
        progress.open_step = None;
        Ok(StepEnd::Moved)
    }

    fn succeed(
        &self,
        step: &StepPlan,
        row: &StepRow,
        call_id: String,
        out: ChatOutcome,
        carry: Taint,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        if let Some(document) = &step.document {
            return self.version(step, row, document, call_id, out, carry, progress);
        }
        // The settlement and the step's finish commit together (AD-8).
        self.exec(
            engine(),
            WriteCommand::SettleAndFinishStep {
                call_id,
                usage: out.usage,
                step_run_id: row.id.clone(),
                status: "succeeded".into(),
                output: Some(out.text),
            },
        )?;
        progress.open_step = None;
        Ok(StepEnd::Moved)
    }

    /// Story 3.21 (AD-28, AD-29, AD-43): a document step's success. Its
    /// final message must be a document ([`markdown_refusal`]): otherwise
    /// the step fails with a Failure item and no version. Story 3.20 (D4):
    /// an attempt that saved a draft with `write_document` skips that check,
    /// since the writer versions its last saved draft instead; the engine
    /// asks only the data-free `has_document_write` and never reads it. Then the call's
    /// settlement, the step's finish with the Markdown as its output, the
    /// version (numbered by the writer) and one Draft item on the attempt
    /// commit together. The Draft's words are the engine's: the document id,
    /// the version, the step and the run; never the Markdown. Its number is
    /// the one the writer commits: the engine sends the number it read as
    /// next, the writer refuses any other ([`StoreError::StaleVersion`]),
    /// and the engine reads it again once (review round 2).
    #[allow(clippy::too_many_arguments)]
    fn version(
        &self,
        step: &StepPlan,
        row: &StepRow,
        document: &str,
        call_id: String,
        out: ChatOutcome,
        carry: Taint,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let wrote = self.read()?.has_document_write(&row.id)?;
        if !wrote && let Some(words) = markdown_refusal(&out.text) {
            return self.fail_with_item(
                step,
                row,
                carry,
                Some(CallSettlement {
                    call_id,
                    usage: out.usage,
                }),
                None,
                Cap::Document {
                    id: document.to_string(),
                    words,
                },
                progress,
            );
        }
        // Review round 2: the Draft names the number the writer gives the
        // version. The engine reads the next one and sends it as the number
        // it expects; a finish of another run that took it first is refused
        // (`StaleVersion`, nothing written), and the number is read again
        // once. A second refusal fails the step with a Failure item.
        let mut stale = None;
        for _ in 0..2 {
            // Story 3.16b: every version counts, held ones too.
            let next = self.read()?.next_document_version(document)?;
            let (title, body) = am_store::draft_words(document, next, &step.key, self.run_id);
            let item = NewInboxItem {
                id: new_id(),
                kind: InboxKind::Draft,
                payload: Some(row.id.clone()),
                taint: carry,
                title,
                body,
                max_returns: None,
            };
            let sent = self.exec(
                engine(),
                WriteCommand::SettleAndFinishDocumentStep {
                    call_id: call_id.clone(),
                    usage: out.usage,
                    step_run_id: row.id.clone(),
                    output: out.text.clone(),
                    version_id: new_id(),
                    document_id: document.to_string(),
                    expected_version: next,
                    item,
                },
            );
            match sent {
                Ok(()) => {
                    progress.open_step = None;
                    return Ok(StepEnd::Moved);
                }
                Err(StoreError::StaleVersion { expected, next, .. }) => {
                    stale = Some((expected, next));
                }
                Err(e) => return Err(e),
            }
        }
        let (expected, next) = stale.unwrap_or_default();
        self.fail_with_item(
            step,
            row,
            carry,
            Some(CallSettlement {
                call_id,
                usage: out.usage,
            }),
            None,
            Cap::VersionTaken {
                id: document.to_string(),
                expected,
                next,
            },
            progress,
        )
    }

    /// The step fails for `why` with no Inbox item (story 3.1's failures):
    /// the open call, if any, settles with the step's finish, then the run
    /// finishes `failed`. A failed turn's text is not stored.
    /// Story 3.9: a resumed attempt fails before its turns go on: its
    /// `table_write` still issued is closed `failed` (R3), then the step
    /// fails with one Failure item in `why`'s words.
    pub(crate) fn resume_failed(
        &self,
        step: &StepPlan,
        row: &StepRow,
        why: String,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let issued: Vec<String> = self
            .read()?
            .tool_calls(&row.id)?
            .into_iter()
            .filter(|t| t.status == "issued")
            .map(|t| t.id)
            .collect();
        for tool_call_id in issued {
            self.exec(
                engine(),
                WriteCommand::FinishToolCall {
                    tool_call_id,
                    status: "failed".into(),
                    result: None,
                },
            )?;
        }
        self.fail_with_item(step, row, row.taint, None, None, Cap::Resume(why), progress)
    }

    /// Story 3.11 (plan D3, D4, D5; AD-8, AD-9, AD-20): the run was
    /// stopped; at this safe point one `StopRun` commits, as the plan's
    /// person, the call in flight (`call`: settled at its reported usage or
    /// its reservation, or released when the journal proves it unsent),
    /// every other open call lost, the running step and the run
    /// `cancelled`. No Failure item, and nothing more starts.
    pub(crate) fn stop(
        &self,
        call: Option<am_store::StopCall>,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        // Owner answer 2026-12-02: only `agentic stop`'s request (or a
        // caller's own token, which no signal names) is final; an interrupt
        // writes nothing and leaves the run interrupted, as a kill does.
        if crate::stop::asked_by() == crate::stop::StopBy::Interrupt {
            progress.open_step = None;
            return Ok(StepEnd::Interrupted);
        }
        // Story 3.14 (D5, D14): a branch writes nothing at its safe point;
        // its coordinator commits every branch's call in one write.
        if self.branch {
            progress.open_step = None;
            return Ok(StepEnd::Stopped(call));
        }
        progress.reason = None;
        progress.finishing = Some("cancelled");
        progress.stopping = true;
        self.exec(
            self.plan.stopped_by.clone(),
            WriteCommand::StopRun {
                run_id: self.run_id.to_string(),
                calls: call.into_iter().collect(),
                by: crate::stop::asked_by(),
                nonce: crate::stop::asked_nonce(),
            },
        )?;
        progress.open_step = None;
        Ok(StepEnd::Cancelled)
    }

    pub(crate) fn fail(
        &self,
        step: &StepPlan,
        row: &StepRow,
        call: Option<(String, Option<am_domain::Usage>)>,
        why: String,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        progress.reason = Some(format!("step `{}` failed: {why}", step.key));
        // Story 3.16 (owner Q1 (a)): a review's failure fails its gate.
        if crate::review::is_review(row) {
            let settle = call.map(|(call_id, usage)| CallSettlement { call_id, usage });
            let failed = crate::review::model_failed();
            return self.review_failed(row, settle, &why, failed, progress);
        }
        let finish = match call {
            Some((call_id, usage)) => WriteCommand::SettleAndFinishStep {
                call_id,
                usage,
                step_run_id: row.id.clone(),
                status: "failed".into(),
                output: None,
            },
            None => WriteCommand::FinishStep {
                step_run_id: row.id.clone(),
                status: "failed".into(),
                output: None,
            },
        };
        self.exec(engine(), finish)?;
        progress.open_step = None;
        // Story 3.14 (D6, D10): a branch's failure ends the branch only; its
        // join decides the run.
        if self.branch {
            return Ok(StepEnd::Failed);
        }
        progress.finishing = Some("failed");
        self.finish_run("failed")?;
        Ok(StepEnd::Failed)
    }

    /// The step fails at a maximum (a cap, or the loop-back maximum): the
    /// call settles (if given), the step fails, its Failure item is
    /// created and the run finishes `failed`, in one transaction. The
    /// item's words are the engine's, never model text.
    #[allow(clippy::too_many_arguments)]
    fn fail_with_item(
        &self,
        step: &StepPlan,
        row: &StepRow,
        carry: Taint,
        settle: Option<CallSettlement>,
        output: Option<String>,
        cap: Cap,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        progress.reason = Some(format!("step `{}` failed: {}", step.key, cap.reason()));
        // Story 3.16 (owner Q1 (a)): a review at a cap fails its gate; at
        // its wall clock, it timed out.
        if crate::review::is_review(row) {
            let outcome = match cap {
                Cap::WallClock(_) => am_store::ReviewOutcome::TimedOut,
                _ => crate::review::model_failed(),
            };
            return self.review_failed(row, settle, &cap.reason(), outcome, progress);
        }
        // Story 3.14 (D6): a branch at a maximum fails as a branch, with no
        // item of its own; its join raises the one Failure item.
        if self.branch {
            let finish = match settle {
                Some(c) => WriteCommand::SettleAndFinishStep {
                    call_id: c.call_id,
                    usage: c.usage,
                    step_run_id: row.id.clone(),
                    status: "failed".into(),
                    output,
                },
                None => WriteCommand::FinishStep {
                    step_run_id: row.id.clone(),
                    status: "failed".into(),
                    output,
                },
            };
            self.exec(engine(), finish)?;
            progress.open_step = None;
            return Ok(StepEnd::Failed);
        }
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Failure,
            payload: Some(row.id.clone()),
            taint: carry,
            title: cap.title(&step.key),
            body: cap.body(&step.key, &row.id),
            max_returns: None,
        };
        let item_id = item.id.clone();
        progress.finishing = Some("failed");
        self.exec(
            engine(),
            WriteCommand::FailWithItem {
                step_run_id: row.id.clone(),
                settle,
                output,
                item,
            },
        )?;
        progress.open_step = None;
        progress.item = Some(item_id);
        Ok(StepEnd::Failed)
    }

    /// Story 3.10 (AD-27, AD-28, AD-31; plan decision 1, D10, D15): the request of
    /// `turn` does not fit the window of its link: nothing is sent, nothing
    /// reserved and nothing cut. The attempt's first overflow waits
    /// (`waiting_human`) with one Question in the engine's words (both
    /// sizes, the window's source, the offered choices: Split input, and
    /// Use fallback when 3.8 would allow a switch) and its overflow record,
    /// in one transaction; a second one (an attempt asks one Question)
    /// fails the step with one Failure item naming both sizes.
    fn overflow(
        &self,
        step: &StepPlan,
        row: &StepRow,
        over: &Overflowed<'_>,
        turn: &Turn<'_>,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        // Story 3.11 review R11: a stop that landed before the Question is
        // raised stops here; no item is created after a stop.
        if self.cancel.is_cancelled() {
            return self.stop(None, progress);
        }
        // Story 3.14: a branch never waits for a person (its join would wait
        // on it); one whose request does not fit its window fails. Story
        // 3.16 (owner Q1 (a)): so does a review, failing its gate.
        if self.branch || crate::review::is_review(row) {
            let link = &over.links[over.at];
            let why = format!(
                "its request of {} tokens with room for {} more does not fit the {}-token window of {}",
                over.counted, over.output, over.window.tokens, link.display
            );
            if !self.branch {
                let overflow = am_store::ReviewOutcome::Failed {
                    code: "overflow".into(),
                };
                return self.review_failed(row, None, &why, overflow, progress);
            }
            let why = format!("{why}, and a branch does not stop to ask");
            return self.fail(step, row, None, why, progress);
        }
        let link = &over.links[over.at];
        let output = over.output;
        let sizes = Sizes {
            display: link.display.clone(),
            prompt: over.counted,
            output,
            window: over.window.tokens,
            source: over.window.source,
        };
        if let Some(asked) = self.read()?.overflow_of(&row.id)? {
            return self.fail_with_item(
                step,
                row,
                turn.carry,
                None,
                None,
                Cap::Window {
                    sizes,
                    asked: asked.item_id,
                },
                progress,
            );
        }
        // 3.8's rule: a switch needs a next link and a request with no file.
        let next = over.links.get(over.at + 1).filter(|_| !over.has_file);
        let mut choices = vec![QuestionChoice::SplitInput];
        let mut body = sizes.words();
        // Review round 1, C2: a capped or default read's warning (the
        // engine's words) is said here too, since no call row keeps it.
        if let Some(warning) = &over.window.warning {
            body.push_str(&format!(" About this window: {warning}."));
        }
        body.push_str(
            " Split input: the step and the run end, so you can split its input (for example across steps) and run it again.",
        );
        if let Some(next) = next {
            choices.push(QuestionChoice::UseFallback);
            let price = &next.price;
            let where_ = if price.local {
                "on this Mac"
            } else if price.input_micro_usd_per_mtok == 0 && price.output_micro_usd_per_mtok == 0 {
                "a free Account"
            } else {
                "a paid Account"
            };
            body.push_str(&format!(
                " Use fallback: the step goes on with {}, {where_}.",
                next.display
            ));
        }
        if turn.carry.is_tainted() {
            body.push_str(" This step has read untrusted content.");
        }
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Question,
            payload: None,
            taint: turn.carry,
            title: format!("Step {} does not fit {}", step.key, link.display),
            body,
            max_returns: None,
        };
        let item_id = item.id.clone();
        self.exec(
            engine(),
            WriteCommand::PauseForOverflow {
                step_run_id: row.id.clone(),
                overflow: NewOverflow {
                    id: new_id(),
                    turn: turn.number,
                    link_index: over.at as i64,
                    account: link.account.clone(),
                    model: link.model.clone(),
                    prompt_tokens: over.counted,
                    output_tokens: output,
                    window: over.window.tokens,
                    window_source: over.window.source,
                    warning: over.window.warning.clone(),
                },
                choices,
                item,
            },
        )?;
        progress.open_step = None;
        progress.item = Some(item_id);
        Ok(StepEnd::Waiting)
    }

    /// Story 4.2 (AD-8, AD-9, AD-28; RULE-11): a cap refused the step's
    /// next reservation, so nothing was called: after a stop, the stop
    /// (no item); else the attempt waits (`waiting_human`) with one Budget
    /// ask naming the scope, its cap, the spend already settled or reserved
    /// and the reservation, and the affected schedules pause (budget). A
    /// branch and a review step wait the same way. `start`: a gate held at
    /// the step cap before it started, with the inputs it begins with
    /// (story 4.31, owner answer to PR 161, question 5).
    #[allow(clippy::too_many_arguments)]
    fn budget_pause(
        &self,
        step: &StepPlan,
        row: &StepRow,
        breach: &am_store::CapBreach,
        carry: Taint,
        start: Option<am_store::GateStart>,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let at_start = start.is_some();
        if self.cancel.is_cancelled() {
            return self.stop(None, progress);
        }
        let cur = &breach.currency;
        let units = am_domain::money::units;
        let count = breach.unit == am_store::CapUnit::Count;
        let mut body = match &breach.kind {
            // Story 4.31 (DR-324): a run's call or step cap is a count.
            _ if count => {
                let (cap, done, key) = if breach.scope == am_store::CapScope::Step {
                    (
                        "step attempts per run",
                        "step attempts begun before this one",
                        "max_steps_per_run",
                    )
                } else {
                    (
                        "model calls per run",
                        "model calls made",
                        "max_calls_per_run",
                    )
                };
                format!(
                    "Step `{}` stopped before its next model call: the {} is {} {cap}, and this run has {} {done}. A count cap cannot be raised once: raise `caps.{key}` in the workflow's file (it applies to runs started after the change), or leave this run stopped.",
                    step.key,
                    breach.cap_words(),
                    breach.cap_micro,
                    breach.spend_micro
                )
            }
            am_store::BreachKind::Over => format!(
                "Step `{}` stopped before its next model call: the {} is {cur} {}, {cur} {} is already settled or reserved there, and this call would reserve {cur} {} more.",
                step.key,
                breach.cap_words(),
                units(breach.cap_micro),
                units(breach.spend_micro),
                units(breach.reservation_micro)
            ),
            am_store::BreachKind::Unchecked(why) => format!(
                "Step `{}` stopped before its next model call: the {} of {cur} {} cannot be checked ({why}), and this call would reserve {cur} {}.",
                step.key,
                breach.cap_words(),
                units(breach.cap_micro),
                units(breach.reservation_micro)
            ),
        };
        // Owner answer (3), 2026-12-12: usage above a reservation settles as
        // reported, so spend may already be past the cap; say by how much.
        if !count
            && breach.kind == am_store::BreachKind::Over
            && breach.spend_micro > breach.cap_micro
        {
            body.push_str(&format!(
                " Spend is already {cur} {} over the cap.",
                units(breach.spend_micro.saturating_sub(breach.cap_micro))
            ));
        }
        body.push_str(" Nothing was called.");
        // Owner answer (8), 2026-12-12 (a money cap only).
        if !count {
            body.push_str(" A cap of 0 refuses paid calls and allows free ones.");
            if breach.kind == am_store::BreachKind::Over {
                body.push_str(crate::service_spend::ONLY_FREE_HERE);
            }
        }
        use am_store::CapScope as Scope;
        body.push_str(&match breach.scope {
            Scope::CompanyWeek => {
                " Every active schedule is paused (budget) until you decide.".to_string()
            }
            Scope::SeatRun | Scope::SeatWeek | Scope::SeatMonth => {
                format!(" {} until you decide.", crate::service_spend::SEAT_PAUSED)
            }
            _ => " The active schedules of the workflows this cap covers are paused (budget) until you decide.".to_string(),
        });
        if carry.is_tainted() {
            body.push_str(if at_start {
                " This step's input is untrusted."
            } else {
                " This step has read untrusted content."
            });
        }
        if at_start {
            body = body.replacen(
                "stopped before its next model call:",
                "stopped before it started:",
                1,
            );
        }
        // Story 4.3, owner decision (a): an attempt that waited at its
        // budget once and had its ask answered stops at its second breach:
        // nothing is called, it fails with one Failure item, and no second
        // Budget ask is raised.
        let asked_before = self
            .read()?
            .budget_breaches(self.run_id)?
            .into_iter()
            .any(|b| b.step_run_id == row.id);
        if asked_before {
            let again = body.replacen(
                "stopped before its next model call:",
                "stopped again before its next model call:",
                1,
            );
            let again = again.replacen(
                " Nothing was called.",
                " Its one Raise once was used, so it is not asked again: the attempt failed. Nothing was called.",
                1,
            );
            let again = again.replace(" until you decide.", "; resume them when you are ready.");
            // Review (4.31): the attempt failed, so there is no run left
            // stopped to leave.
            let again = again.replace(", or leave this run stopped.", ".");
            let item = NewInboxItem {
                id: new_id(),
                kind: InboxKind::Failure,
                payload: None,
                taint: carry,
                title: format!("Step {} stopped again at its budget", step.key),
                body: again,
                max_returns: None,
            };
            progress.reason = Some(format!(
                "step `{}` failed: the {} stopped it again after its one Raise once",
                step.key,
                breach.cap_words()
            ));
            self.exec(
                engine(),
                WriteCommand::StopAtBudgetAgain {
                    step_run_id: row.id.clone(),
                    breach: breach.clone(),
                    item,
                },
            )?;
            progress.open_step = None;
            if self.branch {
                return Ok(StepEnd::Failed);
            }
            progress.finishing = Some("failed");
            self.finish_run("failed")?;
            return Ok(StepEnd::Failed);
        }
        // Story 5.9: a seat whose `on_breach` is `stop` ends the step at its
        // own cap, with a Failure item and no Budget ask.
        let own_cap = matches!(
            breach.scope,
            am_store::CapScope::SeatRun
                | am_store::CapScope::SeatWeek
                | am_store::CapScope::SeatMonth
        );
        let caps = self.plan.money.budgets.seats.get(&step.seat);
        if own_cap && caps.is_some_and(|c| c.stop_on_breach) {
            let ended = body
                .replacen(
                    " Nothing was called.",
                    " This seat is set to stop at its budget, so the step failed and nobody was asked. Nothing was called.",
                    1,
                )
                .replace(" until you decide.", "; resume them when you are ready.");
            progress.reason = Some(format!(
                "step `{}` failed: the {} stopped it",
                step.key,
                breach.cap_words()
            ));
            self.exec(
                engine(),
                WriteCommand::StopAtBudget {
                    step_run_id: row.id.clone(),
                    breach: breach.clone(),
                    item: NewInboxItem {
                        id: new_id(),
                        kind: InboxKind::Failure,
                        payload: None,
                        taint: carry,
                        title: format!("Step {} stopped at its budget", step.key),
                        body: ended,
                        max_returns: None,
                    },
                },
            )?;
            progress.open_step = None;
            if !self.branch {
                progress.finishing = Some("failed");
                self.finish_run("failed")?;
            }
            return Ok(StepEnd::Failed);
        }
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::BudgetAsk,
            payload: None,
            taint: carry,
            title: format!("Step {} stopped at its budget", step.key),
            body,
            max_returns: None,
        };
        self.exec(
            engine(),
            WriteCommand::PauseForBudget {
                step_run_id: row.id.clone(),
                breach: breach.clone(),
                item,
                start,
            },
        )?;
        // The ask it waits on: its own, or the run's open one it joined.
        let item_id = self
            .read()?
            .budget_breaches(self.run_id)?
            .into_iter()
            .find(|b| b.step_run_id == row.id)
            .map(|b| b.item_id);
        progress.open_step = None;
        progress.item = item_id;
        Ok(StepEnd::Waiting)
    }

    /// A gate step (AD-36): no model call. It moves from `queued` to
    /// `waiting_human` with its inputs and one Review item whose payload is
    /// the previous step's attempt, in one transaction. No model output
    /// decides it; only a Human resolve (story 3.4) moves it on.
    fn pause_at_gate(
        &self,
        step: &StepPlan,
        row: &StepRow,
        inputs: Inputs,
        max_returns: u32,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        // Story 3.11 review R11: no Review item is created after a stop.
        if self.cancel.is_cancelled() {
            return self.stop(None, progress);
        }
        let (payload, payload_taint, body) = match &inputs.previous {
            Some(prev) => (
                Some(prev.id.clone()),
                prev.taint,
                format!(
                    "Step `{}` waits for your review of the output of step `{}` (attempt {}, step run {}). The run goes on only when you resolve this item.",
                    step.key, prev.step_key, prev.attempt, prev.id
                ),
            ),
            None => (
                None,
                Taint::Clean,
                format!(
                    "Step `{}` waits for your review. The run goes on only when you resolve this item.",
                    step.key
                ),
            ),
        };
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Review,
            payload,
            taint: payload_taint.raise(inputs.taint),
            title: format!("Review before step {} goes on", step.key),
            body,
            // Journaled at the pause, so a decision is applied from the
            // journal alone (story 3.4, Decision 3).
            max_returns: Some(max_returns),
        };
        // Owner answer to PR 161, question 5 (2026-12-13): every attempt
        // counts toward the run's step cap, a gate's too, though it calls
        // no model: past the cap it waits on a Budget ask, not its Review.
        let money = &self.plan.money;
        let caps = money.budgets.call_caps(
            &self.plan.workflow,
            &step.seat,
            am_domain::week::budget_month(self.plan.clock.now(), &money.timezone),
        );
        // Bound first: the reader's lock is released before the pause
        // reads again.
        let breach = match caps.max_steps {
            Some(cap) => {
                self.read()?
                    .step_breach_before_start(&row.id, cap, &money.rate.currency)?
            }
            None => None,
        };
        if let Some(breach) = breach {
            // A gate past the step cap is held before it starts.
            let carry = payload_taint.raise(inputs.taint);
            return self.budget_pause(
                step,
                row,
                &breach,
                carry,
                Some(am_store::GateStart {
                    inputs: inputs.rows,
                    taint: inputs.taint,
                }),
                progress,
            );
        }
        let item_id = item.id.clone();
        self.exec(
            engine(),
            WriteCommand::PauseStep {
                step_run_id: row.id.clone(),
                inputs: inputs.rows,
                taint: inputs.taint,
                item,
            },
        )?;
        progress.item = Some(item_id);
        Ok(StepEnd::Waiting)
    }
}

/// Story 3.8: one turn as the chain tries it: its number in the attempt,
/// the request (for link 0's model; each link sends it for its own), the
/// taint it carries, its purpose and a repair's own parts, and the step's
/// wall-clock deadline.
pub(crate) struct Turn<'a> {
    pub(crate) number: i64,
    pub(crate) request: &'a ChatRequest,
    pub(crate) carry: Taint,
    pub(crate) purpose: CallPurpose,
    pub(crate) own_parts: Vec<NewPromptPart>,
    pub(crate) deadline: tokio::time::Instant,
    /// Story 3.9: a resumed turn's first try's kind and the tries already
    /// made on its link (`None`: a fresh turn, `First`, none made).
    pub(crate) start: Option<(TryKind, u32)>,
}

/// Story 3.10: where a request did not fit: the link (`at` of `links`),
/// whether the request holds a file (no switch, 3.8's Q5), its count and the
/// window read.
struct Overflowed<'a> {
    at: usize,
    links: &'a [ModelLink],
    has_file: bool,
    counted: u64,
    /// The reply budget the request asked for (round 2: lowered at a
    /// capped window).
    output: u32,
    window: &'a KnownWindow,
}

/// Story 3.10 (D10, D15): the two sizes of an overflow and where the window
/// came from, as the Question and the Failure item say them.
struct Sizes {
    display: String,
    prompt: u64,
    output: u32,
    window: u32,
    source: WindowSource,
}

impl Sizes {
    /// "The prompt is about P tokens, plus O for the answer; D holds W
    /// (source). Nothing was sent and nothing was cut."
    fn words(&self) -> String {
        format!(
            "The prompt is about {} tokens, plus {} for the answer; {} holds {} ({}). Nothing was sent and nothing was cut.",
            thousands(self.prompt),
            thousands(u64::from(self.output)),
            self.display,
            thousands(u64::from(self.window)),
            self.source.words()
        )
    }
}

/// A step attempt's state as its turns go on (story 3.9: built fresh at its
/// start, or rebuilt from the journal by a resume).
pub(crate) struct Attempt {
    pub(crate) system: Vec<Instruction>,
    /// Story 4.9, round 2: the attempt's Instruction parts on AD-11's list
    /// ([`prompt::Assembled::ad11`]), the tainted search rule's words.
    pub(crate) ad11: Vec<Instruction>,
    pub(crate) messages: Vec<Message>,
    pub(crate) carry: Taint,
    pub(crate) after_tools: bool,
    pub(crate) at: usize,
    pub(crate) deadline: tokio::time::Instant,
    pub(crate) first: Option<FirstTry>,
    /// Story 3.10, review round 1, S5: the owner's note's record, journaled
    /// with the first call after its answer was applied (label only; the
    /// note stays on its item).
    pub(crate) answer: Option<NewPromptPart>,
}

/// Story 3.9 (Q2, Q4): the turn a resume goes on with: its number (a lost
/// try used none), its next try's kind and the tries already made on its
/// link (a lost try counts none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FirstTry {
    pub(crate) turn: i64,
    pub(crate) kind: TryKind,
    pub(crate) tries: u32,
}

/// How a turn's tries ended for the loop.
pub(crate) enum Tried {
    /// A try's answer the turn goes on with: a reply, a cut reply, a
    /// cancel, or (`timed_out`) the call cut at the wall clock. Its call is
    /// reserved and not settled.
    Answer {
        call_id: String,
        turn: Result<ChatOutcome, ProviderError>,
        timed_out: bool,
        /// The reply budget the call was sent with (story 3.13).
        budget: u32,
    },
    /// The wall clock passed with no call in flight (every try settled).
    OutOfTime,
    /// The step ended (its Failure item written, or stopped).
    Ended(StepEnd),
}

/// How one call ended.
enum Call {
    Done(Result<ChatOutcome, ProviderError>),
    /// Cut at the per-call limit; the usage it had reported, if final.
    TimedOut(Option<am_domain::Usage>),
    /// Cut at the step's wall clock.
    WallClock(Result<ChatOutcome, ProviderError>),
}

/// What the next action is, by how the chain's last link failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    /// Could not reach a server on this Mac.
    LocalDown,
    /// A passing failure (a 429, a 5xx, a network cut elsewhere).
    Later,
    /// The Account refused (401, 403) or the call was refused before it
    /// was sent (blocked, keychain, missing secret).
    Account,
    /// The model failed this request (another 4xx, a stream error).
    Model,
    Timeout,
    Refusal,
    Breaker,
    /// A file part the model cannot read.
    File,
    /// A prompt past the length the model's price holds for (story 4.50).
    LongPrompt,
}

/// Why a try (or a skipped link) was left.
struct Leaving {
    reason: LeftReason,
    /// The run-log verb: "timed out", "failed (HTTP 503)".
    verb: String,
    /// The switch entry's words (AD-25: never a response body).
    audit: String,
    class: Class,
}

/// One link's part of what happened, for the Failure item.
pub(crate) struct Trail {
    display: String,
    happened: String,
    class: Class,
}

/// A turn's chain as it is tried.
struct Chain<'a> {
    links: &'a [ModelLink],
    has_file: bool,
    /// Q5: a fallback was there and the file rule refused it.
    file_blocked: bool,
    /// Every link left in the attempt so far (review R6: across turns).
    trail: &'a mut Vec<Trail>,
}

/// Review R9: a failed try settled with its reason, whose run-log line
/// waits until its retry is sent or not.
struct Pending {
    call_id: String,
    /// `Link Zero failed (HTTP 503)`.
    failed: String,
    /// `retried in 1 s (try 2 of 3)`.
    retry: String,
}

enum Next {
    Go,
    End(StepEnd),
}

/// What a step attempt spent, settled or reserved.
struct Spent {
    usd: i64,
    company: Option<i64>,
    currency: String,
}

/// A provider error in the engine's words (DR-131: never its body).
struct Failed {
    verb: String,
    audit: String,
    class: Class,
}

impl Failed {
    fn of(e: &ProviderError) -> Failed {
        match e {
            ProviderError::Http { status, .. } => Failed {
                verb: format!("failed (HTTP {status})"),
                audit: format!("the provider answered HTTP {status}"),
                class: match status {
                    401 | 403 => Class::Account,
                    _ if e.class() == am_domain::ErrorClass::Transient => Class::Later,
                    _ => Class::Model,
                },
            },
            ProviderError::Network(_) => Failed {
                verb: "could not be reached".into(),
                audit: "the provider could not be reached".into(),
                class: Class::Later,
            },
            // DR-205: a Keychain refusal is named for a person, in fixed
            // words (the store's are left out); the audit's are unchanged.
            ProviderError::Egress(words) => Failed {
                verb: if words.starts_with(KEYCHAIN_REFUSED) {
                    format!("could not be called ({KEYCHAIN_REFUSED}, so nothing was sent)")
                } else {
                    "could not be called (the call was refused before it was sent)".into()
                },
                audit: "the call was refused before it was sent".into(),
                class: Class::Account,
            },
            ProviderError::Protocol(_) => Failed {
                verb: "failed (its stream reported an error)".into(),
                audit: "the provider's stream reported an error".into(),
                class: Class::Model,
            },
            ProviderError::Unsupported { .. } => Failed {
                verb: "cannot read a file part of the request".into(),
                audit: "the model cannot read a file part".into(),
                class: Class::File,
            },
        }
    }
}

/// Story 3.8: the step's links in order: its own model, then its
/// fallbacks. Review R14: an own model with no price is refused, never
/// reserved as free (AD-9).
pub(crate) fn links_of(step: &StepPlan) -> Result<Vec<ModelLink>, StoreError> {
    let display = if step.display.is_empty() {
        shown_model(&step.model)
    } else {
        step.display.clone()
    };
    let mut links = vec![ModelLink {
        account: step.provider.account_id(),
        model: step.model.clone(),
        display,
        provider: step.provider.clone(),
        price: step.price.clone().ok_or_else(|| {
            StoreError::Invalid(format!(
                "step `{}` calls a model and has no price; nothing was reserved",
                step.key
            ))
        })?,
    }];
    links.extend(step.fallbacks.iter().cloned());
    Ok(links)
}

/// The `Retry-After` an error carried (capped at 60 s by the adapter, and
/// again here).
fn retry_after(e: &ProviderError) -> Option<Duration> {
    match e {
        ProviderError::Http {
            retry_after_ms: Some(ms),
            ..
        } => Some(Duration::from_millis((*ms).min(60_000))),
        _ => None,
    }
}

/// A wait in seconds, as a run-log line says it: `1 s`, `0.5 s`.
fn seconds(d: Duration) -> String {
    let ms = d.as_millis();
    if ms.is_multiple_of(1000) {
        format!("{} s", ms / 1000)
    } else {
        let tenths = (ms + 50) / 100;
        format!("{}.{} s", tenths / 10, tenths % 10)
    }
}

/// One line of at most 300 characters (a switch entry's words).
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(300)
        .collect()
}

/// An amount in micro-units as a decimal: `0.000405`.
fn micro_words(micro: i64) -> String {
    let sign = if micro < 0 { "-" } else { "" };
    let m = micro.unsigned_abs();
    format!("{sign}{}.{:06}", m / 1_000_000, m % 1_000_000)
}

/// Story 3.8 (DR-110, DR-131): the Failure item of a chain with no link
/// left, in the engine's words.
fn provider_cap(chain: &Chain<'_>, spent: Spent) -> Cap {
    let mut what = String::new();
    for (i, t) in chain.trail.iter().enumerate() {
        if i == 0 {
            what.push_str(&format!("{} {}", t.display, t.happened));
        } else {
            what.push_str(&format!("; then the fallback {} {}", t.display, t.happened));
        }
    }
    if chain.file_blocked {
        what.push_str(
            "; the request holds a file, and a step never switches to a fallback with a file part (its folder rules are checked per model from epic 12)",
        );
    }
    let tried = chain.trail.len() > 1;
    let class = chain.trail.last().map_or(Class::Model, |t| match t.class {
        Class::Later if chain.links.iter().any(|l| l.price.local) && local_down(chain) => {
            Class::LocalDown
        }
        other => other,
    });
    let mut next = match class {
        Class::LocalDown => "Start the model server on this Mac, then Re-run step".to_string(),
        Class::Later | Class::Breaker => "Re-run step later".to_string(),
        Class::Account => "Check the Account in Accounts, then Re-run step".to_string(),
        Class::File => "Choose a model that reads this file type, then Re-run step".to_string(),
        Class::LongPrompt => {
            "Shorten the step's input or choose another model, then Re-run step".to_string()
        }
        Class::Model | Class::Timeout | Class::Refusal => {
            "Choose another fallback, or Re-run step".to_string()
        }
    };
    if chain.links.len() == 1 && !matches!(class, Class::File | Class::LongPrompt) {
        next.push_str(", or add a fallback to the seat");
    }
    let mut money = format!("{} USD", micro_words(spent.usd));
    if let Some(company) = spent.company
        && spent.currency != "USD"
    {
        money.push_str(&format!(" ({} {})", micro_words(company), spent.currency));
    }
    Cap::Provider {
        what,
        tried,
        spent: money,
        next,
    }
}

/// Whether the chain's last link could not be reached and is on this Mac.
fn local_down(chain: &Chain<'_>) -> bool {
    let Some(last) = chain.trail.last() else {
        return false;
    };
    last.happened.starts_with("could not be reached")
        && chain
            .links
            .iter()
            .any(|l| l.display == last.display && l.price.local)
}

/// How a tool call ended for the loop.
pub(crate) enum ToolEnd {
    /// Its untrusted result, to append for the next turn.
    Result(UntrustedData),
    /// The engine's result of a row write (story 3.6), to append for the
    /// next turn; it does not taint.
    Engine(am_domain::EngineResult),
    /// The step ended (a cap, a refusal).
    Stopped(StepEnd),
}

/// A maximum a step attempt reached.
enum Cap {
    Iterations(u32),
    ToolCalls(u32),
    WallClock(Duration),
    LoopBack {
        to: String,
        max: u32,
    },
    /// Story 3.5 (AD-36): the final message did not match the step's output
    /// schema after its one repair. `words` are built from the schema.
    Schema {
        id: String,
        words: String,
    },
    /// The final message did not match the schema and the wall clock had
    /// passed, so no time was left to repair it.
    SchemaNoTime {
        id: String,
        words: String,
        wall_clock: Duration,
    },
    /// The final message did not match the schema and the iterations cap
    /// left no turn to repair it.
    SchemaNoTurn {
        id: String,
        words: String,
        iterations: u32,
    },
    /// Story 3.21 (AD-29): a document step's final message cannot be a
    /// version of its document `id`. `words` are the engine's rule
    /// ([`markdown_refusal`]), never the text.
    Document {
        id: String,
        words: String,
    },
    /// Review round 2: twice, another run versioned the document `id`
    /// between the engine's read of the next number and its finish; the
    /// last finish expected `expected`, and the next number was `next`.
    VersionTaken {
        id: String,
        expected: i64,
        next: i64,
    },
    /// Story 3.8 (DR-110, DR-131): no link of the seat's chain answered.
    /// `what` names each link and how it failed, in the engine's words;
    /// `tried` says a fallback was tried; `spent` is the step's spend
    /// (settled, or reserved while open); `next` the next action.
    Provider {
        what: String,
        tried: bool,
        spent: String,
        next: String,
    },
    /// Story 3.9: an interrupted attempt could not be resumed; `words` say
    /// why (the engine's, never model text).
    Resume(String),
    /// Story 3.10 (row 8): a request did not fit its link's window after
    /// the attempt's one Question (`asked`) was answered.
    Window {
        sizes: Sizes,
        asked: String,
    },
}

impl Cap {
    /// Why the step failed, in words that name the maximum and its value.
    fn reason(&self) -> String {
        match self {
            Cap::Iterations(n) => format!(
                "it reached its iterations cap of {n} model turns (limits.iterations) and its last turn asked for more"
            ),
            Cap::ToolCalls(n) => format!(
                "it reached its tool_calls cap of {n} tool calls (limits.tool_calls) and asked for one more"
            ),
            Cap::WallClock(d) => format!(
                "it reached its wall_clock cap of {} (limits.wall_clock); the call in flight was cancelled",
                duration_words(*d)
            ),
            Cap::LoopBack { to, max } => format!(
                "it asked to loop back to step `{to}` again, past its maximum of {max} loop-backs (loop_back.max)"
            ),
            Cap::Schema { id, words } => format!(
                "its final message does not match the output schema `{id}`, and the one repair did not fix it: {words}"
            ),
            Cap::SchemaNoTime {
                id,
                words,
                wall_clock,
            } => format!(
                "its final message does not match the output schema `{id}` ({words}), and there was no time left to repair it: its wall_clock cap of {} (limits.wall_clock) had passed",
                duration_words(*wall_clock)
            ),
            Cap::SchemaNoTurn {
                id,
                words,
                iterations,
            } => format!(
                "its final message does not match the output schema `{id}` ({words}), and its iterations cap of {iterations} model turns (limits.iterations) left no turn to repair it"
            ),
            Cap::Document { id, words } => {
                format!("it declares the document `{id}`, and {words}")
            }
            Cap::VersionTaken { id, expected, next } => format!(
                "another run versioned the document `{id}` while this step finished, twice: it expected version {expected}, and the next was {next}"
            ),
            Cap::Provider { what, .. } => format!("the model call failed: {what}"),
            Cap::Resume(words) => format!("it could not be resumed after a restart: {words}"),
            Cap::Window { sizes, .. } => format!(
                "its prompt of about {} tokens, plus {} for the answer, does not fit {}'s window of {} tokens, after its one Question was answered; nothing was sent and nothing was cut",
                thousands(sizes.prompt),
                thousands(u64::from(sizes.output)),
                sizes.display,
                thousands(u64::from(sizes.window))
            ),
        }
    }

    fn title(&self, key: &str) -> String {
        match self {
            Cap::LoopBack { .. } => format!("Step {key} looped back too often"),
            Cap::Schema { .. } | Cap::SchemaNoTurn { .. } | Cap::SchemaNoTime { .. } => {
                format!("Step {key} did not match its output schema")
            }
            Cap::Document { id, .. } | Cap::VersionTaken { id, .. } => {
                format!("Step {key} wrote no version of {id}")
            }
            Cap::Provider { .. } => format!("Step {key} failed: its model call failed"),
            Cap::Resume(_) => format!("Step {key} could not be resumed"),
            Cap::Window { sizes, .. } => format!("Step {key} does not fit {}", sizes.display),
            _ => format!("Step {key} stopped at a cap"),
        }
    }

    /// The item's body: the step, the maximum and its value, and the step
    /// run it points at; never the model's words.
    fn body(&self, key: &str, step_run: &str) -> String {
        match self {
            Cap::Iterations(n) => format!(
                "Step `{key}` stopped at its iterations cap of {n} model turns (limits.iterations) and failed, so the run failed. Step run {step_run} holds its calls."
            ),
            Cap::ToolCalls(n) => format!(
                "Step `{key}` stopped at its tool_calls cap of {n} tool calls (limits.tool_calls) and failed, so the run failed. Step run {step_run} holds its calls."
            ),
            Cap::WallClock(d) => format!(
                "Step `{key}` stopped at its wall_clock cap of {} (limits.wall_clock) and failed, so the run failed. Step run {step_run} holds its calls.",
                duration_words(*d)
            ),
            Cap::LoopBack { to, max } => format!(
                "Step `{key}` asked to loop back to step `{to}` past its maximum of {max} loop-backs (loop_back.max) and failed, so the run failed. Its reasons are in the output of its last attempt, step run {step_run}."
            ),
            Cap::Schema { id, words } => format!(
                "Step `{key}` ended with a final message that does not match its output schema `{id}`, and the one repair did not fix it, so the step failed and the run failed: {words}. The calls are in step run {step_run}; an invalid message is not stored as the step's output."
            ),
            Cap::SchemaNoTime {
                id,
                words,
                wall_clock,
            } => format!(
                "Step `{key}` ended with a final message that does not match its output schema `{id}` ({words}), and there was no time left to repair it: its wall_clock cap of {} (limits.wall_clock) had passed, so the step failed and the run failed. The call is in step run {step_run}.",
                duration_words(*wall_clock)
            ),
            Cap::SchemaNoTurn {
                id,
                words,
                iterations,
            } => format!(
                "Step `{key}` ended with a final message that does not match its output schema `{id}` ({words}), and its iterations cap of {iterations} model turns (limits.iterations) left no turn to repair it, so the step failed and the run failed. The call is in step run {step_run}."
            ),
            Cap::Document { id, words } => format!(
                "Step `{key}` declares the document `{id}`, and {words}. The step failed and the run failed; no version and no Draft were written. The call is in step run {step_run}; a message that is no document is not stored as the step's output."
            ),
            Cap::VersionTaken { id, expected, next } => format!(
                "Step `{key}` declares the document `{id}`, and twice another run versioned it while this step finished (it expected version {expected}, and the next was {next}). The step failed and the run failed; no version and no Draft were written. The call is in step run {step_run}; run the workflow again."
            ),
            Cap::Provider {
                what,
                tried,
                spent,
                next,
            } => format!(
                "Step `{key}` failed, so the run failed: {what}.{} The step spent {spent} (settled, or reserved while open). Next: {next}. Step run {step_run} holds its calls.",
                if *tried {
                    " Its fallback was tried."
                } else {
                    " No fallback was tried."
                }
            ),
            Cap::Resume(words) => format!(
                "Step `{key}` could not be resumed after a restart, so the step failed and the run failed: {words}. Nothing was sent again. Step run {step_run} holds its calls."
            ),
            Cap::Window { sizes, asked } => format!(
                "Step `{key}` does not fit {} either. {} Its Question (Inbox item {asked}) was answered already, and a step attempt asks one Question, so the step failed and the run failed. Step run {step_run} holds its calls.",
                sizes.display,
                sizes.words()
            ),
        }
    }
}

/// Story 3.9 (Q5): a tool turn's tool calls as its journaled reply holds
/// them: a JSON list of `{id, name, arguments_json}`, in order.
pub(crate) fn tool_calls_json(calls: &[ToolCall]) -> String {
    serde_json::Value::Array(
        calls
            .iter()
            .map(|c| {
                serde_json::json!({
                    "id": c.id,
                    "name": c.name,
                    "arguments_json": c.arguments_json,
                })
            })
            .collect(),
    )
    .to_string()
}

/// Story 4.21 (AD-36, *Declared-table rows*): the table whose rows `step`
/// reads at each attempt's start: its declared table when it lies within
/// the seat's team grant (ToolGate's offer test: the seat's own team's
/// table, `table_write` granted); `None` otherwise.
fn declared_table_read(step: &StepPlan) -> Option<&DeclaredTable> {
    step.table
        .as_ref()
        .filter(|t| step.grants.contains(crate::toolgate::TABLE_WRITE) && t.team == step.seat_team)
}

#[cfg(test)]
mod tests {

    /// Owner answer A (2026-12-02): a delivered version's text over the
    /// 1 MiB a version may hold is refused in words, never cut.
    #[test]
    fn a_delivered_text_over_one_mib_is_refused_in_words_never_cut() {
        let limit = am_domain::documents::DOCUMENT_MAX_BYTES;
        let fits = "a".repeat(limit);
        assert_eq!(delivered_text_within_limit(fits.clone(), "v-1"), Ok(fits));
        let over = "a".repeat(limit + 1);
        let words = delivered_text_within_limit(over, "v-1").unwrap_err();
        assert!(words.contains("1 MiB"), "{words}");
    }
    use super::*;

    /// Story 3.7: a company in EUR with no price file (no rate, the
    /// snapshot `none`), on UTC with weeks from Monday; the steps here run
    /// on this Mac, so their calls cost 0.
    fn money() -> RunMoney {
        RunMoney {
            rate: Rate::none("EUR"),
            timezone: jiff::tz::TimeZone::UTC,
            week_start: jiff::civil::Weekday::Monday,
            budgets: am_store::Budgets::default(),
        }
    }

    /// A plan with no steps is refused before anything is written.
    #[tokio::test]
    async fn a_plan_with_no_steps_creates_no_run() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state.db")).unwrap();
        let plan = RunPlan {
            windows: None,
            fan_outs: vec![],
            hand_offs: vec![],
            receiving: Default::default(),
            reviews: vec![],
            call_limits: Default::default(),
            tool_limits: Default::default(),
            stopped_by: Actor::Human {
                person: "owner".into(),
                hat: "Owner".into(),
            },
            workflow: "wf".into(),
            config_hash: "0".repeat(64),
            steps: vec![],
            clock: am_testkit::FakeClock::at("2026-11-24T10:00:00Z"),
            row_tool: None,
            document_tool: None,
            money: money(),
            accounts_sha256: None,
            destinations: Vec::new(),
            limits: crate::limits::ExecLimits::new(),
        };
        let refused = run_plan(
            &store,
            Actor::System {
                component: "test".into(),
            },
            "manual",
            &plan,
            CancellationToken::new(),
        )
        .await;
        assert!(matches!(refused, Err(RunError::NoSteps(wf)) if wf == "wf"));
        assert!(store.reader().unwrap().runs().unwrap().is_empty());
    }

    // -------------------------------------------------------------- store errors
    //
    // The seam (second review of story 3.1): `run_on` takes the function
    // that executes a write command, so these tests run the driver on a
    // real store whose writer refuses the commands a test picks.

    use std::sync::atomic::{AtomicUsize, Ordering};

    use am_store::Writer;
    use am_testkit::{FakeLlm, ScriptedTurn};

    fn owner() -> Actor {
        Actor::Human {
            person: "owner".into(),
            hat: "Owner".into(),
        }
    }

    fn one_step(provider: Arc<dyn LlmProvider>) -> RunPlan {
        RunPlan {
            windows: None,
            fan_outs: vec![],
            hand_offs: vec![],
            receiving: Default::default(),
            reviews: vec![],
            call_limits: Default::default(),
            tool_limits: Default::default(),
            stopped_by: Actor::Human {
                person: "owner".into(),
                hat: "Owner".into(),
            },
            workflow: "wf".into(),
            config_hash: "0".repeat(64),
            steps: vec![StepPlan {
                key: "only".into(),
                seat: "seat-only".into(),
                system: vec![],
                instruction: Instruction::authored("Do the work."),
                inputs: vec![],
                hand_off: HandOff::Next,
                limits: Limits::default(),
                model: "example-local".into(),
                display: String::new(),
                max_output_tokens: Some(64),
                provider,
                fallbacks: vec![],
                prompt: StepPrompt::default(),
                output_schema: None,
                grants: Default::default(),
                seat_team: "core".into(),
                table: None,
                document: None,
                row_inputs: vec![],
                price: Some(CallPrice::local()),
                source_inputs: None,
            }],
            clock: am_testkit::FakeClock::at("2026-11-24T10:00:00Z"),
            row_tool: None,
            document_tool: None,
            money: money(),
            accounts_sha256: None,
            destinations: Vec::new(),
            limits: crate::limits::ExecLimits::new(),
        }
    }

    /// Story 3.12 (DR-178, AD-21): before anything is written, a plan is
    /// refused whose step names a seat, or declares a table, whose id is
    /// not a config id (a space, a `/`, U+202E, U+200B or a capital): the
    /// one rule document ids follow. Kebab-case ids pass (the control).
    #[test]
    fn a_seat_or_table_id_outside_the_id_rule_is_refused() {
        let provider: Arc<dyn LlmProvider> = Arc::new(FakeLlm::new(vec![]));
        let table = |id: &str| am_domain::rows::DeclaredTable {
            id: id.into(),
            team: "core".into(),
            columns: vec![],
        };
        for bad in [
            "entries table",
            "entries/x",
            "entries\u{202E}x",
            "entries\u{200B}x",
            "Entries",
        ] {
            let mut plan = one_step(provider.clone());
            plan.steps[0].table = Some(table(bad));
            assert!(
                matches!(check_writes(&plan), Err(RunError::Writes { .. })),
                "table {bad:?}: refused"
            );
            for writes in [None, Some("table"), Some("document")] {
                let mut plan = one_step(provider.clone());
                plan.steps[0].seat = bad.into();
                match writes {
                    Some("table") => plan.steps[0].table = Some(table("entries")),
                    Some(_) => plan.steps[0].document = Some(NOTE.into()),
                    None => {}
                }
                assert!(
                    matches!(check_writes(&plan), Err(RunError::Writes { .. })),
                    "seat {bad:?} writing {writes:?}: refused"
                );
            }
        }
        let mut plan = one_step(provider.clone());
        plan.steps[0].table = Some(table("entries"));
        assert!(check_writes(&plan).is_ok(), "the control: kebab-case ids");
        assert!(check_writes(&one_document_step(provider)).is_ok());
    }

    fn refused() -> StoreError {
        StoreError::Invalid("the disk is full".into())
    }

    /// Runs `plan` on `store` with a writer that refuses every command for
    /// which `refuse` says so; `refuse` is given the command and how many
    /// commands of the same audit action came before it.
    async fn run_refusing(
        store: &Store,
        plan: &RunPlan,
        refuse: impl Fn(&WriteCommand, usize) -> bool + Send + Sync,
    ) -> Result<RunOutcome, RunError> {
        let writer: Writer = store.writer();
        let (finishes, others) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let exec = move |actor: Actor, cmd: WriteCommand| {
            let seen = match &cmd {
                WriteCommand::FinishRun { .. } => finishes.fetch_add(1, Ordering::SeqCst),
                _ => others.fetch_add(1, Ordering::SeqCst),
            };
            if refuse(&cmd, seen) {
                return Err(refused());
            }
            writer.exec(actor, cmd)
        };
        run_on(
            store,
            &exec,
            owner(),
            "manual",
            plan,
            CancellationToken::new(),
            tooling_for(store, plan, None, &Commits::new(None)).unwrap(),
            None,
        )
        .await
    }

    /// The last `FinishRun` fails once: every step succeeded, so the
    /// cleanup records what the run earned, `succeeded`, not `failed`, and
    /// the error says that is what the journal holds.
    #[tokio::test]
    async fn a_refused_last_finish_is_retried_with_the_status_the_run_earned() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state.db")).unwrap();
        let plan = one_step(Arc::new(FakeLlm::new(vec![ScriptedTurn::text("done")])));

        let stopped = run_refusing(&store, &plan, |cmd, seen| {
            matches!(cmd, WriteCommand::FinishRun { .. }) && seen == 0
        })
        .await
        .expect_err("the store refused a command");

        let RunError::Stopped {
            run_id,
            status,
            reason,
            source,
        } = &stopped
        else {
            panic!("{stopped:?}");
        };
        assert_eq!(status, "succeeded");
        assert_eq!(reason, &None);
        assert!(source.to_string().contains("the disk is full"), "{source}");
        let reader = store.reader().unwrap();
        let run = reader.run(run_id).unwrap().unwrap();
        assert_eq!(run.status, "succeeded");
        assert!(run.finished_at.is_some());
        let steps = reader.steps(run_id).unwrap();
        assert_eq!(steps[0].status, "succeeded");
        assert_eq!(steps[0].output.as_deref(), Some("done"));
    }

    /// The store refuses every `FinishRun`: the run stays `running`, and
    /// the error says so instead of naming a status that was not recorded.
    #[tokio::test]
    async fn a_store_that_refuses_every_finish_leaves_the_run_running_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state.db")).unwrap();
        let plan = one_step(Arc::new(FakeLlm::new(vec![ScriptedTurn::text("done")])));

        let stopped = run_refusing(&store, &plan, |cmd, _| {
            matches!(cmd, WriteCommand::FinishRun { .. })
        })
        .await
        .expect_err("the store refused a command");

        let RunError::Stopped { run_id, status, .. } = &stopped else {
            panic!("{stopped:?}");
        };
        assert_eq!(status, "running");
        let run = store.reader().unwrap().run(run_id).unwrap().unwrap();
        assert_eq!(run.status, "running");
        assert_eq!(run.finished_at, None);
    }

    // ------------------------------------------- a version taken first
    //
    // Review round 2 (S3): the Draft names the number the writer commits.
    // The seam is `run_on`'s `exec`: before it sends the engine's document
    // finish it may commit a version of the same document from another run,
    // so the number the engine read is taken between its read and its send.

    /// The document the tests' step versions.
    const NOTE: &str = "note-doc";

    /// `one_step` on `provider`, versioning [`NOTE`].
    fn one_document_step(provider: Arc<dyn LlmProvider>) -> RunPlan {
        let mut plan = one_step(provider);
        plan.steps[0].document = Some(NOTE.into());
        plan
    }

    /// Another run versions [`NOTE`], taking its next number: that number.
    fn take_the_next_version(store: &Store) -> i64 {
        let w = store.writer();
        let engine = Actor::System {
            component: "engine".into(),
        };
        let run = new_id();
        w.exec(
            engine.clone(),
            WriteCommand::CreateRun {
                run_id: run.clone(),
                // Review R1: one active run per workflow, so each its own.
                workflow: format!("other-{run}"),
                origin: "manual".into(),
                steps: vec!["other".into()],
                config_hash: None,
                accounts_sha256: None,
                destinations: Vec::new(),
                branches: vec![],
                hand_offs: vec![],
            },
        )
        .unwrap();
        let reader = store.reader().unwrap();
        let step = reader.steps(&run).unwrap()[0].id.clone();
        w.exec(
            engine.clone(),
            WriteCommand::StartAttempt {
                step_run_id: step.clone(),
                inputs: vec![],
                taint: Taint::Clean,
                prompt: vec![],
                writes: AttemptWrites {
                    seat: "seat-other".into(),
                    table: None,
                    document: Some(NOTE.into()),
                },
                started_at: am_store::now(),
            },
        )
        .unwrap();
        let call = new_id();
        w.exec(
            engine.clone(),
            WriteCommand::ReserveCall {
                window: None,
                caps: am_store::CallCaps::none("2026-11".into()),
                step_run_id: step.clone(),
                call_id: call.clone(),
                call_seq: 1,
                price: CallPrice::local(),
                rate: Rate::none("EUR"),
                counted_input_tokens: 0,
                max_output_tokens: 0,
                week: "2026-11-23".into(),
                team: "core".into(),
                taint: Taint::Clean,
                purpose: CallPurpose::Turn,
                prompt: vec![],
                account: "test-account".into(),
                model: "test-model".into(),
                turn: 1,
                try_kind: TryKind::First,
            },
        )
        .unwrap();
        let next = reader
            .latest_document_version(NOTE)
            .unwrap()
            .map_or(1, |v| v + 1);
        w.exec(
            engine,
            WriteCommand::SettleAndFinishDocumentStep {
                call_id: call,
                usage: None,
                step_run_id: step.clone(),
                output: "# Another run's note\n".into(),
                version_id: new_id(),
                document_id: NOTE.into(),
                expected_version: next,
                item: NewInboxItem {
                    id: new_id(),
                    kind: InboxKind::Draft,
                    payload: Some(step),
                    taint: Taint::Clean,
                    title: format!("Draft: {NOTE} version {next}"),
                    body: "Another run's Draft.".into(),
                    max_returns: None,
                },
            },
        )
        .unwrap();
        next
    }

    /// Runs `plan` on `store`; before the engine's n-th document finish is
    /// sent, other runs take the next `taken[n]` versions (none past the
    /// list). The outcome and the version each of the engine's finishes
    /// expected.
    async fn run_with_versions_taken(
        store: &Store,
        plan: &RunPlan,
        taken: &[usize],
    ) -> (RunOutcome, Vec<i64>) {
        let writer: Writer = store.writer();
        let sent = Mutex::new(Vec::new());
        let exec = |actor: Actor, cmd: WriteCommand| {
            if let WriteCommand::SettleAndFinishDocumentStep {
                expected_version, ..
            } = &cmd
            {
                let mut sent = sent.lock().unwrap();
                for _ in 0..taken.get(sent.len()).copied().unwrap_or(0) {
                    take_the_next_version(store);
                }
                sent.push(*expected_version);
            }
            writer.exec(actor, cmd)
        };
        let outcome = run_on(
            store,
            &exec,
            owner(),
            "manual",
            plan,
            CancellationToken::new(),
            tooling_for(store, plan, None, &Commits::new(None)).unwrap(),
            None,
        )
        .await
        .unwrap();
        let sent = sent.into_inner().unwrap();
        (outcome, sent)
    }

    /// The engine read 1 as the next version; other runs took versions 1
    /// and 2 before the finish was sent. The writer refuses that finish with
    /// nothing written; the engine reads the number again (a fresh read
    /// gives 3, where a blind + 1 would send 2 and be refused again) and
    /// sends 3, and the Draft names version 3, the one committed, never 1
    /// or 2 (review round 3, G2).
    #[tokio::test]
    async fn a_taken_version_is_read_again_and_the_draft_names_the_committed_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state.db")).unwrap();
        let plan = one_document_step(Arc::new(FakeLlm::new(vec![ScriptedTurn::text(
            "# Note\n\nOne line.\n",
        )])));

        let (outcome, sent) = run_with_versions_taken(&store, &plan, &[2]).await;

        assert_eq!(outcome.status, "succeeded", "{outcome:?}");
        assert_eq!(sent, vec![1, 3], "the number is read again, fresh, once");
        let reader = store.reader().unwrap();
        let versions = reader.document_versions(NOTE).unwrap();
        let ours: Vec<_> = versions
            .iter()
            .filter(|v| v.run_id == outcome.run_id)
            .collect();
        assert_eq!(versions.len(), 3, "{versions:#?}");
        assert_eq!(ours.len(), 1, "{versions:#?}");
        assert_eq!(ours[0].version, 3);
        let items = reader.inbox_items(&outcome.run_id).unwrap();
        assert_eq!(items.len(), 1, "{items:#?}");
        assert_eq!(items[0].kind, InboxKind::Draft);
        assert_eq!(
            items[0].payload.as_deref(),
            Some(ours[0].step_run_id.as_str())
        );
        for words in [items[0].title.as_str(), items[0].body.words()] {
            assert!(words.contains("version 3"), "{words}");
            for stale in ["version 1", "version 2"] {
                assert!(!words.contains(stale), "{words}");
            }
        }
        let step = &reader.steps(&outcome.run_id).unwrap()[0];
        assert_eq!(step.status, "succeeded");
        assert!(reader.calls_for_step(&step.id).unwrap()[0].settled);
    }

    /// Another run takes the next version before each of the engine's two
    /// finishes: the second refusal fails the step with one Failure item
    /// (its words the engine's), and the run writes no version and no
    /// Draft.
    #[tokio::test]
    async fn a_version_taken_twice_fails_the_step_with_a_failure_item() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state.db")).unwrap();
        let plan = one_document_step(Arc::new(FakeLlm::new(vec![ScriptedTurn::text(
            "# Note\n\nOne line.\n",
        )])));

        let (outcome, sent) = run_with_versions_taken(&store, &plan, &[1, 1]).await;

        assert_eq!(outcome.status, "failed", "{outcome:?}");
        assert_eq!(sent, vec![1, 2], "read again once, then no more");
        let reader = store.reader().unwrap();
        let versions = reader.document_versions(NOTE).unwrap();
        assert_eq!(versions.len(), 2, "the other runs' two: {versions:#?}");
        assert!(versions.iter().all(|v| v.run_id != outcome.run_id));
        let items = reader.inbox_items(&outcome.run_id).unwrap();
        assert_eq!(
            items.iter().map(|i| i.kind).collect::<Vec<_>>(),
            vec![InboxKind::Failure],
            "{items:#?}"
        );
        assert_eq!(outcome.item.as_deref(), Some(items[0].id.as_str()));
        assert!(
            items[0].body.words().contains(NOTE),
            "{}",
            items[0].body.words()
        );
        let step = &reader.steps(&outcome.run_id).unwrap()[0];
        assert_eq!(step.status, "failed");
        assert_eq!(step.output, None);
        assert!(reader.calls_for_step(&step.id).unwrap()[0].settled);
        assert!(
            outcome.reason.as_deref().unwrap_or_default().contains(NOTE),
            "{outcome:?}"
        );
    }

    /// A provider that answers with a reply cut at its output limit (a
    /// step failure with no item: `fail()`'s `SettleAndFinishStep`, then
    /// `FinishRun`).
    struct CutOff;

    impl LlmProvider for CutOff {
        fn account_id(&self) -> String {
            "local-cut".into()
        }
        fn reports_off_this_mac(&self, _model: &str) -> bool {
            false
        }
        fn capabilities(&self, _model: &str) -> am_domain::ModelCapabilities {
            am_domain::ModelCapabilities::default()
        }
        fn check_file_parts(&self, _request: &ChatRequest) -> Result<(), ProviderError> {
            Ok(())
        }
        fn stream(
            &self,
            _request: ChatRequest,
            _cancel: Arc<dyn am_domain::CancelSignal>,
            _sink: Arc<dyn EventSink>,
        ) -> am_domain::BoxFuture<Result<ChatOutcome, ProviderError>> {
            Box::pin(async {
                Ok(ChatOutcome {
                    text: "one\ntw".into(),
                    tool_calls: vec![],
                    usage: None,
                    stop: StopReason::MaxTokens,
                    reasoning_chars: 0,
                })
            })
        }
    }

    /// A step failed for its own reason, then the store refused a command
    /// (the settlement, the run's first finish or, since story 3.8, a
    /// provider failure's `FailWithItem`): the error keeps the step's reason
    /// beside the store's, and the run is recorded `failed`. Review round 2,
    /// R11: the first two cases run on a reply cut at `max_tokens`, whose
    /// failure still settles and finishes the step, then finishes the run;
    /// the third on a 400, tried once, which fails with a Failure item.
    #[tokio::test]
    async fn a_store_error_after_a_failed_step_keeps_the_steps_reason() {
        type Refuse = fn(&WriteCommand, usize) -> bool;
        let cut = || Arc::new(CutOff) as Arc<dyn LlmProvider>;
        let failing = || {
            Arc::new(FakeLlm::new(vec![ScriptedTurn::fail(
                am_domain::ProviderError::Http {
                    status: 400,
                    body: "upstream is down".into(),
                    retry_after_ms: None,
                },
            )])) as Arc<dyn LlmProvider>
        };
        type Provider = fn() -> Arc<dyn LlmProvider>;
        let cases: [(&str, Refuse, Provider, &str); 3] = [
            (
                "the settlement",
                |cmd, _| matches!(cmd, WriteCommand::SettleAndFinishStep { .. }),
                cut,
                "max_tokens",
            ),
            (
                "the run's first finish",
                |cmd, seen| matches!(cmd, WriteCommand::FinishRun { .. }) && seen == 0,
                cut,
                "max_tokens",
            ),
            (
                "the failure",
                |cmd, _| matches!(cmd, WriteCommand::FailWithItem { .. }),
                failing,
                "400",
            ),
        ];
        for (case, refuse, provider, named) in cases {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::open(&dir.path().join("state.db")).unwrap();
            let plan = one_step(provider());

            let stopped = run_refusing(&store, &plan, refuse)
                .await
                .expect_err("the store refused a command");

            let RunError::Stopped {
                run_id,
                status,
                reason,
                source,
            } = &stopped
            else {
                panic!("{case}: {stopped:?}");
            };
            assert_eq!(status, "failed", "{case}");
            let reason = reason.as_deref().expect("the step's reason is kept");
            assert!(
                reason.contains("only") && reason.contains(named),
                "{case}: {reason}"
            );
            assert!(source.to_string().contains("the disk is full"), "{case}");
            let reader = store.reader().unwrap();
            assert_eq!(
                reader.run(run_id).unwrap().unwrap().status,
                "failed",
                "{case}"
            );
            assert_eq!(reader.steps(run_id).unwrap()[0].status, "failed", "{case}");
        }
    }

    /// Review round 2, R3: a half-open probe whose reservation the store
    /// refuses does not leave the Account skipped for ever: the probe is
    /// freed, and the next try is let through as the probe.
    #[tokio::test(start_paused = true)]
    async fn a_probe_whose_reservation_fails_frees_the_probe() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state.db")).unwrap();
        let mut plan = one_step(Arc::new(FakeLlm::new(vec![ScriptedTurn::text("done")])));
        let limits = plan.limits.clone();
        let account = plan.steps[0].provider.account_id();
        for _ in 0..5 {
            limits
                .admits(&account, true)
                .expect("closed")
                .record(crate::limits::Answer::Transient);
        }
        assert!(limits.admits(&account, true).is_none(), "open");
        tokio::time::sleep(Duration::from_secs(31)).await;
        plan.workflow = "wf-probe".into();

        let refused = run_refusing(&store, &plan, |cmd, _| {
            matches!(cmd, WriteCommand::ReserveCall { .. })
        })
        .await;

        assert!(refused.is_err(), "the probe's reservation was refused");
        assert!(
            limits.admits(&account, true).is_some(),
            "the probe is freed, so the Account is not skipped for ever"
        );
    }
}
