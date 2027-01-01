//! A person applies an import Proposal (epic 4 story 11, part b, '4.11b';
//! AD-15, AD-16, AD-38; owner, 2026-12-17: the confirmation is the UI's
//! confirm token alone, there is no terminal confirmation).
//!
//! - `GET /api/v1/imports` (CLI class, a read): every import Proposal.
//! - `POST /api/v1/imports/{id}/apply` (UI class: a session, its CSRF
//!   value and the served Origin; the CLI token is refused by the guard,
//!   403 `ui-class-only`). Every apply takes two calls, whether or not it
//!   widens. Call 1 asks am-app's [`ImportApplier`] to recompute the plan
//!   from the stored sha-pinned bytes and answers 202 with the diff, the
//!   words and each widening (untrusted text), writes nothing, and sends a
//!   single-use confirm token on the asking session's live socket only.
//!   Call 2 carries the token: the plan is recomputed again and the token
//!   is taken only for the same plan (`import#<fingerprint>`); anything
//!   else is 403 `confirm-token-invalid`, nothing written, the token used
//!   up. The applier then writes as the person, with the consent that
//!   taking the token gave, for exactly the widenings shown.
//!
//! No engine, Assistant, Proposal, CLI or terminal path reaches the
//! applier's write: only this UI-class handler holds it.
//!
//! Epic org-seats-ui story 11 (AD-13, AD-38), both UI class:
//! - `POST /api/v1/imports/zip/{name}`: the body is a zip. am-app's
//!   [`ImportDesk`] has the isolated parser read it, plans it and records
//!   the import Proposal; the answer is the review.
//! - `GET /api/v1/imports/{id}`: that review, planned again from what was
//!   recorded: the files an import never takes are no longer listed.
//!
//! The review carries the plan's fingerprint as `shown`. An apply that
//! sends it is refused, 409 `import-changed`, when the plan is another one
//! by now, before any token is issued.

use am_api::{
    ApplyPreviewDto, ImportAppliedDto, ImportApplyBody, ImportProposalDto, ImportReviewDto,
    UntrustedTextDto,
};
use am_domain::widening::{Widening, WideningConsent};
use am_domain::{Actor, BoxFuture};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{FromRequest, Path, Request, State};
use axum::http::{StatusCode, header};
use axum::response::Response;

use crate::envelope;
use crate::guard::Authed;
use crate::redacted;
use crate::state::AppState;

/// The confirm token's decision prefix.
const IMPORT: &str = "import";

/// The largest zip taken, in bytes: what the isolated parser reads of one
/// file (AD-13).
pub(crate) const LARGEST_ZIP: usize = 32 * 1024 * 1024;

/// What an import's apply would write, for the person to read before
/// confirming: the diff (untrusted: imported text), the words, what it
/// widens and the plan's fingerprint. Its Debug never prints the diff.
#[derive(Clone, PartialEq, Eq)]
pub struct ImportPreview {
    pub diff: String,
    pub words: String,
    pub widenings: Vec<Widening>,
    pub fingerprint: String,
}

impl std::fmt::Debug for ImportPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportPreview")
            .field("diff_bytes", &self.diff.len())
            .field("words", &self.words)
            .field("widenings", &self.widenings.len())
            .field("fingerprint", &self.fingerprint)
            .finish()
    }
}

/// Why am-app's applier refused, as the route answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportRefusalKind {
    /// No import Proposal has that id.
    NotFound,
    /// It was applied already.
    Applied,
    /// The project or the plan changed since it was shown.
    Changed,
    /// The plan has errors, or a name or file the apply refuses.
    Invalid,
    /// The record cannot be read or does not match its hashes.
    Unreadable,
    /// The parser cannot be isolated, so no zip is read (AD-13).
    Paused,
    /// Anything else; the words say what was written.
    Failed,
}

/// A refusal of am-app's applier: its kind and its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportApplyRefusal {
    pub kind: ImportRefusalKind,
    pub words: String,
}

/// Story 4.11b: am-app's import applier (AD-15, AD-16, AD-38). Its write's
/// only caller is this module's UI-class handler, which hands in the
/// person and the consent.
pub trait ImportApplier: Send + Sync {
    /// Every import Proposal. Writes nothing.
    fn list(&self) -> Result<Vec<ImportProposalDto>, String>;
    /// Every check of an apply of `id`, the plan recomputed from its
    /// stored bytes; what it would write and widen. Writes nothing.
    fn check(&self, id: &str) -> Result<ImportPreview, ImportApplyRefusal>;
    /// The apply by `by`, after the checks again: refused unless the plan
    /// recomputed now has `fingerprint` (what the person was shown).
    fn apply(
        &self,
        by: Actor,
        id: &str,
        fingerprint: &str,
        consent: &WideningConsent,
    ) -> Result<ImportAppliedDto, ImportApplyRefusal>;
}

/// Epic org-seats-ui story 11: am-app's import desk, which opens a zip for
/// review. It writes nothing but the import Proposal. What it answers is
/// redacted, with hidden characters escaped.
pub trait ImportDesk: Send + Sync {
    /// The zip `name`, read by the isolated parser alone, planned, and
    /// recorded by `by` when it can be applied.
    fn open(
        &self,
        by: Actor,
        name: String,
        zip: Vec<u8>,
    ) -> BoxFuture<Result<ImportReviewDto, ImportApplyRefusal>>;
    /// The review of the import Proposal `id`, planned again against the
    /// project as it is now. Writes nothing.
    fn review(&self, id: &str) -> Result<ImportReviewDto, ImportApplyRefusal>;
}

/// The person who confirms: the owner at the app's window (AD-15; the
/// writer and the store refuse any other actor).
fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

const IMPORT_AFRESH: &str = "Import the department again to record it afresh.";

fn refusal_response(r: ImportApplyRefusal) -> Response {
    // The words may quote the import.
    let words = am_domain::text::escape_hidden(&redacted::text(&r.words)).0;
    match r.kind {
        ImportRefusalKind::NotFound => envelope::error(
            StatusCode::NOT_FOUND,
            "import-not-found",
            &words,
            Some("Import the department again."),
        ),
        ImportRefusalKind::Applied => {
            envelope::error(StatusCode::CONFLICT, "import-applied", &words, None)
        }
        ImportRefusalKind::Changed => envelope::error(
            StatusCode::CONFLICT,
            "import-changed",
            &words,
            Some("Open the import again to see it as it is now."),
        ),
        ImportRefusalKind::Invalid => envelope::error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "import-invalid",
            &words,
            Some("Fix what the words name, then import again."),
        ),
        ImportRefusalKind::Unreadable => envelope::error(
            StatusCode::CONFLICT,
            "import-unreadable",
            &words,
            Some(IMPORT_AFRESH),
        ),
        ImportRefusalKind::Paused => envelope::error(
            StatusCode::CONFLICT,
            "import-paused",
            &words,
            Some("Restart the app, then import again. If it still says this, reinstall the app."),
        ),
        ImportRefusalKind::Failed => envelope::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "import-failed",
            &words,
            Some("Check what the words say was written before trying again."),
        ),
    }
}

fn unavailable() -> Response {
    envelope::error(
        StatusCode::CONFLICT,
        "import-unavailable",
        "This server was started without the project's import desk, so it opens and applies no import. Nothing was written.",
        Some("Open the project in the app again."),
    )
}

fn too_large() -> Response {
    envelope::error(
        StatusCode::PAYLOAD_TOO_LARGE,
        "import-too-large",
        "A department zip is at most 32 MB. Nothing was read or written.",
        Some("Export the department again without its large files."),
    )
}

fn token_invalid() -> Response {
    envelope::error(
        StatusCode::FORBIDDEN,
        "confirm-token-invalid",
        "This confirmation is not valid for this import: it was used already, it is older than two minutes, it was sent for another session or window, the project or the import changed since it was shown, or its window's connection closed. It is used up now. Nothing was written.",
        Some("Open the import again to see it as it is now."),
    )
}

fn preview_dto(id: &str, p: &ImportPreview) -> ApplyPreviewDto {
    let widenings = p
        .widenings
        .iter()
        .enumerate()
        .map(|(i, w)| UntrustedTextDto {
            // As the review shows it: redacted, then hidden characters
            // escaped.
            text: am_domain::text::escape_hidden(&redacted::text(&w.sentence)).0,
            label: format!("import:{id}:widening-{i}"),
            untrusted: true,
        })
        .collect();
    ApplyPreviewDto {
        diff: UntrustedTextDto {
            text: p.diff.clone(),
            label: format!("import:{id}:diff"),
            untrusted: true,
        },
        words: p.words.clone(),
        widenings,
    }
}

/// `GET /api/v1/imports` (CLI class).
pub(crate) async fn list(State(state): State<AppState>) -> Response {
    let Some(applier) = state.import_applier() else {
        return unavailable();
    };
    match tokio::task::spawn_blocking(move || applier.list()).await {
        Ok(Ok(all)) => redacted::json(StatusCode::OK, &all),
        Ok(Err(words)) => envelope::error(
            StatusCode::CONFLICT,
            "import-unreadable",
            &redacted::text(&words),
            Some(IMPORT_AFRESH),
        ),
        Err(_) => envelope::internal(),
    }
}

/// `POST /api/v1/imports/zip/{name}`: the body is the zip. The guard has
/// checked the session, its CSRF value and the Origin (UI class).
pub(crate) async fn open_zip(
    State(state): State<AppState>,
    Path(name): Path<String>,
    request: Request,
) -> Response {
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    if declared.is_some_and(|n| n > LARGEST_ZIP as u64) {
        return too_large();
    }
    let zip = match Bytes::from_request(request, &state).await {
        Ok(zip) => zip,
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => return too_large(),
        Err(_) => return envelope::bad_request("The zip did not arrive whole."),
    };
    let Some(desk) = state.import_desk() else {
        return unavailable();
    };
    match desk.open(owner(), name, zip.to_vec()).await {
        Ok(review) => redacted::json(StatusCode::OK, &review),
        Err(refusal) => refusal_response(refusal),
    }
}

/// `GET /api/v1/imports/{id}` (UI class).
pub(crate) async fn review(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(desk) = state.import_desk() else {
        return unavailable();
    };
    match tokio::task::spawn_blocking(move || desk.review(&id)).await {
        Ok(Ok(review)) => redacted::json(StatusCode::OK, &review),
        Ok(Err(refusal)) => refusal_response(refusal),
        Err(_) => envelope::internal(),
    }
}

/// `POST /api/v1/imports/{id}/apply {shown?, confirmToken?}`: the guard has
/// checked the session, its CSRF value and the Origin (UI class).
pub(crate) async fn apply(
    State(state): State<AppState>,
    Path(id): Path<String>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let body: ImportApplyBody = if body.is_empty() {
        ImportApplyBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(b) => b,
            Err(_) => {
                crate::guard::burn_in(&state, &body);
                return envelope::bad_request(
                    "The body must be JSON {\"shown\"?: \"<fingerprint>\"}, with \"confirmToken\": \"<token>\" on the second call.",
                );
            }
        }
    };
    let shown = body.shown;
    let token = body.confirm_token;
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
    let Some(applier) = state.import_applier() else {
        burn(&state);
        return unavailable();
    };
    let checker = applier.clone();
    let asked = id.clone();
    let preview = match tokio::task::spawn_blocking(move || checker.check(&asked)).await {
        Ok(Ok(p)) => p,
        Ok(Err(refusal)) => {
            burn(&state);
            // A token confirms only the plan it was shown for: with the
            // import now refused, it confirms nothing.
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
    if shown.is_some_and(|s| s != preview.fingerprint) {
        burn(&state);
        return refusal_response(ImportApplyRefusal {
            kind: ImportRefusalKind::Changed,
            words: "The project or the import changed since it was shown. Nothing was written."
                .into(),
        });
    }
    let decision = format!("{IMPORT}#{}", preview.fingerprint);
    let item = format!("import:{id}");
    let req = crate::confirm::Request {
        sid: &sid,
        item_id: &item,
        decision: &decision,
        amount: 0,
    };
    match &token {
        None => match state
            .confirm()
            .issue_widening(&req, &preview.widenings, state.now())
        {
            Some(mut issued) => {
                issued.words = preview.words.clone();
                issued.preview = Some(preview_dto(&id, &preview));
                redacted::json(StatusCode::ACCEPTED, &issued)
            }
            None => envelope::websocket_required_for("Applying an import"),
        },
        Some(t) => {
            let taken = state
                .confirm()
                .take_widening(t, &req, &preview.widenings, state.now());
            let Some(consent) = taken else {
                return token_invalid();
            };
            let done = tokio::task::spawn_blocking(move || {
                applier.apply(owner(), &id, &preview.fingerprint, &consent)
            })
            .await;
            match done {
                Ok(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
                Ok(Err(refusal)) => refusal_response(refusal),
                Err(_) => envelope::internal(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Story 5.11, review round 1: a refusal may quote the import.
    #[tokio::test]
    async fn a_refusals_words_have_their_hidden_characters_escaped() {
        let r = refusal_response(ImportApplyRefusal {
            kind: ImportRefusalKind::Invalid,
            words: "unknown team 'a\u{202E}b'".into(),
        });
        let body = axum::body::to_bytes(r.into_body(), 4096).await.unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(!text.contains('\u{202E}'), "{text}");
        assert!(text.contains(r"a\\u{202E}b"), "{text}");
    }
}
