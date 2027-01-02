//! API DTOs and events (AD-14): the shapes `/api/v1` and its one WebSocket
//! event stream speak. JSON is camelCase on the wire. Story 3.2 adds the one
//! error envelope ([`ApiError`]), run status ([`RunDto`], [`StepDto`],
//! [`RunDetailDto`]), the event ([`EventDto`]) and the two sign-in exchange
//! bodies ([`SessionBody`], [`PairBody`]). Story 3.4 adds the Inbox
//! ([`InboxItemDto`], [`InboxItemDetailDto`], [`ResolveBody`],
//! [`ResolutionDto`]) and its event ([`EVENT_INBOX_UPDATED`],
//! [`InboxUpdatedDto`]). Story 5.1 adds the Org route's [`OrgDto`] and
//! [`TeamDto`] and starts the ts-rs export: the types marked `#[ts(export)]`
//! are written to `web/src/api/generated/` by `cargo xtask gen-types`, and
//! CI fails on drift (AD-14). Story 5.1's round 2 exports the hold
//! ([`ConfigHoldDto`], [`UntrustedTextDto`]); story 5.20 adds the two-call
//! confirmation ([`ConfirmIssuedDto`], [`ApplyPreviewDto`],
//! [`ConfigReloadedDto`]) and the private `confirm.token` frame
//! ([`ConfirmTokenDto`]).
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The one error envelope (AD-14): every error response is this JSON
/// object. `code` is a stable kebab-case string, `message` plain words,
/// `fix` what to do (when there is one) and `details` structured context;
/// `fix` and `details` are left out when absent. No secret ever appears in
/// any field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

impl ApiError {
    /// An envelope with a code and words, no fix and no details.
    pub fn new(code: &str, message: &str) -> ApiError {
        ApiError {
            code: code.to_string(),
            message: message.to_string(),
            fix: None,
            details: None,
        }
    }

    /// The same envelope with what to do.
    pub fn with_fix(mut self, fix: &str) -> ApiError {
        self.fix = Some(fix.to_string());
        self
    }

    /// Story 4.33b: the same envelope with structured context (an offer
    /// the app shows, such as `reproposeOffered`).
    pub fn with_details(mut self, details: serde_json::Value) -> ApiError {
        self.details = Some(details);
        self
    }
}

/// One run of the open project (`GET /api/v1/runs`, newest first).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunDto {
    pub id: String,
    pub workflow: String,
    pub status: String,
    pub created_at: String,
    #[serde(default)]
    pub finished_at: Option<String>,
}

/// Story 4.1 (owner answer 5): `POST /api/v1/runs`'s body: the workflow to
/// start and the caller's idempotency key (the same key again names the run
/// it started).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunStartBody {
    pub workflow: String,
    pub idempotency_key: String,
}

/// Story 4.1: the run a start created: `running`, or `queued` behind the
/// workflow's active run (AD-19).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunStartDto {
    pub run_id: String,
    pub status: String,
}

/// Epic org-seats-ui story 7 (R12): what a run may cost, a range in
/// micro-units of `currency`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EstimateDto {
    #[ts(type = "number")]
    pub low_micro: i64,
    #[ts(type = "number")]
    pub high_micro: i64,
    pub currency: String,
    /// How many past runs it is drawn from; 0: from the plan alone.
    pub based_on_runs: u32,
    /// Story 12.25: the run may also use a paid tool, whose cost it leaves
    /// out.
    pub model_calls_only: bool,
}

/// Story 7: the cap the top of an estimate passes. It only warns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CapWarningDto {
    /// As [`BudgetLineDto::scope`].
    pub scope: String,
    /// The seat's or workflow's id; empty for the run's and the company's.
    pub key: String,
    #[ts(type = "number")]
    pub cap_micro: i64,
    /// What the cap leaves now; the whole cap for a cap of one run.
    #[ts(type = "number")]
    pub left_micro: i64,
}

/// Story 7: a workflow's latest finished run: what it was estimated at when
/// it started, and what it cost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LastRunDto {
    pub id: String,
    /// `succeeded`, `failed` or `cancelled`.
    pub status: String,
    pub finished_at: Option<String>,
    pub estimate: Option<EstimateDto>,
    /// `None` when a call recorded no company-currency cost.
    #[ts(type = "number | null")]
    pub actual_micro: Option<i64>,
    pub currency: Option<String>,
}

/// Story 7: a workflow's unfinished run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ActiveRunDto {
    pub id: String,
    pub status: String,
}

/// `GET /api/v1/workflows` (story 7): one row of the Workflows list. Its
/// schedules come from `GET /api/v1/schedules`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct WorkflowDto {
    pub id: String,
    pub name: String,
    /// The team's id.
    pub team: String,
    /// `None` when none can be worked out.
    pub estimate: Option<EstimateDto>,
    /// Why a run of it cannot start now, in words.
    pub problem: Option<String>,
    pub cap_warning: Option<CapWarningDto>,
    pub last_run: Option<LastRunDto>,
    /// Its running run, else the first of its queue.
    pub active: Option<ActiveRunDto>,
}

/// Story 4.4 (R6, AD-20): what `POST /api/v1/stop` stopped, or what
/// `POST /api/v1/stop/release` released: whether Stop everything holds now
/// and the words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopDto {
    pub held: bool,
    pub stopped_runs: u32,
    /// Story 5.6 (DR-248): the runs that waited for a person, cancelled
    /// with their Inbox items closed `run_cancelled`.
    #[serde(default)]
    pub waiting_runs: u32,
    /// Story 12.65 (DR-648): the interrupted runs whose hand-off was held for
    /// an AI review, cancelled.
    #[serde(default)]
    pub interrupted_runs: u32,
    pub paused_schedules: u32,
    pub words: String,
}

/// Story 5.6 (DR-248): `GET /api/v1/stop`: whether Stop everything holds,
/// and what a stop would end now: the runs this server drives, their
/// branches in flight, the approved calls running now, the runs that wait
/// for a person, the active schedules and triggers, and the queued runs that
/// it cancels: theirs, (story 12.46) those that a hand-off made and (story
/// 12.65) each hand-off that made none yet, not one that a person queued;
/// `stoppedSchedules` are those a stop paused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StopStateDto {
    /// The saved stop holds: until a person releases it.
    pub held: bool,
    /// Story 12.32 (DR-586): a stop that could not be saved holds, with or
    /// without a saved one: until the server restarts, whatever is released.
    #[serde(default)]
    pub held_until_restart: bool,
    /// Story 12.42 (DR-621): the cancel of the `queuedRuns` (or, story 12.65,
    /// of the `interruptedRuns`) failed with that stop, and is tried again:
    /// until it is done they can start after a restart.
    #[serde(default)]
    pub queued_cancel_owed: bool,
    pub running_workflows: u32,
    pub branches_in_flight: u32,
    pub approved_calls: u32,
    pub waiting_runs: u32,
    /// Story 12.65: the interrupted runs whose hand-off is held for an AI
    /// review.
    #[serde(default)]
    pub interrupted_runs: u32,
    pub active_schedules: u32,
    pub queued_runs: u32,
    pub stopped_schedules: u32,
}

/// Story 4.1 (AD-18): one schedule (`GET /api/v1/schedules`), as `agentic
/// schedules list` shows it; `resume` is how to resume it while paused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ScheduleDto {
    pub id: String,
    pub workflow: String,
    pub index: u32,
    pub cron: String,
    pub timezone: String,
    pub words: String,
    /// `active`, `paused:owner` or `paused:invalid-config`.
    pub state: String,
    #[serde(default)]
    pub next_fire: Option<String>,
    #[serde(default)]
    pub last_fired: Option<String>,
    #[serde(default)]
    pub resume: Option<String>,
    /// Story 4.15: an event trigger's `on` (none for a schedule, whose
    /// `cron` and `timezone` an event trigger leaves empty).
    #[serde(default)]
    pub event: Option<String>,
    /// Story 4.15: an event trigger from another department's source; its
    /// resume takes the confirm token.
    #[serde(default)]
    pub cross_team: bool,
}

/// Story 4.1, Q8 addendum (AD-10, AD-28): an open notice, not tied to a
/// run, as `GET /api/v1/notices` lists it. `title` and `body` are the
/// app's words; `detail` is untrusted data (the config check's finding,
/// redacted), marked by `detail_untrusted`, shown as text only and never
/// an instruction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeDto {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub detail: String,
    pub detail_untrusted: bool,
    pub created_at: String,
}

/// Story 4.2 (AD-9, AD-14): `GET /api/v1/budgets`: every configured cap's
/// meter and every 80% alert, in the company currency, from the same sums
/// the writer checks reservations with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BudgetsDto {
    pub caps: Vec<BudgetLineDto>,
    pub alerts: Vec<BudgetAlertDto>,
    /// Story 5.2: the budget week the server is in now, named by its first
    /// day (`YYYY-MM-DD`, in the company's timezone and `week_start`): the
    /// `period` of every current `*_week` line. A page picks its weekly
    /// figures by this name and never works out a week itself.
    pub week: String,
    /// Story 5.6: the company's spend this week, with or without a cap.
    pub company_week: CompanyWeekDto,
    /// Story 5.6: the open Budget ask of the company's weekly cap, while
    /// that cap is still the one that stopped the run.
    pub company_ask: Option<CompanyAskDto>,
}

/// Story 5.6: the company's spend in the current week, by the sums the
/// writer checks a company cap with (runs, the Assistant and model checks);
/// `unchecked` as in [`BudgetLineDto`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CompanyWeekDto {
    pub currency: String,
    #[ts(type = "number")]
    pub settled_micro: i64,
    #[ts(type = "number")]
    pub reserved_micro: i64,
    #[ts(type = "number")]
    pub settled_micro_usd: i64,
    #[ts(type = "number")]
    pub reserved_micro_usd: i64,
    #[ts(type = "number")]
    pub unchecked: i64,
}

/// Story 5.6: the Budget ask that stops the company: its Inbox item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CompanyAskDto {
    pub id: String,
    pub title: String,
    pub body: String,
}

/// Story 5.6 (R11): `GET /api/v1/costs`, the Costs view: settled spend by
/// seat, team, week and run, from the sums `agentic status` prints.
/// `reserved` is every call not settled yet, apart. `week` and `month` are
/// the company's current ones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CostsDto {
    pub currency: String,
    pub week: String,
    pub month: String,
    pub this_week: PeriodCostsDto,
    pub this_month: PeriodCostsDto,
    /// Every week, oldest first, by its first day (`-`: not recorded).
    pub weeks: Vec<SpendLineDto>,
    /// The newest runs, newest first, one with nothing settled included; at
    /// most the server's limit (story 5.38, DR-495). The sums above cover
    /// every run.
    pub runs: Vec<RunCostDto>,
    /// How many runs there are, those in `runs` and the older ones.
    pub runs_total: u32,
    pub reserved: SpendDto,
}

/// One period's settled spend; a key is a seat's or team's id, `-` for the
/// calls that recorded none (last).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PeriodCostsDto {
    pub total: SpendDto,
    pub seats: Vec<SpendLineDto>,
    pub teams: Vec<SpendLineDto>,
    pub sources: Vec<SourceSpendDto>,
}

/// Story 12.25: what one Source used of one paid service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SourceSpendDto {
    pub source: String,
    /// The Account's id.
    pub service: String,
    pub unit: String,
    #[ts(type = "number")]
    pub units: i64,
    /// What it cost, the excess included.
    pub spend: SpendDto,
    /// The part of it above what was reserved, per currency.
    pub excess: Vec<AmountDto>,
    #[ts(type = "number")]
    pub excess_micro_usd: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SpendLineDto {
    pub key: String,
    pub spend: SpendDto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunCostDto {
    pub id: String,
    pub workflow: String,
    pub status: String,
    pub created_at: String,
    pub spend: SpendDto,
}

/// The sum of a group of calls. `company` holds one amount per company
/// currency the calls were recorded in (never converted); `unknown` says a
/// call has no company amount. `local`: every call ran on this Mac.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SpendDto {
    pub company: Vec<AmountDto>,
    pub unknown: bool,
    #[ts(type = "number")]
    pub usd_micro: i64,
    #[ts(type = "number")]
    pub input_tokens: i64,
    #[ts(type = "number")]
    pub output_tokens: i64,
    #[ts(type = "number | null")]
    pub millis: Option<i64>,
    pub calls: u32,
    /// Those of `calls` that were a paid service's, which have no tokens.
    pub service_calls: u32,
    pub local: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AmountDto {
    pub currency: String,
    #[ts(type = "number")]
    pub micro: i64,
}

/// Story 4.32 (AD-39): `GET /api/v1/sources/{id}/status`, one Local
/// Repository Source's drop folder: how many files a load would take now,
/// the held files (by sha256), the hidden `.loaded-<sha256>` files a crash
/// during a cleanup left, and the last load. File names are untrusted and
/// are not given here (a load's Failure item names them).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceStatusDto {
    pub source: String,
    pub files_waiting: u32,
    /// Files over the Source's bytes a load: never taken as they are, so
    /// not waiting (story 4.32, review round 1).
    pub too_large: u32,
    pub held: Vec<String>,
    pub leftovers: Vec<String>,
    pub last_load: Option<LastLoadDto>,
}

/// Story 4.32: a Source's last load run and its counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastLoadDto {
    pub run_id: String,
    pub status: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub loaded: u32,
    pub skipped: u32,
    pub failed: u32,
    /// `null`: not known, as for a load that broke off.
    pub left: Option<u32>,
    /// Story 12.2: the budget that left pages ("Stopped at the 5-page
    /// budget"); `null` when none did, and for a load of files, whose lines
    /// name each file left.
    pub stopped: Option<String>,
    /// Story 12.1: what it did to its table; `null` for a load of files.
    pub rows: Option<LoadRowsDto>,
}

/// Story 12.1: the rows of a load whose items are pages.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadRowsDto {
    pub new: u32,
    pub changed: u32,
    pub unchanged: u32,
    pub duplicate: u32,
    pub rejected: u32,
}

/// Story 12.1 (AD-39): one Source of `GET /api/v1/sources`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceDto {
    pub id: String,
    pub connector: String,
    pub owner_seat: String,
    /// The table it writes, if it writes one.
    pub table: Option<String>,
    pub terms_checked: Option<String>,
    pub last_load: Option<LastLoadDto>,
}

/// Story 12.1 (AD-39): what a load of the Source would take now from the
/// first of the `named` pages it asks for. Nothing was stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceTestDto {
    pub page: SourceTestPageDto,
    pub named: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceTestPageDto {
    pub url: String,
    /// `read`, `skipped` or `failed`.
    pub outcome: String,
    pub why: Option<String>,
    /// The first rows, each as JSON text. A website wrote them: show them
    /// as text only.
    pub rows: Vec<String>,
    pub total: u32,
    /// The first rows left out, in words that hold no value.
    pub rejected: Vec<String>,
}

/// One cap's meter: `scope` is the scope's id (`run`, `seat_week`, …),
/// `key` the seat, workflow or run it applies to (empty for the company),
/// `period` its week, month or run; amounts in company micro-units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BudgetLineDto {
    pub scope: String,
    pub key: String,
    pub period: String,
    pub currency: String,
    // Story 5.2: the UI reads these as JSON numbers (micro-units of a
    // company currency stay far below 2^53), so ts-rs says `number`.
    #[ts(type = "number")]
    pub settled_micro: i64,
    #[ts(type = "number")]
    pub reserved_micro: i64,
    #[ts(type = "number")]
    pub cap_micro: i64,
    /// Ledger rows in the scope that cannot be checked against the cap
    /// (another currency, or no company amount); non-zero means every
    /// reservation there is refused.
    #[ts(type = "number")]
    pub unchecked: i64,
}

/// One 80% alert, recorded once per scope, key, period and cap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BudgetAlertDto {
    pub scope: String,
    pub key: String,
    pub period: String,
    pub currency: String,
    #[ts(type = "number")]
    pub spend_micro: i64,
    #[ts(type = "number")]
    pub cap_micro: i64,
    pub created_at: String,
}

/// One step of a run, in its order (`seq`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepDto {
    pub id: String,
    pub run_id: String,
    pub step_key: String,
    pub seq: i64,
    pub status: String,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub finished_at: Option<String>,
}

/// `GET /api/v1/runs/{id}`: the run and its steps in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunDetailDto {
    pub run: RunDto,
    pub steps: Vec<StepDto>,
}

/// One event of the stream: a monotonic `seq` from 1 per launch, its
/// `kind` (`run.updated`, `step.updated`, `resync`, ...) and its data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventDto {
    pub seq: u64,
    pub kind: String,
    #[serde(default)]
    pub data: serde_json::Value,
}

/// The kind of the event that tells a client it missed events beyond the
/// held window: re-read run status, then follow the stream.
pub const EVENT_RESYNC: &str = "resync";
/// A run's status or times changed.
pub const EVENT_RUN_UPDATED: &str = "run.updated";
/// A step's status or times changed.
pub const EVENT_STEP_UPDATED: &str = "step.updated";

/// Story 3.4 (AD-28): an Inbox item changed (made `open`, or `resolved`).
/// Its data is [`InboxUpdatedDto`]: the item's id and status, nothing else
/// (never its payload, title, body, decision, note or run; owner condition
/// 4).
pub const EVENT_INBOX_UPDATED: &str = "inbox.updated";

/// The data of an [`EVENT_INBOX_UPDATED`] event: exactly the item's id and
/// status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InboxUpdatedDto {
    pub id: String,
    pub status: String,
}

/// One Inbox item (`GET /api/v1/inbox`, the open items; story 3.4, AD-28):
/// its kind (`review`, `question`, `failure`, ...), status (`open` or
/// `resolved`), run and step run, taint, the engine's words, a Review's
/// `maxReturns`, and once resolved the decision, who resolved it in words
/// ("You (Reviewer)") and when. Never a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxItemDto {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub run_id: String,
    /// Story 4.33a: `None` on a person's re-proposal's Proposal item, which
    /// no step made.
    #[serde(default)]
    pub step_run_id: Option<String>,
    pub taint: bool,
    pub title: String,
    pub body: String,
    pub created_at: String,
    #[serde(default)]
    pub max_returns: Option<u32>,
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub resolved_by: Option<String>,
    #[serde(default)]
    pub resolved_at: Option<String>,
    /// Story 3.10 (D11): the choices a Question offers (`split_input`,
    /// `use_fallback`; empty: none), and once answered the one chosen.
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default)]
    pub choice: Option<String>,
    /// Story 3.11 (AD-28 as amended, plan D13): `runCancelled` once a
    /// person's stop closed the item; story 4.30: `reviewRefused` once a
    /// person closed the Review item a refused review left behind. It can
    /// never be decided then.
    #[serde(default)]
    pub closed: Option<String>,
}

/// `GET /api/v1/inbox/{id}`: the item, its payload's text (the producing
/// attempt's output; model text, rendered only through the sanitising
/// renderer) and, once resolved, the note a return or an answer carried.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxItemDetailDto {
    pub item: InboxItemDto,
    #[serde(default)]
    pub payload: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    /// Story 4.26 (AD-42 *Escalation to a person*): on a Review item an AI
    /// review escalated to, every AI return of its gate, oldest first;
    /// empty on any other item. Each note is untrusted model text: shown
    /// as data only, fenced and escaped, never as an instruction.
    #[serde(default)]
    pub review_notes: Vec<ReviewNoteDto>,
    /// Story 4.8 (UX "Approval payload"): on an Approval item, the
    /// external-effect call it holds; `None` on any other item.
    #[serde(default)]
    pub approval: Option<ApprovalPayloadDto>,
    /// Story 4.33a (AD-10, DR-368): on a Proposal item, its card; `None`
    /// on any other item.
    #[serde(default)]
    pub proposal: Option<ProposalCardDto>,
}

/// Story 4.33a (MUST-FIX (b); AD-10): model text as the API hands it out:
/// its words, its label and `untrusted: true`, shown as data only, never
/// as an instruction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UntrustedTextDto {
    pub text: String,
    pub label: String,
    pub untrusted: bool,
}

/// Story 4.33a: one thing a Proposal cites, with the taint it has
/// (`true`: tainted, named so on the card).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalSourceDto {
    pub kind: String,
    pub id: String,
    pub taint: bool,
}

/// Story 4.33a (AD-10, AD-15, AD-28): a Proposal's card: its class
/// (`ordinary` or `tainted_origin`, from its creator), its sources, its
/// summary and patches as untrusted text, and the snapshot it was pinned
/// to. A card is shown only with its Proposal record (DR-368).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalCardDto {
    pub id: String,
    pub class: String,
    pub privilege_widening: bool,
    pub summary: UntrustedTextDto,
    pub patches: UntrustedTextDto,
    pub sources: Vec<ProposalSourceDto>,
    #[serde(default)]
    pub estimate_micro: Option<i64>,
    pub snapshot_hash: String,
    #[serde(default)]
    pub predecessor_id: Option<String>,
    pub created_at: String,
    /// Story 4.33b: what a person may do with it now, by name: `apply`,
    /// `dismiss`, `repropose`, `own_edit` and `undo` (a tainted-origin
    /// Proposal offers only `dismiss` and `own_edit`).
    #[serde(default)]
    pub actions: Vec<String>,
    /// Story 4.33b: the History entry its apply made, once applied.
    #[serde(default)]
    pub applied_history_id: Option<String>,
    /// Story 4.33b: the `undo` History entry naming that entry, once undone.
    #[serde(default)]
    pub undone_history_id: Option<String>,
}

/// Story 4.33b (AD-16, AD-28): what an apply or an Undo of a Proposal would
/// write, shown before the person confirms: the diff (model text in it, so
/// untrusted) and the engine's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ApplyPreviewDto {
    pub diff: UntrustedTextDto,
    pub words: String,
    /// Story 4.17 (AD-15): each privilege widening the write makes, one
    /// sentence each; it names config ids and values a model may have
    /// written, so untrusted. Empty when it widens nothing.
    #[serde(default)]
    pub widenings: Vec<UntrustedTextDto>,
}

/// Story 4.33b: an applied Proposal: its item, itself and the History entry
/// the apply made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalAppliedDto {
    pub item_id: String,
    pub proposal_id: String,
    pub history_id: String,
}

/// Story 4.33b: an undone apply: the new `undo` History entry and the entry
/// it undid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalUndoneDto {
    pub item_id: String,
    pub proposal_id: String,
    pub history_id: String,
    pub undone_entry_id: String,
}

/// Story 4.33b ("Start my own edit from this"): a Proposal's patches as an
/// unsaved edit to start from (untrusted text, no Proposal id), and words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnEditDto {
    pub patches: UntrustedTextDto,
    pub tainted_origin: bool,
    pub words: String,
}

/// Story 4.33b: `POST /api/v1/inbox/{id}/undo-apply`'s body: empty on the
/// first call, the confirm token on the second. `Debug` never shows it.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UndoApplyBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_token: Option<String>,
}

impl std::fmt::Debug for UndoApplyBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UndoApplyBody")
            .field(
                "confirm_token",
                &self.confirm_token.as_ref().map(|_| "<token>"),
            )
            .finish()
    }
}

/// Story 4.18a (AD-15, AD-16): `POST /api/v1/config/reload`'s body: `{}`
/// on the first call, the confirm token on the second (only when the
/// change widens). `Debug` never shows the token.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReloadBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_token: Option<String>,
    /// Story 4.18c (owner, 2026-12-17): on the second call, the id of each
    /// Source the change sets to `cleanup: delete`, typed by the person;
    /// such a Reload is refused without them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub typed_source_ids: Vec<String>,
}

impl std::fmt::Debug for ReloadBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReloadBody")
            .field(
                "confirm_token",
                &self.confirm_token.as_ref().map(|_| "<token>"),
            )
            .field("typed_source_ids", &self.typed_source_ids)
            .finish()
    }
}

/// Epic org-seats-ui story 11 (AD-15, AD-38): an opened import, for a
/// person to review before they apply it. `id` is the recorded import
/// Proposal, none when `errors` says why it cannot be applied. `shown` is
/// the plan's fingerprint, sent back on both calls of the apply. Every
/// string that came from the import is untrusted text, redacted, with its
/// hidden characters written out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportReviewDto {
    pub id: Option<String>,
    pub source: UntrustedTextDto,
    pub shown: String,
    /// What it adds, as counts: "adds 2 tools and 1 schedule".
    pub summary: String,
    pub files: Vec<ImportFileDto>,
    pub sections: Vec<ImportSectionDto>,
    pub instructions: Vec<ImportTextDto>,
    pub errors: Vec<UntrustedTextDto>,
}

/// One file of an import: `new` (`diff` is its whole text), `changed` (its
/// diff) or `unchanged`. An import with errors has no text of a new file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportFileDto {
    pub path: UntrustedTextDto,
    pub change: String,
    pub diff: Option<UntrustedTextDto>,
}

/// One kind of thing an import brings; never without a line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportSectionDto {
    pub key: String,
    pub heading: String,
    pub lines: Vec<UntrustedTextDto>,
}

/// One instruction text written outside the project, in full: its file and
/// what it is there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportTextDto {
    pub file: UntrustedTextDto,
    pub what: String,
    pub text: UntrustedTextDto,
}

/// Story 4.11b: `POST /api/v1/imports/{id}/apply`'s body: no token on the
/// first call, the confirm token on the second. `Debug` never shows it.
/// `shown`, on both: the fingerprint of the review the person read.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ImportApplyBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_token: Option<String>,
}

impl std::fmt::Debug for ImportApplyBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportApplyBody")
            .field("shown", &self.shown)
            .field(
                "confirm_token",
                &self.confirm_token.as_ref().map(|_| "<token>"),
            )
            .finish()
    }
}

/// Story 4.11b: one import Proposal as `GET /api/v1/imports` lists it: its
/// id, when it was recorded, where its files came from (a name from
/// outside the app: untrusted), the files it holds and whether it was
/// applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportProposalDto {
    pub id: String,
    pub created_at: String,
    pub source: UntrustedTextDto,
    pub files: Vec<String>,
    pub applied: bool,
    /// Round 1: set (the words, naming the id) when the record fails its
    /// checks; its source and files are then not listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreadable: Option<String>,
}

/// Story 4.11b: an import applied: its History entries, the seed files
/// copied into the runtime folder and the schedules paused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportAppliedDto {
    pub id: String,
    pub history_ids: Vec<String>,
    pub seed_files: Vec<String>,
    /// Story 4.38: every schedule and event trigger of the imported and
    /// the outside workflows and Sources the apply names that is
    /// `paused:owner` once it ran: those this apply paused and any paused
    /// before it (by an earlier attempt, by the owner, or new and not
    /// resumed yet).
    pub paused_schedules: Vec<String>,
}

/// Story 4.18a: a Reload taken in: the approved grant set's new version,
/// why it was written (`reload`, or `first_load` when none existed) and the
/// `outside_edit` History entries it recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigReloadedDto {
    pub version: u32,
    pub reason: String,
    pub history_ids: Vec<String>,
}

/// Story 4.18a: `GET /api/v1/config/hold`: whether the project is held
/// (something on disk grants more than a person approved on this Mac),
/// whether it is a first load (no approved set yet), each widening's
/// sentence (untrusted: config text may carry model text), the files that
/// differ from the approved set, and the words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigHoldDto {
    pub held: bool,
    pub first_load: bool,
    pub widenings: Vec<UntrustedTextDto>,
    pub changed_files: Vec<String>,
    pub words: String,
}

/// Story 5.33 (AD-7): `GET /api/v1/config/updates`: the project's config
/// files from an earlier version of the app, as data: the page words it.
/// `files` can be updated; while `blocked` is not empty none can be
/// accepted, and `shown` is empty; `no_path` are too old for any update.
/// `partial`: an earlier update already wrote some of the project's files.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigUpdateDto {
    #[ts(type = "number")]
    pub to: i64,
    pub files: Vec<ConfigUpdateFileDto>,
    pub blocked: Vec<ConfigUpdateBlockedDto>,
    pub no_path: Vec<ConfigUpdateNoPathDto>,
    pub shown: Vec<ConfigUpdateShownDto>,
    pub partial: bool,
}

/// One file to update: its version now, its diff (untrusted: the file's own
/// text) and what the person is told of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigUpdateFileDto {
    pub file: String,
    #[ts(type = "number")]
    pub from: i64,
    pub diff: UntrustedTextDto,
    pub notes: Vec<ConfigUpdateNoteDto>,
}

/// One note of a file's update. Hosts, entries and seats are text from the
/// project's files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ConfigUpdateNoteDto {
    Gains { hosts: Vec<String> },
    Dropped { entry: String, why: String },
    DroppedNotHost { holds: String },
    SeatNotUpdated { seat: String, hosts: Vec<String> },
    ReachedNoSeat { hosts: Vec<String> },
}

/// A file a person must fix before any file is updated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigUpdateBlockedDto {
    pub file: String,
    pub why: ConfigUpdateBlockedWhyDto,
}

/// Why a file is blocked: a value that looks like a key (never shown), a
/// link (`link` is the file or the folder it is in), an `allowed_hosts` that
/// is no list, or another reason in words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ConfigUpdateBlockedWhyDto {
    Secret,
    Link { link: String },
    HostsNotAList { holds: String },
    Other { reason: String },
}

/// A file too old for any update, and its version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigUpdateNoPathDto {
    pub file: String,
    #[ts(type = "number")]
    pub from: i64,
}

/// One file the update was worked out from, as it was then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ConfigUpdateShownDto {
    pub file: String,
    pub sha256: String,
}

/// Story 5.33 (AD-15): `POST /api/v1/config/update`'s body: what the page
/// showed, and on the second call the confirm token. `Debug` never shows
/// the token.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfigUpdateBody {
    pub shown: Vec<ConfigUpdateShownDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_token: Option<String>,
}

impl std::fmt::Debug for ConfigUpdateBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigUpdateBody")
            .field("shown", &self.shown)
            .field(
                "confirm_token",
                &self.confirm_token.as_ref().map(|_| "<token>"),
            )
            .finish()
    }
}

/// Story 5.33: the files an accepted update wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigUpdatedDto {
    pub files: Vec<String>,
}

/// Story 5.33: a `config-changed` or `config-invalid` refusal's `details`:
/// the files it is about. Nothing was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigUpdateChangedDto {
    pub files: Vec<String>,
}

/// Story 5.33: an `update-not-finished` refusal's `details`: the file that
/// could not be written and why, and each file not put back, the first that
/// could not be first. With `left` empty every file is as it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigUpdateUnfinishedDto {
    pub file: String,
    pub cause: ConfigUpdateCauseDto,
    pub left: Vec<ConfigUpdateLeftDto>,
}

/// Why a write did not go through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum ConfigUpdateCauseDto {
    DiskFull,
    NoPermission,
    ReadOnly,
    /// The file was saved while the update ran.
    Changed,
    /// History could not record it.
    History,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigUpdateLeftDto {
    pub file: String,
    pub why: ConfigUpdateLeftWhyDto,
}

/// Why a file was not put back: somebody saved it meanwhile, the write was
/// refused, or putting back stopped at `at` before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ConfigUpdateLeftWhyDto {
    SavedSince,
    Refused { cause: ConfigUpdateCauseDto },
    StoppedAt { at: String },
}

/// Story 4.33a: `POST /api/v1/inbox/{id}/repropose`'s answer: the new
/// Proposal and its Inbox item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReproposedDto {
    pub proposal_id: String,
    pub item_id: String,
}

/// Story 4.8 (AD-10, AD-15; EXPERIENCE "Approval payload"): the call an
/// Approval item holds: the tool, its host (`None` when its manifest names
/// none), the arguments exactly as the model sent them (untrusted: shown as
/// data only, fenced and escaped, read-only), their size in bytes, the
/// first element of their first top-level array (`None` when none), and
/// `held`, `approved`, `denied`, `running`, `done` or `returned`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalPayloadDto {
    pub tool: String,
    #[serde(default)]
    pub host: Option<String>,
    pub arguments_json: String,
    pub size_bytes: i64,
    #[serde(default)]
    pub first_record: Option<String>,
    pub status: String,
}

/// Story 4.26: one AI reviewer's return shown on an escalated Review item:
/// its return number, the attempt it returned, `return` or `unclear`, its
/// note (untrusted model text; none on an unclear one) and an unclear
/// reply's code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewNoteDto {
    pub return_no: i64,
    pub attempt: i64,
    pub verdict: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
}

/// `POST /api/v1/inbox/{id}/resolve`: the decision (`approve`, `return`,
/// `reject`, `answer`, `dismiss`, and since story 4.3 a Budget ask's
/// `leave_stopped` and `raise_once`), the note a return or an answer needs
/// (optional on a Question that offers choices, story 3.10), its `choice`,
/// for approving a tainted Review the item's id typed back
/// (`confirmItemId`, owner condition 2), and Raise once's new cap
/// (`raiseToMicro`, company-currency micro-units) with, on its second call,
/// the single-use token the server sent on the asking session's WebSocket
/// (`confirmToken`). `Debug` never shows the token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolveBody {
    pub decision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_item_id: Option<String>,
    /// Story 3.10 (D11): a Question's typed choice, one it offers; required
    /// on a Question that offers choices, refused on anything else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
    /// Story 4.3: the cap Raise once raises to, for the breach's scope and
    /// period only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raise_to_micro: Option<i64>,
    /// Story 4.31 (DR-327): Raise once's amount typed a second time, on
    /// both calls; it must equal `raiseToMicro`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retyped_raise_to_micro: Option<i64>,
    /// Story 4.3: Raise once's confirmation, on its second call only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_token: Option<String>,
}

impl std::fmt::Debug for ResolveBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolveBody")
            .field("decision", &self.decision)
            .field("note", &self.note.as_ref().map(|_| "<note>"))
            .field("confirm_item_id", &self.confirm_item_id)
            .field("choice", &self.choice)
            .field("raise_to_micro", &self.raise_to_micro)
            .field("retyped_raise_to_micro", &self.retyped_raise_to_micro)
            .field(
                "confirm_token",
                &self.confirm_token.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// Story 4.3: Raise once's first call was accepted: the server sent its
/// confirm token on the asking session's live WebSocket; nothing was
/// written. The same request with the token, before `expiresAt`, records
/// the raise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfirmIssuedDto {
    pub request_id: String,
    pub expires_at: String,
    /// Owner answer Q3 (2026-12-12): how far the raise reaches, to show the
    /// person before they confirm (a week or month cap: all runs of the seat
    /// or workflow until the period's last day, named).
    pub words: String,
    /// Story 4.33b: an apply's or an Undo's diff, shown before confirming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<ApplyPreviewDto>,
    /// Story 5.20 (story 4.18c's contract, as data): the Source ids a
    /// Reload sets to `cleanup: delete`, each to be typed by the person and
    /// sent back as `typedSourceIds` on call 2. Omitted when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ids_to_type: Option<Vec<String>>,
}

/// Story 4.3: the private `confirm.token` frame's data, sent on one
/// session's own WebSocket only (never in the shared event log). `Debug`
/// never shows the token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfirmTokenDto {
    pub request_id: String,
    pub item_id: String,
    pub token: String,
    pub expires_at: String,
}

impl std::fmt::Debug for ConfirmTokenDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfirmTokenDto")
            .field("request_id", &self.request_id)
            .field("item_id", &self.item_id)
            .field("token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// Story 4.3: the private frame's kind.
pub const FRAME_CONFIRM_TOKEN: &str = "confirm.token";

/// A resolve's answer: the resolved item and its run as they are after the
/// server applied the decision. `applied` is `false` when the decision was
/// recorded and the engine's apply of it failed (story 3.4, review R2): the
/// decision stands, and the run waits for story 3.9's resume.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolutionDto {
    pub item: InboxItemDto,
    pub run: RunDto,
    pub applied: bool,
}

/// `POST /api/v1/session`: the launch code from the URL fragment. `Debug`
/// never shows the code.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SessionBody {
    pub code: String,
}

impl std::fmt::Debug for SessionBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionBody { code: <redacted> }")
    }
}

/// `POST /api/v1/pair`: the pairing code printed on the serve terminal.
/// `Debug` never shows the code.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PairBody {
    pub code: String,
}

/// `GET /api/v1/org` (story 5.1): the company's name and its teams, for the
/// shell's toolbar, its sidebar's Teams list and the Org route. Nothing
/// secret and no seat instruction is in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OrgDto {
    pub company: String,
    pub teams: Vec<TeamDto>,
    /// Story 5.2: the seats the org chart draws.
    pub seats: Vec<SeatDto>,
    /// Story 5.8: the hats, in file order; the chart draws one card for each
    /// beside the seat that wears it.
    pub hats: Vec<HatDto>,
    /// Story 5.8: the CEO goals still running, oldest first.
    pub goals: Vec<GoalDto>,
    /// Story 5.8: the guidance notes not expired, oldest first.
    pub guidance: Vec<GuidanceDto>,
    /// Story 5.8: the sha256 of `company.yaml` as read here; an edit of a
    /// goal or a note carries it back.
    pub company_sha256: String,
}

/// One hat of [`OrgDto`] (story 5.8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HatDto {
    pub id: String,
    pub name: String,
    /// The Human seat that wears it; `null` when the config leaves it open.
    pub seat: Option<String>,
}

/// One CEO goal of [`OrgDto`] (story 5.8; R7): the owner's words, the team
/// it is for (`null`: the whole company), and the number, period and last
/// day it has, if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GoalDto {
    pub id: String,
    /// "Goal G1".
    pub label: String,
    pub text: String,
    pub team: Option<String>,
    pub target: Option<String>,
    /// `week`, `month`, `quarter` or `year`.
    pub period: Option<String>,
    /// `YYYY-MM-DD`.
    pub ends: Option<String>,
}

/// One guidance note of [`OrgDto`] (story 5.8; R8), on a team or a seat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GuidanceDto {
    pub id: String,
    /// "Note N1".
    pub label: String,
    pub text: String,
    pub team: Option<String>,
    pub seat: Option<String>,
    /// The company's days it has left, today included; `null` never expires.
    pub days_left: Option<u32>,
}

/// One seat of [`OrgDto`] (story 5.2), as its file declares it: who it is,
/// its team and the seat it reports to, whether a person fills it, the
/// model it runs on (never a key; the Account is named by its id), its
/// avatar tint (one of DESIGN.md's) and the ids of the workflow steps whose
/// `seat` is this seat, which is how a `step.updated` event (it carries a
/// step key) finds its seat. No instruction text, path or secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SeatDto {
    pub id: String,
    pub name: String,
    pub role: String,
    pub team: String,
    pub reports_to: Option<String>,
    pub human: bool,
    pub account: Option<String>,
    pub model: Option<String>,
    pub tint: Option<String>,
    pub step_keys: Vec<String>,
}

/// One team of [`OrgDto`]: its id and name, what it says it does, the team
/// it sits under (if any) and how many seats belong to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TeamDto {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub parent: Option<String>,
    pub seat_count: u32,
}

impl std::fmt::Debug for PairBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairBody { code: <redacted> }")
    }
}

/// Story 5.3: `GET /api/v1/seats/{id}`, what the seat sheet shows and edits:
/// the seat as its file declares it (no model or tool detail: those are later
/// stories), the file's name and the sha256 of its bytes (an edit carries it
/// back, so a file changed since is refused, never overwritten), what the
/// seat also receives and the drop-folder Sources it owns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SeatSheetDto {
    pub id: String,
    pub name: String,
    pub role: String,
    pub team: String,
    pub team_name: String,
    pub reports_to: Option<String>,
    pub description: Option<String>,
    pub goal: Option<String>,
    pub backstory: Option<String>,
    /// The avatar's tint, when the file names one.
    pub tint: Option<String>,
    /// The seat file's Markdown body.
    pub instructions: String,
    /// The seat file, project-relative (`seats/<id>.md`).
    pub file: String,
    pub sha256: String,
    pub also_receives: Vec<ReceivedDto>,
    pub drop_sources: Vec<DropSourceDto>,
}

/// One thing a seat's prompt also carries (`goal`, `backstory`, and since
/// story 5.8 `ceo-goal` and `guidance`; memory notes come later).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReceivedDto {
    pub kind: String,
    pub label: String,
    pub text: String,
}

/// A Local Repository Source the seat owns: its id, its name and what a
/// load does with a dropped file afterwards (`archive`, `delete`, `keep`).
/// The files waiting come from `GET /api/v1/sources/{id}/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DropSourceDto {
    pub id: String,
    pub name: String,
    pub cleanup: String,
}

/// Story 5.3: `POST /api/v1/config/edit`'s body: one field of one seat, its
/// new text and the sha256 of the seat file the sheet was read at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ConfigEditBody {
    pub seat: String,
    pub field: String,
    pub value: String,
    pub before_sha256: String,
}

/// Story 5.8: `POST /api/v1/config/goal`'s body. No `id` adds `goal`, an
/// `id` replaces that goal with it, and a `goal` of `null` removes it. The
/// route refuses a body without the `goal` key, so leaving it out removes
/// nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct GoalEditBody {
    pub id: Option<String>,
    pub goal: Option<GoalValueDto>,
    /// The sha256 of `company.yaml` the edit was made on.
    pub before_sha256: String,
}

/// What a CEO goal says ([`GoalEditBody`]); only `text` is needed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct GoalValueDto {
    pub text: String,
    pub team: Option<String>,
    pub target: Option<String>,
    pub period: Option<String>,
    pub ends: Option<String>,
}

/// Story 5.8: `POST /api/v1/config/guidance`'s body, as [`GoalEditBody`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct GuidanceEditBody {
    pub id: Option<String>,
    pub note: Option<GuidanceValueDto>,
    /// The sha256 of `company.yaml` the edit was made on.
    pub before_sha256: String,
}

/// What a guidance note says ([`GuidanceEditBody`]): its text, exactly one
/// of a team and a seat, and how many of the company's days it lasts (1 to
/// 3650; `null` never expires).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct GuidanceValueDto {
    pub text: String,
    pub team: Option<String>,
    pub seat: Option<String>,
    pub expires_in_days: Option<i32>,
}

/// Story 5.3: `POST /api/v1/config/undo`'s body: `{}` undoes the last edit
/// of this run of the app; `{entryId}` undoes that History entry (the
/// latest of its file). Story 5.10: the second call of one that widens
/// carries the confirm token, which `Debug` never shows.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct UndoBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub confirm_token: Option<String>,
}

impl std::fmt::Debug for UndoBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UndoBody")
            .field("entry_id", &self.entry_id)
            .field(
                "confirm_token",
                &self.confirm_token.as_ref().map(|_| "<token>"),
            )
            .finish()
    }
}

/// Story 5.10: `POST /api/v1/config/redo`'s body: `{}`, or the confirm
/// token of a redo that widens. `Debug` never shows it.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct RedoBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub confirm_token: Option<String>,
}

impl std::fmt::Debug for RedoBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedoBody")
            .field(
                "confirm_token",
                &self.confirm_token.as_ref().map(|_| "<token>"),
            )
            .finish()
    }
}

/// Story 5.3: `POST /api/v1/config/restore`'s body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct RestoreBody {
    pub entry_id: String,
}

/// One History entry as Settings › History shows it. The diff is text from
/// the project's files, so it is untrusted data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HistoryEntryDto {
    pub id: String,
    #[ts(type = "number")]
    pub seq: i64,
    pub at: String,
    /// "You" for the owner's own hat; otherwise the actor's words.
    pub who: String,
    pub file: String,
    /// `edit`, `undo`, `restore`, `outside_edit`, `migration`, `create` or
    /// `removal`.
    pub kind: String,
    pub ref_entry: Option<String>,
    pub diff: UntrustedTextDto,
    /// The latest entry of its file, of a kind an Undo can take back.
    pub can_undo: bool,
    /// An older entry of its file, of a kind a Restore can write back.
    pub can_restore: bool,
}

/// Epic org-seats-ui story 7: a run a person started in the app's own
/// window, as Settings › History shows it beside the config changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AppStartDto {
    pub run_id: String,
    pub workflow: String,
    pub at: String,
    /// As [`HistoryEntryDto::who`].
    pub who: String,
}

/// `GET /api/v1/config/history`: every entry, and every run started from
/// the app, each newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HistoryDto {
    pub entries: Vec<HistoryEntryDto>,
    pub starts: Vec<AppStartDto>,
}

/// `POST /api/v1/config/edit`'s answer: the entry written, the new hash of
/// the file and the field's name for the toast.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EditedDto {
    pub entry: HistoryEntryDto,
    pub sha256: String,
    pub label: String,
}

/// The answer of an undo, a redo or a restore: the new entry and what it
/// acted on, by the field's name when it was one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UndoneDto {
    pub entry: HistoryEntryDto,
    pub label: String,
}

/// `GET /api/v1/config/outside`: whether a config file changed outside the
/// app (`changed`, with each file and a diff since the app's last write), a
/// file on disk does not load (`invalid`, with each problem), or neither
/// (`clean`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OutsideDto {
    pub state: String,
    pub files: Vec<String>,
    pub words: String,
    pub diff: Option<UntrustedTextDto>,
    pub problems: Vec<ProblemDto>,
}

/// One error a config file has: `file:line`, what is wrong and the fix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProblemDto {
    pub file: String,
    pub line: u32,
    pub message: String,
    pub fix: String,
}

/// Story 5.5a: `GET /api/v1/accounts`, the Models & Costs › Accounts page.
/// `defaultModel` (`<Account's name> › <model>`) and `pricesUpdated` (the
/// price file's own date) are the open project's; `problem` says why this
/// Mac's Accounts cannot be shown beside the local servers' cards. `migrate`
/// (story 5.5b) is there while the open project has an old Accounts file to
/// move to this Mac, or a backup of one to put back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountsDto {
    pub cards: Vec<AccountCardDto>,
    pub default_model: Option<String>,
    pub prices_updated: Option<String>,
    pub problem: Option<String>,
    pub migrate: Option<MigrateOfferDto>,
}

/// Story 5.5b: what the page offers for the open project's old Accounts
/// file: to move it (`rollback` false), or to put it back from its backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MigrateOfferDto {
    pub words: String,
    pub rollback: bool,
}

/// One Account card. `key` is the masked key only (never more than its last
/// four characters); `host` the host its calls go to; `state` one of
/// `ready`, `checking` (a keyless server the person added, which was not
/// asked yet: `GET /api/v1/accounts/{id}/health` asks it and answers this
/// card; story 5.24), `no-model`, `not-running`, `key-missing`,
/// `key-refused`, `not-confirmed` (nobody confirmed where its calls go, or a
/// change of it did not finish; story 5.5b), `unfinished`, `not-in-file` (its
/// record is live and the Accounts file no longer holds it) and `unknown`,
/// with `words` when there is something to say and `action` what the card's
/// button does about it. `baseUrl` is the address its entry names, and
/// `canChange` whether its provider or address can be changed here; beside
/// `unfinished` it says that where its calls go can be confirmed again.
/// `builtIn` marks LM Studio's and Ollama's own cards, which no Account of
/// the file stands behind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountCardDto {
    pub id: String,
    pub provider: String,
    pub name: String,
    pub on_this_mac: bool,
    pub host: String,
    pub key: Option<String>,
    pub state: String,
    pub words: Option<String>,
    pub models: Vec<String>,
    pub used_by: Vec<AccountUseDto>,
    pub action: Option<String>,
    pub base_url: Option<String>,
    pub can_change: bool,
    pub built_in: bool,
}

/// One place that names an Account, and what to do there before the
/// Account can be removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountUseDto {
    pub place: String,
    pub fix: String,
}

/// Story 5.5a: `POST /api/v1/accounts/add`'s body. The first call describes
/// the Account and holds no key; the second repeats it with the confirm
/// token and the key. No `Debug`: it holds the key and the token.
#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct AddAccountBody {
    pub id: String,
    pub provider: String,
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub base_url: Option<String>,
    pub no_key: bool,
    #[serde(default)]
    #[ts(optional)]
    pub confirm_token: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub key: Option<String>,
    /// The Account's id, typed by the person beside the token.
    #[serde(default)]
    #[ts(optional)]
    pub typed_id: Option<String>,
    /// Whether the key is checked with the provider first (yes when absent).
    /// The token confirms it too: both calls say the same.
    #[serde(default)]
    #[ts(optional)]
    pub check_key: Option<bool>,
    /// The person's yes to a key without its provider's usual beginning.
    #[serde(default)]
    #[ts(optional)]
    pub key_looks_wrong_ok: Option<bool>,
}

/// Story 5.5a: `POST /api/v1/accounts/remove`'s body: the Account and
/// whether its key stays, then the same with the confirm token, the typed
/// id and an explicit yes. No `Debug`: it holds the token.
#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct RemoveAccountBody {
    pub id: String,
    pub keep_key: bool,
    #[serde(default)]
    #[ts(optional)]
    pub confirm_token: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub typed_id: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub yes: Option<bool>,
}

/// Story 5.21: `POST /api/v1/accounts/replace-key`'s body: the Account whose
/// key is replaced, then the same with the confirm token, the typed id, an
/// explicit yes and the new key. No `Debug`: it holds the key and the token.
#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ReplaceKeyBody {
    pub id: String,
    /// Whether the key is checked with the provider first (yes when absent).
    /// The token confirms it too: both calls say the same.
    #[serde(default)]
    #[ts(optional)]
    pub check_key: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub confirm_token: Option<String>,
    /// The Account's id, typed by the person beside the token.
    #[serde(default)]
    #[ts(optional)]
    pub typed_id: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub yes: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub key: Option<String>,
    /// The person's yes to a key without its provider's usual beginning.
    #[serde(default)]
    #[ts(optional)]
    pub key_looks_wrong_ok: Option<bool>,
}

/// Story 5.5b: `POST /api/v1/accounts/change`'s body: the Account, and the
/// provider and address its calls go to from now on. With neither it is
/// confirmed at the destination an unfinished change names, else at the one
/// its entry names; with `noKey`, which types no key, always at the one its
/// entry names. The second call repeats it with the confirm token, the
/// typed id, an explicit yes and, when one is asked for, the new key. No
/// `Debug`: it holds the key and the token.
#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ChangeAccountBody {
    pub id: String,
    #[serde(default)]
    #[ts(optional)]
    pub provider: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub base_url: Option<String>,
    /// Confirms a server on this Mac that takes no key.
    pub no_key: bool,
    /// Whether the key is checked with the provider first (yes when absent).
    /// The token confirms it too: both calls say the same.
    #[serde(default)]
    #[ts(optional)]
    pub check_key: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub confirm_token: Option<String>,
    /// The Account's id, typed by the person beside the token.
    #[serde(default)]
    #[ts(optional)]
    pub typed_id: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub yes: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub key: Option<String>,
    /// The person's yes to a key without its provider's usual beginning.
    #[serde(default)]
    #[ts(optional)]
    pub key_looks_wrong_ok: Option<bool>,
}

/// Story 5.5b: `POST /api/v1/accounts/migrate`'s body: move the open
/// project's old Accounts file to this Mac (`renames` for each id this Mac
/// already holds elsewhere), or put it back from its backup (`rollback`).
/// The second call repeats it with the confirm token, every id the first
/// answer named in `typed`, in that order, and an explicit yes. It names no
/// project: only the open one is ever moved. No `Debug`: it holds the token.
#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct MigrateAccountsBody {
    pub renames: Vec<RenameAccountBody>,
    pub rollback: bool,
    #[serde(default)]
    #[ts(optional)]
    pub confirm_token: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub typed_ids: Option<Vec<String>>,
    #[serde(default)]
    #[ts(optional)]
    pub yes: Option<bool>,
}

/// One Account of the old file under a new id.
#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct RenameAccountBody {
    pub old: String,
    pub new: String,
}

/// Story 5.5b: one Account of the old file and what moving it does.
/// `outcome` is `present` (this Mac holds it already), `carried-over` (with
/// the confirmation this project's record holds) or `unconfirmed` (no key is
/// used until a person confirms it); `newId` the id it gets here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MigrateEntryDto {
    pub id: String,
    pub new_id: Option<String>,
    pub destination: String,
    pub outcome: String,
    pub words: String,
}

/// Story 5.5a: the first call of an add, a remove, a key replacement, a
/// change or a migrate was accepted: nothing was written, and the confirm
/// token was sent on the asking session's socket. `sentence` is what the
/// person confirms. An add, a replacement and a change also say where the
/// Account's calls go (`hostWords`), an add which key it asks for (`key`:
/// `new`, `same-as-stored`, `reused` or `none`), and a change (story 5.5b)
/// where they went and will go (`from`, `to`) with `key` `new`, `kept` or
/// `none`. A migrate lists what happens to each Account (`entries`) and what
/// is typed to confirm it (`typed`). `finish` is there, and true, when
/// a removal confirmed before is only ended: the token alone does it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountIssuedDto {
    pub request_id: String,
    pub expires_at: String,
    pub sentence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub finish: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub host_words: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub entries: Option<Vec<MigrateEntryDto>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub typed: Option<Vec<String>>,
}

/// Story 5.5a: an Account was added, removed, changed or moved here (5.5b),
/// or its key replaced (story 5.21): what was done, its History
/// entry, the models its server listed when the key was checked, and how
/// that check ended (an HTTP status, `no_answer` or `skipped`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountDoneDto {
    pub id: String,
    pub words: String,
    pub entry_id: Option<String>,
    pub models: Vec<String>,
    pub key_check: Option<String>,
}

/// Story 5.4 (EXPERIENCE "Account › Model picker"): `GET
/// /api/v1/seats/{id}/models`, the seat sheet's Brain section: the model the
/// seat runs on (`source`: `seat`, `company-default` or none), its fallbacks,
/// what resolution warns about, the words of an Account whose destination
/// nobody has approved (`review`), and every model of every Account on this
/// Mac. A Human seat has no groups. `beforeSha256` is the seat file's hash,
/// which a pick carries back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModelPickerDto {
    pub seat: String,
    pub seat_name: String,
    pub role: String,
    pub human: bool,
    pub before_sha256: String,
    pub current: Option<ModelRowDto>,
    pub current_label: Option<String>,
    pub source: Option<String>,
    pub fallback: Vec<FallbackDto>,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
    pub review: Option<String>,
    pub groups: Vec<ModelGroupDto>,
}

/// One fallback of a seat, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FallbackDto {
    pub account: String,
    pub model: String,
    pub label: String,
}

/// One Account's models in the picker. `words` says why there is no row;
/// `typed`: a model id may be typed here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModelGroupDto {
    pub account: String,
    pub label: String,
    pub on_this_mac: bool,
    pub words: Option<String>,
    pub typed: bool,
    pub rows: Vec<ModelRowDto>,
}

/// One model of the picker; never disabled, its `warnings` say what to
/// know. `testCost` is what "Test this model" costs at most, in words, or
/// `testBlocked` says why it cannot be tested.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModelRowDto {
    pub account: String,
    pub model: String,
    pub recommended: Option<String>,
    pub cost: String,
    pub chips: Vec<ModelChipDto>,
    pub files: Option<String>,
    pub warnings: Vec<String>,
    pub test_cost: Option<String>,
    pub test_blocked: Option<String>,
}

/// One capability that holds: `mark` is `known`, or `tested` only from a
/// passed probe; `source` says where it comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModelChipDto {
    pub kind: String,
    pub words: String,
    pub mark: String,
    pub source: String,
}

/// One Account › Model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ModelRefDto {
    pub account: String,
    pub model: String,
}

/// Story 5.4: `POST /api/v1/seats/{id}/model`'s body: the slot (`model` or
/// `fallback`), the choice (`null` removes the first fallback; the route
/// refuses a body without it), the seat file's hash as it was read and, only
/// on the second call of a pick that widens, the confirm token. `Debug`
/// never shows the token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct SetModelBody {
    pub slot: String,
    pub choice: Option<ModelRefDto>,
    pub before_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub confirm_token: Option<String>,
}

impl std::fmt::Debug for SetModelBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetModelBody")
            .field("slot", &self.slot)
            .field("choice", &self.choice)
            .field("before_sha256", &self.before_sha256)
            .field(
                "confirm_token",
                &self.confirm_token.as_ref().map(|_| "<token>"),
            )
            .finish()
    }
}

/// A pick that was saved, and the words of an Account whose destination
/// nobody has approved yet, if the seat now uses one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModelSetDto {
    pub edited: EditedDto,
    pub review: Option<String>,
}

/// Story 5.9: one change of what a seat can touch or spend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
#[ts(export)]
pub enum SeatChangeDto {
    /// A capability on or off, by its id. `provider`: the built-in one
    /// without it, else the Account that runs it.
    Capability {
        capability: String,
        on: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        provider: Option<String>,
    },
    /// A tool the seat's file names (a connector's, or one no capability
    /// gives).
    Tool {
        tool: String,
        on: bool,
    },
    /// An allowed host.
    Host {
        host: String,
        on: bool,
    },
    /// `per_run`, `scheduled_per_run`, `per_week` or `per_month`, in
    /// company-currency micro-units; `null` (never left out) removes it.
    Cap {
        cap: String,
        #[serde(deserialize_with = "present")]
        #[ts(type = "number | null")]
        micro: Option<i64>,
    },
    /// What reaching one of the seat's own caps does.
    OnBreach {
        stop: bool,
    },
    /// Story 5.17: links the folder at `path` (`~/…` or project-relative),
    /// read only.
    LinkFolder {
        path: String,
    },
    /// Whether the seat may write in a linked folder.
    FolderAccess {
        folder: String,
        write: bool,
    },
    /// Takes a folder off the seat. No file is touched.
    UnlinkFolder {
        folder: String,
    },
    /// Plain text for a model that cannot read a file itself.
    TextFallback {
        on: bool,
    },
    /// One of the project's skills attached or detached.
    Skill {
        skill: String,
        on: bool,
    },
    /// A saved link; one address is saved once.
    AddLink {
        title: String,
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        group: Option<String>,
    },
    RemoveLink {
        url: String,
    },
    /// A kept reference file on the seat's list or off it. The copy stays.
    Reference {
        file: String,
        on: bool,
    },
}

/// An `Option` whose field must be there.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    Option::deserialize(d)
}

/// Story 5.9: `POST /api/v1/seats/{id}/access`'s body: the changes, applied
/// together or not at all, the seat file's hash as it was read and, only on
/// the second call of changes that widen, the one confirm token for them
/// all. `Debug` never shows the token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct SetAccessBody {
    pub changes: Vec<SeatChangeDto>,
    pub before_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub confirm_token: Option<String>,
}

impl std::fmt::Debug for SetAccessBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetAccessBody")
            .field("changes", &self.changes)
            .field("before_sha256", &self.before_sha256)
            .field(
                "confirm_token",
                &self.confirm_token.as_ref().map(|_| "<token>"),
            )
            .finish()
    }
}

/// Story 5.10: one change of the org chart, one config edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
#[ts(export)]
pub enum OrgChangeDto {
    /// A seat from the role template `role`. No `model`: the company's
    /// default, or the role's own when there is none.
    CreateSeat {
        name: String,
        role: String,
        team: String,
        reports_to: Option<String>,
        model: Option<ModelRefDto>,
    },
    /// A second seat with this one's file, under another name.
    DuplicateSeat { seat: String },
    /// `under`: reports to that seat, on its team. `team`: on that team,
    /// reporting to no seat.
    MoveSeat {
        seat: String,
        under: Option<String>,
        team: Option<String>,
    },
    /// Deletes the seat's file while it still has the hash it was read at.
    RemoveSeat { seat: String, before_sha256: String },
    AddTeam {
        name: String,
        parent: Option<String>,
    },
    /// Only an empty team.
    RemoveTeam { team: String },
}

/// Story 5.10: `POST /api/v1/org/change`'s body: the change and, only on the
/// second call of one that is confirmed, its token. `Debug` never shows the
/// token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct OrgChangeBody {
    pub change: OrgChangeDto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub confirm_token: Option<String>,
}

impl std::fmt::Debug for OrgChangeBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrgChangeBody")
            .field("change", &self.change)
            .field(
                "confirm_token",
                &self.confirm_token.as_ref().map(|_| "<token>"),
            )
            .finish()
    }
}

/// Story 5.10: an org change's answer. `node` is the chart node it made
/// (`seat:<id>`, `team:<id>`), if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OrgChangedDto {
    pub edited: EditedDto,
    pub node: Option<String>,
}

/// Story 5.10: one role template as the add-seat popover lists it: what it
/// brings, in words, and the model a new seat of it runs on (`modelFrom`
/// says whose choice that is). A Human seat has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RoleDto {
    pub id: String,
    pub name: String,
    pub human: bool,
    pub capabilities: Vec<String>,
    pub model: Option<String>,
    pub model_from: Option<String>,
}

/// Story 5.10: `GET /api/v1/roles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RolesDto {
    pub roles: Vec<RoleDto>,
}

/// Story 5.10: `GET /api/v1/seats/{id}/removal`: what still uses the seat
/// (nothing is removed while anything does) and its file's hash, which the
/// removal carries back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SeatRemovalDto {
    pub seat: String,
    pub name: String,
    pub uses: Vec<String>,
    pub before_sha256: String,
}

/// Story 5.9: `GET /api/v1/seats/{id}/access`: what the seat has, what it
/// can be given, its budget, and the core's computation of what it can
/// touch. A person's seat has no tools.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SeatAccessDto {
    pub seat: String,
    pub seat_name: String,
    pub human: bool,
    /// The seat file's hash, for the next change.
    pub before_sha256: String,
    pub groups: Vec<ToolGroupDto>,
    pub library: Vec<LibraryRowDto>,
    /// The seat's allowed hosts, as its file has them.
    pub hosts: Vec<String>,
    pub budget: SeatBudgetDto,
    pub touch: SeatTouchDto,
    pub card: SeatCardDto,
}

/// Story 5.17: the rest of the seat's card: its capabilities, linked
/// folders, skills, reference files and saved links. Empty for a person.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SeatCardDto {
    pub capabilities: Vec<CapabilityChipDto>,
    pub folders: Vec<SeatFolderDto>,
    pub text_fallback: bool,
    /// The hosts its models' calls go to, off this Mac.
    pub leaves_to: Vec<String>,
    /// Every skill of the project, the attached ones first.
    pub skills: Vec<SkillCardDto>,
    pub references: Vec<ReferenceFileDto>,
    pub links: Vec<SeatLinkDto>,
    /// The budget is still what the seat's role template brings.
    pub budget_is_template: bool,
}

/// One capability, on or off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CapabilityChipDto {
    pub id: String,
    pub name: String,
    pub on: bool,
    /// The Account that runs it; none for the built-in provider.
    pub provider: Option<String>,
    /// What it lets the seat do.
    pub lets: String,
    /// Who can run it, the built-in one first; empty when nobody else can.
    pub providers: Vec<ProviderChoiceDto>,
}

/// One provider of a capability. `account`: none for the built-in one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProviderChoiceDto {
    pub account: Option<String>,
    pub name: String,
    pub price: String,
    pub current: bool,
}

/// A linked folder, its files counted by name only. No count, and `problem`,
/// when it cannot be listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SeatFolderDto {
    pub id: String,
    pub path: String,
    pub write: bool,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub files: Option<u32>,
    pub badges: Vec<FileBadgeDto>,
    pub problem: Option<String>,
}

/// The files of one extension, and how the seat's model gets them: `native`,
/// `text`, `text-layer` or `no`, with the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileBadgeDto {
    pub ext: String,
    pub files: u32,
    pub reads: String,
    pub reason: Option<String>,
}

/// One skill of the project, and whether the seat has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SkillCardDto {
    pub id: String,
    pub name: String,
    pub description: String,
    pub references: u32,
    pub asks: Vec<SkillAskDto>,
    pub attached: bool,
}

/// A tool a skill says it uses. Attaching the skill never gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SkillAskDto {
    pub tool: String,
    pub granted: bool,
}

/// A reference file on the seat's list; no `size` when its copy is gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReferenceFileDto {
    pub file: String,
    pub note: Option<String>,
    #[ts(type = "number | null")]
    pub size: Option<u64>,
}

/// A saved link, and whether the seat may open pages on its host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SeatLinkDto {
    pub title: String,
    pub url: String,
    pub group: Option<String>,
    pub host: String,
    pub allowed: bool,
    /// Whether allowing `host` would open the link: readers open named hosts
    /// on the web's usual ports alone.
    pub can_allow: bool,
}

/// Story 5.17: the answer of `POST /api/v1/seats/{id}/reference/{name}`: the
/// copy the app keeps. The seat's list has it once a `reference` change does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct KeptFileDto {
    pub file: String,
    #[ts(type = "number")]
    pub size: u64,
}

/// Story 5.17: `POST /api/v1/seats/{id}/links`'s body: links, one a line,
/// for the drop folder of a Source the seat owns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct PasteLinksBody {
    pub source: String,
    pub text: String,
}

/// The list that was written, and the hosts in it the seat may not open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PastedLinksDto {
    pub file: String,
    pub links: u32,
    pub not_allowed: Vec<String>,
    /// The hosts of links that allowing the host would not open.
    pub cannot_open: Vec<String>,
}

/// `built-in`, `connectors` or `readers`, with the seat's tools in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ToolGroupDto {
    pub id: String,
    pub name: String,
    pub chips: Vec<ToolChipDto>,
}

/// One tool the seat has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ToolChipDto {
    pub id: String,
    pub name: String,
    /// `read`, `local-write` or `external-effect`.
    pub class: String,
    /// The hosts it reaches for this seat.
    pub hosts: Vec<String>,
    /// Where it comes from, and what goes with it when it is removed.
    pub note: String,
    /// The change that removes it; none when something else gives it.
    pub remove: Option<SeatChangeDto>,
}

/// One row of the Tools library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LibraryRowDto {
    pub id: String,
    /// The group its chips go to.
    pub group: String,
    pub name: String,
    pub words: String,
    pub class: String,
    /// A paid provider's price of one call, when a call costs anything.
    pub price: Option<String>,
    /// The name of the button that confirms it.
    pub action: String,
    pub change: SeatChangeDto,
}

/// A seat's budget, in company-currency micro-units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SeatBudgetDto {
    pub currency: String,
    #[ts(type = "number | null")]
    pub per_run: Option<i64>,
    #[ts(type = "number | null")]
    pub scheduled_per_run: Option<i64>,
    #[ts(type = "number | null")]
    pub per_week: Option<i64>,
    #[ts(type = "number | null")]
    pub per_month: Option<i64>,
    pub stop_on_breach: bool,
}

/// "What this seat can touch", computed by the core.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SeatTouchDto {
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub sends_out: Vec<SendDto>,
    /// The files that go to a model off this Mac.
    pub leaves: Vec<LeaveDto>,
    pub never: Vec<String>,
    /// What the computation cannot see, said beside it.
    pub note: Option<String>,
    pub summary: String,
}

/// A destination, and what goes there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SendDto {
    pub host: String,
    pub what: String,
}

/// Files a model off this Mac is given, in words, and where they go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LeaveDto {
    pub files: String,
    pub host: String,
}

/// Story 5.4: `POST /api/v1/seats/{id}/test-model`'s body: the model and the
/// cost the person was shown, word for word; another cost now is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct TestModelBody {
    pub account: String,
    pub model: String,
    pub cost: String,
}

/// What "Test this model" found: a line for each part, one sentence, and
/// what else to say. Never the model's own text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModelTestedDto {
    pub passed: bool,
    pub lines: Vec<String>,
    pub sentence: String,
    pub notes: Vec<String>,
}

/// Story 5.16 (AD-32): a project was opened in the running server; its data
/// is empty, and a client reads `GET /api/v1/status` again.
pub const EVENT_PROJECT_UPDATED: &str = "project.updated";

/// Story 5.16 (AD-32): `GET /api/v1/status`, whether a project is open.
/// `project` is `open`, `not-open` (a folder is served and holds no project
/// that can be opened) or `none` (no folder is served). `step` is the
/// first-run wizard's step to show, if any; `refusal` says why a folder that
/// is not open cannot be made a project. Story 5.19: `decision` is what a
/// person can settle to open a project that stays closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProjectStatusDto {
    pub project: String,
    pub folder: Option<String>,
    pub refusal: Option<String>,
    pub step: Option<u8>,
    pub decision: Option<ProjectDecisionDto>,
}

/// Story 5.19 (AD-32): why a project stays closed until a person decides.
/// `mac` and `since` name another Mac's marker (none when it cannot be
/// read); `folder` is the recorded folder, or the original of a copy;
/// `recorded_id` and `found_id` are the id this Mac recorded and the one in
/// `company.yaml` now; `waiting` is the action already chosen for an earlier
/// reason, carried out together with this one. `shown` names all of it, and the file it was read
/// from: a decision carries it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProjectDecisionDto {
    pub kind: ProjectDecisionKindDto,
    pub mac: Option<String>,
    pub since: Option<String>,
    pub folder: Option<String>,
    pub recorded_id: Option<String>,
    pub found_id: Option<String>,
    pub actions: Vec<ProjectActionDto>,
    pub waiting: Option<ProjectActionDto>,
    pub shown: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum ProjectDecisionKindDto {
    AnotherMac,
    DiskAway,
    IdChanged,
    Copy,
}

/// What a person can decide on a [`ProjectDecisionDto`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum ProjectActionDto {
    OpenHere,
    ConfirmMove,
    KeepState,
    TreatAsNew,
}

/// Story 5.19: `POST /api/v1/project/decide`; `confirm_token` on the second
/// call only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ProjectDecideBody {
    pub action: ProjectActionDto,
    pub shown: String,
    #[serde(default)]
    #[ts(optional)]
    pub confirm_token: Option<String>,
}

/// Story 5.19: `/api/v1/project/ignore`, whether git could take the open
/// project's marker in, so the open report offers its `.gitignore` line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProjectIgnoreDto {
    pub offer: bool,
}

/// Story 5.16: `GET /api/v1/wizard`, what the wizard's step shows: the file
/// step 1 creates, this Mac's timezone and its region's currency when known
/// (for the owner to change), the currencies step 1 takes, and what is built
/// in without a key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct WizardDto {
    pub step: Option<u8>,
    pub company_file: String,
    pub timezone: Option<String>,
    pub currency: Option<String>,
    pub currencies: Vec<String>,
    pub built_in: Vec<BuiltInDto>,
}

/// One built-in capability of [`WizardDto`]: `state` is `ready` or
/// `starting`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BuiltInDto {
    pub name: String,
    pub provider: String,
    pub state: String,
}

/// Story 5.16: `POST /api/v1/wizard/company`, the wizard's first step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct CreateCompanyBody {
    pub name: String,
    pub timezone: String,
    pub currency: String,
}

/// Story 5.16: `POST /api/v1/wizard/complete`, a later step done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct WizardStepBody {
    pub step: u8,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_envelope_leaves_out_absent_fields() {
        let e = ApiError::new("not-found", "No such route.");
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            serde_json::json!({"code": "not-found", "message": "No such route."})
        );
        let e = e.with_fix("Check the path.");
        assert_eq!(
            serde_json::to_value(&e).unwrap()["fix"],
            serde_json::json!("Check the path.")
        );
    }

    #[test]
    fn dtos_are_camel_case() {
        let s = StepDto {
            id: "s".into(),
            run_id: "r".into(),
            step_key: "k".into(),
            seq: 1,
            status: "queued".into(),
            started_at: None,
            finished_at: None,
        };
        let v = serde_json::to_value(&s).unwrap();
        assert!(v.get("runId").is_some() && v.get("stepKey").is_some());
    }
}
