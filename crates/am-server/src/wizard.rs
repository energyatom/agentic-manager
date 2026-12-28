//! The pre-open state and the first-run wizard (epic 5 story 16; AD-15,
//! AD-32).
//!
//! - `GET /api/v1/status` (CLI class): whether a project is open.
//! - `GET /api/v1/wizard`, `POST /api/v1/wizard/company` and `POST
//!   /api/v1/wizard/complete` (UI class): the wizard's step, its create of
//!   `company.yaml`, and a later step done.
//!
//! The server creates and opens nothing itself: all four go through am-app's
//! [`ProjectOpener`]. While no project is open the guard answers every route
//! but the pages, the sign-in exchanges and [`ANSWERS_PRE_OPEN`] with 409
//! `project_not_open`.

use std::sync::Arc;

use am_api::{
    CreateCompanyBody, ProjectActionDto, ProjectIgnoreDto, ProjectStatusDto, WizardDto,
    WizardStepBody,
};
use am_domain::{Actor, BoxFuture};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;

use crate::decide::{CHECK_PATH, DECIDE_PATH};
use crate::routes::RouteSpec;
use crate::state::AppState;
use crate::{EVENTS_PATH, envelope, redacted};

pub(crate) const STATUS_PATH: &str = "/api/v1/status";
pub(crate) const WIZARD_PATH: &str = "/api/v1/wizard";
pub(crate) const COMPANY_PATH: &str = "/api/v1/wizard/company";
pub(crate) const COMPLETE_PATH: &str = "/api/v1/wizard/complete";
pub(crate) const OPEN_PATH: &str = "/api/v1/open";

/// The session and CLI routes that answer with no open project (AD-32).
const ANSWERS_PRE_OPEN: [(&str, &str); 7] = [
    ("POST", CHECK_PATH),
    ("POST", DECIDE_PATH),
    ("GET", EVENTS_PATH),
    ("POST", OPEN_PATH),
    ("GET", STATUS_PATH),
    ("GET", WIZARD_PATH),
    ("POST", COMPANY_PATH),
];

/// Whether `route` answers while no project is open.
pub(crate) fn answers_pre_open(route: &RouteSpec) -> bool {
    ANSWERS_PRE_OPEN.contains(&(route.method.as_str(), route.path.as_str()))
}

/// Why the opener refused, as the routes answer it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateRefusalKind {
    /// The folder holds a `company.yaml` already.
    CompanyExists,
    /// The folder is marked open on another Mac.
    OpenElsewhere,
    /// What was asked cannot be made.
    Invalid,
    /// Story 5.19: what keeps the project closed is not what was shown, or
    /// the action does not settle it.
    DecisionChanged,
    Failed,
}

/// A refusal in words for the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateRefusal {
    pub kind: CreateRefusalKind,
    pub words: String,
}

/// am-app's opener of the served folder: the one way the server learns
/// whether a project is open, creates one and opens it.
pub trait ProjectOpener: Send + Sync {
    /// Whether the project is open, read fresh.
    fn status(&self) -> ProjectStatusDto;
    fn wizard(&self) -> Result<WizardDto, CreateRefusal>;
    /// Creates the project as `by` and installs it in `state`
    /// ([`AppState::open_project`]).
    fn create(
        &self,
        state: &AppState,
        by: Actor,
        body: CreateCompanyBody,
    ) -> BoxFuture<Result<ProjectStatusDto, CreateRefusal>>;
    /// Records a later step as done by `by`.
    fn complete(&self, by: Actor, step: u8) -> Result<ProjectStatusDto, CreateRefusal>;
    /// Story 5.19: reads again why the folder stays closed, and installs its
    /// project in `state` when nothing keeps it closed any more.
    fn check(&self, state: &AppState) -> BoxFuture<Result<ProjectStatusDto, CreateRefusal>>;
    /// Carries out `by`'s decision on what the page `shown`, and installs
    /// the project in `state`; a status that is still not open names what
    /// else keeps it closed. Refused for anyone but a person.
    fn decide(
        &self,
        state: &AppState,
        by: Actor,
        action: ProjectActionDto,
        shown: String,
    ) -> BoxFuture<Result<ProjectStatusDto, CreateRefusal>>;
    /// Whether to offer the open project's `.gitignore` line.
    fn ignore(&self) -> Result<ProjectIgnoreDto, CreateRefusal>;
    /// Adds that line as `by`; refused for anyone but a person.
    fn add_ignore(&self, by: Actor) -> Result<ProjectIgnoreDto, CreateRefusal>;
}

/// The person at the signed-in page.
pub(crate) fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

pub(crate) fn refused(r: CreateRefusal) -> Response {
    let (status, code) = match r.kind {
        CreateRefusalKind::DecisionChanged => (StatusCode::CONFLICT, "decision-changed"),
        CreateRefusalKind::CompanyExists => (StatusCode::CONFLICT, "company-exists"),
        CreateRefusalKind::OpenElsewhere => (StatusCode::CONFLICT, "open-elsewhere"),
        CreateRefusalKind::Invalid => (StatusCode::UNPROCESSABLE_ENTITY, "invalid"),
        CreateRefusalKind::Failed => (StatusCode::INTERNAL_SERVER_ERROR, "failed"),
    };
    envelope::error(status, code, &redacted::text(&r.words), None)
}

pub(crate) fn answer<T: serde::Serialize>(done: Result<T, CreateRefusal>) -> Response {
    match done {
        Ok(v) => redacted::json(StatusCode::OK, &v),
        Err(r) => refused(r),
    }
}

/// `work` with the opener, off the executor (it reads files or the store).
pub(crate) async fn with_opener<T: serde::Serialize + Send + 'static>(
    state: &AppState,
    work: impl FnOnce(Arc<dyn ProjectOpener>) -> Result<T, CreateRefusal> + Send + 'static,
) -> Response {
    let Some(opener) = state.project_opener() else {
        return envelope::no_project();
    };
    match tokio::task::spawn_blocking(move || work(opener)).await {
        Ok(done) => answer(done),
        Err(_) => envelope::internal(),
    }
}

pub(crate) async fn status(State(state): State<AppState>) -> Response {
    if state.project_opener().is_none() {
        let none = ProjectStatusDto {
            project: "none".into(),
            folder: None,
            refusal: None,
            step: None,
            decision: None,
        };
        return redacted::json(StatusCode::OK, &none);
    }
    with_opener(&state, |opener| Ok(opener.status())).await
}

pub(crate) async fn wizard(State(state): State<AppState>) -> Response {
    with_opener(&state, |opener| opener.wizard()).await
}

pub(crate) async fn company(State(state): State<AppState>, body: Bytes) -> Response {
    let Ok(body) = serde_json::from_slice::<CreateCompanyBody>(&body) else {
        return envelope::bad_request(
            "The body must be JSON {\"name\", \"timezone\", \"currency\"}. Nothing was written.",
        );
    };
    let Some(opener) = state.project_opener() else {
        return envelope::no_project();
    };
    // In a task of its own: a page that goes away meanwhile never leaves the
    // project half opened.
    let task = tokio::spawn(async move { opener.create(&state, owner(), body).await });
    match task.await {
        Ok(done) => answer(done),
        Err(_) => envelope::internal(),
    }
}

pub(crate) async fn complete(State(state): State<AppState>, body: Bytes) -> Response {
    let Ok(WizardStepBody { step }) = serde_json::from_slice(&body) else {
        return envelope::bad_request("The body must be JSON {\"step\"}. Nothing was written.");
    };
    with_opener(&state, move |opener| opener.complete(owner(), step)).await
}
