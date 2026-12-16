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
//! am_domain::LlmProvider::reports_off_this_mac(&self, model: &str) -> bool   // default false
//! ```
//!
//! On am-testkit's `FakeEgress` and the derived `/api/show` fixtures
//! (`fixtures/http/ollama/NOTE.md`). No network. Written before the API
//! exists.
#![forbid(unsafe_code)]

use std::sync::Arc;

use am_domain::net::Caller;
use am_domain::{EgressClient, HttpMethod, HttpRequest, LlmProvider};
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
