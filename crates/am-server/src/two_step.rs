//! Story 5.10 (AD-15): the two-step confirmation of the org chart's changes
//! and of an Undo or redo that widens. Call 1 is answered 202 with what the
//! change does as untrusted text, nothing written, and one single-use token
//! on the asking session's live socket only. Call 2 carries the token, taken
//! only for the same request, diff, effects and widening list; anything
//! else is 403 `confirm-token-invalid`, the token used up.

use am_api::{ApplyPreviewDto, UntrustedTextDto};
use am_domain::widening::{Widening, WideningConsent};
use axum::Extension;
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::guard::Authed;
use crate::redacted;
use crate::state::AppState;

/// One change as the person reads it before a yes.
pub(crate) struct Shown {
    /// What the token is for, no other change's.
    pub item: &'static str,
    /// The request, exactly.
    pub ask: String,
    pub diff: String,
    pub words: String,
    pub effects: Vec<String>,
    /// Asked even when nothing widens.
    pub confirm: bool,
    pub widenings: Vec<Widening>,
}

/// A request's token, used up when the request ends before taking it.
pub(crate) struct Token {
    state: AppState,
    held: Option<String>,
}

impl Token {
    pub(crate) fn new(state: &AppState, held: Option<String>) -> Token {
        Token {
            state: state.clone(),
            held,
        }
    }

    /// `refusal`, or, when a token came with it: a token confirms only the
    /// plan it was shown for.
    pub(crate) fn refused(&self, refusal: Response) -> Response {
        if self.held.is_some() {
            return token_invalid();
        }
        refusal
    }

    /// The consent `shown` is written with (none when it needs none), or the
    /// answer that ends this call.
    pub(crate) fn step(
        self,
        authed: Option<&Extension<Authed>>,
        shown: &Shown,
    ) -> Result<Option<WideningConsent>, Box<Response>> {
        let Some(Extension(Authed::Session { sid, .. })) = authed else {
            return Err(Box::new(envelope::session_required()));
        };
        let effects =
            serde_json::to_string(&shown.effects).map_err(|_| Box::new(envelope::internal()))?;
        // Each part with its length, so no two requests read alike.
        let decision = [&shown.ask, &shown.diff, &effects]
            .map(|part| format!("{}:{part}", part.len()))
            .join("#");
        let req = crate::confirm::Request {
            sid,
            item_id: shown.item,
            decision: &decision,
            amount: 0,
        };
        let state = &self.state;
        if let Some(token) = &self.held {
            let taken = state
                .confirm()
                .take_widening(token, &req, &shown.widenings, state.now());
            return taken.map(Some).ok_or_else(|| Box::new(token_invalid()));
        }
        if !shown.confirm && shown.widenings.is_empty() {
            return Ok(None);
        }
        let issued = state
            .confirm()
            .issue_widening(&req, &shown.widenings, state.now());
        Err(Box::new(match issued {
            Some(mut issued) => {
                issued.words = shown.words.clone();
                issued.preview = Some(preview(shown));
                redacted::json(StatusCode::ACCEPTED, &issued)
            }
            None => envelope::websocket_required_for("A change you confirm"),
        }))
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        if let Some(token) = &self.held {
            self.state.confirm().burn(token);
        }
    }
}

fn preview(shown: &Shown) -> ApplyPreviewDto {
    let untrusted = |text: &str, label: String| UntrustedTextDto {
        text: text.to_string(),
        label,
        untrusted: true,
    };
    ApplyPreviewDto {
        diff: untrusted(&shown.diff, format!("{}:diff", shown.item)),
        words: shown.words.clone(),
        widenings: shown
            .effects
            .iter()
            .enumerate()
            .map(|(i, e)| untrusted(e, format!("{}:effect-{i}", shown.item)))
            .collect(),
    }
}

fn token_invalid() -> Response {
    envelope::error(
        StatusCode::FORBIDDEN,
        "confirm-token-invalid",
        "This confirmation is not valid for this change: it was used already, it is older than two minutes, it was sent for another change, session or window, the project changed since it was shown, or its window's connection closed. It is used up now. Nothing was written.",
        Some("Start the change again to see what it does now."),
    )
}
