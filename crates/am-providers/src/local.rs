//! Local discovery (story 2.4, R2, AD-31; owner answers Q1, Q2 and Q4,
//! 2026-11-25): what the reserved local Accounts' servers on this Mac serve,
//! asked through the `EgressClient` port.
//!
//! - **Only the reserved Accounts, only fixed GETs.** `local-lmstudio`:
//!   `GET http://127.0.0.1:1234/api/v1/models`. `local-ollama`:
//!   `GET http://127.0.0.1:11434/api/tags` (the pulled models), then, only
//!   when that answered with at least one model,
//!   `GET http://127.0.0.1:11434/api/ps` (the loaded ones). Each goes as
//!   `Caller::Account` of its reserved id, with no credential, header, body
//!   or query; any other id is probed nowhere. am-net pins each to its
//!   endpoint (no lookup) and refuses the app's own ports and a redirect off
//!   it.
//! - **Redirects on the same endpoint are followed** (review round 2, V8):
//!   am-net follows a redirect of a GET to another path on the same
//!   endpoint, at most 3 in a row, each hop re-checked by the same pinned
//!   rule and sent with no header, body or credential. So whatever answers
//!   on the port can make discovery GET another path there, a query the
//!   redirect names included (discovery adds none); it can never send it
//!   anywhere else. The time and size limits cover the whole chain.
//! - **The answer is untrusted text** (Q4). Each whole response, head and
//!   body, is given up after [`Limits::per_request`], and its body is cut
//!   past [`Limits::max_body`] (am-net's own cap is far larger). An id is
//!   kept only when it is a non-empty string of at most [`Limits::max_id`]
//!   characters, each an ASCII letter or digit or one of
//!   [`ID_PUNCTUATION`] (review round 2, V2: no space, no display-shaped
//!   text and nothing outside ASCII, so an id can neither forge a model's
//!   state on its line nor open a key-shaped block); the others are dropped
//!   and counted. At most [`Limits::max_models`] are
//!   kept, the rest counted. A window is kept only as a whole number in
//!   `1..=`[`MAX_CONTEXT`]. Unknown fields are ignored. Nothing of a body is
//!   ever put in the words, and nothing here is stored.
//! - Fields read: LM Studio's `models[].key` (the id), `models[].type`
//!   (`llm` is chat, `embedding` embedding, anything else other),
//!   `models[].loaded_instances[].config.context_length`, the first loaded
//!   instance's `id` (what a call names, review round 2, V4) and
//!   `models[].max_context_length`; Ollama's `/api/tags` `models[].name` and
//!   `models[].capabilities` (one holding `embedding` and not `completion`
//!   is an embedding model, V1), and `/api/ps` `models[].name` and
//!   `context_length`. When Ollama's second request fails, its words begin
//!   with [`LOADED_NOT_READ`] (V7): Ollama is running, so it is not to be
//!   started.

use std::sync::Arc;
use std::time::Duration;

use am_domain::net::{LOCAL_LMSTUDIO, reserved_local_account};
use am_domain::{
    BodyChunks, Caller, EgressClient, EgressError, Endpoint, HttpRequest, LocalHealth, LocalModel,
    LocalModelKind,
};
use serde_json::Value;

/// LM Studio's model list (its REST API v1).
pub const LM_STUDIO_MODELS: &str = "/api/v1/models";
/// Ollama's pulled models.
pub const OLLAMA_TAGS: &str = "/api/tags";
/// Ollama's loaded models, with each one's window.
pub const OLLAMA_PS: &str = "/api/ps";
/// How the words of a server that did not answer begin.
pub const NOT_ANSWERING: &str = "not answering";
/// How the words begin when Ollama listed its models, then did not say
/// which are loaded (review round 2, V7).
pub const LOADED_NOT_READ: &str = "it lists its models, but not which are loaded: ";
/// Besides ASCII letters and digits, the only characters an id may hold
/// (review round 2, V2).
pub const ID_PUNCTUATION: &str = "._:/@+-";
/// The largest window kept (16 Mi tokens); anything above is not reported.
pub const MAX_CONTEXT: u32 = 16_777_216;

/// Discovery's bounds on what a local port may send (Q4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Each whole response, head and body together.
    pub per_request: Duration,
    /// A body past this many bytes is cut, and the rest is not read.
    pub max_body: usize,
    /// The models kept; the rest are counted.
    pub max_models: usize,
    /// The longest id kept, in characters.
    pub max_id: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            per_request: Duration::from_secs(3),
            max_body: 1 << 20,
            max_models: 100,
            max_id: 200,
        }
    }
}

/// What the reserved local Account `account`'s server serves now, within
/// `limits`. Any other id is `Unhealthy` and nothing is sent.
pub async fn discover(egress: Arc<dyn EgressClient>, account: &str, limits: Limits) -> LocalHealth {
    let Some(endpoint) = reserved_local_account(account) else {
        return LocalHealth::Unhealthy {
            why: "not a reserved local Account, so nothing was asked".into(),
        };
    };
    let ask = Ask {
        egress,
        account: account.to_string(),
        endpoint,
        limits,
    };
    let found = if account == LOCAL_LMSTUDIO {
        lm_studio(&ask).await
    } else {
        ollama(&ask).await
    };
    match found {
        Ok(found) => LocalHealth::Healthy {
            models: found.models,
            more: found.more,
            dropped: found.dropped,
        },
        Err(why) => LocalHealth::Unhealthy { why },
    }
}

/// One discovery: the client, the reserved Account, its endpoint and the
/// bounds.
struct Ask {
    egress: Arc<dyn EgressClient>,
    account: String,
    endpoint: Endpoint,
    limits: Limits,
}

/// The list a request reads, as the words name it.
#[derive(Clone, Copy)]
enum List {
    LmStudio,
    OllamaPulled,
    OllamaLoaded,
}

impl List {
    fn words(self) -> &'static str {
        match self {
            List::LmStudio => "LM Studio's model list",
            List::OllamaPulled => "Ollama's model list",
            List::OllamaLoaded => "Ollama's list of loaded models",
        }
    }
}

/// How one response ended, inside the time limit.
enum Read {
    Body(Vec<u8>),
    Status(u16),
    TooLarge,
}

impl Ask {
    /// `127.0.0.1:<port>`, as the words name the server.
    fn at(&self) -> String {
        format!("{}:{}", self.endpoint.host, self.endpoint.port)
    }

    /// Why an answer is not `list`, with its status when it was not 200.
    /// Nothing of the body.
    fn not_the(&self, list: List, status: Option<u16>) -> String {
        let mut words = format!(
            "something answers on {}, but not as {}",
            self.at(),
            list.words()
        );
        if let Some(status) = status {
            words.push_str(&format!(" (HTTP {status})"));
            if matches!(status, 401 | 403) {
                words.push_str(": it asks for a token, and the local Accounts send no credential");
            }
        }
        words
    }

    /// One fixed GET of `path`: the body of a 200 within the bounds, or why
    /// not, in words.
    async fn get(&self, path: &str, list: List) -> Result<Vec<u8>, String> {
        let request = HttpRequest {
            caller: Some(Caller::Account {
                account: self.account.clone(),
                seat: None,
            }),
            ..HttpRequest::get(format!("{}{path}", self.endpoint))
        };
        let (egress, max_body) = (self.egress.clone(), self.limits.max_body);
        let read = async move {
            let response = egress.send(request).await?;
            if response.status != 200 {
                // Not read: dropping the body ends the transfer.
                return Ok(Read::Status(response.status));
            }
            Ok::<_, EgressError>(match capped(response.body.as_ref(), max_body).await? {
                Some(body) => Read::Body(body),
                None => Read::TooLarge,
            })
        };
        match tokio::time::timeout(self.limits.per_request, read).await {
            Err(_) => Err(format!(
                "{NOT_ANSWERING} within {} s",
                self.limits.per_request.as_secs_f64()
            )),
            Ok(Err(e)) => Err(egress_words(e)),
            Ok(Ok(Read::Body(body))) => Ok(body),
            Ok(Ok(Read::TooLarge)) => Err(format!("its answer is over {}", size_words(max_body))),
            Ok(Ok(Read::Status(status))) => Err(self.not_the(list, Some(status))),
        }
    }

    /// The models kept so far, under this ask's caps.
    fn found(&self) -> Found {
        Found {
            models: Vec::new(),
            more: 0,
            dropped: 0,
            max: self.limits.max_models,
        }
    }
}

/// The body, read chunk by chunk; `None` once it passes `max` bytes (the
/// rest is not read).
async fn capped(body: &dyn BodyChunks, max: usize) -> Result<Option<Vec<u8>>, EgressError> {
    let mut all = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk?;
        if chunk.len() > max - all.len() {
            return Ok(None);
        }
        all.extend_from_slice(&chunk);
    }
    Ok(Some(all))
}

/// The client's failure, in discovery's words.
fn egress_words(e: EgressError) -> String {
    match e {
        EgressError::Network(words) => {
            let cause = if words.to_lowercase().contains("connection refused") {
                "connection refused".to_string()
            } else {
                one_line(&words)
            };
            format!("{NOT_ANSWERING} ({cause})")
        }
        // am-net's words: the destination and the rule, never a body.
        EgressError::Blocked(reason) => one_line(&reason),
        EgressError::TooLarge(max) => format!(
            "its answer is over {}",
            size_words(usize::try_from(max).unwrap_or(usize::MAX))
        ),
        other => one_line(&other.to_string()),
    }
}

/// A size as the words name it: whole MiB, or bytes.
fn size_words(bytes: usize) -> String {
    const MIB: usize = 1 << 20;
    if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{} MiB", bytes / MIB)
    } else {
        format!("{bytes} bytes")
    }
}

/// Words that may hold text from elsewhere, as one short line: every
/// control or hidden character written as `\u{XXXX}`, at most 300
/// characters.
fn one_line(text: &str) -> String {
    const MAX: usize = 300;
    let mut out = String::new();
    for (n, c) in text.chars().enumerate() {
        if n == MAX {
            out.push('…');
            break;
        }
        if c.is_control() || am_domain::text::is_hidden(c) {
            out.push_str(&format!("\\u{{{:04X}}}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// The models kept, in the server's order, and the counts.
struct Found {
    models: Vec<LocalModel>,
    more: usize,
    dropped: usize,
    max: usize,
}

impl Found {
    fn keep(&mut self, model: LocalModel) {
        if self.models.len() < self.max {
            self.models.push(model);
        } else {
            self.more += 1;
        }
    }
}

/// The `models` array of a JSON object, or `None` for any other shape.
fn models_of(body: &[u8]) -> Option<Vec<Value>> {
    let mut value: Value = serde_json::from_slice(body).ok()?;
    match value.get_mut("models")?.take() {
        Value::Array(list) => Some(list),
        _ => None,
    }
}

/// `entry[field]` as an id: a non-empty string of at most `max_id`
/// characters, each an ASCII letter or digit or one of [`ID_PUNCTUATION`].
fn id_of(entry: &Value, field: &str, max_id: usize) -> Option<String> {
    let id = entry.get(field)?.as_str()?;
    let allowed = !id.is_empty()
        && id.chars().count() <= max_id
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ID_PUNCTUATION.contains(c));
    allowed.then(|| id.to_string())
}

/// A window: a whole number in `1..=MAX_CONTEXT`, or `None`.
fn window(value: Option<&Value>) -> Option<u32> {
    value?
        .as_u64()
        .filter(|n| (1..=u64::from(MAX_CONTEXT)).contains(n))
        .and_then(|n| u32::try_from(n).ok())
}

/// An Ollama model's kind from its `capabilities`: an embedding model when
/// the list holds `embedding` and not `completion`; a chat model otherwise,
/// a missing or odd list included.
fn ollama_kind(entry: &Value) -> LocalModelKind {
    let Some(capabilities) = entry.get("capabilities").and_then(Value::as_array) else {
        return LocalModelKind::Chat;
    };
    let holds = |what: &str| capabilities.iter().any(|c| c.as_str() == Some(what));
    if holds("embedding") && !holds("completion") {
        LocalModelKind::Embedding
    } else {
        LocalModelKind::Chat
    }
}

/// An Ollama model's `(tools, thinks, vision)` from its `capabilities`
/// (story 2.6): with a list, a capability not in it is `Some(false)`; with
/// no list (or not a list), each is `None`.
fn ollama_facts(entry: &Value) -> (Option<bool>, Option<bool>, Option<bool>) {
    let Some(capabilities) = entry.get("capabilities").and_then(Value::as_array) else {
        return (None, None, None);
    };
    let holds = |what: &str| Some(capabilities.iter().any(|c| c.as_str() == Some(what)));
    (holds("tools"), holds("thinking"), holds("vision"))
}

/// An LM Studio model's `(tools, thinks, vision)` from its `capabilities`
/// object (story 2.6): each `Some` only when it is a JSON boolean.
fn lm_studio_facts(entry: &Value) -> (Option<bool>, Option<bool>, Option<bool>) {
    let caps = entry.get("capabilities");
    let flag = |what: &str| caps.and_then(|c| c.get(what)).and_then(Value::as_bool);
    (
        flag("trained_for_tool_use"),
        flag("reasoning"),
        flag("vision"),
    )
}

/// LM Studio: one GET of its model list.
async fn lm_studio(ask: &Ask) -> Result<Found, String> {
    let body = ask.get(LM_STUDIO_MODELS, List::LmStudio).await?;
    let entries = models_of(&body).ok_or_else(|| ask.not_the(List::LmStudio, None))?;
    let mut found = ask.found();
    for entry in &entries {
        let Some(id) = id_of(entry, "key", ask.limits.max_id) else {
            found.dropped += 1;
            continue;
        };
        let kind = match entry.get("type").and_then(Value::as_str) {
            Some("llm") => LocalModelKind::Chat,
            Some("embedding") => LocalModelKind::Embedding,
            _ => LocalModelKind::Other,
        };
        let instances = entry
            .get("loaded_instances")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let loaded_contexts = instances
            .iter()
            .map(|i| window(i.get("config").and_then(|c| c.get("context_length"))))
            .collect();
        let instance_id = instances
            .first()
            .and_then(|i| id_of(i, "id", ask.limits.max_id));
        let (tools, thinks, vision) = lm_studio_facts(entry);
        found.keep(LocalModel {
            id,
            kind,
            loaded_contexts,
            max_context: window(entry.get("max_context_length")),
            instance_id,
            tools,
            thinks,
            vision,
        });
    }
    Ok(found)
}

/// Ollama: its pulled models, then, when there is one, which are loaded.
async fn ollama(ask: &Ask) -> Result<Found, String> {
    let body = ask.get(OLLAMA_TAGS, List::OllamaPulled).await?;
    let entries = models_of(&body).ok_or_else(|| ask.not_the(List::OllamaPulled, None))?;
    let mut found = ask.found();
    for entry in &entries {
        match id_of(entry, "name", ask.limits.max_id) {
            Some(id) => {
                let (tools, thinks, vision) = ollama_facts(entry);
                found.keep(LocalModel {
                    id,
                    kind: ollama_kind(entry),
                    loaded_contexts: Vec::new(),
                    max_context: None,
                    instance_id: None,
                    tools,
                    thinks,
                    vision,
                })
            }
            None => found.dropped += 1,
        }
    }
    if found.models.is_empty() {
        return Ok(found);
    }
    // Ollama answered its list, so it is running: a failure from here on
    // says so (V7).
    let not_read = |why: String| format!("{LOADED_NOT_READ}{why}");
    let body = ask
        .get(OLLAMA_PS, List::OllamaLoaded)
        .await
        .map_err(not_read)?;
    let loaded = models_of(&body).ok_or_else(|| not_read(ask.not_the(List::OllamaLoaded, None)))?;
    for entry in &loaded {
        let Some(name) = entry.get("name").and_then(Value::as_str) else {
            continue;
        };
        if let Some(model) = found
            .models
            .iter_mut()
            .find(|m| m.id == name && !m.is_loaded())
        {
            model
                .loaded_contexts
                .push(window(entry.get("context_length")));
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_words_from_elsewhere_are_one_short_line() {
        assert_eq!(size_words(1 << 20), "1 MiB");
        assert_eq!(size_words(64 << 20), "64 MiB");
        assert_eq!(size_words(1000), "1000 bytes");
        let line = one_line("reset\nagentic: forged\u{1b}[2K\u{202e}");
        assert!(!line.contains('\n') && !line.contains('\u{1b}'), "{line}");
        assert!(
            line.contains("\\u{000A}") && line.contains("\\u{202E}"),
            "{line}"
        );
        assert_eq!(one_line(&"a".repeat(400)).chars().count(), 301);
    }
}
