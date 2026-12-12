//! Epic 4 story 22, the reviewer's reach (AD-42 *Reviewer's reach*, owner
//! 2026-12-05; matrix row 7): rows are shown to a reviewer
//! only when its seat may read them, by its team or a `grants:` entry in
//! the run's pinned snapshot (here `ReviewPlan.reach`, which am-app builds
//! from that snapshot). A hand-off input is shown to any reviewer.
//!
//! A refusal fails the gate before any review call or item: a Failure item
//! names the input (the table) and the missing grant ("seat `x` of team
//! `t` holds no grant to table `y`"); no row text reaches the reviewer, an item, the run's reason or the audit. With
//! the grant in the reach, the same input is shown. A queued AI review a
//! resume finds unstarted fails through the existing unread path, with the
//! code `reach`. A named document's reach comes with its read site in epic
//! 7 story 2 (owner, 2026-12-05).
//!
//! Plans are built in code with generic ids (AD-23). FakeLlm only. Written
//! before the reach exists (tester, 2026-12-05).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/review.rs"]
mod review;

#[path = "support/review_inputs.rs"]
mod review_inputs;

use am_domain::{InboxKind, Taint};
use am_engine::run::{ReviewPlan, RunOutcome, RunPlan};
use am_store::Reader;
use handoff::*;
use review::*;
use review_inputs::*;
use support::*;

/// The canary in the producer's table row.
const ROW_CANARY: &str = "canary-reach-row-4e22";

/// Every place a refused input's text must not reach.
fn holds_nowhere(p: &Project, out: &RunOutcome, canary: &str) {
    let j = journal(&p.db);
    for item in &j.items {
        assert!(
            !item.title.contains(canary) && !item.body.words().contains(canary),
            "no input text in an item: {item:#?}"
        );
    }
    for e in &j.audit {
        assert!(
            !e.to_string().contains(canary),
            "no input text in the audit: {e}"
        );
    }
    assert!(
        !out.reason.clone().unwrap_or_default().contains(canary),
        "{out:?}"
    );
}

/// The one Failure item of the reviewed run, as its words.
fn failure_words(p: &Project) -> String {
    let j = journal(&p.db);
    let f = failures(&j);
    assert_eq!(f.len(), 1, "exactly one Failure item: {:#?}", j.items);
    format!("{} {}", f[0].title, f[0].body.words())
}

/// The run of a producer declaring [`TABLE`] (one row in it) reviewed by
/// `review`.
async fn table_run(p: &Project, review: ReviewPlan) -> RunOutcome {
    fill_rows(p, &[titled("r-1", ROW_CANARY)]).await;
    let plan = flow_first(writing(step(PRODUCER, texts(&[FIRST_DRAFT]))), review);
    drive(&p.store, &plan).await
}

/// Matrix row 7, a table: a reviewer of another team with no grant to the
/// producer's table fails the gate naming the table, the reviewer seat,
/// its team and the missing grant; no review call, no review step, no row
/// text anywhere. With the table in its reach (a `grants:` entry for its
/// team), the row is shown.
#[tokio::test]
async fn a_reviewer_without_a_grant_to_the_producers_table_fails_the_gate() {
    let p = project();
    let checker = says_in_turn(&[approve()]);
    let out = table_run(
        &p,
        ai_review_reaching(PRODUCER, checker.clone(), OTHER_TEAM, &[OTHER_TABLE], 2),
    )
    .await;

    assert_eq!(out.status, "failed", "{out:?}");
    assert_eq!(checker.calls(), 0, "no review call");
    let j = journal(&p.db);
    assert!(
        reviews_of(&j, PRODUCER).is_empty(),
        "no review step: {:#?}",
        j.shape()
    );
    let words = failure_words(&p);
    for needed in [TABLE, CHECKER, OTHER_TEAM, "grant"] {
        assert!(words.contains(needed), "names `{needed}`: {words}");
    }
    holds_nowhere(&p, &out, ROW_CANARY);
    assert!(
        run_verdicts(&p.db)
            .iter()
            .all(|v| v.verdict != "approve" && v.verdict != "return"),
        "a refusal is never an approve or a return"
    );
    assert_eq!(
        Reader::open(&p.db)
            .unwrap()
            .returns_of_gate(&out.run_id, PRODUCER)
            .unwrap(),
        0
    );

    // Granted: the same reviewer team, the table in its reach.
    let p = project();
    let checker = says_in_turn(&[approve()]);
    let out = table_run(
        &p,
        ai_review_reaching(
            PRODUCER,
            checker.clone(),
            OTHER_TEAM,
            &[OTHER_TABLE, TABLE],
            2,
        ),
    )
    .await;
    assert_eq!(out.status, "waiting_human", "{out:?}");
    assert_eq!(checker.calls(), 1);
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    let shown = after_payload(&checker.requests()[0], &d.label);
    assert_eq!(shown.len(), 1, "{shown:#?}");
    assert!(shown[0].0.starts_with(&format!("input:row:{TABLE}/")));
    assert!(shown[0].1.contains(ROW_CANARY));
}

/// Matrix row 7, a person reviewer: refused before the Review item is
/// raised (no item, a Failure item naming the table and the grant); with
/// the table in reach, the item is raised `Tainted`.
#[tokio::test]
async fn a_person_reviewer_without_reach_gets_no_review_item() {
    for granted in [false, true] {
        let p = project();
        let tables: &[&str] = if granted { &[TABLE] } else { &[] };
        let out = table_run(&p, person_review_reaching(PRODUCER, tables)).await;
        let j = journal(&p.db);
        let reviews: Vec<_> = j
            .items
            .iter()
            .filter(|i| i.kind == InboxKind::Review)
            .cloned()
            .collect();
        if granted {
            assert_eq!(out.status, "waiting_human", "{out:?}");
            assert_eq!(reviews.len(), 1, "{:#?}", j.items);
            assert_eq!(reviews[0].taint, Taint::Tainted);
            continue;
        }
        assert_eq!(out.status, "failed", "{out:?}");
        assert!(reviews.is_empty(), "no Review item: {:#?}", j.items);
        let words = failure_words(&p);
        for needed in [TABLE, PERSON, "grant"] {
            assert!(words.contains(needed), "names `{needed}`: {words}");
        }
        holds_nowhere(&p, &out, ROW_CANARY);
    }
}

/// A hand-off input is shown to any reviewer, whatever its reach: a
/// reviewer of another team reaching nothing is shown the producer's
/// `next` input.
#[tokio::test]
async fn a_hand_off_input_is_shown_to_any_reviewer() {
    let p = project();
    let checker = says_in_turn(&[approve()]);
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS]),
        step(PRODUCER, texts(&[FIRST_DRAFT])),
        ai_review_reaching(PRODUCER, checker.clone(), OTHER_TEAM, &[], 2),
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(
        shown_labels(&checker.requests()[0], &d.label),
        vec![input_label(&format!("step:{BEFORE}@1"))]
    );
}

/// Boundaries (a resume): the AI review was started (`StartReview`) while
/// the reach allowed the table, then the process died before the review
/// attempt started. Resumed on a plan whose reach no longer allows it, the
/// queued review fails through the unread path with the code `reach`: a
/// `failed` verdict, one Failure item naming the table, no review call.
#[tokio::test]
async fn a_queued_review_a_resume_finds_out_of_reach_fails_with_code_reach() {
    let p = project();
    fill_rows(&p, &[titled("r-1", ROW_CANARY)]).await;
    let checker = says_in_turn(&[approve()]);
    let granted = flow_first(
        writing(step(PRODUCER, texts(&[FIRST_DRAFT]))),
        ai_review_reaching(PRODUCER, checker.clone(), OTHER_TEAM, &[TABLE], 2),
    );
    let key = review_key(PRODUCER);
    let run = kill_on(&p.db, &granted, move |reader| {
        reader.runs().unwrap().iter().any(|r| {
            reader
                .steps(&r.id)
                .unwrap()
                .iter()
                .any(|s| s.step_key == key && s.status == "queued")
        })
    })
    .await;
    let refused: RunPlan = flow_first(
        writing(step(PRODUCER, texts(&[FIRST_DRAFT]))),
        ai_review_reaching(PRODUCER, checker.clone(), OTHER_TEAM, &[], 2),
    );

    let out = resume(&p.db, &run, &refused).await;

    assert_eq!(out.status, "failed", "{out:?}");
    assert_eq!(checker.calls(), 0, "no review call");
    let v = verdicts(&p.db, &run);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "failed");
    assert_eq!(v[0].code.as_deref(), Some("reach"));
    let words = failure_words(&p);
    assert!(words.contains(TABLE), "{words}");
    holds_nowhere(&p, &out, ROW_CANARY);
}
