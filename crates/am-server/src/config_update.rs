//! A person updates the project's config files from an earlier version of
//! the app (story 5.33; AD-7, AD-15, AD-16; DR-052).
//!
//! - `GET /api/v1/config/updates` (CLI class, a read): every older file, with
//!   its diff and notes, or why it waits.
//! - `POST /api/v1/config/update` (UI class; the CLI token is refused by the
//!   guard). Both calls carry `shown`, the hash of every file the page's
//!   listing was worked out from; a difference is 409 `config-changed`,
//!   naming the files, nothing written. Call 1 answers 202, writes nothing
//!   and sends a single-use confirm token on the asking session's live
//!   socket. Call 2 carries the token, taken only for the same files and the
//!   same updated bytes, and then [`ConfigUpdater::accept`] writes all of
//!   them as the person, or puts back what it wrote (409
//!   `update-not-finished`, its `details` naming each file).
//!
//! Accepting an update approves nothing new: whatever the updated files
//! newly allow still waits for the Reload's own confirmation. No engine,
//! Assistant, Proposal, import or CLI path reaches the accept.

use am_api::{
    ConfigUpdateBody, ConfigUpdateChangedDto, ConfigUpdateDto, ConfigUpdateShownDto,
    ConfigUpdateUnfinishedDto, ConfigUpdatedDto,
};
use am_domain::Actor;
use axum::Extension;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::guard::Authed;
use crate::redacted;
use crate::state::AppState;

/// The confirm token's item and its decision's prefix.
const ITEM: &str = "config-update";

/// Why am-app's updater refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateRefusal {
    /// These files are not as they were shown. Nothing was written.
    Changed(Vec<String>),
    /// Files a person must fix first, or none to update. Nothing written.
    NotReady,
    /// The updated project would have a new error in these files. Nothing
    /// was written.
    Invalid(Vec<String>),
    /// The update stopped part-way; what was put back and what was not.
    Unfinished(ConfigUpdateUnfinishedDto),
    /// Anything else, before any write, in words.
    Failed(String),
}

/// Story 5.33: am-app's config updater. Its accept's only caller is this
/// module's UI-class handler, which hands in the person.
pub trait ConfigUpdater: Send + Sync {
    /// How the project's older config files stand on disk now.
    fn read(&self) -> Result<ConfigUpdateDto, String>;
    /// Whether the files are still as `shown` and can all be updated; the
    /// binding of exactly those files and their updated bytes.
    fn check(&self, shown: &[ConfigUpdateShownDto]) -> Result<String, UpdateRefusal>;
    /// Updates them by `by`, after the check again: refused unless it gives
    /// `binding`.
    fn accept(
        &self,
        by: Actor,
        shown: &[ConfigUpdateShownDto],
        binding: &str,
    ) -> Result<ConfigUpdatedDto, UpdateRefusal>;
}

fn unavailable() -> Response {
    envelope::error(
        StatusCode::CONFLICT,
        "update-unavailable",
        "This server was started without the project's config updater, so it updates no file. Nothing was written.",
        None,
    )
}

/// `value` as the refusal's structured details, redacted.
fn detailed(
    status: StatusCode,
    code: &str,
    message: &str,
    value: &impl serde::Serialize,
) -> Response {
    match serde_json::to_value(value) {
        Ok(v) => envelope::error_with_details(status, code, message, None, redacted::value(&v)),
        Err(_) => envelope::internal(),
    }
}

fn refusal_response(r: UpdateRefusal) -> Response {
    match r {
        UpdateRefusal::Changed(files) => detailed(
            StatusCode::CONFLICT,
            "config-changed",
            "The files changed after they were shown. Nothing was written.",
            &ConfigUpdateChangedDto { files },
        ),
        UpdateRefusal::NotReady => envelope::error(
            StatusCode::CONFLICT,
            "update-not-ready",
            "The files cannot be updated as they are now. Nothing was written.",
            None,
        ),
        UpdateRefusal::Invalid(files) => detailed(
            StatusCode::UNPROCESSABLE_ENTITY,
            "config-invalid",
            "The updated files would have an error they do not have now. Nothing was written.",
            &ConfigUpdateChangedDto { files },
        ),
        UpdateRefusal::Unfinished(why) => detailed(
            StatusCode::CONFLICT,
            "update-not-finished",
            if why.left.is_empty() {
                "The update did not go through. Every file is as it was."
            } else {
                "The update did not go through, and some files were not put back."
            },
            &why,
        ),
        UpdateRefusal::Failed(words) => envelope::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "update-failed",
            &redacted::text(&words),
            None,
        ),
    }
}

fn token_invalid() -> Response {
    envelope::error(
        StatusCode::FORBIDDEN,
        "confirm-token-invalid",
        "This confirmation is not valid for this update: it was used already, it is older than two minutes, it was sent for another session or window, the files changed since it was shown, or its window's connection closed. It is used up now. Nothing was written.",
        None,
    )
}

/// `GET /api/v1/config/updates` (CLI class).
pub(crate) async fn read(State(state): State<AppState>) -> Response {
    let Some(updater) = state.config_updater() else {
        return unavailable();
    };
    match tokio::task::spawn_blocking(move || updater.read()).await {
        Ok(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Ok(Err(words)) => envelope::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "update-unreadable",
            &redacted::text(&words),
            None,
        ),
        Err(_) => envelope::internal(),
    }
}

/// `POST /api/v1/config/update`: the guard has checked the session, its
/// CSRF value and the Origin (UI class).
pub(crate) async fn update(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let body: ConfigUpdateBody = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(_) => {
            crate::guard::burn_in(&state, &body);
            return envelope::bad_request(
                "The body must be JSON {\"shown\": [...]} on the first call, with \"confirmToken\" on the second.",
            );
        }
    };
    let ConfigUpdateBody {
        shown,
        confirm_token: token,
    } = body;
    let burn = || {
        if let Some(t) = &token {
            state.confirm().burn(t);
        }
    };
    let sid = match authed.as_deref() {
        Some(Authed::Session { sid, .. }) => sid.clone(),
        _ => {
            burn();
            return envelope::session_required();
        }
    };
    let Some(updater) = state.config_updater() else {
        burn();
        return unavailable();
    };
    let checker = updater.clone();
    let (shown, checked) = match tokio::task::spawn_blocking(move || {
        let checked = checker.check(&shown);
        (shown, checked)
    })
    .await
    {
        Ok(done) => done,
        Err(_) => {
            burn();
            return envelope::internal();
        }
    };
    let binding = match checked {
        Ok(binding) => binding,
        // The yes was for the files as shown: it is spent.
        Err(refusal) => {
            burn();
            return refusal_response(refusal);
        }
    };
    let decision = format!("{ITEM}#{binding}");
    let req = crate::confirm::Request {
        sid: &sid,
        item_id: ITEM,
        decision: &decision,
        amount: 0,
    };
    let Some(token) = &token else {
        return match state.confirm().issue(&req, state.now()) {
            Some(mut issued) => {
                issued.words =
                    "Updates the files shown, all together. It approves nothing new.".into();
                redacted::json(StatusCode::ACCEPTED, &issued)
            }
            None => envelope::websocket_required_for("Updating the project's files"),
        };
    };
    if !state.confirm().take(token, &req, state.now()) {
        return token_invalid();
    }
    // The person at the app's window (AD-7, AD-15).
    let owner = Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    };
    match tokio::task::spawn_blocking(move || updater.accept(owner, &shown, &binding)).await {
        Ok(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Ok(Err(refusal)) => refusal_response(refusal),
        Err(_) => envelope::internal(),
    }
}
