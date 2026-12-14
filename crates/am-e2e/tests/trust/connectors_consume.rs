//! Story 4.32 (4.7b) trust test (AD-39, AD-36, AD-10): a workflow step
//! whose config names `inputs: [source:<id>]` reads, through `agentic run`,
//! only the records new since its last successful run; its per-step cursor
//! advances in the step's commit, so a second run with no new file reads
//! zero records, and a failed step does not advance it.
//!
//! On the drop-folder fixture (`consume` reads `drops` on the seat
//! `keeper`, a local model), every model a FakeLlm. No network, no real
//! model. Written before the key exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

use std::sync::Arc;

use am_app::cli::RunContext;
use am_config::ModelRef;
use am_domain::{LlmProvider, Part, ProviderError, UntrustedContent};
use am_testkit::{FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use drop_rig::{Env, Ran, sha256};

const SOURCE: &str = "drops";

/// `agentic run consume` on the fixture, every model served by `llm`.
async fn run_read(env: &Env, llm: &Arc<FakeLlm>) -> Ran {
    let served = llm.clone();
    let providers: am_app::cli::Providers =
        Arc::new(move |_model: &ModelRef| Ok(served.clone() as Arc<dyn LlmProvider>));
    let ctx = RunContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new(drop_rig::HOST)),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(providers),
        clock: am_testkit::FakeClock::at("2026-12-14T09:00:00Z"),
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

fn answers(text: &str) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![ScriptedTurn::text(text)]))
}

/// The labels of the record parts of `llm`'s request `i`.
fn record_labels(llm: &FakeLlm, i: usize) -> Vec<String> {
    let request = &llm.requests()[i];
    let mut out: Vec<String> = request
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter_map(|p| match p {
            Part::Untrusted(d) if d.label().starts_with("source:") => Some(d.label().to_string()),
            _ => None,
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The fenced text of the record part labelled `label` in request `i`.
fn record_text(llm: &FakeLlm, i: usize, label: &str) -> String {
    llm.requests()[i]
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter_map(|p| match p {
            Part::Untrusted(d) if d.label() == label => match d.content() {
                UntrustedContent::Text(t) => Some(t.clone()),
                UntrustedContent::File(_) => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn label(name: &str, bytes: &[u8]) -> String {
    format!("source:{SOURCE}/{name}@{}", sha256(bytes))
}

#[tokio::test]
async fn a_second_run_with_no_new_file_reads_zero_records() {
    let env = Env::new();
    env.put(SOURCE, "one.txt", b"first dropped words\n");
    env.put(SOURCE, "two.md", b"# second dropped words\n");
    let loaded = env.load(SOURCE).await;
    assert_eq!(loaded.code, 0, "{}", loaded.all());

    let llm = answers("read");
    let first = run_read(&env, &llm).await;
    assert_eq!(first.code, 0, "{}", first.all());
    assert_eq!(
        record_labels(&llm, 0),
        vec![
            label("one.txt", b"first dropped words\n"),
            label("two.md", b"# second dropped words\n"),
        ]
    );
    assert!(
        record_text(&llm, 0, &label("one.txt", b"first dropped words\n"))
            .contains("first dropped words")
    );
    let cursor = env
        .reader()
        .source_cursor("consume", "read", SOURCE)
        .unwrap();
    let last = env.records(SOURCE).last().unwrap().seq;
    assert_eq!(cursor, last, "the cursor moved in the step's commit");

    let second = run_read(&env, &llm).await;
    assert_eq!(second.code, 0, "{}", second.all());
    assert!(
        record_labels(&llm, 1).is_empty(),
        "zero records the second time"
    );

    // A file dropped and loaded later is the only one the next run reads.
    env.put(SOURCE, "three.txt", b"third dropped words\n");
    assert_eq!(env.load(SOURCE).await.code, 0);
    let third = run_read(&env, &llm).await;
    assert_eq!(third.code, 0, "{}", third.all());
    assert_eq!(
        record_labels(&llm, 2),
        vec![label("three.txt", b"third dropped words\n")]
    );
}

#[tokio::test]
async fn a_failed_step_does_not_advance_its_cursor() {
    let env = Env::new();
    env.put(SOURCE, "one.txt", b"words the step fails on\n");
    assert_eq!(env.load(SOURCE).await.code, 0);

    let failing = Arc::new(FakeLlm::new(vec![ScriptedTurn::fail(
        ProviderError::Protocol("the model broke".into()),
    )]));
    let failed = run_read(&env, &failing).await;
    assert_ne!(failed.code, 0, "{}", failed.all());
    assert!(failing.calls() >= 1);
    assert_eq!(
        env.reader()
            .source_cursor("consume", "read", SOURCE)
            .unwrap(),
        0,
        "a failed step leaves its cursor"
    );

    let llm = answers("read");
    let ok = run_read(&env, &llm).await;
    assert_eq!(ok.code, 0, "{}", ok.all());
    assert_eq!(
        record_labels(&llm, 0),
        vec![label("one.txt", b"words the step fails on\n")],
        "the next run reads the record again"
    );
}
