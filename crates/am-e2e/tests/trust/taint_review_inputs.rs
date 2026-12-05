//! Trust test (AD-10, AD-42 *Reviewer sees the producing step's inputs*,
//! amended 2026-12-05; epic 4 story 22, matrix rows 1, 2 and 5, the taint
//! half): showing a reviewer any input of the producing attempt taints the
//! review, and taint never launders.
//!
//! - Every shown input is `UntrustedData` in its own fence, whatever its
//!   taint: a clean `next` output is fenced too, never a `TrustedInput`;
//!   the held payload keeps its form (a clean output payload stays a
//!   `TrustedInput`).
//! - Shown text is never journaled: the review's prompt parts for an input
//!   hold no text, and the review step journals no input edge but the held
//!   hand-off.
//! - The review attempt starts `Tainted`; its verdict is tainted; its
//!   return note reaches the producer's next attempt fenced, as a tainted
//!   `review_note`, and taints it.
//! - A retry's review is tainted the same way.
//! - A review shown nothing keeps today's behaviour: clean, the payload
//!   trusted, the return note a trusted part.
//! - A person shown an input gets a `Tainted` Review item; the person's own
//!   return note stays a clean `gate_note` (AD-10 (b)).
//!
//! Plans are built in code with generic ids. FakeLlm only. Written before
//! the shown inputs exist (tester, 2026-12-05).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/handoff.rs"]
mod handoff;

#[path = "../engine/support/review.rs"]
mod review;

#[path = "../engine/support/review_inputs.rs"]
mod review_inputs;

use am_domain::{Decision, HumanActor, InboxKind, Part, REVIEWER_HAT, Taint};
use am_engine::run::continue_run;
use am_store::PromptKind;
use handoff::*;
use review::*;
use review_inputs::*;
use support::*;
use tokio_util::sync::CancellationToken;

/// Matrix rows 1 and 5 (taint): a clean earlier output reaches a clean
/// producer as a trusted input, but the reviewer is shown it fenced: the
/// payload stays a `TrustedInput`, the input is `Untrusted` under
/// `input:step:earlier@1`, the review attempt and its verdict are
/// `Tainted`, the journaled part holds no text, the review step's only
/// input is the held hand-off. Its return note reaches the producer's
/// attempt 2 fenced, as a tainted `review_note`, and taints it.
#[tokio::test]
async fn a_clean_input_shown_to_the_reviewer_is_fenced_and_taints_the_review() {
    let p = project();
    let producer = texts(&[FIRST_DRAFT, SECOND_DRAFT]);
    let checker = says_in_turn(&[returned(NOTE), approve()]);
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS]),
        step(PRODUCER, producer.clone()),
        same_team_review(PRODUCER, checker.clone(), 2),
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    let first = j.attempt(PRODUCER, 1);
    assert_eq!(first.taint, Taint::Clean, "a clean producer");
    let review = reviews_of(&j, PRODUCER);
    assert_eq!(review.len(), 2, "{:#?}", j.shape());
    assert_eq!(review[0].taint, Taint::Tainted, "an input is shown");

    let ds = deliveries_from(&p.db, &out.run_id, PRODUCER);
    let request = &checker.requests()[0];
    let parts = user_parts(request);
    assert_eq!(
        trusted(&parts, &ds[0].label).text(),
        FIRST_DRAFT,
        "the clean payload keeps its form"
    );
    let label = input_label(&format!("step:{BEFORE}@1"));
    assert_eq!(fenced(&parts, &label), BEFORE_SAYS);
    for carrier in carriers(request, BEFORE_SAYS) {
        assert!(
            matches!(&carrier, Part::Untrusted(u) if u.label() == label),
            "the input is never trusted: {carrier:#?}"
        );
    }
    let journaled = j
        .parts_of(&review[0].id)
        .into_iter()
        .find(|pp| pp.label == label)
        .expect("the input's journaled part");
    assert_eq!(journaled.kind, PromptKind::Untrusted);
    assert_eq!(journaled.text, None, "no shown text in the journal");
    let inputs = j.inputs_of(&review[0].id);
    assert_eq!(inputs.len(), 1, "{inputs:#?}");
    assert_eq!(inputs[0].kind, "handoff");

    let v = run_verdicts(&p.db);
    assert_eq!(v[0].verdict, "return");
    assert_eq!(v[0].taint, Taint::Tainted);

    let second = j.attempt(PRODUCER, 2);
    let notes: Vec<_> = j
        .inputs_of(&second.id)
        .into_iter()
        .filter(|i| i.kind == "review_note")
        .collect();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].taint, Taint::Tainted);
    assert_eq!(second.taint, Taint::Tainted, "the note taints the producer");
    let again = user_parts(&producer.requests()[1]);
    assert_eq!(fenced(&again, &note_label(PRODUCER, 1)), NOTE);
    assert!(
        !again
            .iter()
            .any(|p| matches!(p, Part::Trusted(t) if t.label() == note_label(PRODUCER, 1))),
        "never a trusted note"
    );
}

/// Matrix row 2 (taint): the retry's review is shown attempt 2's edges and
/// is tainted too; its verdict is tainted; nothing clears taint.
#[tokio::test]
async fn a_retrys_review_is_tainted_by_its_own_inputs() {
    let p = project();
    let producer = texts(&[FIRST_DRAFT, SECOND_DRAFT]);
    let checker = says_in_turn(&[returned(NOTE), approve()]);
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS]),
        step(PRODUCER, producer),
        same_team_review(PRODUCER, checker.clone(), 2),
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    let review = reviews_of(&j, PRODUCER);
    assert_eq!(review.len(), 2);
    assert!(review.iter().all(|r| r.taint == Taint::Tainted));
    let v = run_verdicts(&p.db);
    assert_eq!(v.len(), 2);
    assert!(v.iter().all(|v| v.taint == Taint::Tainted), "{v:#?}");
    let ds = deliveries_from(&p.db, &out.run_id, PRODUCER);
    let shown = after_payload(&checker.requests()[1], &ds[1].label);
    assert_eq!(
        shown.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>(),
        vec![input_label(&format!("step:{BEFORE}@1"))],
        "the review note is never shown"
    );
}

/// Matrix row 5 (taint): a clean first step shown nothing: the review is
/// clean, the payload a `TrustedInput`, the return note a trusted part of
/// the producer's clean attempt 2.
#[tokio::test]
async fn a_review_shown_nothing_stays_clean() {
    let p = project();
    let producer = texts(&[FIRST_DRAFT, SECOND_DRAFT]);
    let checker = says_in_turn(&[returned(NOTE), approve()]);
    let out = drive(&p.store, &ai_flow(producer.clone(), checker.clone(), 2)).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    assert_eq!(reviews_of(&j, PRODUCER)[0].taint, Taint::Clean);
    let ds = deliveries_from(&p.db, &out.run_id, PRODUCER);
    let parts = user_parts(&checker.requests()[0]);
    assert_eq!(trusted(&parts, &ds[0].label).text(), FIRST_DRAFT);
    assert!(
        parts.iter().all(|p| !matches!(p, Part::Untrusted(_))),
        "nothing fenced: {parts:#?}"
    );
    let second = j.attempt(PRODUCER, 2);
    assert_eq!(second.taint, Taint::Clean);
    let again = user_parts(&producer.requests()[1]);
    assert_eq!(trusted(&again, &note_label(PRODUCER, 1)).text(), NOTE);
}

/// Matrix row 4 at the engine (taint): a person shown an input gets a
/// `Tainted` Review item; the person's return note stays a clean
/// `gate_note` on the producer's next attempt (AD-10 (b)), and the
/// verdict carries at least the item's taint.
#[tokio::test]
async fn a_person_shown_an_input_gets_a_tainted_item_and_their_note_stays_trusted() {
    let p = project();
    let producer = texts(&[FIRST_DRAFT, SECOND_DRAFT]);
    let plan = flow_with_before(
        texts(&[BEFORE_SAYS]),
        step(PRODUCER, producer.clone()),
        person_review_reaching(PRODUCER, &[TABLE]),
    );
    let waiting = drive(&p.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let j = journal(&p.db);
    let item = j
        .items
        .iter()
        .find(|i| i.kind == InboxKind::Review)
        .cloned()
        .expect("the Review item");
    assert_eq!(item.taint, Taint::Tainted);

    p.store
        .writer()
        .resolve_inbox_item(
            HumanActor::new("owner", REVIEWER_HAT),
            &item.id,
            Decision::Return,
            Some("Shorter, please.".into()),
        )
        .unwrap();
    let again = continue_run(&p.store, &waiting.run_id, &plan, CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(again.status, "waiting_human", "{again:?}");
    let j = journal(&p.db);
    let second = j.attempt(PRODUCER, 2);
    let notes: Vec<_> = j
        .inputs_of(&second.id)
        .into_iter()
        .filter(|i| i.kind == "gate_note")
        .collect();
    assert_eq!(notes.len(), 1, "{:#?}", j.inputs_of(&second.id));
    assert_eq!(notes[0].taint, Taint::Clean, "the person's own words");
    assert_eq!(second.taint, Taint::Clean);
    let v = run_verdicts(&p.db);
    assert_eq!(v[0].verdict, "return");
    assert_eq!(v[0].taint, Taint::Tainted, "at least the item's taint");
}
