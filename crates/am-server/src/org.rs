//! Story 5.1 (AD-14): `GET /api/v1/org`, the company name and teams the
//! shell's toolbar, sidebar and Org route show, through am-app's
//! [`crate::OrgSource`].

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::redacted;
use crate::state::AppState;

pub(crate) async fn get(State(state): State<AppState>) -> Response {
    let Some(source) = state.org_source() else {
        return envelope::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "no-org-source",
            "this server has no open project whose teams it can list",
            Some("open a project with `agentic serve --project <folder>`"),
        );
    };
    // The config load reads files: off the executor.
    let loaded = match tokio::task::spawn_blocking(move || source.org()).await {
        Ok(loaded) => loaded,
        Err(_) => return envelope::internal(),
    };
    match loaded {
        Ok(org) => redacted::json(StatusCode::OK, &org),
        // The loader's text can name an absolute path; it stays out of the
        // response (review round 1, D6). `agentic validate` shows the detail.
        Err(_) => envelope::error(
            StatusCode::CONFLICT,
            "config-unreadable",
            "the teams cannot be shown: the project's config cannot be read",
            Some("run `agentic validate` on the project, fix what it names, then ask again"),
        ),
    }
}
