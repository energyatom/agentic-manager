//! Epic 4 story 22, "A reviewer sees the producing step's inputs", at the
//! engine (AD-42 *Reviewer sees the producing step's inputs*, amended
//! 2026-12-05; AD-36, AD-43; matrix rows 1, 2, 3, 5, 6 and 9; DR-290).
//!
//! A review (AI or person) is shown, after the held payload, the producing
//! attempt's own journaled edges of these kinds, each in its own fence
//! labelled `input:<edge label>`, in the producer's edge order:
//!
//! - `handoff`: the `next` output (`step_output`), a fan-in's branch
//!   outputs, a received hand-off;
//! - `rows`: the `row` edges of the producer's declared table, at the
//!   after-image the edge names (never the current row).
//!
//! AD-42's third kind, a named document, comes with its read site and its
//! tests in epic 7 story 2 (owner, 2026-12-05).
//!
//! The verdict records the producing attempt, the shown kinds and the
//! bytes (payload plus inputs); the review step journals no copy of the
//! edges (AD-43); a payload plus inputs over 1 MiB fails the gate before
//! any review call or item.
//!
//! Plans are built in code with generic ids (AD-23). FakeLlm only. Written
//! before `review_inputs`, `ReviewPlan.{team, reach}` and the verdict's
//! shown columns exist
//! (tester, 2026-12-05).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/review.rs"]
mod review;

#[path = "support/review_inputs.rs"]
mod review_inputs;

use std::collections::BTreeSet;

use am_domain::{Decision, HumanActor, InboxKind, Part, REVIEWER_HAT, Taint};
use am_engine::review_inputs::{REVIEW_TEXT_MAX_BYTES, ShownKind, shown_inputs};
use am_engine::run::{RunPlan, continue_run};
use am_store::{Reader, Store};
use handoff::*;
use review::*;
use review_inputs::*;
use support::*;
use tokio_util::sync::CancellationToken;

fn person() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

fn resolve(store: &Store, item: &str, decision: Decision, note: Option<&str>) {
    store
        .writer()
        .resolve_inbox_item(person(), item, decision, note.map(str::to_string))
        .unwrap_or_else(|e| panic!("{decision:?} on {item}: {e}"));
}

async fn go_on(store: &Store, run: &str, plan: &RunPlan) -> am_engine::run::RunOutcome {
    continue_run(store, run, plan, CancellationToken::new())
        .await
        .unwrap_or_else(|e| panic!("continue {run}: {e}"))
}

#[test]
fn the_bound_is_one_mebibyte() {
    assert_eq!(REVIEW_TEXT_MAX_BYTES, 1_048_576);
}

// ------------------------------------------------------------ row 1

/// Matrix row 1 (its document part comes with epic 7 story 2): the
/// producer receives a `next` output and declares its own team's table
/// holding two rows; a same-team AI reviewer. The review request holds the
/// instructions, the payload part, then exactly three fenced parts
/// `input:step:…` and `input:row:…` twice, in the producer's edge order,
/// each `Untrusted` with its input's text; none is trusted or a system
/// part. The review attempt is `Tainted`. The verdict records the
/// producing attempt, the kinds `handoff,rows` and the payload's plus the
/// inputs' text bytes.
#[tokio::test]
async fn a_review_is_shown_the_producers_kinds_of_input_fenced() {
    let p = project();
    let canaries = ["canary-row-one-4e22", "canary-row-two-4e22"];
    let rows = fill_rows(
        &p,
        &[titled("r-1", canaries[0]), titled("r-2", canaries[1])],
    )
    .await;
    let producer = texts(&[FIRST_DRAFT]);
    let checker = says_in_turn(&[approve()]);
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS]),
        writing(step(PRODUCER, producer.clone())),
        same_team_review(PRODUCER, checker.clone(), 2),
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    let made = j.attempt(PRODUCER, 1);
    // The producer's own edges: its `next` input and the two rows.
    let edges = shown_edges(&j, &made.id);
    assert_eq!(
        edges.iter().map(|e| e.label.clone()).collect::<Vec<_>>(),
        vec![
            format!("step:{BEFORE}@1"),
            row_label(&rows[0]),
            row_label(&rows[1]),
        ],
        "{edges:#?}"
    );

    let request = &checker.requests()[0];
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    let shown = after_payload(request, &d.label);
    let labels: Vec<String> = shown.iter().map(|(l, _)| l.clone()).collect();
    assert_eq!(
        labels,
        vec![
            input_label(&format!("step:{BEFORE}@1")),
            input_label(&row_label(&rows[0])),
            input_label(&row_label(&rows[1])),
        ],
        "exactly three fenced inputs after the payload, in edge order"
    );
    assert!(shown[0].1.contains(BEFORE_SAYS), "{shown:#?}");
    assert!(shown[1].1.contains(canaries[0]), "{shown:#?}");
    assert!(shown[2].1.contains(canaries[1]), "{shown:#?}");
    for needle in [BEFORE_SAYS, canaries[0], canaries[1]] {
        for carrier in carriers(request, needle) {
            assert!(
                matches!(&carrier, Part::Untrusted(u) if u.label().starts_with("input:")),
                "{needle} only inside its input fence: {carrier:#?}"
            );
        }
        assert!(
            request.system.iter().all(|i| !i.text().contains(needle)),
            "never a system part"
        );
    }
    assert!(no_trusted(&user_parts(request)), "nothing trusted");

    let review = reviews_of(&j, PRODUCER);
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].taint, Taint::Tainted);

    let v = run_verdicts(&p.db);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "approve");
    assert_eq!(v[0].shown_attempt.as_deref(), Some(made.id.as_str()));
    assert_eq!(v[0].shown_kinds.as_deref(), Some("handoff,rows"));
    let inputs: usize = shown.iter().map(|(_, t)| t.len()).sum();
    let payload = payload_text(request, &d.label).len();
    assert_eq!(v[0].shown_bytes, Some((payload + inputs) as i64));
}

// ------------------------------------------------------------ row 2

/// Matrix row 2: the producer's attempt 1 is returned; attempt 2 read a new
/// row (attempt 1 inserted it). Review 1 shows attempt 1's edges, review 2
/// attempt 2's edges only (the new row among them, never the review note),
/// and each verdict records its own producing attempt.
#[tokio::test]
async fn a_retry_is_shown_its_own_attempts_edges_only() {
    let p = project();
    let rows = fill_rows(&p, &[titled("r-1", "canary-retry-old-4e22")]).await;
    let producer = Live::new(
        &p.db,
        vec![
            write(insert(titled("r-2", "canary-retry-new-4e22"))),
            say(FIRST_DRAFT),
            say(SECOND_DRAFT),
        ],
    );
    let checker = says_in_turn(&[returned(NOTE), approve()]);
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS, BEFORE_SAYS]),
        writing(step(PRODUCER, producer)),
        same_team_review(PRODUCER, checker.clone(), 2),
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    let tries = j.attempts(PRODUCER);
    assert_eq!(tries.len(), 2, "{:#?}", j.shape());
    let all = rows_of(&p.db, TABLE);
    assert_eq!(all.len(), 2);
    let first = expected_labels(&j, &tries[0].id);
    let second = expected_labels(&j, &tries[1].id);
    assert!(
        first.contains(&input_label(&row_label(&rows[0]))),
        "{first:?}"
    );
    assert_eq!(
        first.iter().filter(|l| l.starts_with("input:row:")).count(),
        1,
        "attempt 1 read one row: {first:?}"
    );
    assert!(
        second.contains(&input_label(&row_label(&all[1]))),
        "attempt 2 read the new row: {second:?}"
    );
    assert_ne!(first, second);

    let ds = deliveries_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(ds.len(), 2);
    let requests = checker.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(shown_labels(&requests[0], &ds[0].label), first);
    assert_eq!(shown_labels(&requests[1], &ds[1].label), second);
    assert!(
        second.iter().all(|l| !l.contains("review-note")),
        "a review note is never shown: {second:?}"
    );
    let v = run_verdicts(&p.db);
    assert_eq!(v.len(), 2, "{v:#?}");
    assert_eq!(v[0].shown_attempt.as_deref(), Some(tries[0].id.as_str()));
    assert_eq!(v[1].shown_attempt.as_deref(), Some(tries[1].id.as_str()));
}

// ------------------------------------------------------------ row 3

/// Matrix row 3: a row the producer read is updated after the read (the
/// producer updates it itself, after its start) and before the review.
/// The reviewer sees the version the producer read: `input:row:…@1` with
/// the old text, never the new one.
#[tokio::test]
async fn a_later_write_is_not_what_the_reviewer_sees() {
    let p = project();
    let rows = fill_rows(&p, &[titled("r-1", "canary-old-4e22")]).await;
    let id = rows[0].row_id.clone();
    let producer = Live::new(
        &p.db,
        vec![
            write(update(&id, 1, json_title("canary-new-4e22"))),
            say(FIRST_DRAFT),
        ],
    );
    let checker = says_in_turn(&[approve()]);
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS]),
        writing(step(PRODUCER, producer)),
        same_team_review(PRODUCER, checker.clone(), 2),
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let now = rows_of(&p.db, TABLE);
    assert_eq!(now[0].version, 2, "the row moved on: {now:#?}");
    let request = &checker.requests()[0];
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    let shown = after_payload(request, &d.label);
    let label = input_label(&row_label(&rows[0]));
    let row = shown
        .iter()
        .find(|(l, _)| *l == label)
        .unwrap_or_else(|| panic!("`{label}` shown: {shown:#?}"));
    assert!(row.1.contains("canary-old-4e22"), "{row:?}");
    assert!(carriers(request, "canary-new-4e22").is_empty());
}

fn json_title(title: &str) -> serde_json::Value {
    serde_json::json!({ "title": title })
}

// ------------------------------------------------------------ row 5

/// Matrix row 5: a clean first step (no `next` input, no table) hands its output on: the review is shown nothing but the
/// payload, a `TrustedInput`; the review is clean; the verdict records the
/// producing attempt, no kind and the payload's bytes.
#[tokio::test]
async fn a_producer_with_no_input_shows_nothing_but_its_payload() {
    let p = project();
    let checker = says_in_turn(&[approve()]);
    let out = drive(
        &p.store,
        &ai_flow(texts(&[FIRST_DRAFT]), checker.clone(), 2),
    )
    .await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    let made = j.attempt(PRODUCER, 1);
    let request = &checker.requests()[0];
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(trusted(&user_parts(request), &d.label).text(), FIRST_DRAFT);
    assert!(after_payload(request, &d.label).is_empty());
    assert_eq!(reviews_of(&j, PRODUCER)[0].taint, Taint::Clean);
    let v = run_verdicts(&p.db);
    assert_eq!(v[0].shown_attempt.as_deref(), Some(made.id.as_str()));
    assert_eq!(v[0].shown_kinds.as_deref().unwrap_or(""), "");
    assert_eq!(v[0].shown_bytes, Some(FIRST_DRAFT.len() as i64));
}

// ------------------------------------------------------------ row 6

/// Matrix row 6, at the boundary and one byte over, on the `next` input:
/// the earlier step's output plus the producer's payload. At exactly
/// 1,048,576 bytes the review runs and records the total; at 1,048,577
/// the gate fails before any review: no review call, no review step, one
/// Failure item naming "1 MiB (1,048,576 bytes)" and the total, holding no
/// input text, nothing approved or returned, the run failed.
#[tokio::test]
async fn payload_plus_inputs_over_one_mib_fail_the_gate_before_any_review() {
    for (over, before_bytes) in [(false, 524_288usize), (true, 524_289usize)] {
        let p = project();
        let payload = sized("canary-payload-4e22 ", 524_288);
        let earlier = sized("canary-big-before-4e22 ", before_bytes);
        let checker = says_in_turn(&[approve()]);
        let plan = flow_with_before(
            texts(&[earlier.as_str()]),
            step(PRODUCER, texts(&[payload.as_str()])),
            same_team_review(PRODUCER, checker.clone(), 2),
        );

        let out = drive(&p.store, &plan).await;

        let j = journal(&p.db);
        let total = (payload.len() + earlier.len()) as u64;
        if !over {
            assert_eq!(total, 1_048_576);
            assert_eq!(out.status, "waiting_human", "{out:?}");
            assert_eq!(checker.calls(), 1, "exactly 1 MiB passes");
            let v = run_verdicts(&p.db);
            assert_eq!(v[0].shown_bytes, Some(1_048_576));
            continue;
        }
        assert_eq!(total, 1_048_577);
        assert_eq!(out.status, "failed", "{out:?}");
        assert_eq!(checker.calls(), 0, "no review call");
        assert!(
            reviews_of(&j, PRODUCER).is_empty(),
            "no review step: {:#?}",
            j.shape()
        );
        let f = failures(&j);
        assert_eq!(f.len(), 1, "{:#?}", j.items);
        let words = format!("{} {}", f[0].title, f[0].body.words());
        assert!(words.contains("1 MiB (1,048,576 bytes)"), "{words}");
        assert!(names_total(&words, total), "the total: {words}");
        assert!(
            !words.contains("canary-big-before-4e22"),
            "no input text: {words}"
        );
        assert!(
            !words.contains("canary-payload-4e22"),
            "no payload text: {words}"
        );
        assert_eq!(j.attempt(PRODUCER, 1).status, "failed");
        assert_eq!(
            j.runs.iter().find(|r| r.id == out.run_id).unwrap().status,
            "failed"
        );
        let v = run_verdicts(&p.db);
        assert!(
            v.iter()
                .all(|v| v.verdict != "approve" && v.verdict != "return"),
            "neither an approve nor a return: {v:#?}"
        );
        assert_eq!(
            Reader::open(&p.db)
                .unwrap()
                .returns_of_gate(&out.run_id, PRODUCER)
                .unwrap(),
            0
        );
        let d = delivery_from(&p.db, &out.run_id, PRODUCER);
        assert_ne!(d.status, "delivered", "{d:#?}");
        assert!(never_started(&j, GATE));
        for e in &j.audit {
            let text = e.to_string();
            assert!(
                !text.contains("canary-big-before-4e22"),
                "no text in the audit"
            );
        }
    }
}

/// Matrix row 6 with rows: the producer's declared table holds rows of
/// about 0.95 MiB (within its own 1 MiB row bound) and its payload is
/// 100,000 bytes, so payload plus inputs pass 1 MiB: the gate fails before
/// the review, naming the limit; nothing is cut. A person reviewer is
/// refused the same way before any Review item is raised.
#[tokio::test]
async fn rows_plus_payload_over_one_mib_fail_the_gate_for_ai_and_person() {
    for person in [false, true] {
        let p = project();
        let rows: Vec<serde_json::Value> = (0..16)
            .map(|n| {
                titled(
                    &format!("r-{n}"),
                    &sized(&format!("canary-big-row-{n}-4e22 "), 62_000),
                )
            })
            .collect();
        fill_rows(&p, &rows).await;
        let checker = says_in_turn(&[approve()]);
        let review = if person {
            person_review_reaching(PRODUCER, &[TABLE])
        } else {
            same_team_review(PRODUCER, checker.clone(), 2)
        };
        let payload = sized("canary-payload-4e22 ", 100_000);
        let plan = flow_first(writing(step(PRODUCER, texts(&[payload.as_str()]))), review);

        let out = drive(&p.store, &plan).await;

        assert_eq!(out.status, "failed", "person {person}: {out:?}");
        let j = journal(&p.db);
        assert_eq!(checker.calls(), 0);
        assert!(reviews_of(&j, PRODUCER).is_empty());
        assert!(
            j.items.iter().all(|i| i.kind != InboxKind::Review),
            "no Review item: {:#?}",
            j.items
        );
        let f = failures(&j);
        assert_eq!(f.len(), 1, "{:#?}", j.items);
        let words = format!("{} {}", f[0].title, f[0].body.words());
        assert!(words.contains("1 MiB (1,048,576 bytes)"), "{words}");
        assert!(!words.contains("canary-big-row"), "{words}");
    }
}

// ------------------------------------------------------------ person

/// Matrix rows 1 and 4 at the engine, a person reviewer: the Review item
/// is raised `Tainted` when an input is shown (here the earlier step's
/// clean output); the person's approve records the producing attempt and
/// the kind `handoff` on a tainted verdict.
#[tokio::test]
async fn a_person_review_shown_an_input_is_tainted_and_recorded() {
    let p = project();
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS]),
        step(PRODUCER, texts(&[FIRST_DRAFT])),
        person_review_reaching(PRODUCER, &[TABLE]),
    );
    let waiting = drive(&p.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let j = journal(&p.db);
    let made = j.attempt(PRODUCER, 1);
    assert_eq!(made.taint, Taint::Clean, "the producer read a clean output");
    let item = j
        .items
        .iter()
        .find(|i| i.kind == InboxKind::Review && i.step_run_id.as_deref() == Some(&made.id[..]))
        .cloned()
        .expect("the Review item");
    assert_eq!(item.taint, Taint::Tainted, "an input is shown");

    resolve(&p.store, &item.id, Decision::Approve, None);
    let out = go_on(&p.store, &waiting.run_id, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let v = run_verdicts(&p.db);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "approve");
    assert_eq!(v[0].taint, Taint::Tainted);
    assert_eq!(v[0].shown_attempt.as_deref(), Some(made.id.as_str()));
    assert_eq!(v[0].shown_kinds.as_deref(), Some("handoff"));
    assert_eq!(
        v[0].shown_bytes,
        Some((FIRST_DRAFT.len() + BEFORE_SAYS.len()) as i64)
    );
}

// ------------------------------------------------------------ row 9

/// Matrix row 9 (AD-43, after row 1): the review step journals only the
/// held hand-off as its input (no copy of the shown edges); the shown set
/// is derived again from the producer's own edges by the verdict's
/// `shown_attempt` and kinds, through `shown_inputs`, and equals what the
/// review was shown.
#[tokio::test]
async fn the_shown_set_is_derived_from_the_producers_edges_never_copied() {
    let p = project();
    let rows = fill_rows(&p, &[titled("r-1", "canary-lineage-4e22")]).await;
    let checker = says_in_turn(&[approve()]);
    let review = same_team_review(PRODUCER, checker.clone(), 2);
    let reach = review.reach.clone();
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS]),
        writing(step(PRODUCER, texts(&[FIRST_DRAFT]))),
        review,
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    let review_row = reviews_of(&j, PRODUCER).remove(0);
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    let inputs = j.inputs_of(&review_row.id);
    assert_eq!(inputs.len(), 1, "only the held hand-off: {inputs:#?}");
    assert_eq!(inputs[0].kind, "handoff");
    assert_eq!(inputs[0].label, d.label);

    let v = run_verdicts(&p.db);
    let producer_id = v[0].shown_attempt.clone().expect("the shown attempt");
    let producer = j
        .steps
        .iter()
        .find(|s| s.id == producer_id)
        .cloned()
        .unwrap();
    let reader = Reader::open(&p.db).unwrap();
    let shown = shown_inputs(&reader, &producer, &reach)
        .unwrap()
        .expect("within reach");
    assert_eq!(shown.producer, producer_id);
    let kinds: BTreeSet<ShownKind> = [ShownKind::HandOff, ShownKind::Rows].into_iter().collect();
    assert_eq!(shown.kinds, kinds);
    let derived: Vec<(String, String)> = shown
        .parts
        .iter()
        .map(|u| untrusted(&Part::Untrusted(u.clone())).unwrap())
        .collect();
    let seen = after_payload(&checker.requests()[0], &d.label);
    assert_eq!(derived, seen, "the same set, the same texts");
    assert_eq!(
        derived.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>(),
        vec![
            input_label(&format!("step:{BEFORE}@1")),
            input_label(&row_label(&rows[0])),
        ]
    );
    assert_eq!(
        shown.bytes,
        seen.iter().map(|(_, t)| t.len()).sum::<usize>(),
        "the inputs' bytes"
    );
}

// ------------------------------------------------------------ review fixes

/// Review fix (implementer, 2026-12-05): a producer that received a rows
/// hand-off of its own declared table is shown the hand-off's edge part
/// and each delivered row in its own fence `input:row:…`, each keeping the
/// row's engine id and version, never joined into one text, never twice;
/// and a reviewer reaching no table is still shown them (a hand-off needs
/// no grant). The kinds are `handoff` alone.
#[tokio::test]
async fn a_received_rows_hand_off_is_shown_row_by_row_with_no_grant() {
    let p = project();
    let before = Live::new(
        &p.db,
        vec![
            ask(vec![
                (
                    "table_write",
                    insert(titled("r-1", "canary-handed-one-4e22")),
                ),
                (
                    "table_write",
                    insert(titled("r-2", "canary-handed-two-4e22")),
                ),
            ]),
            say("collected"),
        ],
    );
    let checker = says_in_turn(&[approve()]);
    let mut plan = with_review(
        plan(vec![
            writing(step(BEFORE, before)),
            writing(step(PRODUCER, texts(&[FIRST_DRAFT]))),
            received(gate(GATE, never())),
        ]),
        into_step(
            PRODUCER,
            GATE,
            &[OTHER_TEAM],
            am_store::HandOffPayload::Output,
        ),
        ai_review_reaching(PRODUCER, checker.clone(), OTHER_TEAM, &[], 2),
    );
    plan.hand_offs
        .push(into_step(BEFORE, PRODUCER, &[TEAM], rows_payload()));

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    let request = &checker.requests()[0];
    let parts = user_parts(request);
    let shown = after_payload(request, &d.label);
    let labels: Vec<String> = shown.iter().map(|(l, _)| l.clone()).collect();
    let rows: Vec<&String> = labels
        .iter()
        .filter(|l| l.starts_with("input:row:"))
        .collect();
    assert_eq!(rows.len(), 2, "each delivered row once: {labels:#?}");
    assert_eq!(labels.len(), 3, "the edge part and two rows: {labels:#?}");
    assert!(labels[0].starts_with("input:handoff:"), "{labels:#?}");
    for row in rows {
        let found = parts.iter().find_map(|p| match p {
            Part::Untrusted(u) if u.label() == row.as_str() => Some(u.clone()),
            _ => None,
        });
        assert!(
            found.expect("its fence").row_shown().is_some(),
            "a row keeps its engine id and version: {row}"
        );
    }
    for canary in ["canary-handed-one-4e22", "canary-handed-two-4e22"] {
        assert_eq!(carriers(request, canary).len(), 1, "once, in its own fence");
    }
    let v = run_verdicts(&p.db);
    assert_eq!(v[0].shown_kinds.as_deref(), Some("handoff"));
}

/// Review fix: a person's Review item raised before its shown record was
/// written (a kill between the two commits) gets its record on the next
/// drive, and the verdict copies it.
#[tokio::test]
async fn an_item_raised_without_its_record_gets_one_on_the_next_drive() {
    let p = project();
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS]),
        step(PRODUCER, texts(&[FIRST_DRAFT])),
        person_review_reaching(PRODUCER, &[TABLE]),
    );
    let run = kill_on(&p.db, &plan, |r: &Reader| {
        r.runs().unwrap().iter().any(|run| {
            r.inbox_items(&run.id)
                .unwrap()
                .iter()
                .any(|i| i.kind == InboxKind::Review)
        })
    })
    .await;
    let item = Reader::open(&p.db)
        .unwrap()
        .inbox_items(&run)
        .unwrap()
        .into_iter()
        .find(|i| i.kind == InboxKind::Review)
        .unwrap();
    assert!(
        !Reader::open(&p.db)
            .unwrap()
            .review_shown_recorded(&item.id)
            .unwrap(),
        "killed before the record"
    );

    let waiting = go_on(&p.store, &run, &plan).await;

    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    assert!(
        Reader::open(&p.db)
            .unwrap()
            .review_shown_recorded(&item.id)
            .unwrap()
    );
    resolve(&p.store, &item.id, Decision::Approve, None);
    go_on(&p.store, &run, &plan).await;
    let v = run_verdicts(&p.db);
    assert_eq!(v[0].shown_kinds.as_deref(), Some("handoff"), "{v:#?}");
    assert_eq!(
        v[0].shown_bytes,
        Some((FIRST_DRAFT.len() + BEFORE_SAYS.len()) as i64)
    );
}

/// Review fix (round 1, AD-42; owner, 2026-12-05): a producer's
/// `step_output` edge whose output is gone (the journal changed behind the
/// engine, after the hold and before the review) is refused in words that
/// name the input, never shown as an empty fence: `shown_inputs` refuses,
/// the review makes no call and no review step, and the gate fails with one
/// Failure item naming the edge's label.
#[tokio::test]
async fn an_input_edge_with_no_output_fails_the_review_naming_it() {
    let p = project();
    let checker = says_in_turn(&[approve()]);
    let review = same_team_review(PRODUCER, checker.clone(), 2);
    let reach = review.reach.clone();
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS]),
        step(PRODUCER, texts(&[FIRST_DRAFT])),
        review,
    );
    // Killed right after the hold, before the review step exists.
    let run = kill_on(&p.db, &plan, |r: &Reader| {
        r.runs().unwrap().iter().any(|run| {
            r.deliveries_of_run(&run.id).unwrap().iter().any(|d| {
                d.review.as_deref() == Some("held")
                    && r.review_step_of(&d.from_step_run).unwrap().is_none()
            })
        })
    })
    .await;
    let j = journal(&p.db);
    let before = j.attempt(BEFORE, 1);
    let made = j.attempt(PRODUCER, 1);
    let edge = format!("step:{BEFORE}@1");
    assert!(
        shown_edges(&j, &made.id).iter().any(|e| e.label == edge),
        "the producer read the earlier output"
    );
    let conn = rusqlite::Connection::open(&p.db).unwrap();
    conn.execute(
        "UPDATE step_runs SET output = NULL WHERE id = ?1",
        rusqlite::params![before.id],
    )
    .unwrap();
    drop(conn);

    let reader = Reader::open(&p.db).unwrap();
    let words = shown_inputs(&reader, &made, &reach)
        .unwrap()
        .expect_err("an edge with no output is refused, not shown empty");
    assert!(words.contains(&edge), "names the input: {words}");
    drop(reader);

    let out = go_on(&p.store, &run, &plan).await;

    assert_eq!(out.status, "failed", "{out:?}");
    assert_eq!(checker.calls(), 0, "no review call, so no empty fence");
    let j = journal(&p.db);
    assert!(
        reviews_of(&j, PRODUCER).is_empty(),
        "no review step: {:#?}",
        j.shape()
    );
    let f = failures(&j);
    assert_eq!(f.len(), 1, "{:#?}", j.items);
    let failure = format!("{} {}", f[0].title, f[0].body.words());
    assert!(
        failure.contains(&edge),
        "the Failure item names the input: {failure}"
    );
    assert!(
        run_verdicts(&p.db)
            .iter()
            .all(|v| v.verdict != "approve" && v.verdict != "return"),
        "neither an approve nor a return"
    );
}

// ------------------------------------------------------------ story 4.28 (DR-293)

/// The open Review item on an attempt of [`PRODUCER`] in `run`.
fn review_item_of(db: &std::path::Path, run: &str) -> am_store::InboxItemRow {
    let found: Vec<am_store::InboxItemRow> = Reader::open(db)
        .unwrap()
        .inbox_items(run)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == InboxKind::Review)
        .collect();
    assert_eq!(found.len(), 1, "one Review item: {found:#?}");
    found.into_iter().next().unwrap()
}

/// The earlier step's output, gone behind the engine (the rig of
/// `an_input_edge_with_no_output_fails_the_review_naming_it`).
fn drop_before_output(db: &std::path::Path) {
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.execute(
        "UPDATE step_runs SET output = NULL WHERE step_key = ?1",
        rusqlite::params![BEFORE],
    )
    .unwrap();
}

/// The failure end story 4.28 pins for a shown-input refusal after a
/// Review item exists (DR-293): the run is `failed`; exactly one Failure
/// item, whose words name the refused input; the held delivery's hold
/// ended `failed`; the old Review item is still there, and a person's
/// approve of it is refused; no verdict is the item's, and no shown record
/// was written for it.
fn assert_failed_naming(
    db: &std::path::Path,
    store: &Store,
    out: &am_engine::run::RunOutcome,
    item: &str,
    edge: &str,
) {
    assert_eq!(out.status, "failed", "{out:?}");
    let j = journal(db);
    let f = failures(&j);
    assert_eq!(f.len(), 1, "one Failure item: {:#?}", j.items);
    let words = format!("{} {}", f[0].title, f[0].body.words());
    assert!(
        words.contains(edge),
        "the Failure item names the input: {words}"
    );
    assert!(
        out.reason.as_deref().is_some_and(|r| r.contains(edge)),
        "the run's reason names it: {out:?}"
    );
    assert_eq!(
        j.runs.iter().find(|r| r.id == out.run_id).unwrap().status,
        "failed"
    );
    let held = deliveries_from(db, &out.run_id, PRODUCER)
        .into_iter()
        .last()
        .expect("the held delivery");
    assert_eq!(
        held.review.as_deref(),
        Some("failed"),
        "the hold ended failed: {held:#?}"
    );
    assert_ne!(held.status, "delivered", "{held:#?}");
    assert!(
        j.items
            .iter()
            .any(|i| i.id == item && i.kind == InboxKind::Review),
        "the old Review item stays as it was: {:#?}",
        j.items
    );
    assert!(
        store
            .writer()
            .resolve_inbox_item(person(), item, Decision::Approve, None)
            .is_err(),
        "approving the old Review item is refused (its hold ended)"
    );
    let v = run_verdicts(db);
    assert!(
        v.iter().all(|v| v.item_id.as_deref() != Some(item)),
        "no verdict of the item: {v:#?}"
    );
    assert!(
        v.iter().all(|v| v.verdict != "approve"),
        "nothing approved: {v:#?}"
    );
    assert!(
        !Reader::open(db)
            .unwrap()
            .review_shown_recorded(item)
            .unwrap(),
        "no shown record for the item"
    );
    // Story 4.30 (DR-320): a person closes the item left behind.
    store
        .writer()
        .resolve_inbox_item(person(), item, Decision::Dismiss, None)
        .expect("a person closes the leftover item");
    let reader = Reader::open(db).unwrap();
    let closed = reader.inbox_item(item).unwrap().unwrap();
    assert_eq!(
        closed.closed.as_deref(),
        Some("review_refused"),
        "{closed:#?}"
    );
    assert_eq!(closed.decision, None, "{closed:#?}");
    assert!(
        !reader.open_items().unwrap().iter().any(|i| i.id == item),
        "no longer open in the Inbox"
    );
}

/// Story 4.28 matrix M1 (DR-293; AD-42, AD-43): a person's Review item is
/// raised and the run is killed before its shown record; on the resumed
/// drive the shown check refuses (the producer's `step_output` edge's
/// output is gone). The refusal is never dropped: the gate fails closed
/// with words naming the input (see [`assert_failed_naming`]).
#[tokio::test]
async fn a_resumed_review_item_whose_shown_check_refuses_fails_the_gate_in_words() {
    let p = project();
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS]),
        step(PRODUCER, texts(&[FIRST_DRAFT])),
        person_review_reaching(PRODUCER, &[TABLE]),
    );
    let run = kill_on(&p.db, &plan, |r: &Reader| {
        r.runs().unwrap().iter().any(|run| {
            r.inbox_items(&run.id)
                .unwrap()
                .iter()
                .any(|i| i.kind == InboxKind::Review)
        })
    })
    .await;
    let item = review_item_of(&p.db, &run);
    assert!(
        !Reader::open(&p.db)
            .unwrap()
            .review_shown_recorded(&item.id)
            .unwrap(),
        "killed before the record"
    );
    let edge = format!("step:{BEFORE}@1");
    drop_before_output(&p.db);

    let out = go_on(&p.store, &run, &plan).await;

    assert_failed_naming(&p.db, &p.store, &out, &item.id, &edge);
}

/// A reviewer model that, on its `on`-th call, drops the earlier step's
/// output behind the engine (after the review step started and recorded
/// what it was shown), then plays its `FakeLlm`'s next turn.
struct DropsBeforeOn {
    db: std::path::PathBuf,
    llm: std::sync::Arc<am_testkit::FakeLlm>,
    on: usize,
    calls: std::sync::atomic::AtomicUsize,
}

impl am_domain::LlmProvider for DropsBeforeOn {
    fn reports_off_this_mac(&self, model: &str) -> bool {
        self.llm.reports_off_this_mac(model)
    }
    fn account_id(&self) -> String {
        "drops-before".into()
    }
    fn capabilities(&self, model: &str) -> am_domain::ModelCapabilities {
        self.llm.capabilities(model)
    }
    fn check_file_parts(
        &self,
        request: &am_domain::ChatRequest,
    ) -> Result<(), am_domain::ProviderError> {
        self.llm.check_file_parts(request)
    }
    fn stream(
        &self,
        request: am_domain::ChatRequest,
        cancel: std::sync::Arc<dyn am_domain::CancelSignal>,
        sink: std::sync::Arc<dyn am_domain::EventSink>,
    ) -> am_domain::BoxFuture<Result<am_domain::ChatOutcome, am_domain::ProviderError>> {
        let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        if n == self.on {
            drop_before_output(&self.db);
        }
        self.llm.stream(request, cancel, sink)
    }
}

/// Story 4.28 matrix M2 (DR-293; AD-42 *Escalation to a person*, AD-43):
/// an AI review escalates (its second return passes `max_returns: 1`) and
/// the shown check refuses when the escalated item's record is written
/// (the producer's `step_output` edge lost its output during the second
/// review call). Same failure end as M1: the gate fails closed with the
/// words, never waiting on an item whose record was dropped.
#[tokio::test]
async fn an_escalation_whose_shown_check_refuses_fails_the_gate_in_words() {
    let p = project();
    let checker = std::sync::Arc::new(DropsBeforeOn {
        db: p.db.clone(),
        llm: says_in_turn(&[returned(NOTE), returned(NOTE)]),
        on: 2,
        calls: std::sync::atomic::AtomicUsize::new(0),
    });
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS, BEFORE_SAYS]),
        step(PRODUCER, texts(&[FIRST_DRAFT, SECOND_DRAFT])),
        same_team_review(PRODUCER, checker.clone(), 1),
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(
        checker.calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "two AI reviews, then the escalation"
    );
    let item = review_item_of(&p.db, &out.run_id);
    let j = journal(&p.db);
    let last = j.attempts(PRODUCER).into_iter().last().unwrap();
    assert_eq!(last.attempt, 2, "{:#?}", j.shape());
    let edge = shown_edges(&j, &last.id)
        .into_iter()
        .map(|e| e.label)
        .find(|l| l.starts_with(&format!("step:{BEFORE}@")))
        .expect("the producer read the earlier output");
    assert_failed_naming(&p.db, &p.store, &out, &item.id, &edge);
}
