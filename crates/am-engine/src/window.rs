//! The window check of one call outside a run (epic 4 story 20, review
//! round 2; owner, 2026-12-04: "a local-ollama call with no num_ctx is
//! refused rather than sent"): `agentic accounts test local-ollama` asks
//! here, so its window is set by am-engine as a run's is, read through the
//! same `ContextWindows` port, with the same reply budget and count.

use am_domain::local::{ContextWindows, KnownWindow, WindowRead, WindowSource, thousands};
use am_domain::redaction::shown_model;
use am_domain::{ChatRequest, CheckedWindow};

/// Story 3.13 (AD-31; owner, 2026-12-04, verbatim: "for local Accounts
/// only, when the model reports thinking and the step sets no reply budget,
/// the default reply budget is half the window"): only a read window (a
/// reserved local Account) gets here, so a cloud call never does. It runs
/// before [`halve_for_capped`], and says what it chose with the window's
/// warning (review round 1), so a Question or call row explains it.
pub(crate) fn thinking_default(
    window: &mut KnownWindow,
    step_sets_none: bool,
    request: &mut ChatRequest,
) {
    if step_sets_none && window.thinks {
        let half = window.tokens / 2;
        request.max_output_tokens = half;
        let note = format!(
            "its reply budget is {} tokens, half of the {}-token window, as the model thinks before it answers and the step sets no max_tokens",
            thousands(u64::from(half)),
            thousands(u64::from(window.tokens))
        );
        window.warning = Some(match window.warning.take() {
            Some(w) => format!("{w}; {note}"),
            None => note,
        });
    }
}

/// Review round 2 (owner, 2026-12-02): a window capped at 4,096 (or the
/// default) is no read window, so the reply budget is at most half of it,
/// said with the warning; a smaller budget and a read window are kept.
pub(crate) fn halve_for_capped(window: &mut KnownWindow, request: &mut ChatRequest) {
    let capped = matches!(
        window.source,
        WindowSource::Provider | WindowSource::Capabilities | WindowSource::Default
    );
    let half = window.tokens / 2;
    if capped && request.max_output_tokens > half {
        let note = format!(
            "its reply budget was lowered from {} to {} tokens, half of the {}-token window",
            thousands(u64::from(request.max_output_tokens)),
            thousands(u64::from(half)),
            thousands(u64::from(window.tokens))
        );
        request.max_output_tokens = half;
        window.warning = Some(match window.warning.take() {
            Some(w) => format!("{w}; {note}"),
            None => note,
        });
    }
}

/// The window check's count (review round 1, S1: the render overhead and
/// a 25% margin) and what the request needs with its reply; it fits when
/// `needs` is not above the window. One rule for a run and a test call.
pub(crate) fn needs(request: &ChatRequest) -> (u64, u64) {
    let counted = crate::count::window_tokens(request);
    (
        counted,
        counted.saturating_add(u64::from(request.max_output_tokens)),
    )
}

/// `request` on `account`, checked against the window `windows` reads now:
/// the request with that window set (and its reply budget halved when the
/// window is capped) and the window's warning, if any, to show; or why it
/// is not sent, in words. Nothing is cut: a request past the window, a
/// refused read and an Account whose window is not checked are all refused.
pub async fn checked_request(
    windows: &dyn ContextWindows,
    account: &str,
    mut request: ChatRequest,
) -> Result<(ChatRequest, Option<String>), String> {
    let model = shown_model(&request.model);
    match windows
        .window(account.to_string(), request.model.clone())
        .await
    {
        WindowRead::NotChecked => Err(format!(
            "the context window of `{model}` on `{account}` is not checked here, so nothing was sent"
        )),
        WindowRead::Refused(words) => Err(words),
        WindowRead::Known(mut window) => {
            halve_for_capped(&mut window, &mut request);
            let (_, needs) = needs(&request);
            if needs > u64::from(window.tokens) {
                return Err(format!(
                    "the request needs about {} tokens with its reply, more than the {}-token context window of `{model}` on `{account}`; nothing was sent and nothing was cut",
                    thousands(needs),
                    thousands(u64::from(window.tokens))
                ));
            }
            request.context_window = CheckedWindow::engine_checked(window.tokens);
            Ok((request, window.warning))
        }
    }
}
