//! What a provider's HTTP error says, for a person (story 4.49; DR-424):
//! the errors with a plain sentence of their own, and the readable message
//! of any other. Pure reading of a body that `send_cancellable` has already
//! redacted and cut; it decides no retry or fallback.

use serde_json::Value;

/// An error of Anthropic's or OpenAI's that has its own sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnownError {
    /// The key is wrong, revoked or expired.
    WrongKey,
    /// The model does not exist (any more), or the Account may not use it.
    NoModel,
    /// The Account has no credit, or its billing needs attention.
    NoCredit,
}

/// Reads an HTTP error of the provider `anthropic` or `openai` as their
/// published error pages give them (read 2026-12-22); `None` for any other
/// error, and for every other provider.
///
/// - Anthropic: 401; 404 `not_found_error` that names a model; 402
///   (`billing_error`).
/// - OpenAI: 401; 404 `model_not_found`; 429 `insufficient_quota` or
///   `credit_balance_exhausted`. A spend or usage limit someone set (another
///   `code` under the same type) is not "no credit".
pub fn known_error(provider: &str, status: u16, body: &str) -> Option<KnownError> {
    let json: Value = serde_json::from_str(body).unwrap_or_default();
    let field = |name: &str| json["error"][name].as_str();
    match (provider, status) {
        ("anthropic" | "openai", 401) => Some(KnownError::WrongKey),
        ("anthropic", 402) => Some(KnownError::NoCredit),
        ("anthropic", 404)
            if field("type") == Some("not_found_error")
                && field("message").is_some_and(|m| m.to_lowercase().contains("model")) =>
        {
            Some(KnownError::NoModel)
        }
        ("openai", 404) if field("code") == Some("model_not_found") => Some(KnownError::NoModel),
        ("openai", 429)
            if matches!(
                field("code").or(field("type")),
                Some("insufficient_quota" | "credit_balance_exhausted")
            ) =>
        {
            Some(KnownError::NoCredit)
        }
        _ => None,
    }
}

/// The message in an error body, as text and never as JSON: the `message`,
/// `error` or `detail` a JSON body holds (also one cut short), or a plain
/// text body itself. `None` for an empty body, a web page, and JSON with no
/// message.
pub fn readable_message(body: &str) -> Option<String> {
    let body = body.trim();
    let message = match serde_json::from_str::<Value>(body) {
        Ok(json) => message_in(&json)?,
        Err(_) if body.starts_with(['{', '[', '"']) => ["message", "error", "detail"]
            .iter()
            .find_map(|name| string_after(body, name))?,
        Err(_) if body.starts_with('<') => return None,
        Err(_) => body.to_string(),
    };
    let message = message.trim();
    // A message that is itself JSON (a proxy's) is no readable one. Redacted
    // again: reading the JSON undoes its escapes, which may have hidden a
    // key from the redaction of the body.
    (!message.is_empty() && !message.starts_with(['{', '[', '<']))
        .then(|| am_domain::redaction::redact(message))
}

fn message_in(json: &Value) -> Option<String> {
    match json {
        Value::String(text) => Some(text.clone()),
        Value::Array(all) => message_in(all.first()?),
        Value::Object(fields) => ["error", "message", "detail"]
            .iter()
            .find_map(|name| message_in(fields.get(*name)?)),
        _ => None,
    }
}

/// The string value of `name` in JSON that does not parse (cut short, or
/// malformed): up to its closing quote, or to the end.
fn string_after(body: &str, name: &str) -> Option<String> {
    let key = format!("\"{name}\"");
    let after = &body[body.find(&key)? + key.len()..];
    let value = after.trim_start().strip_prefix(':')?.trim_start();
    let mut rest = value.strip_prefix('"')?.chars();
    let mut text = String::new();
    while let Some(c) = rest.next() {
        match c {
            '"' => break,
            '\\' => match rest.next() {
                Some('n' | 'r' | 't') => text.push(' '),
                Some('u') => {
                    let code: String = rest.by_ref().take(4).collect();
                    let c = u32::from_str_radix(&code, 16).ok().and_then(char::from_u32);
                    text.push(c.unwrap_or(' '));
                }
                Some(c) => text.push(c),
                None => {}
            },
            c => text.push(c),
        }
    }
    Some(text)
}
