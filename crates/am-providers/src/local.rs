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

use am_domain::local::{DEFAULT_CONTEXT_WINDOW, KnownWindow, WindowRead, WindowSource, thousands};
use am_domain::net::{LOCAL_LMSTUDIO, reserved_local_account};
use am_domain::redaction::shown_model;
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
/// LM Studio's load request (story 3.10, plan D16).
pub const LM_STUDIO_LOAD: &str = "/api/v1/models/load";
/// Ollama's generate endpoint, asked with no prompt: its documented load.
pub const OLLAMA_GENERATE: &str = "/api/generate";
/// Ollama's model information: its maximum (story 4.20: read before a
/// load, to cap the window the model is loaded at).
pub const OLLAMA_SHOW: &str = "/api/show";
/// Ollama's native chat API (story 4.20): `local-ollama`'s calls, which send
/// `options.num_ctx`.
pub const OLLAMA_CHAT: &str = "/api/chat";
/// The window an Ollama model that is not loaded is loaded at unless the
/// Accounts file's `local_windows` sets another, capped by the model's
/// maximum (story 4.20; AD-31 as amended 2026-12-04).
pub const DEFAULT_LOCAL_WINDOW: u32 = 32_768;
/// How the words of a server that did not answer begin.
pub const NOT_ANSWERING: &str = "not answering";
/// How the words begin when Ollama listed its models, then did not say
/// which are loaded (review round 2, V7).
pub const LOADED_NOT_READ: &str = "it lists its models, but not which are loaded: ";
/// How the words begin when something answered on the port, but not as
/// the server (story 4.20, review round 2: told apart from not answering).
const SOMETHING_ANSWERS: &str = "something answers on";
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
    /// A load request (story 3.10, plan D16), head and body together.
    pub per_load: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            per_request: Duration::from_secs(3),
            max_body: 1 << 20,
            max_models: 100,
            max_id: 200,
            per_load: Duration::from_secs(120),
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
    discover_at(egress, account, endpoint, Server::of(account), limits).await
}

/// [`discover`] of the `server` at `endpoint`, asked as the Account
/// `account` (story 4.43: a listed Ollama Account at its own endpoint;
/// am-net pins every request to that Account's endpoint).
async fn discover_at(
    egress: Arc<dyn EgressClient>,
    account: &str,
    endpoint: Endpoint,
    server: Server,
    limits: Limits,
) -> LocalHealth {
    let ask = Ask {
        egress,
        account: account.to_string(),
        endpoint,
        server,
        limits,
    };
    let found = match server {
        Server::LmStudio => lm_studio(&ask).await,
        Server::Ollama => ollama(&ask).await,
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

/// Which local server an Account's endpoint serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Server {
    LmStudio,
    Ollama,
}

impl Server {
    /// A reserved Account's server: LM Studio for `local-lmstudio`, Ollama
    /// otherwise.
    fn of(account: &str) -> Server {
        if account == LOCAL_LMSTUDIO {
            Server::LmStudio
        } else {
            Server::Ollama
        }
    }
}

/// One discovery: the client, the Account, its endpoint, its server and
/// the bounds.
struct Ask {
    egress: Arc<dyn EgressClient>,
    account: String,
    endpoint: Endpoint,
    server: Server,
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
            "{SOMETHING_ANSWERS} {}, but not as {}",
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

// ---------------------------------------------------------------- the window

/// The context window a call to `model` on the reserved local Account
/// `account` is checked against (epic 3 story 10, plan D12 to D16; owner,
/// 2026-12-01, second round), read now through `egress`:
///
/// 1. **loaded**: the window of the model's first loaded instance;
/// 2. **loaded on demand**: a listed chat model that is not loaded is
///    loaded with one request whose body is exactly `{"model":"<id>"}` (LM
///    Studio [`LM_STUDIO_LOAD`], Ollama [`OLLAMA_GENERATE`], the documented
///    empty-prompt load; no size, no option), then the listing is read again
///    and its loaded window used;
/// 3. **provider**: the load is impossible: the provider's per-model maximum
///    (LM Studio's `max_context_length`; Ollama's [`OLLAMA_SHOW`] `num_ctx`
///    or `<architecture>.context_length`), capped at
///    [`DEFAULT_CONTEXT_WINDOW`], with the warning;
/// 4. **capabilities**: no maximum: `declared` (models/capabilities.yaml's
///    `context_window`), capped, with the warning;
/// 5. **default**: [`DEFAULT_CONTEXT_WINDOW`], with the warning.
///
/// Refused only when the server does not answer its listing and nothing is
/// declared (owner Q4); no load is tried on a silent server. Any other id is
/// `NotChecked` and nothing is sent. For LM Studio, only a window the server
/// reports as loaded is ever above [`DEFAULT_CONTEXT_WINDOW`].
///
/// `local-ollama` (epic 4 story 20; AD-31 as amended 2026-12-04, DR-244),
/// whose calls send `num_ctx` (the window used here): a loaded model's
/// reported window is used as it is; a model that is not loaded is loaded
/// with `{"model":"<id>","options":{"num_ctx":<w>}}`, `w` being
/// `local_window` (else [`DEFAULT_LOCAL_WINDOW`]) capped by its
/// [`OLLAMA_SHOW`] maximum, read first, and the window it then reports is
/// used; with no maximum, `w` is [`DEFAULT_CONTEXT_WINDOW`] and the read is
/// source `Default` (so the engine halves the reply budget); a load that is
/// impossible uses `w` itself, source `Provider`.
pub async fn context_window(
    egress: Arc<dyn EgressClient>,
    account: &str,
    model: &str,
    declared: Option<u32>,
    limits: Limits,
) -> WindowRead {
    context_window_at(egress, account, model, declared, None, limits).await
}

/// [`context_window`], with the Accounts file's `local_windows` value for
/// `account` (story 4.20; only `local-ollama`'s has an effect in v1).
pub async fn context_window_at(
    egress: Arc<dyn EgressClient>,
    account: &str,
    model: &str,
    declared: Option<u32>,
    local_window: Option<u32>,
    limits: Limits,
) -> WindowRead {
    let Some(endpoint) = reserved_local_account(account) else {
        return WindowRead::NotChecked;
    };
    window_at(
        egress,
        account,
        endpoint,
        Server::of(account),
        model,
        declared,
        local_window,
        limits,
    )
    .await
}

/// Story 4.43 (DR-274; AD-31, AD-48): [`context_window_at`] of an Ollama
/// server at `endpoint`, the endpoint of the listed Account `account`,
/// asked as that Account (am-net pins every request to its endpoint): the
/// same reads, load and rules as `local-ollama`'s.
pub async fn ollama_window_on(
    egress: Arc<dyn EgressClient>,
    account: &str,
    endpoint: Endpoint,
    model: &str,
    declared: Option<u32>,
    local_window: Option<u32>,
    limits: Limits,
) -> WindowRead {
    window_at(
        egress,
        account,
        endpoint,
        Server::Ollama,
        model,
        declared,
        local_window,
        limits,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn window_at(
    egress: Arc<dyn EgressClient>,
    account: &str,
    endpoint: Endpoint,
    server: Server,
    model: &str,
    declared: Option<u32>,
    local_window: Option<u32>,
    limits: Limits,
) -> WindowRead {
    let declared = declared.filter(|n| (1..=MAX_CONTEXT).contains(n));
    let local_window = local_window
        .filter(|n| (1..=MAX_CONTEXT).contains(n))
        .unwrap_or(DEFAULT_LOCAL_WINDOW);
    let ollama = server == Server::Ollama;
    let ask = Ask {
        egress: egress.clone(),
        account: account.to_string(),
        endpoint: endpoint.clone(),
        server,
        limits,
    };
    // Story 12.49: the words are kept with the run; a key-shaped name is not.
    let shown = shown_model(model);
    let say = Say {
        account,
        model: &shown,
    };
    let models = match discover_at(egress.clone(), account, endpoint, server, limits).await {
        LocalHealth::Healthy { models, .. } => models,
        LocalHealth::Unhealthy { why } => {
            // Story 4.20, review round 2: a server that answered is not
            // called "not answering"; discovery's own words say why.
            let answered = why.starts_with(LOADED_NOT_READ) || why.starts_with(SOMETHING_ANSWERS);
            let state = if answered {
                format!("`{account}` answers, but {}", one_line(&why))
            } else {
                format!("`{account}` is {NOT_ANSWERING}")
            };
            // Q4: refuse only when nothing is declared; no load is tried.
            return match declared {
                None => WindowRead::Refused(format!(
                    "{state}, so the context window of `{shown}` cannot be read, and \
                     models/capabilities.yaml gives none; nothing was sent"
                )),
                Some(c) => capped_declared(&say, c, &state),
            };
        }
    };
    let listed = models
        .iter()
        .find(|m| m.id == model || m.instance_id.as_deref() == Some(model))
        .cloned();
    // Story 3.13 (AD-31, owner 2026-12-04): whether the listing says the
    // model thinks, carried on every window read of it: the helpers below
    // build each read with `thinks: false`, and this sets it at the end.
    let thinks = listed.as_ref().is_some_and(|m| m.thinks == Some(true));
    let read = async {
    // Story 4.20: Ollama's maximum, once read before a load.
    let mut ollama_maximum_read: Option<Option<u32>> = None;
    let mut show_answered = false;
    let why = match &listed {
        None => "the server does not list it".to_string(),
        Some(m) if m.kind != LocalModelKind::Chat => "it is not a chat model".to_string(),
        // Review round 1, S3: a call may reach any loaded instance, so the
        // smallest loaded window is the one it is checked against.
        Some(m) if m.is_loaded() => match smallest_loaded(m) {
            Some(tokens) => return loaded(&say, tokens, WindowSource::Loaded, declared),
            None => "the server reports no window for it in range".to_string(),
        },
        Some(m) => {
            // Story 4.20: Ollama's maximum first, to size the load.
            let size = if ollama {
                // Review round 1: a failed `/api/show` is told apart
                // from one that answered with no maximum, in the words.
                let show = ollama_show(&ask, &m.id).await;
                show_answered = show.is_some();
                let maximum = show.as_ref().and_then(maximum_of);
                ollama_maximum_read = Some(maximum);
                Some(maximum.map_or(DEFAULT_CONTEXT_WINDOW, |max| local_window.min(max)))
            } else {
                None
            };
            match load(&ask, &m.id, size).await {
                Err(why) => why,
                Ok(()) => match after_load(&ask, model).await {
                    Some(tokens) if ollama && ollama_maximum_read == Some(None) => {
                        return unknown_maximum_loaded(&say, tokens, show_answered);
                    }
                    Some(tokens) => {
                        return loaded(&say, tokens, WindowSource::LoadedOnDemand, declared);
                    }
                    None => "still not loaded after the load".to_string(),
                },
            }
        }
    };
    // (3) the provider's maximum, only of a listed chat model.
    let maximum = match &listed {
        Some(m) if m.kind == LocalModelKind::Chat => {
            if !ollama {
                m.max_context
            } else if let Some(read) = ollama_maximum_read {
                read
            } else {
                ollama_maximum(&ask, &m.id).await
            }
        }
        _ => None,
    };
    if let Some(max) = maximum {
        // Story 4.20: Ollama is sent the window it was to load at (its
        // `num_ctx`); LM Studio, the maximum capped at 4,096.
        let tokens = if ollama {
            local_window.min(max)
        } else {
            max.min(DEFAULT_CONTEXT_WINDOW)
        };
        return WindowRead::Known(KnownWindow {
            tokens,
            source: WindowSource::Provider,
            warning: Some(format!(
                "`{shown}` on `{account}` could not be loaded ({why}), so its context window is \
                 not known; it was checked against {} tokens (its maximum is {}, never used \
                 by default); load the model in the server, then run the step again",
                thousands(u64::from(tokens)),
                thousands(u64::from(max)),
            )),
            thinks: false,
        });
    }
    let why = format!("it could not be loaded ({why}), the server reports no maximum for it");
    match declared {
        Some(c) => capped_declared(&say, c, &why),
        None => WindowRead::Known(KnownWindow {
            tokens: DEFAULT_CONTEXT_WINDOW,
            source: WindowSource::Default,
            warning: Some(format!(
                "the context window of `{shown}` on `{account}` is not known ({why}, and \
                 models/capabilities.yaml gives none), so it was checked against {} tokens; load \
                 the model in the server, then run the step again",
                thousands(u64::from(DEFAULT_CONTEXT_WINDOW)),
            )),
            thinks: false,
        }),
    }
    }
    .await;
    match read {
        WindowRead::Known(window) => WindowRead::Known(KnownWindow { thinks, ..window }),
        other => other,
    }
}

/// The names the words use.
struct Say<'a> {
    account: &'a str,
    model: &'a str,
}

/// Story 4.20 (D5; owner, 2026-12-04): an Ollama model with no maximum,
/// loaded at 4,096: its reported window, read as the default source (its
/// real window is not known), so the engine halves the reply budget.
/// `answered`: `/api/show` answered (with no maximum), else it could not be
/// read, so a `local_windows` value had no effect (review round 1).
fn unknown_maximum_loaded(say: &Say, tokens: u32, answered: bool) -> WindowRead {
    let why = if answered {
        "Ollama reports no maximum for it"
    } else {
        "Ollama's model information could not be read, so its maximum is not known and \
         local_windows was not used"
    };
    WindowRead::Known(KnownWindow {
        tokens,
        source: WindowSource::Default,
        warning: Some(format!(
            "the context window of `{}` on `{}` is not known ({why}), so it was loaded at {} \
             tokens and checked against {}",
            say.model,
            say.account,
            thousands(u64::from(DEFAULT_CONTEXT_WINDOW)),
            thousands(u64::from(tokens)),
        )),
        thinks: false,
    })
}

/// A loaded window, with the mismatch warning when `declared` differs (D6).
fn loaded(say: &Say, tokens: u32, source: WindowSource, declared: Option<u32>) -> WindowRead {
    let warning = declared.filter(|c| *c != tokens).map(|c| {
        format!(
            "the loaded window of `{}` on `{}` is {} tokens and models/capabilities.yaml says {}; \
             {} is used",
            say.model,
            say.account,
            thousands(u64::from(tokens)),
            thousands(u64::from(c)),
            thousands(u64::from(tokens)),
        )
    });
    WindowRead::Known(KnownWindow {
        tokens,
        source,
        warning,
        thinks: false,
    })
}

/// Source (4): the declared window, capped, with the warning.
fn capped_declared(say: &Say, declared: u32, why: &str) -> WindowRead {
    let tokens = declared.min(DEFAULT_CONTEXT_WINDOW);
    WindowRead::Known(KnownWindow {
        tokens,
        source: WindowSource::Capabilities,
        warning: Some(format!(
            "the context window of `{}` on `{}` is not known ({why}; models/capabilities.yaml \
             says {}, capped), so it was checked against {} tokens; load the model in the \
             server, then run the step again",
            say.model,
            say.account,
            thousands(u64::from(declared)),
            thousands(u64::from(tokens)),
        )),
        thinks: false,
    })
}

/// One load request for the listed id (D16): `Ok` once the server says the
/// model loaded, else why not in the engine's words (never a body). Story
/// 4.20: Ollama's load asks for `num_ctx` (`size`), its only option.
async fn load(ask: &Ask, id: &str, size: Option<u32>) -> Result<(), String> {
    let lm_studio = ask.server == Server::LmStudio;
    let path = if lm_studio {
        LM_STUDIO_LOAD
    } else {
        OLLAMA_GENERATE
    };
    let per_load = ask.limits.per_load;
    let request = match size {
        Some(num_ctx) => serde_json::json!({ "model": id, "options": { "num_ctx": num_ctx } }),
        None => serde_json::json!({ "model": id }),
    };
    let body = ask.post(path, &request, per_load).await?;
    let value: Value = serde_json::from_slice(&body)
        .map_err(|_| "an answer that is not the server's".to_string())?;
    let done = if lm_studio {
        value.get("status").and_then(Value::as_str) == Some("loaded")
    } else {
        value.get("done").and_then(Value::as_bool) == Some(true)
    };
    if done {
        Ok(())
    } else {
        Err("an answer that does not say it loaded".to_string())
    }
}

/// The listing again, after a load: the model's loaded window in range.
async fn after_load(ask: &Ask, model: &str) -> Option<u32> {
    let LocalHealth::Healthy { models, .. } = discover_at(
        ask.egress.clone(),
        &ask.account,
        ask.endpoint.clone(),
        ask.server,
        ask.limits,
    )
    .await
    else {
        return None;
    };
    models
        .iter()
        .find(|m| m.id == model || m.instance_id.as_deref() == Some(model))
        .filter(|m| m.kind == LocalModelKind::Chat)
        .and_then(smallest_loaded)
}

/// The smallest in-range window of a model's loaded instances (review round
/// 1, S3); `None` when none reports one.
fn smallest_loaded(m: &LocalModel) -> Option<u32> {
    m.loaded_contexts.iter().flatten().copied().min()
}

/// Ollama's maximum for `id` from [`OLLAMA_SHOW`]: its `num_ctx` parameter
/// when present, else `model_info["<general.architecture>.context_length"]`;
/// `None` for any failure or odd answer.
async fn ollama_maximum(ask: &Ask, id: &str) -> Option<u32> {
    maximum_of(&ollama_show(ask, id).await?)
}

/// [`ollama_maximum`] of an [`OLLAMA_SHOW`] answer.
fn maximum_of(value: &Value) -> Option<u32> {
    let num_ctx = num_ctx_of(value);
    if num_ctx.is_some() {
        return num_ctx;
    }
    let info = value.get("model_info")?;
    let architecture = info.get("general.architecture")?.as_str()?;
    window(info.get(format!("{architecture}.context_length").as_str()))
}

/// [`OLLAMA_SHOW`]'s answer for `id`, as JSON; `None` for any failure.
async fn ollama_show(ask: &Ask, id: &str) -> Option<Value> {
    let body = ask
        .post(
            OLLAMA_SHOW,
            &serde_json::json!({ "model": id }),
            ask.limits.per_request,
        )
        .await
        .ok()?;
    serde_json::from_slice(&body).ok()
}

/// Where Ollama itself reports a `local-ollama` model runs (DR-359 (4)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OllamaPlace {
    /// [`OLLAMA_SHOW`] names a `remote_host` or `remote_model`: the model
    /// runs elsewhere, whatever its name.
    Remote,
    /// [`OLLAMA_SHOW`] answered with neither.
    OnThisMac,
    /// [`OLLAMA_SHOW`] could not be read (no answer, an error status, an
    /// answer that is not JSON): counted as off this Mac (fail closed).
    NotRead,
}

/// Where `model` on the reserved `local-ollama` Account runs, as Ollama's
/// [`OLLAMA_SHOW`] reports it: one POST of `{"model": <id>}` on the reserved
/// endpoint, as that Account, with no credential (DR-359 (4)).
pub async fn ollama_place(
    egress: Arc<dyn EgressClient>,
    model: &str,
    limits: Limits,
) -> OllamaPlace {
    let account = am_domain::net::LOCAL_OLLAMA;
    let Some(endpoint) = reserved_local_account(account) else {
        return OllamaPlace::NotRead;
    };
    let ask = Ask {
        egress,
        account: account.to_string(),
        endpoint,
        server: Server::Ollama,
        limits,
    };
    let Some(value) = ollama_show(&ask, model).await else {
        return OllamaPlace::NotRead;
    };
    if !value.is_object() {
        return OllamaPlace::NotRead;
    }
    // A value other than an empty string or null counts as a report of
    // elsewhere (fail closed on an odd answer).
    let names = |key: &str| match value.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(_) => true,
    };
    if names("remote_host") || names("remote_model") {
        OllamaPlace::Remote
    } else {
        OllamaPlace::OnThisMac
    }
}

/// The `num_ctx` an Ollama model's parameters set, in range.
fn num_ctx_of(value: &Value) -> Option<u32> {
    value
        .get("parameters")
        .and_then(Value::as_str)
        .and_then(|p| {
            p.lines().find_map(|line| {
                let mut words = line.split_whitespace();
                (words.next() == Some("num_ctx"))
                    .then(|| words.next())
                    .flatten()
                    .and_then(|n| n.parse::<u64>().ok())
            })
        })
        .filter(|n| (1..=u64::from(MAX_CONTEXT)).contains(n))
        .and_then(|n| u32::try_from(n).ok())
}

impl Ask {
    /// One fixed POST of `path` with the body `request` (`{"model":"<id>"}`,
    /// and an Ollama load's `num_ctx`), as the reserved Account with no
    /// credential: the body of a 2xx within `limit` and the size cap, or why
    /// not in words.
    async fn post(&self, path: &str, request: &Value, limit: Duration) -> Result<Vec<u8>, String> {
        let body = serde_json::to_vec(request)
            .map_err(|_| "a request that could not be built".to_string())?;
        let request = HttpRequest {
            caller: Some(Caller::Account {
                account: self.account.clone(),
                seat: None,
            }),
            ..HttpRequest::post_json(format!("{}{path}", self.endpoint), body)
        };
        let (egress, max_body) = (self.egress.clone(), self.limits.max_body);
        let read = async move {
            let response = egress.send(request).await?;
            if !(200..300).contains(&response.status) {
                return Ok(Read::Status(response.status));
            }
            Ok::<_, EgressError>(match capped(response.body.as_ref(), max_body).await? {
                Some(body) => Read::Body(body),
                None => Read::TooLarge,
            })
        };
        match tokio::time::timeout(limit, read).await {
            Err(_) => Err(format!("no answer within {} s", limit.as_secs_f64())),
            Ok(Err(e)) => Err(egress_words(e)),
            Ok(Ok(Read::Body(body))) => Ok(body),
            Ok(Ok(Read::TooLarge)) => Err(format!("an answer over {}", size_words(max_body))),
            Ok(Ok(Read::Status(status))) => Err(format!("HTTP {status}")),
        }
    }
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
