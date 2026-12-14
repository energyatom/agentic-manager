//! Story 4.32 (AD-39): a Local Repository Source's drop-folder status, and
//! the refusal of a held-file release over the API.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::redacted;
use crate::state::AppState;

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
