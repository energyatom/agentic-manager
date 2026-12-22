//! Story 4.49 (DR-424): what `accounts test` and `accounts probe` say when
//! a provider refuses a call. Three errors of Anthropic's and OpenAI's have
//! one plain sentence each, holding nothing of the answer; any other is its
//! status and the provider's own message (redacted in am-providers), never
//! raw JSON.

use am_domain::ProviderError;
use am_providers::error_words::{KnownError, known_error, readable_message};

/// The plain sentence for `e`, an error of the Account `id` of `provider`
/// called with `model`, when it is one of the three.
pub(super) fn known_words(
    provider: &str,
    id: &str,
    model: &str,
    e: &ProviderError,
) -> Option<String> {
    let ProviderError::Http { status, body, .. } = e else {
        return None;
    };
    let known = known_error(provider, *status, body)?;
    let name = if provider == super::ANTHROPIC {
        "Anthropic"
    } else {
        "OpenAI"
    };
    Some(match known {
        KnownError::WrongKey => format!(
            "{name} refused the key of the Account '{id}' (HTTP {status}): it is wrong, revoked or expired. Replace it with `agentic accounts change {id} --new-key`"
        ),
        KnownError::NoModel => format!(
            "{name} has no model '{}' for the Account '{id}' (HTTP {status}): it does not exist any more, or this Account has no access to it. Name another model",
            super::one_line(model)
        ),
        KnownError::NoCredit => format!(
            "the Account '{id}' has no credit at {name}, or its billing needs attention (HTTP {status}). Check the billing page at {name}, then run this again"
        ),
    })
}

/// Any error in words: an HTTP one by its status and readable message.
pub(super) fn readable(e: &ProviderError) -> String {
    match e {
        ProviderError::Http { status, body, .. } => match readable_message(body) {
            Some(message) => format!("the provider answered HTTP {status}: {message}"),
            None => format!("the provider answered HTTP {status}, with no readable message"),
        },
        other => other.to_string(),
    }
}
