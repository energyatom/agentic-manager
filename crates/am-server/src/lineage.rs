//! Lineage over `/api/v1` (epic 3 story 17; AD-43, AD-14, AD-15):
//! `GET /api/v1/lineage/{kind}/{id}` (CLI class, a read) returns the
//! lineage of a document version (`document-version`), an Inbox item
//! (`inbox-item`), a run (`run`) or a step run (`step-run`) of the open
//! project, computed on read by `am_engine::lineage` through the read-only
//! connection. The JSON is the engine's export value: ids, labels, models
//! and costs, every string redacted (AD-17; owner, 2026-12-03, DR-270) and
//! with hidden characters escaped, no output text; a verdict's note is
//! marked untrusted. An id the kind does not name, or no table holds:
//! `not-found`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::runs::read;
use crate::state::AppState;

/// The engine's kind word for the path's.
fn kind_of(path: &str) -> Option<&'static str> {
    match path {
        "document-version" => Some("document_version"),
        "inbox-item" => Some("inbox_item"),
        "run" => Some("run"),
        "step-run" => Some("step_run"),
        _ => None,
    }
}

pub(crate) async fn one(
    State(state): State<AppState>,
    Path((kind, id)): Path<(String, String)>,
) -> Response {
    // The project is checked first (`no-project`), as every read here does.
    let want = kind_of(&kind);
    let found = read(&state, move |r| {
        match am_engine::lineage::lineage_of(r, &id) {
            Ok(l) if Some(l.target_kind.as_str()) == want => Ok(Some(l.to_json())),
            Ok(_) | Err(am_engine::lineage::LineageError::Unknown(_)) => Ok(None),
            Err(am_engine::lineage::LineageError::Store(e)) => Err(e),
        }
    })
    .await;
    match found {
        Ok(Some(json)) => envelope::json(StatusCode::OK, &redacted(&json)),
        Ok(None) => envelope::not_found(),
        Err(refused) => refused(),
    }
}

/// `value` with every string, and every key, passed through the redaction
/// layer (the recursion of the audit log's `redacted`). Keys that become
/// equal keep every value: the second is `[redacted]#2`, and so on.
fn redacted(value: &serde_json::Value) -> serde_json::Value {
    use serde_json::{Map, Value};
    match value {
        Value::String(text) => Value::String(am_domain::redaction::redact(text)),
        Value::Array(items) => Value::Array(items.iter().map(redacted).collect()),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                let key = am_domain::redaction::redact(k);
                let mut unique = key.clone();
                let mut n = 1;
                while out.contains_key(&unique) {
                    n += 1;
                    unique = format!("{key}#{n}");
                }
                out.insert(unique, redacted(v));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}
