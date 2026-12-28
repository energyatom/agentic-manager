//! Stop everything over `/api/v1` (epic 4 story 4; R6; AD-14, AD-15,
//! AD-20 as amended 2026-12-12).
//!
//! - `POST /api/v1/stop` (CLI class: stopping is never widening): the
//!   persisted global stop flag set as the person, every active schedule
//!   paused with reason stop, then every run this server drives cancelled
//!   at its next safe point, and every run that waits for a person
//!   cancelled with its Inbox item (story 5.6); the answer says what it
//!   stopped. `GET` says what that would be, and whether the stop holds.
//! - `POST /api/v1/stop/release`: only a person's browser session releases
//!   it. The CLI token is refused in words, with nothing written, as a
//!   schedule resume is until story 9.6 (owner decision on PR 145, Q5: any
//!   program running as the owner can read that token); `agentic stop
//!   --release` checks the terminal and the owner's children first. The
//!   release resumes no schedule; each fire missed during the hold is
//!   skipped and logged.

use am_api::{StopDto, StopStateDto};
use am_domain::Actor;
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
    let set = tokio::task::spawn_blocking(move || {
        writer.exec(
            owner(),
            am_store::WriteCommand::SetGlobalStop { nonce: None },
        )?;
        Reader::open(&db)?.global_stop()
    })
    .await;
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
    let (waiting, complete) = cancel_waiting(&state, None).await;
    let cancelled = match waiting {
        0 => String::new(),
        n => format!(", {} cancelled", plural(n, "waiting run")),
    };
    if !driven.is_empty() {
        tokio::spawn(cancel_late_waiting(state.clone(), driven));
    }
    let set = set.unwrap_or_else(|e| Err(am_store::StoreError::Invalid(e.to_string())));
    let paused = match set {
        Ok(flag) => flag.map_or(0, |f| f.paused),
        Err(e) => {
            tracing::warn!(error = %e, "Stop everything could not be persisted");
            return envelope::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "stop-not-persisted",
                &format!(
                    "The running workflows were stopped ({}{cancelled}), but Stop everything could not be written, so it does not hold across a restart and schedules were not paused.",
                    plural(stopped, "running workflow")
                ),
                Some("Try again, or run `agentic stop` with `agentic serve` stopped."),
            );
        }
    };
    if !complete {
        return envelope::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "stop-incomplete",
            &format!(
                "Everything is stopped ({}{cancelled}, {} paused), but a run that waits for you could not be cancelled: its Inbox item can still be answered.",
                plural(stopped, "running workflow"),
                plural(paused, "schedule")
            ),
            Some("Press Stop all again."),
        );
    }
    let cancelled = match waiting {
        0 => String::new(),
        n => format!(", cancelled {}", plural(n, "waiting run")),
    };
    redacted::json(
        StatusCode::OK,
        &StopDto {
            held: true,
            stopped_runs: stopped,
            waiting_runs: waiting,
            paused_schedules: paused,
            words: format!(
                "Stopped {}{cancelled} and paused {}; nothing starts on its own until Stop everything is released (`agentic stop --release`, or the app's release). A run you start yourself runs, only that run.",
                plural(stopped, "running workflow"),
                plural(paused, "schedule")
            ),
        },
    )
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The runs this server drives now.
fn driving(state: &AppState) -> Vec<String> {
    state.run_driver().map(|d| d.driving()).unwrap_or_default()
}

/// Story 5.6 (DR-248): the stop of the runs that wait for a person and that
/// this server does not drive (`am_engine::scheduler::cancel_waiting`);
/// `only` names the runs to look at (`None`: all). How many were cancelled,
/// and whether every one was.
async fn cancel_waiting(state: &AppState, only: Option<Vec<String>>) -> (u32, bool) {
    let (Some(db), Some(writer)) = (state.project_db(), state.project_writer()) else {
        return (0, false);
    };
    let driven = driving(state);
    let done = tokio::task::spawn_blocking(move || {
        let reader = Reader::open(&db)?;
        am_engine::scheduler::cancel_waiting(&reader, &writer, &owner(), &driven, only.as_deref())
    })
    .await;
    match done {
        Ok(Ok((cancelled, failed))) => (cancelled, failed == 0),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "the waiting runs could not be read");
            (0, false)
        }
        Err(_) => (0, false),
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
        let (_, complete) = cancel_waiting(&state, Some(gone)).await;
        if !complete && tries < LATE_TRIES {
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
    let found = crate::runs::read(&state, move |r| {
        let mut branches = 0;
        for run in &driven {
            branches += r
                .steps(run)?
                .iter()
                .filter(|s| s.branch_key.is_some() && s.status == "running")
                .count();
        }
        let waiting = r.waiting_runs()?;
        Ok(StopStateDto {
            held: r.global_stop()?.is_some(),
            running_workflows: count(driven.len()),
            branches_in_flight: count(branches),
            waiting_runs: count(waiting.iter().filter(|id| !driven.contains(id)).count()),
            approved_calls: approved,
            active_schedules: r.triggers_in(am_store::ACTIVE)?,
            queued_runs: r.queued_by_active_triggers()?,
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
    match done {
        Ok(Ok(skipped)) => redacted::json(
            StatusCode::OK,
            &StopDto {
                held: false,
                stopped_runs: 0,
                waiting_runs: 0,
                paused_schedules: 0,
                words: format!(
                    "Stop everything released: {} missed during the stop skipped and logged, not caught up; no schedule was resumed.",
                    plural(u32::try_from(skipped).unwrap_or(u32::MAX), "fire")
                ),
            },
        ),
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
