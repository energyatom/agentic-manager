//! Story 2.6 (rows 10, 16; owner Q1(a); AD-19, AD-25): a fallback switch
//! reaches the project's audit log. am-app's `egress::FallbackAuditSink`
//! writes each `model.fallback_used` entry of am-providers'
//! `FallbackProvider` through the project store's writer, and drops every
//! other action, so a holder of it can never write, say, an `egress.blocked`
//! or a `config.*` entry. The chain still verifies.
//!
//! On a real project store in a temp folder, with am-testkit's `FakeLlm`;
//! no network, no key. Written before `FallbackAuditSink` and
//! `am_providers::fallback` exist (tester, 2026-11-30).
#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use am_app::egress::FallbackAuditSink;
use am_domain::{
    Actor, AuditEvent, AuditSink, BoxFuture, CancelSignal, ChatRequest, Instruction, LlmProvider,
    Message, Part, ProviderError, Role, RuntimeLayout,
};
use am_providers::fallback::{FallbackLink, FallbackProvider};
use am_store::Store;
use am_testkit::{CollectEvents, FakeLlm, ScriptedTurn};

const SEAT: &str = "alpha";

fn open(root: &Path) -> Store {
    let (store, _) = am_store::open_runtime(&RuntimeLayout::at(root.join("rt")), "test-mac".into())
        .expect("the store opens");
    store
}

/// The project's audit log as JSON Lines text, and its entry count.
fn export(store: &Store) -> (u64, String) {
    let mut out = Vec::new();
    let (count, _) = store
        .reader()
        .unwrap()
        .export_audit_jsonl(&mut out)
        .unwrap();
    (count, String::from_utf8(out).unwrap())
}

struct NeverCancel;

impl CancelSignal for NeverCancel {
    fn is_cancelled(&self) -> bool {
        false
    }
    fn cancelled(&self) -> BoxFuture<()> {
        Box::pin(std::future::pending())
    }
}

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

#[tokio::test]
async fn a_switch_is_in_the_projects_audit_log() {
    let tmp = tempfile::tempdir().unwrap();
    let store = open(tmp.path());
    let (before, _) = export(&store);
    let sink: Arc<dyn AuditSink> = Arc::new(FallbackAuditSink::new(store.writer()));

    let canary = "sk-canary-fallback-sink-4f0b2c9e7a1d6385";
    am_domain::redaction::register(canary);
    let first = Arc::new(FakeLlm::new(vec![ScriptedTurn::fail(
        ProviderError::Http {
            status: 500,
            body: format!("{{\"error\":\"{canary} prompt-fragment-71aa\"}}"),
        },
    )]));
    let second = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("ok")]));
    let wrapper = FallbackProvider::new(
        vec![
            FallbackLink {
                account: "local-ollama".into(),
                model: "qwen3.5:4b".into(),
                provider: first.clone() as Arc<dyn LlmProvider>,
            },
            FallbackLink {
                account: "local-lmstudio".into(),
                model: "gpt-oss-20b".into(),
                provider: second.clone() as Arc<dyn LlmProvider>,
            },
        ],
        sink.clone(),
        engine(),
        SEAT,
    );
    let request = ChatRequest {
        model: "seat-model".into(),
        system: Vec::new(),
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Instruction(Instruction::authored(
                "Count to three, prompt-fragment-71aa.",
            ))],
        }],
        tools: Vec::new(),
        max_output_tokens: 64,
    };
    let out = tokio::time::timeout(
        Duration::from_secs(10),
        wrapper.stream(
            request,
            Arc::new(NeverCancel),
            Arc::new(CollectEvents::default()),
        ),
    )
    .await
    .expect("within 10 s")
    .expect("the fallback answers");
    assert_eq!(out.text, "ok");

    let reader = store.reader().unwrap();
    let entries = reader.audit_args("model.fallback_used", SEAT).unwrap();
    assert_eq!(entries.len(), 1, "one switch, one entry: {entries:?}");
    let args = &entries[0];
    let keys: Vec<&str> = args.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        vec![
            "from_account",
            "from_model",
            "reason",
            "to_account",
            "to_model",
            "words"
        ]
    );
    assert_eq!(args["from_account"], "local-ollama");
    assert_eq!(args["from_model"], "qwen3.5:4b");
    assert_eq!(args["to_account"], "local-lmstudio");
    assert_eq!(args["to_model"], "gpt-oss-20b");
    assert_eq!(args["reason"], "error");
    assert!(args["words"].contains("500"), "{args:?}");

    let (after, text) = export(&store);
    assert_eq!(after, before + 1, "exactly the one entry was written");
    assert!(text.contains(r#""outcome":"switched""#), "{text}");
    assert!(text.contains(r#""component":"engine""#), "{text}");
    for leaked in [canary, "prompt-fragment-71aa", "Count to three"] {
        assert!(!text.contains(leaked), "{leaked} in the audit log: {text}");
    }

    // Any other action handed to the sink is not written.
    for action in ["egress.blocked", "config.edited", "model.called"] {
        sink.record(AuditEvent {
            actor: engine(),
            action: action.into(),
            target: SEAT.into(),
            outcome: "ok".into(),
            hash: None,
            args: [("kind".to_string(), "account_added".to_string())]
                .into_iter()
                .collect(),
        });
    }
    let (last, _) = export(&store);
    assert_eq!(last, after, "only model.fallback_used is written");
    assert_eq!(
        store.reader().unwrap().verify_audit_chain().unwrap(),
        None,
        "the chain verifies"
    );
}
