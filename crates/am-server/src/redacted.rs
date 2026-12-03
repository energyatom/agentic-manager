//! The AD-17 redaction layer on the response path (epic 3 story 27; owner,
//! 2026-12-03): every route file that returns stored text (a step output,
//! a note, a title, a workflow or step key) answers through [`json`], the
//! event stream sends each frame through [`value`], and words built from
//! stored text in a refusal go through [`text`]. Every string and every
//! key of the JSON is passed through `am_domain::redaction::redact`; the
//! shape is unchanged and nothing stored is rewritten. This is the only
//! am-server file that calls the layer (`REDACTION_CHECK_SITES`).

use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;

/// `value` as JSON with every string redacted, answered as
/// `envelope::json` answers.
pub(crate) fn json<T: serde::Serialize>(status: StatusCode, value: &T) -> Response {
    match serde_json::to_value(value) {
        Ok(v) => envelope::json(status, &self::value(&v)),
        Err(_) => envelope::internal(),
    }
}

/// `text` redacted.
pub(crate) fn text(text: &str) -> String {
    am_domain::redaction::redact(text)
}

/// `value` with every string, and every key, passed through the redaction
/// layer (the recursion of the audit log's `redacted`). Keys that become
/// equal keep every value: the second is `[redacted]#2`, and so on.
pub(crate) fn value(value: &serde_json::Value) -> serde_json::Value {
    use serde_json::{Map, Value};
    match value {
        Value::String(t) => Value::String(text(t)),
        Value::Array(items) => Value::Array(items.iter().map(self::value).collect()),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                let key = text(k);
                let mut unique = key.clone();
                let mut n = 1;
                while out.contains_key(&unique) {
                    n += 1;
                    unique = format!("{key}#{n}");
                }
                out.insert(unique, self::value(v));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}
