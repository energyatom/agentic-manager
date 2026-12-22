//! Run status over `/api/v1` (AD-14): `GET /api/v1/runs` lists the open
//! project's runs, newest first; `GET /api/v1/runs/{id}` returns one run
//! with its steps. Both read through the project store's read-only
//! `am_store::Reader` (story 3.1's rows). No project open: `no-project`;
//! an unknown id: `not-found`.
//!
//! Story 4.1 (AD-14, AD-15, AD-19; owner answer 5): `POST /api/v1/runs`
//! starts a run as the owner through the process's run driver, with the CLI
//! token only (a browser session is refused here, in the handler) and an
//! idempotency key; `GET /api/v1/schedules` lists the schedules as `agentic
//! schedules list` does. Its Q8 addendum: `GET /api/v1/notices` lists the
//! open notices (not tied to a run), read only, their untrusted detail
//! redacted and marked untrusted.

use am_api::{
    BudgetAlertDto, BudgetLineDto, BudgetsDto, NoticeDto, RunDetailDto, RunDto, RunStartBody,
    RunStartDto, ScheduleDto, StepDto,
};
use am_domain::{Actor, RunStartRequest, RunStarted};
use am_store::{Reader, RunRow, StepRow};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;

use crate::guard::Authed;

use crate::envelope;
use crate::redacted;
use crate::state::AppState;

pub(crate) fn run_dto(r: RunRow) -> RunDto {
    RunDto {
        id: r.id,
        workflow: r.workflow,
        status: r.status,
        created_at: r.created_at,
        finished_at: r.finished_at,
    }
}

pub(crate) fn step_dto(run_id: &str, s: StepRow) -> StepDto {
    StepDto {
        id: s.id,
        run_id: run_id.to_string(),
        step_key: s.step_key,
        seq: s.seq,
        status: s.status,
        started_at: s.started_at,
        finished_at: s.finished_at,
    }
}

/// Runs `read` on a fresh read-only connection to the open project's
/// store, off the async threads.
pub(crate) async fn read<T, F>(state: &AppState, read: F) -> Result<T, fn() -> Response>
where
    T: Send + 'static,
    F: FnOnce(&Reader) -> Result<T, am_store::StoreError> + Send + 'static,
{
    let Some(db) = state.project_db() else {
        return Err(envelope::no_project);
    };
    match tokio::task::spawn_blocking(move || {
        let reader = Reader::open(&db)?;
        read(&reader)
    })
    .await
    {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "the project's store could not be read");
            Err(envelope::store_unreadable)
        }
        Err(_) => Err(envelope::internal),
    }
}

pub(crate) async fn list(State(state): State<AppState>) -> Response {
    match read(&state, |r| r.runs()).await {
        Ok(rows) => {
            let runs: Vec<RunDto> = rows.into_iter().map(run_dto).collect();
            redacted::json(StatusCode::OK, &runs)
        }
        Err(refused) => refused(),
    }
}

pub(crate) async fn one(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let found = read(&state, move |r| {
        let Some(run) = r.run(&id)? else {
            return Ok(None);
        };
        let steps = r.steps(&run.id)?;
        Ok(Some((run, steps)))
    })
    .await;
    match found {
        Ok(Some((run, steps))) => {
            let steps = steps.into_iter().map(|s| step_dto(&run.id, s)).collect();
            redacted::json(
                StatusCode::OK,
                &RunDetailDto {
                    run: run_dto(run),
                    steps,
                },
            )
        }
        Ok(None) => envelope::not_found(),
        Err(refused) => refused(),
    }
}

/// `POST /api/v1/runs` (story 4.1): CLI token only; `{workflow,
/// idempotencyKey}`; the run started as the owner, `running` or `queued`;
/// the same key again answers the run it started. A refusal writes nothing.
pub(crate) async fn start(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    if !matches!(authed.as_deref(), Some(Authed::Token)) {
        return envelope::error(
            StatusCode::FORBIDDEN,
            "cli-token-required",
            "A run starts over the API only with this launch's CLI token: starting a run is the owner's decision. Nothing was started.",
            Some("Start it with `agentic run`, or call the API with the CLI token."),
        );
    }
    let Ok(body) = serde_json::from_slice::<RunStartBody>(&body) else {
        return envelope::bad_request(
            "The body must be JSON {\"workflow\": \"<id>\", \"idempotencyKey\": \"<key>\"}. Nothing was started.",
        );
    };
    if body.workflow.is_empty() || body.idempotency_key.is_empty() {
        return envelope::bad_request(
            "Both the workflow and the idempotency key are needed. Nothing was started.",
        );
    }
    let Some(driver) = state.run_driver() else {
        return envelope::no_project();
    };
    let started = driver
        .start(RunStartRequest::Manual {
            workflow: body.workflow,
            key: body.idempotency_key,
            by: Actor::Human {
                person: "owner".into(),
                hat: "Owner".into(),
            },
        })
        .await;
    match started {
        Ok(RunStarted::Started { run_id } | RunStarted::Queued { run_id }) => {
            // The run's state now (a known key's run may have ended):
            // `queued`, `running`, or its end (`succeeded`, `failed`,
            // `cancelled`).
            let id = run_id.clone();
            let status = match read(&state, move |r| r.run(&id)).await {
                Ok(Some(row)) => row.status,
                Ok(None) => return envelope::internal(),
                Err(refused) => return refused(),
            };
            redacted::json(StatusCode::OK, &RunStartDto { run_id, status })
        }
        Ok(RunStarted::Busy { blocking_run }) => envelope::error(
            StatusCode::CONFLICT,
            "run-not-started",
            &redacted::text(&format!(
                "The workflow has the unfinished run {blocking_run}. Nothing was started."
            )),
            None,
        ),
        Err(e) if e.is_stopped() => envelope::error(
            StatusCode::CONFLICT,
            "server-stopped",
            "Stop everything holds (`agentic stop`), so this start was refused. Nothing was started.",
            Some("Release it with `agentic stop --release`, then start the run again."),
        ),
        Err(e) => {
            tracing::warn!("a run start over the API was refused: {e}");
            envelope::error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "run-not-started",
                &redacted::text(&format!("The run was not started: {e}")),
                Some(
                    "Run `agentic validate` on the project, or `agentic run <workflow>` for the words.",
                ),
            )
        }
    }
}

fn schedule_dto(e: am_engine::scheduler::ScheduleEntry) -> ScheduleDto {
    ScheduleDto {
        id: e.id,
        workflow: e.workflow,
        index: e.index,
        cron: e.cron,
        timezone: e.timezone,
        words: e.words,
        state: e.state,
        next_fire: e.next_fire,
        last_fired: e.last_fired,
        resume: e.resume,
        event: e.event,
        cross_team: e.cross_team,
    }
}

/// `POST /api/v1/schedules/{id}/pause` (story 4.3; AD-8, AD-15): the
/// owner pauses one `active` schedule (`paused:owner`); the answer is the
/// schedule as it is now.
pub(crate) async fn pause_schedule(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    change_schedule(state, id, None).await
}

/// `POST /api/v1/schedules/{id}/resume` (story 4.3; AD-8, AD-15): the
/// owner resumes one paused schedule (`active`, its next fire from the
/// server's now); an `active` one is refused. Owner decision on PR 145
/// (Q5, 2026-12-12): no schedule is resumed with the CLI token, whatever
/// its state, until story 9.6 (refused in words, nothing written): any
/// program running as the owner can read that token, and `agentic
/// schedules resume` checks the terminal and the owner's children first. A
/// session's resume is unchanged. The refusal comes before any write, so
/// no check-then-write race remains on this path.
///
/// Story 4.15 (AD-15, AD-16, AD-44): an event trigger whose source is
/// another department's is resumed in two calls, as Raise once is: the
/// first writes nothing and sends a single-use confirm token on the
/// session's live WebSocket (202); the second carries it
/// (`{"confirmToken": T}`) and resumes. A token that does not confirm
/// exactly this resume is 403 `confirm-token-invalid`, nothing written.
pub(crate) async fn resume_schedule(
    State(state): State<AppState>,
    Path(id): Path<String>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let token = matches!(authed, Some(Extension(Authed::Token)));
    let presented: Option<String> = serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| {
            v.get("confirmToken")
                .and_then(|t| t.as_str())
                .map(String::from)
        });
    if token {
        if let Some(t) = &presented {
            state.confirm().burn(t);
        }
        return change_schedule(state, id, Some(true)).await;
    }
    let sid = match authed.as_deref() {
        Some(Authed::Session { sid, .. }) => Some(sid.clone()),
        _ => None,
    };
    let cross = match cross_team_event(&state, &id).await {
        Ok(c) => c,
        Err(response) => return *response,
    };
    let Some(on) = cross else {
        if let Some(t) = &presented {
            state.confirm().burn(t);
        }
        return change_schedule(state, id, Some(false)).await;
    };
    let Some(sid) = sid else {
        return envelope::websocket_required();
    };
    let now = state.now();
    // The token confirms this trigger with the source the person was shown:
    // a sync that changes its `on` between the two calls voids it.
    let decision = format!("resume_trigger {on}");
    let req = crate::confirm::Request {
        sid: &sid,
        item_id: &id,
        decision: &decision,
        amount: 0,
    };
    let Some(presented) = presented else {
        let issued = state.confirm().issue(&req, now);
        return match issued {
            Some(mut issued) => {
                issued.words = format!(
                    "Resuming trigger {id} lets it start runs from another department's event (`{on}`), which widens what runs may start (AD-15, AD-44). Confirm with the token sent to this window."
                );
                redacted::json(StatusCode::ACCEPTED, &issued)
            }
            None => envelope::websocket_required(),
        };
    };
    if !state.confirm().take(&presented, &req, now) {
        return envelope::confirm_token_invalid();
    }
    confirmed_resume(state, id).await
}

/// The `on` of the event trigger `id` when its source is another
/// department's; `None` for any other trigger or an unknown id.
async fn cross_team_event(state: &AppState, id: &str) -> Result<Option<String>, Box<Response>> {
    let Some(db) = state.project_db() else {
        return Err(Box::new(envelope::no_project()));
    };
    let id = id.to_string();
    let found = tokio::task::spawn_blocking(move || {
        let reader = Reader::open(&db)?;
        Ok::<_, am_store::StoreError>(
            reader
                .event_triggers()?
                .into_iter()
                .find(|e| e.id == id && e.cross_team && e.state != am_store::ACTIVE)
                .map(|e| e.on),
        )
    })
    .await;
    match found {
        Ok(Ok(on)) => Ok(on),
        _ => Err(Box::new(envelope::internal())),
    }
}

/// The person's confirmed resume of the event trigger `id`.
async fn confirmed_resume(state: AppState, id: String) -> Response {
    use am_engine::scheduler::{ScheduleError, list, resume_trigger_confirmed_with};
    let (Some(db), Some(writer)) = (state.project_db(), state.project_writer()) else {
        return envelope::no_project();
    };
    let done = tokio::task::spawn_blocking(move || {
        let owner = Actor::Human {
            person: "owner".into(),
            hat: "Owner".into(),
        };
        resume_trigger_confirmed_with(&writer, owner, &id)?;
        let reader = Reader::open(&db)?;
        Ok::<_, ScheduleError>(list(&reader)?.into_iter().find(|e| e.id == id))
    })
    .await;
    match done {
        Ok(Ok(Some(entry))) => redacted::json(StatusCode::OK, &schedule_dto(entry)),
        Ok(Ok(None)) => envelope::not_found(),
        Ok(Err(ScheduleError::Store(am_store::StoreError::Invalid(words)))) => envelope::error(
            StatusCode::CONFLICT,
            "schedule-not-changed",
            &redacted::text(&words),
            None,
        ),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "a trigger could not be resumed");
            envelope::internal()
        }
        Err(_) => envelope::internal(),
    }
}

/// `resume` is `Some(by the CLI token)` for a resume, `None` for a pause.
async fn change_schedule(state: AppState, id: String, resume: Option<bool>) -> Response {
    use am_engine::scheduler::{ScheduleError, list, pause_trigger_with, resume_trigger_with};
    let (Some(db), Some(writer)) = (state.project_db(), state.project_writer()) else {
        return envelope::no_project();
    };
    let now = state.now();
    let done = tokio::task::spawn_blocking(move || {
        let owner = Actor::Human {
            person: "owner".into(),
            hat: "Owner".into(),
        };
        let reader = Reader::open(&db)?;
        if let Some(by_token) = resume {
            if by_token {
                if reader.trigger(&id)?.is_none() {
                    return Err(ScheduleError::NoSchedule(id));
                }
                return Err(ScheduleError::Refused(format!(
                    "a schedule is not resumed with the CLI token until story 9.6: resume {id} in the app, or stop `agentic serve` first and run `agentic schedules resume {id}` on a terminal; nothing was written"
                )));
            }
            resume_trigger_with(&reader, &writer, owner, &id, now)?;
        } else {
            pause_trigger_with(&reader, &writer, owner, &id)?;
        }
        Ok::<_, ScheduleError>(list(&reader)?.into_iter().find(|e| e.id == id))
    })
    .await;
    match done {
        Ok(Ok(Some(entry))) => redacted::json(StatusCode::OK, &schedule_dto(entry)),
        Ok(Ok(None)) => envelope::not_found(),
        Ok(Err(ScheduleError::NoSchedule(_))) => envelope::not_found(),
        Ok(Err(ScheduleError::Refused(words))) => envelope::error(
            StatusCode::CONFLICT,
            "schedule-not-changed",
            &redacted::text(&words),
            Some("`GET /api/v1/schedules` shows each schedule's state."),
        ),
        Ok(Err(ScheduleError::Store(am_store::StoreError::Invalid(words)))) => envelope::error(
            StatusCode::CONFLICT,
            "schedule-not-changed",
            &redacted::text(&words),
            None,
        ),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "a schedule could not be changed");
            envelope::internal()
        }
        Err(_) => envelope::internal(),
    }
}

/// `GET /api/v1/schedules` (story 4.1): every schedule, by workflow, then
/// index, with its words.
pub(crate) async fn schedules(State(state): State<AppState>) -> Response {
    let listed = read(&state, |r| {
        am_engine::scheduler::list(r).map_err(|e| match e {
            am_engine::scheduler::ScheduleError::Store(e) => e,
            e => am_store::StoreError::Invalid(e.to_string()),
        })
    })
    .await;
    match listed {
        Ok(entries) => {
            let dtos: Vec<ScheduleDto> = entries.into_iter().map(schedule_dto).collect();
            redacted::json(StatusCode::OK, &dtos)
        }
        Err(refused) => refused(),
    }
}

/// `GET /api/v1/notices` (story 4.1, Q8 addendum): the open notices, newest
/// first. The detail is untrusted data (AD-10): read for a person only as
/// words, marked untrusted, and, like every string here, redacted.
pub(crate) async fn notices(State(state): State<AppState>) -> Response {
    match read(&state, |r| r.open_notices()).await {
        Ok(rows) => {
            let dtos: Vec<NoticeDto> = rows
                .into_iter()
                .map(|n| NoticeDto {
                    detail: am_store::person_words(&n.detail).to_string(),
                    detail_untrusted: true,
                    id: n.id,
                    kind: n.kind,
                    title: n.title,
                    body: n.body,
                    created_at: n.created_at,
                })
                .collect();
            redacted::json(StatusCode::OK, &dtos)
        }
        Err(refused) => refused(),
    }
}

/// `GET /api/v1/budgets` (story 4.2, AD-9): every configured cap's meter
/// (settled and reserved against the cap) and every 80% alert, read from
/// the same sums the writer checks reservations with. Without a budget
/// source, or with a config that does not load, refused in words.
pub(crate) async fn budgets(State(state): State<AppState>) -> Response {
    let Some(source) = state.budget_source() else {
        return envelope::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "no-budget-source",
            "this server has no project config to read the caps from, so it cannot show them",
            Some("open a project with `agentic serve --project <folder>`"),
        );
    };
    // The config load reads files: off the executor, as the store read is.
    let loaded = match tokio::task::spawn_blocking(move || source.budgets()).await {
        Ok(loaded) => loaded,
        Err(_) => return envelope::internal(),
    };
    let (budgets, currency, week, month) = match loaded {
        Ok(found) => found,
        Err(why) => {
            return envelope::error(
                StatusCode::CONFLICT,
                "config-unreadable",
                &format!("the caps cannot be shown: the project's config cannot be read: {why}"),
                Some("fix the project's config (`agentic validate`), then ask again"),
            );
        }
    };
    let current_week = week.clone();
    let read_out = read(&state, move |r| {
        Ok((
            r.budget_lines(&budgets, &currency, &week, &month)?,
            r.budget_alerts()?,
        ))
    })
    .await;
    match read_out {
        Ok((lines, alerts)) => {
            let dto = BudgetsDto {
                week: current_week,
                caps: lines
                    .into_iter()
                    .map(|l| BudgetLineDto {
                        scope: l.scope.as_str().to_string(),
                        key: l.key,
                        period: l.period,
                        currency: l.currency,
                        settled_micro: l.settled_micro,
                        reserved_micro: l.reserved_micro,
                        cap_micro: l.cap_micro,
                        unchecked: l.unchecked,
                    })
                    .collect(),
                alerts: alerts
                    .into_iter()
                    .map(|a| BudgetAlertDto {
                        scope: a.scope.as_str().to_string(),
                        key: a.key,
                        period: a.period,
                        currency: a.currency,
                        spend_micro: a.spend_micro,
                        cap_micro: a.cap_micro,
                        created_at: a.created_at,
                    })
                    .collect(),
            };
            redacted::json(StatusCode::OK, &dto)
        }
        Err(refused) => refused(),
    }
}
