//! The run-driving port (epic 4 story 1; AD-4, AD-8, AD-18, AD-19): the
//! scheduler loop (am-engine) and the server's run start (am-server) start
//! runs through it; am-app implements it over its own plan building, and
//! am-server holds it, because am-server may not depend on am-app (AD-4).

use crate::{Actor, BoxFuture};

/// Story 12.26: when a fire was due, and since when its day counts, on the
/// loop's clock (UTC RFC 3339, as the store writes times).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fire {
    pub scheduled_for: String,
    /// One calendar day before the loop's now, in the schedule's time zone.
    pub day_from: String,
    /// Story 12.29: the schedule's fire after this one. What a fire starts is
    /// written together with the fire (a workflow's run since story 12.36),
    /// so its start needs it.
    pub next_fire: String,
    /// All the fires this one makes up for; `None` for one on time.
    pub missed: Option<MissedFires>,
    /// Story 12.36: the missed fires after this one that run too (catch-up
    /// `all`), in order: their runs are queued with this one's start.
    pub later: Vec<String>,
    /// The older missed fires that catch-up `all` leaves out.
    pub dropped: Option<DroppedFires>,
}

/// The older missed fires `all` does not run (story 4.5): the first one
/// and how many.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedFires {
    pub first: String,
    pub count: u32,
}

/// The fires a schedule missed: how many (a lower bound when `at_least`,
/// the walk having stopped there) and the first and last of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissedFires {
    pub count: u32,
    pub at_least: bool,
    pub first: String,
    pub last: String,
}

/// What to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStartRequest {
    /// A schedule's fire: origin `scheduled`, as `System(scheduler)`.
    Scheduled {
        workflow: String,
        trigger_id: String,
        fire: Fire,
    },
    /// Story 4.5: a missed fire's start on wake: origin `catch-up`, as
    /// `System(scheduler)`; else as [`RunStartRequest::Scheduled`].
    CatchUp {
        workflow: String,
        trigger_id: String,
        fire: Fire,
    },
    /// A person's start with an idempotency key: origin `manual`; the same
    /// key again names the run it started.
    Manual {
        workflow: String,
        key: String,
        by: Actor,
        /// Epic org-seats-ui story 7: pressed in the app's own window, not
        /// asked with the CLI token; audited and shown in History as so.
        from_app: bool,
    },
}

/// How a start ended once its run row committed (or was refused).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStarted {
    /// The run was created and is being driven. For a schedule's start, its
    /// fire was recorded in the same write (stories 12.29 and 12.36).
    Started { run_id: String },
    /// The run was queued behind the workflow's active run (AD-19).
    Queued { run_id: String },
    /// A scheduled start the writer refused: the workflow has the unfinished
    /// run `blocking_run`; nothing was written.
    Busy { blocking_run: String },
    /// Story 12.26: a scheduled load (or, story 12.36, run) that did not
    /// start, for a reason its schedule's history keeps, and why in words;
    /// nothing was written.
    Skipped { reason: StartSkipped, why: String },
}

/// Why a schedule's start did not happen (story 12.26).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartSkipped {
    /// The Source started as many loads as its limit allows in a day.
    DailyLimit,
    /// The schedule was paused while the start got ready.
    NotActive,
}

impl StartSkipped {
    /// The reason as the store records it.
    pub fn as_str(self) -> &'static str {
        match self {
            StartSkipped::DailyLimit => "daily_limit",
            StartSkipped::NotActive => "not_active",
        }
    }
}

const SOURCE: &str = "source:";

/// The workflow a Source's loads and its schedule go by (AD-39). No
/// workflow has such an id: a config id has no colon.
pub fn source_workflow(source: &str) -> String {
    format!("{SOURCE}{source}")
}

/// The Source whose loads go by `workflow`; `None` for a workflow.
pub fn source_of_workflow(workflow: &str) -> Option<&str> {
    workflow.strip_prefix(SOURCE)
}

/// Why a start did not happen, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunDriverError(pub String);

impl std::fmt::Display for RunDriverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RunDriverError {}

/// The words that open a start refused because Stop everything holds
/// (AD-20; story 4.4: the persisted flag, until a person releases it): no
/// run starts on its own.
pub const DRIVER_STOPPED: &str = "Stop everything holds (`agentic stop`): no run starts on its own until `agentic stop --release`";

/// The same for a stop that could not be saved (story 12.32), which no release
/// ends.
const DRIVER_STOPPED_UNSAVED: &str = "Stop everything holds, though it could not be saved: no run starts on its own until `agentic serve` is restarted";

impl RunDriverError {
    /// The refusal of a start after the stop.
    pub fn stopped() -> RunDriverError {
        RunDriverError(format!("{DRIVER_STOPPED}. No run was started"))
    }

    /// The refusal of a start after a stop that could not be saved.
    pub fn stopped_until_restart() -> RunDriverError {
        RunDriverError(format!("{DRIVER_STOPPED_UNSAVED}. No run was started"))
    }

    /// Whether this is the refusal of a start after a stop.
    pub fn is_stopped(&self) -> bool {
        self.0.starts_with(DRIVER_STOPPED) || self.0.starts_with(DRIVER_STOPPED_UNSAVED)
    }
}

/// Starts and drives runs for the process that holds the project.
pub trait RunDriver: Send + Sync {
    /// Starts a run; resolves once its run row committed (or was refused),
    /// while the drive goes on.
    fn start(&self, request: RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>>;
    /// Starts the oldest queued run of `workflow` when it has no active
    /// run: its id, or `None` when nothing started.
    fn start_queued(&self, workflow: String) -> BoxFuture<Result<Option<String>, RunDriverError>>;
    /// The ids of the runs this process drives now.
    fn driving(&self) -> Vec<String>;
    /// The stop: every driven run cancelled through its token. Story 4.4:
    /// a run started after it (a person's, during the hold) is driven on a
    /// fresh token, which a later stop cancels too.
    fn cancel_all(&self);
}
