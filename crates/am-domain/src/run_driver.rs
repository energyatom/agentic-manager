//! The run-driving port (epic 4 story 1; AD-4, AD-8, AD-18, AD-19): the
//! scheduler loop (am-engine) and the server's run start (am-server) start
//! runs through it; am-app implements it over its own plan building, and
//! am-server holds it, because am-server may not depend on am-app (AD-4).

use crate::{Actor, BoxFuture};

/// What to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStartRequest {
    /// A schedule's fire: origin `scheduled`, as `System(scheduler)`.
    Scheduled {
        workflow: String,
        trigger_id: String,
    },
    /// A person's start with an idempotency key: origin `manual`; the same
    /// key again names the run it started.
    Manual {
        workflow: String,
        key: String,
        by: Actor,
    },
}

/// How a start ended once its run row committed (or was refused).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStarted {
    /// The run was created and is being driven.
    Started { run_id: String },
    /// The run was queued behind the workflow's active run (AD-19).
    Queued { run_id: String },
    /// A scheduled start the writer refused: the workflow has the unfinished
    /// run `blocking_run`; nothing was written.
    Busy { blocking_run: String },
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

/// The words that open a start refused because `agentic stop` stopped the
/// process that drives runs (AD-20): it starts nothing until it restarts.
pub const DRIVER_STOPPED: &str =
    "`agentic stop` stopped this server: it starts nothing until it restarts";

impl RunDriverError {
    /// The refusal of a start after the stop.
    pub fn stopped() -> RunDriverError {
        RunDriverError(format!("{DRIVER_STOPPED}. No run was started"))
    }

    /// Whether this is [`RunDriverError::stopped`]'s refusal.
    pub fn is_stopped(&self) -> bool {
        self.0.starts_with(DRIVER_STOPPED)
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
    /// The stop: every driven run cancelled through its token.
    fn cancel_all(&self);
}
