//! Story 4.50, owner answers of 2026-12-23 (register DR-183): the price file
//! holds one price per model, and two shipped models cost more past a prompt
//! length. A call past that length is refused before anything is reserved or
//! sent, in one sentence naming the model and the limit, and no fallback is
//! tried. The count is the window check's (`count::window_tokens`), so it
//! errs towards refusing. No network, no real model. Written first.
#![forbid(unsafe_code)]

mod common;

use am_domain::UntrustedData;
use am_domain::money::CallPrice;
use am_engine::count::window_tokens;
use am_engine::run::{ModelLink, RunOutcome, StepPlan, run_plan};
use common::*;
use tokio_util::sync::CancellationToken;

/// The model, its limit in prompt tokens, and the limit as it is written.
const LIMITED: [(&str, u64, &str); 2] = [
    ("claude-haiku-5-5", 100_000, "100,000"),
    ("gpt-6.1-terra", 272_000, "272,000"),
];

fn cloud() -> CallPrice {
    priced(100_000, 500_000)
}

/// The step on `model`, with `bytes` bytes of input text.
fn on(
    provider: &std::sync::Arc<Scripted>,
    model: &str,
    price: CallPrice,
    fallbacks: Vec<ModelLink>,
    bytes: usize,
) -> StepPlan {
    let mut s = step_on("work", provider, price, fallbacks);
    s.model = model.into();
    s.display = format!("Cloud › {model}");
    s.inputs = vec![UntrustedData::text("input:long", "a".repeat(bytes))];
    s
}

async fn run(p: &Project, step: StepPlan) -> RunOutcome {
    run_plan(
        &p.store,
        owner(),
        "manual",
        &plan(vec![step], limits_with(Zero)),
        CancellationToken::new(),
    )
    .await
    .unwrap()
}

/// The counted tokens of the step's request with `bytes` bytes of input, on
/// a model with no limit.
async fn counted(bytes: usize) -> u64 {
    let p = project();
    let a = Scripted::new("cloud-a", vec![ok("ok")]);
    let outcome = run(&p, on(&a, "model-0", cloud(), vec![], bytes)).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    window_tokens(&a.seen()[0].request)
}

/// The most bytes of input whose request counts at most `limit` tokens:
/// three bytes a token on top of what the request counts with one byte, both
/// before the 25% margin, and up to two bytes that round into the last token.
async fn most_bytes(limit: u64) -> usize {
    let before_margin = |n: u64| n * 4 / 5;
    let left = before_margin(limit) - before_margin(counted(1).await);
    let mut bytes = 1 + 3 * left as usize;
    while counted(bytes + 1).await <= limit {
        bytes += 1;
    }
    bytes
}

/// At the limit the call is sent; one byte more and it is refused: no call
/// row, no ledger entry, no request, no switch, and a Failure item whose
/// sentence names the model and the limit.
#[tokio::test(start_paused = true)]
async fn a_prompt_past_the_limit_is_refused_before_it_is_reserved_or_sent() {
    for (model, limit, written) in LIMITED {
        let bytes = most_bytes(limit).await;
        assert_eq!(counted(bytes).await, limit, "the exact limit is reached");

        let p = project();
        let a = Scripted::new("cloud-a", vec![ok("ok")]);
        let outcome = run(&p, on(&a, model, cloud(), vec![], bytes)).await;
        assert_eq!(outcome.status, "succeeded", "{model} at its limit");
        assert_eq!(a.calls(), 1);

        let p = project();
        let a = Scripted::new("cloud-a", vec![ok("never")]);
        let b = Scripted::new("cloud-b", vec![ok("never")]);
        let next = vec![link(&b, "model-1", "Link One", cloud())];
        let outcome = run(&p, on(&a, model, cloud(), next, bytes + 1)).await;
        assert_eq!(outcome.status, "failed", "{model} past its limit");
        assert_eq!((a.calls(), b.calls()), (0, 0), "{model}: nothing was sent");
        let j = journal(&p.db, &outcome.run_id);
        assert!(j.calls.is_empty(), "nothing reserved: {:#?}", j.calls);
        assert!(j.ledger.is_empty(), "{:#?}", j.ledger);
        assert!(switches(&p.db).is_empty(), "no fallback is tried");
        let words = j.failure().body.words().to_string();
        assert!(
            words.contains(&format!("Cloud › {model} was not called")),
            "{words}"
        );
        assert!(
            words.contains(&format!("over its limit of {written} prompt tokens")),
            "{words}"
        );
        assert!(words.contains("nothing was sent"), "{words}");
        assert!(words.contains("Shorten the step's input"), "{words}");
    }
}

/// The limit holds on whichever link has the model: a fallback past it is
/// refused after the step's own model failed.
#[tokio::test(start_paused = true)]
async fn a_fallback_past_its_limit_is_refused_too() {
    for (model, limit, written) in LIMITED {
        let p = project();
        let a = Scripted::new("cloud-a", vec![http(400)]);
        let b = Scripted::new("cloud-b", vec![ok("never")]);
        let next = vec![link(&b, model, "Link One", cloud())];
        let outcome = run(&p, on(&a, "model-0", cloud(), next, limit as usize * 3)).await;
        assert_eq!(outcome.status, "failed", "{outcome:?}");
        assert_eq!((a.calls(), b.calls()), (1, 0));
        let j = journal(&p.db, &outcome.run_id);
        assert_eq!(j.calls.len(), 1, "only the first link's call");
        let words = j.failure().body.words().to_string();
        assert!(words.contains("Link One was not called"), "{words}");
        assert!(words.contains(written), "{words}");
        assert_settled_once(&p.db, &outcome.run_id);
    }
}

/// Only those two models have a limit, and only where a call costs money: a
/// server on this Mac is priced at 0 whatever its model is called.
#[tokio::test(start_paused = true)]
async fn another_model_or_a_free_one_has_no_limit() {
    let bytes = 272_000 * 3;
    for (model, price) in [
        ("claude-sonnet-5-5", cloud()),
        ("gpt-6.1-terra", local()),
        ("claude-haiku-5-5", local()),
    ] {
        let p = project();
        let a = Scripted::new("cloud-a", vec![ok("ok")]);
        let outcome = run(&p, on(&a, model, price, vec![], bytes)).await;
        assert_eq!(outcome.status, "succeeded", "{model}: {outcome:?}");
        assert_eq!(a.calls(), 1);
    }
}
