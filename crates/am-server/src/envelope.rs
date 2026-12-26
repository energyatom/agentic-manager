//! The one error envelope on the wire (AD-14): every error response is JSON
//! `am_api::ApiError` with a fitting status. No secret goes into any field:
//! every message here is fixed words.

use am_api::ApiError;
use axum::body::Body;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

/// A JSON response of `value` with `status`.
pub(crate) fn json<T: serde::Serialize>(status: StatusCode, value: &T) -> Response {
    match serde_json::to_vec(value) {
        Ok(bytes) => Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Story 4.3: a refusal's code, kept on its response for the guard's
/// `api.refused` audit entry (never a header or body value).
#[derive(Clone)]
pub(crate) struct RefusalCode(pub(crate) String);

/// The envelope with `status`, `code` and `message`, and `fix` when given.
pub(crate) fn error(status: StatusCode, code: &str, message: &str, fix: Option<&str>) -> Response {
    let mut e = ApiError::new(code, message);
    if let Some(fix) = fix {
        e = e.with_fix(fix);
    }
    let mut resp = json(status, &e);
    resp.extensions_mut().insert(RefusalCode(code.to_string()));
    resp
}

/// Story 4.33b: [`websocket_required`] for `what` (an apply, an Undo).
pub(crate) fn websocket_required_for(what: &str) -> Response {
    error(
        StatusCode::CONFLICT,
        "websocket-required",
        &format!(
            "{what} is confirmed through this window's live event connection, and it has none open, so no confirmation was sent. Nothing was written."
        ),
        Some("Reload the app so it reconnects, then try again."),
    )
}

/// Story 4.3: Raise once's first call needs the session's live event
/// socket, where its confirm token is sent.
pub(crate) fn websocket_required() -> Response {
    error(
        StatusCode::CONFLICT,
        "websocket-required",
        "Raise once is confirmed through this window's live event connection, and it has none open, so no confirmation was sent. Nothing was written.",
        Some("Reload the app so it reconnects, then raise it once again."),
    )
}

/// Story 4.3: a confirm token that does not confirm this request.
pub(crate) fn confirm_token_invalid() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "confirm-token-invalid",
        "This confirmation is not valid for this request: it was used already, it is older than two minutes, it was sent for another request, session or window, or its window's connection closed. It is used up now. Nothing was written.",
        Some("Choose Raise once again to get a new confirmation."),
    )
}

pub(crate) fn host_not_allowed() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "host-not-allowed",
        "This server answers only requests addressed to 127.0.0.1 or localhost on its own port.",
        Some("Open the address `agentic serve` printed."),
    )
}

pub(crate) fn origin_not_allowed() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "origin-not-allowed",
        "Requests from another site or port are refused.",
        None,
    )
}

pub(crate) fn origin_required() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "origin-required",
        "This request must come from the app's own page, which sends its Origin.",
        None,
    )
}

pub(crate) fn not_found() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "not-found",
        "There is nothing at this address.",
        None,
    )
}

pub(crate) fn method_not_allowed() -> Response {
    error(
        StatusCode::METHOD_NOT_ALLOWED,
        "method-not-allowed",
        "This address does not take this method; a change is only ever a POST, PUT or DELETE.",
        None,
    )
}

pub(crate) fn session_required() -> Response {
    error(
        StatusCode::UNAUTHORIZED,
        "session-required",
        "Sign in first: open the app from `agentic serve`, or enter its pairing code.",
        Some("Run `agentic serve` and open the address it prints."),
    )
}

pub(crate) fn csrf_required() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "csrf-required",
        "The session's CSRF value is missing or wrong; a cookie alone authenticates nothing.",
        Some("Reload the app's page to sign in again."),
    )
}

pub(crate) fn cli_token_with_origin() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "cli-token-with-origin",
        "The CLI token is never accepted on a request that carries an Origin.",
        None,
    )
}

pub(crate) fn ui_class_only() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "ui-class-only",
        "Only the app's own page may do this; the CLI token cannot.",
        Some("Do it in the app."),
    )
}

pub(crate) fn cli_token_invalid() -> Response {
    error(
        StatusCode::UNAUTHORIZED,
        "cli-token-invalid",
        "The CLI token is not this server's; each launch has its own.",
        Some("Read the token file of the running `agentic serve`."),
    )
}

pub(crate) fn bad_request(message: &str) -> Response {
    error(StatusCode::BAD_REQUEST, "bad-request", message, None)
}

pub(crate) fn launch_code_invalid() -> Response {
    error(
        StatusCode::UNAUTHORIZED,
        "launch-code-invalid",
        "This sign-in link has expired or was already used.",
        Some("Run `agentic serve` again, or enter the pairing code it prints."),
    )
}

pub(crate) fn pairing_code_invalid() -> Response {
    error(
        StatusCode::UNAUTHORIZED,
        "pairing-code-invalid",
        "This pairing code is wrong, expired or already used.",
        Some("Press Enter in the `agentic serve` terminal for a new code."),
    )
}

pub(crate) fn pairing_rate_limited() -> Response {
    error(
        StatusCode::TOO_MANY_REQUESTS,
        "pairing-rate-limited",
        "Too many pairing attempts in the last minute.",
        Some("Wait a minute, then try again."),
    )
}

pub(crate) fn pairing_locked() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "pairing-locked",
        "Pairing is locked after too many wrong codes, until `agentic serve` restarts.",
        Some("Restart `agentic serve`."),
    )
}

pub(crate) fn no_project() -> Response {
    error(
        StatusCode::CONFLICT,
        "no-project",
        "No project is open.",
        Some("Run `agentic serve --project <folder>`."),
    )
}

/// Story 5.16 (AD-32): the served folder holds no open project yet.
pub(crate) fn project_not_open() -> Response {
    error(
        StatusCode::CONFLICT,
        "project_not_open",
        "No project is open in this folder yet. Nothing was read or written.",
        Some("Open the app's page to set up the company."),
    )
}

/// Story 4.33b: a server started without am-app's Proposal applier never
/// applies or undoes one; nothing written.
pub(crate) fn proposal_apply_unavailable() -> Response {
    error(
        StatusCode::CONFLICT,
        "proposal-apply-unavailable",
        "This server was started without the config writer's Proposal applier, so it applies and undoes no Proposal. Nothing was written. Dismiss works here, or make the edit yourself.",
        Some("Open the project with `agentic serve --project <folder>` to apply it."),
    )
}

/// Story 4.33b: [`error`] with structured context (`details`), such as the
/// offer the app shows next to the refusal.
pub(crate) fn error_with_details(
    status: StatusCode,
    code: &str,
    message: &str,
    fix: Option<&str>,
    details: serde_json::Value,
) -> Response {
    let mut e = ApiError::new(code, message).with_details(details);
    if let Some(fix) = fix {
        e = e.with_fix(fix);
    }
    let mut resp = json(status, &e);
    resp.extensions_mut().insert(RefusalCode(code.to_string()));
    resp
}

/// Story 4.33b (PR 201 review L5): a Proposal record with no run is never
/// shown as a card or decided, in words.
pub(crate) fn proposal_no_run() -> Response {
    error(
        StatusCode::CONFLICT,
        "proposal-no-run",
        "This Proposal has no run, and this version shows or decides no Proposal without a run. Nothing was written.",
        Some("Dismiss it in the terminal with `agentic gate`."),
    )
}

/// Story 4.33b: an apply of this Proposal is under way (its intent opened,
/// not yet committed), so nothing else is decided on it now.
pub(crate) fn proposal_apply_pending() -> Response {
    error(
        StatusCode::CONFLICT,
        "proposal-apply-pending",
        "An apply of this Proposal is under way, so nothing else is decided on it now. Nothing was written.",
        Some("Read the item again in a moment."),
    )
}

/// Story 4.33a (DR-368): a Proposal item without its Proposal record is
/// never shown as a card or decided.
pub(crate) fn proposal_record_missing() -> Response {
    error(
        StatusCode::CONFLICT,
        "proposal-record-missing",
        "This Proposal item holds no Proposal record, so it is not shown or decided. Nothing was written.",
        Some("Dismiss it in the terminal with `agentic gate`."),
    )
}

/// Story 4.33a (AD-10): a Proposal made by a step that read untrusted
/// content is never re-proposed.
pub(crate) fn proposal_tainted_origin() -> Response {
    error(
        StatusCode::CONFLICT,
        "proposal-tainted-origin",
        "This Proposal was made by a step that read untrusted content, so it is never re-proposed or applied. Nothing was written.",
        Some("Dismiss it, and make the edit yourself if you want it."),
    )
}

pub(crate) fn item_resolved() -> Response {
    error(
        StatusCode::CONFLICT,
        "item-resolved",
        "This Inbox item was resolved already; an item is resolved once.",
        Some("Read the item to see who resolved it, and when."),
    )
}

/// Story 3.11 (AD-28 as amended, plan D13): the item was closed by a
/// person's stop of its run, so it is never decided.
pub(crate) fn run_cancelled() -> Response {
    error(
        StatusCode::CONFLICT,
        "run-cancelled",
        "This Inbox item was closed when its run was cancelled by `agentic stop`; it can never be decided, answered or applied.",
        Some("Nothing was written. Start the workflow again to make a new run."),
    )
}

/// Story 4.30 (DR-293): the item was closed after its review was refused.
pub(crate) fn review_refused() -> Response {
    error(
        StatusCode::CONFLICT,
        "review-refused",
        "This Inbox item was closed after its review was refused and the run failed; it can never be decided, answered or applied.",
        Some("Nothing was written. Read the run's Failure item for why."),
    )
}

pub(crate) fn not_waiting() -> Response {
    error(
        StatusCode::CONFLICT,
        "not-waiting",
        "This item's step is not waiting for a person, so there is nothing to resolve.",
        Some("Run `agentic status` to see the run's steps."),
    )
}

pub(crate) fn decision_not_allowed(message: &str) -> Response {
    error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "decision-not-allowed",
        message,
        Some(
            "A Review is approved, returned or rejected; a Question is answered; a Failure is dismissed.",
        ),
    )
}

/// Story 3.10 (D11): a Question that offers choices was answered with none.
pub(crate) fn choice_required(offered: &str) -> Response {
    error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "choice-required",
        &format!("This Question is answered with one of its choices: {offered}."),
        Some("Send `choice` with the answer."),
    )
}

/// Story 3.10 (D11): a choice the Question does not offer.
pub(crate) fn choice_not_offered(message: &str) -> Response {
    error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "choice-not-offered",
        message,
        Some("Send one of the choices the item lists in `choices`."),
    )
}

/// Story 3.10: an answer's note against ticket 4's rules.
pub(crate) fn note_invalid(message: &str) -> Response {
    error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "note-invalid",
        message,
        Some("A note is one line of 1 to 2000 characters, with nothing hidden."),
    )
}

pub(crate) fn note_required() -> Response {
    error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "note-required",
        "A return needs its note, and an answer its text: one line of 1 to 2000 characters.",
        Some("Send `note` with the decision."),
    )
}

pub(crate) fn confirm_required() -> Response {
    error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "confirm-required",
        "This Review's output came from untrusted content, so approving it needs the item's id typed back.",
        Some("Send `confirmItemId` equal to the item's id."),
    )
}

pub(crate) fn config_changed(message: &str) -> Response {
    error(
        StatusCode::CONFLICT,
        "config-changed",
        message,
        Some(
            "Put the project's files back as they were when the run started, or reject the item; reject and dismiss still work.",
        ),
    )
}

pub(crate) fn not_continuable(message: &str) -> Response {
    error(
        StatusCode::CONFLICT,
        "not-continuable",
        message,
        Some(
            "Run `agentic status` to see the run; `agentic resume` goes on with an interrupted run, and `agentic stop` cancels it.",
        ),
    )
}

pub(crate) fn upgrade_required() -> Response {
    error(
        StatusCode::UPGRADE_REQUIRED,
        "upgrade-required",
        "The event stream is a WebSocket; open it with an upgrade request.",
        None,
    )
}

pub(crate) fn store_unreadable() -> Response {
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "store-unreadable",
        "The project's store could not be read.",
        Some("Run `agentic status` to see the store's own words."),
    )
}

pub(crate) fn internal() -> Response {
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal",
        "The server could not answer this request.",
        None,
    )
}
