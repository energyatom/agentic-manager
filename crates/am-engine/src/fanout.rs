//! Parallel fan-out and fan-in (epic 3 story 14; AD-8, AD-9, AD-10, AD-19,
//! AD-20, AD-27, AD-40; owner answers 2026-12-02).
//!
//! A fan-out step runs its one instruction on each of its seats as a branch
//! of its own: a step run with a `branch_key`, its own attempt, its own
//! seat's grants and model chain, its own child cancellation token and its
//! own reservations. One coordinator future (no spawned task) drives the
//! branch futures concurrently, at most `max_parallel` at once; each call
//! still waits on its Account's limiter (AD-19).
//!
//! **The journal decides (AD-8, AD-40).** Before the first branch starts,
//! `BeginFanOut` moves the fan-in to `waiting_branches` with its persisted
//! deadline. After each branch commit, and at the deadline, the join is
//! evaluated from the committed branch rows ([`decide`], a pure function),
//! and the outcome commits in one writer command that re-checks it from the
//! rows in its transaction (`MeetJoin`, `EndJoin`): a branch that committed
//! `succeeded` meanwhile is never cancelled. The branches a join no longer
//! waits for are cancelled at their safe point and handed in with their
//! call's settlement (owner Q2: released at zero only on the journal's
//! proof it was never sent).
//!
//! **Stop and interrupt (3.11's rules, D14).** A stop cancels every branch
//! with the run's token; each returns its call at its safe point and one
//! Human `StopRun` commits them all. An interrupt writes nothing.
//!
//! **No fan-in (D10).** The run waits for every branch; it goes on only if
//! every branch succeeded, else it fails with one Failure item naming the
//! failed branches. No branch is cancelled for another's failure.

use std::collections::BTreeMap;
use std::time::Duration;

use am_domain::{InboxKind, Instruction, QuestionChoice, StepStatus, Taint};
use am_store::{
    BranchCancel, JoinEnd, NewInboxItem, OnBranchFailure, StepRow, StopCall, StoreError,
    WriteCommand, new_id,
};
use futures_util::FutureExt;
use futures_util::stream::{FuturesUnordered, StreamExt};
use tokio_util::sync::CancellationToken;

use crate::run::{Progress, Run, StepEnd, StepPlan, engine};

/// What a fan-in waits for (AD-40).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinWait {
    All,
    Quorum,
}

/// What a branch failure does (AD-40).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchFailure {
    Fail,
    Continue,
    Ask,
}

/// Why a branch gave the fan-in no output (AD-27 as amended, Q3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingReason {
    TimedOut,
    Failed,
    CancelledAtQuorum,
}

/// One missing-branch line am-app built from config (owner Q3): the seat,
/// the reason and the fixed `Instruction`. The engine only selects which to
/// place; it authors none.
#[derive(Debug, Clone, PartialEq)]
pub struct MissingNote {
    pub seat: String,
    pub reason: MissingReason,
    pub text: Instruction,
}

/// A fan-in's join, from config (AD-40).
#[derive(Debug, Clone, PartialEq)]
pub struct JoinPlan {
    /// The fan-in step's key (the step right after the fan-out).
    pub fan_in: String,
    pub wait: JoinWait,
    /// How many branches must succeed: every one under `All`, the quorum
    /// under `Quorum`.
    pub need: u32,
    pub timeout: Duration,
    pub on_branch_failure: BranchFailure,
    pub missing_notes: Vec<MissingNote>,
    /// Review round 2, item 5a: per branch key (a config id), am-app's fixed
    /// line telling a reviewer of this fan-in it may return that branch;
    /// the engine places those its join counted, authoring none.
    pub branch_lines: Vec<(String, Instruction)>,
}

/// A fan-out step (D18): its key, one plan per branch (each with its seat
/// as `seat`, the branch key), how many run at once and its join (`None`:
/// the fan-out is the workflow's last step, D10).
#[derive(Clone)]
pub struct FanOutPlan {
    pub step: String,
    pub branches: Vec<StepPlan>,
    pub max_parallel: u32,
    pub join: Option<JoinPlan>,
}

/// The join's state from committed branch rows: succeeded, failed (or
/// cancelled), and unfinished (queued or running).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub succeeded: u32,
    pub failed: u32,
    pub unfinished: u32,
}

/// What the join decides (D6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Not decided yet: wait for a branch or the deadline.
    Wait,
    /// The join is met: the unfinished branches are cancelled at the join.
    Meet,
    /// The run fails, with the reason's words.
    Fail(&'static str),
    /// A person is asked.
    Ask,
}

/// D6, in order: (1) enough succeeded → met; (2) a failure under `fail` →
/// fail; (3) the quorum can no longer be met → `continue`: fail, `ask`:
/// ask once nothing runs; (4) the deadline passed → `fail` and `continue`:
/// fail, `ask`: ask. `asked` says the fan-in attempt asked its Question
/// already (after a Retry, `ask` acts as `fail`, row 12).
pub fn decide(
    c: Counts,
    need: u32,
    policy: BranchFailure,
    deadline_passed: bool,
    asked: bool,
) -> Decision {
    let policy = match policy {
        BranchFailure::Ask if asked => BranchFailure::Fail,
        p => p,
    };
    if c.succeeded >= need {
        return Decision::Meet;
    }
    if c.failed >= 1 && policy == BranchFailure::Fail {
        return Decision::Fail("failed");
    }
    if c.succeeded + c.unfinished < need {
        match policy {
            BranchFailure::Continue => return Decision::Fail("the quorum can no longer be met"),
            BranchFailure::Ask if c.unfinished == 0 => return Decision::Ask,
            _ => {}
        }
    }
    if deadline_passed {
        return match policy {
            BranchFailure::Ask => Decision::Ask,
            _ => Decision::Fail("timed out"),
        };
    }
    Decision::Wait
}

/// The UTC time `d` after `now`, as the journal writes times.
#[cfg(test)]
fn later(now: jiff::Timestamp, d: Duration) -> String {
    let span = jiff::SignedDuration::try_from(d).unwrap_or(jiff::SignedDuration::MAX);
    let at = now.checked_add(span).unwrap_or(jiff::Timestamp::MAX);
    am_store::ts(at)
}

/// How long until `deadline` (a journal time), from `now`; zero when it
/// passed (a deadline that passed while no process ran, row 30).
fn left_until(deadline: &str, now: jiff::Timestamp) -> Duration {
    match deadline.parse::<jiff::Timestamp>() {
        Ok(at) => {
            let ms = at.as_millisecond() - now.as_millisecond();
            Duration::from_millis(u64::try_from(ms).unwrap_or(0))
        }
        Err(_) => Duration::ZERO,
    }
}

/// Review round 2 (items 1, 2): the join deadline passes on the writer's
/// clock. Tokio's clock wakes the loop at `wake`; while the writer's clock
/// has not reached `deadline` yet (another clock, or paused test time), the
/// wait goes on in short real-time steps: never a refusal, never a give-up.
async fn until_passed(wake: tokio::time::Instant, deadline: &str) {
    tokio::time::sleep_until(wake).await;
    loop {
        let left = left_until(deadline, am_store::now());
        if left.is_zero() {
            return;
        }
        let step = left.min(Duration::from_millis(20));
        let _ = tokio::task::spawn_blocking(move || std::thread::sleep(step)).await;
    }
}

/// The latest attempt of each branch of the fan-out step `key` among
/// `rows`, by seat.
pub(crate) fn latest_branches<'r>(
    rows: &'r [StepRow],
    key: &str,
) -> BTreeMap<&'r str, &'r StepRow> {
    let mut out: BTreeMap<&str, &StepRow> = BTreeMap::new();
    for row in rows.iter().filter(|r| r.step_key == key) {
        let Some(b) = row.branch_key.as_deref() else {
            continue;
        };
        if out.get(b).is_none_or(|seen| seen.attempt < row.attempt) {
            out.insert(b, row);
        }
    }
    out
}

fn status_of(row: &StepRow) -> Option<StepStatus> {
    StepStatus::parse(&row.status)
}

fn unfinished(row: &StepRow) -> bool {
    matches!(
        status_of(row),
        Some(StepStatus::Queued | StepStatus::Running)
    )
}

/// The fan-out's state for the drive loop.
pub(crate) enum FanState {
    /// Its join is decided (or every branch succeeded): the loop goes on.
    Done,
    /// Branches run, or the join waits to be decided: the coordinator drives.
    Drive,
    /// The fan-in waits on its Question.
    Waiting,
    /// The fan-in (or the fan-out) failed: the run is over.
    Failed,
}

/// How one branch's future ended.
struct BranchDone {
    seat: usize,
    /// The branch attempt it ran (story 4.2: a wait is accepted only at
    /// that attempt's budget breach).
    step_run_id: String,
    ended: Result<StepEnd, StoreError>,
    open_step: Option<String>,
}

impl Run<'_> {
    /// The fan-out plan of the step `key`, if it is one.
    pub(crate) fn fan_out_of(&self, key: &str) -> Option<&FanOutPlan> {
        self.plan.fan_outs.iter().find(|f| f.step == key)
    }

    /// The fan-in Question of attempt `row`, answered and not closed: its id
    /// and choice.
    pub(crate) fn fan_in_answer(
        &self,
        row: &StepRow,
    ) -> Result<Option<(String, QuestionChoice)>, StoreError> {
        Ok(self
            .read()?
            .inbox_items(self.run_id)?
            .into_iter()
            .filter(|i| {
                i.step_run_id.as_deref() == Some(row.id.as_str())
                    && i.kind == InboxKind::Question
                    && i.status == "resolved"
                    && i.closed.is_none()
                    && i.choices.iter().all(|c| c.is_fan_in())
                    && !i.choices.is_empty()
            })
            .find_map(|i| i.choice.map(|c| (i.id, c))))
    }

    /// The state of the fan-out step `i` from the journal `rows`.
    pub(crate) fn fan_state(
        &self,
        i: usize,
        fan: &FanOutPlan,
        rows: &[StepRow],
    ) -> Result<FanState, StoreError> {
        // Review round 1 (item 6): the journal's branches are the plan's
        // seats, as a set; no branch runs on another seat's plan.
        let branches = latest_branches(rows, &fan.step);
        if branches.len() != fan.branches.len()
            || fan
                .branches
                .iter()
                .any(|b| !branches.contains_key(b.seat.as_str()))
        {
            return Err(StoreError::Invalid(format!(
                "the journal of run {} holds the branches {:?} of step `{}`, and its plan has {:?}",
                self.run_id,
                branches.keys().collect::<Vec<_>>(),
                fan.step,
                fan.branches.iter().map(|b| &b.seat).collect::<Vec<_>>()
            )));
        }
        let Some(join) = &fan.join else {
            let all_ok = branches
                .values()
                .all(|b| status_of(b) == Some(StepStatus::Succeeded));
            return Ok(if all_ok {
                FanState::Done
            } else {
                FanState::Drive
            });
        };
        let Some(gather) = self.fan_in_row(i, join, rows)? else {
            return Err(StoreError::Invalid(format!(
                "the journal of run {} holds no fan-in `{}`",
                self.run_id, join.fan_in
            )));
        };
        Ok(match status_of(&gather) {
            Some(StepStatus::Queued) if gather.join_deadline.is_none() => FanState::Drive,
            Some(StepStatus::Queued) => FanState::Done,
            Some(StepStatus::WaitingBranches) => FanState::Drive,
            Some(StepStatus::WaitingHuman) => match self.fan_in_answer(&gather)? {
                Some((_, QuestionChoice::RetryBranches)) => FanState::Drive,
                _ => FanState::Waiting,
            },
            Some(StepStatus::Failed | StepStatus::Cancelled) => FanState::Failed,
            _ => FanState::Done,
        })
    }

    /// The latest attempt of the fan-in of the fan-out step `i`.
    fn fan_in_row(
        &self,
        i: usize,
        join: &JoinPlan,
        rows: &[StepRow],
    ) -> Result<Option<StepRow>, StoreError> {
        let Some(next) = self.plan.steps.get(i + 1).filter(|s| s.key == join.fan_in) else {
            return Err(StoreError::Invalid(format!(
                "the plan of run {} has no fan-in `{}` right after its fan-out step",
                self.run_id, join.fan_in
            )));
        };
        Ok(rows
            .iter()
            .filter(|r| r.step_key == next.key)
            .max_by_key(|r| r.attempt)
            .cloned())
    }

    /// Story 3.14 (D3 to D6, D10, D14, D15): drives the fan-out step `i`
    /// from the journal: its fan-in waits, its branches run (and resume), and
    /// its join commits.
    pub(crate) async fn drive_fan_out(
        &self,
        i: usize,
        fan: &FanOutPlan,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        if self.cancel.is_cancelled() {
            return self.stop_branches(Vec::new(), progress);
        }
        let rows = self.steps()?;
        // The fan-in's wait, and its deadline as the writer set it.
        let mut deadline = None;
        let mut asked = false;
        if let Some(join) = &fan.join {
            let Some(gather) = self.fan_in_row(i, join, &rows)? else {
                return Err(StoreError::Invalid(format!(
                    "the journal of run {} holds no fan-in `{}`",
                    self.run_id, join.fan_in
                )));
            };
            // Review round 2 (item 1): the writer sets the deadline from its
            // own clock; the engine reads it back.
            let timeout_ms = u64::try_from(join.timeout.as_millis()).unwrap_or(u64::MAX);
            match status_of(&gather) {
                Some(StepStatus::Queued) => {
                    // D3: committed before the first branch starts.
                    self.exec(
                        engine(),
                        WriteCommand::BeginFanOut {
                            fan_in_step_run_id: gather.id.clone(),
                            timeout_ms,
                            need: join.need,
                            on_branch_failure: match join.on_branch_failure {
                                BranchFailure::Fail => OnBranchFailure::Fail,
                                BranchFailure::Continue => OnBranchFailure::Continue,
                                BranchFailure::Ask => OnBranchFailure::Ask,
                            },
                        },
                    )?;
                }
                Some(StepStatus::WaitingHuman) => {
                    // Owner Q1 (D8): a person's Retry, applied once config
                    // (checked by the caller) and caps allow it.
                    let Some((item, QuestionChoice::RetryBranches)) =
                        self.fan_in_answer(&gather)?
                    else {
                        return Ok(StepEnd::Waiting);
                    };
                    self.exec(
                        engine(),
                        WriteCommand::RetryBranches {
                            fan_in_step_run_id: gather.id.clone(),
                            item_id: item,
                            timeout_ms,
                            // Review round 1 (item 2): the writer re-checks
                            // the pinned snapshot right as it applies.
                            config_hash: self.plan.config_hash.clone(),
                        },
                    )?;
                    asked = true;
                }
                _ => {}
            }
            asked = asked || self.asked_on(&gather)?;
            deadline = self
                .fan_in_row(i, join, &self.steps()?)?
                .and_then(|g| g.join_deadline);
        }
        self.run_branches(i, fan, deadline, asked, progress).await
    }

    /// Whether the fan-in attempt `gather` asked its Question already.
    fn asked_on(&self, gather: &StepRow) -> Result<bool, StoreError> {
        Ok(self.read()?.inbox_items(self.run_id)?.iter().any(|i| {
            i.step_run_id.as_deref() == Some(gather.id.as_str()) && i.kind == InboxKind::Question
        }))
    }

    /// The branches' event loop (D15): starts queued branches up to
    /// `max_parallel`, resumes running ones, and decides the join after
    /// each branch end and at the deadline.
    async fn run_branches(
        &self,
        i: usize,
        fan: &FanOutPlan,
        deadline: Option<String>,
        asked: bool,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let tokens: Vec<CancellationToken> = fan
            .branches
            .iter()
            .map(|_| self.cancel.child_token())
            .collect();
        let runs: Vec<Run<'_>> = tokens
            .iter()
            .map(|token| self.branch_run(token.clone()))
            .collect();
        let max = usize::try_from(fan.max_parallel.max(1)).unwrap_or(1);
        let mut started = vec![false; fan.branches.len()];
        let mut futures = FuturesUnordered::new();
        let left = deadline.as_deref().map(|d| left_until(d, am_store::now()));
        let wake = left.map(|l| tokio::time::Instant::now() + l);
        let mut deadline_passed = left.is_some_and(|l| l.is_zero());
        // The branches whose futures returned at a safe point after a cancel,
        // with their call (D5, D14).
        let mut stopped: BTreeMap<usize, Option<StopCall>> = BTreeMap::new();
        let mut cancelling = false;
        let mut interrupted = false;
        let mut refusals = 0u32;
        loop {
            // Story 4.2: every unfinished branch waits at its budget (none
            // queued or running), so nothing runs until a person decides.
            let mut all_wait = false;
            let rows = self.steps()?;
            let latest = latest_branches(&rows, &fan.step);
            let row_of = |k: usize| -> Result<StepRow, StoreError> {
                latest
                    .get(fan.branches[k].seat.as_str())
                    .map(|r| (*r).clone())
                    .ok_or_else(|| {
                        StoreError::Invalid(format!(
                            "the journal of run {} holds no branch {} of step `{}`",
                            self.run_id, fan.branches[k].seat, fan.step
                        ))
                    })
            };
            // A stop: every branch's token is a child of the run's, so each
            // returns at its safe point; one `StopRun` commits them all.
            if self.cancel.is_cancelled() && futures.is_empty() {
                if interrupted || crate::stop::asked_by() == crate::stop::StopBy::Interrupt {
                    progress.open_step = None;
                    return Ok(StepEnd::Interrupted);
                }
                let calls: Vec<StopCall> = stopped.into_values().flatten().collect();
                return self.stop_branches(calls, progress);
            }
            if !self.cancel.is_cancelled() && !cancelling {
                let counts = {
                    let mut c = Counts {
                        succeeded: 0,
                        failed: 0,
                        unfinished: 0,
                    };
                    let (mut live, mut waiting) = (0u32, 0u32);
                    for k in 0..fan.branches.len() {
                        let r = row_of(k)?;
                        match status_of(&r) {
                            Some(StepStatus::Succeeded) => c.succeeded += 1,
                            Some(StepStatus::Queued | StepStatus::Running) => {
                                c.unfinished += 1;
                                live += 1;
                            }
                            // Story 4.2 (AD-9, AD-40): a branch a cap paused
                            // is unfinished, never started again here.
                            Some(StepStatus::WaitingHuman) => {
                                c.unfinished += 1;
                                waiting += 1;
                            }
                            _ => c.failed += 1,
                        }
                    }
                    all_wait = live == 0 && waiting > 0;
                    c
                };
                let decision = match &fan.join {
                    Some(join) => decide(
                        counts,
                        join.need,
                        join.on_branch_failure,
                        deadline_passed,
                        asked,
                    ),
                    None if counts.unfinished == 0 && counts.failed == 0 => Decision::Meet,
                    None if counts.unfinished == 0 => Decision::Fail("failed"),
                    None => Decision::Wait,
                };
                if decision != Decision::Wait {
                    // Story 4.2: a branch waiting at its budget is cancelled
                    // by the join too.
                    let open: Vec<usize> = (0..fan.branches.len())
                        .filter(|k| {
                            row_of(*k).is_ok_and(|r| {
                                unfinished(&r) || status_of(&r) == Some(StepStatus::WaitingHuman)
                            })
                        })
                        .collect();
                    // Cancel the ones still running; their futures return
                    // at a safe point with their call.
                    let running: Vec<usize> = open
                        .iter()
                        .copied()
                        .filter(|k| {
                            started[*k]
                                && !stopped.contains_key(k)
                                && row_of(*k).is_ok_and(|r| unfinished(&r))
                        })
                        .collect();
                    if !running.is_empty() && !futures.is_empty() {
                        cancelling = true;
                        for k in running {
                            tokens[k].cancel();
                        }
                    } else {
                        let cancel: Vec<BranchCancel> = open
                            .iter()
                            .map(|k| -> Result<BranchCancel, StoreError> {
                                Ok(BranchCancel {
                                    step_run_id: row_of(*k)?.id,
                                    call: stopped.get(k).cloned().flatten(),
                                })
                            })
                            .collect::<Result<_, _>>()?;
                        match self.commit_join(i, fan, &decision, cancel, &rows, progress) {
                            Ok(end) => return Ok(end),
                            // Row 32: the writer re-checks from committed
                            // rows; a decision the rows no longer support is
                            // refused, and the loop decides again.
                            Err(StoreError::Invalid(_)) if stopped.is_empty() && refusals < 3 => {
                                refusals += 1;
                                tokio::task::yield_now().await;
                                continue;
                            }
                            // Review round 1 (item 3): a refused join never
                            // drops the calls it collected.
                            Err(e) => {
                                self.settle_dropped(stopped.into_values().flatten());
                                return Err(e);
                            }
                        }
                    }
                } else {
                    // Start (or resume) branches up to `max_parallel`.
                    for k in 0..fan.branches.len() {
                        if futures.len() >= max {
                            break;
                        }
                        if started[k] {
                            continue;
                        }
                        let row = row_of(k)?;
                        if !unfinished(&row) {
                            started[k] = true;
                            continue;
                        }
                        started[k] = true;
                        let run = &runs[k];
                        let rows_now = rows.clone();
                        futures.push(async move {
                            let mut branch_progress = Progress::default();
                            let ended = run
                                .branch_step(i, &row, &rows_now, &mut branch_progress)
                                .await;
                            BranchDone {
                                seat: k,
                                step_run_id: row.id.clone(),
                                ended,
                                open_step: branch_progress.open_step,
                            }
                        });
                    }
                }
            }
            if futures.is_empty() {
                if self.cancel.is_cancelled() || cancelling {
                    cancelling = false;
                    continue;
                }
                // Story 4.2 (AD-9): the branches that are left wait at their
                // budget; the run waits (the scheduler's due join, DR-252,
                // decides at the deadline).
                if all_wait {
                    return Ok(StepEnd::Waiting);
                }
                // Nothing runs and nothing is decided: wait for the deadline.
                match (wake, &deadline) {
                    (Some(w), Some(d)) if !deadline_passed => {
                        tokio::select! {
                            biased;
                            () = self.cancel.cancelled() => {}
                            () = until_passed(w, d) => deadline_passed = true,
                        }
                        continue;
                    }
                    _ => {
                        return Err(StoreError::Invalid(format!(
                            "the fan-out step `{}` of run {} has no branch to run and its join is not decided",
                            fan.step, self.run_id
                        )));
                    }
                }
            }
            let done = tokio::select! {
                biased;
                done = futures.next() => done,
                () = async {
                    match (wake, &deadline) {
                        (Some(w), Some(d)) if !deadline_passed && !cancelling => until_passed(w, d).await,
                        _ => std::future::pending::<()>().await,
                    }
                } => {
                    deadline_passed = true;
                    None
                }
            };
            let Some(done) = done else {
                continue;
            };
            // Every branch end that is ready now, and every branch the ends
            // woke polled to its next wait, before the join is decided: the
            // decision reads the journal as the branches left it.
            let mut batch = vec![done];
            while let Some(Some(more)) = futures.next().now_or_never() {
                batch.push(more);
            }
            for done in batch {
                match done.ended {
                    Ok(StepEnd::Stopped(call)) => {
                        stopped.insert(done.seat, call);
                    }
                    Ok(StepEnd::Interrupted) => {
                        interrupted = true;
                        stopped.insert(done.seat, None);
                    }
                    Ok(StepEnd::Moved | StepEnd::Failed) => {}
                    // Story 4.2: a branch waits only at its budget (its
                    // attempt holds a `budget_breaches` row); it stays
                    // `waiting_human` and the join counts it unfinished.
                    // Review round 2: any other end, or a failed read, is
                    // an error that drains the other branches below.
                    ended => {
                        let waits_at_budget = match &ended {
                            Ok(StepEnd::Waiting) => self.read().and_then(|r| {
                                r.budget_breaches(self.run_id)
                                    .map(|b| b.iter().any(|b| b.step_run_id == done.step_run_id))
                            }),
                            Ok(_) => Ok(false),
                            Err(_) => Ok(false),
                        };
                        let e = match (ended, waits_at_budget) {
                            (Ok(StepEnd::Waiting), Ok(true)) => continue,
                            (Err(e), _) | (Ok(_), Err(e)) => e,
                            (Ok(_), Ok(_)) => StoreError::Invalid(format!(
                                "branch {} of step `{}` stopped where a branch never waits",
                                fan.branches[done.seat].seat, fan.step
                            )),
                        };
                        // Review round 1 (item 3): every other branch is cut
                        // and drained to its safe point, and its call
                        // committed, before the error returns.
                        progress.open_step = done.open_step;
                        for t in &tokens {
                            t.cancel();
                        }
                        while let Some(other) = futures.next().await {
                            if let Ok(StepEnd::Stopped(call)) = other.ended {
                                stopped.insert(other.seat, call);
                            }
                        }
                        self.settle_dropped(stopped.into_values().flatten());
                        return Err(e);
                    }
                }
            }
            if futures.is_empty() {
                cancelling = false;
            }
        }
    }

    /// A run of one branch: this run with the branch's own child token.
    fn branch_run(&self, token: CancellationToken) -> Run<'_> {
        Run {
            exec: self.exec,
            run_id: self.run_id,
            run_uuid: self.run_uuid,
            plan: self.plan,
            schemas: self.schemas,
            cancel: token,
            tools: self.tools,
            resuming: self.resuming.clone(),
            reader: self.reader.clone(),
            resumed_by: self.resumed_by.clone(),
            branch: true,
        }
    }

    /// One branch attempt `row` of the fan-out step `i`: started, or
    /// resumed when a kill left it running. A cancel before it starts starts
    /// nothing.
    async fn branch_step(
        &self,
        i: usize,
        row: &StepRow,
        rows: &[StepRow],
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        if self.cancel.is_cancelled() {
            return self.stop(None, progress);
        }
        match status_of(row) {
            Some(StepStatus::Running) => self.resume_step(i, row, rows, progress).await,
            _ => self.run_step(i, row, rows, progress).await,
        }
    }

    /// Commits the join's `decision` (D5): `MeetJoin`, or `EndJoin` with
    /// its Failure item or Question, naming each missing branch by label and
    /// reason; or, with no fan-in (D10), the run's end.
    fn commit_join(
        &self,
        i: usize,
        fan: &FanOutPlan,
        decision: &Decision,
        cancel: Vec<BranchCancel>,
        rows: &[StepRow],
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let latest = latest_branches(rows, &fan.step);
        let cancelled: Vec<String> = cancel.iter().map(|c| c.step_run_id.clone()).collect();
        let Some(join) = &fan.join else {
            // D10: every branch has finished.
            if *decision == Decision::Meet {
                return Ok(StepEnd::Moved);
            }
            let failed: Vec<(&str, &StepRow)> = fan
                .branches
                .iter()
                .filter_map(|b| latest.get(b.seat.as_str()).map(|r| (b.seat.as_str(), *r)))
                .filter(|(_, r)| status_of(r) != Some(StepStatus::Succeeded))
                .collect();
            let Some((_, first)) = failed.first() else {
                return Ok(StepEnd::Moved);
            };
            let names = labels(failed.iter().map(|(s, _)| *s));
            let item = NewInboxItem {
                id: new_id(),
                kind: InboxKind::Failure,
                payload: None,
                taint: Taint::Clean,
                title: format!("Step {} did not finish on every branch", fan.step),
                body: format!(
                    "Fan-out step `{}` ended with {names} failed, so the run failed. The other branches finished their work.",
                    fan.step
                ),
                max_returns: None,
            };
            let item_id = item.id.clone();
            progress.reason = Some(format!("step `{}` failed: {names} failed", fan.step));
            progress.finishing = Some("failed");
            self.exec(
                engine(),
                WriteCommand::EndFanOut {
                    branch_step_run_id: first.id.clone(),
                    item,
                },
            )?;
            progress.item = Some(item_id);
            return Ok(StepEnd::Failed);
        };
        let Some(gather) = self.fan_in_row(i, join, rows)? else {
            return Err(StoreError::Invalid(format!(
                "the journal of run {} holds no fan-in `{}`",
                self.run_id, join.fan_in
            )));
        };
        // The missing branches by label and reason, in declared order (review
        // round 1, item 4): a branch this join cancels is "timed out" at the
        // deadline, else "cancelled" (a failure or an unreachable quorum cut
        // it; a met join names none); an earlier end as journaled.
        let timeout = matches!(decision, Decision::Fail("timed out") | Decision::Ask);
        let missing: Vec<(&str, &'static str)> = fan
            .branches
            .iter()
            .filter_map(|b| latest.get(b.seat.as_str()).map(|r| (b.seat.as_str(), *r)))
            .filter_map(|(seat, r)| {
                if cancelled.contains(&r.id) {
                    Some((seat, if timeout { "timed out" } else { "cancelled" }))
                } else if status_of(r) == Some(StepStatus::Succeeded) {
                    None
                } else {
                    Some((
                        seat,
                        match r.cancel_reason.as_deref() {
                            Some("timed_out") => "timed out",
                            Some("cancelled_at_quorum") => "cancelled at quorum",
                            Some(_) => "cancelled",
                            None => "failed",
                        },
                    ))
                }
            })
            .collect();
        let words = missing
            .iter()
            .map(|(seat, why)| format!("branch:{seat} ({why})"))
            .collect::<Vec<_>>()
            .join(", ");
        match decision {
            Decision::Meet => {
                self.exec(
                    engine(),
                    WriteCommand::MeetJoin {
                        fan_in_step_run_id: gather.id.clone(),
                        cancel,
                    },
                )?;
                Ok(StepEnd::Moved)
            }
            Decision::Fail(why) => {
                let item = NewInboxItem {
                    id: new_id(),
                    kind: InboxKind::Failure,
                    payload: None,
                    taint: Taint::Clean,
                    title: format!("The fan-in {} cannot start", join.fan_in),
                    body: format!(
                        "The fan-in `{}` of step `{}` cannot start: {why}. Missing: {words}. So the run failed.",
                        join.fan_in, fan.step
                    ),
                    max_returns: None,
                };
                let item_id = item.id.clone();
                progress.reason = Some(format!("the fan-in `{}` failed: {why}", join.fan_in));
                progress.finishing = Some("failed");
                self.exec(
                    engine(),
                    WriteCommand::EndJoin {
                        fan_in_step_run_id: gather.id.clone(),
                        outcome: JoinEnd::Fail { item },
                        cancel,
                    },
                )?;
                progress.item = Some(item_id);
                Ok(StepEnd::Failed)
            }
            Decision::Ask => {
                let item = NewInboxItem {
                    id: new_id(),
                    kind: InboxKind::Question,
                    payload: None,
                    taint: Taint::Clean,
                    title: format!("Some branches of {} did not finish", fan.step),
                    body: format!(
                        "The fan-in `{}` of step `{}` waits for you. Missing: {words}. Continue with the finished branches, Retry the branches that did not succeed (once), or Fail the run.",
                        join.fan_in, fan.step
                    ),
                    max_returns: None,
                };
                let item_id = item.id.clone();
                self.exec(
                    engine(),
                    WriteCommand::EndJoin {
                        fan_in_step_run_id: gather.id.clone(),
                        outcome: JoinEnd::Ask { item },
                        cancel,
                    },
                )?;
                progress.item = Some(item_id);
                Ok(StepEnd::Waiting)
            }
            Decision::Wait => Err(StoreError::Invalid(
                "a join that waits commits nothing".into(),
            )),
        }
    }

    /// Review rounds 1 and 2 (item 3; owner Q2): on an error path, each
    /// call a cut branch handed back is released at zero when it asks to be
    /// (the writer re-checks `sent = 'no'`), else settles from its reported
    /// usage or at its reservation; an interrupt writes nothing. A failed
    /// settle goes to the run log; the caller returns its own error.
    pub(crate) fn settle_dropped(&self, calls: impl Iterator<Item = StopCall>) {
        if crate::stop::asked_by() == crate::stop::StopBy::Interrupt {
            return;
        }
        for call in calls {
            let call_id = call.call_id.clone();
            let run_id = self.run_id.to_string();
            if let Err(e) = self.exec(engine(), WriteCommand::SettleDroppedCall { run_id, call }) {
                tracing::warn!(run = %self.run_id, call = %call_id, "a dropped call was not settled: {e}");
            }
        }
    }

    /// D14: the run was stopped with branches in flight: one Human
    /// `StopRun` with every branch's call; an interrupt writes nothing.
    fn stop_branches(
        &self,
        calls: Vec<StopCall>,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        if crate::stop::asked_by() == crate::stop::StopBy::Interrupt {
            progress.open_step = None;
            return Ok(StepEnd::Interrupted);
        }
        progress.reason = None;
        progress.finishing = Some("cancelled");
        progress.stopping = true;
        let stopped = self.exec(
            self.plan.stopped_by.clone(),
            WriteCommand::StopRun {
                run_id: self.run_id.to_string(),
                calls: calls.clone(),
                by: crate::stop::asked_by(),
                nonce: crate::stop::asked_nonce(),
            },
        );
        // Review round 2 (item 3): a refused stop never drops its calls.
        if let Err(e) = stopped {
            self.settle_dropped(calls.into_iter());
            return Err(e);
        }
        progress.open_step = None;
        Ok(StepEnd::Cancelled)
    }
}

/// Story 4.1 (DR-252; AD-8, AD-18, AD-40): every fan-in waiting for its
/// branches whose persisted join deadline passed at `now`, in a run no
/// process drives (`driving` names those this one does), is decided by
/// [`decide`] with the deadline passed, from the committed rows, and its
/// outcome committed as `System(engine)` with the words [`Run::commit_join`]
/// uses: the join outcome only. The unfinished branches are cut at the join
/// (their calls lost at their reservation, as a kill leaves them); nothing
/// more runs: the fan-in's own work waits for a person's `agentic resume`.
/// The fan-in step runs it decided.
pub fn decide_due_joins(
    store: &am_store::Store,
    now: &str,
    driving: &[String],
) -> Result<Vec<String>, StoreError> {
    let mut decided = Vec::new();
    for due in store.reader()?.due_joins(now)? {
        if driving.contains(&due.run_id) {
            continue;
        }
        let policy = match due.on_branch_failure.as_str() {
            "continue" => BranchFailure::Continue,
            "ask" => BranchFailure::Ask,
            _ => BranchFailure::Fail,
        };
        let parse = |b: &am_store::DueBranch| StepStatus::parse(&b.status);
        let open = |b: &am_store::DueBranch| {
            matches!(parse(b), Some(StepStatus::Queued | StepStatus::Running))
        };
        let mut counts = Counts {
            succeeded: 0,
            failed: 0,
            unfinished: 0,
        };
        for b in &due.branches {
            match parse(b) {
                Some(StepStatus::Succeeded) => counts.succeeded += 1,
                Some(StepStatus::Queued | StepStatus::Running) => counts.unfinished += 1,
                _ => counts.failed += 1,
            }
        }
        let decision = decide(counts, due.need, policy, true, due.asked);
        let cancel: Vec<BranchCancel> = due
            .branches
            .iter()
            .filter(|b| open(b))
            .map(|b| BranchCancel {
                step_run_id: b.step_run_id.clone(),
                call: None,
            })
            .collect();
        let timeout = matches!(decision, Decision::Fail("timed out") | Decision::Ask);
        let words = due
            .branches
            .iter()
            .filter_map(|b| {
                if open(b) {
                    Some((
                        b.seat.as_str(),
                        if timeout { "timed out" } else { "cancelled" },
                    ))
                } else if parse(b) == Some(StepStatus::Succeeded) {
                    None
                } else {
                    Some((
                        b.seat.as_str(),
                        match b.cancel_reason.as_deref() {
                            Some("timed_out") => "timed out",
                            Some("cancelled_at_quorum") => "cancelled at quorum",
                            Some(_) => "cancelled",
                            None => "failed",
                        },
                    ))
                }
            })
            .map(|(seat, why)| format!("branch:{seat} ({why})"))
            .collect::<Vec<_>>()
            .join(", ");
        let fan_in = due.fan_in_step_run_id.clone();
        let command = match decision {
            Decision::Wait => continue,
            Decision::Meet => WriteCommand::MeetJoin {
                fan_in_step_run_id: fan_in.clone(),
                cancel,
            },
            Decision::Fail(why) => WriteCommand::EndJoin {
                fan_in_step_run_id: fan_in.clone(),
                outcome: JoinEnd::Fail {
                    item: NewInboxItem {
                        id: new_id(),
                        kind: InboxKind::Failure,
                        payload: None,
                        taint: Taint::Clean,
                        title: format!("The fan-in {} cannot start", due.fan_in_key),
                        body: format!(
                            "The fan-in `{}` of step `{}` cannot start: {why}. Missing: {words}. So the run failed.",
                            due.fan_in_key, due.fan_out_key
                        ),
                        max_returns: None,
                    },
                },
                cancel,
            },
            Decision::Ask => WriteCommand::EndJoin {
                fan_in_step_run_id: fan_in.clone(),
                outcome: JoinEnd::Ask {
                    item: NewInboxItem {
                        id: new_id(),
                        kind: InboxKind::Question,
                        payload: None,
                        taint: Taint::Clean,
                        title: format!("Some branches of {} did not finish", due.fan_out_key),
                        body: format!(
                            "The fan-in `{}` of step `{}` waits for you. Missing: {words}. Continue with the finished branches, Retry the branches that did not succeed (once), or Fail the run.",
                            due.fan_in_key, due.fan_out_key
                        ),
                        max_returns: None,
                    },
                },
                cancel,
            },
        };
        match store.writer().exec(engine(), command) {
            Ok(()) => decided.push(fan_in),
            Err(e) => {
                tracing::warn!(run = %due.run_id, fan_in = %fan_in, "a due join was not decided: {e}")
            }
        }
    }
    Ok(decided)
}

/// `branch:<seat>` labels, joined.
fn labels<'s>(seats: impl Iterator<Item = &'s str>) -> String {
    seats
        .map(|s| format!("branch:{s}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The reason a missing branch gave no output, for its fixed line, from
/// what the journal recorded (review round 1, item 4): `None` for a branch
/// a failure cut, which never reaches a fan-in that starts.
pub(crate) fn missing_reason(row: &StepRow) -> Option<MissingReason> {
    match (row.status.as_str(), row.cancel_reason.as_deref()) {
        ("failed", _) => Some(MissingReason::Failed),
        (_, Some("timed_out")) => Some(MissingReason::TimedOut),
        (_, Some("cancelled_at_quorum")) => Some(MissingReason::CancelledAtQuorum),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: u32, f: u32, u: u32) -> Counts {
        Counts {
            succeeded: s,
            failed: f,
            unfinished: u,
        }
    }

    #[test]
    fn the_join_decides_in_d6_order() {
        use BranchFailure::*;
        assert_eq!(decide(c(3, 0, 0), 3, Fail, false, false), Decision::Meet);
        assert_eq!(decide(c(2, 0, 1), 2, Fail, false, false), Decision::Meet);
        assert_eq!(
            decide(c(0, 1, 2), 3, Fail, false, false),
            Decision::Fail("failed")
        );
        assert_eq!(
            decide(c(0, 1, 2), 3, Continue, false, false),
            Decision::Fail("the quorum can no longer be met")
        );
        assert_eq!(
            decide(c(1, 1, 1), 2, Continue, false, false),
            Decision::Wait
        );
        assert_eq!(decide(c(0, 1, 2), 3, Ask, false, false), Decision::Wait);
        assert_eq!(decide(c(2, 1, 0), 3, Ask, false, false), Decision::Ask);
        assert_eq!(
            decide(c(2, 1, 0), 3, Ask, false, true),
            Decision::Fail("failed")
        );
        assert_eq!(
            decide(c(0, 0, 3), 3, Fail, true, false),
            Decision::Fail("timed out")
        );
        assert_eq!(
            decide(c(0, 0, 3), 2, Continue, true, false),
            Decision::Fail("timed out")
        );
        assert_eq!(decide(c(0, 0, 3), 3, Ask, true, false), Decision::Ask);
        assert_eq!(decide(c(0, 0, 3), 3, Fail, false, false), Decision::Wait);
    }

    #[test]
    fn a_deadline_that_passed_leaves_nothing() {
        let now: jiff::Timestamp = "2026-12-02T10:00:00Z".parse().unwrap();
        assert_eq!(left_until("2026-12-02T09:00:00.000Z", now), Duration::ZERO);
        assert_eq!(
            left_until("2026-12-02T10:01:00.000Z", now),
            Duration::from_secs(60)
        );
        assert_eq!(
            later(now, Duration::from_secs(1800)),
            "2026-12-02T10:30:00.000Z"
        );
    }
}
