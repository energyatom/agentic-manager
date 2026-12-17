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
    run_workflow(env, llm, "consume").await
}

/// `agentic run <workflow>` on the fixture, every model served by `llm`.
async fn run_workflow(env: &Env, llm: &Arc<FakeLlm>, workflow: &str) -> Ran {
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
        workflow.to_string(),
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
    let env = Env::confirmed();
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
    let env = Env::confirmed();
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

/// Review round 1: the real endpoint-to-local mapping, through `agentic
/// run` and this Mac's Accounts file (never a price set by hand). The seat
/// on an Account pinned at a host off this Mac is refused, and
/// nothing of any record is sent: until 4.18 that refusal is the run
/// plan's (`callable_before_4_18`), not 4.32's, so this part only pins the
/// mapping. Round 2, finding 6, is 4.32's own: the reserved `local-ollama`
/// Account (loopback) serving an Ollama cloud model (`:cloud` tag) is
/// callable, and the records are refused to it with zero bytes sent.
///
/// Story 4.17b, PR 211 review round 1, item 2 (owner question 12): a
/// keyless `openai-compatible` Account at `http://127.0.0.1:<port>` (not a
/// reserved one) now counts as off this Mac for records too, since the app
/// cannot check what such a server forwards to: it is refused with 0 bytes
/// and never called. The reserved `local-lmstudio` (the fixture's own seat)
/// still reads the records.
///
/// PR 211 review round 2: the refusal is about records only. The same
/// keyless loopback Account on a step with no Source input is still
/// callable, its call on this Mac and priced 0.
#[tokio::test]
async fn records_reach_only_a_checked_model_on_this_mac() {
    let env = Env::confirmed();
    env.put(SOURCE, "one.txt", b"words for the pinned endpoint\n");
    assert_eq!(env.load(SOURCE).await.code, 0);
    let file = env.places.user.accounts_file();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        "schema_version: 2\naccounts:\n  - id: box\n    provider: openai-compatible\n    name: A server on this Mac\n    base_url: http://127.0.0.1:8080/v1\n  - id: hosted\n    provider: openai-compatible\n    name: A hosted server\n    base_url: https://models.example/v1\n",
    )
    .unwrap();
    let seat = env.root.join("seats/keeper.md");
    let original = std::fs::read_to_string(&seat).unwrap();
    // Story 4.18a: each hand edit below (a seat's Account, a new workflow)
    // is a change no person approved, and a new Account is a widening the
    // hold refuses before any Account's own check. The owner confirms each
    // edit (`owner_confirms_files`, standing for the owner's Reload), so the
    // runs still meet each Account's own refusal.
    let on = |account: &str| {
        std::fs::write(
            &seat,
            original.replace("account: local-lmstudio", &format!("account: {account}")),
        )
        .unwrap();
        env.owner_confirms_files();
    };

    on("hosted");
    let llm = answers("read");
    let refused = run_read(&env, &llm).await;
    assert_ne!(refused.code, 0, "{}", refused.all());
    assert_eq!(llm.calls(), 0, "nothing is sent off this Mac");
    assert!(!refused.all().contains("words for the pinned endpoint"));

    // An Ollama cloud model behind the loopback endpoint.
    std::fs::write(
        &seat,
        original
            .replace("account: local-lmstudio", "account: local-ollama")
            .replace("model: example-local", "model: gpt-oss:120b-cloud"),
    )
    .unwrap();
    env.owner_confirms_files();
    let forwarded = run_read(&env, &llm).await;
    assert_ne!(forwarded.code, 0, "{}", forwarded.all());
    assert!(forwarded.all().contains("0 bytes"), "{}", forwarded.all());
    assert_eq!(llm.calls(), 0, "nothing is sent to a forwarding model");

    // Review round 1 of PR 211, item 2: a keyless loopback Account is a
    // server on this Mac whose model the app cannot check.
    on("box");
    let unchecked = run_read(&env, &llm).await;
    assert_ne!(unchecked.code, 0, "{}", unchecked.all());
    assert!(unchecked.all().contains("0 bytes"), "{}", unchecked.all());
    assert!(
        unchecked
            .all()
            .contains("or a server on this Mac whose model the app cannot check"),
        "the refusal names the unchecked server: {}",
        unchecked.all()
    );
    assert!(!unchecked.all().contains("words for the pinned endpoint"));
    assert_eq!(llm.calls(), 0, "nothing is sent to an unchecked server");

    // The same Account on a step with no Source input: callable, local,
    // priced 0 (round 2).
    std::fs::write(
        env.root.join("workflows/plain.yaml"),
        "schema_version: 2\nname: Plain\nteam: core\ndescription: One step with no Source input.\nsteps:\n  - id: say\n    seat: keeper\n    instruction: Say hello in one word.\n",
    )
    .unwrap();
    env.owner_confirms_files();
    let plain = run_workflow(&env, &llm, "plain").await;
    assert_eq!(plain.code, 0, "{}", plain.all());
    assert_eq!(llm.calls(), 1, "the unchecked server is still called");
    assert!(record_labels(&llm, 0).is_empty());
    let run_id = plain
        .out
        .lines()
        .find_map(|l| l.strip_prefix("run ")?.split_whitespace().next())
        .unwrap_or_else(|| panic!("no `run <id>` line: {}", plain.all()))
        .to_string();
    let ledger = env.reader().ledger_for_run(&run_id).unwrap();
    assert_eq!(ledger.len(), 1, "{ledger:?}");
    assert_eq!(ledger[0].local, Some(true), "{ledger:?}");
    assert_eq!(ledger[0].reserved_micro_usd, 0, "{ledger:?}");
    assert_eq!(ledger[0].settled_micro_usd, Some(0), "{ledger:?}");

    // The reserved Account, the fixture's own seat.
    std::fs::write(&seat, &original).unwrap();
    let sent = run_read(&env, &llm).await;
    assert_eq!(sent.code, 0, "{}", sent.all());
    assert_eq!(llm.calls(), 2);
    assert_eq!(
        record_labels(&llm, 1),
        vec![label("one.txt", b"words for the pinned endpoint\n")]
    );
}
