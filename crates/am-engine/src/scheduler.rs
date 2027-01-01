//! The scheduler (AD-18): a small loop of our own over croner (jiff backend)
//! and jiff time zones, using the `Clock` port. Each trigger persists
//! `next_fire`, `last_fired` and its state; the loop ticks at most every 30 s,
//! detects wall-clock jumps (sleep/wake) and evaluates the catch-up policy
//! (`once` by default, `skip`, `all`) from the persisted state.
//!
//! croner 4.0.3's jiff backend is built on jiff 0.2 while the workspace pins
//! jiff 1.0; conversion happens only in [`next_after`], through Unix
//! milliseconds and the IANA zone name (docs/crate-notes/croner.md).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use am_domain::{
    Actor, Clock, InboxKind, RunDriver, RunDriverError, RunStartRequest, RunStarted, RuntimeLayout,
    Taint,
};
use am_store::{
    ACTIVE, DroppedFires, MissedFires, NOTICE_CONFIG_INVALID, NOTICE_SCHEDULE_INVALID,
    NewInboxItem, NewNotice, PAUSED_INVALID, Reader, ScheduleRow, Store, StoreError, TriggerRow,
    WriteCommand, Writer, new_id, ts,
};
use jiff::Timestamp;
use tokio_util::sync::CancellationToken;

use crate::schedule_words::describe;

/// The longest the loop sleeps between ticks (AD-18).
pub const MAX_TICK: Duration = Duration::from_secs(30);
/// A fire this late or less still counts as on time.
pub const ON_TIME_GRACE: jiff::SignedDuration = jiff::SignedDuration::from_secs(60);

#[derive(Debug, thiserror::Error)]
pub enum ScheduleError {
    #[error("invalid cron pattern {0}: {1}")]
    Cron(String, String),
    #[error("unknown time zone {0}")]
    Tz(String),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("{0}")]
    Time(String),
    /// Story 4.1: no schedule has this id.
    #[error("there is no schedule {0}; `agentic schedules list` shows each one with its id")]
    NoSchedule(String),
    /// Story 4.3: a pause or resume that does not fit the schedule's
    /// state, in words; nothing was written.
    #[error("{0}")]
    Refused(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatchUp {
    Once,
    Skip,
    All,
}

impl CatchUp {
    pub fn parse(s: &str) -> CatchUp {
        match s {
            "skip" => CatchUp::Skip,
            "all" => CatchUp::All,
            _ => CatchUp::Once,
        }
    }

    /// The word the store keeps.
    pub fn as_str(&self) -> &'static str {
        match self {
            CatchUp::Once => "once",
            CatchUp::Skip => "skip",
            CatchUp::All => "all",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FireKind {
    OnTime,
    CatchUp,
}

impl FireKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            FireKind::OnTime => "on_time",
            FireKind::CatchUp => "catch_up",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fire {
    pub trigger_id: String,
    pub scheduled_for: Timestamp,
    pub kind: FireKind,
}

/// The first occurrence strictly after `after`, in the trigger's time zone.
pub fn next_after(cron: &str, tz: &str, after: Timestamp) -> Result<Timestamp, ScheduleError> {
    let pattern = croner::Cron::from_str(cron)
        .map_err(|e| ScheduleError::Cron(cron.to_string(), e.to_string()))?;
    let start = jiff_croner::Timestamp::from_millisecond(after.as_millisecond())
        .map_err(|e| ScheduleError::Time(e.to_string()))?
        .in_tz(tz)
        .map_err(|_| ScheduleError::Tz(tz.to_string()))?;
    let next = pattern
        .find_next_occurrence(&start, false)
        .map_err(|e| ScheduleError::Cron(cron.to_string(), e.to_string()))?;
    Timestamp::from_millisecond(next.timestamp().as_millisecond())
        .map_err(|e| ScheduleError::Time(e.to_string()))
}

/// The most runs one catch-up `all` starts (story 4.5): the newest missed
/// fires; the older ones are skipped and logged. Catch-up spends money, so
/// a long sleep of a frequent schedule does not queue hundreds of runs.
pub const MAX_CATCH_UP_RUNS: usize = 10;

/// How many missed times are counted one by one.
const MISSED_BOUND: usize = 10_000;

/// The fires due at `now`, `next_fire` being the first of them.
struct Missed {
    first: Timestamp,
    /// The newest of them, oldest first, at most [`MAX_CATCH_UP_RUNS`].
    newest: Vec<Timestamp>,
    /// How many; only a lower bound when `at_least`.
    count: usize,
    at_least: bool,
}

impl Missed {
    fn last(&self) -> Timestamp {
        self.newest.last().copied().unwrap_or(self.first)
    }

    fn fires(&self) -> MissedFires {
        MissedFires {
            count: u32::try_from(self.count).unwrap_or(u32::MAX),
            at_least: self.at_least,
            first: ts(self.first),
            last: ts(self.last()),
        }
    }
}

/// The newest [`MAX_CATCH_UP_RUNS`] occurrences up to `now`, past the
/// counted bound (`count` of them from `first` to the last of `counted`,
/// the newest ones counted): walked forward from a little before `now`,
/// further back until there are enough.
fn newest_before(
    cron: &str,
    tz: &str,
    first: Timestamp,
    counted: &VecDeque<Timestamp>,
    count: usize,
    now: Timestamp,
) -> Result<VecDeque<Timestamp>, ScheduleError> {
    let last = counted.back().copied().unwrap_or(first);
    let gap = last.duration_since(first).as_secs() / i64::try_from(count).unwrap_or(i64::MAX);
    let mut window = gap
        .max(60)
        .saturating_mul(2 * i64::try_from(MAX_CATCH_UP_RUNS).unwrap_or(i64::MAX));
    loop {
        let start = now.as_second().saturating_sub(window).max(last.as_second());
        // Back at the last counted one: the counted ones come first.
        let joined = start == last.as_second();
        let mut newest = if joined {
            counted.clone()
        } else {
            VecDeque::new()
        };
        let mut cursor =
            Timestamp::from_second(start).map_err(|e| ScheduleError::Time(e.to_string()))?;
        loop {
            let n = next_after(cron, tz, cursor)?;
            if n > now {
                break;
            }
            newest.push_back(n);
            if newest.len() > MAX_CATCH_UP_RUNS {
                newest.pop_front();
            }
            cursor = n;
        }
        if newest.len() >= MAX_CATCH_UP_RUNS || joined {
            return Ok(newest);
        }
        window = window.saturating_mul(2);
    }
}

/// Every occurrence in [`next_fire`, `now`] (`next_fire` is at or before
/// `now`). Counting stops at [`MISSED_BOUND`], so a long sleep cannot spin;
/// the newest ones are then found from just before `now`.
fn missed_fires(
    cron: &str,
    tz: &str,
    next_fire: Timestamp,
    now: Timestamp,
) -> Result<Missed, ScheduleError> {
    let mut newest = VecDeque::from([next_fire]);
    let mut cursor = next_fire;
    let mut count = 1;
    let mut at_least = false;
    loop {
        let n = next_after(cron, tz, cursor)?;
        if n > now {
            break;
        }
        if count >= MISSED_BOUND {
            at_least = true;
            break;
        }
        newest.push_back(n);
        if newest.len() > MAX_CATCH_UP_RUNS {
            newest.pop_front();
        }
        count += 1;
        cursor = n;
    }
    if at_least {
        newest = newest_before(cron, tz, next_fire, &newest, count, now)?;
    }
    Ok(Missed {
        first: next_fire,
        newest: newest.into(),
        count,
        at_least,
    })
}

/// Pure decision: which fires are due at `now`, and the new `next_fire`.
pub fn due(
    cron: &str,
    tz: &str,
    policy: CatchUp,
    next_fire: Timestamp,
    now: Timestamp,
) -> Result<(Vec<(Timestamp, FireKind)>, Timestamp), ScheduleError> {
    if now < next_fire {
        return Ok((Vec::new(), next_fire));
    }
    let missed = missed_fires(cron, tz, next_fire, now)?;
    let new_next = next_after(cron, tz, now)?;
    let last = missed.last();
    let on_time = missed.count == 1 && now.duration_since(last) <= ON_TIME_GRACE;
    let fires = if on_time {
        vec![(last, FireKind::OnTime)]
    } else {
        match policy {
            CatchUp::Once => vec![(last, FireKind::CatchUp)],
            CatchUp::Skip => Vec::new(),
            CatchUp::All => missed
                .newest
                .iter()
                .map(|t| (*t, FireKind::CatchUp))
                .collect(),
        }
    };
    Ok((fires, new_next))
}

pub struct Scheduler {
    clock: Arc<dyn Clock>,
    writer: Writer,
    db: PathBuf,
    trigger_ids: Vec<String>,
}

fn sched_actor() -> Actor {
    Actor::System {
        component: "scheduler".into(),
    }
}

impl Scheduler {
    pub fn new(clock: Arc<dyn Clock>, writer: Writer, db: PathBuf) -> Self {
        Scheduler {
            clock,
            writer,
            db,
            trigger_ids: Vec::new(),
        }
    }

    /// Register (or re-register) a trigger. A trigger already persisted keeps
    /// its `next_fire`, so a restart or wake catches up from persisted state.
    pub fn add_trigger(
        &mut self,
        id: &str,
        cron: &str,
        tz: &str,
        catch_up: CatchUp,
    ) -> Result<(), ScheduleError> {
        let existing = Reader::open(&self.db)?.trigger(id)?;
        let next_fire = match existing.as_ref().and_then(|t| t.next_fire.clone()) {
            // Reuse the persisted fire time only for the same pattern in the same zone.
            Some(n)
                if existing
                    .as_ref()
                    .is_some_and(|t| t.cron == cron && t.tz == tz) =>
            {
                n
            }
            _ => ts(next_after(cron, tz, self.clock.now())?),
        };
        let row = TriggerRow {
            id: id.into(),
            cron: cron.into(),
            tz: tz.into(),
            catch_up: match catch_up {
                CatchUp::Once => "once",
                CatchUp::Skip => "skip",
                CatchUp::All => "all",
            }
            .into(),
            state: existing
                .as_ref()
                .map(|t| t.state.clone())
                .unwrap_or_else(|| "active".into()),
            next_fire: Some(next_fire),
            last_fired: existing.and_then(|t| t.last_fired),
        };
        self.writer
            .exec(sched_actor(), WriteCommand::UpsertTrigger { trigger: row })?;
        if !self.trigger_ids.iter().any(|t| t == id) {
            self.trigger_ids.push(id.to_string());
        }
        Ok(())
    }

    /// One tick: evaluate every active trigger against the clock and persist
    /// each fire with the new `next_fire` before returning it.
    pub fn tick(&self) -> Result<Vec<Fire>, ScheduleError> {
        let reader = Reader::open(&self.db)?;
        let now = self.clock.now();
        let mut out = Vec::new();
        for id in &self.trigger_ids {
            let Some(t) = reader.trigger(id)? else {
                continue;
            };
            if t.state != "active" {
                continue;
            }
            let Some(next) = t.next_fire.as_deref() else {
                continue;
            };
            let next: Timestamp = next
                .parse()
                .map_err(|e: jiff::Error| ScheduleError::Time(e.to_string()))?;
            let (fires, new_next) = due(&t.cron, &t.tz, CatchUp::parse(&t.catch_up), next, now)?;
            if fires.is_empty() && new_next != next {
                // Skipped (policy skip): persist the new next fire only.
                let mut row = t.clone();
                row.next_fire = Some(ts(new_next));
                self.writer
                    .exec(sched_actor(), WriteCommand::UpsertTrigger { trigger: row })?;
            }
            for (at, kind) in fires {
                self.writer.exec(
                    sched_actor(),
                    WriteCommand::RecordFire {
                        trigger_id: id.clone(),
                        scheduled_for: ts(at),
                        kind: kind.as_str().into(),
                        next_fire: ts(new_next),
                    },
                )?;
                out.push(Fire {
                    trigger_id: id.clone(),
                    scheduled_for: at,
                    kind,
                });
            }
        }
        Ok(out)
    }

    /// The earliest persisted `next_fire` among active triggers.
    pub fn earliest_next(&self) -> Result<Option<Timestamp>, ScheduleError> {
        let reader = Reader::open(&self.db)?;
        let mut best: Option<Timestamp> = None;
        for id in &self.trigger_ids {
            if let Some(t) = reader.trigger(id)?
                && t.state == "active"
                && let Some(n) = t.next_fire.and_then(|n| n.parse::<Timestamp>().ok())
            {
                best = Some(best.map_or(n, |b| b.min(n)));
            }
        }
        Ok(best)
    }

    /// The loop: tick, then sleep until the next fire or at most 30 s. A wall
    /// clock that moved much further than the monotonic clock (the Mac slept)
    /// is logged; the catch-up itself comes from the persisted `next_fire`.
    pub async fn run<F>(
        self,
        cancel: CancellationToken,
        mut on_fire: F,
    ) -> Result<(), ScheduleError>
    where
        F: FnMut(&Fire, Option<jiff::SignedDuration>) + Send,
    {
        let mut last_wall = self.clock.now();
        let mut last_mono = Instant::now();
        loop {
            let wall = self.clock.now();
            let mono = Instant::now();
            let wall_delta = wall.duration_since(last_wall);
            let mono_delta = jiff::SignedDuration::try_from(mono - last_mono)
                .unwrap_or(jiff::SignedDuration::ZERO);
            let jump = if wall_delta - mono_delta > jiff::SignedDuration::from_secs(5) {
                tracing::info!(
                    wall_secs = wall_delta.as_secs(),
                    mono_secs = mono_delta.as_secs(),
                    "wall clock jumped (sleep/wake?)"
                );
                Some(wall_delta - mono_delta)
            } else {
                None
            };
            last_wall = wall;
            last_mono = mono;
            for f in self.tick()? {
                on_fire(&f, jump);
            }
            let sleep = match self.earliest_next()? {
                Some(n) => {
                    let until = n.duration_since(self.clock.now());
                    if until <= jiff::SignedDuration::ZERO {
                        Duration::from_millis(10)
                    } else {
                        Duration::try_from(until).unwrap_or(MAX_TICK).min(MAX_TICK)
                    }
                }
                None => MAX_TICK,
            };
            tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                _ = tokio::time::sleep(sleep) => {}
            }
        }
    }
}

// ------------------------------------------------------------------ the loop
//
// Epic 4 story 1 (AD-8, AD-18, AD-19, AD-20, AD-40, AD-41, AD-42; owner
// answers 2026-12-12): the loop `agentic serve` runs over the project's
// triggers table. Each tick it takes a stop request for this process, syncs
// the `schedule:` triggers of the config into the table, fires the due ones
// through the run-driving port, and drives what a running process would
// otherwise wait for: overdue person reviews, due fan-in deadlines of runs
// nobody drives, pending hand-offs and the oldest queued run of each idle
// workflow. It never takes a person's decision: it starts runs (as
// `System(scheduler)`) and records outcomes the engine's rules give.

/// One `schedule:` trigger of the config: its workflow, its index in that
/// workflow's `triggers:` list, its cron, its zone (the company's unless
/// the trigger names one) and its catch-up policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleSpec {
    pub workflow: String,
    pub index: u32,
    pub cron: String,
    pub timezone: String,
    pub catch_up: CatchUp,
}

/// The config's schedules as the loop reads them at each tick: the
/// triggers of a valid snapshot, or `Invalid` when there is no valid
/// snapshot (every row is then paused `invalid-config`, none removed),
/// with the loader's problems (Q8 addendum).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleConfig {
    /// Schedules only (no event trigger; the default depth limit).
    Valid(Vec<ScheduleSpec>),
    Invalid(Vec<ConfigProblem>),
    /// Story 4.15: a valid snapshot's schedules and event triggers, and
    /// the company's `max_chain_depth` (AD-44).
    Triggers {
        schedules: Vec<ScheduleSpec>,
        events: Vec<EventSpec>,
        max_chain_depth: u8,
    },
}

/// Story 4.15 (AD-44): one `event:` trigger of the config: its workflow,
/// its index in that workflow's `triggers:` list, its `on`, its `only_if`
/// (`succeeded` or `any`) and whether its source is another team's (a
/// document's: the team of every workflow that versions it; an unknown
/// source counts as another team's).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventSpec {
    pub workflow: String,
    pub index: u32,
    pub on: String,
    pub only_if: String,
    pub cross_team: bool,
}

/// AD-44's default chain depth limit.
pub const DEFAULT_MAX_CHAIN_DEPTH: u8 = 3;

/// Story 4.15: an event trigger in words, e.g. "When workflow `x`
/// completes successfully · from another department".
pub fn event_words(on: &str, only_if: &str, cross_team: bool) -> String {
    let ends = if only_if == "any" {
        "ends, whatever its outcome"
    } else {
        "completes successfully"
    };
    let mut words = match on.split_once(':') {
        Some(("workflow_completed", wf)) => format!("When workflow `{wf}` {ends}"),
        Some(("step_completed", at)) => match at.split_once('/') {
            Some((wf, step)) => format!("When step `{step}` of workflow `{wf}` {ends}"),
            None => format!("When `{at}` {ends}"),
        },
        Some(("document_updated", doc)) => format!("When document `{doc}` is updated"),
        _ => format!("When `{on}` happens"),
    };
    if cross_team {
        words.push_str(" · from another department");
    }
    words
}

/// Story 4.1, Q8 addendum: one problem of a config that does not load: the
/// project-relative file and the loader's finding (a failure to load at
/// all names the project). The finding quotes the project's files, so it
/// reaches a person only as a notice's untrusted detail (AD-10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigProblem {
    pub file: String,
    pub message: String,
}

/// Story 4.3 (DR-323): "`agentic validate <project>`" with the project's
/// folder as given, safe to paste (story 12.43).
pub fn validate_words(project: &Path) -> String {
    am_domain::shell::agentic("validate", "", project, "")
}

/// Story 4.1, Q8 addendum: the notice of a pause event, `paused` schedules
/// moved into `paused:invalid-config` by a config with `problems`. The
/// title and body are the app's words (the files named, the commands that
/// exist, since story 4.3 with the real project folder, DR-323); the
/// loader's findings go only into the untrusted detail.
pub fn config_notice(paused: usize, problems: &[ConfigProblem], project: &Path) -> NewNotice {
    let id = new_id();
    let mut files: Vec<&str> = problems.iter().map(|p| p.file.as_str()).collect();
    files.sort_unstable();
    files.dedup();
    let files = match files.as_slice() {
        [] => "the project's config".to_string(),
        [one] => one.to_string(),
        many => many.join(", "),
    };
    let count = if paused == 1 {
        "1 schedule was".to_string()
    } else {
        format!("{paused} schedules were")
    };
    let body = format!(
        "{count} paused because the project's config does not load (the problem is in {files}; the detail shows what the config check found). Run {} to see each problem with its fix. After the fix, paused schedules stay paused until a person resumes each one; `agentic schedules list` shows them.",
        validate_words(project)
    );
    let detail = problems
        .iter()
        .map(|p| format!("{}: {}", p.file, p.message))
        .collect::<Vec<_>>()
        .join("\n");
    NewNotice {
        detail: am_domain::UntrustedData::text(format!("notice:{id}"), detail),
        id,
        kind: NOTICE_CONFIG_INVALID.into(),
        title: "Schedules paused: the project's config does not load".into(),
        body,
    }
}

/// Owner answer (2), PR 138: the notice for one schedule paused because its
/// timing cannot be worked out, in a config that otherwise loads. The cron,
/// the zone and the error (config text) are only in the untrusted detail.
pub fn schedule_notice(spec: &ScheduleSpec, error: &str, project: &Path) -> NewNotice {
    let id = new_id();
    let named = am_store::scheduled_words(&spec.workflow);
    // Story 12.26: a Source has one trigger, not a list.
    let (at, subject) = match am_domain::source_of_workflow(&spec.workflow) {
        Some(_) => ("`trigger:` in its file".to_string(), named.clone()),
        None => (
            format!("trigger {} in its `triggers:` list", spec.index),
            format!("{named} trigger {}", spec.index),
        ),
    };
    let body = format!(
        "The schedule of {named} ({at}) was paused: its timing cannot be worked out from its cron and time zone (the detail shows them and why). Fix that trigger's `cron:` or `timezone:` and run {}; the schedule then stays paused until a person resumes it, and `agentic schedules list` shows it.",
        validate_words(project)
    );
    let detail = format!(
        "cron: {}\ntimezone: {}\nproblem: {error}",
        spec.cron, spec.timezone
    );
    NewNotice {
        detail: am_domain::UntrustedData::text(format!("notice:{id}"), detail),
        id,
        kind: NOTICE_SCHEDULE_INVALID.into(),
        title: format!("Schedule paused: {subject} has timing that cannot be worked out"),
        body,
    }
}

/// Story 4.5: the log line naming the fires missed while asleep or closed.
fn log_missed(row: &ScheduleRow, missed: &Missed) {
    tracing::info!(
        trigger = %row.id,
        workflow = %row.workflow,
        missed = missed.count,
        first = %ts(missed.first),
        last = %ts(missed.last()),
        catch_up = %row.catch_up,
        "schedule fires were missed (the Mac slept or the app was not running)"
    );
}

/// Where the loop reads the config, at each tick.
pub type ConfigSource = Arc<dyn Fn() -> ScheduleConfig + Send + Sync>;

/// The stop request the loop watches for (AD-20): the serve holder's
/// runtime folder, pid and lock-record start time, and (story 4.4) the
/// person the taken request is persisted as: the request is owner-only,
/// fresh, single-use and names this process (`am_store::StopRequest`), so
/// it is the owner's `agentic stop`.
#[derive(Debug, Clone)]
pub struct StopWatch {
    pub layout: RuntimeLayout,
    pub pid: u32,
    pub started_at: String,
    pub owner: Actor,
}

/// The hold after a stop that could not be saved; the store's since story
/// 12.39, whose writer asks it too.
pub use am_store::UnsavedStop;

/// What the loop is built from.
pub struct LoopParts {
    pub clock: Arc<dyn Clock>,
    pub store: Arc<Store>,
    pub driver: Arc<dyn RunDriver>,
    pub config: ConfigSource,
    pub stop: Option<StopWatch>,
    /// Story 4.3 (DR-323): the project's folder as a person gives it, named
    /// in a notice's `agentic validate` command.
    pub project: PathBuf,
}

/// One schedule as `agentic schedules list` and the API show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleEntry {
    pub id: String,
    pub workflow: String,
    pub index: u32,
    pub cron: String,
    pub timezone: String,
    pub catch_up: CatchUp,
    pub words: String,
    /// `active`, `paused:owner` or `paused:invalid-config`.
    pub state: String,
    pub next_fire: Option<String>,
    pub last_fired: Option<String>,
    /// How to resume it, while it is paused.
    pub resume: Option<String>,
    /// Story 4.4: while Stop everything holds an `active` schedule (one
    /// resumed during the hold), the words saying it is held.
    pub held: Option<String>,
    /// Story 4.15: an event trigger's `on` (`None` for a schedule, whose
    /// cron and zone an event trigger leaves empty).
    pub event: Option<String>,
    /// Story 4.15: an event trigger from another department's source,
    /// resumed only in the app with its confirm token.
    pub cross_team: bool,
}

/// Story 4.4 (default pending owner): the words of an active schedule
/// Stop everything holds.
pub const HELD_WORDS: &str =
    "held: Stop everything holds it, so it does not fire until `agentic stop --release`";

/// The fire of `row` due at `at`, started at `now`, the next one being at
/// `next`; `missed` when it makes up for missed ones. Its day is a calendar
/// day of the schedule's zone, so one of 23 hours holds a daily fire too.
fn fire_of(
    row: &ScheduleRow,
    at: Timestamp,
    now: Timestamp,
    next: Timestamp,
    missed: Option<MissedFires>,
) -> Result<am_domain::Fire, ScheduleError> {
    let day_from = now
        .in_tz(&row.tz)
        .map_err(|_| ScheduleError::Tz(row.tz.clone()))?
        .checked_sub(jiff::Span::new().days(1))
        .map_err(|e| ScheduleError::Time(e.to_string()))?;
    Ok(am_domain::Fire {
        scheduled_for: ts(at),
        day_from: ts(day_from.timestamp()),
        next_fire: ts(next),
        missed,
        later: Vec::new(),
        dropped: None,
    })
}

/// The catch-up policy `row` goes by. Story 12.26: a load reads what is
/// there now, so a Source starts at most one for all the fires it missed,
/// and `all` is `once` for it.
fn policy_of(row: &ScheduleRow) -> CatchUp {
    match CatchUp::parse(&row.catch_up) {
        CatchUp::All if am_domain::source_of_workflow(&row.workflow).is_some() => CatchUp::Once,
        policy => policy,
    }
}

fn entry_of(row: ScheduleRow, stopped: bool) -> ScheduleEntry {
    let catch_up = CatchUp::parse(&row.catch_up);
    // Story 4.3 (DR-318): the command refuses while `agentic serve` holds
    // the project, so the words say so.
    let resume = row.state.starts_with("paused").then(|| {
        format!(
            "`agentic schedules resume {}`, with `agentic serve` stopped first (it refuses while serve holds the project)",
            row.id
        )
    });
    let held = (stopped && row.state == ACTIVE).then(|| HELD_WORDS.to_string());
    ScheduleEntry {
        held,
        words: describe(&row.cron, policy_of(&row)),
        id: row.id,
        workflow: row.workflow,
        index: row.index,
        cron: row.cron,
        timezone: row.tz,
        catch_up,
        state: row.state,
        next_fire: row.next_fire,
        last_fired: row.last_fired,
        resume,
        event: None,
        cross_team: false,
    }
}

fn event_entry_of(row: am_store::EventTriggerRow, stopped: bool) -> ScheduleEntry {
    let resume = row.state.starts_with("paused").then(|| {
        if row.cross_team {
            format!(
                "resume {} in the app, or run `agentic schedules resume {}` yourself in a terminal (with `agentic serve` stopped): it starts runs from another department's event, so each asks you to confirm (AD-15)",
                row.id, row.id
            )
        } else {
            format!(
                "`agentic schedules resume {}`, with `agentic serve` stopped first (it refuses while serve holds the project)",
                row.id
            )
        }
    });
    let held = (stopped && row.state == ACTIVE).then(|| HELD_WORDS.to_string());
    ScheduleEntry {
        held,
        words: event_words(&row.on, &row.only_if, row.cross_team),
        id: row.id,
        workflow: row.workflow,
        index: row.index,
        cron: String::new(),
        timezone: String::new(),
        catch_up: CatchUp::Once,
        state: row.state,
        next_fire: None,
        last_fired: row.last_fired,
        resume,
        event: Some(row.on),
        cross_team: row.cross_team,
    }
}

/// Every schedule, by workflow, then index, with its words.
pub fn list(reader: &Reader) -> Result<Vec<ScheduleEntry>, ScheduleError> {
    let stopped = reader.global_stop()?.is_some();
    let mut out: Vec<ScheduleEntry> = reader
        .schedules()?
        .into_iter()
        .map(|row| entry_of(row, stopped))
        .collect();
    out.extend(
        reader
            .event_triggers()?
            .into_iter()
            .map(|row| event_entry_of(row, stopped)),
    );
    out.sort_by(|a, b| (&a.workflow, a.index).cmp(&(&b.workflow, b.index)));
    Ok(out)
}

/// Story 4.4 (AD-20 as amended 2026-12-12; default (3) pending owner): a
/// person's release of Stop everything at `now`. Every `active` schedule
/// whose next fire fell due during the hold has that fire skipped and
/// logged (reason `stopped`, never caught up) and its next fire computed
/// from `now`; no schedule is resumed; the flag is cleared. The writer
/// refuses anyone but a person, and a release while nothing holds, with
/// nothing written. Returns how many fires were skipped.
pub fn release_stop(store: &Store, by: Actor, now: Timestamp) -> Result<usize, ScheduleError> {
    release_stop_with(&store.reader()?, &store.writer(), by, now)
}

/// [`release_stop`] through a reader and a writer of the same store.
pub fn release_stop_with(
    reader: &Reader,
    writer: &Writer,
    by: Actor,
    now: Timestamp,
) -> Result<usize, ScheduleError> {
    let mut skipped = Vec::new();
    for row in reader
        .schedules()?
        .into_iter()
        .filter(|r| r.state == ACTIVE)
    {
        let Some(next) = row.next_fire.as_deref() else {
            continue;
        };
        let Ok(due) = next.parse::<Timestamp>() else {
            continue;
        };
        if due > now {
            continue;
        }
        // A cron that cannot be computed keeps its row as it is; the loop
        // pauses it with its own notice.
        let Ok(after) = next_after(&row.cron, &row.tz, now) else {
            continue;
        };
        let missed = missed_fires(&row.cron, &row.tz, due, now)?.fires();
        skipped.push(am_store::HeldFire {
            missed,
            trigger_id: row.id,
            scheduled_for: ts(due),
            next_fire: ts(after),
        });
    }
    let count = skipped.len();
    writer.exec(by, WriteCommand::ReleaseGlobalStop { skipped })?;
    Ok(count)
}

/// Story 5.6 (DR-248; owner, 2026-12-02; AD-8, AD-28): Stop everything's
/// waiting runs. Cancels, as the person `by`, each run that waits for a
/// person and is not in `driven` (one driven is its driver's to stop at a
/// safe point), with its Inbox item closed `run_cancelled`; `only` names
/// the runs to look at (`None`: all). Returns how many were cancelled and
/// how many could not be (each logged).
pub fn cancel_waiting(
    reader: &Reader,
    writer: &Writer,
    by: &Actor,
    driven: &[String],
    only: Option<&[String]>,
) -> Result<(u32, u32), StoreError> {
    let (cancelled, failed) = cancel_waiting_report(reader, writer, by, driven, only, &[])?;
    for (_, why) in &failed {
        tracing::warn!(error = %why, "Stop everything could not cancel a waiting run");
    }
    Ok((cancelled, u32::try_from(failed.len()).unwrap_or(u32::MAX)))
}

/// Story 5.38 (DR-494): [`cancel_waiting`] that logs nothing and names each
/// run it could not cancel, with why, and leaves the runs in `skip` alone.
pub fn cancel_waiting_report(
    reader: &Reader,
    writer: &Writer,
    by: &Actor,
    driven: &[String],
    only: Option<&[String]>,
    skip: &[String],
) -> Result<(u32, Vec<(String, String)>), StoreError> {
    let runs = reader.waiting_runs()?;
    Ok(cancel_runs(runs, writer, by, driven, only, skip))
}

/// Epic connectors-sources story 65, option B (owner, 2027-01-02: "a Stop all
/// through the server also cancels an interrupted run whose hand-off is held
/// for an AI review, the same as `agentic stop` with no server does"):
/// [`cancel_waiting_report`] for those runs, so that no `agentic resume`
/// starts one again after the release. A run that began since the stop
/// (`unsaved`: one that could not be saved too) is not its to cancel.
pub fn cancel_interrupted_report(
    reader: &Reader,
    writer: &Writer,
    by: &Actor,
    driven: &[String],
    only: Option<&[String]>,
    skip: &[String],
    unsaved: &UnsavedStop,
) -> Result<(u32, Vec<(String, String)>), StoreError> {
    let mut runs = Vec::new();
    for id in reader.runs_held_for_an_ai()? {
        if reader.began_before_a_stop(&id, unsaved)? {
            runs.push(id);
        }
    }
    Ok(cancel_runs(runs, writer, by, driven, only, skip))
}

fn cancel_runs(
    runs: Vec<String>,
    writer: &Writer,
    by: &Actor,
    driven: &[String],
    only: Option<&[String]>,
    skip: &[String],
) -> (u32, Vec<(String, String)>) {
    let (mut cancelled, mut failed) = (0, Vec::new());
    for run_id in runs {
        if driven.contains(&run_id)
            || skip.contains(&run_id)
            || only.is_some_and(|o| !o.contains(&run_id))
        {
            continue;
        }
        let done = writer.exec(
            by.clone(),
            WriteCommand::StopRun {
                run_id: run_id.clone(),
                calls: vec![],
                by: am_store::StopBy::Direct,
                nonce: None,
            },
        );
        match done {
            Ok(()) => cancelled += 1,
            Err(e) => failed.push((run_id, e.to_string())),
        }
    }
    (cancelled, failed)
}

/// Story 5.38 (DR-494): how many times the loop tries to cancel one waiting
/// run before it gives up and says so, once.
pub const CANCEL_TRIES: u32 = 5;

/// What the loop's log calls a run that it cancels for a stop.
const WAITING: &str = "waiting run";
const INTERRUPTED: &str = "interrupted run";

/// The resume of the schedule `trigger_id` by `by` at `now`: `active`, its
/// next fire computed from `now` (the paused time is not caught up). Only a
/// person's is taken: the writer refuses any other actor, with nothing
/// written (this module never names a person's actor; AD-8). Story 4.3:
/// refused, with nothing written, for a schedule that is `active` already.
/// A schedule paused `invalid-config` may be resumed (story 4.1's rule: the
/// loop never resumes it after a fix); while its config is still invalid
/// the loop pauses it again at its next tick.
pub fn resume_trigger(
    store: &Store,
    by: Actor,
    trigger_id: &str,
    now: Timestamp,
) -> Result<(), ScheduleError> {
    resume_trigger_with(&store.reader()?, &store.writer(), by, trigger_id, now)
}

/// [`resume_trigger`] through a reader and a writer of the same store (the
/// server holds no `Store`).
pub fn resume_trigger_with(
    reader: &Reader,
    writer: &Writer,
    by: Actor,
    trigger_id: &str,
    now: Timestamp,
) -> Result<(), ScheduleError> {
    let Some(row) = reader.trigger(trigger_id)? else {
        return Err(ScheduleError::NoSchedule(trigger_id.to_string()));
    };
    if row.state == ACTIVE {
        return Err(ScheduleError::Refused(format!(
            "refused: the schedule {trigger_id} is active already; nothing was written"
        )));
    }
    // Story 4.15 (AD-15, AD-44): an event trigger; one from another
    // department's source only through the app's confirm token.
    if let Some(event) = reader
        .event_triggers()?
        .into_iter()
        .find(|e| e.id == trigger_id)
    {
        if event.cross_team {
            return Err(ScheduleError::Refused(format!(
                "refused: the trigger {trigger_id} starts runs from another department's event (`{}`), which widens what it may start (AD-15, AD-44); resume it in the app (a one-time token) or with `agentic schedules resume` in a terminal (you type the confirmation); nothing was written",
                event.on
            )));
        }
        writer.exec(
            by,
            WriteCommand::ResumeEventTrigger {
                trigger_id: trigger_id.to_string(),
                confirmed: false,
            },
        )?;
        return Ok(());
    }
    let next = next_after(&row.cron, &row.tz, now)?;
    writer.exec(
        by,
        WriteCommand::ResumeTrigger {
            trigger_id: trigger_id.to_string(),
            next_fire: ts(next),
        },
    )?;
    Ok(())
}

/// Story 4.15 (AD-15, AD-44): a person's confirmed resume of an event
/// trigger (the API's, after its confirm token): `active`. The writer
/// refuses anyone but a person, with nothing written.
pub fn resume_trigger_confirmed(
    store: &Store,
    by: Actor,
    trigger_id: &str,
) -> Result<(), ScheduleError> {
    resume_trigger_confirmed_with(&store.writer(), by, trigger_id)
}

/// [`resume_trigger_confirmed`] through a writer (the server holds no
/// `Store`).
pub fn resume_trigger_confirmed_with(
    writer: &Writer,
    by: Actor,
    trigger_id: &str,
) -> Result<(), ScheduleError> {
    writer.exec(
        by,
        WriteCommand::ResumeEventTrigger {
            trigger_id: trigger_id.to_string(),
            confirmed: true,
        },
    )?;
    Ok(())
}

/// Story 4.3 (AD-8, AD-15): a person pauses the `active` schedule
/// `trigger_id` (`paused:owner`, audited `trigger.paused` with reason
/// owner). Refused, with nothing written, for anyone but a person, an
/// unknown id and a schedule that is not active.
pub fn pause_trigger(store: &Store, by: Actor, trigger_id: &str) -> Result<(), ScheduleError> {
    pause_trigger_with(&store.reader()?, &store.writer(), by, trigger_id)
}

/// [`pause_trigger`] through a reader and a writer of the same store.
pub fn pause_trigger_with(
    reader: &Reader,
    writer: &Writer,
    by: Actor,
    trigger_id: &str,
) -> Result<(), ScheduleError> {
    let Some(row) = reader.trigger(trigger_id)? else {
        return Err(ScheduleError::NoSchedule(trigger_id.to_string()));
    };
    if row.state != ACTIVE {
        return Err(ScheduleError::Refused(format!(
            "refused: the schedule {trigger_id} is {} already, not active; nothing was written",
            row.state
        )));
    }
    writer.exec(
        by,
        WriteCommand::OwnerPauseTrigger {
            trigger_id: trigger_id.to_string(),
        },
    )?;
    Ok(())
}

/// The scheduler loop of a project (see the section's notes).
pub struct ScheduleLoop {
    parts: LoopParts,
    /// Story 4.4: Stop everything holds (the persisted flag, read every
    /// tick): nothing starts on its own. [`Self::held`] asks both holds.
    held: bool,
    /// A stop whose flag could not be persisted was taken, by this loop or
    /// (story 12.32) by the app: the loop holds until it restarts.
    unpersisted: UnsavedStop,
    /// Story 5.6: the runs a taken stop found driven and that are not let
    /// go yet; one that then waits for a person is cancelled.
    stopping: Vec<String>,
    /// Story 12.42: since when (or since which try) a stop that could not be
    /// saved has owed the queued runs their cancel.
    queued_owed: Option<Timestamp>,
    /// Story 5.6: the last stop has not read the waiting runs yet.
    waiting_owed: bool,
    /// Story 5.38: the persisted flag has been read once since this loop
    /// began; one found set then owes the waiting runs their cancel.
    looked: bool,
    /// Story 5.38: how many times each run's cancel failed during this
    /// hold, and the runs given up on.
    tries: std::collections::HashMap<String, u32>,
    given_up: Vec<String>,
    /// The config last synced into the triggers table: an unchanged config
    /// is not synced again.
    synced: Option<ScheduleConfig>,
    /// What was logged already, so a failure that repeats every tick is
    /// logged once.
    warned: std::collections::HashSet<String>,
}

/// How often `run` ticks: the stop request is polled at least this often.
pub const LOOP_TICK: Duration = Duration::from_secs(1);

/// Story 12.42: how often the cancel that a stop which could not be saved
/// owes the queued runs is tried again.
const QUEUED_CANCEL_EVERY: jiff::SignedDuration = jiff::SignedDuration::from_secs(5);

impl ScheduleLoop {
    pub fn new(parts: LoopParts) -> ScheduleLoop {
        ScheduleLoop {
            unpersisted: parts.store.unsaved_stop(),
            parts,
            held: false,
            stopping: Vec::new(),
            queued_owed: None,
            waiting_owed: false,
            looked: false,
            tries: std::collections::HashMap::new(),
            given_up: Vec::new(),
            synced: None,
            warned: std::collections::HashSet::new(),
        }
    }

    /// Story 12.32: `unsaved` is the hold that the server's other tasks set
    /// too, in place of one of this loop's own.
    pub fn holding(mut self, unsaved: UnsavedStop) -> ScheduleLoop {
        self.unpersisted = unsaved;
        self
    }

    /// Whether Stop everything holds (story 4.4: the persisted flag, as of
    /// the last tick; story 12.32: a stop that could not be saved, as of now):
    /// the loop starts nothing on its own.
    pub fn held(&self) -> bool {
        self.held || self.unpersisted.holds()
    }

    /// The hold after a stop that could not be saved, shared.
    pub fn unsaved_stop(&self) -> UnsavedStop {
        self.unpersisted.clone()
    }

    /// Story 4.4: the persisted flag, read now; an unreadable store holds
    /// (fails closed).
    fn read_hold(&mut self) {
        let persisted = match self.parts.store.reader().and_then(|r| r.global_stop()) {
            Ok(flag) => {
                // DR-494: a server that starts while the stop holds still
                // owes the waiting runs their cancel (it was owed in
                // memory only). Only this first look: a run that begins to
                // wait later is a person's own start.
                if !self.looked {
                    self.looked = true;
                    self.waiting_owed |= flag.is_some();
                }
                flag.is_some()
            }
            Err(e) => {
                self.warn_once(format!(
                    "the stop flag cannot be read ({e}), so the loop starts nothing this tick"
                ));
                true
            }
        };
        self.held = persisted;
    }

    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.parts.store.writer().exec(sched_actor(), cmd)
    }

    /// One tick (see the section's notes). Each phase runs whatever the
    /// others did: a phase's error is logged (once while it repeats) and the
    /// tick goes on; the first error is returned.
    pub async fn tick(&mut self) -> Result<(), ScheduleError> {
        self.take_stop();
        self.read_hold();
        self.cancel_let_go();
        let now = self.parts.clock.now();
        self.cancel_queued_owed(now);
        let mut first: Option<ScheduleError> = None;
        let sync = self.sync(now).await;
        self.note("sync", sync, &mut first);
        let fire = self.fire(now).await;
        self.note("fire", fire, &mut first);
        if !self.held() {
            let at = ts(now);
            // DR-264: a person's review past its due time.
            let expired = crate::review::expire_overdue(&self.parts.store, &at)
                .map(|_| ())
                .map_err(ScheduleError::from);
            self.note("reviews", expired, &mut first);
            // DR-252: a due fan-in deadline of a run nobody drives.
            let joins = crate::fanout::decide_due_joins(
                &self.parts.store,
                &at,
                &self.parts.driver.driving(),
            )
            .map(|_| ())
            .map_err(ScheduleError::from);
            self.note("joins", joins, &mut first);
            // DR-261, DR-262: pending hand-offs, then each idle workflow's
            // oldest queued run.
            let delivered = crate::handoff::deliver_pending(&self.parts.store)
                .map(|_| ())
                .map_err(ScheduleError::from);
            self.note("hand-offs", delivered, &mut first);
            let queued = self.start_queued().await;
            self.note("queued", queued, &mut first);
        }
        first.map_or(Ok(()), Err)
    }

    /// Logs a phase's error once while it repeats; keeps the first.
    fn note(
        &mut self,
        phase: &str,
        done: Result<(), ScheduleError>,
        first: &mut Option<ScheduleError>,
    ) {
        if let Err(e) = done {
            self.warn_once(format!("the scheduler's {phase} failed: {e}"));
            first.get_or_insert(e);
        }
    }

    fn warn_once(&mut self, words: String) {
        if self.warned.insert(words.clone()) {
            tracing::warn!("{words}");
        }
    }

    /// The loop of `agentic serve`: a tick every [`LOOP_TICK`] until its
    /// task is aborted; a tick's error is logged and the loop goes on.
    pub async fn run(mut self) {
        loop {
            // Each phase's error was logged by the tick.
            let _ = self.tick().await;
            tokio::time::sleep(LOOP_TICK).await;
        }
    }

    /// AD-20: a stop request for this process (taken whether or not the
    /// flag holds already: a second `agentic stop` stops the runs started
    /// since) persists the global stop flag as the owner, with the
    /// request's nonce (story 4.4: every active schedule `paused:stop`, the
    /// flag kept across restarts), then cancels every run it drives. A flag
    /// that cannot be written still holds this loop until it restarts.
    fn take_stop(&mut self) {
        let Some(w) = &self.parts.stop else {
            return;
        };
        let Some(nonce) = am_store::take_serve_stop_request(&w.layout, w.pid, &w.started_at) else {
            return;
        };
        let owner = w.owner.clone();
        let persisted = self.parts.store.writer().exec(
            owner.clone(),
            WriteCommand::SetGlobalStop { nonce: Some(nonce) },
        );
        let saved = persisted.is_ok();
        if let Err(e) = persisted {
            tracing::error!(
                "agentic stop: the stop flag could not be written ({e}); this server starts nothing until it restarts"
            );
            // Before the loads are told below: one asked for after that sees
            // this.
            self.unpersisted.hold();
        }
        // Story 12.32 (DR-589): the release is named only where it ends the
        // hold.
        let until = match (saved, self.unpersisted.holds()) {
            (true, false) => "until `agentic stop --release`",
            (true, true) => {
                "until `agentic stop --release` and a restart of this server (an earlier stop could not be saved, and only a restart ends that one)"
            }
            (false, _) => "until this server restarts",
        };
        // Story 12.42: and what such a stop may not prevent.
        let queued = match self.parts.store.unsaved_stop().can_start() {
            Some(words) => format!(". {words}"),
            None => String::new(),
        };
        tracing::warn!(
            "agentic stop: every run this server drives is stopped at its next safe point, and nothing starts on its own {until}{queued}"
        );
        let driven = self.parts.driver.driving();
        self.parts.driver.cancel_all();
        self.held = true;
        self.stopping = driven;
        // A second stop is a fresh request (DR-494): what the first gave up
        // on is tried again, and its failures are logged again.
        self.tries.clear();
        self.given_up.clear();
        self.warned.retain(|w| !w.starts_with("agentic stop:"));
        self.waiting_owed = true;
        self.cancel_owed(&owner);
    }

    /// Story 12.42 (DR-621): while a stop that could not be saved still owes
    /// the queued runs their cancel, the store's writer is asked to try again
    /// every [`QUEUED_CANCEL_EVERY`]; the log says when it is done.
    fn cancel_queued_owed(&mut self, now: Timestamp) {
        const FAILED: &str = "the queued and interrupted runs";
        let unsaved = self.parts.store.unsaved_stop();
        if unsaved.owes_cancel() {
            let since = *self.queued_owed.get_or_insert(now);
            // A clock that was set back does not put the next try off.
            if now >= since && now.duration_since(since) < QUEUED_CANCEL_EVERY {
                return;
            }
            self.queued_owed = Some(now);
            if let Err(e) = self.parts.store.writer().cancel_owed_runs() {
                self.warn_once(format!(
                    "{FAILED} of a stop that could not be saved are not all cancelled ({e}). {}",
                    unsaved.can_start().unwrap_or_default()
                ));
            }
        }
        if self.queued_owed.is_some() && !unsaved.owes_cancel() {
            self.queued_owed = None;
            self.warned.retain(|w| !w.starts_with(FAILED));
            tracing::info!("{FAILED} of a stop that could not be saved are cancelled");
        }
    }

    /// The first cancel of the waiting runs (and, story 65, the interrupted
    /// ones held for an AI review) a stop owes. When the runs
    /// cannot be read it is still owed at the next tick; one that could not
    /// be cancelled is tried again with the late ones.
    fn cancel_owed(&mut self, owner: &Actor) {
        let driven = self.parts.driver.driving();
        match self.cancel_waiting(owner, &driven, None) {
            Ok(retry) => {
                self.waiting_owed = false;
                self.keep_trying(retry);
            }
            // The runs cannot be read: owed again at the next tick, a
            // limited number of times.
            Err(()) => self.waiting_owed = self.may_retry("", WAITING),
        }
    }

    fn keep_trying(&mut self, runs: Vec<String>) {
        for id in runs {
            if !self.stopping.contains(&id) {
                self.stopping.push(id);
            }
        }
    }

    /// Counts a failure of `id`'s cancel (the empty id: the waiting runs
    /// could not be read); whether it is tried again. At the limit it is
    /// given up on, with one line saying so. `kind`: [`WAITING`] or
    /// [`INTERRUPTED`].
    fn may_retry(&mut self, id: &str, kind: &str) -> bool {
        let tries = self.tries.entry(id.to_string()).or_insert(0);
        *tries += 1;
        if *tries < CANCEL_TRIES {
            return true;
        }
        if !self.given_up.iter().any(|g| g == id) {
            self.given_up.push(id.to_string());
            let what = if id.is_empty() {
                "the waiting runs".to_string()
            } else {
                format!("{kind} {id}")
            };
            let left = if kind == INTERRUPTED {
                "`agentic resume` can still start it again until you stop again"
            } else {
                "a run that waits for you can still be answered from its Inbox item until you stop again"
            };
            self.warn_once(format!(
                "agentic stop: gave up cancelling {what} after {CANCEL_TRIES} tries; {left}"
            ));
        }
        false
    }

    /// Story 5.6: a run the stop found driven, let go since: cancelled if it
    /// waits for a person now. One that could not be is tried again.
    fn cancel_let_go(&mut self) {
        // Not after a release (DR-494): a run that waits since is not the
        // stop's, so nothing it still owed is tried again.
        if !self.held() {
            self.waiting_owed = false;
            self.stopping.clear();
            self.tries.clear();
            self.given_up.clear();
            return;
        }
        if self.stopping.is_empty() && !self.waiting_owed {
            return;
        }
        let Some(owner) = self.parts.stop.as_ref().map(|w| w.owner.clone()) else {
            return;
        };
        if self.waiting_owed {
            self.cancel_owed(&owner);
        }
        let driving = self.parts.driver.driving();
        let (still, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.stopping)
            .into_iter()
            .partition(|id| driving.contains(id));
        self.stopping = still;
        if !gone.is_empty() {
            match self.cancel_waiting(&owner, &driving, Some(&gone)) {
                Ok(retry) => self.keep_trying(retry),
                Err(()) => {
                    if self.may_retry("", WAITING) {
                        self.keep_trying(gone);
                    }
                }
            }
        }
    }

    /// [`cancel_waiting_report`] and [`cancel_interrupted_report`] on this
    /// loop's store: the runs that could not be cancelled and are to be tried
    /// again (each failure counted, the first logged), or `Err` when they
    /// cannot be read.
    fn cancel_waiting(
        &mut self,
        by: &Actor,
        driven: &[String],
        only: Option<&[String]>,
    ) -> Result<Vec<String>, ()> {
        let store = &self.parts.store;
        let done = store.reader().and_then(|r| {
            let (w, skip, unsaved) = (store.writer(), &self.given_up, store.unsaved_stop());
            let (_, waiting) = cancel_waiting_report(&r, &w, by, driven, only, skip)?;
            let (_, interrupted) =
                cancel_interrupted_report(&r, &w, by, driven, only, skip, &unsaved)?;
            Ok([(WAITING, waiting), (INTERRUPTED, interrupted)])
        });
        match done {
            Ok(failed) => {
                let mut retry = Vec::new();
                for (kind, runs) in failed {
                    for (id, why) in runs {
                        self.warn_once(format!(
                            "agentic stop: the {kind} {id} could not be cancelled ({why})"
                        ));
                        if self.may_retry(&id, kind) {
                            retry.push(id);
                        }
                    }
                }
                Ok(retry)
            }
            Err(e) => {
                self.warn_once(format!(
                    "agentic stop: the waiting runs cannot be read ({e})"
                ));
                Err(())
            }
        }
    }

    /// The config's schedules into the triggers table (AD-18).
    async fn sync(&mut self, now: Timestamp) -> Result<(), ScheduleError> {
        // The config source reads the disk: off the async worker.
        let source = self.parts.config.clone();
        let config = tokio::task::spawn_blocking(move || source())
            .await
            .map_err(|e| ScheduleError::Time(format!("the config read failed: {e}")))?;
        if self.synced.as_ref() == Some(&config) {
            return Ok(());
        }
        self.sync_config(&config, now)?;
        self.synced = Some(config);
        Ok(())
    }

    fn sync_config(&self, config: &ScheduleConfig, now: Timestamp) -> Result<(), ScheduleError> {
        let rows = self.parts.store.reader()?.schedules()?;
        let event_rows = self.parts.store.reader()?.event_triggers()?;
        let (specs, events, depth) = match config {
            ScheduleConfig::Invalid(problems) => {
                let ids: Vec<String> = rows
                    .iter()
                    .filter(|r| r.state != PAUSED_INVALID)
                    .map(|r| r.id.clone())
                    .chain(
                        event_rows
                            .iter()
                            .filter(|r| r.state != PAUSED_INVALID)
                            .map(|r| r.id.clone()),
                    )
                    .collect();
                // Q8 addendum: one notice per pause event, none when no
                // row moved; the pauses and the notice in one transaction.
                if !ids.is_empty() {
                    self.exec(WriteCommand::PauseWithNotice {
                        notice: config_notice(ids.len(), problems, &self.parts.project),
                        trigger_ids: ids,
                    })?;
                }
                return Ok(());
            }
            ScheduleConfig::Valid(specs) => (specs, &Vec::new(), DEFAULT_MAX_CHAIN_DEPTH),
            ScheduleConfig::Triggers {
                schedules,
                events,
                max_chain_depth,
            } => (schedules, events, *max_chain_depth),
        };
        for spec in specs {
            let next = next_after(&spec.cron, &spec.timezone, now);
            let row = rows
                .iter()
                .find(|r| r.workflow == spec.workflow && r.index == spec.index);
            let changed = row.is_none_or(|r| {
                r.cron != spec.cron || r.tz != spec.timezone || r.catch_up != spec.catch_up.as_str()
            });
            if changed {
                self.exec(WriteCommand::SyncTrigger {
                    trigger_id: row.map_or_else(new_id, |r| r.id.clone()),
                    workflow: spec.workflow.clone(),
                    index: spec.index,
                    cron: spec.cron.clone(),
                    tz: spec.timezone.clone(),
                    catch_up: spec.catch_up.as_str().into(),
                    next_fire: next.as_ref().ok().map(|n| ts(*n)),
                })?;
            }
            if let Err(e) = &next {
                let id = self.id_of(&spec.workflow, spec.index)?;
                if let Some(id) = id {
                    let state = self.parts.store.reader()?.trigger(&id)?.map(|t| t.state);
                    if state.as_deref() != Some(PAUSED_INVALID) {
                        tracing::warn!(trigger = %id, "the schedule's cron cannot be computed: {e}");
                        // Owner answer (2): its own notice, paused and
                        // raised in one transaction, once per pause event.
                        self.exec(WriteCommand::PauseWithNotice {
                            notice: schedule_notice(spec, &e.to_string(), &self.parts.project),
                            trigger_ids: vec![id],
                        })?;
                    }
                }
            }
        }
        for row in &rows {
            let kept = specs
                .iter()
                .any(|s| s.workflow == row.workflow && s.index == row.index);
            if !kept {
                self.exec(WriteCommand::RemoveTrigger {
                    trigger_id: row.id.clone(),
                })?;
            }
        }
        self.sync_events(events, depth)
    }

    /// Story 4.15 (AD-44): the config's event triggers into the triggers
    /// table; one no longer in the config goes.
    fn sync_events(&self, events: &[EventSpec], depth: u8) -> Result<(), ScheduleError> {
        let rows = self.parts.store.reader()?.event_triggers()?;
        for spec in events {
            let row = rows
                .iter()
                .find(|r| r.workflow == spec.workflow && r.index == spec.index);
            let changed = row.is_none_or(|r| {
                r.on != spec.on
                    || r.only_if != spec.only_if
                    || r.cross_team != spec.cross_team
                    || r.max_chain_depth != Some(depth)
            });
            if changed {
                self.exec(WriteCommand::SyncEventTrigger {
                    trigger_id: row.map_or_else(new_id, |r| r.id.clone()),
                    workflow: spec.workflow.clone(),
                    index: spec.index,
                    on: spec.on.clone(),
                    only_if: spec.only_if.clone(),
                    cross_team: spec.cross_team,
                    max_chain_depth: depth,
                })?;
            }
        }
        for row in &rows {
            let kept = events
                .iter()
                .any(|s| s.workflow == row.workflow && s.index == row.index);
            if !kept {
                self.exec(WriteCommand::RemoveTrigger {
                    trigger_id: row.id.clone(),
                })?;
            }
        }
        Ok(())
    }

    fn id_of(&self, workflow: &str, index: u32) -> Result<Option<String>, ScheduleError> {
        Ok(self
            .parts
            .store
            .reader()?
            .schedules()?
            .into_iter()
            .find(|r| r.workflow == workflow && r.index == index)
            .map(|r| r.id))
    }

    /// Starts what a fire asks for. Story 12.26: a Source's checks take a
    /// while, so a stop asked for from a terminal is taken meanwhile, not
    /// at the next tick; the start then sees that it holds.
    async fn start(&mut self, request: RunStartRequest) -> Result<RunStarted, RunDriverError> {
        let load = matches!(
            &request,
            RunStartRequest::Scheduled { workflow, .. } | RunStartRequest::CatchUp { workflow, .. }
                if am_domain::source_of_workflow(workflow).is_some()
        );
        let mut starting = self.parts.driver.start(request);
        loop {
            tokio::select! {
                biased;
                started = &mut starting => return started,
                () = tokio::time::sleep(LOOP_TICK) => self.take_stop(),
            }
            // A load reads the flag, which could not be written; it starts
            // nothing before it answers. (A workflow's start was told.)
            if load && self.unpersisted.holds() {
                return Err(RunDriverError::stopped_until_restart());
            }
        }
    }

    /// Whether the fire read when the tick began is still due: an earlier
    /// start of the tick may have paused the schedule, or taken long enough
    /// for a person to. One resumed since has a new next fire.
    fn is_active_now(&self, row: &ScheduleRow) -> Result<bool, ScheduleError> {
        let now = self.parts.store.reader()?.trigger(&row.id)?;
        Ok(now.is_some_and(|t| t.state == ACTIVE && t.next_fire == row.next_fire))
    }

    /// The next fire that skipping a fire of `row` leaves: `new_next`, or the
    /// one that a person's resume (or release) set since the tick began,
    /// which leaves out the time before it.
    fn next_after_skip(
        &self,
        row: &ScheduleRow,
        new_next: Timestamp,
    ) -> Result<String, ScheduleError> {
        let set = self
            .parts
            .store
            .reader()?
            .trigger(&row.id)?
            .and_then(|t| t.next_fire)
            .filter(|n| Some(n) != row.next_fire.as_ref());
        Ok(set.unwrap_or_else(|| ts(new_next)))
    }

    /// Fires every due active schedule (AD-18's catch-up policy); while
    /// held, a due fire is skipped and never caught up.
    async fn fire(&mut self, now: Timestamp) -> Result<(), ScheduleError> {
        let rows = self.parts.store.reader()?.schedules()?;
        for row in rows.into_iter().filter(|r| r.state == ACTIVE) {
            let Some(next) = row.next_fire.as_deref() else {
                continue;
            };
            let Ok(next) = next.parse::<Timestamp>() else {
                tracing::warn!(trigger = %row.id, "the schedule's next fire `{next}` is not a time");
                continue;
            };
            let policy = policy_of(&row);
            let (fires, new_next) = match due(&row.cron, &row.tz, policy, next, now) {
                Ok(d) => d,
                Err(e) => {
                    tracing::warn!(trigger = %row.id, "the schedule's next fire cannot be computed: {e}");
                    continue;
                }
            };
            if fires.is_empty() {
                if new_next != next {
                    // Catch-up `skip`: the missed times start nothing.
                    let missed = missed_fires(&row.cron, &row.tz, next, now)?;
                    log_missed(&row, &missed);
                    self.skip_catch_up(
                        &row,
                        &missed,
                        &[next],
                        None,
                        new_next,
                        "catch_up_skip",
                        None,
                        None,
                    )?;
                }
                continue;
            }
            if fires.first().is_some_and(|(_, k)| *k == FireKind::CatchUp) {
                let missed = missed_fires(&row.cron, &row.tz, next, now)?;
                log_missed(&row, &missed);
                self.catch_up(&row, &missed, &fires, new_next, now).await?;
                continue;
            }
            for (at, _) in fires {
                if self.held() {
                    self.skip(&row, at, new_next, None, "stopped")?;
                    continue;
                }
                // Paused meanwhile: as one paused before the tick.
                if !self.is_active_now(&row)? {
                    continue;
                }
                let started = self
                    .start(RunStartRequest::Scheduled {
                        workflow: row.workflow.clone(),
                        trigger_id: row.id.clone(),
                        fire: fire_of(&row, at, now, new_next, None)?,
                    })
                    .await;
                match started {
                    // Its fire was recorded in the write that started it
                    // (stories 12.29 and 12.36), so nothing between two
                    // writes can start it twice.
                    Ok(RunStarted::Started { run_id } | RunStarted::Queued { run_id }) => {
                        tracing::info!(trigger = %row.id, run = %run_id, "a schedule fired a run");
                    }
                    Ok(RunStarted::Busy { blocking_run }) => {
                        self.skip(&row, at, new_next, Some(&blocking_run), "unfinished_run")?;
                        self.notice(&row, at, &blocking_run)?;
                    }
                    Ok(RunStarted::Skipped { reason, why }) => {
                        tracing::info!(trigger = %row.id, "a scheduled fire started nothing: {why}");
                        self.skip(&row, at, new_next, None, reason.as_str())?;
                    }
                    Err(e) if e.is_stopped() => {
                        self.skip(&row, at, new_next, None, "stopped")?;
                    }
                    Err(e) => {
                        tracing::warn!(trigger = %row.id, "a scheduled fire did not start its run: {e}");
                        self.skip(&row, at, new_next, None, "not_started")?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Story 4.5: the missed fires `fires` of `row` (all of `missed` under
    /// its policy). The first starts as a `catch-up` run, and the others
    /// (catch-up `all`) are queued behind it, with every fire record, in the
    /// write that starts it. A workflow with an unfinished run, Stop
    /// everything, a pause or a refused start skips them all. Every fire
    /// not run is said in a notice the same command raises.
    async fn catch_up(
        &mut self,
        row: &ScheduleRow,
        missed: &Missed,
        fires: &[(Timestamp, FireKind)],
        new_next: Timestamp,
        now: Timestamp,
    ) -> Result<(), ScheduleError> {
        let Some(&(first_at, _)) = fires.first() else {
            return Ok(());
        };
        let times: Vec<Timestamp> = fires.iter().map(|(at, _)| *at).collect();
        let over = (policy_of(row) == CatchUp::All)
            .then(|| missed.count.saturating_sub(fires.len()))
            .filter(|n| *n > 0);
        let dropped = over.map(|count| {
            tracing::warn!(
                trigger = %row.id,
                workflow = %row.workflow,
                skipped = count,
                first = %ts(missed.first),
                "catch-up runs at most {MAX_CATCH_UP_RUNS} missed fires: the older ones are skipped"
            );
            DroppedFires {
                first: ts(missed.first),
                count: u32::try_from(count).unwrap_or(u32::MAX),
            }
        });
        // Read again: a budget pause of an earlier start in this tick.
        let (blocking, reason, error) = if !self.is_active_now(row)? {
            (None, "not_active", None)
        } else if self.held() {
            (None, "stopped", None)
        } else {
            let mut fire = fire_of(row, first_at, now, new_next, Some(missed.fires()))?;
            fire.later = times.iter().skip(1).map(|at| ts(*at)).collect();
            fire.dropped = dropped.clone();
            let request = RunStartRequest::CatchUp {
                workflow: row.workflow.clone(),
                trigger_id: row.id.clone(),
                fire,
            };
            match self.start(request).await {
                Ok(RunStarted::Started { run_id } | RunStarted::Queued { run_id }) => {
                    tracing::info!(trigger = %row.id, run = %run_id, "a missed schedule fire started a catch-up run");
                    return Ok(());
                }
                Ok(RunStarted::Busy { blocking_run }) => {
                    (Some(blocking_run), "unfinished_run", None)
                }
                Ok(RunStarted::Skipped { reason, why }) => (None, reason.as_str(), Some(why)),
                Err(e) if e.is_stopped() => (None, "stopped", None),
                Err(e) => {
                    tracing::warn!(trigger = %row.id, "a catch-up fire did not start its run: {e}");
                    (None, "not_started", Some(e.to_string()))
                }
            }
        };
        self.skip_catch_up(
            row,
            missed,
            &times,
            dropped,
            new_next,
            reason,
            blocking.clone(),
            error,
        )?;
        if let Some(run) = blocking {
            self.notice(row, first_at, &run)?;
        }
        Ok(())
    }

    /// Story 4.5: no missed fire of `row` runs: audited, logged and said in
    /// a notice.
    #[allow(clippy::too_many_arguments)]
    fn skip_catch_up(
        &self,
        row: &ScheduleRow,
        missed: &Missed,
        fires: &[Timestamp],
        dropped: Option<DroppedFires>,
        new_next: Timestamp,
        reason: &str,
        blocking_run: Option<String>,
        error: Option<String>,
    ) -> Result<(), ScheduleError> {
        for at in fires {
            tracing::info!(
                trigger = %row.id,
                workflow = %row.workflow,
                blocking_run = blocking_run.as_deref().unwrap_or("none"),
                scheduled_for = %ts(*at),
                reason,
                "a scheduled fire was skipped"
            );
        }
        self.exec(WriteCommand::SkipCatchUp {
            trigger_id: row.id.clone(),
            fires: fires.iter().map(|at| ts(*at)).collect(),
            dropped,
            missed: missed.fires(),
            reason: reason.into(),
            blocking_run,
            error,
            next_fire: self.next_after_skip(row, new_next)?,
        })?;
        Ok(())
    }

    /// A fire that started nothing: audited and logged, its next fire on.
    fn skip(
        &self,
        row: &ScheduleRow,
        at: Timestamp,
        new_next: Timestamp,
        blocking_run: Option<&str>,
        reason: &str,
    ) -> Result<(), ScheduleError> {
        tracing::info!(
            trigger = %row.id,
            workflow = %row.workflow,
            blocking_run = blocking_run.unwrap_or("none"),
            scheduled_for = %ts(at),
            reason,
            "a scheduled fire was skipped"
        );
        self.exec(WriteCommand::SkipFire {
            trigger_id: row.id.clone(),
            scheduled_for: ts(at),
            next_fire: self.next_after_skip(row, new_next)?,
            blocking_run: blocking_run.map(str::to_string),
            reason: reason.into(),
        })?;
        Ok(())
    }

    /// DR-241 (owner answer 3): a fire skipped because the workflow's run
    /// is interrupted (unfinished, not queued, waiting on nobody, driven by
    /// no one here) raises one Failure item per (schedule, run). It never
    /// moves the run on.
    fn notice(&self, row: &ScheduleRow, at: Timestamp, run: &str) -> Result<(), ScheduleError> {
        if self.parts.driver.driving().iter().any(|d| d == run) {
            return Ok(());
        }
        let reader = self.parts.store.reader()?;
        if !reader.interrupted_runs()?.iter().any(|r| r.id == run)
            || reader.schedule_notice(&row.id, run)?.is_some()
        {
            return Ok(());
        }
        if !reader.has_started_step(run)? {
            tracing::warn!(trigger = %row.id, run = %run, "the interrupted run has no started step to attach a notice to; the skip is logged only");
            return Ok(());
        }
        drop(reader);
        let words = describe(&row.cron, CatchUp::parse(&row.catch_up));
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Failure,
            payload: None,
            taint: Taint::Clean,
            title: format!("A schedule of {} started no run", row.workflow),
            body: format!(
                "The schedule {} of workflow `{}` ({words}) did not start a run at {}: the workflow's run {run} was interrupted (its process stopped before it ended), and a schedule never resumes a run. Run `agentic resume` to go on with run {run}, or `agentic stop` to stop it; `agentic resume` refuses while `agentic serve` holds the project, so `agentic serve` must be stopped first. `agentic stop` stops everything, and `agentic stop --release` undoes that.",
                row.id,
                row.workflow,
                ts(at)
            ),
            max_returns: None,
        };
        self.exec(WriteCommand::ScheduleNotice {
            trigger_id: row.id.clone(),
            run_id: run.to_string(),
            item,
        })?;
        Ok(())
    }

    /// DR-261, DR-262 (AD-19): each workflow with a queued run and no
    /// active run starts its oldest queued run through the driver.
    async fn start_queued(&mut self) -> Result<(), ScheduleError> {
        let reader = self.parts.store.reader()?;
        let mut workflows: Vec<String> = Vec::new();
        for run in reader.runs()?.into_iter().rev() {
            if run.status == "queued" && !workflows.contains(&run.workflow) {
                workflows.push(run.workflow);
            }
        }
        let mut idle: Vec<(String, String)> = Vec::new();
        for w in workflows {
            if reader.active_run(&w)?.is_none()
                && let Some(oldest) = reader.queued_runs(&w)?.into_iter().next()
            {
                idle.push((w, oldest.id));
            }
        }
        drop(reader);
        for (workflow, oldest) in idle {
            match self.parts.driver.start_queued(workflow.clone()).await {
                Ok(Some(run)) => {
                    tracing::info!(workflow = %workflow, run = %run, "a queued run started")
                }
                Ok(None) => {}
                // Once per (run, reason): the run stays queued and is tried
                // again next tick.
                Err(e) => self.warn_once(format!(
                    "the queued run {oldest} of `{workflow}` did not start: {e}"
                )),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn next_respects_timezone() {
        // 09:00 in Asia/Kolkata (UTC+05:30) is 03:30Z.
        let n = next_after("0 9 * * *", "Asia/Kolkata", t("2026-11-19T00:00:00Z")).unwrap();
        assert_eq!(n, t("2026-11-19T03:30:00Z"));
        // 09:00 in New York on a winter day is 14:00Z.
        let n = next_after("0 9 * * *", "America/New_York", t("2026-11-19T00:00:00Z")).unwrap();
        assert_eq!(n, t("2026-11-19T14:00:00Z"));
    }

    #[test]
    fn changing_the_zone_recomputes_next_fire() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.db");
        let store = am_store::Store::open(&db).unwrap();
        let clock = am_testkit::FakeClock::at("2026-11-19T00:00:00Z");
        let mut s = Scheduler::new(clock, store.writer(), db.clone());
        s.add_trigger("t", "0 9 * * *", "UTC", CatchUp::Once)
            .unwrap();
        s.add_trigger("t", "0 9 * * *", "Asia/Kolkata", CatchUp::Once)
            .unwrap();
        let row = Reader::open(&db).unwrap().trigger("t").unwrap().unwrap();
        assert_eq!(row.next_fire.as_deref(), Some("2026-11-19T03:30:00.000Z"));
    }

    #[test]
    fn on_time_and_catch_up_policies() {
        let cron = "0 * * * *";
        let next = t("2026-11-19T10:00:00Z");
        let (f, n) = due(cron, "UTC", CatchUp::Once, next, t("2026-11-19T10:00:05Z")).unwrap();
        assert_eq!(f, vec![(next, FireKind::OnTime)]);
        assert_eq!(n, t("2026-11-19T11:00:00Z"));
        // Asleep from 09:59 to 13:30: three fire times missed.
        let now = t("2026-11-19T13:30:00Z");
        let (f, n) = due(cron, "UTC", CatchUp::Once, next, now).unwrap();
        assert_eq!(f, vec![(t("2026-11-19T13:00:00Z"), FireKind::CatchUp)]);
        assert_eq!(n, t("2026-11-19T14:00:00Z"));
        let (f, _) = due(cron, "UTC", CatchUp::Skip, next, now).unwrap();
        assert!(f.is_empty());
        let (f, _) = due(cron, "UTC", CatchUp::All, next, now).unwrap();
        assert_eq!(f.len(), 4);
    }
}
