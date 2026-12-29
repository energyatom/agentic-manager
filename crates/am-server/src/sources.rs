//! Story 4.32 (AD-39): a Local Repository Source's drop-folder status, and
//! the refusal of a held-file release over the API. Story 12.1: the list of
//! Sources, and a person's test and load of one.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::redacted;
use crate::state::{AppState, SourceRefusal};

fn no_desk() -> Response {
    envelope::error(
        StatusCode::SERVICE_UNAVAILABLE,
        "no-source-desk",
        "this server has no open project whose Sources it can read",
        Some("open a project with `agentic serve --project <folder>`"),
    )
}

/// `GET /api/v1/sources`: every Source of the project, with its last load.
pub(crate) async fn list(State(state): State<AppState>) -> Response {
    let Some(desk) = state.source_desk() else {
        return no_desk();
    };
    match tokio::task::spawn_blocking(move || desk.list()).await {
        Ok(Ok(sources)) => {
            redacted::json(StatusCode::OK, &serde_json::json!({ "sources": sources }))
        }
        Ok(Err(why)) => envelope::error(
            StatusCode::CONFLICT,
            "sources-unreadable",
            &redacted::text(&format!("the Sources cannot be shown: {why}")),
            Some("fix the project's config (`agentic validate`), then ask again"),
        ),
        Err(_) => envelope::internal(),
    }
}

/// `POST /api/v1/sources/{id}/test`: the rows a load would take now.
pub(crate) async fn test(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(desk) = state.source_desk() else {
        return no_desk();
    };
    match desk.test(id).await {
        Ok(Some(tested)) => redacted::json(StatusCode::OK, &tested),
        Ok(None) => envelope::not_found(),
        Err(refusal) => refused(refusal),
    }
}

/// `POST /api/v1/sources/{id}/load`: starts a load and answers its run.
pub(crate) async fn load(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(desk) = state.source_desk() else {
        return no_desk();
    };
    match desk.load(id).await {
        Ok(Some(run_id)) => redacted::json(
            StatusCode::ACCEPTED,
            &serde_json::json!({ "runId": run_id }),
        ),
        Ok(None) => envelope::not_found(),
        Err(refusal) => refused(refusal),
    }
}

fn refused(refusal: SourceRefusal) -> Response {
    let (status, code, why) = match refusal {
        SourceRefusal::Terminal(why) => (StatusCode::FORBIDDEN, "terminal-required", why),
        SourceRefusal::Refused(why) => (StatusCode::CONFLICT, "source-refused", why),
    };
    envelope::error(status, code, &redacted::text(&why), None)
}

/// `GET /api/v1/sources/{id}/status`: files waiting, held files, leftover
/// hidden files and the last load, through am-app's [`crate::SourceStatus`].
pub(crate) async fn status(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(source) = state.source_status() else {
        return envelope::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "no-source-status",
            "this server has no open project whose Sources it can read",
            Some("open a project with `agentic serve --project <folder>`"),
        );
    };
    let found = match tokio::task::spawn_blocking(move || source.status(&id)).await {
        Ok(found) => found,
        Err(_) => return envelope::internal(),
    };
    match found {
        Ok(Some(dto)) => redacted::json(StatusCode::OK, &dto),
        Ok(None) => envelope::not_found(),
        Err(why) => envelope::error(
            StatusCode::CONFLICT,
            "source-unreadable",
            &format!("the Source's status cannot be shown: {why}"),
            Some("fix the project's config (`agentic validate`), then ask again"),
        ),
    }
}

/// `POST /api/v1/sources/{id}/retry-held`: refused to every caller (owner,
/// 2026-12-14): a held file is released only by a person at an interactive
/// terminal. Nothing is read or written.
pub(crate) async fn retry_held(Path(id): Path<String>) -> Response {
    let _ = id;
    envelope::error(
        StatusCode::FORBIDDEN,
        "terminal-required",
        "Held files are released only by you, on an interactive terminal: run `agentic sources load <source-id> --retry-held` there. Nothing was released.",
        Some("Run `agentic sources load <source-id> --retry-held` in a terminal."),
    )
}
