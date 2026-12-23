//! Story 4.50, owner answers of 2026-12-23 (register DR-183): the price file
//! holds one price per model, and two shipped models cost more past a prompt
//! length. A call past that length is refused before anything is reserved or
//! sent, in one sentence naming the model and the limit, and no fallback is
//! tried. Text is counted as the window check counts it
//! (`count::window_tokens`); a file that is not text cannot be counted, so a
//! call holding one is refused. No network, no real model. Written first.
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

/// The threshold in plain text: 2.4 bytes a token with the prompt's own
/// words, so just under 240,000 bytes of input for the 100,000-token limit
/// and just under 652,800 for the 272,000-token one.
#[tokio::test(start_paused = true)]
async fn the_plain_text_threshold_is_about_240_000_and_652_800_bytes() {
    for (limit, bytes) in [(100_000, 240_000), (272_000, 652_800)] {
        let most = most_bytes(limit).await;
        assert!((bytes - 1_000..bytes).contains(&most), "{limit}: {most}");
    }
}

fn file(name: &str, media_type: &str, bytes: usize) -> UntrustedData {
    UntrustedData::file(
        format!("file:{name}@0000"),
        am_domain::FilePart {
            name: name.into(),
            media_type: media_type.into(),
            bytes: vec![b'a'; bytes],
        },
    )
}

/// A provider whose model reads PDFs and images.
fn reads_files() -> std::sync::Arc<Scripted> {
    let caps = am_domain::ModelCapabilities {
        reads_pdf: true,
        reads_images: true,
        ..Default::default()
    };
    Scripted::reading("cloud-a", vec![ok("ok")], caps)
}

/// Review round 1: a PDF is billed by its pages and an image by its pixels,
/// and the engine reads neither, so their bytes say nothing of the limit (40
/// pages in 200 KB are about 120,000 tokens). A call holding one is refused
/// whatever its size, in words that say why.
#[tokio::test(start_paused = true)]
async fn a_pdf_or_image_the_engine_cannot_count_is_refused() {
    for (model, _, written) in LIMITED {
        for (name, media_type, bytes) in [
            ("forty-pages.pdf", "application/pdf", 200_000),
            ("one-page.pdf", "application/pdf", 900),
            ("photo.png", "image/png", 900),
        ] {
            let p = project();
            let a = reads_files();
            let mut s = on(&a, model, cloud(), vec![], 10);
            s.inputs.push(file(name, media_type, bytes));
            let outcome = run(&p, s).await;
            assert_eq!(outcome.status, "failed", "{model} {name}: {outcome:?}");
            assert_eq!(a.calls(), 0, "{model} {name}: nothing was sent");
            let j = journal(&p.db, &outcome.run_id);
            assert!(j.calls.is_empty() && j.ledger.is_empty(), "{name}");
            let words = j.failure().body.words().to_string();
            assert!(
                words.contains(&format!("Cloud › {model} was not called")),
                "{words}"
            );
            assert!(
                words.contains("holds a file whose tokens the app cannot count"),
                "{words}"
            );
            assert!(
                words.contains(&format!("its limit of {written} prompt tokens")),
                "{words}"
            );
            assert!(words.contains("nothing was sent"), "{words}");
        }
    }
}

/// A text file counts as its text; and a PDF is no reason to refuse a model
/// with no limit, or one on this Mac.
#[tokio::test(start_paused = true)]
async fn a_text_file_or_a_model_with_no_limit_is_not_refused_for_its_file() {
    for (model, price, name, media_type) in [
        ("claude-haiku-5-5", cloud(), "notes.txt", "text/plain"),
        ("claude-sonnet-5-5", cloud(), "scan.pdf", "application/pdf"),
        ("claude-haiku-5-5", local(), "scan.pdf", "application/pdf"),
    ] {
        let p = project();
        let a = reads_files();
        let mut s = on(&a, model, price, vec![], 10);
        s.inputs.push(file(name, media_type, 200_000));
        let outcome = run(&p, s).await;
        assert_eq!(outcome.status, "succeeded", "{model} {name}: {outcome:?}");
        assert_eq!(a.calls(), 1);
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
