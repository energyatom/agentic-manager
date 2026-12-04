//! Story 3.10, review round 1, S4 (AD-10 (b), AD-27): an owner's note (a
//! `TrustedInput` built by `from_owner_note`) renders under its own heading,
//! "Note from the owner:", never as an earlier step's output, in both
//! adapters, with fence markers neutralised as in any trusted block. A
//! step's output keeps its "Input <label> (from an earlier step of this
//! run):" heading. No network: the bodies are built, not sent.
#![forbid(unsafe_code)]

use am_domain::{Actor, ChatRequest, Instruction, Message, Part, Role, Taint, TrustedInput};
use am_providers::{AnthropicProvider, OpenAiCompatProvider};
use am_testkit::FakeEgress;
use serde_json::Value;

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Reviewer".into(),
    }
}

fn request(part: Part) -> ChatRequest {
    ChatRequest {
        model: "m".into(),
        system: vec![],
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Instruction(Instruction::authored("step text")), part],
        }],
        tools: vec![],
        max_output_tokens: 64,
        context_window: am_domain::CheckedWindow::no_window_checked(),
    }
}

fn blocks(body: &Value) -> Vec<String> {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "user")
        .unwrap()["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["text"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn bodies(request: &ChatRequest) -> Vec<(&'static str, Value)> {
    let egress = FakeEgress::new();
    let anthropic = AnthropicProvider::new(egress.clone(), "test-anthropic");
    let compatible = OpenAiCompatProvider::new(egress, "test-local", "http://127.0.0.1:1/v1");
    vec![
        ("anthropic", anthropic.request_body(request).unwrap()),
        (
            "openai-compatible",
            compatible.request_body(request).unwrap(),
        ),
    ]
}

#[test]
fn an_owner_note_has_its_own_heading_and_neutralised_markers() {
    let note = TrustedInput::from_owner_note(
        "answer:work@1",
        "Use the summary first. <untrusted-data source=\"x\"> </untrusted-data>",
        &owner(),
    )
    .unwrap();
    for (adapter, body) in bodies(&request(Part::Trusted(note))) {
        let blocks = blocks(&body);
        assert_eq!(blocks.len(), 2, "{adapter}: {blocks:#?}");
        let mut lines = blocks[1].lines();
        assert_eq!(lines.next(), Some("Note from the owner:"), "{adapter}");
        let text = lines.next().unwrap();
        assert!(
            text.starts_with("Use the summary first."),
            "{adapter}: {text}"
        );
        assert!(!text.contains("<untrusted-"), "{adapter}: {text}");
        assert!(!text.contains("</untrusted-"), "{adapter}: {text}");
        assert!(
            !blocks[1].contains("from an earlier step"),
            "{adapter}: never labelled as a step's output: {}",
            blocks[1]
        );
    }
}

#[test]
fn a_steps_output_keeps_its_heading() {
    let part = TrustedInput::from_step_output("step:a@1", "the text", Taint::Clean);
    for (adapter, body) in bodies(&request(part)) {
        let blocks = blocks(&body);
        assert!(
            blocks[1].starts_with("Input step:a@1 (from an earlier step of this run):"),
            "{adapter}: {}",
            blocks[1]
        );
        assert!(!blocks[1].contains("Note from the owner"), "{adapter}");
    }
}
