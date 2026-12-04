//! Story 2.9 ("Models take files"; R7, AD-9, AD-31), matrix row "PDF call
//! usage": a call whose request carries a native file part settles in the
//! ledger under its step like any call. A step whose input is a PDF
//! `FilePart`, on a priced link whose model reads PDF, reports 1,234 input
//! and 56 output tokens; its call's ledger entry settles once, at those
//! tokens' price. Nothing in the ledger changes for file parts: this test
//! pins that (it may pass before the story's code lands).
//!
//! The rig is `tests/common` (`Scripted::reading`, a scripted provider
//! whose model reads the file types it is given). Paused tokio time, no
//! network, no real model.
#![forbid(unsafe_code)]

mod common;

use am_domain::{FilePart, ModelCapabilities, Part, UntrustedData};
use am_engine::run::{RunOutcome, RunPlan, run_plan};
use common::*;
use tokio_util::sync::CancellationToken;

async fn run(p: &Project, plan: &RunPlan) -> RunOutcome {
    run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_pdf_call_settles_its_usage_under_its_step() {
    let p = project();
    let reader = Scripted::reading(
        "cloud-a",
        vec![ok_usage("The report names MARIGOLD.", 1_234, 56)],
        ModelCapabilities {
            reads_pdf: true,
            ..ModelCapabilities::default()
        },
    );
    let mut s = step_on("read", &reader, priced(3_000_000, 15_000_000), vec![]);
    s.inputs = vec![UntrustedData::file(
        "file:report.pdf@0000",
        FilePart {
            name: "report.pdf".into(),
            media_type: "application/pdf".into(),
            bytes: b"%PDF-1.4 fixture".to_vec(),
        },
    )];
    let plan = plan(vec![s], limits_with(Zero));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(reader.calls(), 1);
    let sent = &reader.seen()[0].request;
    assert!(
        sent.messages.iter().flat_map(|m| &m.parts).any(|part| matches!(
            part,
            Part::Untrusted(d) if matches!(d.content(), am_domain::UntrustedContent::File(f) if f.media_type == "application/pdf")
        )),
        "the PDF went to the provider as a file part"
    );
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(j.calls.len(), 1, "{:#?}", j.calls);
    let call = &j.calls[0];
    let step = j
        .steps
        .iter()
        .find(|st| st.id == call.step_run_id)
        .expect("the call's step");
    assert_eq!(step.step_key, "read", "the call is under its step");
    assert_eq!(
        (call.input_tokens, call.output_tokens),
        (Some(1_234), Some(56))
    );
    let entry = j.entry_of(&call.id);
    assert_eq!(entry.state, "settled");
    // 1,234 in at 3.00 and 56 out at 15.00 USD per million tokens:
    // 3,702 + 840 micro-USD.
    assert_eq!(entry.settled_micro_usd, Some(4_542));
    assert_eq!(
        (
            entry.input_micro_usd_per_mtok,
            entry.output_micro_usd_per_mtok
        ),
        (Some(3_000_000), Some(15_000_000))
    );
    assert_settled_once(&p.db, &outcome.run_id);
}
