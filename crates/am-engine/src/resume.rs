//! Crash resume after kill -9 (epic 3 story 9; AD-8, AD-9, AD-10, AD-16,
//! AD-19, AD-20, AD-27; owner answers 2026-12-01: Q1 to Q6 as recommended).
//!
//! [`resume_run`] takes an interrupted run (unfinished, not queued, and not
//! just waiting at an open gate) on a plan built from the snapshot it
//! pinned, and goes on from its journal, never from memory:
//!
//! - checks: the run's own workflow, its pinned config hash and Accounts
//!   file; anything else is refused in words and nothing is written;
//! - as `System(resume)`: each open model call is marked lost (settled at
//!   its reservation, Q1); each issued tool call is closed by AD-8's rule
//!   (a `table_write` or `write_document` whose write never committed (story
//!   3.20) stays to be written once at
//!   its own place; any other is finished `failed`, "interrupted by a
//!   restart", an untrusted result the model reads); one record names every
//!   lost call and its amounts;
//! - a gate decision a person recorded and the engine never applied is
//!   applied (DR-147);
//! - the same drive loop goes on. The attempt a kill left `running` stays
//!   that row (never back to `queued`): its prompt is re-assembled at its
//!   journaled start and checked part by part against `prompt_parts`
//!   (DR-159); its conversation is rebuilt from the journaled replies and
//!   tool results, its taint raised by theirs (P4); its in-flight turn is
//!   sent again once, as a retry of the same turn on the same link (Q2); a
//!   lost try uses no turn and counts against no tries, and the wall clock
//!   left is the cap minus the time the attempt ran before the kill (Q4).
//!
//! Nothing settled is sent again, no finished tool call runs again and no
//! finished step starts again. No money cap is checked (epic 4).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use am_domain::redaction::shown_model;
use am_domain::{
    Actor, InboxKind, Message, Part, QuestionChoice, Role, StepStatus, Taint, ToolCall, ToolRunner,
    TrustedInput, UntrustedData,
};
use am_store::{
    CallPurpose, CallRow, LeftReason, NewPromptPart, PromptPartRow, Reader, StepRow, Store,
    StoreError, ToolCallRow, TryKind, UntrustedText, WriteCommand,
};
use tokio_util::sync::CancellationToken;

use crate::prompt::{self, Slots};
use crate::run::{
    Attempt, CommitProbe, Commits, FirstTry, HandOff, MAX_TRIES, ModelLink, Progress, Run,
    RunError, RunOutcome, RunPlan, StepEnd, Tooling, check_prices, check_writes, compile_schemas,
    engine, links_of, tooling_for,
};
use crate::toolgate::is_store_finished;

/// The result an interrupted tool call (not a `table_write`) is finished
/// with: untrusted words the model reads (AD-8: it never runs again).
const INTERRUPTED: &str =
    "The tool call was interrupted by a restart and was not run again; it gave no result.";

/// How a resume ended: the run's outcome, the id of the record it
/// committed and the calls it marked lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resumed {
    pub outcome: RunOutcome,
    pub resume_id: String,
    pub lost: Vec<String>,
}

fn resumer() -> Actor {
    Actor::System {
        component: "resume".into(),
    }
}

/// Resumes the interrupted run `run_id` on `plan` (built from the snapshot
/// the run pinned) with the shipped tools; see the module docs.
pub async fn resume_run(
    store: &Store,
    run_id: &str,
    plan: &RunPlan,
    cancel: CancellationToken,
    by: Actor,
) -> Result<Resumed, RunError> {
    let commits = Commits::new(None);
    let tooling = tooling_for(store, plan, None, &commits)?;
    resume_on(store, run_id, plan, cancel, by, tooling, commits).await
}

/// Tests only: [`resume_run`] with a test runner's tools and a probe called
/// after each journal commit (see [`crate::run::CommitProbe`]). Shipped code
/// never names it (`cargo xtask seam-guard`).
pub async fn resume_run_probed(
    store: &Store,
    run_id: &str,
    plan: &RunPlan,
    cancel: CancellationToken,
    by: Actor,
    tools: Option<Arc<dyn ToolRunner>>,
    probe: CommitProbe,
) -> Result<Resumed, RunError> {
    let commits = Commits::new(Some(probe));
    let tooling = tooling_for(store, plan, tools, &commits)?;
    resume_on(store, run_id, plan, cancel, by, tooling, commits).await
}

/// The time between two journal timestamps (zero when either is missing
/// or the clock went back).
pub(crate) fn between(from: Option<&str>, to: Option<&str>) -> Duration {
    let parse = |t: Option<&str>| t.and_then(|t| t.parse::<jiff::Timestamp>().ok());
    match (parse(from), parse(to)) {
        (Some(from), Some(to)) => {
            let ms = to.as_millisecond() - from.as_millisecond();
            Duration::from_millis(u64::try_from(ms).unwrap_or(0))
        }
        _ => Duration::ZERO,
    }
}

/// The wall-clock time an attempt used before a resume (story 3.9, Q4;
/// story 3.10, review round 1, C3 and C5): from its start to its last
/// journal write, less the time it was down (from its last write before
/// each earlier resume's ask to that ask) and the time it waited for a
/// person to answer its overflow's Question (from the Question to the
/// answer, or to its last write while unanswered). The intervals are merged
/// first, so a kill during the wait is not subtracted twice, and clipped to
/// the attempt's span; the time it ran after the answer is counted.
pub(crate) fn used_time(
    started: &str,
    last: Option<&str>,
    writes: &[String],
    asks: &[String],
    waits: &[(String, Option<String>)],
) -> Duration {
    let ms = |t: &str| {
        t.parse::<jiff::Timestamp>()
            .ok()
            .map(|t| t.as_millisecond())
    };
    let (Some(from), Some(to)) = (ms(started), last.and_then(ms)) else {
        return Duration::ZERO;
    };
    if to <= from {
        return Duration::ZERO;
    }
    let mut dead: Vec<(i64, i64)> = Vec::new();
    for ask in asks.iter().filter(|a| a.as_str() > started) {
        if let (Some(before), Some(a)) = (
            writes.iter().filter(|w| *w < ask).max().and_then(|w| ms(w)),
            ms(ask),
        ) {
            dead.push((before, a));
        }
    }
    for (asked, answered) in waits {
        if let Some(a) = ms(asked) {
            dead.push((a, answered.as_deref().and_then(ms).unwrap_or(to)));
        }
    }
    let mut clipped: Vec<(i64, i64)> = dead
        .into_iter()
        .map(|(a, b)| (a.max(from), b.min(to)))
        .filter(|(a, b)| b > a)
        .collect();
    clipped.sort_unstable();
    let mut down = 0i64;
    let mut current: Option<(i64, i64)> = None;
    for (a, b) in clipped {
        match current {
            Some((ca, cb)) if a <= cb => current = Some((ca, cb.max(b))),
            Some((ca, cb)) => {
                down += cb - ca;
                current = Some((a, b));
            }
            None => current = Some((a, b)),
        }
    }
    if let Some((ca, cb)) = current {
        down += cb - ca;
    }
    Duration::from_millis(u64::try_from(to - from - down).unwrap_or(0))
}

async fn resume_on(
    store: &Store,
    run_id: &str,
    plan: &RunPlan,
    cancel: CancellationToken,
    by: Actor,
    tooling: Tooling,
    commits: Arc<Commits>,
) -> Result<Resumed, RunError> {
    // Review round 2, R2 (owner Q3): spending again is a person's decision;
    // nothing else resumes a run.
    if !matches!(by, Actor::Human { .. }) {
        return Err(RunError::NotContinuable(format!(
            "only a person resumes a run, because going on with it may spend again (`agentic resume`); {} cannot, and nothing was changed",
            by.describe()
        )));
    }
    if plan.steps.is_empty() {
        return Err(RunError::NoSteps(plan.workflow.clone()));
    }
    check_writes(plan)?;
    check_prices(plan)?;
    let schemas = compile_schemas(plan)?;
    let reader = store.reader()?;
    let Some(run) = reader.run(run_id)? else {
        return Err(RunError::NotContinuable(format!(
            "there is no run {run_id} in this project, so there is nothing to resume"
        )));
    };
    if run.finished_at.is_some()
        || matches!(run.status.as_str(), "succeeded" | "failed" | "cancelled")
    {
        return Err(RunError::NotContinuable(format!(
            "run {run_id} has finished ({}), so there is nothing to resume",
            run.status
        )));
    }
    if run.status == "queued" {
        return Err(RunError::NotContinuable(format!(
            "run {run_id} is queued: it never started, and it starts when its workflow's active run ends; nothing was changed"
        )));
    }
    if plan.workflow != run.workflow {
        return Err(RunError::NotContinuable(format!(
            "run {run_id} is a run of the workflow `{}`, and the plan given is for `{}`; nothing was changed",
            run.workflow, plan.workflow
        )));
    }
    // AD-16: only on the snapshot the run pinned.
    if run.config_hash.as_deref() != Some(plan.config_hash.as_str()) {
        return Err(RunError::ConfigChanged {
            pinned: run.config_hash.unwrap_or_else(|| "no snapshot".into()),
            now: plan.config_hash.clone(),
        });
    }
    // AD-15 *Key use* (DR-092): only on the Accounts file the run pinned.
    crate::run::same_accounts_file(&reader, &run, plan)?;
    if !reader.interrupted_runs()?.iter().any(|r| r.id == run_id) {
        return Err(RunError::NotContinuable(format!(
            "run {run_id} was not interrupted: it waits for a person at an open Inbox item, and it goes on when that item is decided; nothing was changed"
        )));
    }
    let steps = reader.steps(run_id)?;
    // Q4: the wall clock each attempt left running had used, from its
    // start to its last journal write (read before this resume writes).
    // Review round 2, R4: an earlier resume's down-time (from the
    // attempt's last write before that resume to the resume's start) is
    // not counted either.
    let asks = reader.resume_asks(run_id)?;
    let items = reader.inbox_items(run_id)?;
    // Story 4.3: an attempt let go on by a Raise once waited for the
    // person from its breach to the answer; that time is not counted.
    let breaches = reader.budget_breaches(run_id)?;
    let mut used = BTreeMap::new();
    for s in steps
        .iter()
        .filter(|s| s.status == StepStatus::Running.as_str())
    {
        let last = reader.last_write_of(&s.id)?;
        let writes = reader.write_times_of(&s.id)?;
        // Story 3.10 (row 32): the time the attempt waited for a person to
        // answer its overflow's Question is not counted either.
        let waits: Vec<(String, Option<String>)> = items
            .iter()
            .filter(|i| {
                i.step_run_id.as_deref() == Some(s.id.as_str())
                    && i.kind == InboxKind::Question
                    && !i.choices.is_empty()
            })
            .map(|q| (q.created_at.clone(), q.resolved_at.clone()))
            .chain(breaches.iter().filter(|b| b.step_run_id == s.id).map(|b| {
                let answered = items
                    .iter()
                    .find(|i| i.id == b.item_id)
                    .and_then(|i| i.resolved_at.clone());
                (b.created_at.clone(), answered)
            }))
            // Story 4.8, review round 1 (H1): nor the time it waited for a
            // person to approve or deny its external-effect call.
            .chain(
                items
                    .iter()
                    .filter(|i| {
                        i.step_run_id.as_deref() == Some(s.id.as_str())
                            && i.kind == InboxKind::Approval
                    })
                    .map(|a| (a.created_at.clone(), a.resolved_at.clone())),
            )
            .collect();
        // Story 4.23: measured from the start's writer-clock time, the
        // clock every other time here is written on (`started_at` is now
        // the engine's instant, AD-27 *Today line*).
        let Some(started) = reader.start_write_of(&s.id)? else {
            used.insert(s.id.clone(), Duration::ZERO);
            continue;
        };
        used.insert(
            s.id.clone(),
            used_time(&started, last.as_deref(), &writes, &asks, &waits),
        );
    }
    let calls = reader.calls_for_run(run_id)?;
    let open: Vec<String> = calls
        .iter()
        .filter(|c| !c.settled)
        .map(|c| c.id.clone())
        .collect();
    // Review round 2, R7: the record names only the calls this resume
    // marks lost (those the restart cut off).
    let lost = open.clone();
    let mut issued: Vec<(bool, ToolCallRow)> = Vec::new();
    for s in &steps {
        let running = s.status == StepStatus::Running.as_str();
        for t in reader.tool_calls(&s.id)? {
            if t.status == "issued" {
                issued.push((running, t));
            }
        }
    }
    // DR-147: a gate a person decided and the engine never applied; story
    // 3.10 (D9): or an overflow's Question a person answered and the engine
    // never applied.
    let mut decided = None;
    for s in steps
        .iter()
        .filter(|s| s.status == StepStatus::Running.as_str())
    {
        for i in items
            .iter()
            .filter(|i| i.step_run_id.as_deref() == Some(s.id.as_str()) && i.status == "resolved")
        {
            let unapplied = match i.kind {
                InboxKind::Review => true,
                InboxKind::Question if !i.choices.is_empty() => reader
                    .overflow_for_item(&i.id)?
                    .is_some_and(|o| o.applied_at.is_none()),
                _ => false,
            };
            if unapplied && decided.is_none() {
                decided = Some(i.id.clone());
            }
        }
    }
    // Story 3.16: or a person's decision on a held hand-off's Review item.
    if decided.is_none() {
        decided = crate::review::unapplied_item(&reader, run_id)?;
    }
    let run_uuid = uuid::Uuid::parse_str(run_id)
        .map_err(|e| StoreError::Invalid(format!("the run id {run_id} is not a UUID: {e}")))?;

    let exec = commits.exec(store);
    // R2: the person's ask comes first, as the person; the record names
    // them, and an earlier ask marks when that resume began (R4).
    exec(
        by.clone(),
        WriteCommand::Audit {
            action: "run.resume_asked".into(),
            target: run_id.to_string(),
            outcome: "ok".into(),
            hash: None,
            args: BTreeMap::from([("open_calls".into(), open.len().to_string())]),
        },
    )?;
    // Q1 option 1: each open call is lost and settles at its reservation,
    // once (only an open call is marked).
    for call_id in &open {
        exec(
            resumer(),
            WriteCommand::MarkLost {
                call_id: call_id.clone(),
                left: None,
            },
        )?;
    }
    // Story 4.8 (AD-8; RULE-10): an external-effect call approved or begun
    // when its process ended is never run again: it comes back to the
    // person as a Failure item, and its attempt and run fail.
    let mut returned = Vec::new();
    for a in reader
        .tool_approvals(run_id)?
        .into_iter()
        .filter(|a| matches!(a.status.as_str(), "approved" | "running"))
    {
        let key = steps
            .iter()
            .find(|s| s.id == a.step_run_id)
            .map(|s| s.step_key.clone())
            .unwrap_or_default();
        let taint = items
            .iter()
            .find(|i| i.id == a.item_id)
            .map(|i| i.taint)
            .unwrap_or(Taint::Tainted);
        let item = am_store::returned_item(&a, &key, taint);
        let failure = item.id.clone();
        exec(
            resumer(),
            WriteCommand::ReturnApprovedCall {
                item_id: a.item_id.clone(),
                item,
                result: None,
            },
        )?;
        returned.push((a.tool_call_id, key, failure));
    }
    // AD-8: a tool call in flight never runs again. A running attempt's
    // `table_write` or `write_document` (story 3.20), or `propose_change`
    // (story 4.33a, DR-367), stays issued, to be written once at its own
    // place (its write and its finish commit together, so none committed).
    for (running, t) in issued {
        if running && is_store_finished(&t.tool) {
            continue;
        }
        // Story 4.8: a returned call was finished with its return.
        if returned.iter().any(|(id, _, _)| id == &t.id) {
            continue;
        }
        exec(
            resumer(),
            WriteCommand::FinishToolCall {
                tool_call_id: t.id,
                status: "failed".into(),
                result: running.then(|| UntrustedText {
                    text: INTERRUPTED.into(),
                    taint: Taint::Tainted,
                    label: None,
                }),
            },
        )?;
    }
    exec(
        resumer(),
        WriteCommand::RecordResume {
            run_id: run_id.to_string(),
            lost: lost.clone(),
        },
    )?;
    let resume_id = store
        .reader()?
        .resumes(run_id)?
        .last()
        .map(|r| r.id.clone())
        .unwrap_or_default();
    // Story 4.8: a returned call failed its attempt and its run.
    if let Some((_, key, failure)) = returned.into_iter().next() {
        return Ok(Resumed {
            outcome: RunOutcome {
                run_id: run_id.to_string(),
                status: "failed".into(),
                reason: Some(format!(
                    "step `{key}` failed: its approved external-effect call did not finish before Agentic Manager stopped, so it was returned to you and not run again"
                )),
                item: Some(failure),
            },
            resume_id,
            lost,
        });
    }
    let mut progress = Progress::default();
    if let Some(item) = decided {
        let applied = crate::gate::apply_resolution(&store.writer(), &reader, &item)?;
        commits.committed();
        progress.reason = applied.reason;
        progress.item = applied.item;
        if applied.run_failed {
            progress.finishing = Some("failed");
        }
    }
    drop(reader);
    let driven = Run {
        exec: &exec,
        run_id,
        run_uuid,
        plan,
        schemas: &schemas,
        cancel,
        tools: &tooling,
        resuming: Some(used),
        reader: Arc::new(std::sync::Mutex::new(store.reader()?)),
        resumed_by: Some(by),
        branch: false,
    };
    let outcome = driven.drive_to_outcome(progress).await?;
    Ok(Resumed {
        outcome,
        resume_id,
        lost,
    })
}

/// Story 4.23: whether an attempt's journaled prompt (`call_seq` 0) holds
/// a Today line, so its re-assembly on resume includes one.
pub(crate) fn journaled_today(journaled: &[PromptPartRow]) -> bool {
    journaled
        .iter()
        .any(|p| p.call_seq == 0 && p.slot == am_store::PromptSlot::Today)
}

/// Words saying why the prompt re-assembled at an attempt's start is not
/// the one the journal holds for it (DR-159); `None` when it is.
pub(crate) fn prompt_differs(
    assembled: &[NewPromptPart],
    journaled: &[PromptPartRow],
) -> Option<String> {
    if assembled.len() != journaled.len() {
        return Some(format!(
            "its prompt, assembled again from the pinned config at its start, has {} parts, and the journal holds {}; the prompt it was sent cannot be rebuilt, so nothing was sent again",
            assembled.len(),
            journaled.len()
        ));
    }
    for (k, (a, j)) in assembled.iter().zip(journaled).enumerate() {
        let bytes = a.text.as_ref().map_or(0, |t| t.len() as i64);
        if a.slot != j.slot
            || a.kind != j.kind
            || a.label != j.label
            || a.taint != j.taint
            || a.text != j.text
            || bytes != j.bytes
        {
            return Some(format!(
                "its prompt's part {} (`{}`), assembled again from the pinned config at its start, is not the part the journal holds; the prompt it was sent cannot be rebuilt, so nothing was sent again",
                k + 1,
                j.label
            ));
        }
    }
    None
}

/// A resumed attempt's state, rebuilt from the journal.
struct Rebuilt {
    messages: Vec<Message>,
    carry: Taint,
    after_tools: bool,
    /// The last tool turn, whose tool calls did not all finish.
    pending: Option<PendingTurn>,
    first: Option<FirstTry>,
    /// The link the turns go on at, or why it cannot be told (story 12.67).
    at: Result<usize, String>,
    /// A try left for a retry whose run-log line was never written.
    words_due: Option<(String, String)>,
    /// R9: a switch from this link's left try, whose `model.fallback_used`
    /// entry may not have been written before the kill.
    switch_due: Option<(usize, CallRow)>,
    /// Story 3.10: the turn of each served tool turn in `messages` (a pair
    /// of messages each), in order, so an owner's answer goes back where it
    /// was given.
    turns: Vec<i64>,
}

/// A tool turn whose reply committed and whose tool calls did not all
/// finish before the kill.
struct PendingTurn {
    said: Vec<Part>,
    results: Vec<Part>,
    untrusted: bool,
    /// Each call still to make: with its `issued` `table_write` row to
    /// write once, or none (never journaled).
    todo: Vec<(ToolCall, Option<ToolCallRow>)>,
}

/// The tool calls a journaled reply holds.
fn calls_in(json: &str) -> Option<Vec<ToolCall>> {
    let list: Vec<serde_json::Value> = serde_json::from_str(json).ok()?;
    list.iter()
        .map(|v| {
            Some(ToolCall {
                id: v.get("id")?.as_str()?.to_string(),
                name: v.get("name")?.as_str()?.to_string(),
                arguments_json: v.get("arguments_json")?.as_str()?.to_string(),
            })
        })
        .collect()
}

/// The index of the link each try of an attempt was made on (0 when none
/// matches), in `calls`' order. Story 12.49: the journal holds the marker for
/// a model's name that is shaped as a key, and an older row may hold the name
/// itself. Story 12.67: two such names of one Account are told apart by the
/// order of the tries ([`reachable`]); `Err` in words when that is not
/// enough, as another model than the run had is never called.
///
/// `overflow` is the answered overflow's count of calls and its link.
fn links_of_calls(
    links: &[ModelLink],
    calls: &[CallRow],
    overflow: Option<(usize, usize)>,
) -> Vec<Result<usize, String>> {
    let mut from = BTreeSet::from([0]);
    let mut told = Vec::new();
    for (k, call) in calls.iter().enumerate() {
        if let Some((_, link)) = overflow.filter(|(before, _)| *before == k) {
            from = BTreeSet::from([link]);
        }
        let fits: BTreeSet<usize> = (0..links.len())
            .filter(|i| {
                let l = &links[*i];
                Some(l.account.as_str()) == call.account.as_deref()
                    && call
                        .model
                        .as_deref()
                        .is_some_and(|m| m == l.model || m == shown_model(&l.model))
            })
            .collect();
        from = reachable(&from, &fits, call.try_kind.as_ref());
        let one_model = |of: &BTreeSet<usize>| {
            let first = of.first().copied().unwrap_or(0);
            of.iter()
                .all(|i| links[*i].model == links[first].model)
                .then_some(first)
        };
        told.push(one_model(&fits).or_else(|| one_model(&from)).ok_or_else(|| {
            format!(
                "two models of its chain on the Account {} have names that look like keys, and the journal holds neither name, so it cannot be told which of them it was on; nothing was sent. Give the seat real model names, then run it again",
                call.account.as_deref().unwrap_or_default()
            )
        }));
    }
    told
}

/// Of the links that fit a try, those it can have been on after a try on one
/// of `from`: a retry stays on its link, a fallback goes to a later one (a
/// skipped link leaves no row), and a turn's first try stays too, or is back
/// on link 0 when its request holds a file. All that fit when the order says
/// nothing (an older row has no kind) or does not agree.
fn reachable(
    from: &BTreeSet<usize>,
    fits: &BTreeSet<usize>,
    kind: Option<&TryKind>,
) -> BTreeSet<usize> {
    let can = |i: &usize| match kind {
        Some(TryKind::Fallback) => from.first().is_some_and(|f| i > f),
        Some(TryKind::Retry) => from.contains(i),
        Some(TryKind::First) => *i == 0 || from.contains(i),
        None => true,
    };
    let left: BTreeSet<usize> = fits.iter().copied().filter(can).collect();
    if left.is_empty() { fits.clone() } else { left }
}

/// The conversation of the attempt `row` as the journal holds it, after its
/// first user message (re-assembled and checked by the caller, which puts
/// it first): each tool turn's reply and its tool calls' results, in order;
/// and where its turns go on. `Err` in words when the journal cannot give
/// it back.
fn rebuild(
    reader: &Reader,
    row: &StepRow,
    links: &[ModelLink],
) -> Result<Result<Rebuilt, String>, StoreError> {
    let calls = reader.calls_for_step(&row.id)?;
    if calls.iter().any(|c| c.purpose == CallPurpose::Repair) {
        return Ok(Err(
            "its schema repair call was under way, and a repair is not sent again after a restart; nothing was sent".into(),
        ));
    }
    let replies = reader.turn_replies(&row.id)?;
    let tools = reader.tool_calls(&row.id)?;
    let mut carry = row.taint;
    let mut messages = Vec::new();
    let served: Vec<&CallRow> = calls
        .iter()
        .filter(|c| c.settled && c.status != "lost" && c.left_reason.is_none())
        .collect();
    let mut next_tool = 0usize;
    let mut pending = None;
    let mut turns = Vec::new();
    for (k, call) in served.iter().enumerate() {
        let Some(reply) = replies.iter().find(|r| r.call_id == call.id) else {
            return Ok(Err(format!(
                "its turn {} was not journaled with its reply (its turns were not journaled by this version, or a final message waited for its repair), so its conversation cannot be rebuilt; nothing was sent",
                call.turn.unwrap_or(call.call_seq)
            )));
        };
        carry = carry.raise(reply.taint);
        let Some(asked) = calls_in(&reply.tool_calls_json) else {
            return Ok(Err(format!(
                "the journaled reply of its turn {} cannot be read back; nothing was sent",
                call.turn.unwrap_or(call.call_seq)
            )));
        };
        let mut said = Vec::new();
        if !reply.text.is_empty() {
            said.push(Part::AssistantText(reply.text.clone()));
        }
        said.extend(asked.iter().cloned().map(Part::ToolCall));
        let (mut results, mut untrusted, mut todo) = (Vec::new(), false, Vec::new());
        for asked_call in &asked {
            let journaled = tools.get(next_tool);
            next_tool += 1;
            match journaled {
                None => todo.push((asked_call.clone(), None)),
                Some(t) if t.status == "issued" && is_store_finished(&t.tool) => {
                    todo.push((asked_call.clone(), Some(t.clone())));
                }
                Some(t) if !todo.is_empty() => {
                    return Ok(Err(format!(
                        "its tool call {} finished after one that never did; nothing was sent",
                        t.call_seq
                    )));
                }
                Some(t) if t.result_kind.as_deref() == Some("engine") => {
                    match crate::toolgate::engine_result_of(reader, &row.id, t.call_seq)? {
                        Some(result) => results.push(Part::EngineResult {
                            call_id: asked_call.id.clone(),
                            result,
                        }),
                        None => {
                            return Ok(Err(format!(
                                "its {} call {} holds no receipt of its write; nothing was sent",
                                t.tool, t.call_seq
                            )));
                        }
                    }
                }
                Some(t) if t.result_text.is_some() => {
                    untrusted = true;
                    carry = carry.raise(t.result_taint.unwrap_or(Taint::Tainted));
                    let label = t
                        .result_label
                        .clone()
                        .unwrap_or_else(|| format!("tool:{}", t.tool));
                    results.push(Part::ToolResult {
                        call_id: asked_call.id.clone(),
                        content: UntrustedData::text(
                            label,
                            t.result_text.clone().unwrap_or_default(),
                        ),
                    });
                }
                Some(t) => {
                    return Ok(Err(format!(
                        "its tool call {} ({}) left no journaled result (its turns were not journaled by this version, or its result was a file); nothing was sent",
                        t.call_seq, t.status
                    )));
                }
            }
        }
        if !todo.is_empty() {
            if k + 1 != served.len() || calls.last().map(|c| &c.id) != Some(&call.id) {
                return Ok(Err(
                    "a tool turn's calls did not finish, and the journal holds later model calls; nothing was sent".into(),
                ));
            }
            pending = Some(PendingTurn {
                said,
                results,
                untrusted,
                todo,
            });
        } else {
            turns.push(call.turn.unwrap_or(call.call_seq));
            messages.push(Message {
                role: Role::Assistant,
                parts: said,
            });
            messages.push(Message {
                role: Role::User,
                parts: results,
            });
            if untrusted {
                carry = Taint::Tainted;
            }
        }
    }
    if next_tool < tools.len() {
        return Ok(Err(
            "the journal holds tool calls no journaled reply asked for; nothing was sent".into(),
        ));
    }
    // Where the turns go on (Q2, Q4): after a served turn, the next turn on
    // the same link; after a lost try or a retry not sent yet, the same turn
    // again on its link (a lost try counts no try); after a switch, the
    // same turn on the next link.
    let mut words_due = None;
    let mut switch_due = None;
    let overflow = reader
        .overflow_of(&row.id)?
        .filter(|o| o.applied_at.is_some())
        .and_then(|o| {
            Some((
                o.calls_before.try_into().ok()?,
                o.link_index.try_into().ok()?,
            ))
        });
    let told = links_of_calls(links, &calls, overflow);
    let (first, at) = match calls.last().zip(told.last().cloned()) {
        None => (None, Ok(0)),
        Some((last, at)) if served.iter().any(|s| s.id == last.id) => (None, at),
        Some((last, at)) => {
            let Some(turn) = last.turn else {
                return Ok(Err(
                    "its last try was not journaled with its turn (its turns were not journaled by this version); nothing was sent".into(),
                ));
            };
            // Review round 2, R1 (Q2 per turn): a turn is sent again once
            // after a restart; a second lost try of it is not sent a third
            // time.
            let lost = calls
                .iter()
                .filter(|c| c.turn == Some(turn) && c.status == "lost")
                .count();
            if lost > 1 {
                return Ok(Err(format!(
                    "its turn {turn} was cut off by a restart {lost} times, and a turn is sent again once after a restart; nothing was sent"
                )));
            }
            // Review round 2, R9: from the columns alone. A lost try, or a
            // try left for a transient error whose retry was still to be
            // decided (no run-log line yet), is tried again on its link; a
            // try left with its line written left the link.
            let retry = last.status == "lost"
                || (last.left_reason == Some(LeftReason::Transient) && last.left_words.is_none());
            match at {
                // Told to the caller, which knows the link when an overflow
                // that was answered holds it.
                Err(why) => (None, Err(why)),
                Ok(idx) => {
                    let made = calls
                        .iter()
                        .zip(&told)
                        .filter(|(c, at)| {
                            c.turn == Some(turn) && c.status != "lost" && **at == Ok(idx)
                        })
                        .count() as u32;
                    if retry && made < MAX_TRIES {
                        if last.status != "lost" {
                            words_due = Some((
                                last.id.clone(),
                                format!(
                                    "{} failed; tried again after a restart.",
                                    links[idx].display
                                ),
                            ));
                        }
                        let first = FirstTry {
                            turn,
                            kind: TryKind::Retry,
                            tries: made,
                        };
                        (Some(first), Ok(idx))
                    } else if last.status != "lost" && idx + 1 < links.len() {
                        switch_due = Some((idx, last.clone()));
                        let first = FirstTry {
                            turn,
                            kind: TryKind::Fallback,
                            tries: 0,
                        };
                        (Some(first), Ok(idx + 1))
                    } else {
                        return Ok(Err(
                            "its model chain had ended before the restart, so its turn is not tried again; nothing was sent".into(),
                        ));
                    }
                }
            }
        }
    };
    Ok(Ok(Rebuilt {
        messages,
        carry,
        after_tools: !served.is_empty(),
        pending,
        first,
        at,
        words_due,
        switch_due,
        turns,
    }))
}

impl Run<'_> {
    /// Story 3.10 (AD-10 (b)): the owner's note on the applied overflow
    /// Question `o`, as a `TrustedInput` built by `from_owner_note` with the
    /// resolver the journal committed and the label of the attempt's one
    /// `question_answer` input; `None` when the answer carries no note. `Err`
    /// in words when the input is missing or no person answered (then
    /// nothing is sent).
    fn answer_note(
        &self,
        row: &StepRow,
        o: &am_store::OverflowRow,
    ) -> Result<Result<Option<TrustedInput>, String>, StoreError> {
        let reader = self.read()?;
        let inputs = reader.step_inputs(&row.id)?;
        let Some(input) = inputs
            .iter()
            .find(|i| i.kind == "question_answer" && i.from_item.as_deref() == Some(&o.item_id))
        else {
            return Ok(Err(format!(
                "its Question (Inbox item {}) was applied without its answer's input, so the answer cannot be given back; nothing was sent",
                o.item_id
            )));
        };
        let Some(item) = reader.inbox_item(&o.item_id)? else {
            return Ok(Err(format!(
                "its Question (Inbox item {}) does not exist; nothing was sent",
                o.item_id
            )));
        };
        let Some(resolver) = item.resolver() else {
            return Ok(Err(format!(
                "its Question (Inbox item {}) names no person who answered it, so nothing was sent (AD-10)",
                o.item_id
            )));
        };
        if !matches!(resolver, Actor::Human { .. }) {
            return Ok(Err(format!(
                "its Question (Inbox item {}) was answered by {}, not by a person, so the answer is not trusted and nothing was sent (AD-10)",
                o.item_id,
                resolver.describe()
            )));
        }
        let Some(note) = item.note else {
            return Ok(Ok(None));
        };
        match TrustedInput::from_owner_note(input.label.clone(), note, &resolver) {
            Some(trusted) => Ok(Ok(Some(trusted))),
            None => Ok(Err(format!(
                "its Question's note (Inbox item {}) is not a person's, so nothing was sent (AD-10)",
                o.item_id
            ))),
        }
    }

    /// Story 3.9: the attempt `row` of step `i` that a kill left `running`,
    /// resumed as the same row (see the module docs).
    pub(crate) async fn resume_step(
        &self,
        i: usize,
        row: &StepRow,
        rows: &[StepRow],
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let step = self.plan_of(i, row)?;
        progress.open_step = Some(row.id.clone());
        let fail =
            |why: String, progress: &mut Progress| self.resume_failed(step, row, why, progress);
        if matches!(step.hand_off, HandOff::Gate { .. }) {
            return fail(
                "its gate was left running with no decision to apply".into(),
                progress,
            );
        }
        let inputs = self.inputs_of(i, row, rows)?;
        if let Some(why) = inputs.refused {
            return fail(why, progress);
        }
        let Some(started) = row
            .started_at
            .as_deref()
            .and_then(|t| t.parse::<jiff::Timestamp>().ok())
        else {
            return fail("its start time is not journaled".into(), progress);
        };
        let links = links_of(step)?;
        let (rebuilt, journaled) = {
            let reader = self.read()?;
            let rebuilt = rebuild(&reader, row, &links)?;
            let journaled: Vec<PromptPartRow> = reader
                .prompt_parts(&row.id)?
                .into_iter()
                .filter(|p| p.call_seq == 0)
                .collect();
            (rebuilt, journaled)
        };
        let rebuilt = match rebuilt {
            Ok(rebuilt) => rebuilt,
            Err(why) => return fail(why, progress),
        };
        // Story 4.23 (AD-27 Today line): the attempt's line at its
        // journaled start, only when its journaled prompt holds one (an
        // attempt journaled before the slot re-assembles as it was sent).
        let today = match journaled_today(&journaled)
            .then(|| self.today_at(started))
            .transpose()
        {
            Ok(today) => today,
            Err(why) => return fail(why, progress),
        };
        // DR-159: the prompt re-assembled at the attempt's journaled start,
        // checked part by part against what the journal says it was sent.
        let assembled = prompt::with_missing(
            prompt::assemble(
                Slots {
                    role: step.system.clone(),
                    prompt: step.prompt.clone(),
                    step: step.instruction.clone(),
                    trusted: inputs.trusted,
                    produced_untrusted: inputs.fenced,
                    plan_inputs: step.inputs.clone(),
                    today,
                },
                started,
            ),
            inputs.missing,
        );
        if let Some(why) = prompt_differs(&assembled.parts, &journaled) {
            return fail(why, progress);
        }
        if let Some((call_id, words)) = rebuilt.words_due {
            self.exec(engine(), WriteCommand::LeftWords { call_id, words })?;
        }
        // R9: one `model.fallback_used` entry per switch, also across a kill.
        if let Some((idx, left)) = &rebuilt.switch_due {
            let (from, to) = (&links[*idx], &links[*idx + 1]);
            let since = left.settled_at.clone().unwrap_or_default();
            if self
                .read()?
                .fallbacks_since(&step.seat, &from.account, &since)?
                == 0
            {
                let reason = match left.left_reason {
                    Some(LeftReason::Timeout) => "timeout",
                    Some(LeftReason::Refusal) => "refusal",
                    Some(LeftReason::Breaker) => "breaker",
                    _ => "error",
                };
                self.exec(
                    engine(),
                    WriteCommand::Audit {
                        action: crate::run::FALLBACK_USED.into(),
                        target: step.seat.clone(),
                        outcome: "switched".into(),
                        hash: None,
                        args: BTreeMap::from([
                            ("from_account".into(), from.account.clone()),
                            ("from_model".into(), from.model.clone()),
                            ("to_account".into(), to.account.clone()),
                            ("to_model".into(), to.model.clone()),
                            ("reason".into(), reason.into()),
                            ("words".into(), "switched before a restart".into()),
                        ]),
                    },
                )?;
            }
        }
        // Story 3.10 (decision 2, D8): an attempt whose overflow's Question was
        // answered Use fallback goes on at the overflow's turn on the next
        // link, with the owner's note (if any) where it was given.
        let mut first = rebuilt.first;
        let mut at = rebuilt.at;
        let mut answer: Option<(usize, TrustedInput)> = None;
        let mut record: Option<NewPromptPart> = None;
        let overflow = self.read()?.overflow_of(&row.id)?;
        if let Some(o) = overflow.filter(|o| o.applied_at.is_some()) {
            if o.choice != Some(QuestionChoice::UseFallback) {
                return fail(
                    "its Question was answered Split input, and the step does not go on".into(),
                    progress,
                );
            }
            match self.answer_note(row, &o)? {
                Err(why) => return fail(why, progress),
                Ok(note) => {
                    let before = rebuilt.turns.iter().filter(|t| **t < o.turn).count();
                    // S5: its record, for the first call that carries it.
                    record = note.as_ref().map(|n| NewPromptPart {
                        slot: am_store::PromptSlot::Trusted,
                        kind: am_store::PromptKind::Trusted,
                        label: n.label().to_string(),
                        taint: Taint::Clean,
                        text: None,
                    });
                    answer = note.map(|n| (2 * before, n));
                }
            }
            // Review round 1, C1: only a call made after the overflow (past
            // the count it recorded) is the fallback reached; a link left
            // earlier in the same turn is not.
            let reached = self.read()?.calls_for_step(&row.id)?.len() as i64 > o.calls_before;
            if !reached {
                let from = usize::try_from(o.link_index).unwrap_or(usize::MAX);
                let Some(to) = links.get(from.saturating_add(1)) else {
                    return fail(
                        "its Question was answered Use fallback, and its plan has no link after the one that did not fit".into(),
                        progress,
                    );
                };
                first = Some(FirstTry {
                    turn: o.turn,
                    kind: TryKind::Fallback,
                    tries: 0,
                });
                at = Ok(from + 1);
                // One `model.fallback_used` entry per answer, also across a
                // kill (R9's rule).
                let since = o.applied_at.clone().unwrap_or_default();
                if self
                    .read()?
                    .fallbacks_since(&step.seat, &o.account, &since)?
                    == 0
                {
                    let from_display = links
                        .get(from)
                        .map_or_else(|| shown_model(&o.model), |l| l.display.clone());
                    self.exec(
                        engine(),
                        WriteCommand::Audit {
                            action: crate::run::FALLBACK_USED.into(),
                            target: step.seat.clone(),
                            outcome: "switched".into(),
                            hash: None,
                            args: BTreeMap::from([
                                ("from_account".into(), o.account.clone()),
                                ("from_model".into(), o.model.clone()),
                                ("to_account".into(), to.account.clone()),
                                ("to_model".into(), to.model.clone()),
                                ("reason".into(), "window".into()),
                                (
                                    "words".into(),
                                    format!(
                                        "the prompt did not fit the context window of {from_display}; the owner chose Use fallback (Inbox item {})",
                                        o.item_id
                                    ),
                                ),
                            ]),
                        },
                    )?;
                }
            }
        }
        // Story 12.67: before its tool calls and its next model call.
        let at = match at {
            Ok(at) => at,
            Err(why) => return fail(why, progress),
        };
        // Q4: the cap minus what the attempt used before the kill.
        let used = self
            .resuming
            .as_ref()
            .and_then(|u| u.get(&row.id))
            .copied()
            .unwrap_or_default();
        let deadline = tokio::time::Instant::now() + step.limits.wall_clock.saturating_sub(used);
        let redone = rebuilt.pending.as_ref().and_then(|p| {
            p.todo
                .iter()
                .find_map(|(_, issued)| issued.as_ref().map(|t| t.id.clone()))
        });
        self.count_journaled_uses(row, redone.as_deref())?;
        let mut messages = vec![Message {
            role: Role::User,
            parts: assembled.user,
        }];
        messages.extend(rebuilt.messages);
        // AD-10 (b): the note is one trusted part in the user message that
        // ends the conversation the overflowing request held (never the
        // system position, never fenced); it neither adds nor clears taint.
        if let Some((k, note)) = answer
            && let Some(m) = messages.get_mut(k)
        {
            m.parts.push(Part::Trusted(note));
        }
        let mut carry = rebuilt.carry;
        if let Some(turn) = rebuilt.pending {
            // Story 4.9: the tainted-read rule's view of the rebuilt attempt.
            let mut facts = self.step_facts(step, row)?;
            facts.net = crate::toolgate::StepNet::of(&assembled.ad11, &messages);
            let seat = self.seat_of(step);
            let (mut results, mut untrusted) = (turn.results, turn.untrusted);
            for (call, issued) in &turn.todo {
                let end = match issued {
                    Some(t) => {
                        self.redo_write(
                            &facts, step, row, &seat, call, t, carry, deadline, progress,
                        )
                        .await?
                    }
                    None => {
                        self.tool_call(&facts, step, row, &seat, call, carry, deadline, progress)
                            .await?
                    }
                };
                match end {
                    crate::run::ToolEnd::Result(content) => {
                        untrusted = true;
                        results.push(Part::ToolResult {
                            call_id: call.id.clone(),
                            content,
                        });
                    }
                    crate::run::ToolEnd::Engine(result) => results.push(Part::EngineResult {
                        call_id: call.id.clone(),
                        result,
                    }),
                    crate::run::ToolEnd::Stopped(end) => return Ok(end),
                }
            }
            messages.push(Message {
                role: Role::Assistant,
                parts: turn.said,
            });
            messages.push(Message {
                role: Role::User,
                parts: results,
            });
            if untrusted {
                carry = Taint::Tainted;
            }
        }
        self.turns(
            i,
            row,
            Attempt {
                system: assembled.system,
                ad11: assembled.ad11,
                messages,
                carry,
                after_tools: rebuilt.after_tools,
                at,
                deadline,
                first,
                answer: record,
            },
            progress,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: u64) -> String {
        let t = jiff::Timestamp::from_second(1_800_000_000 + s as i64).unwrap();
        am_store::ts(t)
    }

    fn strings(seconds: &[u64]) -> Vec<String> {
        seconds.iter().map(|s| at(*s)).collect()
    }

    /// Review round 1, C5: a kill during the owner's wait overlaps the wait;
    /// the two intervals are merged, so no second is subtracted twice.
    #[test]
    fn a_kill_inside_the_wait_is_not_subtracted_twice() {
        let used = used_time(
            &at(0),
            Some(&at(160)),
            &strings(&[0, 10, 150, 160]),
            &strings(&[100]),
            &[(at(10), Some(at(150)))],
        );
        assert_eq!(used, Duration::from_secs(20));
    }

    /// Review round 1, C3: after the answer, the time the attempt ran on its
    /// fallback (the apply and the call, until the kill) is counted; only the
    /// wait and the down-time are not.
    #[test]
    fn the_fallback_time_after_the_answer_is_counted() {
        let used = used_time(
            &at(0),
            Some(&at(80)),
            &strings(&[0, 10, 70, 80]),
            &strings(&[300]),
            &[(at(10), Some(at(70)))],
        );
        assert_eq!(used, Duration::from_secs(20));
    }
}
