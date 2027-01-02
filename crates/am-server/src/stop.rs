//! Stop everything over `/api/v1` (epic 4 story 4; R6; AD-14, AD-15,
//! AD-20 as amended 2026-12-12).
//!
//! - `POST /api/v1/stop` (CLI class: stopping is never widening): the
//!   persisted global stop flag set as the person, every active schedule
//!   paused with reason stop, then every run this server drives cancelled
//!   at its next safe point, and every run that waits for a person
//!   cancelled with its Inbox item (story 5.6), and every interrupted one
//!   whose hand-off is held for an AI review (story 12.65); the answer says
//!   what it stopped. `GET` says what that would be, and whether the stop holds. One
//!   whose flag cannot be written holds until the server restarts, and the
//!   answer says so (story 12.32).
//! - `POST /api/v1/stop/release`: only a person's browser session releases
//!   it. The CLI token is refused in words, with nothing written, as a
//!   schedule resume is until story 9.6 (owner decision on PR 145, Q5: any
//!   program running as the owner can read that token); `agentic stop
//!   --release` checks the terminal and the owner's children first. The
//!   release resumes no schedule; each fire missed during the hold is
//!   skipped and logged.

use am_api::{StopDto, StopStateDto};
use am_domain::Actor;
use am_engine::scheduler::UnsavedStop;
use am_store::Reader;
use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::guard::Authed;
use crate::redacted;
use crate::state::AppState;

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn plural(n: u32, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// `POST /api/v1/stop`.
pub(crate) async fn stop(State(state): State<AppState>) -> Response {
    let (Some(db), Some(writer)) = (state.project_db(), state.project_writer()) else {
        return envelope::no_project();
    };
    // Story 12.32 (DR-586): a stop that cannot be saved holds all that starts
    // by itself until the server restarts. Set with the failed write, whether
    // or not this answer is still waited for, and before the runs and loads
    // are told to stop: one asked for after that sees it.
    let unsaved = state.unsaved_stop();
    let hold = unsaved.clone();
    let set = tokio::task::spawn_blocking(move || {
        writer
            .exec(
                owner(),
                am_store::WriteCommand::SetGlobalStop { nonce: None },
            )
            .inspect_err(|_| hold.hold())?;
        // Saved: a flag that cannot be read back only leaves out the count.
        Ok::<_, am_store::StoreError>(Reader::open(&db).and_then(|r| r.global_stop()))
    })
    .await;
    if set.is_err() {
        unsaved.hold();
    }
    // Review round 1, finding 1: the runs are stopped whether or not the
    // flag was written (as `agentic stop` and the loop do).
    // Story 4.8 (AD-20): an approved external-effect call running now is
    // cancelled too.
    crate::approval::cancel_all(&state);
    let driven = driving(&state);
    if let Some(driver) = state.run_driver() {
        driver.cancel_all();
    }
    let stopped = count(driven.len());
    let done = cancel_waiting(&state, None).await;
    let cancelled = match done.words() {
        Some(runs) => format!(", {runs} cancelled"),
        None => String::new(),
    };
    if !driven.is_empty() {
        tokio::spawn(cancel_late_waiting(state.clone(), driven));
    }
    let set = set.unwrap_or_else(|e| Err(am_store::StoreError::Invalid(e.to_string())));
    let paused = match set {
        Ok(Ok(flag)) => Some(flag.map_or(0, |f| f.paused)),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "Stop everything is saved, but cannot be read back");
            None
        }
        Err(e) => {
            let queued = queued_can_start(&unsaved);
            tracing::warn!(error = %e, "Stop everything could not be saved; this server starts nothing on its own until it restarts.{queued}");
            let mut left = String::new();
            if done.waiting_left {
                left.push_str(" A run that waits for you could not be cancelled: its Inbox item can still be answered.");
            }
            // Said already when the store's writer keeps trying.
            if done.interrupted_left && !queued.contains(am_store::INTERRUPTED_CAN_START) {
                left.push_str(" An interrupted run, whose hand-off waits for an AI review, could not be cancelled: `agentic resume` can still start it again.");
            }
            return envelope::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "stop-not-persisted",
                &format!(
                    "Everything is stopped ({}{cancelled}). This stop is in force now, but it could not be saved, so it will not hold after a restart. Until then nothing starts on its own; no schedule was paused.{queued}{left}",
                    plural(stopped, "running workflow")
                ),
                Some(
                    "Press Stop all again to try to save it. Only restarting `agentic serve` ends this stop; the app's release cannot.",
                ),
            );
        }
    };
    let paused_words = paused.map_or("the schedules".into(), |n| plural(n, "schedule"));
    if !done.complete() {
        let left = match (done.waiting_left, done.interrupted_left) {
            (true, false) => {
                "a run that waits for you could not be cancelled: its Inbox item can still be answered"
            }
            (false, _) => {
                "an interrupted run, whose hand-off waits for an AI review, could not be cancelled: `agentic resume` can still start it again after the release"
            }
            (true, true) => {
                "a run that waits for you and an interrupted run, whose hand-off waits for an AI review, could not be cancelled: the Inbox item can still be answered, and `agentic resume` can still start the interrupted run again after the release"
            }
        };
        return envelope::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "stop-incomplete",
            &format!(
                "Everything is stopped ({}{cancelled}, {paused_words} paused), but {left}.{}",
                plural(stopped, "running workflow"),
                earlier(&unsaved)
            ),
            Some("Press Stop all again."),
        );
    }
    let cancelled = match done.words() {
        Some(runs) => format!(", cancelled {runs}"),
        None => String::new(),
    };
    redacted::json(
        StatusCode::OK,
        &StopDto {
            held: true,
            stopped_runs: stopped,
            waiting_runs: done.waiting,
            interrupted_runs: done.interrupted,
            paused_schedules: paused.unwrap_or(0),
            words: format!(
                "Stopped {}{cancelled} and paused {paused_words}; nothing starts on its own until Stop everything is released (`agentic stop --release`, or the app's release). A run you start yourself runs, only that run.{}",
                plural(stopped, "running workflow"),
                earlier(&unsaved)
            ),
        },
    )
}

/// Story 12.32: what a saved stop's words add while an earlier one, which
/// could not be saved, holds too.
pub(crate) fn earlier(unsaved: &UnsavedStop) -> &'static str {
    if unsaved.holds() {
        " An earlier stop could not be saved and holds too: no release ends that one, only a restart of `agentic serve`."
    } else {
        ""
    }
}

/// Story 12.42: what the words about a stop that could not be saved add
/// while the queued runs (or, story 12.65, an interrupted run that it stops)
/// are not cancelled.
fn queued_can_start(unsaved: &UnsavedStop) -> String {
    match unsaved.can_start() {
        Some(words) => format!(" {words}"),
        None => String::new(),
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The runs this server drives now.
fn driving(state: &AppState) -> Vec<String> {
    state.run_driver().map(|d| d.driving()).unwrap_or_default()
}

/// What [`cancel_waiting`] did: how many runs of each kind it cancelled, and
/// whether one of a kind is left.
#[derive(Default)]
struct Cancelled {
    waiting: u32,
    waiting_left: bool,
    interrupted: u32,
    interrupted_left: bool,
}

impl Cancelled {
    fn complete(&self) -> bool {
        !self.waiting_left && !self.interrupted_left
    }

    /// The runs cancelled, in words; `None` for none.
    fn words(&self) -> Option<String> {
        let runs: Vec<String> = [
            (self.waiting, "waiting run"),
            (self.interrupted, "interrupted run"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, kind)| plural(n, kind))
        .collect();
        (!runs.is_empty()).then(|| runs.join(" and "))
    }
}

/// Story 5.6 (DR-248): the stop of the runs that wait for a person and that
/// this server does not drive (`am_engine::scheduler::cancel_waiting`), and
/// (story 12.65, option B) of the interrupted ones whose hand-off is held for
/// an AI review; `only` names the runs to look at (`None`: all).
async fn cancel_waiting(state: &AppState, only: Option<Vec<String>>) -> Cancelled {
    use am_engine::scheduler::{cancel_interrupted_report, cancel_waiting};
    let unread = Cancelled {
        waiting_left: true,
        interrupted_left: true,
        ..Cancelled::default()
    };
    let (Some(db), Some(writer)) = (state.project_db(), state.project_writer()) else {
        return unread;
    };
    let driven = driving(state);
    let unsaved = state.unsaved_stop();
    let done = tokio::task::spawn_blocking(move || {
        let (reader, by, only) = (Reader::open(&db)?, owner(), only.as_deref());
        let (waiting, left) = cancel_waiting(&reader, &writer, &by, &driven, only)?;
        let (interrupted, failed) =
            cancel_interrupted_report(&reader, &writer, &by, &driven, only, &[], &unsaved)?;
        for (_, why) in &failed {
            tracing::warn!(error = %why, "Stop everything could not cancel an interrupted run");
        }
        Ok::<_, am_store::StoreError>(Cancelled {
            waiting,
            waiting_left: left > 0,
            interrupted,
            interrupted_left: !failed.is_empty(),
        })
    })
    .await;
    match done {
        Ok(Ok(done)) => done,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "the runs that a stop cancels could not be read");
            unread
        }
        Err(_) => unread,
    }
}

/// How often [`cancel_late_waiting`] looks, and how often it tries again.
const LATE_LOOK: std::time::Duration = std::time::Duration::from_millis(100);
const LATE_TRIES: u32 = 50;

/// A run of `driven` that began to wait for a person just as the stop
/// landed: the engine leaves it waiting, so it is cancelled here once the
/// engine let it go, however long that takes. One that cannot be cancelled
/// is tried again; until it is, `GET /api/v1/stop` counts it as waiting.
async fn cancel_late_waiting(state: AppState, driven: Vec<String>) {
    let mut left = driven;
    let mut tries = 0;
    while !left.is_empty() {
        tokio::time::sleep(LATE_LOOK).await;
        let now = driving(&state);
        let (still, gone): (Vec<_>, Vec<_>) = left.iter().cloned().partition(|id| now.contains(id));
        if gone.is_empty() {
            continue;
        }
        let done = cancel_waiting(&state, Some(gone)).await;
        if !done.complete() && tries < LATE_TRIES {
            tries += 1;
            continue;
        }
        left = still;
    }
}

/// `GET /api/v1/stop` (story 5.6, DR-248): whether Stop everything holds,
/// and what [`stop`] would end now.
pub(crate) async fn state(State(state): State<AppState>) -> Response {
    let driven = driving(&state);
    let approved = count(state.approvals_running().len());
    let unsaved = state.unsaved_stop();
    let found = crate::runs::read(&state, move |r| {
        let owed = unsaved.owes_cancel();
        let queued_runs = r.queued_that_a_stop_cancels()?;
        let mut branches = 0;
        for run in &driven {
            branches += r
                .steps(run)?
                .iter()
                .filter(|s| s.branch_key.is_some() && s.status == "running")
                .count();
        }
        let not_driven =
            |runs: Vec<String>| count(runs.iter().filter(|id| !driven.contains(id)).count());
        let waiting_runs = not_driven(r.waiting_runs()?);
        let interrupted_runs = not_driven(r.runs_held_for_an_ai()?);
        Ok(StopStateDto {
            held: r.global_stop()?.is_some(),
            held_until_restart: unsaved.holds(),
            queued_cancel_owed: owed && (queued_runs > 0 || interrupted_runs > 0),
            running_workflows: count(driven.len()),
            branches_in_flight: count(branches),
            waiting_runs,
            interrupted_runs,
            approved_calls: approved,
            active_schedules: r.triggers_in(am_store::ACTIVE)?,
            queued_runs,
            stopped_schedules: r.triggers_in(am_store::PAUSED_STOP)?,
        })
    })
    .await;
    match found {
        Ok(dto) => redacted::json(StatusCode::OK, &dto),
        Err(refused) => refused(),
    }
}

/// `POST /api/v1/stop/release`.
pub(crate) async fn release(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
) -> Response {
    // Fails closed (review round 1, finding 4): only a session releases.
    if !matches!(authed, Some(Extension(Authed::Session { .. }))) {
        return envelope::error(
            StatusCode::FORBIDDEN,
            "session-required",
            "Stop everything is not released with the CLI token until story 9.6: release it in the app, or stop `agentic serve` first and run `agentic stop --release` on a terminal. Nothing was released.",
            Some("Run `agentic stop --release` on a terminal with `agentic serve` stopped."),
        );
    }
    let (Some(db), Some(writer)) = (state.project_db(), state.project_writer()) else {
        return envelope::no_project();
    };
    let now = state.now();
    let done = tokio::task::spawn_blocking(move || {
        let reader = Reader::open(&db)?;
        am_engine::scheduler::release_stop_with(&reader, &writer, owner(), now)
    })
    .await;
    // Story 12.32: what no release ends.
    let hold = state.unsaved_stop();
    let unsaved = hold.holds();
    let queued = queued_can_start(&hold);
    match done {
        Ok(Ok(skipped)) => {
            let fires = plural(u32::try_from(skipped).unwrap_or(u32::MAX), "fire");
            let released = if unsaved {
                "The saved stop is released, but an earlier stop that could not be saved still holds: nothing starts on its own until `agentic serve` is restarted. Of the saved stop"
            } else {
                "Stop everything released"
            };
            redacted::json(
                StatusCode::OK,
                &StopDto {
                    held: unsaved,
                    stopped_runs: 0,
                    waiting_runs: 0,
                    interrupted_runs: 0,
                    paused_schedules: 0,
                    words: format!(
                        "{released}: {fires} missed during the stop skipped and logged, not caught up; no schedule was resumed.{queued}"
                    ),
                },
            )
        }
        Ok(Err(am_engine::scheduler::ScheduleError::Store(am_store::StoreError::Invalid(_))))
            if unsaved =>
        {
            envelope::error(
                StatusCode::CONFLICT,
                "stop-not-released",
                &format!(
                    "The stop that holds could not be saved, so there is nothing a release can end: nothing starts on its own until `agentic serve` is restarted. Nothing was released.{queued}"
                ),
                Some("Restart `agentic serve` to end it."),
            )
        }
        Ok(Err(am_engine::scheduler::ScheduleError::Store(am_store::StoreError::Invalid(
            words,
        )))) => envelope::error(
            StatusCode::CONFLICT,
            "stop-not-released",
            &redacted::text(&words),
            Some("`agentic status` says whether everything is stopped."),
        ),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "Stop everything could not be released");
            envelope::internal()
        }
        Err(_) => envelope::internal(),
    }
}
