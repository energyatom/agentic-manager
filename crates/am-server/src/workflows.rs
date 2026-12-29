//! `GET /api/v1/workflows` (epic org-seats-ui story 7; R12; AD-9, AD-14),
//! read only: the open project's workflows, each with what a run may cost
//! now, the cap that may stop it and its last run. The figures come from
//! am-app's source ([`crate::WorkflowSource`]); without one, or with a
//! config that does not load, refused in words.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::redacted;
use crate::state::AppState;

pub(crate) async fn list(State(state): State<AppState>) -> Response {
    let Some(source) = state.workflow_source() else {
        return envelope::no_project();
    };
    match source.workflows().await {
        Ok(workflows) => redacted::json(StatusCode::OK, &workflows),
        Err(why) => envelope::error(
            StatusCode::CONFLICT,
            "config-unreadable",
            &redacted::text(&format!("The workflows cannot be shown: {why}")),
            Some("Fix the project's config (`agentic validate`), then ask again."),
        ),
    }
}
