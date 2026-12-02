//! Trust test (epic 3 story 11; AD-10 "Taint never launders", AD-25,
//! AD-28; owner, 2026-12-02: a stop must "leave Inbox items and taint
//! intact"; matrix row 29): a stop writes no `taint` column, no step input,
//! no prompt part, no row, no row history, no tool result, no document, and
//! changes no item's kind, title, body, taint, payload or decision. It only
//! ends what it ends: the stopped step and the run `cancelled`, the call in
//! flight settled, the waited-on item closed `run_cancelled`.
//!
//! - T1: a tainted attempt (a poisoned plan input) writes its row through
//!   `table_write`, then is stopped mid-stream (its run token cancelled, as
//!   the holder's stop watcher does): every journal table a stop must not
//!   touch is byte-identical before and after; the audit chain verifies.
//! - T2: a tainted Review item at a gate, its run stopped directly through
//!   the store as the owner (`agentic stop`'s direct path): only `closed`,
//!   `closed_at` and `closed_by` change on the item.
//!
//! The API pinned here (tester, 2026-12-02; the plan's Code Map):
//!
//! ```text
//! WriteCommand::StopRun { run_id: String, call: Option<StopCall> }   // Actor::Human only
//! InboxItemRow.closed: Option<String>      // "run_cancelled"
//! InboxItemRow.closed_at: Option<String>
//! InboxItemRow.closed_by: Option<String>   // the person, as committed
//! RunPlan.stopped_by: Actor                // support's plan() sets owner()
//! RunOutcome.status == "cancelled"         // a stopped run
//! audit `inbox.closed` { item, kind, closed: "run_cancelled" }; ids only
//! ```
//!
//! No network, no real model. Written before the build (tester,
//! 2026-12-02).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/resume.rs"]
mod resume_rig;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use am_domain::{InboxKind, Taint};
use am_engine::run::{RunPlan, run_plan};
use am_store::{Reader, Store, WriteCommand};
use resume_rig::*;
use rusqlite::Connection;
use support::*;
use tokio_util::sync::CancellationToken;

/// The draft a tainted producer hands to the gate.
const DRAFT: &str = "the tainted version to review";

/// What a stop must leave as it was: each query's rows, every column
/// rendered. `model_calls` holds only the calls settled before the stop
/// (the call in flight settles with it).
const UNCHANGED: &[(&str, &str)] = &[
    (
        "step_runs",
        "SELECT id, run_id, step_key, seq, attempt, taint, started_at, seat, writes_table, writes_document FROM step_runs ORDER BY id",
    ),
    ("step_inputs", "SELECT * FROM step_inputs ORDER BY rowid"),
    ("prompt_parts", "SELECT * FROM prompt_parts ORDER BY rowid"),
    ("table_rows", "SELECT * FROM table_rows ORDER BY rowid"),
    ("row_history", "SELECT * FROM row_history ORDER BY rowid"),
    ("tool_calls", "SELECT * FROM tool_calls ORDER BY rowid"),
    ("turn_replies", "SELECT * FROM turn_replies ORDER BY rowid"),
    (
        "document_versions",
        "SELECT * FROM document_versions ORDER BY rowid",
    ),
    (
        "document_writes",
        "SELECT * FROM document_writes ORDER BY rowid",
    ),
    (
        "settled calls",
        "SELECT * FROM model_calls WHERE settled = 1 ORDER BY rowid",
    ),
];

/// Every row `sql` selects, each column rendered exactly (bytes as bytes).
fn rows(conn: &Connection, sql: &str) -> Vec<String> {
    let mut st = conn.prepare(sql).unwrap();
    let n = st.column_count();
    st.query_map([], |r| {
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let v: rusqlite::types::Value = r.get(i)?;
            out.push(format!("{v:?}"));
        }
        Ok(out.join(" | "))
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// The [`UNCHANGED`] tables of `db`, by name.
fn snapshot(db: &Path) -> BTreeMap<&'static str, Vec<String>> {
    let conn = Connection::open(db).unwrap();
    UNCHANGED
        .iter()
        .map(|(name, sql)| (*name, rows(&conn, sql)))
        .collect()
}

/// Every table a stop must not touch holds what it held (the settled calls
/// before the stop are still there, as they were; the stopped call may
/// follow them).
fn assert_kept(before: &BTreeMap<&str, Vec<String>>, db: &Path) {
    let after = snapshot(db);
    for (name, was) in before {
        let now = &after[name];
        if *name == "settled calls" {
            assert!(
                now.len() >= was.len() && now[..was.len()] == was[..],
                "{name}: a call settled before the stop changed:\nbefore {was:#?}\nafter {now:#?}"
            );
        } else {
            assert_eq!(now, was, "{name} changed with the stop");
        }
    }
}

/// [`two_step`] with `draft` poisoned: its attempt is tainted from its start
/// and writes its declared table (AD-10 (b) allows it).
fn poisoned_two_step(brain: Arc<Brain>) -> RunPlan {
    let mut p = two_step(brain);
    p.steps[0] = poisoned(p.steps[0].clone());
    p
}

// ------------------------------------------------------------ T1

/// T1 (row 29): a tainted attempt that wrote its row is stopped mid-stream
/// (its second call hangs after one delta; the run token is cancelled):
/// the run and the step end `cancelled`, the step stays tainted, and no
/// taint column, step input, prompt part, row, row history, tool result,
/// saved reply, document or earlier call changes; no Failure item is made;
/// the audit chain verifies.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_leaves_taint_journal_rows_and_items_as_they_were() {
    let p = project();
    let brain = Brain::new().hang_after(2, 1).arc();
    let plan = poisoned_two_step(brain.clone());
    let token = CancellationToken::new();
    let before = {
        let db = p.db.clone();
        let token = token.clone();
        let brain = brain.clone();
        tokio::spawn(async move {
            brain.hangs().await;
            let taken = (snapshot(&db), journal(&db).items);
            token.cancel();
            taken
        })
    };

    let outcome = run_plan(&p.store, owner(), "manual", &plan, token)
        .await
        .unwrap();
    let (before, items_before) = before.await.unwrap();

    assert_eq!(outcome.status, "cancelled", "{outcome:?}");
    assert!(
        before["table_rows"].len() == 1,
        "draft wrote its row before the stop: {before:#?}"
    );
    assert_kept(&before, &p.db);
    let j = journal(&p.db);
    assert_eq!(j.items, items_before, "no item is made or changed");
    assert!(
        j.items.iter().all(|i| i.kind != InboxKind::Failure),
        "no Failure item for a stop: {:#?}",
        j.items
    );
    let draft = j.attempt("draft", 1);
    assert_eq!(draft.status, "cancelled");
    assert_eq!(draft.taint, Taint::Tainted, "a stop never lowers taint");
    let row = only_row(&p.db, TABLE);
    assert_eq!(row.taint, Taint::Tainted, "the row keeps its taint at rest");
    assert_eq!(j.runs[0].status, "cancelled");
    assert_eq!(
        Reader::open(&p.db).unwrap().verify_audit_chain().unwrap(),
        None,
        "the audit chain verifies"
    );
}

// ------------------------------------------------------------ T2

/// T2 (row 29, plan decision 2): a tainted Review item at a gate is closed by the
/// owner's direct stop: only `closed` (`run_cancelled`), `closed_at` and
/// `closed_by` (the person) change on it; its kind, status, title, body,
/// taint, payload, decision, note and resolver are as they were; nothing
/// else in the journal changes; the close's audit entry holds ids, never
/// the item's text.
#[tokio::test]
async fn a_stop_at_a_gate_keeps_the_items_taint_kind_and_text() {
    let p = project();
    let plan = plan(vec![
        poisoned(step("draft", texts(&[DRAFT]))),
        gate("approve", never()),
        step("publish", never()),
    ]);
    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let item_id = outcome.item.clone().expect("the Review item");
    let reader = Reader::open(&p.db).unwrap();
    let was = reader.inbox_item(&item_id).unwrap().unwrap();
    assert_eq!(was.kind, InboxKind::Review);
    assert_eq!(was.taint, Taint::Tainted, "a tainted producer's item");
    assert_eq!(was.closed, None);
    let before = snapshot(&p.db);
    let items_before = journal(&p.db).items;

    stop_directly(&p.store, &outcome.run_id);

    let now = Reader::open(&p.db)
        .unwrap()
        .inbox_item(&item_id)
        .unwrap()
        .unwrap();
    assert_eq!(now.closed.as_deref(), Some("run_cancelled"));
    assert!(now.closed_at.is_some(), "{now:#?}");
    assert!(
        now.closed_by
            .as_deref()
            .is_some_and(|b| b.contains("owner")),
        "closed by the person: {now:#?}"
    );
    let reopened = am_store::InboxItemRow {
        closed: None,
        closed_at: None,
        closed_by: None,
        ..now.clone()
    };
    assert_eq!(reopened, was, "only the close fields changed on the item");
    for other in items_before.iter().filter(|i| i.id != item_id) {
        let after = Reader::open(&p.db)
            .unwrap()
            .inbox_item(&other.id)
            .unwrap()
            .unwrap();
        assert_eq!(&after, other, "no other item is touched");
    }
    assert_kept(&before, &p.db);

    let j = journal(&p.db);
    assert_eq!(j.runs[0].status, "cancelled");
    assert_eq!(j.attempt("approve", 1).status, "cancelled");
    assert_eq!(j.attempt("draft", 1).taint, Taint::Tainted);
    let closed = j.entries("inbox.closed");
    assert_eq!(closed.len(), 1, "{:#?}", j.actions());
    let text = closed[0].to_string();
    assert!(text.contains(&item_id), "{text}");
    assert!(text.contains("run_cancelled"), "{text}");
    for words in [DRAFT, was.title.as_str(), was.body.as_str(), POISON] {
        assert!(!text.contains(words), "the audit holds no text: {text}");
    }
    assert_eq!(
        Reader::open(&p.db).unwrap().verify_audit_chain().unwrap(),
        None,
        "the audit chain verifies"
    );
}

/// `agentic stop`'s direct path: `StopRun` as the owner, no call given.
fn stop_directly(store: &Store, run: &str) {
    store
        .writer()
        .exec(
            owner(),
            WriteCommand::StopRun {
                run_id: run.to_string(),
                calls: vec![],
                by: am_store::StopBy::Direct,
                nonce: None,
            },
        )
        .unwrap_or_else(|e| panic!("the direct stop of {run}: {e}"));
}
