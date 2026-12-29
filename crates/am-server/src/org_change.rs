//! Story 5.10 (R3, R23; AD-15): the org chart's changes, through am-app's
//! [`OrgDesk`].
//!
//! - `GET /api/v1/roles`: the role templates and what each brings; with
//!   `/{id}/models`, the models a new seat of it can run on.
//! - `GET /api/v1/seats/{id}/removal`: what still uses the seat.
//! - `POST /api/v1/org/change`: one change, one config edit. One the desk
//!   asks a confirmation for is two calls (`two_step.rs`).
//!
//! All UI class: only the person changes the chart, and only the person
//! deletes a seat's file (DR-545; owner, 2026-12-30).

use am_api::{OrgChangeBody, OrgChangeDto, OrgChangedDto, RolesDto, SeatRemovalDto};
use am_domain::Actor;
use am_domain::widening::{Widening, WideningConsent};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;

use crate::config_edit::{
    EditRefusal, EditRefusalKind, owner, refusal_response, unavailable, unreadable,
};
use crate::envelope;
use crate::guard::Authed;
use crate::redacted;
use crate::state::AppState;
use crate::two_step::{Shown, Token};

/// What a change would write and widen, for the person to read first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgPlan {
    pub diff: String,
    pub words: String,
    /// What the person confirms, a sentence each.
    pub effects: Vec<String>,
    /// Whether the person confirms it even when nothing widens.
    pub confirm: bool,
    /// Every widening of the write: what the consent covers.
    pub widenings: Vec<Widening>,
}

/// Story 5.10: am-app's org desk. The only caller of `apply` is this
/// module's UI-class handler, which hands in the person.
pub trait OrgDesk: Send + Sync {
    /// The role templates, or why the config cannot be read.
    fn roles(&self) -> Result<RolesDto, String>;
    /// What still uses `seat`, `Ok(None)` when there is no such seat.
    fn removal(&self, seat: &str) -> Result<Option<SeatRemovalDto>, String>;
    /// Every check of `change`, and what it would do. Writes nothing.
    fn plan(&self, change: &OrgChangeDto) -> Result<OrgPlan, EditRefusal>;
    /// `change` by `by`, as one edit, refused when it needs a confirmation
    /// `consent` is not.
    fn apply(
        &self,
        by: Actor,
        change: OrgChangeDto,
        consent: Option<WideningConsent>,
    ) -> Result<OrgChangedDto, EditRefusal>;
}

/// `GET /api/v1/roles`.
pub(crate) async fn roles(State(state): State<AppState>) -> Response {
    let Some(desk) = state.org_desk() else {
        return unavailable();
    };
    match tokio::task::spawn_blocking(move || desk.roles()).await {
        Ok(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Ok(Err(why)) => unreadable(&why),
        Err(_) => envelope::internal(),
    }
}

/// `GET /api/v1/roles/{id}/models`.
pub(crate) async fn models(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(desk) = state.model_desk() else {
        return unavailable();
    };
    match desk.role_models(&id).await {
        Ok(Some(picker)) => redacted::json(StatusCode::OK, &picker),
        Ok(None) => envelope::error(
            StatusCode::NOT_FOUND,
            "role-not-found",
            "There is no role template with that id in this app.",
            Some("Pick a role from the list."),
        ),
        Err(why) => unreadable(&why),
    }
}

/// `GET /api/v1/seats/{id}/removal`.
pub(crate) async fn removal(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(desk) = state.org_desk() else {
        return unavailable();
    };
    match tokio::task::spawn_blocking(move || desk.removal(&id)).await {
        Ok(Ok(Some(dto))) => redacted::json(StatusCode::OK, &dto),
        Ok(Ok(None)) => envelope::error(
            StatusCode::NOT_FOUND,
            "seat-not-found",
            "There is no seat with that id in this project.",
            Some("Pick a seat from the org chart."),
        ),
        Ok(Err(why)) => unreadable(&why),
        Err(_) => envelope::internal(),
    }
}

/// `refusal` of an org change, with fixes that are not about a text field.
fn refused(refusal: EditRefusal) -> Response {
    let (status, code, fix) = match refusal.kind {
        EditRefusalKind::Changed => (
            StatusCode::CONFLICT,
            "config-changed",
            "Reload the change made outside the app, then try again.",
        ),
        EditRefusalKind::Invalid => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "config-invalid",
            "Fix what it names, then try again.",
        ),
        _ => return refusal_response(refusal, false),
    };
    envelope::error(status, code, &redacted::text(&refusal.words), Some(fix))
}

/// `POST /api/v1/org/change`: the guard has checked the session, its CSRF
/// value and the Origin (UI class).
pub(crate) async fn change(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let Ok(OrgChangeBody {
        change,
        confirm_token,
    }) = serde_json::from_slice::<OrgChangeBody>(&body)
    else {
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request(
            "The body must be JSON {\"change\": {\"kind\": …}}; the second call of a change you confirm adds \"confirmToken\".",
        );
    };
    let token = Token::new(&state, confirm_token);
    let Some(desk) = state.org_desk() else {
        return unavailable();
    };
    let (planner, planned) = (desk.clone(), change.clone());
    let plan = match tokio::task::spawn_blocking(move || planner.plan(&planned)).await {
        Ok(Ok(plan)) => plan,
        Ok(Err(refusal)) => return token.refused(refused(refusal)),
        Err(_) => return envelope::internal(),
    };
    let Ok(ask) = serde_json::to_string(&change) else {
        return envelope::internal();
    };
    let shown = Shown {
        item: "org-change",
        ask,
        diff: plan.diff,
        words: plan.words,
        effects: plan.effects,
        confirm: plan.confirm,
        widenings: plan.widenings,
    };
    let consent = match token.step(authed.as_ref(), &shown) {
        Ok(consent) => consent,
        Err(answer) => return *answer,
    };
    match tokio::task::spawn_blocking(move || desk.apply(owner(), change, consent)).await {
        Ok(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Ok(Err(refusal)) => refused(refusal),
        Err(_) => envelope::internal(),
    }
}
