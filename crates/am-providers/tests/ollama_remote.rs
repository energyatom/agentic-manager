//! Story 4.17b (DR-359 (4), AD-39, AD-10): what Ollama itself reports about
//! where a `local-ollama` model runs. `ollama_place` posts `{"model": id}`
//! to `/api/show` on the reserved endpoint, as the reserved Account, with
//! no credential: a non-empty `remote_host` or `remote_model` is `Remote`,
//! an answer with neither is `OnThisMac`, any failure is `NotRead`. The
//! native adapter keeps the place it is given and reports the model off
//! this Mac for `Remote` and `NotRead` (fail closed), and for any model
//! other than the one checked; with no place set it reports nothing (the
//! trait's default, `false`).
//!
//! The API these tests pin (the plan's Code Map):
//!
//! ```text
//! am_providers::local::ollama_place(egress: Arc<dyn EgressClient>, model: &str, limits: Limits) -> OllamaPlace   // async
//! am_providers::local::OllamaPlace::{Remote, OnThisMac, NotRead}
//! am_providers::OllamaNativeProvider::with_place(self, model: &str, place: OllamaPlace) -> Self
//! am_domain::LlmProvider::reports_off_this_mac(&self, model: &str) -> bool   // required (PR 211 round 1)
//! ```
//!
//! PR 211 review round 1: item 4 adds the edge answers (a timeout, an
//! answer over the size cap, a 3xx, a body that is not an object, odd and
//! blank `remote_*` values); item 1 pins each adapter's own report (the
//! Anthropic adapter always off this Mac, the OpenAI-compatible one never
//! by itself).
//!
//! On am-testkit's `FakeEgress` and the derived `/api/show` fixtures
//! (`fixtures/http/ollama/NOTE.md`). No network. Written before the API
//! exists.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use am_domain::net::Caller;
use am_domain::{
    BoxFuture, EgressClient, EgressError, HttpMethod, HttpRequest, HttpResponse, LlmProvider,
};
use am_providers::OllamaNativeProvider;
use am_providers::local::{Limits, OllamaPlace, ollama_place};
use am_testkit::{FakeEgress, FakeResponse};
use serde_json::{Value, json};

const SHOW: &str = "http://127.0.0.1:11434/api/show";
const MODEL: &str = "gpt-oss:120b";

async fn place_on(egress: &Arc<FakeEgress>) -> OllamaPlace {
    ollama_place(
        egress.clone() as Arc<dyn EgressClient>,
        MODEL,
        Limits::default(),
    )
    .await
}

/// Ollama answering `/api/show` with the recorded `fixture`.
fn showing(fixture: &str) -> Arc<FakeEgress> {
    let egress = FakeEgress::new();
    egress.replay(SHOW, fixture);
    egress
}

fn is_remote(p: &OllamaPlace) -> bool {
    matches!(p, OllamaPlace::Remote)
}

fn is_local(p: &OllamaPlace) -> bool {
    matches!(p, OllamaPlace::OnThisMac)
}

fn is_not_read(p: &OllamaPlace) -> bool {
    matches!(p, OllamaPlace::NotRead)
}

/// The one request: `POST /api/show` on the reserved endpoint, as the
/// reserved Account, with no credential, no query, no authorization header
/// and exactly `{"model": MODEL}`.
fn assert_one_bare_show(requests: &[HttpRequest]) {
    assert_eq!(requests.len(), 1, "one request");
    let r = &requests[0];
    assert_eq!(r.url, SHOW);
    assert!(matches!(r.method, HttpMethod::Post), "a POST");
    assert!(
        matches!(&r.caller, Some(Caller::Account { account, .. }) if account == "local-ollama"),
        "as the reserved Account"
    );
    assert!(r.auth.is_none(), "no credential");
    assert!(
        !r.headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("authorization")),
        "no authorization header"
    );
    let body: Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(body, json!({ "model": MODEL }), "only the model");
}

// --------------------------------------------------------- ollama_place

#[tokio::test]
async fn a_remote_host_or_a_remote_model_is_remote() {
    for fixture in [
        "ollama/show_remote.json",
        "ollama/show_remote_host.json",
        "ollama/show_remote_model.json",
    ] {
        let egress = showing(fixture);
        let place = place_on(&egress).await;
        assert!(is_remote(&place), "{fixture}: Remote");
        assert_one_bare_show(&egress.requests());
    }
}

#[tokio::test]
async fn an_answer_with_neither_is_on_this_mac() {
    for fixture in [
        "ollama/show_model_info.json",
        "ollama/show_remote_empty.json",
    ] {
        let egress = showing(fixture);
        let place = place_on(&egress).await;
        assert!(is_local(&place), "{fixture}: OnThisMac");
        assert_one_bare_show(&egress.requests());
    }
}

#[tokio::test]
async fn a_failed_read_is_not_read() {
    // 404.
    let egress = FakeEgress::new();
    egress.respond(
        SHOW,
        FakeResponse::json(404, r#"{"error":"model not found"}"#),
    );
    assert!(is_not_read(&place_on(&egress).await), "404: NotRead");
    // No route: the connection is refused.
    let egress = FakeEgress::new();
    assert!(is_not_read(&place_on(&egress).await), "no route: NotRead");
    // An answer that is not JSON.
    let egress = FakeEgress::new();
    egress.respond(SHOW, FakeResponse::json(200, "not json"));
    assert!(is_not_read(&place_on(&egress).await), "not JSON: NotRead");
}

// ------------------------- PR 211 review round 1, item 4: edge answers

/// `ollama_place` on `egress` within `limits`.
async fn place_within(egress: Arc<dyn EgressClient>, limits: Limits) -> OllamaPlace {
    ollama_place(egress, MODEL, limits).await
}

/// Ollama answering `/api/show` with `status` and `body`.
fn answering(status: u16, body: &str) -> Arc<FakeEgress> {
    let egress = FakeEgress::new();
    egress.respond(SHOW, FakeResponse::json(status, body));
    egress
}

/// An egress client whose every request ends in the client's own timeout
/// error (as am-net words a connection or read that timed out).
struct TimesOut;

impl EgressClient for TimesOut {
    fn send(&self, _request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        Box::pin(async { Err(EgressError::Network("operation timed out".into())) })
    }
}

#[tokio::test]
async fn a_timeout_is_not_read() {
    // The client answers a timeout error.
    let place = place_within(Arc::new(TimesOut), Limits::default()).await;
    assert!(is_not_read(&place), "timeout error: NotRead, got {place:?}");
    // The head arrives but the body never ends: the read's own limit.
    let egress = FakeEgress::new();
    egress.respond(SHOW, FakeResponse::json(200, "{").hanging());
    let limits = Limits {
        per_request: Duration::from_millis(100),
        ..Limits::default()
    };
    let place = place_within(egress.clone() as Arc<dyn EgressClient>, limits).await;
    assert!(
        is_not_read(&place),
        "no answer in time: NotRead, got {place:?}"
    );
}

#[tokio::test]
async fn an_answer_over_the_size_cap_is_not_read() {
    // A remote answer, but past the cap: nothing of it is believed.
    let body = format!(
        r#"{{"remote_host":"https://ollama.com:443","pad":"{}"}}"#,
        "x".repeat(256)
    );
    let egress = answering(200, &body);
    let limits = Limits {
        max_body: 64,
        ..Limits::default()
    };
    let place = place_within(egress.clone() as Arc<dyn EgressClient>, limits).await;
    assert!(is_not_read(&place), "over the cap: NotRead, got {place:?}");
    // And one that would say "on this Mac", past the default cap.
    let body = format!(r#"{{"pad":"{}"}}"#, "x".repeat((1 << 20) + 16));
    let egress = answering(200, &body);
    let place = place_on(&egress).await;
    assert!(is_not_read(&place), "over 1 MiB: NotRead, got {place:?}");
}

#[tokio::test]
async fn a_redirect_answer_is_not_read() {
    for status in [301, 302, 307, 308] {
        let egress = FakeEgress::new();
        let mut reply = FakeResponse::json(status, r#"{"capabilities":["completion"]}"#);
        reply
            .headers
            .push(("location".into(), "http://127.0.0.1:11434/api/tags".into()));
        egress.respond(SHOW, reply);
        let place = place_on(&egress).await;
        assert!(is_not_read(&place), "HTTP {status}: NotRead, got {place:?}");
    }
}

#[tokio::test]
async fn an_answer_that_is_not_an_object_is_not_read() {
    for body in ["[]", "null", "\"remote_host\"", "42"] {
        let place = place_on(&answering(200, body)).await;
        assert!(is_not_read(&place), "{body}: NotRead, got {place:?}");
    }
}

#[tokio::test]
async fn an_odd_remote_value_is_remote() {
    for body in [
        r#"{"remote_host":true}"#,
        r#"{"remote_host":{}}"#,
        r#"{"remote_model":1}"#,
        r#"{"remote_model":[]}"#,
    ] {
        let egress = answering(200, body);
        let place = place_on(&egress).await;
        assert!(is_remote(&place), "{body}: Remote, got {place:?}");
        assert_one_bare_show(&egress.requests());
    }
}

#[tokio::test]
async fn a_blank_remote_value_is_on_this_mac() {
    for body in [
        r#"{"remote_host":"   "}"#,
        r#"{"remote_host":" \t\n","remote_model":""}"#,
        r#"{"remote_host":null,"remote_model":null}"#,
    ] {
        let egress = answering(200, body);
        let place = place_on(&egress).await;
        assert!(is_local(&place), "{body}: OnThisMac, got {place:?}");
        assert_one_bare_show(&egress.requests());
    }
}

// ------------------------------------------------- the adapter's report

fn adapter() -> OllamaNativeProvider {
    OllamaNativeProvider::local(FakeEgress::new() as Arc<dyn EgressClient>)
}

#[tokio::test]
async fn the_adapter_reports_a_remote_model_off_this_mac() {
    let place = place_on(&showing("ollama/show_remote.json")).await;
    let p = adapter().with_place(MODEL, place);
    assert!(p.reports_off_this_mac(MODEL));
}

#[tokio::test]
async fn the_adapter_reports_a_local_model_on_this_mac() {
    let place = place_on(&showing("ollama/show_model_info.json")).await;
    let p = adapter().with_place(MODEL, place);
    assert!(!p.reports_off_this_mac(MODEL));
}

#[tokio::test]
async fn the_adapter_fails_closed_when_the_report_was_not_read() {
    let place = place_on(&FakeEgress::new()).await;
    let p = adapter().with_place(MODEL, place);
    assert!(p.reports_off_this_mac(MODEL));
}

#[tokio::test]
async fn the_adapter_reports_any_model_but_the_checked_one_off_this_mac() {
    let place = place_on(&showing("ollama/show_model_info.json")).await;
    let p = adapter().with_place(MODEL, place);
    assert!(p.reports_off_this_mac("qwen3.5:4b"));
}

#[test]
fn with_no_place_the_adapter_reports_nothing() {
    assert!(!adapter().reports_off_this_mac(MODEL));
}

// ---------- PR 211 review round 1, item 1: every adapter decides its report

/// The Anthropic adapter always calls a cloud endpoint, so it reports
/// every model off this Mac.
#[test]
fn the_anthropic_adapter_reports_every_model_off_this_mac() {
    let p = am_providers::AnthropicProvider::new(
        FakeEgress::new() as Arc<dyn EgressClient>,
        "anthropic",
    );
    assert!(p.reports_off_this_mac("example-large"));
    assert!(p.reports_off_this_mac(MODEL));
}

/// The OpenAI-compatible adapter reports nothing itself: am-app decides a
/// listed loopback Account (item 2); the reserved LM Studio stays on this
/// Mac.
#[test]
fn the_openai_compatible_adapter_reports_nothing_itself() {
    let egress = FakeEgress::new() as Arc<dyn EgressClient>;
    let reserved = am_providers::OpenAiCompatProvider::lm_studio(egress.clone());
    assert!(!reserved.reports_off_this_mac("example-local"));
    let listed = am_providers::OpenAiCompatProvider::new(egress, "box", "http://127.0.0.1:8080/v1");
    assert!(!listed.reports_off_this_mac("example-local"));
}
