//! Epic 4 story 33 ('4.33a'), MUST-FIX (b) (PR 195 question 23; AD-10):
//! a Proposal's summary and patch text reach every reader row as
//! untrusted text, and (MUST-FIX (a), DR-367, store half) its
//! `propose_change` call is finished in the Proposal's own transaction.
//!
//! - `ProposalRow.summary` is an `UntrustedText`, tainted, labelled
//!   `proposal:<id>:summary`; `ProposalRow.patches` is an
//!   `UntrustedPatches` whose `text()` is an `UntrustedText` labelled
//!   `proposal:<id>:patches` and whose `Debug` shows no model text;
//!   `edit_ops()` gives the typed patches. (Its `compile_fail` doctests
//!   show it has no `Display` and no `Deref`.)
//! - `RaiseProposal` finishes the call `succeeded` with the receipt as its
//!   untrusted, tainted result labelled `tool:propose_change`, in the same
//!   commit; a refusal leaves the call `issued` and writes nothing; the
//!   test fail point after the insert rolls back the Proposal, its item and
//!   the call's finish together.
//!
//! API pinned in `support/proposal_rig.rs`. Written before the code.
#![forbid(unsafe_code)]

#[path = "support/proposal_rig.rs"]
mod proposal_rig;

use am_domain::Taint;
use am_domain::proposal::PatchOp;
use am_store::UntrustedText;
use proposal_rig::*;

#[test]
fn the_summary_and_the_patches_are_untrusted_text() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[]);

    let summary: &UntrustedText = &p.summary;
    assert!(summary.text.contains(SUMMARY_CANARY));
    assert_eq!(
        summary.taint,
        Taint::Tainted,
        "model text is always tainted"
    );
    assert_eq!(
        summary.label.as_deref(),
        Some(format!("proposal:{}:summary", p.id).as_str())
    );

    let text: UntrustedText = p.patches.text();
    assert_eq!(text.taint, Taint::Tainted);
    assert_eq!(
        text.label.as_deref(),
        Some(format!("proposal:{}:patches", p.id).as_str())
    );
    assert!(text.text.contains(PATCH_CANARY), "{}", text.text);
    assert!(text.text.contains("seats/a-seat.yaml"), "{}", text.text);
    let parsed: serde_json::Value = serde_json::from_str(&text.text).expect("canonical JSON");
    assert!(parsed.is_array());

    let ops = p.patches.edit_ops();
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].file, "seats/a-seat.yaml");
    assert_eq!(
        ops[0].ops,
        vec![PatchOp::Set {
            path: vec!["limits".into(), PATCH_CANARY.into()],
            value_json: "3".into(),
        }]
    );
    assert_eq!(p.patches.len(), 1);
    assert_eq!(p.patches.file_count(), 1);

    let debug = format!("{:?}", p.patches);
    assert!(
        !debug.contains(PATCH_CANARY),
        "Debug shows counts only: {debug}"
    );
    assert!(!debug.contains("seats/a-seat.yaml"), "{debug}");
}

#[test]
fn every_reader_row_carries_the_same_untrusted_text() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[]);
    let reader = r.reader();
    for row in [
        reader.proposal(&p.id).unwrap().unwrap(),
        reader.proposal_by_item(&p.item_id).unwrap().unwrap(),
        reader.proposals(&a.run).unwrap().remove(0),
        reader.approvable_proposals().unwrap().remove(0),
        reader.proposal_card(&p.item_id).unwrap(),
    ] {
        assert_eq!(row.summary, p.summary);
        assert_eq!(row.patches.text(), p.patches.text());
        assert_eq!(row.step_run_id.as_deref(), Some(a.id.as_str()));
        assert_eq!(row.call_seq, Some(1));
    }
}

#[test]
fn the_raise_finishes_its_call_in_the_same_commit() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let call = r.issue(&a, 1, Taint::Clean);
    let id = r
        .raise_as(a.actor(), &a, &call, 1, args(&[]))
        .expect("raised");
    let calls = r.reader().tool_calls(&a.id).unwrap();
    let c = calls.iter().find(|c| c.id == call).expect("the call");
    assert_eq!(c.status, "succeeded");
    assert_eq!(c.result_kind.as_deref(), Some("untrusted"));
    assert_eq!(c.result_label.as_deref(), Some("tool:propose_change"));
    assert_eq!(c.result_text.as_deref(), Some(RECEIPT));
    assert_eq!(c.result_taint, Some(Taint::Tainted));
    assert!(r.reader().proposal(&id).unwrap().is_some());
    let finished = r.entries("tool_call.finished");
    assert_eq!(finished.len(), 1, "{finished:#?}");
    assert_eq!(finished[0]["target"], call.as_str());
    assert_eq!(r.entries("proposal.raised").len(), 1);
    let all = serde_json::to_string(&r.audit()).unwrap();
    assert!(
        !all.contains(RECEIPT),
        "the receipt's words stay out of the audit"
    );
}

#[test]
fn a_refused_raise_leaves_its_call_issued_and_writes_nothing() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let call = r.issue(&a, 1, Taint::Clean);
    let before = r.state();
    // An unknown cited run is refused.
    let unknown = uuid::Uuid::now_v7().to_string();
    assert!(
        r.raise_as(a.actor(), &a, &call, 1, args(&[("run", &unknown)]))
            .is_err()
    );
    assert_eq!(r.state(), before);
    let calls = r.reader().tool_calls(&a.id).unwrap();
    assert_eq!(calls[0].status, "issued");
}

#[test]
fn the_fail_point_after_the_insert_rolls_back_all_three() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let call = r.issue(&a, 1, Taint::Clean);
    let before = r.state();
    am_store::testing::fail_proposal_after_insert(true);
    let e = r.raise_as(a.actor(), &a, &call, 1, args(&[]));
    am_store::testing::fail_proposal_after_insert(false);
    assert!(e.is_err(), "the fail point fails the raise");
    assert_eq!(
        r.state(),
        before,
        "the Proposal, its item and the finish roll back together"
    );
    assert_eq!(r.reader().tool_calls(&a.id).unwrap()[0].status, "issued");
    // The same call raises once the fail point is gone.
    r.raise_as(a.actor(), &a, &call, 1, args(&[]))
        .expect("raised after");
    assert_eq!(r.reader().tool_calls(&a.id).unwrap()[0].status, "succeeded");
}

#[test]
fn a_proposal_id_is_the_engines_uuid_and_never_reused() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[]);
    let b = r.begin(Taint::Clean);
    let call = r.issue(&b, 1, Taint::Clean);
    let before = r.state();
    for id in [p.id.clone(), "not-a-uuid".to_string()] {
        let e = r.store.writer().exec(
            b.actor(),
            am_store::WriteCommand::RaiseProposal {
                step_run_id: b.id.clone(),
                tool_call_id: call.clone(),
                call_seq: 1,
                proposal_id: id.clone(),
                args: args(&[]),
                snapshot_hash: HASH.into(),
                receipt: RECEIPT.into(),
            },
        );
        assert!(e.is_err(), "{id}");
        assert_eq!(r.state(), before, "{id}");
    }
}

/// Review L3 (4.33b): an `UntrustedText`'s `Debug` shows its label, taint
/// and length, never its text, so a `{:?}` of a row or a refusal cannot
/// carry model text into a log.
#[test]
fn untrusted_texts_debug_shows_no_text() {
    let r = rig();
    let p = r.propose(&r.begin(Taint::Clean), &[]);
    for debug in [
        format!("{:?}", p.summary),
        format!("{:?}", p.patches.text()),
        format!("{p:?}"),
    ] {
        assert!(!debug.contains(SUMMARY_CANARY), "{debug}");
        assert!(!debug.contains(PATCH_CANARY), "{debug}");
    }
    let debug = format!("{:?}", p.summary);
    assert!(debug.contains("UntrustedText"), "{debug}");
    assert!(debug.contains("summary"), "the label shows: {debug}");
    assert!(debug.contains("Tainted"), "{debug}");
}
