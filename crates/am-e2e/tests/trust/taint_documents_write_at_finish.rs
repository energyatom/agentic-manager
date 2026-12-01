//! Trust test (AD-10 (c), AD-28, AD-29 as amended 2026-12-01; epic 3 story
//! 20, plan matrix rows 14, 15 and 26; Decision Decision 2): a document version
//! made from a `write_document` call carries, at rest, the attempt's taint
//! as committed at the step's finish, never the write's taint at call
//! time; its one Draft carries the same; only a person dismisses that
//! Draft.
//!
//! | attempt                                   | record | version | Draft |
//! |-------------------------------------------|--------|---------|-------|
//! | clean, writes, finishes                   | 0      | 0       | 0     |
//! | tainted (untrusted plan input), writes    | 1      | 1       | 1     |
//! | clean write, then an error result, finish | 0      | 1       | 1     |
//!
//! The record's taint is read from `document_writes` itself (the at-rest
//! mark). A non-Human resolve cannot be expressed (`resolve_inbox_item`
//! takes a `HumanActor`); the writer's own refusal is 3.21's src unit test.
//!
//! No network, no real model. Written before `write_document` exists.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

use std::sync::Arc;

use am_domain::{Decision, HumanActor, InboxKind, REVIEWER_HAT, Taint};
use am_engine::run::{RunPlan, StepPlan, run_plan};
use am_store::Reader;
use am_tools::write_document::WriteDocument;
use serde_json::json;
use support::*;
use tokio_util::sync::CancellationToken;

const TOOL: &str = "write_document";
const MD: &str = "# Note\n\nthe saved draft\n";

fn doc_plan(steps: Vec<StepPlan>) -> RunPlan {
    RunPlan {
        document_tool: Some(Arc::new(WriteDocument::new())),
        ..plan(steps)
    }
}

fn doc_step(model: Arc<Live>) -> StepPlan {
    StepPlan {
        grants: [TOOL.to_string()].into_iter().collect(),
        ..documenting(step("summarise", model), DOCUMENT)
    }
}

fn save(markdown: &str) -> Turn {
    ask(vec![(
        TOOL,
        json!({ "document": DOCUMENT, "markdown": markdown }),
    )])
}

/// The taints at rest: (record of call 1, the version, the Draft).
fn marks(db: &std::path::Path) -> (i64, Taint, Taint) {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let record: i64 = c
        .query_row(
            "SELECT taint FROM document_writes WHERE call_seq = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let v = Reader::open(db)
        .unwrap()
        .document_versions(DOCUMENT)
        .unwrap()[0]
        .clone();
    let draft = journal(db)
        .items
        .into_iter()
        .find(|i| i.kind == InboxKind::Draft)
        .expect("a Draft");
    assert_eq!(v.source_call_seq, Some(1), "the version is call 1's");
    (record, v.taint, draft.taint)
}

#[tokio::test]
async fn the_version_and_draft_carry_the_attempts_taint_at_the_finish() {
    for (what, turns, poison, want) in [
        (
            "clean",
            vec![save(MD), say("saved")],
            false,
            (0, Taint::Clean, Taint::Clean),
        ),
        (
            "tainted before the write",
            vec![save(MD), say("saved")],
            true,
            (1, Taint::Tainted, Taint::Tainted),
        ),
        (
            "a clean write, then an error result",
            vec![save(MD), save(" "), say("saved")],
            false,
            (0, Taint::Tainted, Taint::Tainted),
        ),
    ] {
        let p = project();
        let model = Live::new(&p.db, turns);
        let s = doc_step(model);
        let s = if poison { poisoned(s) } else { s };

        let outcome = run_plan(
            &p.store,
            owner(),
            "manual",
            &doc_plan(vec![s]),
            CancellationToken::new(),
        )
        .await
        .unwrap();

        assert_eq!(outcome.status, "succeeded", "{what}: {outcome:?}");
        assert_eq!(marks(&p.db), want, "{what}");
    }
}

/// Row 26: the Draft of a write-sourced version takes dismiss only, and
/// only through the Human-only resolve: approve, return, reject and answer
/// are refused with the item open; a person's dismiss resolves it, by that
/// person; the version stays.
#[tokio::test]
async fn a_write_sourced_draft_is_dismissed_only_by_a_person() {
    let p = project();
    let model = Live::new(&p.db, vec![save(MD), say("saved")]);
    let outcome = run_plan(
        &p.store,
        owner(),
        "manual",
        &doc_plan(vec![doc_step(model)]),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let item = journal(&p.db)
        .items
        .into_iter()
        .find(|i| i.kind == InboxKind::Draft)
        .expect("a Draft")
        .id;
    let person = || HumanActor::new("owner", REVIEWER_HAT);

    for decision in [
        Decision::Approve,
        Decision::Return,
        Decision::Reject,
        Decision::Answer,
    ] {
        assert!(
            p.store
                .writer()
                .resolve_inbox_item(person(), &item, decision, Some("x".into()))
                .is_err(),
            "{decision:?} on a Draft is refused"
        );
    }
    p.store
        .writer()
        .resolve_inbox_item(person(), &item, Decision::Dismiss, None)
        .expect("a person dismisses it");
    let row = Reader::open(&p.db)
        .unwrap()
        .inbox_item(&item)
        .unwrap()
        .unwrap();
    assert_eq!(row.status, "resolved");
    assert_eq!(row.decision, Some(Decision::Dismiss));
    assert_eq!(
        Reader::open(&p.db)
            .unwrap()
            .document_versions(DOCUMENT)
            .unwrap()
            .len(),
        1,
        "the version stays"
    );
}
