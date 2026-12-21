//! A person takes outside config changes in, and reads the hold (epic 4
//! story 18, '4.18a'; AD-15, AD-16; DR-037, DR-038, DR-106).
//!
//! - `POST /api/v1/config/reload` (UI class: a session, its CSRF value and
//!   the served Origin; the CLI token is refused by the guard, 403
//!   `ui-class-only`). Call 1 asks am-app's [`ConfigReloader`] to check the
//!   tracked files on disk (a config with errors, 422 `config-invalid`; a
//!   `project_id` that is not the open project's, 409 `identity-change`;
//!   nothing to take in, 409 `nothing-to-reload`). When nothing widens it
//!   takes them in at once (200 `ConfigReloadedDto`). Otherwise it answers
//!   202 with the diff and each widening (untrusted text), writes nothing,
//!   and sends a single-use confirm token on the asking session's live
//!   socket only (none: 409 `websocket-required`). Call 2 carries the
//!   token: the files are checked again and the token is taken only for
//!   the same files (their hash) and the same widening list
//!   (`reload#<files hash>#<fingerprint>`); anything else is 403
//!   `confirm-token-invalid`, nothing written, the token used up. Then the
//!   reloader writes, in one store transaction, the `outside_edit` History
//!   entries, one `config.widened` note per widening and the approved
//!   grant set's new version, as the person.
//! - `GET /api/v1/config/hold` (CLI class, a read): whether the project is
//!   held, and why.
//!
//! No engine, Assistant, Proposal, import or CLI path reaches the
//! reloader's write: only this UI-class handler holds it, and it hands in
//! the person (AD-15).

use am_api::{ApplyPreviewDto, ConfigHoldDto, ConfigReloadedDto, ReloadBody, UntrustedTextDto};
use am_domain::Actor;
use am_domain::widening::{Widening, fingerprint};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::guard::Authed;
use crate::redacted;
use crate::state::AppState;

/// The confirm token's item: the project's config as a whole.
const ITEM: &str = "config";
/// The confirm token's decision prefix.
const RELOAD: &str = "reload";

/// What a Reload would take in, for the person to read before confirming:
/// the diff of each changed file (untrusted: config may carry model text),
/// the words, what it widens beyond the approved grant set, and the hash
/// of the files it was checked on. Its Debug never prints the diff.
#[derive(Clone, PartialEq, Eq)]
pub struct ReloadPreview {
    pub diff: String,
    pub words: String,
    pub widenings: Vec<Widening>,
    pub files_hash: String,
}

impl std::fmt::Debug for ReloadPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReloadPreview")
            .field("diff_bytes", &self.diff.len())
            .field("words", &self.words)
            .field("widenings", &self.widenings.len())
            .field("files_hash", &self.files_hash)
            .finish()
    }
}

/// Why am-app's reloader refused, as the route answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReloadRefusalKind {
    /// The files on disk are what a person approved and no outside change
    /// waits: nothing to take in.
    NothingPending,
    /// `company.yaml`'s `project_id` is not the open project's.
    IdentityChange,
    /// The config on disk has errors.
    Invalid,
    /// The files changed while the Reload was being written.
    Changed,
    /// Anything else, after which nothing is known to be written.
    Failed,
    /// Story 4.18c: the change sets a Source to `cleanup: delete` and its
    /// id was not typed.
    UntypedSource,
}

/// A refusal of am-app's reloader: its kind and its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloadRefusal {
    pub kind: ReloadRefusalKind,
    pub words: String,
}

/// Story 4.18a: am-app's config reloader (AD-15, AD-16). Its write's only
/// caller is this module's UI-class handler, which hands in the person.
pub trait ConfigReloader: Send + Sync {
    /// Every check of a Reload of the tracked files on disk now; what it
    /// would take in and widen. Writes nothing.
    fn check(&self) -> Result<ReloadPreview, ReloadRefusal>;
    /// The Reload by `by`, after the checks again: refused unless the files
    /// still hash to `files_hash` and widen exactly `shown` (what the
    /// person was shown and confirmed), and (story 4.18c) unless
    /// `typed_source_ids` holds each Source the change sets to
    /// `cleanup: delete`.
    fn reload(
        &self,
        by: Actor,
        files_hash: &str,
        shown: &[Widening],
        typed_source_ids: &[String],
    ) -> Result<ConfigReloadedDto, ReloadRefusal>;
    /// Whether the project is held now, and why. Writes nothing.
    fn hold(&self) -> Result<ConfigHoldDto, String>;
}

/// The person who confirms: the owner at the app's window (AD-15; the
/// store refuses any other actor).
fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn refusal_response(r: ReloadRefusal) -> Response {
    let words = redacted::text(&r.words);
    match r.kind {
        ReloadRefusalKind::NothingPending => {
            envelope::error(StatusCode::CONFLICT, "nothing-to-reload", &words, None)
        }
        ReloadRefusalKind::IdentityChange => envelope::error(
            StatusCode::CONFLICT,
            "identity-change",
            &words,
            Some("Put company.yaml's project_id back as it was; the other changes wait."),
        ),
        ReloadRefusalKind::Invalid => envelope::error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "config-invalid",
            &words,
            Some("Fix each file the words name, then Reload again."),
        ),
        ReloadRefusalKind::Changed => envelope::error(
            StatusCode::CONFLICT,
            "config-changed",
            &words,
            Some("Reload again to see the files as they are now."),
        ),
        ReloadRefusalKind::UntypedSource => envelope::error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "typed-source-id-required",
            &words,
            Some("Choose Reload again and type each Source id it names."),
        ),
        ReloadRefusalKind::Failed => envelope::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "reload-failed",
            &words,
            Some("Run `agentic status` before trying again."),
        ),
    }
}

fn unavailable() -> Response {
    envelope::error(
        StatusCode::CONFLICT,
        "reload-unavailable",
        "This server was started without the project's config reloader, so it takes no outside change in. Nothing was written.",
        Some("Open the project with `agentic serve --project <folder>`."),
    )
}

fn token_invalid() -> Response {
    envelope::error(
        StatusCode::FORBIDDEN,
        "confirm-token-invalid",
        "This confirmation is not valid for this Reload: it was used already, it is older than two minutes, it was sent for another session or window, the files changed since it was shown, or its window's connection closed. It is used up now. Nothing was written.",
        Some("Choose Reload again to see the files as they are now."),
    )
}

/// The preview as the API shows it: the diff and each widening untrusted.
fn preview_dto(p: &ReloadPreview) -> ApplyPreviewDto {
    let widenings = p
        .widenings
        .iter()
        .enumerate()
        .map(|(i, w)| UntrustedTextDto {
            text: w.sentence.clone(),
            label: format!("config:reload:widening-{i}"),
            untrusted: true,
        })
        .collect();
    ApplyPreviewDto {
        diff: UntrustedTextDto {
            text: p.diff.clone(),
            label: "config:reload:diff".into(),
            untrusted: true,
        },
        words: p.words.clone(),
        widenings,
    }
}

/// The token's decision, bound to the files and the list shown.
fn bound(p: &ReloadPreview) -> String {
    format!("{RELOAD}#{}#{}", p.files_hash, fingerprint(&p.widenings))
}

/// Story 4.18c (owner, 2026-12-17): the Sources the change sets to
/// `cleanup: delete`, each confirmed only by typing its id.
fn deleting_sources(p: &ReloadPreview) -> Vec<String> {
    untyped_sources(&p.widenings, &[])
}

/// Story 4.18c: each Source that `widenings` set to `cleanup: delete` and
/// whose id `typed` does not hold, sorted; the route and the reloader both
/// refuse a Reload while any is left.
pub fn untyped_sources(widenings: &[Widening], typed: &[String]) -> Vec<String> {
    let mut ids: Vec<String> = widenings
        .iter()
        .filter(|w| w.kind == am_domain::widening::WideningKind::CleanupDelete)
        .map(|w| w.subject.clone())
        .filter(|id| !typed.contains(id))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// The words of a Reload refused for an untyped Source id.
pub fn untyped_words(missing: &[String]) -> String {
    format!(
        "This Reload sets the Source {} to delete each dropped file permanently after its load, and is confirmed only with that Source id typed. The confirmation is used up. Nothing was written.",
        missing.join(", ")
    )
}

/// What call 1 adds when the change sets `cleanup: delete`.
fn type_the_ids(ids: &[String]) -> String {
    format!(
        " Deleting dropped files cannot be undone: to confirm, type the id of each Source that will delete them ({}) and send it with the token (typedSourceIds).",
        ids.join(", ")
    )
}

fn untyped_source(missing: &[String]) -> Response {
    envelope::error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "typed-source-id-required",
        &redacted::text(&untyped_words(missing)),
        Some("Choose Reload again and type each Source id it names."),
    )
}

/// The reloader's write off the async runtime.
async fn write(
    reloader: std::sync::Arc<dyn ConfigReloader>,
    preview: ReloadPreview,
    typed: Vec<String>,
) -> Response {
    let done = tokio::task::spawn_blocking(move || {
        reloader.reload(owner(), &preview.files_hash, &preview.widenings, &typed)
    })
    .await;
    match done {
        Ok(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Ok(Err(refusal)) => refusal_response(refusal),
        Err(_) => envelope::internal(),
    }
}

/// `POST /api/v1/config/reload {confirmToken?}`: the guard has checked the
/// session, its CSRF value and the Origin (UI class).
pub(crate) async fn reload(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let body: ReloadBody = if body.is_empty() {
        ReloadBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(b) => b,
            Err(_) => {
                crate::guard::burn_in(&state, &body);
                return envelope::bad_request(
                    "The body must be JSON {} on the first call and {\"confirmToken\": \"<token>\"} on the second.",
                );
            }
        }
    };
    let token = body.confirm_token;
    let typed = body.typed_source_ids;
    let burn = |state: &AppState| {
        if let Some(t) = &token {
            state.confirm().burn(t);
        }
    };
    let sid = match authed.as_deref() {
        Some(Authed::Session { sid, .. }) => sid.clone(),
        _ => {
            burn(&state);
            return envelope::session_required();
        }
    };
    let Some(reloader) = state.config_reloader() else {
        burn(&state);
        return unavailable();
    };
    let checker = reloader.clone();
    let preview = match tokio::task::spawn_blocking(move || checker.check()).await {
        Ok(Ok(p)) => p,
        Ok(Err(refusal)) => {
            burn(&state);
            // A token confirms only the files it was shown for: with the
            // files now refused (taken in already, changed, invalid), it
            // confirms nothing.
            if token.is_some() {
                return token_invalid();
            }
            return refusal_response(refusal);
        }
        Err(_) => {
            burn(&state);
            return envelope::internal();
        }
    };
    let decision = bound(&preview);
    let req = crate::confirm::Request {
        sid: &sid,
        item_id: ITEM,
        decision: &decision,
        amount: 0,
    };
    match &token {
        // Nothing widens: one call takes it in.
        None if preview.widenings.is_empty() => write(reloader, preview, typed).await,
        None => {
            let issued = state.confirm().issue(&req, state.now());
            match issued {
                Some(mut issued) => {
                    issued.words = preview.words.clone();
                    let deleting = deleting_sources(&preview);
                    if !deleting.is_empty() {
                        issued.words.push_str(&type_the_ids(&deleting));
                        // Story 5.20: the same ids as data, so the UI asks
                        // for each one typed without reading the words.
                        issued.source_ids_to_type = Some(deleting);
                    }
                    issued.preview = Some(preview_dto(&preview));
                    redacted::json(StatusCode::ACCEPTED, &issued)
                }
                None => envelope::websocket_required_for("Taking in a change that widens access"),
            }
        }
        Some(t) => {
            if !state.confirm().take(t, &req, state.now()) {
                return token_invalid();
            }
            // Review round 1 of PR 219: only a valid token reaches the
            // typed-id check (taken, so used up either way).
            let missing = untyped_sources(&preview.widenings, &typed);
            if !missing.is_empty() {
                return untyped_source(&missing);
            }
            write(reloader, preview, typed).await
        }
    }
}

/// `GET /api/v1/config/hold` (CLI class): whether the project is held.
pub(crate) async fn hold(State(state): State<AppState>) -> Response {
    let Some(reloader) = state.config_reloader() else {
        return unavailable();
    };
    match tokio::task::spawn_blocking(move || reloader.hold()).await {
        Ok(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Ok(Err(words)) => envelope::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "hold-unreadable",
            &redacted::text(&words),
            Some("Run `agentic status` to see the store's own words."),
        ),
        Err(_) => envelope::internal(),
    }
}
