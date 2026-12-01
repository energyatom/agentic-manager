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

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use am_domain::{
    Actor, InboxKind, Message, Part, Role, StepStatus, Taint, ToolCall, ToolRunner, UntrustedData,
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
    engine, links_of, step_tools, tooling_for,
};
use crate::toolgate::is_engine_written;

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
fn between(from: Option<&str>, to: Option<&str>) -> Duration {
    let parse = |t: Option<&str>| t.and_then(|t| t.parse::<jiff::Timestamp>().ok());
    match (parse(from), parse(to)) {
        (Some(from), Some(to)) => {
            let ms = to.as_millisecond() - from.as_millisecond();
            Duration::from_millis(u64::try_from(ms).unwrap_or(0))
        }
        _ => Duration::ZERO,
    }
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
    if run.accounts_sha256.is_some() && run.accounts_sha256 != plan.accounts_sha256 {
        return Err(RunError::NotContinuable(format!(
            "this Mac's Accounts file is not the one run {run_id} pinned: the run pinned {}, and the file now gives {}; a run goes on only to the Accounts it started with (AD-15), so nothing was written. Put the Accounts back as they were, or `agentic stop` cancels the run",
            run.accounts_sha256.as_deref().unwrap_or("none"),
            plan.accounts_sha256.as_deref().unwrap_or("no file")
        )));
    }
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
    let mut used = BTreeMap::new();
    for s in steps
        .iter()
        .filter(|s| s.status == StepStatus::Running.as_str())
    {
        let last = reader.last_write_of(&s.id)?;
        let writes = reader.write_times_of(&s.id)?;
        let mut dead = Duration::ZERO;
        for ask in asks
            .iter()
            .filter(|a| s.started_at.as_deref().is_some_and(|st| a.as_str() > st))
        {
            if let Some(before) = writes.iter().filter(|w| *w < ask).max() {
                dead += between(Some(before), Some(ask));
            }
        }
        used.insert(
            s.id.clone(),
            between(s.started_at.as_deref(), last.as_deref()).saturating_sub(dead),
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
    // DR-147: a gate a person decided and the engine never applied.
    let items = reader.inbox_items(run_id)?;
    let decided = steps
        .iter()
        .filter(|s| s.status == StepStatus::Running.as_str())
        .find_map(|s| {
            items
                .iter()
                .find(|i| {
                    i.step_run_id == s.id && i.kind == InboxKind::Review && i.status == "resolved"
                })
                .map(|i| i.id.clone())
        });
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
    // AD-8: a tool call in flight never runs again. A running attempt's
    // `table_write` or `write_document` (story 3.20) stays issued, to be
    // written once at its own place (its write and its finish commit
    // together, so none committed).
    for (running, t) in issued {
        if running && is_engine_written(&t.tool) {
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
        reader: std::sync::Mutex::new(store.reader()?),
        resumed_by: Some(by),
    };
    let outcome = driven.drive_to_outcome(progress).await?;
    Ok(Resumed {
        outcome,
        resume_id,
        lost,
    })
}

/// Words saying why the prompt re-assembled at an attempt's start is not
/// the one the journal holds for it (DR-159); `None` when it is.
fn prompt_differs(assembled: &[NewPromptPart], journaled: &[PromptPartRow]) -> Option<String> {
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
    at: usize,
    /// A try left for a retry whose run-log line was never written.
    words_due: Option<(String, String)>,
    /// R9: a switch from this link's left try, whose `model.fallback_used`
    /// entry may not have been written before the kill.
    switch_due: Option<(usize, CallRow)>,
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

/// The index of the link a try was made on (0 when none matches).
fn link_of(links: &[ModelLink], call: &CallRow) -> usize {
    links
        .iter()
        .position(|l| {
            Some(l.account.as_str()) == call.account.as_deref()
                && Some(l.model.as_str()) == call.model.as_deref()
        })
        .unwrap_or(0)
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
                Some(t) if t.status == "issued" && is_engine_written(&t.tool) => {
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
    let (first, at) = match calls.last() {
        None => (None, 0),
        Some(last) if served.iter().any(|s| s.id == last.id) => (None, link_of(links, last)),
        Some(last) => {
            let Some(turn) = last.turn else {
                return Ok(Err(
                    "its last try was not journaled with its turn (its turns were not journaled by this version); nothing was sent".into(),
                ));
            };
            let idx = link_of(links, last);
            let made = calls
                .iter()
                .filter(|c| c.turn == Some(turn) && link_of(links, c) == idx && c.status != "lost")
                .count() as u32;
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
                (Some(first), idx)
            } else if last.status != "lost" && idx + 1 < links.len() {
                switch_due = Some((idx, last.clone()));
                let first = FirstTry {
                    turn,
                    kind: TryKind::Fallback,
                    tries: 0,
                };
                (Some(first), idx + 1)
            } else {
                return Ok(Err(
                    "its model chain had ended before the restart, so its turn is not tried again; nothing was sent".into(),
                ));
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
    }))
}

impl Run<'_> {
    /// Story 3.9: the attempt `row` of step `i` that a kill left `running`,
    /// resumed as the same row (see the module docs).
    pub(crate) async fn resume_step(
        &self,
        i: usize,
        row: &StepRow,
        rows: &[StepRow],
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let step = &self.plan.steps[i];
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
        // DR-159: the prompt re-assembled at the attempt's journaled start,
        // checked part by part against what the journal says it was sent.
        let assembled = prompt::assemble(
            Slots {
                role: step.system.clone(),
                prompt: step.prompt.clone(),
                step: step.instruction.clone(),
                trusted: inputs.trusted,
                produced_untrusted: inputs.fenced,
                plan_inputs: step.inputs.clone(),
            },
            started,
        );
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
        let mut carry = rebuilt.carry;
        if let Some(turn) = rebuilt.pending {
            let facts = step_tools(step);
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
                messages,
                carry,
                after_tools: rebuilt.after_tools,
                at: rebuilt.at,
                deadline,
                first: rebuilt.first,
            },
            progress,
        )
        .await
    }
}
