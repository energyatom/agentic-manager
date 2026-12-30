//! Story 5.9 (R9, R10, R19; AD-15, AD-46): the seat sheet's tools, hosts and
//! budget, and what the seat can touch, through am-app's [`AccessDesk`].
//!
//! - `GET /api/v1/seats/{id}/access`: what the seat has and can be given,
//!   and the core's computation of what it can touch.
//! - `POST /api/v1/seats/{id}/access`: a list of changes, applied together or
//!   not at all. A list that widens nothing is written at once. One that
//!   widens (AD-15: the config writer decides, `plan` tells) is answered 202
//!   with one effect sentence a change as untrusted text and nothing written,
//!   and one single-use token goes to the asking session's live socket only.
//!   Call 2 carries the token, taken only for the same seat, changes, order,
//!   file hash and widening list; anything else is 403
//!   `confirm-token-invalid`, nothing written, the token used up.
//!
//! - Story 5.17: `POST /api/v1/seats/{id}/reference/{name}` keeps a copy of
//!   the body as a reference file, and `POST /api/v1/seats/{id}/links` saves
//!   pasted links in a drop folder of the seat's. Neither changes the config.
//!
//! All are UI class. The consent to a widening comes only from taking its
//! token (`confirm.rs`; `cargo xtask check-deps`).

use std::sync::Arc;

use am_api::{
    ApplyPreviewDto, EditedDto, KeptFileDto, PasteLinksBody, PastedLinksDto, SeatAccessDto,
    SeatChangeDto, SetAccessBody, UntrustedTextDto,
};
use am_domain::Actor;
use am_domain::widening::{Widening, WideningConsent};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{FromRequest, Path, Request, State};
use axum::http::{StatusCode, header};
use axum::response::Response;

use crate::config_edit::{
    EditRefusal, EditRefusalKind, owner, refusal_response, unavailable, unreadable,
};
use crate::envelope;
use crate::guard::Authed;
use crate::redacted;
use crate::state::AppState;

/// The most changes one confirmation covers.
const MOST_CHANGES: usize = 64;

/// A list of changes of one seat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAccessAsk {
    pub seat: String,
    pub changes: Vec<SeatChangeDto>,
    /// The sha256 of the seat file as it was read.
    pub before_sha256: String,
}

/// What the changes would write and widen, for the person to read first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAccessPlan {
    pub diff: String,
    pub words: String,
    /// One sentence a change that widens, then every widening no change
    /// accounts for, in the classifier's words. Never empty when
    /// `widenings` is not.
    pub effects: Vec<String>,
    /// Every widening of the write: what the consent covers.
    pub widenings: Vec<Widening>,
}

/// Story 5.9: am-app's access desk. The only caller of `set` is this
/// module's UI-class handler, which hands in the person.
pub trait AccessDesk: Send + Sync {
    /// What `seat` has and can touch, `Ok(None)` when there is no such seat,
    /// or why the config cannot be read.
    fn access(&self, seat: &str) -> Result<Option<SeatAccessDto>, String>;
    /// Every check of `ask`, and what it would widen. Writes nothing.
    fn plan(&self, ask: &SetAccessAsk) -> Result<SetAccessPlan, EditRefusal>;
    /// The changes by `by`, as one edit, refused when it widens anything
    /// `consent` does not cover exactly.
    fn set(
        &self,
        by: Actor,
        ask: SetAccessAsk,
        consent: Option<WideningConsent>,
    ) -> Result<EditedDto, EditRefusal>;
    /// Story 5.17: the app's own copy of a reference file, by `by`. No
    /// config is written: the seat's list has it once a `reference` change
    /// does.
    fn keep_file(
        &self,
        by: Actor,
        seat: &str,
        name: &str,
        bytes: &[u8],
    ) -> Result<KeptFileDto, EditRefusal>;
    /// The links of `text`, one a line, as one file in the drop folder of
    /// `source`, a Source the seat owns.
    fn paste_links(
        &self,
        by: Actor,
        seat: &str,
        source: &str,
        text: &str,
    ) -> Result<PastedLinksDto, EditRefusal>;
}

/// The largest reference file, in bytes: what a step may read of one file
/// (AD-30).
pub(crate) const LARGEST_FILE: usize = 32 * 1024 * 1024;

fn token_invalid() -> Response {
    envelope::error(
        StatusCode::FORBIDDEN,
        "confirm-token-invalid",
        "This confirmation is not valid for these changes: it was used already, it is older than two minutes, it was sent for other changes, another session or window, the seat changed since it was shown, or its window's connection closed. It is used up now. Nothing was written.",
        Some("Review the changes again to see what they do now."),
    )
}

/// The plan as the API shows it: the diff and each effect untrusted.
fn preview_dto(plan: &SetAccessPlan) -> ApplyPreviewDto {
    let untrusted = |text: &str, label: String| UntrustedTextDto {
        text: text.to_string(),
        label,
        untrusted: true,
    };
    ApplyPreviewDto {
        diff: untrusted(&plan.diff, "seat:access:diff".into()),
        words: plan.words.clone(),
        widenings: plan
            .effects
            .iter()
            .enumerate()
            .map(|(i, e)| untrusted(e, format!("seat:access:effect-{i}")))
            .collect(),
    }
}

/// The token's decision: every change in order, the file's hash and the
/// effects shown, each part with its length, so no two asks read alike. The
/// registry binds the widening list.
fn bound(ask: &SetAccessAsk, plan: &SetAccessPlan) -> Option<String> {
    let changes = serde_json::to_string(&ask.changes).ok()?;
    let effects = serde_json::to_string(&plan.effects).ok()?;
    Some(
        [&changes, &ask.before_sha256, &effects]
            .map(|part| format!("{}:{part}", part.len()))
            .join("#"),
    )
}

/// `GET /api/v1/seats/{id}/access`.
pub(crate) async fn access(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(desk) = state.access_desk() else {
        return unavailable();
    };
    match tokio::task::spawn_blocking(move || desk.access(&id)).await {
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

/// `refusal` of a list of changes: the sheet's edits' answer, with fixes
/// that are not about a text field.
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
            "Take that change out, or fix what it names.",
        ),
        _ => return refusal_response(refusal, false),
    };
    envelope::error(status, code, &redacted::text(&refusal.words), Some(fix))
}

/// The desk's write off the async runtime.
async fn write(
    desk: Arc<dyn AccessDesk>,
    ask: SetAccessAsk,
    consent: Option<WideningConsent>,
) -> Response {
    match tokio::task::spawn_blocking(move || desk.set(owner(), ask, consent)).await {
        Ok(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Ok(Err(refusal)) => refused(refusal),
        Err(_) => envelope::internal(),
    }
}

fn too_large() -> Response {
    envelope::error(
        StatusCode::PAYLOAD_TOO_LARGE,
        "file-too-large",
        "A reference file is at most 32 MB. Nothing was written.",
        Some("Split the file, or link the folder it is in under Folder access."),
    )
}

/// `POST /api/v1/seats/{id}/reference/{name}`: the body is the file. The
/// guard has checked the session, its CSRF value and the Origin (UI class).
pub(crate) async fn keep_file(
    State(state): State<AppState>,
    Path((id, name)): Path<(String, String)>,
    request: Request,
) -> Response {
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    if declared.is_some_and(|n| n > LARGEST_FILE as u64) {
        return too_large();
    }
    let body = match Bytes::from_request(request, &state).await {
        Ok(body) => body,
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => return too_large(),
        Err(_) => return envelope::bad_request("The file did not arrive whole."),
    };
    let Some(desk) = state.access_desk() else {
        return unavailable();
    };
    match tokio::task::spawn_blocking(move || desk.keep_file(owner(), &id, &name, &body)).await {
        Ok(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Ok(Err(refusal)) => refused(refusal),
        Err(_) => envelope::internal(),
    }
}

/// `POST /api/v1/seats/{id}/links`: guarded as [`keep_file`] is.
pub(crate) async fn paste_links(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let Ok(PasteLinksBody { source, text }) = serde_json::from_slice(&body) else {
        return envelope::bad_request("The body must be JSON {\"source\", \"text\"}.");
    };
    let Some(desk) = state.access_desk() else {
        return unavailable();
    };
    let done =
        tokio::task::spawn_blocking(move || desk.paste_links(owner(), &id, &source, &text)).await;
    match done {
        Ok(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Ok(Err(refusal)) => refused(refusal),
        Err(_) => envelope::internal(),
    }
}

/// `POST /api/v1/seats/{id}/access`: the guard has checked the session, its
/// CSRF value and the Origin (UI class).
pub(crate) async fn set(
    State(state): State<AppState>,
    Path(id): Path<String>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let Ok(mut parsed) = serde_json::from_slice::<SetAccessBody>(&body) else {
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request(
            "The body must be JSON {\"changes\": [{\"kind\": …}], \"beforeSha256\"}; the second call of changes that widen adds \"confirmToken\".",
        );
    };
    let token = parsed.confirm_token.take();
    let burn = || {
        if let Some(t) = &token {
            state.confirm().burn(t);
        }
    };
    if parsed.changes.is_empty() || parsed.changes.len() > MOST_CHANGES {
        burn();
        return envelope::bad_request("`changes` lists 1 to 64 changes.");
    }
    let ask = SetAccessAsk {
        seat: id,
        changes: parsed.changes,
        before_sha256: parsed.before_sha256,
    };
    let sid = match authed.as_deref() {
        Some(Authed::Session { sid, .. }) => sid.clone(),
        _ => {
            burn();
            return envelope::session_required();
        }
    };
    let Some(desk) = state.access_desk() else {
        burn();
        return unavailable();
    };
    let (planner, planned) = (desk.clone(), ask.clone());
    let plan = match tokio::task::spawn_blocking(move || planner.plan(&planned)).await {
        Ok(Ok(plan)) => plan,
        Ok(Err(refusal)) => {
            burn();
            // A token confirms only the plan it was shown for.
            if token.is_some() {
                return token_invalid();
            }
            return refused(refusal);
        }
        Err(_) => {
            burn();
            return envelope::internal();
        }
    };
    let item = format!("seat-access:{}", ask.seat);
    let Some(decision) = bound(&ask, &plan) else {
        burn();
        return envelope::internal();
    };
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
        None => match state
            .confirm()
            .issue_widening(&req, &plan.widenings, state.now())
        {
            Some(mut issued) => {
                issued.words = plan.words.clone();
                issued.preview = Some(preview_dto(&plan));
                redacted::json(StatusCode::ACCEPTED, &issued)
            }
            None => envelope::websocket_required_for("A change that gives a seat more"),
        },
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
