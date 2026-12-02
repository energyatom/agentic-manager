//! How a stop was asked for (epic 3 story 11, plan D4; AD-20, AD-24): the
//! words a run's `run.cancelled` entry records as `by`.
//!
//! A stop reaches the engine as its run's cancelled token, which carries no
//! words. The process that holds the project (`agentic run`, `resume`,
//! `gate`) knows them: its stop watcher saw a SIGTERM (`agentic stop`) or an
//! interrupt (SIGINT, SIGHUP, SIGQUIT, a terminal's Ctrl-C). It drives the
//! run inside [`asked_through`] with a [`StopAsk`] it shares with its
//! watcher; the watcher [`StopAsk::ask`]s before it cancels the token, and
//! the engine reads it ([`asked_by`]) when it commits the stop. A run
//! driven outside one, or a stop nobody named, is recorded `stop`.

use std::future::Future;
use std::sync::{Arc, Mutex};

pub use am_store::StopBy;

tokio::task_local! {
    static ASKED: StopAsk;
}

/// Shared between a run's driver and the watcher that stops it: the first
/// way a stop was asked for, and (owner answer 2026-12-02) the run the
/// driver is driving now, which a stop request must name.
#[derive(Clone, Default)]
pub struct StopAsk {
    asked: Arc<Mutex<Option<StopBy>>>,
    driving: Arc<Mutex<Option<String>>>,
    /// Review round 2, N1: the nonce of the stop request taken, if any.
    nonce: Arc<Mutex<Option<String>>>,
}

impl StopAsk {
    pub fn new() -> StopAsk {
        StopAsk::default()
    }

    /// Records how the stop was asked for; the first one is kept.
    pub fn ask(&self, by: StopBy) {
        let mut asked = self.asked.lock().unwrap_or_else(|p| p.into_inner());
        if asked.is_none() {
            *asked = Some(by);
        }
    }

    /// Review round 2, N1: records `agentic stop`'s request's nonce, then
    /// asks as `agentic stop` (the first ask is kept).
    pub fn ask_with_nonce(&self, nonce: String) {
        let mut asked = self.asked.lock().unwrap_or_else(|p| p.into_inner());
        if asked.is_none() {
            *self.nonce.lock().unwrap_or_else(|p| p.into_inner()) = Some(nonce);
            *asked = Some(StopBy::AgenticStop);
        }
    }

    /// The taken stop request's nonce, if the stop came with one.
    pub fn nonce(&self) -> Option<String> {
        self.nonce.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// How the stop was asked for, once asked.
    pub fn asked(&self) -> Option<StopBy> {
        *self.asked.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The run the driver drives now, if any.
    pub fn driving(&self) -> Option<String> {
        self.driving
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

/// The current run's stop request nonce (review round 2, N1), if any.
pub(crate) fn asked_nonce() -> Option<String> {
    ASKED.try_with(|ask| ask.nonce()).ok().flatten()
}

/// Records `run_id` as the run the current driver drives (a no-op outside
/// [`asked_through`]).
pub(crate) fn now_driving(run_id: &str) {
    let _ = ASKED.try_with(|ask| {
        *ask.driving.lock().unwrap_or_else(|p| p.into_inner()) = Some(run_id.to_string());
    });
}

/// Drives `run` with `ask` as the way its stop is recorded.
pub async fn asked_through<F: Future>(ask: StopAsk, run: F) -> F::Output {
    ASKED.scope(ask, run).await
}

/// The words of the current run's stop: what its [`StopAsk`] holds, else
/// [`StopBy::Token`].
pub(crate) fn asked_by() -> StopBy {
    ASKED
        .try_with(|ask| ask.asked())
        .ok()
        .flatten()
        .unwrap_or(StopBy::Token)
}

/// Review round 2, N2: the current driver drives no run any more.
pub(crate) fn done_driving() {
    let _ = ASKED.try_with(|ask| {
        *ask.driving.lock().unwrap_or_else(|p| p.into_inner()) = None;
    });
}
