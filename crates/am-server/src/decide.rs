//! Open decisions (story 5.19; AD-15, AD-32): the routes of a folder whose
//! project stays closed until a person decides, and of the open report's
//! `.gitignore` line. All are UI class: the guard refuses the CLI token.
//!
//! - `POST /api/v1/project/check`: reads again why the folder stays closed;
//!   opens its project when nothing keeps it closed any more.
//! - `POST /api/v1/project/decide`: both calls carry the action and `shown`,
//!   what the page's decision was read from; a difference is 409
//!   `decision-changed`, nothing written. Call 1 answers 202, decides
//!   nothing and sends a single-use confirm token on the asking session's
//!   live socket. Call 2 carries the token, taken only for the same action
//!   and the same `shown`, and [`ProjectOpener::decide`] carries it out as
//!   the person, after reading the reason again under its own lock.
//! - `GET`, `POST /api/v1/project/ignore`: whether an open project's marker
//!   could be committed, and the one line that prevents it.

use am_api::{ProjectActionDto, ProjectDecideBody};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;

use crate::guard::Authed;
use crate::state::AppState;
use crate::wizard::{
    CreateRefusal, CreateRefusalKind, ProjectOpener, answer, owner, refused, with_opener,
};
use crate::{envelope, redacted};

pub(crate) const CHECK_PATH: &str = "/api/v1/project/check";
pub(crate) const DECIDE_PATH: &str = "/api/v1/project/decide";
pub(crate) const IGNORE_PATH: &str = "/api/v1/project/ignore";

/// The confirm token's item and its decision's prefix.
const ITEM: &str = "project-decision";

pub(crate) async fn check(State(state): State<AppState>) -> Response {
    let Some(opener) = state.project_opener() else {
        return envelope::no_project();
    };
    // In a task of its own: a page that goes away meanwhile never leaves the
    // project half opened.
    match tokio::spawn(async move { opener.check(&state).await }).await {
        Ok(done) => answer(done),
        Err(_) => envelope::internal(),
    }
}

/// Whether the page still shows what holds the folder, and may decide so.
fn offered(
    opener: &dyn ProjectOpener,
    action: ProjectActionDto,
    shown: &str,
) -> Result<(), CreateRefusal> {
    match opener.status().decision {
        Some(now) if now.shown == shown && now.actions.contains(&action) => Ok(()),
        _ => Err(CreateRefusal {
            kind: CreateRefusalKind::DecisionChanged,
            words: "This changed since the page opened. Nothing was done.".into(),
        }),
    }
}

/// The words a confirm token goes out with.
fn does(action: ProjectActionDto) -> &'static str {
    match action {
        ProjectActionDto::OpenHere => "Opens the project here and replaces the other Mac's marker.",
        ProjectActionDto::ConfirmMove => "Makes this folder the project.",
        ProjectActionDto::KeepState => "Writes the recorded id back into company.yaml.",
        ProjectActionDto::TreatAsNew => "Gives this folder an id of its own.",
    }
}

fn token_invalid() -> Response {
    envelope::error(
        StatusCode::FORBIDDEN,
        "confirm-token-invalid",
        "This confirmation is not valid for this decision: it was used already, it is older than two minutes, it was sent for another session or window, or its window's connection closed. It is used up now. Nothing was done.",
        None,
    )
}

pub(crate) async fn decide(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let Ok(ProjectDecideBody {
        action,
        shown,
        confirm_token: token,
    }) = serde_json::from_slice(&body)
    else {
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request(
            "The body must be JSON {\"action\", \"shown\"} on the first call, with \"confirmToken\" on the second. Nothing was done.",
        );
    };
    let burn = || {
        if let Some(t) = &token {
            state.confirm().burn(t);
        }
    };
    let Some(Authed::Session { sid, .. }) = authed.as_deref() else {
        burn();
        return envelope::session_required();
    };
    let Some(opener) = state.project_opener() else {
        burn();
        return envelope::no_project();
    };
    let (reader, seen) = (opener.clone(), shown.clone());
    let checked =
        tokio::task::spawn_blocking(move || offered(reader.as_ref(), action, &seen)).await;
    match checked {
        Ok(Ok(())) => {}
        // The yes was for what was shown: it is spent.
        Ok(Err(refusal)) => {
            burn();
            return refused(refusal);
        }
        Err(_) => {
            burn();
            return envelope::internal();
        }
    }
    let decision = format!("{ITEM}#{action:?}#{shown}");
    let req = crate::confirm::Request {
        sid,
        item_id: ITEM,
        decision: &decision,
        amount: 0,
    };
    let Some(token) = &token else {
        return match state.confirm().issue(&req, state.now()) {
            Some(mut issued) => {
                issued.words = does(action).into();
                redacted::json(StatusCode::ACCEPTED, &issued)
            }
            None => envelope::websocket_required_for("Deciding how the project opens"),
        };
    };
    if !state.confirm().take(token, &req, state.now()) {
        return token_invalid();
    }
    // In a task of its own, as `check`.
    let of = state.clone();
    let task = tokio::spawn(async move { opener.decide(&of, owner(), action, shown).await });
    match task.await {
        Ok(done) => answer(done),
        Err(_) => envelope::internal(),
    }
}

pub(crate) async fn ignore(State(state): State<AppState>) -> Response {
    with_opener(&state, |opener| opener.ignore()).await
}

pub(crate) async fn add_ignore(State(state): State<AppState>) -> Response {
    with_opener(&state, |opener| opener.add_ignore(owner())).await
}
