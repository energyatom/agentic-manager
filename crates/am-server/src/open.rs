//! `POST /api/v1/open` (epic 4 story 14; AD-13): `agentic open [--item
//! <id>]` asks the running server, with the CLI token, to open the app in
//! the default browser. The server issues a fresh single-use launch code
//! and hands the URL, the code in its fragment, to its [`BrowserLauncher`]
//! itself: the code is never returned to the caller. One open per 10 s
//! (the server's clock); each open, accepted or refused, is audited
//! (`browser.open`) without the code or the URL, the accepted one before
//! the launch, so an open that cannot be audited launches nothing.
//!
//! The launcher is a port: am-app's adapter runs the OS's opener on macOS
//! and answers "not supported on this platform yet" elsewhere (AD-47).

use std::collections::BTreeMap;
use std::time::Duration;

use am_domain::Actor;
use am_store::{Reader, WriteCommand};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::guard::Authed;
use crate::state::{AppState, within};

/// What opens a URL in the owner's default browser (am-app's adapter).
pub trait BrowserLauncher: Send + Sync {
    /// Opens `url`, or says why it could not.
    fn launch(&self, url: &str) -> Result<(), String>;
}

/// One open per this long (AD-13).
pub const OPEN_INTERVAL: Duration = Duration::from_secs(10);

/// The audit action of every open, accepted or refused.
const ACTION: &str = "browser.open";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenBody {
    #[serde(default)]
    item: Option<String>,
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// A lowercase canonical UUID (`8-4-4-4-12` hex digits): the only item id
/// shape that reaches the fragment.
pub(crate) fn is_item_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
        })
}

/// Writes one `browser.open` entry; `Err` when it could not be written.
/// With no project open there is no audit log (story 5.16).
fn audit(
    writer: &Option<am_store::Writer>,
    outcome: &str,
    reason: &str,
    item: Option<&str>,
) -> Result<(), String> {
    let Some(writer) = writer else {
        return Ok(());
    };
    let mut args = BTreeMap::new();
    args.insert("reason".to_string(), reason.to_string());
    if let Some(item) = item {
        args.insert("item".to_string(), item.to_string());
    }
    writer
        .exec(
            owner(),
            WriteCommand::Audit {
                action: ACTION.into(),
                target: "browser".into(),
                outcome: outcome.into(),
                hash: None,
                args,
            },
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// `POST /api/v1/open`.
pub(crate) async fn open(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    if !matches!(authed, Some(Extension(Authed::Token))) {
        return envelope::error(
            StatusCode::FORBIDDEN,
            "cli-token-required",
            "Only `agentic open` (the CLI token) asks the server to open a browser; this page is already open. Nothing was opened.",
            None,
        );
    }
    let body = if body.iter().all(u8::is_ascii_whitespace) {
        OpenBody { item: None }
    } else {
        match serde_json::from_slice::<OpenBody>(&body) {
            Ok(b) => b,
            Err(_) => {
                return envelope::bad_request(
                    "The body must be JSON {} or {\"item\": \"<Inbox item id>\"}.",
                );
            }
        }
    };
    if let Some(item) = &body.item
        && !is_item_id(item)
    {
        return envelope::error(
            StatusCode::BAD_REQUEST,
            "item-invalid",
            "An item id is a lowercase UUID, as `agentic gate` and the Inbox show it. Nothing was opened.",
            None,
        );
    }
    // Story 5.16 (AD-32): with no project open yet there is no Inbox item to
    // land on and no audit log to write to; everything else holds.
    let (db, writer) = match (state.project_db(), state.project_writer()) {
        (Some(db), Some(writer)) => (Some(db), Some(writer)),
        _ if state.is_pre_open() && body.item.is_none() => (None, None),
        _ if state.is_pre_open() => return envelope::project_not_open(),
        _ => return envelope::no_project(),
    };
    let Some(launcher) = state.browser_launcher() else {
        return envelope::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "browser-unavailable",
            "This server was started without a way to open a browser. Nothing was opened.",
            None,
        );
    };
    let item = body.item;
    if let (Some(id), Some(db)) = (item.clone(), db) {
        let found = tokio::task::spawn_blocking(move || Reader::open(&db)?.inbox_item(&id)).await;
        match found {
            Ok(Ok(Some(_))) => {}
            Ok(Ok(None)) => {
                let w = writer.clone();
                let i = item.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    audit(&w, "refused", "item-not-found", i.as_deref())
                })
                .await;
                return envelope::error(
                    StatusCode::NOT_FOUND,
                    "item-not-found",
                    "No Inbox item has that id in this project. Nothing was opened.",
                    Some("Run `agentic gate` to list the open items."),
                );
            }
            _ => return envelope::internal(),
        }
    }
    // One per 10 s: the slot is taken before the launch, so a failed one
    // counts too.
    let now = state.now();
    let refused_for = {
        let mut last = state.last_open();
        match *last {
            Some(then) if within(now, then, OPEN_INTERVAL) => {
                let passed = now.duration_since(then).as_secs();
                Some(
                    OPEN_INTERVAL
                        .as_secs()
                        .saturating_sub(passed.unsigned_abs())
                        .max(1),
                )
            }
            _ => {
                *last = Some(now);
                None
            }
        }
    };
    if let Some(wait) = refused_for {
        let w = writer.clone();
        let i = item.clone();
        let _ = tokio::task::spawn_blocking(move || audit(&w, "refused", "too-soon", i.as_deref()))
            .await;
        return envelope::error(
            StatusCode::TOO_MANY_REQUESTS,
            "open-too-soon",
            &format!(
                "The app was opened less than 10 s ago; one open per 10 s. Wait {wait} s and run `agentic open` again. Nothing was opened."
            ),
            None,
        );
    }
    let w = writer.clone();
    let i = item.clone();
    let audited =
        tokio::task::spawn_blocking(move || audit(&w, "ok", "opened", i.as_deref())).await;
    if !matches!(audited, Ok(Ok(()))) {
        tracing::warn!("an open could not be audited, so nothing was opened");
        *state.last_open() = None;
        return envelope::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "open-not-audited",
            "The open could not be written to the audit log, so nothing was opened.",
            Some("Try `agentic open` again."),
        );
    }
    let code = state.issue_launch_code();
    let mut url = format!("http://127.0.0.1:{}/#code={code}", state.port());
    if let Some(id) = &item {
        url.push_str("&item=");
        url.push_str(id);
    }
    let launched = tokio::task::spawn_blocking(move || launcher.launch(&url)).await;
    match launched {
        Ok(Ok(())) => {
            tracing::info!(port = state.port(), "the browser was asked to open the app");
            let landing = match &item {
                Some(id) => format!(" on Inbox item {id}"),
                None => String::new(),
            };
            crate::redacted::json(
                StatusCode::OK,
                &serde_json::json!({
                    "opened": true,
                    "words": format!(
                        "Asked your default browser to open the app at http://127.0.0.1:{}/{landing}, signed in with a one-time code that is not shown here.",
                        state.port()
                    ),
                }),
            )
        }
        failed => {
            // The code is taken back: it is single use, and this one was
            // never delivered.
            let _ = state.take_launch_code(&code);
            let why = match failed {
                Ok(Err(why)) => why,
                _ => "the opener did not finish".to_string(),
            };
            envelope::error(
                StatusCode::BAD_GATEWAY,
                "browser-not-opened",
                &format!("The browser could not be opened: {why}."),
                Some("Open the address `agentic serve` printed and enter a pairing code instead."),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_item_id;

    #[test]
    fn only_a_lowercase_canonical_uuid_is_an_item_id() {
        assert!(is_item_id("0193a1b2-0000-7000-8000-000000000000"));
        assert!(!is_item_id("0193A1B2-0000-7000-8000-000000000000"));
        assert!(!is_item_id("0193a1b2000070008000000000000000"));
        assert!(!is_item_id("0193a1b2-0000-7000-8000-00000000000&"));
        assert!(!is_item_id(""));
    }
}
