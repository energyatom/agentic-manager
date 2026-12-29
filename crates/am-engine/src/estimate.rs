//! What a run may cost, before it starts (epic org-seats-ui story 7; R12;
//! AD-9, AD-37; prd SM-6). A read-only consumer of the ledger's history: it
//! writes nothing, calls no provider and stops no run.
//!
//! - **Rough**, until the workflow has [`HISTORY_FROM`] succeeded real runs:
//!   from each step's own prompt, reply budget and price.
//! - **From history**, after that: the tokens the last [`HISTORY_MAX`] such
//!   runs used, at the prices the plan has now, so a model change shows
//!   before any run used the model.
//!
//! Always a range, in i64 micro-units of the company currency.

use std::collections::BTreeMap;

use am_domain::money::{self, MoneyError};
use am_store::{BudgetLine, Budgets, CapScope, PastRun, Reader, RunEstimate};

use crate::count::parts_tokens;
use crate::prompt::{Slots, assemble};
use crate::run::{DEFAULT_MAX_OUTPUT_TOKENS, HandOff, RunPlan, StepPlan};

/// The runs it takes before history speaks.
const HISTORY_FROM: usize = 3;
/// The newest runs history looks at.
const HISTORY_MAX: u32 = 10;
/// Turns a step with tools is expected to take at the top of a rough range.
const TURNS_WITH_TOOLS: u32 = 3;
/// What one tool's declaration adds to every prompt, in tokens.
const TOOL_TOKENS: u64 = 100;
/// The parts of its reply budget a turn is taken to write, low and high.
const REPLY_LOW: u64 = 8;
const REPLY_HIGH: u64 = 2;

/// A run's range, before it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Estimate {
    pub low_micro: i64,
    pub high_micro: i64,
    pub currency: String,
    /// How many past runs it was worked out from; 0 for a rough one.
    pub based_on_runs: u32,
    /// The price file's sha256 hex the prices were read from, or `none`.
    pub rate_snapshot: String,
    /// The top of each seat's own part, by seat id.
    pub seats: BTreeMap<String, i64>,
}

impl From<Estimate> for RunEstimate {
    fn from(e: Estimate) -> RunEstimate {
        RunEstimate {
            low_micro: e.low_micro,
            high_micro: e.high_micro,
            currency: e.currency,
            based_on_runs: e.based_on_runs,
            rate_snapshot: e.rate_snapshot,
        }
    }
}

/// A sum of micro-units on its way to an `i64`.
#[derive(Debug, Clone, Copy, Default)]
struct Range {
    low: i128,
    high: i128,
}

impl Range {
    fn add(&mut self, other: Range) {
        self.low += other.low;
        self.high += other.high;
    }
}

/// One step, branch or AI review that calls a model, with its rough range.
struct Unit<'a> {
    key: &'a str,
    /// A branch's key (its seat, AD-40).
    branch: Option<&'a str>,
    step: &'a StepPlan,
    rough: Range,
}

fn cost(plan: &RunPlan, step: &StepPlan, input: u64, output: u64) -> Result<i128, String> {
    let price = step
        .price
        .as_ref()
        .ok_or_else(|| format!("step `{}` has no price for its model", step.key))?;
    money::cost(price, &plan.money.rate, input, output)
        .map(|m| i128::from(m.company_micro))
        .map_err(|e: MoneyError| format!("step `{}`: {e}", step.key))
}

/// The prompt a first turn of `step` sends, without what earlier steps hand
/// it, in tokens.
fn first_prompt(step: &StepPlan) -> u64 {
    let assembled = assemble(
        Slots {
            role: step.system.clone(),
            prompt: step.prompt.clone(),
            step: step.instruction.clone(),
            trusted: Vec::new(),
            produced_untrusted: Vec::new(),
            plan_inputs: step.inputs.clone(),
            today: None,
        },
        // Not the plan's clock, which is read once per try of an attempt's
        // start: at this moment no guidance note has expired, so all count.
        jiff::Timestamp::UNIX_EPOCH,
    );
    parts_tokens(&assembled.system, &assembled.user)
        .saturating_add(TOOL_TOKENS.saturating_mul(step.grants.len() as u64))
}

/// The tokens a step hands on, low and high.
#[derive(Debug, Clone, Copy, Default)]
struct HandedOn {
    low: u64,
    high: u64,
}

/// `step`'s rough range when `read` reaches it from the steps before, and
/// what it writes.
fn rough(plan: &RunPlan, step: &StepPlan, read: HandedOn) -> Result<(Range, HandedOn), String> {
    let prompt = first_prompt(step);
    let budget = u64::from(step.max_output_tokens.unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS));
    let wrote = HandedOn {
        low: budget.div_ceil(REPLY_LOW),
        high: budget.div_ceil(REPLY_HIGH),
    };
    let low = cost(plan, step, prompt.saturating_add(read.low), wrote.low)?;
    let turns = if step.grants.is_empty() {
        1
    } else {
        step.limits.iterations.clamp(1, TURNS_WITH_TOOLS)
    };
    let mut high = 0;
    let mut input = prompt.saturating_add(read.high);
    for _ in 0..turns {
        high += cost(plan, step, input, wrote.high)?;
        // The next turn reads this one's reply again.
        input = input.saturating_add(wrote.high);
    }
    Ok((Range { low, high }, wrote))
}

/// Every unit of the plan that calls a model, in the order they run. A gate
/// calls none and hands on what it was given.
fn units(plan: &RunPlan) -> Result<Vec<Unit<'_>>, String> {
    let mut out = Vec::new();
    let mut read = HandedOn::default();
    for step in &plan.steps {
        if matches!(step.hand_off, HandOff::Gate { .. }) {
            continue;
        }
        // A fan-out step's own entry is its first branch again (AD-40).
        let fan = plan.fan_outs.iter().find(|f| f.step == step.key);
        let run: Vec<(&StepPlan, Option<&str>)> = match fan {
            Some(f) => f
                .branches
                .iter()
                .map(|b| (b, Some(b.seat.as_str())))
                .collect(),
            None => vec![(step, None)],
        };
        let reviewer = plan
            .reviews
            .iter()
            .find(|r| r.from_step == step.key)
            .and_then(|r| r.reviewer.as_ref());
        let mut on = HandedOn::default();
        for (step, branch) in run {
            let (range, wrote) = rough(plan, step, read)?;
            out.push(Unit {
                key: &step.key,
                branch,
                step,
                rough: range,
            });
            if let Some(reviewer) = reviewer {
                out.push(Unit {
                    key: &reviewer.key,
                    branch: None,
                    step: reviewer,
                    rough: rough(plan, reviewer, wrote)?.0,
                });
            }
            on.low = on.low.saturating_add(wrote.low);
            on.high = on.high.saturating_add(wrote.high);
        }
        read = on;
    }
    Ok(out)
}

/// The nearest-rank percentile of `sorted`, which is not empty.
fn percentile(sorted: &[i128], p: usize) -> i128 {
    sorted[(sorted.len() * p).div_ceil(100).max(1) - 1]
}

/// The middle to the 90th percentile of what the runs came to; when that is
/// narrower than a tenth above the middle, at least a tenth either side.
fn spread(mut totals: Vec<i128>) -> Range {
    totals.sort_unstable();
    let (mid, top) = (percentile(&totals, 50), percentile(&totals, 90));
    let above = (mid * 11 + 9) / 10;
    if top >= above {
        return Range {
            low: mid,
            high: top,
        };
    }
    Range {
        low: mid * 9 / 10,
        high: above,
    }
}

/// The range `past` gives the plan's units at the plan's own prices, in all
/// and by seat. A step no run made yet adds its rough range; a step the plan
/// no longer has adds nothing.
fn from_history(
    plan: &RunPlan,
    units: &[Unit<'_>],
    past: &[PastRun],
) -> Result<(Range, BTreeMap<String, Range>), String> {
    // Reviews of a fan-out's branches share one key: the first stands for all.
    let first = |key: &str, branch: Option<&str>| {
        units
            .iter()
            .position(|u| u.key == key && u.branch == branch)
    };
    let mut made = vec![false; units.len()];
    let mut totals = Vec::new();
    let mut by_seat: BTreeMap<String, Vec<i128>> = units
        .iter()
        .map(|u| (u.step.seat.clone(), vec![0; past.len()]))
        .collect();
    for (n, run) in past.iter().enumerate() {
        let mut total = 0;
        for call in &run.calls {
            let Some(i) = first(&call.step_key, call.branch_key.as_deref()) else {
                continue;
            };
            made[i] = true;
            let micro = cost(plan, units[i].step, call.input_tokens, call.output_tokens)?;
            total += micro;
            if let Some(runs) = by_seat.get_mut(&units[i].step.seat) {
                runs[n] += micro;
            }
        }
        totals.push(total);
    }
    let mut all = spread(totals);
    let mut seats: BTreeMap<String, Range> = by_seat
        .into_iter()
        .map(|(seat, runs)| (seat, spread(runs)))
        .collect();
    for unit in units {
        if !first(unit.key, unit.branch).is_some_and(|i| made[i]) {
            all.add(unit.rough);
            seats
                .entry(unit.step.seat.clone())
                .or_default()
                .add(unit.rough);
        }
    }
    Ok((all, seats))
}

fn micro(n: i128) -> Result<i64, String> {
    i64::try_from(n).map_err(|_| "the amount is too large to hold".to_string())
}

/// What a run of `plan` may cost now. An error says why in words: a step
/// with no price, no rate, or an amount that does not fit.
pub fn estimate(plan: &RunPlan, reader: &Reader) -> Result<Estimate, String> {
    let units = units(plan)?;
    let past = reader
        .past_runs(&plan.workflow, HISTORY_MAX)
        .map_err(|e| format!("the past runs cannot be read: {e}"))?;
    let (all, seats, based_on_runs) = if past.len() >= HISTORY_FROM {
        let (all, seats) = from_history(plan, &units, &past)?;
        (all, seats, u32::try_from(past.len()).unwrap_or(HISTORY_MAX))
    } else {
        let mut all = Range::default();
        let mut seats: BTreeMap<String, Range> = BTreeMap::new();
        for unit in &units {
            all.add(unit.rough);
            seats
                .entry(unit.step.seat.clone())
                .or_default()
                .add(unit.rough);
        }
        (all, seats, 0)
    };
    Ok(Estimate {
        low_micro: micro(all.low)?,
        high_micro: micro(all.high)?,
        currency: plan.money.rate.currency.clone(),
        based_on_runs,
        rate_snapshot: plan.money.rate.snapshot.clone(),
        seats: seats
            .into_iter()
            .map(|(seat, r)| Ok((seat, micro(r.high)?)))
            .collect::<Result<_, String>>()?,
    })
}

/// The cap a run may stop at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapWarning {
    pub scope: CapScope,
    /// The seat's or workflow's id; empty for the run's and the company's.
    pub key: String,
    pub cap_micro: i64,
    /// What the cap leaves now; the whole cap for a cap of one run.
    pub left_micro: i64,
}

/// The cap with the least left that the top of `estimate` passes, for a run
/// a person starts; `None` when it passes none. `lines` are the meters of
/// the current week and month ([`Reader::budget_lines`]). It only warns: the
/// writer's own check at each call is what stops a run.
pub fn cap_warning(
    estimate: &Estimate,
    workflow: &str,
    budgets: &Budgets,
    lines: &[BudgetLine],
) -> Option<CapWarning> {
    let whole = |scope: CapScope, key: &str, cap_micro: i64| CapWarning {
        scope,
        key: key.to_string(),
        cap_micro,
        left_micro: cap_micro,
    };
    // Each cap that applies, with the part of the estimate it counts.
    let mut caps: Vec<(i64, CapWarning)> = Vec::new();
    if let Some(cap) = budgets.workflows.get(workflow).and_then(|w| w.per_run) {
        caps.push((estimate.high_micro, whole(CapScope::Run, "", cap)));
    }
    for (seat, top) in &estimate.seats {
        if let Some(cap) = budgets.seats.get(seat).and_then(|s| s.per_run) {
            caps.push((*top, whole(CapScope::SeatRun, seat, cap)));
        }
    }
    for line in lines {
        let top = match line.scope {
            CapScope::CompanyWeek => estimate.high_micro,
            CapScope::WorkflowWeek | CapScope::WorkflowMonth if line.key == workflow => {
                estimate.high_micro
            }
            CapScope::SeatWeek | CapScope::SeatMonth => {
                estimate.seats.get(&line.key).copied().unwrap_or(0)
            }
            _ => continue,
        };
        let used = line.settled_micro.saturating_add(line.reserved_micro);
        let left_micro = line.cap_micro.saturating_sub(used).max(0);
        caps.push((
            top,
            CapWarning {
                left_micro,
                ..whole(line.scope, &line.key, line.cap_micro)
            },
        ));
    }
    caps.into_iter()
        .filter(|(top, cap)| *top > cap.left_micro)
        .map(|(_, cap)| cap)
        .min_by_key(|cap| cap.left_micro)
}
