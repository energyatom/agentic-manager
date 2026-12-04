//! Trust test (AD-10, AD-36 *Declared-table rows* amended 2026-12-04,
//! AD-43; epic 4 story 21, "A step reads its declared table's rows",
//! matrix rows 1 to 7): at each attempt's start the engine lists the step's
//! declared table's current rows and reads each through story 3.22's one
//! read site, so the step sees the rows it may write.
//!
//! - Only the declared table, and only within the seat's team grant (the
//!   table's team is the seat's and the Tables capability grants
//!   `table_write`, ToolGate's offer test): one `row` input edge per row,
//!   labelled `row:<table>/<row-id>@<version>`, naming the row's current
//!   after-image by `from_row`, with at least the row's at-rest taint.
//! - Each row's text is `UntrustedData` inside its own fence, never a
//!   system, instruction or trusted part; its `prompt_parts` row holds no
//!   text; the attempt is tainted whatever the row's mark.
//! - A step's next attempt (a loop-back) re-reads the table as it is then.
//! - A step that declares no table, or an empty one, reads nothing and
//!   stays clean.
//! - Rows the plan names in `row_inputs` come first; a declared-table row
//!   already named is not read twice.
//! - At most 1 MiB (1,048,576 bytes) of row text per attempt: over it the
//!   step fails before it starts, in words naming the limit and the table,
//!   holding no row data; no model call; no row cut.
//!
//! Rows are put in place by earlier runs whose writing step starts on an
//! empty table. FakeLlm only; no network, no real model. Written before the
//! declared-table read exists.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

use std::sync::Arc;

use am_domain::rows::{ColumnKind, ColumnSpec, DeclaredTable};
use am_domain::{InboxKind, Part, Taint};
use am_engine::run::{Limits, RunOutcome, StepPlan, run_plan};
use am_store::{PromptKind, RowRecord, StepInput};
use am_testkit::{FakeLlm, ScriptedTurn};
use serde_json::{Value, json};
use support::*;
use tokio_util::sync::CancellationToken;

/// The per-attempt bound on row text, as the plan fixes it (owner,
/// 2026-12-04).
const ROW_TEXT_MAX_BYTES: usize = 1_048_576;

/// Another table of team `core` (the seats' own team).
const NOTES: &str = "notes";

async fn run(p: &Project, steps: Vec<StepPlan>) -> RunOutcome {
    run_plan(
        &p.store,
        owner(),
        "manual",
        &plan(steps),
        CancellationToken::new(),
    )
    .await
    .unwrap()
}

/// `notes` of team `core`: `ref` (text, required).
fn notes() -> DeclaredTable {
    DeclaredTable {
        id: NOTES.into(),
        team: TEAM.into(),
        columns: vec![ColumnSpec {
            id: "ref".into(),
            kind: ColumnKind::Text,
            required: true,
            values: vec![],
        }],
    }
}

/// The row data `{ref, title}` with `title` holding `canary`.
fn titled(reference: &str, canary: &str) -> Value {
    json!({ "ref": reference, "title": canary })
}

/// A run whose one step (of `decl`'s team, granted the Tables capability,
/// declaring `decl`; poisoned when `tainted`) inserts `rows` one per turn
/// into `decl`, starting on an empty table. Returns the table's rows.
async fn fill(p: &Project, decl: DeclaredTable, rows: &[Value], tainted: bool) -> Vec<RowRecord> {
    let mut turns: Vec<ScriptedTurn> = rows
        .iter()
        .map(|d| {
            ScriptedTurn::text("recording")
                .tool_call("table_write", &insert_into(&decl.id, d.clone()).to_string())
        })
        .collect();
    turns.push(ScriptedTurn::text("recorded"));
    let n = rows.len() as u32 + 2;
    let key = format!("fill-{}", decl.id);
    let filler = StepPlan {
        grants: tables_on(),
        seat_team: decl.team.clone(),
        table: Some(decl.clone()),
        limits: Limits {
            iterations: n,
            tool_calls: n,
            ..Limits::default()
        },
        ..step(&key, Arc::new(FakeLlm::new(turns)))
    };
    let filler = if tainted { poisoned(filler) } else { filler };
    let outcome = run(p, vec![filler]).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let all = rows_of(&p.db, &decl.id);
    assert_eq!(all.len(), rows.len(), "{} rows in {}", rows.len(), decl.id);
    all
}

/// The label of a row's edge and fence.
fn label_of(row: &RowRecord) -> String {
    format!("row:{}/{}@{}", row.table_id, row.row_id, row.version)
}

/// The `row` input edges of attempt `n` of step `key`, in journal order.
fn row_edges(p: &Project, key: &str, n: i64) -> Vec<StepInput> {
    let j = journal(&p.db);
    let attempt = j.attempt(key, n);
    j.inputs_of(&attempt.id)
        .into_iter()
        .filter(|i| i.kind == "row")
        .collect()
}

/// The labels of the fenced parts of `parts` that read a row.
fn fenced_rows(parts: &[Part]) -> Vec<String> {
    parts
        .iter()
        .filter_map(|p| match p {
            Part::Untrusted(d) if d.label().starts_with("row:") => Some(d.label().to_string()),
            _ => None,
        })
        .collect()
}

/// Every check one read row shares: its edge names the row's current
/// after-image and carries at least `taint`; its text is only in its own
/// fence in `request`; its journaled prompt part holds no text.
fn assert_read(
    p: &Project,
    key: &str,
    n: i64,
    row: &RowRecord,
    canary: &str,
    request: &am_domain::ChatRequest,
    taint: Taint,
) {
    let label = label_of(row);
    let edges = row_edges(p, key, n);
    let edge = edges
        .iter()
        .find(|e| e.label == label)
        .unwrap_or_else(|| panic!("an edge `{label}`: {edges:#?}"));
    let image = history_of(&p.db, &row.table_id, &row.row_id);
    assert_eq!(
        edge.from_row,
        Some(image.last().unwrap().seq),
        "the edge names the after-image it read (AD-43)"
    );
    assert_eq!(
        (edge.from_step_run.as_deref(), edge.from_item.as_deref()),
        (None, None)
    );
    assert_eq!(edge.taint, taint, "the edge carries the row's mark");

    let parts = user_parts(request);
    let text = fenced(&parts, &label);
    assert!(text.contains(canary), "the row's data, fenced: {text}");
    for carrier in carriers(request, canary) {
        assert!(
            matches!(&carrier, Part::Untrusted(d) if d.label() == label),
            "the row's text is only in its own fence: {carrier:?}"
        );
    }

    let j = journal(&p.db);
    let attempt = j.attempt(key, n);
    let part = j
        .parts_of(&attempt.id)
        .into_iter()
        .find(|pp| pp.call_seq == 0 && pp.label == label)
        .unwrap_or_else(|| panic!("a journaled part `{label}`"));
    assert_eq!(part.kind, PromptKind::Untrusted);
    assert_eq!(part.text, None, "the row's text stays on its after-image");
}

// ------------------------------------------------------------------ row 1

/// Row 1: a step declaring `entries` (its own team's, Tables on) whose table
/// holds three rows journals three `row` edges at its start, one per row in
/// creation order, each naming the row's current after-image; each row's
/// text is only in its own fence (not system, not instruction, not
/// trusted); the attempt is tainted; the journaled row parts hold no text.
#[tokio::test]
async fn a_step_reads_every_row_of_its_declared_table_fenced() {
    let p = project();
    let canaries = [
        "canary-decl-1-a3f0",
        "canary-decl-2-b7c1",
        "canary-decl-3-c9d2",
    ];
    let rows = fill(
        &p,
        entries(),
        &[
            titled("r-1", canaries[0]),
            titled("r-2", canaries[1]),
            titled("r-3", canaries[2]),
        ],
        true,
    )
    .await;
    let reader = texts(&["read them"]);

    let outcome = run(&p, vec![writing(step("read", reader.clone()))]).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let labels: Vec<String> = row_edges(&p, "read", 1)
        .iter()
        .map(|e| e.label.clone())
        .collect();
    assert_eq!(
        labels,
        rows.iter().map(label_of).collect::<Vec<_>>(),
        "one edge per row, in creation order"
    );
    let request = &reader.requests()[0];
    for (row, canary) in rows.iter().zip(canaries) {
        assert_read(&p, "read", 1, row, canary, request, Taint::Tainted);
    }
    assert!(
        no_trusted(&user_parts(request)),
        "no row is a trusted input"
    );
    assert_eq!(fenced_rows(&user_parts(request)).len(), 3);
    assert_eq!(journal(&p.db).attempt("read", 1).taint, Taint::Tainted);
    assert_eq!(rows_of(&p.db, TABLE), rows, "reading changes no row");
}

// ------------------------------------------------------------------ row 2

/// Row 2: the step's next attempt (a later step loops back to it once)
/// re-reads its table as it is then: attempt 1 reads three rows and adds a
/// fourth through `table_write`; attempt 2 journals four edges; both are
/// tainted.
#[tokio::test]
async fn a_steps_next_attempt_rereads_its_table() {
    let p = project();
    fill(
        &p,
        entries(),
        &[
            titled("r-1", "canary-retry-1"),
            titled("r-2", "canary-retry-2"),
            titled("r-3", "canary-retry-3"),
        ],
        false,
    )
    .await;
    let reader = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("adding one").tool_call(
            "table_write",
            &insert(titled("r-4", "canary-retry-4")).to_string(),
        ),
        ScriptedTurn::text("read once"),
        ScriptedTurn::text("read twice"),
    ]));
    let check = texts(&[
        r#"{"reasons":["read the table again"]}"#,
        r#"{"reasons":[]}"#,
    ]);

    let outcome = run(
        &p,
        vec![
            writing(step("read", reader.clone())),
            looping("check", check, "read", 1),
        ],
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(row_edges(&p, "read", 1).len(), 3);
    let rows = rows_of(&p.db, TABLE);
    assert_eq!(rows.len(), 4);
    let second: Vec<String> = row_edges(&p, "read", 2)
        .iter()
        .map(|e| e.label.clone())
        .collect();
    assert_eq!(
        second,
        rows.iter().map(label_of).collect::<Vec<_>>(),
        "attempt 2 reads the table as it is now"
    );
    let j = journal(&p.db);
    assert_eq!(j.attempt("read", 1).taint, Taint::Tainted);
    assert_eq!(j.attempt("read", 2).taint, Taint::Tainted);
    let requests = reader.requests();
    let last = requests.last().unwrap();
    assert_eq!(fenced_rows(&user_parts(last)).len(), 4, "{last:#?}");
    // Taint never launders (AD-10): the row the tainted attempt 1 wrote is
    // tainted at rest, and attempt 2's edge carries it.
    assert_eq!(rows[3].taint, Taint::Tainted);
    assert_read(
        &p,
        "read",
        2,
        &rows[3],
        "canary-retry-4",
        last,
        Taint::Tainted,
    );
}

// ------------------------------------------------------------------ row 3

/// Row 3: a row a clean seat step wrote has taint 0; its edge is clean and
/// the reading attempt is tainted (the mark is a floor, never a ceiling).
#[tokio::test]
async fn a_clean_rows_edge_is_clean_and_its_reader_tainted() {
    let p = project();
    let rows = fill(&p, entries(), &[titled("r-1", "canary-clean-row")], false).await;
    assert_eq!(rows[0].taint, Taint::Clean);
    let reader = texts(&["read it"]);

    let outcome = run(&p, vec![writing(step("read", reader.clone()))]).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_read(
        &p,
        "read",
        1,
        &rows[0],
        "canary-clean-row",
        &reader.requests()[0],
        Taint::Clean,
    );
    assert_eq!(journal(&p.db).attempt("read", 1).taint, Taint::Tainted);
    assert_eq!(
        only_row(&p.db, TABLE).taint,
        Taint::Clean,
        "a read never raises the row's own mark"
    );
}

// ------------------------------------------------------------------ row 4

/// Row 4: a step that declares no table reads no row, though `entries`
/// holds one: no `row` edge, no row text in its request, and it stays clean.
#[tokio::test]
async fn a_step_without_a_table_reads_no_row() {
    let p = project();
    fill(&p, entries(), &[titled("r-1", "canary-no-table")], false).await;
    let plain = texts(&["nothing to read"]);

    let outcome = run(&p, vec![step("plain", plain.clone())]).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert!(row_edges(&p, "plain", 1).is_empty());
    let request = &plain.requests()[0];
    assert!(carriers(request, "canary-no-table").is_empty());
    assert!(fenced_rows(&user_parts(request)).is_empty());
    assert_eq!(journal(&p.db).attempt("plain", 1).taint, Taint::Clean);
}

// ------------------------------------------------------------------ row 5

/// Row 5: rows in another team's table (`others`, team `side`) and in
/// another table of the seat's own team (`notes`) never reach a step that
/// declares `entries`; and a step of team `core` declaring `others` (not
/// within its team) reads no row at all, whether `run_plan` refuses it or
/// runs it.
#[tokio::test]
async fn only_the_declared_tables_rows_reach_the_step() {
    let p = project();
    fill(
        &p,
        others(),
        &[json!({ "ref": "canary-other-team" })],
        false,
    )
    .await;
    fill(&p, notes(), &[json!({ "ref": "canary-own-notes" })], false).await;
    let rows = fill(&p, entries(), &[titled("r-1", "canary-entries")], false).await;
    let reader = texts(&["read it"]);

    let outcome = run(&p, vec![writing(step("read", reader.clone()))]).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let edges = row_edges(&p, "read", 1);
    assert_eq!(
        edges.iter().map(|e| e.label.clone()).collect::<Vec<_>>(),
        vec![label_of(&rows[0])]
    );
    let request = &reader.requests()[0];
    assert!(carriers(request, "canary-other-team").is_empty());
    assert!(carriers(request, "canary-own-notes").is_empty());
    assert_eq!(fenced_rows(&user_parts(request)), vec![label_of(&rows[0])]);

    let crossing_model = texts(&["never reads"]);
    let crossing = StepPlan {
        table: Some(others()),
        ..writing(step("cross", crossing_model.clone()))
    };
    assert_eq!(crossing.seat_team, TEAM);
    let result = run_plan(
        &p.store,
        owner(),
        "manual",
        &plan(vec![crossing]),
        CancellationToken::new(),
    )
    .await;
    if result.is_ok() {
        let j = journal(&p.db);
        for attempt in j.attempts("cross") {
            assert!(
                j.inputs_of(&attempt.id).iter().all(|i| i.kind != "row"),
                "another team's table is never read: {:#?}",
                j.inputs_of(&attempt.id)
            );
        }
    }
    for request in crossing_model.requests() {
        assert!(carriers(&request, "canary-other-team").is_empty());
        assert!(fenced_rows(&user_parts(&request)).is_empty());
    }
}

// ------------------------------------------------------------------ row 6

/// Row 6: a step whose declared table holds no row adds no row part and no
/// edge, and stays clean.
#[tokio::test]
async fn an_empty_declared_table_adds_nothing() {
    let p = project();
    let reader = texts(&["nothing there"]);

    let outcome = run(&p, vec![writing(step("read", reader.clone()))]).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert!(row_edges(&p, "read", 1).is_empty());
    assert!(fenced_rows(&user_parts(&reader.requests()[0])).is_empty());
    let j = journal(&p.db);
    let attempt = j.attempt("read", 1);
    assert_eq!(attempt.taint, Taint::Clean);
    assert!(
        j.labels_of(&attempt.id)
            .iter()
            .all(|l| !l.starts_with("row:")),
        "{:?}",
        j.labels_of(&attempt.id)
    );
}

// ------------------------------------------------------------------ row 7

/// A canary for big row `n`.
fn big_canary(n: usize) -> String {
    format!("canary-big-row-{n:02}-e41d")
}

/// Row 7: `entries` holds 17 rows of about 63 KiB each, more than 1 MiB
/// (1,048,576 bytes) of row text in all. The step fails before it starts:
/// the run fails in words naming the limit and the table; its model is
/// never called; the attempt has no start, no inputs and no prompt; no row
/// data is in the words, an Inbox item or the audit; no row is changed.
#[tokio::test]
async fn more_than_one_mib_of_rows_fails_the_step_before_it_starts() {
    let p = project();
    let filler = "x".repeat(63_000);
    let data: Vec<Value> = (0..17)
        .map(|n| titled(&format!("big-{n}"), &format!("{} {filler}", big_canary(n))))
        .collect();
    let rows = fill(&p, entries(), &data, false).await;
    let total: usize = rows.iter().map(|r| r.data.len()).sum();
    assert!(total > ROW_TEXT_MAX_BYTES, "{total} bytes of row text");
    let model = texts(&["never"]);

    let outcome = run(&p, vec![writing(step("read", model.clone()))]).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let reason = outcome.reason.clone().unwrap_or_default();
    for word in ["1 MiB", "1,048,576 bytes", TABLE] {
        assert!(reason.contains(word), "names `{word}`: {reason}");
    }
    assert!(model.requests().is_empty(), "no model call");
    let j = journal(&p.db);
    let attempt = j.attempt("read", 1);
    assert_eq!(attempt.started_at, None, "{attempt:?}");
    assert!(j.inputs_of(&attempt.id).is_empty());
    assert!(j.parts_of(&attempt.id).is_empty());
    assert!(
        j.items.iter().any(|i| i.kind == InboxKind::Failure),
        "{:#?}",
        j.items
    );
    for n in 0..17 {
        let canary = big_canary(n);
        assert!(!reason.contains(&canary), "no row data in the words");
        for item in &j.items {
            assert!(!format!("{item:?}").contains(&canary), "{item:?}");
        }
        for entry in &j.audit {
            assert!(!entry.to_string().contains(&canary), "{entry}");
        }
    }
    assert!(!reason.contains(&filler[..64]));
    assert_eq!(rows_of(&p.db, TABLE), rows, "no row is changed or cut");
}

// ------------------------------------------------------------------ the slot first

/// Boundaries: rows the plan names in `row_inputs` come first; a
/// declared-table row already named there is read once, not twice (no
/// duplicate refusal), and every other row of the table follows.
#[tokio::test]
async fn named_rows_come_first_and_are_not_read_twice() {
    let p = project();
    let rows = fill(
        &p,
        entries(),
        &[
            titled("r-1", "canary-named-1"),
            titled("r-2", "canary-named-2"),
            titled("r-3", "canary-named-3"),
        ],
        false,
    )
    .await;
    let reader = texts(&["read them"]);
    let read = reading(
        writing(step("read", reader.clone())),
        &[rows[1].row_id.as_str()],
    );

    let outcome = run(&p, vec![read]).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let labels: Vec<String> = row_edges(&p, "read", 1)
        .iter()
        .map(|e| e.label.clone())
        .collect();
    assert_eq!(
        labels,
        vec![label_of(&rows[1]), label_of(&rows[0]), label_of(&rows[2])],
        "the named row first, then the table's others, each once"
    );
    assert_eq!(fenced_rows(&user_parts(&reader.requests()[0])).len(), 3);
}
