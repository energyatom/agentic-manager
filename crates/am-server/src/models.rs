//! Story 5.4 (R4; AD-9, AD-15, AD-31): the seat sheet's Account › Model
//! picker and "Test this model", through am-app's [`ModelDesk`].
//!
//! - `GET /api/v1/seats/{id}/models`: the seat's model, its fallbacks and
//!   every model of every Account on this Mac.
//! - `POST /api/v1/seats/{id}/model`: a pick for the model slot or the first
//!   fallback. One that widens nothing is written at once. One that widens
//!   (AD-15: the config writer decides, `plan_set` tells) is answered 202
//!   with its sentences as untrusted text and nothing written, and a
//!   single-use token goes to the asking session's live socket only. Call 2
//!   carries the token, taken only for the same seat, slot, choice, file
//!   hash and widening list; anything else is 403 `confirm-token-invalid`,
//!   nothing written, the token used up.
//! - `POST /api/v1/seats/{id}/test-model`: epic 2's probe of one model, at
//!   the cost the person was shown.
//!
//! All three are UI class: the read asks this Mac's local servers, and only
//! the person sets or tests. The consent to a widening comes only from
//! taking its token (`confirm.rs`; `cargo xtask check-deps`).

use std::sync::Arc;

use am_api::{
    ApplyPreviewDto, ModelPickerDto, ModelRefDto, ModelSetDto, ModelTestedDto, SetModelBody,
    TestModelBody, UntrustedTextDto,
};
use am_domain::widening::{Widening, WideningConsent};
use am_domain::{Actor, BoxFuture};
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

/// The most characters a model id may have (one may be typed).
const MODEL_CHARS: usize = 200;

/// Which of a seat's models a pick sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelSlot {
    Model,
    /// The first fallback; the others stay.
    Fallback,
}

impl ModelSlot {
    fn parse(slot: &str) -> Option<ModelSlot> {
        match slot {
            "model" => Some(ModelSlot::Model),
            "fallback" => Some(ModelSlot::Fallback),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            ModelSlot::Model => "model",
            ModelSlot::Fallback => "fallback",
        }
    }
}

/// One pick. No choice removes the first fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetModelAsk {
    pub seat: String,
    pub slot: ModelSlot,
    pub choice: Option<ModelRefDto>,
    /// The sha256 of the seat file as it was read.
    pub before_sha256: String,
}

/// What a pick would write and widen, for the person to read first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetModelPlan {
    pub diff: String,
    pub words: String,
    pub widenings: Vec<Widening>,
}

/// One test, at the cost in words the person was shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestModelAsk {
    pub seat: String,
    pub account: String,
    pub model: String,
    pub cost: String,
}

/// Why a test found nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestRefusalKind {
    /// Refused before a call, or no answer to judge. Nothing is stored.
    Refused,
    /// It costs something else than the person was shown. Nothing was sent.
    CostChanged,
    /// Another test is running. Nothing was sent.
    Running,
}

/// A refusal of a test: its kind and its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestRefusal {
    pub kind: TestRefusalKind,
    pub words: String,
}

/// Story 5.4: am-app's model desk. The only callers of `set` and `test` are
/// this module's UI-class handlers, which hand in the person.
pub trait ModelDesk: Send + Sync {
    /// The picker of `seat`, `Ok(None)` when there is no such seat, or why
    /// the config cannot be read. Reads no key.
    fn models(&self, seat: &str) -> BoxFuture<Result<Option<ModelPickerDto>, String>>;
    /// Story 5.10: the same for a new seat of the role template `role`.
    fn role_models(&self, role: &str) -> BoxFuture<Result<Option<ModelPickerDto>, String>>;
    /// Every check of `ask`, and what it would widen. Writes nothing.
    fn plan_set(&self, ask: &SetModelAsk) -> Result<SetModelPlan, EditRefusal>;
    /// The pick by `by`, refused when it widens anything `consent` does not
    /// cover exactly.
    fn set(
        &self,
        by: Actor,
        ask: SetModelAsk,
        consent: Option<WideningConsent>,
    ) -> Result<ModelSetDto, EditRefusal>;
    /// The probe of one model, one at a time.
    fn test(&self, by: Actor, ask: TestModelAsk) -> BoxFuture<Result<ModelTestedDto, TestRefusal>>;
}

fn token_invalid() -> Response {
    envelope::error(
        StatusCode::FORBIDDEN,
        "confirm-token-invalid",
        "This confirmation is not valid for this choice: it was used already, it is older than two minutes, it was sent for another choice, session or window, the seat changed since it was shown, or its window's connection closed. It is used up now. Nothing was written.",
        Some("Choose the model again to see what it changes now."),
    )
}

/// The plan as the API shows it: the diff and each widening untrusted.
fn preview_dto(plan: &SetModelPlan) -> ApplyPreviewDto {
    let untrusted = |text: &str, label: String| UntrustedTextDto {
        text: text.to_string(),
        label,
        untrusted: true,
    };
    ApplyPreviewDto {
        diff: untrusted(&plan.diff, "seat:model:diff".into()),
        words: plan.words.clone(),
        widenings: plan
            .widenings
            .iter()
            .enumerate()
            .map(|(i, w)| untrusted(&w.sentence, format!("seat:model:widening-{i}")))
            .collect(),
    }
}

/// The token's decision: the slot, the choice (each part with its length, so
/// no two choices read alike) and the file's hash. The registry binds the
/// list shown.
fn bound(ask: &SetModelAsk) -> String {
    let choice = ask.choice.as_ref().map_or_else(String::new, |c| {
        format!(
            "{}:{}{}:{}",
            c.account.len(),
            c.account,
            c.model.len(),
            c.model
        )
    });
    format!(
        "{}#{choice}#{}:{}",
        ask.slot.as_str(),
        ask.before_sha256.len(),
        ask.before_sha256
    )
}

/// What is wrong with an Account and a model a body names, if anything.
fn named(account: &str, model: &str) -> Result<(), &'static str> {
    if account.is_empty() || account.chars().any(char::is_control) {
        return Err("`account` is the id of an Account.");
    }
    if model.is_empty()
        || model.chars().count() > MODEL_CHARS
        || model.chars().any(char::is_control)
    {
        return Err("A model's name has 1 to 200 characters and no control character.");
    }
    Ok(())
}

/// `body` as a pick for `seat`, or what is wrong with it.
fn asked(seat: String, body: SetModelBody) -> Result<SetModelAsk, &'static str> {
    let slot = ModelSlot::parse(&body.slot).ok_or("`slot` is \"model\" or \"fallback\".")?;
    match &body.choice {
        None if slot == ModelSlot::Model => {
            return Err("The model slot takes a choice; only a fallback can be removed.");
        }
        Some(c) => named(&c.account, &c.model)?,
        None => {}
    }
    Ok(SetModelAsk {
        seat,
        slot,
        choice: body.choice,
        before_sha256: body.before_sha256,
    })
}

/// `GET /api/v1/seats/{id}/models`.
pub(crate) async fn models(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(desk) = state.model_desk() else {
        return unavailable();
    };
    match desk.models(&id).await {
        Ok(Some(picker)) => redacted::json(StatusCode::OK, &picker),
        Ok(None) => envelope::error(
            StatusCode::NOT_FOUND,
            "seat-not-found",
            "There is no seat with that id in this project.",
            Some("Pick a seat from the org chart."),
        ),
        Err(why) => unreadable(&why),
    }
}

/// `refusal` of a pick: the sheet's edits' answer, with fixes that are not
/// about a text field.
fn pick_refused(refusal: EditRefusal) -> Response {
    let (status, code, fix) = match refusal.kind {
        EditRefusalKind::Changed => (
            StatusCode::CONFLICT,
            "config-changed",
            "Reload the change made outside the app, then choose again.",
        ),
        EditRefusalKind::Invalid => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "config-invalid",
            "Choose another model, or fix the file it names.",
        ),
        _ => return refusal_response(refusal, false),
    };
    envelope::error(status, code, &redacted::text(&refusal.words), Some(fix))
}

/// The desk's write off the async runtime.
async fn write(
    desk: Arc<dyn ModelDesk>,
    ask: SetModelAsk,
    consent: Option<WideningConsent>,
) -> Response {
    match tokio::task::spawn_blocking(move || desk.set(owner(), ask, consent)).await {
        Ok(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Ok(Err(refusal)) => pick_refused(refusal),
        Err(_) => envelope::internal(),
    }
}

/// `POST /api/v1/seats/{id}/model`: the guard has checked the session, its
/// CSRF value and the Origin (UI class).
pub(crate) async fn set(
    State(state): State<AppState>,
    Path(id): Path<String>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    // `choice: null` removes a fallback, so a body that leaves it out is not
    // read as one.
    let parsed = serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .filter(|v| v.get("choice").is_some())
        .and_then(|v| serde_json::from_value::<SetModelBody>(v).ok());
    let Some(mut parsed) = parsed else {
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request(
            "The body must be JSON {\"slot\", \"choice\": {\"account\", \"model\"} or null, \"beforeSha256\"}; the second call of a pick that widens adds \"confirmToken\".",
        );
    };
    let token = parsed.confirm_token.take();
    let burn = || {
        if let Some(t) = &token {
            state.confirm().burn(t);
        }
    };
    let ask = match asked(id, parsed) {
        Ok(ask) => ask,
        Err(words) => {
            burn();
            return envelope::bad_request(words);
        }
    };
    let sid = match authed.as_deref() {
        Some(Authed::Session { sid, .. }) => sid.clone(),
        _ => {
            burn();
            return envelope::session_required();
        }
    };
    let Some(desk) = state.model_desk() else {
        burn();
        return unavailable();
    };
    let (planner, planned) = (desk.clone(), ask.clone());
    let plan = match tokio::task::spawn_blocking(move || planner.plan_set(&planned)).await {
        Ok(Ok(plan)) => plan,
        Ok(Err(refusal)) => {
            burn();
            // A token confirms only the plan it was shown for; with the pick
            // now refused (made already, the file changed) it confirms
            // nothing.
            if token.is_some() {
                return token_invalid();
            }
            return pick_refused(refusal);
        }
        Err(_) => {
            burn();
            return envelope::internal();
        }
    };
    let item = format!("seat-model:{}", ask.seat);
    let decision = bound(&ask);
    let req = crate::confirm::Request {
        sid: &sid,
        item_id: &item,
        decision: &decision,
        amount: 0,
    };
    match &token {
        // Nothing widens: one call writes it. A file that changes meanwhile
        // so that it would widen is refused by the writer.
        None if plan.widenings.is_empty() => write(desk, ask, None).await,
        None => {
            let issued = state
                .confirm()
                .issue_widening(&req, &plan.widenings, state.now());
            match issued {
                Some(mut issued) => {
                    issued.words = plan.words.clone();
                    issued.preview = Some(preview_dto(&plan));
                    redacted::json(StatusCode::ACCEPTED, &issued)
                }
                None => envelope::websocket_required_for("A model on another Account"),
            }
        }
        Some(t) => {
            let taken = state
                .confirm()
                .take_widening(t, &req, &plan.widenings, state.now());
            let Some(consent) = taken else {
                return token_invalid();
            };
            write(desk, ask, Some(consent)).await
        }
    }
}

/// `POST /api/v1/seats/{id}/test-model` (UI class).
pub(crate) async fn test(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let Ok(body) = serde_json::from_slice::<TestModelBody>(&body) else {
        return envelope::bad_request(
            "The body must be JSON {\"account\", \"model\", \"cost\"}, the cost in the words shown.",
        );
    };
    if let Err(words) = named(&body.account, &body.model) {
        return envelope::bad_request(words);
    }
    let Some(desk) = state.model_desk() else {
        return unavailable();
    };
    let ask = TestModelAsk {
        seat: id,
        account: body.account,
        model: body.model,
        cost: body.cost,
    };
    // In a task of its own: a window closed meanwhile does not cut a call
    // off between its reservation and its settling.
    match tokio::spawn(desk.test(owner(), ask)).await {
        Ok(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Ok(Err(refusal)) => {
            let (code, fix) = match refusal.kind {
                TestRefusalKind::Refused => ("test-refused", None),
                TestRefusalKind::CostChanged => (
                    "cost-changed",
                    Some("Read the cost shown now, then test again."),
                ),
                TestRefusalKind::Running => {
                    ("test-running", Some("Wait for it to end, then test again."))
                }
            };
            envelope::error(
                StatusCode::CONFLICT,
                code,
                &redacted::text(&refusal.words),
                fix,
            )
        }
        Err(_) => envelope::internal(),
    }
}
