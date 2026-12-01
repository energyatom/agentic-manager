//! Epic 3 story 10 (R1, R10; AD-27, AD-31; owner answers Q2 and Q4 and the
//! second round, 2026-12-01): the context-window chain a run reads before
//! each try on a reserved local Account, `am_providers::local::
//! context_window`, on am-testkit's `FakeEgress` and the recorded fixtures.
//!
//! The chain (plan D12):
//! 1. **loaded**: the model's loaded window (2.4's discovery);
//! 2. **loaded on demand**: not loaded, so the server is asked to load it
//!    (LM Studio `POST /api/v1/models/load` with exactly `{"model":…}`;
//!    Ollama `POST /api/generate` with exactly `{"model":…}`, the
//!    documented empty-prompt load; no context length, no keep_alive, no
//!    option), then the listing is read again and the actual loaded window
//!    used;
//! 3. **provider, capped**: the load is impossible (an error status, the
//!    load limit passing, a network error, an odd answer, or still not
//!    loaded after it): the provider's per-model maximum capped at 4,096,
//!    with the warning;
//! 4. **capabilities, capped**: no provider maximum: the `declared`
//!    `models/capabilities.yaml` `context_window`, capped at 4,096, with the
//!    warning;
//! 5. **default**: 4,096 with the warning.
//!
//! Refused only per Q4: the server does not answer at all and nothing is
//! declared. Only a real loaded window is ever above 4,096.
//!
//! The API these tests pin (the plan's Code Map):
//!
//! ```text
//! am_domain::local::{DEFAULT_CONTEXT_WINDOW, WindowSource, KnownWindow, WindowRead}
//! am_providers::local::{context_window, LM_STUDIO_LOAD, OLLAMA_GENERATE, OLLAMA_SHOW}
//! am_providers::local::Limits { per_load: Duration, .. }   // default 120 s
//! context_window(egress: Arc<dyn EgressClient>, account: &str, model: &str,
//!     declared: Option<u32>, limits: Limits) -> WindowRead
//! ```
//!
//! No network. Written before the chain exists (tester, 2026-12-01; second
//! round the same day).
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_domain::local::{DEFAULT_CONTEXT_WINDOW, KnownWindow, WindowRead, WindowSource};
use am_domain::net::Caller;
use am_domain::{BoxFuture, EgressClient, EgressError, HttpMethod, HttpRequest, HttpResponse};
use am_providers::local::{LM_STUDIO_LOAD, Limits, OLLAMA_GENERATE, OLLAMA_SHOW, context_window};
use am_testkit::{FakeEgress, FakeResponse};
use serde_json::{Value, json};

const LMS: &str = "local-lmstudio";
const OLL: &str = "local-ollama";
const LMS_MODELS: &str = "http://127.0.0.1:1234/api/v1/models";
const LMS_LOAD: &str = "http://127.0.0.1:1234/api/v1/models/load";
const OLL_TAGS: &str = "http://127.0.0.1:11434/api/tags";
const OLL_PS: &str = "http://127.0.0.1:11434/api/ps";
const OLL_SHOW: &str = "http://127.0.0.1:11434/api/show";
const OLL_GENERATE: &str = "http://127.0.0.1:11434/api/generate";
/// Loaded at 32768 (ceiling 131072).
const GEMMA: &str = "google/gemma-4-e4b";
/// Not loaded, ceiling 262144; loaded on demand at 8192.
const QWEN_LMS: &str = "qwen/qwen3.5-9b";
/// Ollama's pulled model; loaded at 32768 in `ps_loaded.json`.
const QWEN_OLL: &str = "qwen3.5:4b";

// ------------------------------------------------------------------ egress

/// Two recorded server states: `before` answers until a load request is
/// answered 2xx, `after` from then on (the server once the model loaded).
/// Every request is recorded in order.
struct Phased {
    before: Arc<FakeEgress>,
    after: Arc<FakeEgress>,
    loaded: Arc<AtomicBool>,
    seen: Mutex<Vec<HttpRequest>>,
}

impl Phased {
    fn new(before: Arc<FakeEgress>, after: Arc<FakeEgress>) -> Arc<Phased> {
        Arc::new(Phased {
            before,
            after,
            loaded: Arc::new(AtomicBool::new(false)),
            seen: Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.seen.lock().unwrap().clone()
    }
}

impl EgressClient for Phased {
    fn send(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        self.seen.lock().unwrap().push(request.clone());
        let is_load = request.url == LMS_LOAD || request.url == OLL_GENERATE;
        let to = if self.loaded.load(Ordering::SeqCst) {
            self.after.clone()
        } else {
            self.before.clone()
        };
        let loaded = self.loaded.clone();
        Box::pin(async move {
            let answer = to.send(request).await;
            if is_load && matches!(&answer, Ok(r) if (200..300).contains(&r.status)) {
                loaded.store(true, Ordering::SeqCst);
            }
            answer
        })
    }
}

async fn read_on(
    egress: Arc<dyn EgressClient>,
    account: &str,
    model: &str,
    declared: Option<u32>,
) -> WindowRead {
    context_window(egress, account, model, declared, Limits::default()).await
}

async fn read(
    egress: &Arc<FakeEgress>,
    account: &str,
    model: &str,
    declared: Option<u32>,
) -> WindowRead {
    read_on(
        egress.clone() as Arc<dyn EgressClient>,
        account,
        model,
        declared,
    )
    .await
}

fn known(read: &WindowRead, what: &str) -> KnownWindow {
    match read {
        WindowRead::Known(k) => k.clone(),
        other => panic!("{what}: a known window, not {other:?}"),
    }
}

/// LM Studio listing `fixture`; a load answered `load` (none: no route, a
/// refused connection).
fn lm_studio(fixture: &str, load: Option<FakeResponse>) -> Arc<FakeEgress> {
    let egress = FakeEgress::new();
    // The load path first: `respond` matches by substring, in order.
    if let Some(load) = load {
        egress.respond(LMS_LOAD, load);
    }
    egress.replay(LMS_MODELS, fixture);
    egress
}

/// Ollama with `tags.json`, the `/api/ps` fixture, the load answer and the
/// `/api/show` fixture, each when given.
fn ollama(ps: &str, load: Option<FakeResponse>, show: Option<&str>) -> Arc<FakeEgress> {
    let egress = FakeEgress::new();
    egress.replay(OLL_TAGS, "ollama/tags.json");
    egress.replay(OLL_PS, ps);
    if let Some(load) = load {
        egress.respond(OLL_GENERATE, load);
    }
    if let Some(show) = show {
        egress.replay(OLL_SHOW, show);
    }
    egress
}

fn recorded(status: u16, rel: &str) -> FakeResponse {
    FakeResponse::json(
        status,
        std::str::from_utf8(&am_testkit::recorded(rel)).unwrap(),
    )
}

fn line(r: &HttpRequest) -> String {
    let m = match r.method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        _ => "OTHER",
    };
    format!("{m} {}", r.url)
}

fn lines(requests: &[HttpRequest]) -> Vec<String> {
    requests.iter().map(line).collect()
}

/// Every request is the reserved Account's own, to its pinned endpoint,
/// with no credential, no query and no authorization header; every body
/// is empty or exactly `{"model": <model>}` (row 34).
fn assert_reserved_and_bare(requests: &[HttpRequest], account: &str, model: &str) {
    let host = if account == LMS {
        "http://127.0.0.1:1234/"
    } else {
        "http://127.0.0.1:11434/"
    };
    for r in requests {
        assert!(r.url.starts_with(host), "{}", line(r));
        assert!(
            matches!(&r.caller, Some(Caller::Account { account: a, .. }) if a == account),
            "{}: as its reserved Account",
            line(r)
        );
        assert!(r.auth.is_none(), "no credential: {}", line(r));
        assert!(!r.url.contains('?'), "no query: {}", line(r));
        assert!(
            !r.headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("authorization")),
            "{}",
            line(r)
        );
        if !r.body.is_empty() {
            let body: Value = serde_json::from_slice(&r.body).unwrap();
            assert_eq!(
                body,
                json!({ "model": model }),
                "{}: only the model",
                line(r)
            );
        }
    }
}

/// A capped or default window's warning (D13): one line naming the model,
/// the Account, 4,096 and "not known".
fn assert_warned(k: &KnownWindow, model: &str, account: &str) {
    let w = k
        .warning
        .as_deref()
        .expect("a capped window carries its warning");
    assert!(!w.contains('\n'), "{w:?}");
    assert!(w.contains(model), "{w}");
    assert!(w.contains(account), "{w}");
    assert!(w.contains("4,096"), "{w}");
    assert!(w.contains("not known"), "{w}");
}

// ------------------------------------------------------------------ constants

#[test]
fn the_constants_and_the_source_words() {
    assert_eq!(DEFAULT_CONTEXT_WINDOW, 4_096);
    assert_eq!(LM_STUDIO_LOAD, "/api/v1/models/load");
    assert_eq!(OLLAMA_GENERATE, "/api/generate");
    assert_eq!(OLLAMA_SHOW, "/api/show");
    assert_eq!(Limits::default().per_load, Duration::from_secs(120));
    for (s, w) in [
        (WindowSource::Loaded, "loaded"),
        (WindowSource::LoadedOnDemand, "loaded_on_demand"),
        (WindowSource::Provider, "provider"),
        (WindowSource::Capabilities, "capabilities"),
        (WindowSource::Default, "default"),
    ] {
        assert_eq!(s.as_str(), w);
        assert_eq!(WindowSource::parse(w), Some(s));
    }
    assert_eq!(WindowSource::parse("Loaded"), None, "exact spelling only");
}

// ------------------------------------------------------------------ (1) loaded

/// Row 1, source (1), LM Studio: the loaded instance's window, one GET, no
/// load, no warning.
#[tokio::test]
async fn lm_studio_loaded_window_is_source_one() {
    let egress = lm_studio(
        "lmstudio/models_loaded.json",
        Some(recorded(200, "lmstudio/load_ok.json")),
    );
    let k = known(&read(&egress, LMS, GEMMA, Some(32768)).await, "loaded");
    assert_eq!(
        k,
        KnownWindow {
            tokens: 32768,
            source: WindowSource::Loaded,
            warning: None
        }
    );
    assert_eq!(lines(&egress.requests()), vec![format!("GET {LMS_MODELS}")]);
    assert_reserved_and_bare(&egress.requests(), LMS, GEMMA);
}

/// Row 1 (2.4 V4): a model named by its loaded instance's id.
#[tokio::test]
async fn lm_studio_loaded_window_by_instance_id() {
    let egress = lm_studio("lmstudio/models_instance_id.json", None);
    let k = known(
        &read(&egress, LMS, "google/gemma-4-e4b:2", None).await,
        "by id",
    );
    assert_eq!((k.tokens, k.source), (32768, WindowSource::Loaded));
}

/// Row 4, source (1), Ollama: `/api/tags`, then `/api/ps`, then (review
/// round 2) `/api/show` for its num_ctx; no load and no further
/// `/api/show`.
#[tokio::test]
async fn ollama_loaded_window_is_source_one() {
    // Review round 2 (owner, 2026-12-02): the model's own num_ctx (32768)
    // is read too (`/api/show`); its reload window holds the reported one.
    let egress = ollama(
        "ollama/ps_loaded.json",
        Some(recorded(200, "ollama/generate_load.json")),
        Some("ollama/show_num_ctx_32k.json"),
    );
    let k = known(&read(&egress, OLL, QWEN_OLL, None).await, "loaded");
    assert_eq!(
        k,
        KnownWindow {
            tokens: 32768,
            source: WindowSource::Loaded,
            warning: None
        }
    );
    assert_eq!(
        lines(&egress.requests()),
        vec![
            format!("GET {OLL_TAGS}"),
            format!("GET {OLL_PS}"),
            format!("POST {OLL_SHOW}")
        ]
    );
}

/// Row 29 (D6): loaded and declared differ: the loaded one, with the
/// mismatch warning naming both.
#[tokio::test]
async fn a_mismatch_with_capabilities_uses_the_loaded_window_and_warns() {
    let egress = lm_studio("lmstudio/models_loaded.json", None);
    let k = known(&read(&egress, LMS, GEMMA, Some(65536)).await, "mismatch");
    assert_eq!((k.tokens, k.source), (32768, WindowSource::Loaded));
    let w = k.warning.expect("a mismatch warns");
    assert!(w.contains("32,768") || w.contains("32768"), "{w}");
    assert!(w.contains("65,536") || w.contains("65536"), "{w}");
    assert!(
        w.contains("models/capabilities.yaml") && w.contains(GEMMA),
        "{w}"
    );
}

// ------------------------------------------------------------------ (2) loaded on demand

/// Owner test 1, LM Studio: not loaded: one load request whose body is
/// exactly `{"model":"qwen/qwen3.5-9b"}` (no context length), then the
/// listing again, whose actual loaded window (8192) is used.
#[tokio::test]
async fn lm_studio_loads_on_demand_then_reads_the_loaded_window() {
    let before = lm_studio(
        "lmstudio/models_none_loaded.json",
        Some(recorded(200, "lmstudio/load_ok.json")),
    );
    let after = lm_studio("lmstudio/models_loaded_on_demand.json", None);
    let egress = Phased::new(before, after);
    let k = known(
        &read_on(egress.clone(), LMS, QWEN_LMS, Some(65536)).await,
        "on demand",
    );
    assert_eq!((k.tokens, k.source), (8192, WindowSource::LoadedOnDemand));
    assert_eq!(
        lines(&egress.requests()),
        vec![
            format!("GET {LMS_MODELS}"),
            format!("POST {LMS_LOAD}"),
            format!("GET {LMS_MODELS}"),
        ]
    );
    assert_reserved_and_bare(&egress.requests(), LMS, QWEN_LMS);
    // 8192 is the server's size, not the maximum (262144) or the declared.
    assert!(k.tokens < 262_144);
}

/// Owner test 1, Ollama: not loaded: one `POST /api/generate` with exactly
/// `{"model":"qwen3.5:4b"}` (the documented load: no prompt, no
/// keep_alive, no options), then `/api/ps` again, then (review round 2)
/// `/api/show` for the num_ctx it would reload at.
#[tokio::test]
async fn ollama_loads_on_demand_then_reads_the_loaded_window() {
    let before = ollama(
        "ollama/ps_empty.json",
        Some(recorded(200, "ollama/generate_load.json")),
        Some("ollama/show_model_info.json"),
    );
    // Review round 2: the loaded model's num_ctx (32768) is read too.
    let after = ollama(
        "ollama/ps_loaded.json",
        None,
        Some("ollama/show_num_ctx_32k.json"),
    );
    let egress = Phased::new(before, after);
    let k = known(
        &read_on(egress.clone(), OLL, QWEN_OLL, None).await,
        "on demand",
    );
    assert_eq!(
        k,
        KnownWindow {
            tokens: 32768,
            source: WindowSource::LoadedOnDemand,
            warning: None
        }
    );
    assert_eq!(
        lines(&egress.requests()),
        vec![
            format!("GET {OLL_TAGS}"),
            format!("GET {OLL_PS}"),
            format!("POST {OLL_GENERATE}"),
            format!("GET {OLL_TAGS}"),
            format!("GET {OLL_PS}"),
            format!("POST {OLL_SHOW}"),
        ]
    );
    assert_reserved_and_bare(&egress.requests(), OLL, QWEN_OLL);
}

/// Only a chat model the server lists is ever loaded: a model it does not
/// list and an embedding model get no load request.
#[tokio::test]
async fn only_a_listed_chat_model_is_loaded() {
    for model in ["example/absent", "text-embedding-bge-small-en-v1.5"] {
        let egress = lm_studio(
            "lmstudio/models_none_loaded.json",
            Some(recorded(200, "lmstudio/load_ok.json")),
        );
        let k = known(&read(&egress, LMS, model, None).await, model);
        assert_eq!(
            (k.tokens, k.source),
            (4096, WindowSource::Default),
            "{model}"
        );
        assert!(
            !lines(&egress.requests())
                .iter()
                .any(|l| l.contains("/load")),
            "{model}: no load"
        );
    }
    let egress = ollama(
        "ollama/ps_empty.json",
        Some(recorded(200, "ollama/generate_load.json")),
        None,
    );
    let k = known(
        &read(&egress, OLL, "not-pulled:1b", None).await,
        "not pulled",
    );
    assert_eq!((k.tokens, k.source), (4096, WindowSource::Default));
    assert!(
        !lines(&egress.requests())
            .iter()
            .any(|l| l.contains("/api/generate"))
    );
}

// ------------------------------------------------------------------ (3) load impossible: capped

/// Owner test 2, LM Studio: the load fails (500 with an error body): the
/// provider's maximum (262144) capped at 4,096, with the warning.
#[tokio::test]
async fn lm_studio_load_impossible_caps_the_maximum_at_4096() {
    let egress = lm_studio(
        "lmstudio/models_none_loaded.json",
        Some(recorded(500, "lmstudio/load_error.json")),
    );
    let k = known(&read(&egress, LMS, QWEN_LMS, None).await, "capped");
    assert_eq!((k.tokens, k.source), (4096, WindowSource::Provider));
    assert_warned(&k, QWEN_LMS, LMS);
    assert!(
        k.warning
            .as_deref()
            .unwrap()
            .contains("could not be loaded"),
        "{:?}",
        k.warning
    );
    assert!(
        !k.warning.as_deref().unwrap().contains("not enough memory"),
        "never the body"
    );
}

/// Owner test 2, Ollama: the load answers 404 (not pulled): `/api/show`'s
/// length capped at 4,096, with the warning; `num_ctx` too.
#[tokio::test]
async fn ollama_load_impossible_caps_the_maximum_at_4096() {
    for show in ["ollama/show_model_info.json", "ollama/show_num_ctx.json"] {
        let egress = ollama(
            "ollama/ps_empty.json",
            Some(recorded(404, "ollama/generate_not_found.json")),
            Some(show),
        );
        let k = known(&read(&egress, OLL, QWEN_OLL, None).await, show);
        assert_eq!(
            (k.tokens, k.source),
            (4096, WindowSource::Provider),
            "{show}"
        );
        assert_warned(&k, QWEN_OLL, OLL);
    }
}

/// A provider maximum below 4,096 is used as it is (the cap only lowers).
#[tokio::test]
async fn a_maximum_below_the_cap_is_kept() {
    let body = json!({ "models": [{
        "type": "llm", "key": "example/small", "loaded_instances": [],
        "max_context_length": 2048
    }]})
    .to_string();
    let egress = FakeEgress::new();
    egress.respond(LMS_LOAD, FakeResponse::json(500, "{}"));
    egress.respond(LMS_MODELS, FakeResponse::json(200, &body));
    let k = known(&read(&egress, LMS, "example/small", None).await, "small");
    assert_eq!((k.tokens, k.source), (2048, WindowSource::Provider));
    assert!(k.warning.is_some());
}

/// Every way a load is impossible lands on the capped maximum: an error
/// status, a refused connection, an odd answer, an answer that says it did
/// not load, a load that "succeeds" but the model is still not loaded, and
/// a load past its limit (here 200 ms).
#[tokio::test]
async fn every_impossible_load_is_capped() {
    let cases: Vec<(&str, Option<FakeResponse>, bool)> = vec![
        ("400", Some(FakeResponse::json(400, "{}")), false),
        ("503", Some(FakeResponse::json(503, "{}")), false),
        ("answers with the listing, not a load", None, false),
        (
            "not JSON",
            Some(FakeResponse::json(200, "<html>squatter</html>")),
            false,
        ),
        (
            "status not loaded",
            Some(FakeResponse::json(200, r#"{"status":"failed"}"#)),
            false,
        ),
        (
            "loaded but still not listed as loaded",
            Some(recorded(200, "lmstudio/load_ok.json")),
            false,
        ),
        (
            "hangs past the load limit",
            Some(FakeResponse::json(200, "{\"status\":").hanging()),
            true,
        ),
    ];
    for (what, load, hangs) in cases {
        let egress = lm_studio("lmstudio/models_none_loaded.json", load);
        let limits = Limits {
            per_load: Duration::from_millis(200),
            ..Limits::default()
        };
        let started = std::time::Instant::now();
        let read = context_window(
            egress.clone() as Arc<dyn EgressClient>,
            LMS,
            QWEN_LMS,
            None,
            limits,
        )
        .await;
        let k = known(&read, what);
        assert_eq!(
            (k.tokens, k.source),
            (4096, WindowSource::Provider),
            "{what}"
        );
        assert_warned(&k, QWEN_LMS, LMS);
        if hangs {
            assert!(
                started.elapsed() < Duration::from_secs(3),
                "{what}: cut at the limit"
            );
        }
    }
}

// ------------------------------------------------------------------ owner test 3

/// Owner test 3 at the chain: a model whose maximum is 262144 and whose load
/// fails never reads as more than 4,096, so a prompt of, say, 10,000 tokens
/// (between 4,096 and the maximum) can never be counted as fitting.
#[tokio::test]
async fn a_failed_load_never_reads_as_the_maximum() {
    for (account, model, egress) in [
        (
            LMS,
            QWEN_LMS,
            lm_studio(
                "lmstudio/models_none_loaded.json",
                Some(FakeResponse::json(500, "{}")),
            ),
        ),
        (
            OLL,
            QWEN_OLL,
            ollama(
                "ollama/ps_empty.json",
                Some(FakeResponse::json(500, "{}")),
                Some("ollama/show_model_info.json"),
            ),
        ),
    ] {
        for declared in [None, Some(262_144), Some(65_536)] {
            let k = known(&read(&egress, account, model, declared).await, account);
            assert!(
                k.tokens <= DEFAULT_CONTEXT_WINDOW,
                "{account} {declared:?}: {k:?}"
            );
            assert!(10_000 > k.tokens, "a 10,000-token prompt does not fit");
            assert!(k.warning.is_some());
        }
    }
}

// ------------------------------------------------------------------ (4) capabilities, capped

/// Row 28: load impossible and no provider maximum: the declared
/// `context_window` capped at 4,096, with the warning; a smaller one kept.
#[tokio::test]
async fn capabilities_is_source_four_and_capped() {
    for (declared, want) in [(8192u32, 4096u32), (2048, 2048)] {
        let egress = lm_studio(
            "lmstudio/models_no_max.json",
            Some(FakeResponse::json(500, "{}")),
        );
        let k = known(
            &read(&egress, LMS, QWEN_LMS, Some(declared)).await,
            "declared",
        );
        assert_eq!(
            (k.tokens, k.source),
            (want, WindowSource::Capabilities),
            "{declared}"
        );
        assert!(k.warning.is_some(), "{declared}");
        let egress = ollama(
            "ollama/ps_empty.json",
            Some(FakeResponse::json(500, "{}")),
            Some("ollama/show_no_context.json"),
        );
        let k = known(
            &read(&egress, OLL, QWEN_OLL, Some(declared)).await,
            "declared",
        );
        assert_eq!(
            (k.tokens, k.source),
            (want, WindowSource::Capabilities),
            "{declared}"
        );
    }
}

// ------------------------------------------------------------------ (5) default

/// Row 28b: nothing known: exactly 4,096 with the warning.
#[tokio::test]
async fn nothing_known_is_the_default_with_its_warning() {
    let egress = lm_studio(
        "lmstudio/models_no_max.json",
        Some(FakeResponse::json(500, "{}")),
    );
    let k = known(&read(&egress, LMS, QWEN_LMS, None).await, "default");
    assert_eq!((k.tokens, k.source), (4096, WindowSource::Default));
    assert_warned(&k, QWEN_LMS, LMS);
    let egress = ollama(
        "ollama/ps_empty.json",
        Some(FakeResponse::json(500, "{}")),
        Some("ollama/show_no_context.json"),
    );
    let k = known(&read(&egress, OLL, QWEN_OLL, None).await, "default");
    assert_eq!((k.tokens, k.source), (4096, WindowSource::Default));
    assert_warned(&k, QWEN_OLL, OLL);
}

/// Row 28c: odd maxima are not given; Ollama's `/api/show` failing or odd
/// is no maximum; every case is at most 4,096.
#[tokio::test]
async fn odd_maxima_are_not_given_and_never_above_4096() {
    for (what, max) in [
        ("zero", json!(0)),
        ("negative", json!(-1)),
        ("past the range", json!(16_777_217u64)),
        ("a string", json!("262144")),
        ("a float", json!(4096.5)),
    ] {
        let body = json!({ "models": [{
            "type": "llm", "key": "example/model", "loaded_instances": [],
            "max_context_length": max
        }]})
        .to_string();
        let egress = FakeEgress::new();
        egress.respond(LMS_LOAD, FakeResponse::json(500, "{}"));
        egress.respond(LMS_MODELS, FakeResponse::json(200, &body));
        let k = known(&read(&egress, LMS, "example/model", None).await, what);
        assert_eq!(
            (k.tokens, k.source),
            (4096, WindowSource::Default),
            "{what}"
        );
    }
    for (what, show) in [
        ("show 500", FakeResponse::json(500, "{}")),
        (
            "show not JSON",
            FakeResponse::json(200, "<html>squatter</html>"),
        ),
        (
            "architecture not a string",
            FakeResponse::json(
                200,
                &json!({"model_info": {"general.architecture": 7, "7.context_length": 9000}})
                    .to_string(),
            ),
        ),
    ] {
        let egress = ollama(
            "ollama/ps_empty.json",
            Some(FakeResponse::json(500, "{}")),
            None,
        );
        egress.respond(OLL_SHOW, show);
        let k = known(&read(&egress, OLL, QWEN_OLL, None).await, what);
        assert_eq!(
            (k.tokens, k.source),
            (4096, WindowSource::Default),
            "{what}"
        );
    }
}

// ------------------------------------------------------------------ refusal (Q4)

/// Row 30b (owner Q4): the server does not answer at all and nothing is
/// declared: refused in words naming the Account, the model and
/// models/capabilities.yaml; no load is tried.
#[tokio::test]
async fn an_unreachable_server_without_context_is_refused() {
    for (account, model) in [(LMS, QWEN_LMS), (OLL, QWEN_OLL)] {
        let egress = FakeEgress::new();
        match read(&egress, account, model, None).await {
            WindowRead::Refused(words) => {
                assert!(words.contains(account) && words.contains(model), "{words}");
                assert!(words.contains("not answering"), "{words}");
                assert!(words.contains("models/capabilities.yaml"), "{words}");
                assert!(words.contains("nothing was sent"), "{words}");
                assert!(
                    !words.contains('\n') && !words.contains("FakeEgress"),
                    "{words:?}"
                );
            }
            other => panic!("{account}: refused, not {other:?}"),
        }
        let sent = lines(&egress.requests());
        assert!(
            !sent.iter().any(|l| l.starts_with("POST")),
            "no load on a silent server: {sent:?}"
        );
    }
}

/// Row 30 (Q4): the server does not answer and `context_window` is
/// declared: capped at 4,096 with the warning (the call then meets 3.8's
/// network error).
#[tokio::test]
async fn an_unreachable_server_with_context_uses_capabilities_capped() {
    for account in [LMS, OLL] {
        let egress = FakeEgress::new();
        let k = known(
            &read(&egress, account, "example/model", Some(8192)).await,
            account,
        );
        assert_eq!((k.tokens, k.source), (4096, WindowSource::Capabilities));
        assert!(k.warning.is_some());
    }
}

// ------------------------------------------------------------------ not checked

/// Row 30c (AD-31): any Account but the two reserved ones is not checked,
/// and nothing is requested (no load either).
#[tokio::test]
async fn other_accounts_are_not_checked_and_nothing_is_requested() {
    for account in [
        "anthropic",
        "cloud",
        "llama",
        "local-lmstudio2",
        "LOCAL-OLLAMA",
        "",
    ] {
        let egress = lm_studio(
            "lmstudio/models_none_loaded.json",
            Some(recorded(200, "lmstudio/load_ok.json")),
        );
        assert_eq!(
            read(&egress, account, QWEN_LMS, Some(8192)).await,
            WindowRead::NotChecked,
            "{account:?}"
        );
        assert!(egress.requests().is_empty(), "{account:?}");
    }
}

// ------------------------------------------------------------------ review round 1

/// S3: LM Studio has several loaded instances of the named key: the
/// smallest loaded window is the one checked against (a call may reach any
/// instance).
#[tokio::test]
async fn several_loaded_instances_use_the_smallest_window() {
    let body = json!({ "models": [{
        "type": "llm", "key": "example/multi", "max_context_length": 131072,
        "loaded_instances": [
            {"id": "example/multi", "config": {"context_length": 32768}},
            {"id": "example/multi:2", "config": {"context_length": 8192}},
            {"id": "example/multi:3", "config": {"context_length": 16384}}
        ]
    }]})
    .to_string();
    let egress = FakeEgress::new();
    egress.respond(LMS_MODELS, FakeResponse::json(200, &body));
    let k = known(&read(&egress, LMS, "example/multi", None).await, "multi");
    assert_eq!((k.tokens, k.source), (8192, WindowSource::Loaded));
}

// ------------------------------------------------------------------ review round 2 (owner, 2026-12-02)

/// Round 2: Ollama's prompts are checked against the smaller of its
/// reported (`/api/ps`) window and the window it would reload at: the
/// model's own `num_ctx` (`/api/show` parameters) when it sets one, else
/// 4,096. ps 32k and no `num_ctx` → 4,096; ps 32k and `num_ctx 8192` →
/// 8,192; each read asks `/api/show` with exactly `{"model":…}`.
#[tokio::test]
async fn ollama_is_checked_at_the_smaller_of_ps_and_its_reload_window() {
    for (show, want) in [
        ("ollama/show_model_info.json", 4096u32),
        ("ollama/show_no_context.json", 4096),
        ("ollama/show_num_ctx.json", 8192),
    ] {
        let egress = ollama("ollama/ps_loaded.json", None, Some(show));
        let k = known(&read(&egress, OLL, QWEN_OLL, None).await, show);
        assert_eq!((k.tokens, k.source), (want, WindowSource::Loaded), "{show}");
        assert_eq!(
            lines(&egress.requests()),
            vec![
                format!("GET {OLL_TAGS}"),
                format!("GET {OLL_PS}"),
                format!("POST {OLL_SHOW}"),
            ],
            "{show}"
        );
        assert_reserved_and_bare(&egress.requests(), OLL, QWEN_OLL);
        let w = k.warning.expect("a lowered window warns");
        let reload = if want == 4096 { "4,096" } else { "8,192" };
        assert!(w.contains("32,768") && w.contains(reload), "{w}");
    }
    // `/api/show` not answering: the reload window is not known: 4,096.
    let egress = ollama("ollama/ps_loaded.json", None, None);
    let k = known(&read(&egress, OLL, QWEN_OLL, None).await, "no show");
    assert_eq!((k.tokens, k.source), (4096, WindowSource::Loaded));
}

/// Round 2: a `num_ctx` larger than the reported window keeps the reported
/// one (the smaller), with no warning.
#[tokio::test]
async fn ollama_keeps_its_reported_window_when_num_ctx_is_larger() {
    let egress = ollama("ollama/ps_loaded.json", None, None);
    egress.respond(
        OLL_SHOW,
        FakeResponse::json(200, r#"{"parameters":"num_ctx 65536","model_info":{}}"#),
    );
    let k = known(&read(&egress, OLL, QWEN_OLL, None).await, "larger");
    assert_eq!(
        k,
        KnownWindow {
            tokens: 32768,
            source: WindowSource::Loaded,
            warning: None
        }
    );
}
