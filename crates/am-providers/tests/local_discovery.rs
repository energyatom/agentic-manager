//! Story 2.4 (R2, AD-31, AD-12; owner answers Q1-Q5, 2026-11-25; owner
//! change, 2026-11-29): local discovery, `am_providers::local::discover`,
//! on am-testkit's `FakeEgress`, plus two small fakes of the
//! `EgressClient` port defined here: one whose every send fails as a
//! refused connection, and one that never answers. No network.
//!
//! - LM Studio: one `GET http://127.0.0.1:1234/api/v1/models`. Each
//!   entry's `key` is the model id and its `type` is its kind (`llm`,
//!   `embedding` or `decision`). Each entry's
//!   `loaded_instances[].config.context_length` is a loaded window, and
//!   its `max_context_length` is the model's ceiling. The fixtures were
//!   built from LM Studio's documented API (DR-216).
//! - Ollama: `GET http://127.0.0.1:11434/api/tags` (pulled models,
//!   `models[].name`), then, only when that answered,
//!   `GET http://127.0.0.1:11434/api/ps` (loaded models, `models[].name`
//!   and `context_length`). The fixtures were trimmed from the owner's
//!   capture (Q5).
//! - Every request goes as `Caller::Account` of its reserved id, with no
//!   credential, body, query or caller header; no other id is probed.
//! - The answer is untrusted (Q4). Each whole response is limited in time
//!   (3 s) and size (1 MiB). At most 100 models are kept, and the rest are
//!   counted. An id is kept only when it is printable and at most 200
//!   characters; the others are dropped and counted. A context is kept
//!   only in 1..=16,777,216.
//!
//! Decisions these tests make (tester, 2026-11-29; the plan leaves field
//! names and test structure to the build):
//!
//! - `discover(egress: Arc<dyn EgressClient>, account: &str, limits:
//!   Limits) -> LocalHealth`, awaited.
//! - `Limits { per_request: Duration, max_body: usize, max_models: usize,
//!   max_id: usize }`, with `Default`.
//! - `LocalModel::loaded_contexts` is `Vec<Option<u32>>`, one entry for
//!   each loaded instance (the Code Map's `Vec<u32>` cannot say "loaded,
//!   context not reported", which row 8 needs). An Ollama model has one
//!   entry when `/api/ps` lists it, and no `max_context`.
//! - `LocalModelKind` is `Chat` (`llm`, and a pulled Ollama model),
//!   `Embedding` or `Other`. `Other` covers `decision`, any other type and
//!   a missing type: a model that is not for chat (coordinator,
//!   2026-11-29). Review round 2 (V1): a pulled Ollama model whose
//!   `capabilities` list holds `embedding` and not `completion` is
//!   `Embedding`. Every other one is `Chat`, including one with no
//!   `capabilities` and one whose `capabilities` is not a list.
//! - An id is printable when it has no control character and no character
//!   `am_domain::text::is_hidden` names. An entry whose id is not a string
//!   is dropped and counted. Review round 2 (V2): an id holds only
//!   `[A-Za-z0-9._:/@+-]`. An id with any other character (a space, `·`,
//!   a letter outside ASCII) is dropped and counted, so it can never print a
//!   forged model state or open a PEM block.
//! - The cap counts the models kept after the bad ids are dropped, in the
//!   server's order.
//! - An Ollama whose `/api/ps` stalls, refuses or answers oddly after
//!   `/api/tags` answered is unhealthy.
//!
//! Written before `am_providers::local` and `am_domain::local` exist. The
//! round 2 tests (V1, V2, V6) were written before the round 2 fix, and the
//! models are compared by id, kind, windows and ceiling only, so a field
//! the build adds for V4 changes no expectation here.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use am_domain::local::{LocalHealth, LocalModel, LocalModelKind};
use am_domain::net::Caller;
use am_domain::{BoxFuture, EgressClient, EgressError, HttpMethod, HttpRequest, HttpResponse};
use am_providers::local::{Limits, discover};
use am_testkit::{FakeEgress, FakeResponse};
use serde_json::{Value, json};

const LMS: &str = "local-lmstudio";
const OLL: &str = "local-ollama";
const LMS_MODELS: &str = "http://127.0.0.1:1234/api/v1/models";
const OLL_TAGS: &str = "http://127.0.0.1:11434/api/tags";
const OLL_PS: &str = "http://127.0.0.1:11434/api/ps";
const LMS_LOADED: &str = "lmstudio/models_loaded.json";
const LMS_NONE_LOADED: &str = "lmstudio/models_none_loaded.json";
const OLL_TAGS_FIXTURE: &str = "ollama/tags.json";
const OLL_TAGS_EMPTY: &str = "ollama/tags_empty.json";
const OLL_PS_LOADED: &str = "ollama/ps_loaded.json";
const OLL_PS_EMPTY: &str = "ollama/ps_empty.json";
/// Round 2 (V1): `tags.json` plus a derived embedding model.
const OLL_TAGS_EMBEDDING: &str = "ollama/tags_with_embedding.json";
const EMBED: &str = "nomic-embed-text:latest";
/// How reqwest words a connection to a port where nothing listens.
const REFUSED: &str = "error sending request: client error (Connect): tcp connect error: Connection refused (os error 61)";
/// Text a squatter puts in a body: never shown.
const MARKER: &str = "squatter-marker-7f2c";

// ---------------------------------------------------------------- helpers

/// What these tests compare of a model: its id, kind, windows and ceiling.
/// (Round 2: a field the build adds to `LocalModel`, such as the loaded
/// instance a call names (V4), is not compared here; V4 is pinned through
/// `accounts test`.)
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    id: String,
    kind: LocalModelKind,
    loaded_contexts: Vec<Option<u32>>,
    max_context: Option<u32>,
}

fn seen(model: &LocalModel) -> Seen {
    Seen {
        id: model.id.clone(),
        kind: model.kind,
        loaded_contexts: model.loaded_contexts.clone(),
        max_context: model.max_context,
    }
}

/// A [`LocalHealth`] as these tests compare it.
#[derive(Debug, PartialEq)]
enum Shape {
    Healthy {
        models: Vec<Seen>,
        more: usize,
        dropped: usize,
    },
    Unhealthy(String),
}

fn shape(health: &LocalHealth) -> Shape {
    match health {
        LocalHealth::Healthy {
            models,
            more,
            dropped,
        } => Shape::Healthy {
            models: models.iter().map(seen).collect(),
            more: *more,
            dropped: *dropped,
        },
        LocalHealth::Unhealthy { why } => Shape::Unhealthy(why.clone()),
    }
}

fn model(id: &str, kind: LocalModelKind, loaded: &[Option<u32>], max: Option<u32>) -> Seen {
    Seen {
        id: id.into(),
        kind,
        loaded_contexts: loaded.to_vec(),
        max_context: max,
    }
}

fn chat(id: &str, loaded: &[Option<u32>], max: Option<u32>) -> Seen {
    model(id, LocalModelKind::Chat, loaded, max)
}

fn healthy(models: Vec<Seen>) -> Shape {
    Shape::Healthy {
        models,
        more: 0,
        dropped: 0,
    }
}

/// The reason of an unhealthy answer.
fn why(health: &LocalHealth, what: &str) -> String {
    match health {
        LocalHealth::Unhealthy { why } => why.clone(),
        other => panic!("{what}: unhealthy, not {other:?}"),
    }
}

/// The models, more and dropped of a healthy answer.
fn parts(health: &LocalHealth, what: &str) -> (Vec<LocalModel>, usize, usize) {
    match health {
        LocalHealth::Healthy {
            models,
            more,
            dropped,
        } => (models.clone(), *more, *dropped),
        other => panic!("{what}: healthy, not {other:?}"),
    }
}

fn fixture_json(rel: &str) -> Value {
    serde_json::from_slice(&am_testkit::recorded(rel)).unwrap()
}

/// An LM Studio `llm` entry with these loaded windows (JSON values, so a
/// bad one can be written).
fn lm_entry(key: Value, contexts: &[Value], max: Value) -> Value {
    let instances: Vec<Value> = contexts
        .iter()
        .map(|c| json!({"id": "instance", "config": {"context_length": c}}))
        .collect();
    json!({
        "type": "llm",
        "publisher": "example",
        "key": key,
        "display_name": "Example",
        "loaded_instances": instances,
        "max_context_length": max,
        "format": "gguf",
        "capabilities": {"vision": false, "trained_for_tool_use": true}
    })
}

fn models_body(models: Vec<Value>) -> String {
    json!({ "models": models }).to_string()
}

async fn lm(egress: &Arc<FakeEgress>) -> LocalHealth {
    discover(egress.clone(), LMS, Limits::default()).await
}

async fn ollama(egress: &Arc<FakeEgress>) -> LocalHealth {
    discover(egress.clone(), OLL, Limits::default()).await
}

fn urls(requests: &[HttpRequest]) -> Vec<String> {
    requests.iter().map(|r| r.url.clone()).collect()
}

/// An egress client whose every send fails with these network words,
/// recording each request.
struct Failing {
    words: String,
    requests: Mutex<Vec<HttpRequest>>,
}

impl Failing {
    fn new(words: &str) -> Arc<Failing> {
        Arc::new(Failing {
            words: words.into(),
            requests: Mutex::new(Vec::new()),
        })
    }
    fn urls(&self) -> Vec<String> {
        urls(&self.requests.lock().unwrap())
    }
}

impl EgressClient for Failing {
    fn send(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        self.requests.lock().unwrap().push(request);
        let words = self.words.clone();
        Box::pin(async move { Err(EgressError::Network(words)) })
    }
}

/// An egress client whose response head never comes, recording each
/// request.
#[derive(Default)]
struct Silent {
    requests: Mutex<Vec<HttpRequest>>,
}

impl EgressClient for Silent {
    fn send(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        self.requests.lock().unwrap().push(request);
        Box::pin(std::future::pending())
    }
}

/// Short limits for the timing rows.
fn quick() -> Limits {
    Limits {
        per_request: Duration::from_millis(200),
        ..Limits::default()
    }
}

// ------------------------------------------------------------------- rows

/// Row 1, LM Studio: each model's id and kind, each loaded instance's
/// context window and the model's ceiling; one request.
#[tokio::test]
async fn lm_studio_lists_its_models_with_each_loaded_context_window() {
    let egress = FakeEgress::new();
    egress.replay("127.0.0.1:1234/api/v1/models", LMS_LOADED);

    let health = lm(&egress).await;

    assert_eq!(
        shape(&health),
        healthy(vec![
            chat("google/gemma-4-e4b", &[Some(32768)], Some(131072)),
            chat("qwen/qwen3.5-9b", &[], Some(262144)),
            model(
                "text-embedding-bge-small-en-v1.5",
                LocalModelKind::Embedding,
                &[],
                Some(512)
            ),
        ])
    );
    assert_eq!(urls(&egress.requests()), [LMS_MODELS], "one request");

    // Two loaded instances of one model; a decision model with no ceiling;
    // an entry of a type this version does not know, with no
    // `loaded_instances` and no `max_context_length` at all.
    let mut body = fixture_json(LMS_LOADED);
    body["models"][0]["loaded_instances"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "google/gemma-4-e4b:2", "config": {"context_length": 8192}}));
    body["models"][1]["type"] = json!("decision");
    body["models"][1]["max_context_length"] = Value::Null;
    body["models"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "adapter", "key": "example/adapter-1", "format": null}));
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:1234/api/v1/models",
        FakeResponse::json(200, &body.to_string()),
    );

    let health = lm(&egress).await;

    assert_eq!(
        shape(&health),
        healthy(vec![
            chat(
                "google/gemma-4-e4b",
                &[Some(32768), Some(8192)],
                Some(131072)
            ),
            model("qwen/qwen3.5-9b", LocalModelKind::Other, &[], None),
            model(
                "text-embedding-bge-small-en-v1.5",
                LocalModelKind::Embedding,
                &[],
                Some(512)
            ),
            model("example/adapter-1", LocalModelKind::Other, &[], None),
        ])
    );
}

/// Row 4: LM Studio running with no model loaded is healthy, and every
/// downloaded model reads as not loaded.
#[tokio::test]
async fn lm_studio_with_no_model_loaded_is_healthy_with_nothing_loaded() {
    let egress = FakeEgress::new();
    egress.replay("127.0.0.1:1234/api/v1/models", LMS_NONE_LOADED);

    let health = lm(&egress).await;

    assert_eq!(
        shape(&health),
        healthy(vec![
            chat("google/gemma-4-e4b", &[], Some(131072)),
            chat("qwen/qwen3.5-9b", &[], Some(262144)),
            model(
                "text-embedding-bge-small-en-v1.5",
                LocalModelKind::Embedding,
                &[],
                Some(512)
            ),
        ])
    );
    assert_eq!(urls(&egress.requests()), [LMS_MODELS]);
}

/// Rows 1 and 5, Ollama: the pulled models from `/api/tags`, the loaded one
/// with the window `/api/ps` reports (the owner's capture: `qwen3.5:4b`
/// at 32768, DR-007's field seen live); with nothing loaded, each pulled
/// model reads as not loaded. Fields the parser does not read are ignored.
#[tokio::test]
async fn ollama_lists_pulled_models_and_reads_the_running_context_length() {
    let egress = FakeEgress::new();
    egress.replay("127.0.0.1:11434/api/tags", OLL_TAGS_FIXTURE);
    egress.replay("127.0.0.1:11434/api/ps", OLL_PS_LOADED);

    let health = ollama(&egress).await;

    assert_eq!(
        shape(&health),
        healthy(vec![
            chat("qwen3.5:4b", &[Some(32768)], None),
            chat("qwen3.8:27b", &[], None),
        ])
    );
    assert_eq!(
        urls(&egress.requests()),
        [OLL_TAGS, OLL_PS],
        "/api/tags, then /api/ps"
    );

    let egress = FakeEgress::new();
    egress.replay("127.0.0.1:11434/api/tags", OLL_TAGS_FIXTURE);
    egress.replay("127.0.0.1:11434/api/ps", OLL_PS_EMPTY);

    let health = ollama(&egress).await;

    assert_eq!(
        shape(&health),
        healthy(vec![
            chat("qwen3.5:4b", &[], None),
            chat("qwen3.8:27b", &[], None)
        ])
    );

    // The fields the capture had and the fixtures dropped (Q5) are read
    // past: the same answer.
    let mut tags = fixture_json(OLL_TAGS_FIXTURE);
    let mut ps = fixture_json(OLL_PS_LOADED);
    for entry in tags["models"].as_array_mut().unwrap() {
        entry["size"] = json!(3973305013_u64);
        entry["details"] = json!({"format": "safetensors", "families": null});
    }
    ps["models"][0]["size_vram"] = json!(4022310432_u64);
    ps["models"][0]["runner"] = json!("mlx");
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:11434/api/tags",
        FakeResponse::json(200, &tags.to_string()),
    );
    egress.respond(
        "127.0.0.1:11434/api/ps",
        FakeResponse::json(200, &ps.to_string()),
    );

    assert_eq!(
        shape(&ollama(&egress).await),
        healthy(vec![
            chat("qwen3.5:4b", &[Some(32768)], None),
            chat("qwen3.8:27b", &[], None),
        ])
    );
}

/// Row 5: with nothing pulled, Ollama is healthy with no model, and
/// `/api/ps` is not sent; it is not sent either when `/api/tags` did not
/// answer.
#[tokio::test]
async fn ollama_with_no_model_pulled_says_so_and_sends_no_second_request() {
    let egress = FakeEgress::new();
    egress.replay("127.0.0.1:11434/api/tags", OLL_TAGS_EMPTY);
    egress.replay("127.0.0.1:11434/api/ps", OLL_PS_LOADED);

    assert_eq!(shape(&ollama(&egress).await), healthy(Vec::new()));
    assert_eq!(urls(&egress.requests()), [OLL_TAGS], "no /api/ps");

    let refused = Failing::new(REFUSED);
    let health = discover(refused.clone(), OLL, Limits::default()).await;
    why(&health, "refused");
    assert_eq!(refused.urls(), [OLL_TAGS], "refused: no /api/ps");

    let egress = FakeEgress::new();
    egress.respond("127.0.0.1:11434/api/tags", FakeResponse::json(404, MARKER));
    egress.replay("127.0.0.1:11434/api/ps", OLL_PS_LOADED);
    why(&ollama(&egress).await, "404");
    assert_eq!(urls(&egress.requests()), [OLL_TAGS], "404: no /api/ps");
}

/// Row 6 (Q1): only the fixed GETs, each as its reserved Account, with no
/// credential, body, query or caller header; any other id is probed
/// nowhere.
#[tokio::test]
async fn discovery_sends_only_its_fixed_gets_with_no_credential_body_or_query() {
    let egress = FakeEgress::new();
    egress.replay("127.0.0.1:1234/api/v1/models", LMS_LOADED);
    egress.replay("127.0.0.1:11434/api/tags", OLL_TAGS_FIXTURE);
    egress.replay("127.0.0.1:11434/api/ps", OLL_PS_LOADED);

    let (lms, oll) = tokio::join!(lm(&egress), ollama(&egress));
    parts(&lms, LMS);
    parts(&oll, OLL);

    let requests = egress.requests();
    let mut sent: Vec<String> = urls(&requests);
    sent.sort();
    assert_eq!(sent, [OLL_PS, OLL_TAGS, LMS_MODELS], "exactly these three");
    let tags_at = requests.iter().position(|r| r.url == OLL_TAGS).unwrap();
    let ps_at = requests.iter().position(|r| r.url == OLL_PS).unwrap();
    assert!(tags_at < ps_at, "/api/ps only after /api/tags");
    for r in &requests {
        let id = if r.url.contains(":1234/") { LMS } else { OLL };
        assert_eq!(r.method, HttpMethod::Get, "{}", r.url);
        assert_eq!(
            r.caller,
            Some(Caller::Account {
                account: id.into(),
                seat: None
            }),
            "{}: as its reserved Account",
            r.url
        );
        assert_eq!(r.auth, None, "{}: no credential reference", r.url);
        assert!(r.body.is_empty(), "{}: no body", r.url);
        assert!(
            !r.url.contains('?') && !r.url.contains('#'),
            "{}: no query",
            r.url
        );
        for (name, value) in &r.headers {
            let name = name.to_ascii_lowercase();
            assert!(
                ![
                    "authorization",
                    "proxy-authorization",
                    "x-api-key",
                    "cookie"
                ]
                .contains(&name.as_str()),
                "{}: no credential header: {name}",
                r.url
            );
            assert!(
                !value.contains(id),
                "{}: no header names the caller: {name}: {value}",
                r.url
            );
        }
    }

    // Any other id: nothing is sent, wherever its Account would be.
    for other in [
        "router",
        "llama",
        "",
        "local-lmstudio2",
        "LOCAL-OLLAMA",
        "anthropic",
    ] {
        let egress = FakeEgress::new();
        egress.replay("127.0.0.1", LMS_LOADED);
        let health = discover(egress.clone(), other, Limits::default()).await;
        why(&health, other);
        assert!(
            egress.requests().is_empty(),
            "{other:?}: nothing probed: {:?}",
            urls(&egress.requests())
        );
    }
}

/// Rows 2 and 8: a refused connection, a head that never comes, a body
/// that never ends and a body that trickles past the limit each read as
/// not answering, within the limit.
#[tokio::test]
async fn a_refused_connection_or_a_late_answer_is_not_answering() {
    for id in [LMS, OLL] {
        let refused = Failing::new(REFUSED);
        let words = why(&discover(refused.clone(), id, Limits::default()).await, id);
        assert!(words.contains("not answering"), "{id}: {words}");
        assert!(
            words.to_lowercase().contains("connection refused"),
            "{id}: names the cause: {words}"
        );
        assert_eq!(refused.urls().len(), 1, "{id}: one request");

        let silent = Arc::new(Silent::default());
        let started = Instant::now();
        let words = why(&discover(silent.clone(), id, quick()).await, id);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{id}: given up at the limit, not {:?}",
            started.elapsed()
        );
        assert!(
            words.contains("not answering within"),
            "{id}: a head that never comes: {words}"
        );
        assert_eq!(silent.requests.lock().unwrap().len(), 1, "{id}");
    }

    // A body that never ends.
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:1234/api/v1/models",
        FakeResponse::json(200, "{\"models\": [").hanging(),
    );
    let started = Instant::now();
    let words = why(&discover(egress.clone(), LMS, quick()).await, "hanging");
    assert!(started.elapsed() < Duration::from_secs(2), "hanging");
    assert!(words.contains("not answering within"), "hanging: {words}");

    // A body that trickles in, each chunk in time, the whole too late:
    // the limit is for the whole response.
    let body = am_testkit::recorded(LMS_LOADED);
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:1234/api/v1/models",
        FakeResponse {
            status: 200,
            headers: vec![("content-type".into(), "application/json".into())],
            chunks: body
                .chunks(body.len() / 10 + 1)
                .map(<[u8]>::to_vec)
                .collect(),
            chunk_delay: Duration::from_millis(100),
            hang_after: false,
        },
    );
    let limits = Limits {
        per_request: Duration::from_millis(350),
        ..Limits::default()
    };
    let started = Instant::now();
    let words = why(&discover(egress.clone(), LMS, limits).await, "trickle");
    assert!(started.elapsed() < Duration::from_secs(2), "trickle");
    assert!(words.contains("not answering within"), "trickle: {words}");

    // Ollama: `/api/tags` answered, `/api/ps` never ends.
    let egress = FakeEgress::new();
    egress.replay("127.0.0.1:11434/api/tags", OLL_TAGS_FIXTURE);
    egress.respond(
        "127.0.0.1:11434/api/ps",
        FakeResponse::json(200, "{").hanging(),
    );
    let started = Instant::now();
    let words = why(&discover(egress.clone(), OLL, quick()).await, "ps");
    assert!(started.elapsed() < Duration::from_secs(2), "ps");
    assert!(words.contains("not answering within"), "ps: {words}");
}

/// Row 7 (Q4): a port that answers, but not as the server's model list,
/// is unhealthy in words naming the address and the status; for 401 or
/// 403 the words say that a token is asked for and the local Accounts
/// send no credential. Nothing of the body is shown.
#[tokio::test]
async fn an_answer_that_is_not_the_servers_model_list_is_unhealthy() {
    let html = format!("<html><body>{MARKER}</body></html>");
    let cases: Vec<(&str, FakeResponse, Option<&str>)> = vec![
        (
            "404",
            FakeResponse::json(404, &format!("Unexpected endpoint {MARKER}")),
            Some("(HTTP 404)"),
        ),
        (
            "401",
            FakeResponse::json(401, &format!("{{\"error\": \"{MARKER}\"}}")),
            Some("(HTTP 401)"),
        ),
        (
            "403",
            FakeResponse::json(403, &format!("{{\"error\": \"{MARKER}\"}}")),
            Some("(HTTP 403)"),
        ),
        ("500", FakeResponse::json(500, MARKER), Some("(HTTP 500)")),
        (
            "html",
            FakeResponse {
                headers: vec![("content-type".into(), "text/html".into())],
                ..FakeResponse::json(200, &html)
            },
            None,
        ),
        (
            "another list's shape",
            FakeResponse::json(
                200,
                &format!("{{\"object\": \"list\", \"data\": [{{\"id\": \"{MARKER}\"}}]}}"),
            ),
            None,
        ),
        (
            "models not a list",
            FakeResponse::json(200, &format!("{{\"models\": \"{MARKER}\"}}")),
            None,
        ),
        ("a bare list", FakeResponse::json(200, "[]"), None),
        ("null", FakeResponse::json(200, "null"), None),
        (
            "cut short",
            FakeResponse::json(200, &format!("{{\"models\": [{{\"key\": \"{MARKER}")),
            None,
        ),
    ];
    for (what, response, status) in cases {
        for (id, path, address, server) in [
            (
                LMS,
                "127.0.0.1:1234/api/v1/models",
                "127.0.0.1:1234",
                "LM Studio's",
            ),
            (
                OLL,
                "127.0.0.1:11434/api/tags",
                "127.0.0.1:11434",
                "Ollama's",
            ),
        ] {
            let egress = FakeEgress::new();
            egress.respond(path, response.clone());
            let words = why(
                &discover(egress.clone(), id, Limits::default()).await,
                &format!("{id} {what}"),
            );
            let expect = format!("something answers on {address}, but not as {server} model list");
            assert!(words.contains(&expect), "{id} {what}: {words}");
            if let Some(status) = status {
                assert!(words.contains(status), "{id} {what}: {words}");
            }
            if matches!(what, "401" | "403") {
                assert!(
                    words.contains("token") && words.contains("send no credential"),
                    "{id} {what}: a token is asked for, and none is sent: {words}"
                );
            }
            assert!(!words.contains(MARKER), "{id} {what}: no body: {words}");
            assert!(!words.contains("squatter"), "{id} {what}: {words}");
        }
    }

    // Ollama's `/api/ps` in another shape, after `/api/tags` answered.
    let egress = FakeEgress::new();
    egress.replay("127.0.0.1:11434/api/tags", OLL_TAGS_FIXTURE);
    egress.respond(
        "127.0.0.1:11434/api/ps",
        FakeResponse::json(200, &format!("{{\"data\": \"{MARKER}\"}}")),
    );
    let words = why(&ollama(&egress).await, "ps shape");
    assert!(
        words.contains("something answers on 127.0.0.1:11434"),
        "ps shape: {words}"
    );
    assert!(!words.contains(MARKER), "ps shape: {words}");
}

/// Row 8 (Q4): the size cap (1 MiB), the model cap (100, the rest
/// counted), unprintable or long ids dropped and counted, and context
/// values only in range.
#[tokio::test]
async fn discovery_caps_size_and_count_and_drops_unprintable_ids() {
    let defaults = Limits::default();
    assert_eq!(defaults.per_request, Duration::from_secs(3));
    assert_eq!(defaults.max_body, 1 << 20);
    assert_eq!(defaults.max_models, 100);
    assert_eq!(defaults.max_id, 200);

    // A body over 1 MiB is cut there; one of exactly 1 MiB is read.
    let head = b"{\"models\": [".to_vec();
    let mut chunks = vec![head];
    chunks.extend((0..32).map(|_| vec![b' '; 64 * 1024]));
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:1234/api/v1/models",
        FakeResponse {
            status: 200,
            headers: vec![("content-type".into(), "application/json".into())],
            chunks,
            chunk_delay: Duration::ZERO,
            hang_after: false,
        },
    );
    let words = why(&lm(&egress).await, "over 1 MiB");
    assert!(words.contains("its answer is over 1 MiB"), "{words}");
    let mut cut = false;
    for _ in 0..200 {
        if egress.body_dropped() {
            cut = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(cut, "the rest of the body is not read");

    let mut exact = am_testkit::recorded(LMS_LOADED);
    exact.resize(1 << 20, b' ');
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:1234/api/v1/models",
        FakeResponse::json(200, std::str::from_utf8(&exact).unwrap()),
    );
    let (models, _, _) = parts(&lm(&egress).await, "exactly 1 MiB");
    assert_eq!(models.len(), 3, "exactly 1 MiB is read");

    // 150 models, 3 of them with bad ids: 100 kept in order, 47 more, 3
    // dropped.
    let mut entries: Vec<Value> = (0..147)
        .map(|n| lm_entry(json!(format!("example/model-{n:03}")), &[], json!(4096)))
        .collect();
    entries.insert(10, lm_entry(json!("bad\u{1b}[2Kid"), &[], json!(4096)));
    entries.insert(
        60,
        lm_entry(json!("two\nagentic: forged"), &[], json!(4096)),
    );
    entries.push(lm_entry(json!("a".repeat(201)), &[], json!(4096)));
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:1234/api/v1/models",
        FakeResponse::json(200, &models_body(entries)),
    );
    let (models, more, dropped) = parts(&lm(&egress).await, "150");
    assert_eq!(models.len(), 100, "at most 100 kept");
    assert_eq!(
        models.iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
        (0..100)
            .map(|n| format!("example/model-{n:03}"))
            .collect::<Vec<_>>(),
        "the first 100 good ones, in the server's order"
    );
    assert_eq!((more, dropped), (47, 3));

    // Each kind of bad id is dropped and counted; 200 characters is kept.
    let bad_ids = [
        json!("esc\u{1b}[2Kid"),
        json!("two\nagentic: forged"),
        json!("tab\tid"),
        json!("bell\u{7}id"),
        json!("rtl\u{202e}di"),
        json!("zero\u{200b}width"),
        json!("a".repeat(201)),
        json!(""),
        json!(42),
        Value::Null,
    ];
    let mut entries: Vec<Value> = bad_ids
        .iter()
        .map(|id| lm_entry(id.clone(), &[], json!(4096)))
        .collect();
    entries.push(json!({"type": "llm", "loaded_instances": []}));
    entries.push(lm_entry(json!("a".repeat(200)), &[], json!(4096)));
    entries.push(lm_entry(json!("ok/model"), &[], json!(4096)));
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:1234/api/v1/models",
        FakeResponse::json(200, &models_body(entries)),
    );
    let (models, more, dropped) = parts(&lm(&egress).await, "bad ids");
    assert_eq!(
        models.iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
        ["a".repeat(200), "ok/model".to_string()]
    );
    assert_eq!((more, dropped), (0, 11), "every bad id counted");

    // Contexts: only 1..=16,777,216, whole numbers; each loaded instance is
    // still counted when its window is not reported.
    let contexts = [
        json!(0),
        json!(-1),
        json!(1_000_000_000_000_u64),
        json!("32768"),
        json!(16_777_217),
        json!(4096.5),
        Value::Null,
        json!(1),
        json!(16_777_216),
    ];
    let mut entry = lm_entry(json!("ok/model"), &contexts, json!(0));
    entry["loaded_instances"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "no-config"}));
    let ceilings = [
        (json!(0), None),
        (json!("131072"), None),
        (json!(16_777_217), None),
        (json!(16_777_216), Some(16_777_216)),
    ];
    let mut entries = vec![entry];
    for (n, (ceiling, _)) in ceilings.iter().enumerate() {
        entries.push(lm_entry(
            json!(format!("ceiling/{n}")),
            &[],
            ceiling.clone(),
        ));
    }
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:1234/api/v1/models",
        FakeResponse::json(200, &models_body(entries)),
    );
    let (models, _, dropped) = parts(&lm(&egress).await, "contexts");
    assert_eq!(dropped, 0);
    assert_eq!(
        seen(&models[0]),
        chat(
            "ok/model",
            &[
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(1),
                Some(16_777_216),
                None
            ],
            None
        ),
        "bad windows are not reported; every instance is counted"
    );
    for (n, (_, want)) in ceilings.iter().enumerate() {
        assert_eq!(models[n + 1].max_context, *want, "ceiling {n}");
    }

    // Ollama: the same id rules and window range, and the same cap.
    let mut tags: Vec<Value> = (0..150)
        .map(|n| json!({"name": format!("example-{n:03}:1b"), "model": format!("example-{n:03}:1b")}))
        .collect();
    tags.insert(5, json!({"name": "two\nagentic: forged", "model": "x"}));
    let ps = json!({"models": [
        {"name": "example-000:1b", "model": "example-000:1b", "context_length": 0},
        {"name": "example-001:1b", "model": "example-001:1b", "context_length": "8192"},
        {"name": "example-002:1b", "model": "example-002:1b", "context_length": 8192}
    ]});
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:11434/api/tags",
        FakeResponse::json(200, &models_body(tags)),
    );
    egress.respond(
        "127.0.0.1:11434/api/ps",
        FakeResponse::json(200, &ps.to_string()),
    );
    let (models, more, dropped) = parts(&ollama(&egress).await, "ollama caps");
    assert_eq!((models.len(), more, dropped), (100, 50, 1));
    assert_eq!(seen(&models[0]), chat("example-000:1b", &[None], None));
    assert_eq!(seen(&models[1]), chat("example-001:1b", &[None], None));
    assert_eq!(
        seen(&models[2]),
        chat("example-002:1b", &[Some(8192)], None)
    );
    assert_eq!(seen(&models[3]), chat("example-003:1b", &[], None));
}

// ------------------------------------------------------- review round 2

/// V1 (review round 2, C1): a pulled Ollama model whose `capabilities` list
/// holds `embedding` and not `completion` is an embedding model. Every
/// other entry is a chat model: the captured ones (`completion`, `vision`,
/// `thinking`, `tools`), one with no `capabilities`, one whose
/// `capabilities` is not a list, and one that holds both.
#[tokio::test]
async fn ollama_reads_an_embedding_model_from_its_capabilities() {
    let egress = FakeEgress::new();
    egress.replay("127.0.0.1:11434/api/tags", OLL_TAGS_EMBEDDING);
    egress.replay("127.0.0.1:11434/api/ps", OLL_PS_LOADED);

    assert_eq!(
        shape(&ollama(&egress).await),
        healthy(vec![
            chat("qwen3.5:4b", &[Some(32768)], None),
            chat("qwen3.8:27b", &[], None),
            model(EMBED, LocalModelKind::Embedding, &[], None),
        ]),
        "the derived embedding model, by its capabilities"
    );

    let tags = json!({"models": [
        {"name": "embed-only:1", "capabilities": ["embedding"]},
        {"name": "both:1", "capabilities": ["embedding", "completion"]},
        {"name": "none-listed:1"},
        {"name": "not-a-list:1", "capabilities": "embedding"},
        {"name": "vision-only:1", "capabilities": ["vision"]},
        {"name": "empty-list:1", "capabilities": []}
    ]});
    let ps = json!({"models": [
        {"name": "embed-only:1", "model": "embed-only:1", "context_length": 2048}
    ]});
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:11434/api/tags",
        FakeResponse::json(200, &tags.to_string()),
    );
    egress.respond(
        "127.0.0.1:11434/api/ps",
        FakeResponse::json(200, &ps.to_string()),
    );

    assert_eq!(
        shape(&ollama(&egress).await),
        healthy(vec![
            model(
                "embed-only:1",
                LocalModelKind::Embedding,
                &[Some(2048)],
                None
            ),
            chat("both:1", &[], None),
            chat("none-listed:1", &[], None),
            chat("not-a-list:1", &[], None),
            chat("vision-only:1", &[], None),
            chat("empty-list:1", &[], None),
        ])
    );
}

/// V2 (review round 2, S2): an id holds only `[A-Za-z0-9._:/@+-]`. An id
/// with a space, a `·`, display-shaped text, a PEM header or a letter
/// outside ASCII is dropped and counted, on both servers.
/// `hf.co/org/model:Q4_K_M`, `google/gemma-4-e4b` and every allowed
/// character are kept.
#[tokio::test]
async fn ids_outside_the_id_characters_are_dropped_and_counted() {
    let dropped_ids = [
        "two words",
        "dot\u{b7}middle",
        "x  loaded \u{b7} context 999999 (at most 999999)",
        "-----BEGIN OPENSSH PRIVATE KEY-----",
        "caf\u{e9}",
        "semi;colon",
        "quote\"d",
        "back\\slash",
    ];
    let kept = [
        "hf.co/org/model:Q4_K_M",
        "google/gemma-4-e4b",
        "Az09._:/@+-",
    ];

    let mut entries: Vec<Value> = dropped_ids
        .iter()
        .map(|id| lm_entry(json!(id), &[], json!(4096)))
        .collect();
    entries.extend(kept.iter().map(|id| lm_entry(json!(id), &[], json!(4096))));
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:1234/api/v1/models",
        FakeResponse::json(200, &models_body(entries)),
    );
    let (models, more, dropped) = parts(&lm(&egress).await, "LM Studio ids");
    assert_eq!(
        models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        kept,
        "only the ids in the id characters"
    );
    assert_eq!((more, dropped), (0, dropped_ids.len()), "each one counted");

    let mut tags: Vec<Value> = dropped_ids
        .iter()
        .map(|id| json!({"name": id, "model": id}))
        .collect();
    tags.extend(kept.iter().map(|id| json!({"name": id, "model": id})));
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:11434/api/tags",
        FakeResponse::json(200, &models_body(tags)),
    );
    egress.replay("127.0.0.1:11434/api/ps", OLL_PS_EMPTY);
    let (models, more, dropped) = parts(&ollama(&egress).await, "Ollama ids");
    assert_eq!(
        models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        kept,
        "only the ids in the id characters"
    );
    assert_eq!((more, dropped), (0, dropped_ids.len()), "each one counted");
}

/// V6 (review round 2, C5): `/api/tags` answering 200 with only invalid
/// ids sends no `/api/ps`; Ollama is healthy with nothing kept and every
/// entry counted.
#[tokio::test]
async fn ollama_tags_with_only_invalid_ids_sends_no_second_request() {
    let tags = json!({"models": [
        {"name": ""},
        {"name": 42},
        {"name": null},
        {"model": "no-name:1"},
        {"name": "esc\u{1b}[2Kid"},
        {"name": "two\nlines"},
        {"name": "a".repeat(201)}
    ]});
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:11434/api/tags",
        FakeResponse::json(200, &tags.to_string()),
    );
    egress.replay("127.0.0.1:11434/api/ps", OLL_PS_LOADED);

    let health = ollama(&egress).await;

    assert_eq!(
        shape(&health),
        Shape::Healthy {
            models: Vec::new(),
            more: 0,
            dropped: 7
        }
    );
    assert_eq!(urls(&egress.requests()), [OLL_TAGS], "no /api/ps");
}

// ---------------------------------------------------------------- story 2.6

/// A model's capability facts as discovery read them: tools, thinks, vision.
fn facts(models: &[LocalModel], id: &str) -> (Option<bool>, Option<bool>, Option<bool>) {
    let m = models
        .iter()
        .find(|m| m.id == id)
        .unwrap_or_else(|| panic!("no model {id} in {models:?}"));
    (m.tools, m.thinks, m.vision)
}

/// Story 2.6 (rows 6, 7; Code Map `local.rs`): discovery reads what a model
/// can do, for the tools warning and the thinking note. Ollama: from
/// `models[].capabilities` (`tools`, `thinking`, `vision`); with a list, a
/// capability not in it is `Some(false)`; with no list (or not a list),
/// each is `None`. LM Studio: `capabilities.trained_for_tool_use`,
/// `.reasoning` and `.vision`, each `Some` only when it is a JSON boolean.
#[tokio::test]
async fn discovery_reads_tools_thinking_and_vision() {
    // The owner's capture: both models think, use tools and see.
    let egress = FakeEgress::new();
    egress.replay("127.0.0.1:11434/api/tags", OLL_TAGS_FIXTURE);
    egress.replay("127.0.0.1:11434/api/ps", OLL_PS_LOADED);
    let (models, _, _) = parts(&ollama(&egress).await, "the owner's tags");
    for id in ["qwen3.5:4b", "qwen3.8:27b"] {
        assert_eq!(
            facts(&models, id),
            (Some(true), Some(true), Some(true)),
            "{id}"
        );
    }

    let tags = json!({"models": [
        {"name": "no-tools:1", "capabilities": ["completion", "thinking"]},
        {"name": "plain:1", "capabilities": ["completion"]},
        {"name": "none-listed:1"},
        {"name": "not-a-list:1", "capabilities": "tools"}
    ]});
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:11434/api/tags",
        FakeResponse::json(200, &tags.to_string()),
    );
    egress.respond(
        "127.0.0.1:11434/api/ps",
        FakeResponse::json(200, r#"{"models":[]}"#),
    );
    let (models, _, _) = parts(&ollama(&egress).await, "inline tags");
    assert_eq!(
        facts(&models, "no-tools:1"),
        (Some(false), Some(true), Some(false))
    );
    assert_eq!(
        facts(&models, "plain:1"),
        (Some(false), Some(false), Some(false))
    );
    assert_eq!(facts(&models, "none-listed:1"), (None, None, None));
    assert_eq!(facts(&models, "not-a-list:1"), (None, None, None));

    // LM Studio's `capabilities` object (docs-built, DR-216).
    let mut thinker = lm_entry(json!("thinker"), &[json!(8192)], json!(32768));
    thinker["capabilities"] =
        json!({"trained_for_tool_use": false, "reasoning": true, "vision": false});
    let mut odd = lm_entry(json!("odd"), &[], json!(4096));
    odd["capabilities"] = json!({"trained_for_tool_use": "yes", "reasoning": 1, "vision": null});
    let mut bare = lm_entry(json!("bare"), &[], json!(4096));
    bare.as_object_mut().unwrap().remove("capabilities");
    let tooled = lm_entry(json!("tooled"), &[], json!(4096));
    let egress = FakeEgress::new();
    egress.respond(
        "127.0.0.1:1234/api/v1/models",
        FakeResponse::json(200, &models_body(vec![thinker, odd, bare, tooled])),
    );
    let (models, _, _) = parts(&lm(&egress).await, "LM Studio");
    assert_eq!(
        facts(&models, "thinker"),
        (Some(false), Some(true), Some(false))
    );
    assert_eq!(facts(&models, "odd"), (None, None, None), "not booleans");
    assert_eq!(facts(&models, "bare"), (None, None, None), "no object");
    // `lm_entry`'s default: vision false, tools true, no `reasoning` key.
    assert_eq!(facts(&models, "tooled"), (Some(true), None, Some(false)));
}
