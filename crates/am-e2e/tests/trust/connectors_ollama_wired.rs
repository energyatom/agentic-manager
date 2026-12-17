//! Story 4.17b, PR 211 review round 1, item 1 (DR-359 (4), AD-39, AD-10):
//! the whole wired chain, end to end. `agentic run consume` on the drop rig
//! (`consume` reads `drops`) goes through the binary's own factory,
//! `am_app::cli::wired_providers`, over a real `am_net::NetEgress` on the
//! scripted resolver and transport of `support/egress.rs` (as
//! `rule_09_run_egress.rs`'s `Wire`): `wired_step` reads `/api/show` with
//! `ollama_place`, attaches it with `with_place`, `LocalWords` passes the
//! report on, and the engine's `on_this_mac` asks it for the step's model
//! and every fallback.
//!
//! (a) The seat on `local-ollama` with an untagged model (`qwen3.5:4b`,
//! loaded) and `/api/show` answering `remote_host`/`remote_model`: the run
//! is refused naming 0 bytes, and no `/api/chat` hop is made. (b) The seat
//! on `local-lmstudio` with a loaded model, and a `fallback:` on
//! `local-ollama` whose `/api/show` answers remote: refused the same way,
//! no chat hop to either server. (c) The control: `/api/show` answers with
//! neither field, and the records reach the call.
//!
//! Every hop is seen and none leaves the process. No network, no real
//! model, no Keychain. Written before the review round's source change.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

#[path = "support/egress.rs"]
mod net;

use std::sync::Arc;
use std::time::Duration;

use am_app::cli::{RunContext, RunEgress};
use am_domain::net::EgressDirectory;
use am_domain::{AuditSink, EgressClient, SecretStore};
use am_testkit::{FakeProjectIdentity, FakeTerminal};
use drop_rig::{Env, Ran};

const SOURCE: &str = "drops";
/// An Ollama model id with no `-cloud`/`:cloud` tag, loaded in
/// `ollama/ps_loaded.json` (so the window read needs no load).
const UNTAGGED: &str = "qwen3.5:4b";
/// A model `lmstudio/models_loaded.json` lists as loaded.
const LMSTUDIO_LOADED: &str = "google/gemma-4-e4b";

const OLLAMA_CHAT: &str = "http://127.0.0.1:11434/api/chat";
const OLLAMA_TAGS: &str = "http://127.0.0.1:11434/api/tags";
const OLLAMA_PS: &str = "http://127.0.0.1:11434/api/ps";
const OLLAMA_SHOW: &str = "http://127.0.0.1:11434/api/show";
const LMSTUDIO_MODELS: &str = "http://127.0.0.1:1234/api/v1/models";
const LMSTUDIO_CHAT: &str = "http://127.0.0.1:1234/v1/chat/completions";

fn sse(fixture: &str) -> net::Reply {
    net::Reply {
        status: 200,
        headers: vec![("content-type".into(), "text/event-stream".into())],
        chunks: vec![am_testkit::recorded(fixture)],
        head_delay: Duration::ZERO,
        stalls: false,
    }
}

fn json(fixture: &str) -> net::Reply {
    net::Reply {
        status: 200,
        headers: vec![("content-type".into(), "application/json".into())],
        chunks: vec![am_testkit::recorded(fixture)],
        head_delay: Duration::ZERO,
        stalls: false,
    }
}

/// A real egress client per run on the scripted seams; `/api/show`
/// answers `show`.
struct Wire {
    transport: Arc<net::ScriptedTransport>,
    resolver: Arc<net::ScriptedResolver>,
}

impl Wire {
    fn new(show: &str) -> Wire {
        let transport = net::ScriptedTransport::new();
        transport.on(OLLAMA_SHOW, json(show));
        transport.on(OLLAMA_TAGS, json("ollama/tags.json"));
        transport.on(OLLAMA_PS, json("ollama/ps_loaded.json"));
        transport.on(OLLAMA_CHAT, json("ollama/chat_native_plain.ndjson"));
        transport.on(LMSTUDIO_MODELS, json("lmstudio/models_loaded.json"));
        transport.on(LMSTUDIO_CHAT, sse("ollama/chat_thinking.sse"));
        Wire {
            transport,
            resolver: net::ScriptedResolver::standard(),
        }
    }

    fn egress(&self) -> RunEgress {
        let (transport, resolver) = (self.transport.clone(), self.resolver.clone());
        Arc::new(
            move |directory: Arc<dyn EgressDirectory>,
                  secrets: Arc<dyn SecretStore>,
                  audit: Arc<dyn AuditSink>| {
                Arc::new(am_net::NetEgress::with_seams(
                    directory,
                    secrets,
                    audit,
                    am_net::Seams {
                        resolver: resolver.clone(),
                        transport: transport.clone(),
                        limits: net::roomy(),
                    },
                )) as Arc<dyn EgressClient>
            },
        )
    }

    fn urls(&self) -> Vec<String> {
        self.transport.hops().into_iter().map(|h| h.url).collect()
    }

    /// Every body the transport was asked to send, as text.
    fn bodies(&self) -> String {
        self.transport
            .hops()
            .iter()
            .map(|h| String::from_utf8_lossy(&h.body).into_owned())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// `agentic run consume` on the drop rig through the wired factory.
async fn run_wired(env: &Env, wire: &Wire) -> Ran {
    let ctx = RunContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new(drop_rig::HOST)),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::wired_providers(wire.egress()),
        clock: am_testkit::FakeClock::at("2026-12-17T09:00:00Z"),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let argv = vec![
        "consume".to_string(),
        "--project".to_string(),
        env.root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::run(&argv, ctx, &mut out, &mut err).await;
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

/// The drop rig with one loaded file holding `words`, its seat `keeper`'s
/// front matter model block replaced by `model_block`.
async fn rig(words: &[u8], model_block: &str) -> Env {
    let env = Env::confirmed();
    env.put(SOURCE, "one.txt", words);
    assert_eq!(env.load(SOURCE).await.code, 0);
    let seat = env.root.join("seats/keeper.md");
    let original = std::fs::read_to_string(&seat).unwrap();
    let block = "model:\n  account: local-lmstudio\n  model: example-local\n";
    assert!(original.contains(block), "the fixture's seat: {original}");
    std::fs::write(&seat, original.replace(block, model_block)).unwrap();
    env
}

fn on_ollama() -> String {
    format!("model:\n  account: local-ollama\n  model: {UNTAGGED}\n")
}

fn on_lmstudio_with_ollama_fallback() -> String {
    format!(
        "model:\n  account: local-lmstudio\n  model: {LMSTUDIO_LOADED}\nfallback:\n  - account: local-ollama\n    model: {UNTAGGED}\n"
    )
}

/// The run was refused with zero bytes of the record sent, and no chat
/// hop was made to either local server.
fn assert_refused(ran: &Ran, wire: &Wire, words: &str) {
    let all = ran.all();
    assert_ne!(ran.code, 0, "{all}");
    assert!(all.contains("0 bytes"), "the refusal names 0 bytes: {all}");
    assert!(
        all.contains("a model Ollama reports as running elsewhere"),
        "the refusal names Ollama's report: {all}"
    );
    assert!(!all.contains(words), "nothing of the record is shown");
    let urls = wire.urls();
    assert!(
        !urls.iter().any(|u| u == OLLAMA_CHAT || u == LMSTUDIO_CHAT),
        "no chat hop: {urls:?}"
    );
    assert!(
        !wire.bodies().contains(words),
        "nothing of the record went on the wire"
    );
}

/// (a) Ollama reports the seat's untagged model as running elsewhere.
#[tokio::test]
async fn a_wired_run_refuses_records_to_a_model_ollama_reports_as_remote() {
    let words = "words for a renamed cloud model";
    let env = rig(format!("{words}\n").as_bytes(), &on_ollama()).await;
    let wire = Wire::new("ollama/show_remote.json");
    let ran = run_wired(&env, &wire).await;
    assert!(
        wire.urls().iter().any(|u| u == OLLAMA_SHOW),
        "the wired plan read /api/show: {:?}",
        wire.urls()
    );
    assert_refused(&ran, &wire, words);
}

/// (b) The seat's own model is on this Mac (LM Studio, loaded); its
/// fallback on `local-ollama` is reported remote.
#[tokio::test]
async fn a_wired_run_refuses_records_when_a_fallback_is_reported_remote() {
    let words = "words for a step whose fallback runs elsewhere";
    let env = rig(
        format!("{words}\n").as_bytes(),
        &on_lmstudio_with_ollama_fallback(),
    )
    .await;
    let wire = Wire::new("ollama/show_remote.json");
    let ran = run_wired(&env, &wire).await;
    assert!(
        wire.urls().iter().any(|u| u == OLLAMA_SHOW),
        "the fallback's /api/show was read: {:?}",
        wire.urls()
    );
    assert_refused(&ran, &wire, words);
}

/// (c) The control: `/api/show` answers with neither field, so the model
/// is on this Mac and the record reaches the call.
#[tokio::test]
async fn a_wired_run_sends_records_to_a_model_ollama_reports_on_this_mac() {
    let words = "words for a model on this Mac";
    let env = rig(format!("{words}\n").as_bytes(), &on_ollama()).await;
    let wire = Wire::new("ollama/show_model_info.json");
    let ran = run_wired(&env, &wire).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let chat: Vec<String> = wire
        .transport
        .hops()
        .into_iter()
        .filter(|h| h.url == OLLAMA_CHAT)
        .map(|h| String::from_utf8_lossy(&h.body).into_owned())
        .collect();
    assert_eq!(chat.len(), 1, "one chat call: {:?}", wire.urls());
    assert!(chat[0].contains(words), "the record reached the call");
}
