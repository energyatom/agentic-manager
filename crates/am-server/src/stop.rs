//! Stop everything over `/api/v1` (epic 4 story 4; R6; AD-14, AD-15,
//! AD-20 as amended 2026-12-12).
//!
//! - `POST /api/v1/stop` (CLI class: stopping is never widening): the
//!   persisted global stop flag set as the person, every active schedule
//!   paused with reason stop, then every run this server drives cancelled
//!   at its next safe point; the answer says what it stopped.
//! - `POST /api/v1/stop/release`: only a person's browser session releases
//!   it. The CLI token is refused in words, with nothing written, as a
//!   schedule resume is until story 9.6 (owner decision on PR 145, Q5: any
//!   program running as the owner can read that token); `agentic stop
//!   --release` checks the terminal and the owner's children first. The
//!   release resumes no schedule; each fire missed during the hold is
//!   skipped and logged.

use am_api::StopDto;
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
    let stopped = match state.run_driver() {
        Some(driver) => {
            let driving = u32::try_from(driver.driving().len()).unwrap_or(u32::MAX);
            driver.cancel_all();
            driving
        }
        None => 0,
    };
    let paused = match set {
        Ok(Ok(flag)) => flag.map_or(0, |f| f.paused),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "Stop everything could not be persisted");
            return envelope::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "stop-not-persisted",
                &format!(
                    "The running workflows were stopped ({}), but Stop everything could not be written, so it does not hold across a restart and schedules were not paused.",
                    plural(stopped, "running workflow")
                ),
                Some("Try again, or run `agentic stop` with `agentic serve` stopped."),
            );
        }
        Err(_) => {
            return envelope::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "stop-not-persisted",
                "The running workflows were stopped, but Stop everything could not be written.",
                Some("Try again, or run `agentic stop` with `agentic serve` stopped."),
            );
        }
    };
    redacted::json(
        StatusCode::OK,
        &StopDto {
            held: true,
            stopped_runs: stopped,
            paused_schedules: paused,
            words: format!(
                "Stopped {} and paused {}; nothing starts on its own until Stop everything is released (`agentic stop --release`, or the app's release). A run you start yourself runs, only that run.",
                plural(stopped, "running workflow"),
                plural(paused, "schedule")
            ),
        },
    )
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
