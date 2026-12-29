//! Trust test, RULE-8, the drop-folder case (story 4.32, 4.7b; AD-10,
//! AD-30, AD-31, AD-39; final review F7c; story 9 extends the pack).
//!
//! Story 4.7's load stores a PDF, an xlsx, a docx, a PNG and a text file
//! dropped in the Source `drops` (owner seat `keeper`), then a step whose
//! plan reads that Source (`source_inputs`) runs on a FakeLlm:
//!
//! - on a model on this Mac whose chips read PDF and images, the PDF and
//!   the PNG reach the recorded request as native file parts; the xlsx and
//!   the docx get the worded refusal and none of their bytes is sent; the
//!   text file's text is fenced;
//! - every record appears in the step's journal prompt as an untrusted part
//!   whose label names the file and its sha256, has one `record` edge, and
//!   makes the step tainted;
//! - a PDF whose extract is marked incomplete carries that notice in its
//!   fence;
//! - on a cloud Account's model, with no two-step confirmation (story 4.17
//!   has not shipped), every record gets the worded refusal and zero bytes
//!   of any record, or its name, are sent: the model is never called.
//!
//! FakeLlm only; no network, no real model. Written before the slot.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

use std::sync::Arc;

use am_domain::money::{CallPrice, Rate};
use am_domain::{ModelCapabilities, Part, Taint, UntrustedContent};
use am_engine::run::{RunMoney, RunOutcome, SourceInputs, StepPlan, run_plan};
use am_store::PromptKind;
use am_testkit::{FakeLlm, ScriptedTurn};
use drop_rig::{Env, five, sha256};
use support::*;
use tokio_util::sync::CancellationToken;

const SOURCE: &str = "drops";
const TAG: &str = "rule08-canary-71c4";
const CHARS_MISSING: &str = "incomplete: some characters couldn't be decoded";

/// A model on this Mac whose chips read PDF and images.
fn reader_of_pdf_and_images(turns: &[&str]) -> Arc<FakeLlm> {
    Arc::new(
        FakeLlm::new(turns.iter().map(|t| ScriptedTurn::text(*t)).collect()).with_capabilities(
            ModelCapabilities {
                reads_pdf: true,
                reads_images: true,
                ..Default::default()
            },
        ),
    )
}

/// `step` reading the Source `drops` through the record copies of `env`.
fn consuming(env: &Env, step: StepPlan) -> StepPlan {
    StepPlan {
        seat: "keeper".into(),
        source_inputs: Some(SourceInputs {
            sources: vec![SOURCE.into()],
            files: Arc::new(am_connectors::RecordCopies::new(&env.layout)),
            max_records: None,
        }),
        ..step
    }
}

/// Story 5.9 (DR-361): `limits.max_records` is the most records one attempt
/// reads, oldest first; the cursor stops at the last one read, so the next
/// run takes the next ones and none is skipped or read twice.
#[tokio::test]
async fn a_step_reads_at_most_its_max_records_and_the_next_run_goes_on() {
    let env = Env::confirmed();
    loaded(&env).await;
    let seqs: Vec<i64> = env.records(SOURCE).iter().map(|r| r.seq).collect();
    let mut read_so_far = 0;
    for count in [2, 2, 1, 0] {
        let llm = reader_of_pdf_and_images(&["read them"]);
        let mut limited = consuming(&env, step("read", llm.clone()));
        limited.source_inputs.as_mut().unwrap().max_records = Some(2);
        let outcome = run(&env, plan(vec![limited])).await;
        assert_eq!(outcome.status, "succeeded", "{outcome:?}");
        read_so_far += count;
        let cursor = env.reader().source_cursor("wf", "read", SOURCE).unwrap();
        assert_eq!(cursor, seqs[read_so_far - 1], "after {read_so_far}");
        let j = journal(&env.layout.state_db());
        let edges: usize = j
            .inputs
            .values()
            .map(|inputs| inputs.iter().filter(|i| i.kind == "record").count())
            .sum();
        assert_eq!(edges, read_so_far, "each record is read once");
    }
}

/// The limit is over every Source of the step together, oldest first: with
/// the records of two loaded in turns, each attempt takes the next two of
/// both, and neither waits for the other to be read out.
#[tokio::test]
async fn the_oldest_records_of_every_source_come_first() {
    const OTHER: &str = "kept";
    let env = Env::confirmed();
    let mut order = Vec::new();
    for (i, source) in [SOURCE, OTHER, OTHER, SOURCE].into_iter().enumerate() {
        env.put(
            source,
            &format!("note-{i}.txt"),
            format!("note {i}").as_bytes(),
        );
        let ran = env.load(source).await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        let seq = env.records(source).iter().map(|r| r.seq).max().unwrap();
        order.push((source, seq));
    }
    assert!(order.is_sorted_by_key(|(_, seq)| *seq), "{order:?}");
    for read in [2, 4] {
        let llm = reader_of_pdf_and_images(&["read them"]);
        let mut limited = consuming(&env, step("read", llm.clone()));
        let inputs = limited.source_inputs.as_mut().unwrap();
        inputs.sources = vec![SOURCE.into(), OTHER.into()];
        inputs.max_records = Some(2);
        let outcome = run(&env, plan(vec![limited])).await;
        assert_eq!(outcome.status, "succeeded", "{outcome:?}");
        for source in [SOURCE, OTHER] {
            let last = order[..read].iter().rfind(|(s, _)| *s == source).unwrap().1;
            let cursor = env.reader().source_cursor("wf", "read", source).unwrap();
            assert_eq!(cursor, last, "{source} after {read}: {order:?}");
        }
    }
}

/// The five files loaded by story 4.7's load; their names and bytes.
async fn loaded(env: &Env) -> Vec<(String, Vec<u8>)> {
    let files = five(TAG);
    for (name, bytes) in &files {
        env.put(SOURCE, name, bytes);
    }
    let ran = env.load(SOURCE).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.records(SOURCE).len(), 5, "{}", ran.all());
    files
}

async fn run(env: &Env, plan_: am_engine::run::RunPlan) -> RunOutcome {
    let opened = env.open();
    run_plan(
        &opened.store,
        owner(),
        "manual",
        &plan_,
        CancellationToken::new(),
    )
    .await
    .unwrap()
}

fn label(name: &str, bytes: &[u8]) -> String {
    format!("source:{SOURCE}/{name}@{}", sha256(bytes))
}

/// Every file part of `request`: (label, name, media type, bytes).
fn file_parts(request: &am_domain::ChatRequest) -> Vec<(String, String, String, Vec<u8>)> {
    let mut out = Vec::new();
    for m in &request.messages {
        for p in &m.parts {
            if let Part::Untrusted(d) = p
                && let UntrustedContent::File(f) = d.content()
            {
                out.push((
                    d.label().to_string(),
                    f.name.clone(),
                    f.media_type.clone(),
                    f.bytes.clone(),
                ));
            }
        }
    }
    out
}

/// The fenced text parts of `request` labelled `label`, joined.
fn fenced_texts(request: &am_domain::ChatRequest, label: &str) -> String {
    let mut out = Vec::new();
    for m in &request.messages {
        for p in &m.parts {
            if let Part::Untrusted(d) = p
                && d.label() == label
                && let UntrustedContent::Text(t) = d.content()
            {
                out.push(t.clone());
            }
        }
    }
    out.join("\n")
}

/// Whether any part of `request` (text or file bytes) holds `needle`.
fn holds(request: &am_domain::ChatRequest, needle: &[u8]) -> bool {
    let within = |hay: &[u8]| hay.windows(needle.len()).any(|w| w == needle);
    request.system.iter().any(|i| within(i.text().as_bytes()))
        || request.messages.iter().any(|m| {
            m.parts.iter().any(|p| match p {
                Part::Untrusted(d) => match d.content() {
                    UntrustedContent::Text(t) => within(t.as_bytes()),
                    UntrustedContent::File(f) => within(&f.bytes),
                },
                other => within(part_text(other).as_bytes()),
            })
        })
}

#[tokio::test]
async fn files_the_model_reads_go_as_file_parts_and_the_rest_are_refused_with_zero_bytes() {
    let env = Env::confirmed();
    let files = loaded(&env).await;
    let llm = reader_of_pdf_and_images(&["read them"]);
    let outcome = run(&env, plan(vec![consuming(&env, step("read", llm.clone()))])).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(llm.calls(), 1);
    let request = llm.requests()[0].clone();
    let bytes_of = |name: &str| files.iter().find(|(n, _)| n == name).unwrap().1.clone();

    // The PDF and the PNG as native file parts, under their own labels.
    let parts = file_parts(&request);
    let mut sent: Vec<&str> = parts.iter().map(|p| p.1.as_str()).collect();
    sent.sort();
    assert_eq!(sent, vec!["picture.png", "report.pdf"], "{parts:#?}");
    for (lbl, name, media, bytes) in &parts {
        assert_eq!(*lbl, label(name, &bytes_of(name)), "{name}");
        assert_eq!(*bytes, bytes_of(name), "{name}: the file as dropped");
        let want = if name == "report.pdf" {
            "application/pdf"
        } else {
            "image/png"
        };
        assert_eq!(media, want);
    }

    // The xlsx and the docx: the worded refusal in their fence, and none
    // of their bytes anywhere in the request.
    for name in ["sheet.xlsx", "letter.docx"] {
        let bytes = bytes_of(name);
        let fence = fenced_texts(&request, &label(name, &bytes));
        assert!(fence.contains(name), "{name}: {fence}");
        assert!(fence.contains(&sha256(&bytes)), "{name}: {fence}");
        assert!(
            fence.contains("not sent") && fence.contains("0 bytes"),
            "{name}: the worded refusal: {fence}"
        );
        // A distinctive slice of the file (past the zip header).
        let tail = &bytes[bytes.len().saturating_sub(24)..];
        assert!(!holds(&request, tail), "{name}: no byte of it is sent");
    }

    // The text file: its text inside its own fence, with name and hash.
    let notes = bytes_of("notes.txt");
    let fence = fenced_texts(&request, &label("notes.txt", &notes));
    assert!(fence.contains(&format!("plain notes {TAG}")), "{fence}");
    assert!(fence.contains("notes.txt") && fence.contains(&sha256(&notes)));
    // Never outside a fence: no instruction or trusted part holds the tag.
    for p in carriers(&request, TAG) {
        assert!(matches!(p, Part::Untrusted(_)), "fenced only: {p:?}");
    }

    // The journal: each record as an untrusted prompt part naming the file
    // and its hash, one `record` edge each, and the step tainted.
    let j = journal(&env.layout.state_db());
    let read = j.steps.iter().find(|s| s.step_key == "read").unwrap();
    assert_eq!(read.taint, Taint::Tainted);
    let prompt = &j.prompt[&read.id];
    let edges: Vec<_> = j.inputs[&read.id]
        .iter()
        .filter(|i| i.kind == "record")
        .collect();
    assert_eq!(edges.len(), 5, "{edges:#?}");
    for (name, bytes) in &files {
        let lbl = label(name, bytes);
        assert!(
            prompt.iter().any(|p| p.label == lbl
                && p.kind == PromptKind::Untrusted
                && p.taint == Taint::Tainted),
            "{name} in the journal prompt: {prompt:#?}"
        );
        assert!(
            edges
                .iter()
                .any(|e| e.label == lbl && e.taint == Taint::Tainted)
        );
        // Never the text in the journal's prompt parts.
        assert!(
            prompt
                .iter()
                .all(|p| !p.text.as_deref().unwrap_or("").contains(TAG))
        );
    }
}

/// A PDF whose extract is marked incomplete carries that notice in its
/// fence (`about:<label>`), beside the file part.
#[tokio::test]
async fn an_incomplete_pdf_carries_its_notice_in_the_fence() {
    let env = Env::confirmed();
    let map = [("0001", "0041"), ("0002", "0042"), ("0003", "0043")];
    let pdf = type0_pdf(&map, "0001000200030005");
    env.put(SOURCE, "partial.pdf", &pdf);
    let ran = env.load(SOURCE).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let record = &env.records(SOURCE)[0];
    assert_eq!(record.notice.as_deref(), Some(CHARS_MISSING));
    let llm = reader_of_pdf_and_images(&["read it"]);
    let outcome = run(&env, plan(vec![consuming(&env, step("read", llm.clone()))])).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let request = llm.requests()[0].clone();
    // The file part carries the record's label; its description, beside
    // it, `about:<label>`.
    let fence = fenced_texts(&request, &format!("about:{}", label("partial.pdf", &pdf)));
    assert!(fence.contains(CHARS_MISSING), "{fence}");
    assert!(fence.contains("partial.pdf") && fence.contains(&sha256(&pdf)));
    assert_eq!(file_parts(&request).len(), 1);
}

/// The money of a run with a cloud step: EUR at a fake rate.
fn eur() -> RunMoney {
    RunMoney {
        rate: Rate {
            currency: "EUR".into(),
            company_micro_per_usd: Some(920_000),
            snapshot: "c".repeat(64),
            prices_updated: Some("2026-11-20".into()),
        },
        timezone: jiff::tz::TimeZone::UTC,
        week_start: jiff::civil::Weekday::Monday,
        budgets: Default::default(),
    }
}

fn cloud() -> CallPrice {
    CallPrice {
        input_micro_usd_per_mtok: 3_000_000,
        output_micro_usd_per_mtok: 15_000_000,
        local: false,
    }
}

/// With a cloud Account's model and no two-step confirmation, every
/// record gets the worded refusal and nothing of any record is sent: the
/// model is never called, the step does not start, and its cursor stays.
#[tokio::test]
async fn on_a_cloud_model_every_record_is_refused_and_zero_bytes_are_sent() {
    let env = Env::confirmed();
    let files = loaded(&env).await;
    let llm = reader_of_pdf_and_images(&["must not be called"]);
    let cloudy = StepPlan {
        price: Some(cloud()),
        max_output_tokens: Some(1_024),
        ..consuming(&env, step("read", llm.clone()))
    };
    let mut p = plan(vec![cloudy]);
    p.money = eur();
    let outcome = run(&env, p).await;
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(llm.calls(), 0, "nothing was sent");
    let j = journal(&env.layout.state_db());
    let failure = j
        .items
        .iter()
        .find(|i| i.kind == am_domain::InboxKind::Failure)
        .expect("a Failure item");
    let words = format!("{} {}", failure.title, failure.body.words());
    assert!(words.contains("two-step"), "{words}");
    assert!(words.contains("0 bytes"), "{words}");
    for (name, bytes) in &files {
        // Each record is named by its hash, never by its (untrusted) name.
        assert!(words.contains(&sha256(bytes)[..12]), "{name}: {words}");
        assert!(!words.contains(name.as_str()), "{name}: {words}");
    }
    // The step did not succeed, so its cursor did not move.
    let reader = env.reader();
    assert_eq!(reader.source_cursor("wf", "read", SOURCE).unwrap(), 0);
}

/// A seat on this Mac with a cloud fallback is refused too: a record could
/// leave the Mac on the fallback.
#[tokio::test]
async fn a_cloud_fallback_refuses_the_records_too() {
    let env = Env::confirmed();
    loaded(&env).await;
    let own = reader_of_pdf_and_images(&["must not be called"]);
    let fallback = reader_of_pdf_and_images(&["must not be called either"]);
    let s = StepPlan {
        fallbacks: vec![am_engine::run::ModelLink {
            account: "cloudy".into(),
            model: "cloud-model".into(),
            display: "Cloudy › cloud-model".into(),
            provider: fallback.clone(),
            price: cloud(),
        }],
        ..consuming(&env, step("read", own.clone()))
    };
    let mut p = plan(vec![s]);
    p.money = eur();
    let outcome = run(&env, p).await;
    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(own.calls() + fallback.calls(), 0);
}

/// A one-page PDF drawing `shown` (hex CIDs) in a Type0 font whose
/// ToUnicode map covers only `map` (connectors_pdf_warnings' builder).
fn type0_pdf(map: &[(&str, &str)], shown: &str) -> Vec<u8> {
    let content = format!("BT /Ft 12 Tf 72 720 Td <{shown}> Tj ET");
    let lines: Vec<String> = map.iter().map(|(c, u)| format!("<{c}> <{u}>")).collect();
    let cmap = format!(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n{} beginbfchar\n{}\nendbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend",
        lines.len(),
        lines.join("\n")
    );
    extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Ft 4 0 R >> >> /Contents 6 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /Type0 /BaseFont /Plain /Encoding /Identity-H /DescendantFonts [5 0 R] /ToUnicode 7 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Plain /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /CIDToGIDMap /Identity /DW 500 >>".to_vec(),
        extract::stream_obj("", content.as_bytes()),
        extract::stream_obj("", cmap.as_bytes()),
    ])
}
