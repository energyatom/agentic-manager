//! Trust test (AD-10 (a) to (c), AD-36 amended 2026-12-07; epic 4 story
//! 24): the one structured-output reader is a pure function over text, so a
//! fenced reply keeps its type and taint. From a tainted step, the reader's
//! text (the JSON without the fence) is still tainted at rest, reaches the
//! next step only inside the `UntrustedData` fence (never a `TrustedInput`)
//! and taints that step; a tainted step's fenced loop-back reasons reach
//! the target fenced and taint it. Unwrapping never launders taint.
//!
//! FakeLlm only; taint planted with a poisoned plan input. Written before
//! the reader exists (tester, 2026-12-08).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

use am_domain::Taint;
use am_engine::run::run_plan;
use am_store::StepInput;
use support::*;
use tokio_util::sync::CancellationToken;

const GOOD: &str = r#"{"line":"hello"}"#;
const R1: &str = r#"{"reasons":["r1 tighten the opening"]}"#;
const DONE: &str = r#"{"reasons":[]}"#;

fn fenced_json(value: &str) -> String {
    format!("```json\n{value}\n```")
}

/// A tainted step's fenced final message passes its schema; its stored
/// output is the JSON without the fence and stays tainted; the next step
/// gets it inside the fence (labelled `step:write@1`, the JSON only), no
/// trusted part, and is tainted itself; its input row says so.
#[tokio::test]
async fn a_fenced_reply_from_a_tainted_step_stays_tainted() {
    let p = project();
    let message = fenced_json(GOOD);
    let write = texts(&[message.as_str()]);
    let read = texts(&["read it"]);
    let plan = plan(vec![
        poisoned(with_schema(step("write", write.clone()), line_schema())),
        step("read", read.clone()),
    ]);

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(write.calls(), 1, "no repair");
    let j = journal(&p.db);
    let (w, r) = (j.attempt("write", 1), j.attempt("read", 1));
    assert_eq!(w.output.as_deref(), Some(GOOD), "the reader's text");
    assert_eq!(w.taint, Taint::Tainted, "the journal keeps the taint");
    assert_eq!(r.taint, Taint::Tainted, "the reader step is tainted");
    assert_eq!(
        j.inputs_of(&r.id),
        vec![StepInput {
            kind: "step_output".into(),
            from_step_run: Some(w.id.clone()),
            from_item: None,
            from_row: None,
            label: "step:write@1".into(),
            taint: Taint::Tainted,
        }]
    );
    let parts = user_parts(&read.requests()[0]);
    assert_eq!(
        fenced(&parts, "step:write@1"),
        GOOD,
        "fenced, without the code fence"
    );
    assert!(no_trusted(&parts), "never a TrustedInput: {parts:#?}");
}

/// The same step untainted: the reader's text is a `TrustedInput`, and
/// nothing is tainted (the reader adds no taint either).
#[tokio::test]
async fn a_fenced_reply_from_a_clean_step_stays_clean() {
    let p = project();
    let message = fenced_json(GOOD);
    let read = texts(&["read it"]);
    let plan = plan(vec![
        with_schema(step("write", texts(&[message.as_str()])), line_schema()),
        step("read", read.clone()),
    ]);

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert!(
        j.steps.iter().all(|s| s.taint == Taint::Clean),
        "{:#?}",
        j.steps
    );
    assert_eq!(j.attempt("write", 1).output.as_deref(), Some(GOOD));
    assert_eq!(
        trusted(&user_parts(&read.requests()[0]), "step:write@1").text(),
        GOOD
    );
}

/// A tainted loop-back step's fenced reasons: with no output schema its
/// stored output is kept as written (AD-36) and tainted; the target's next attempt gets the
/// reasons only inside the fence and is tainted.
#[tokio::test]
async fn fenced_reasons_from_a_tainted_step_reach_the_target_fenced() {
    let p = project();
    let draft = texts(&["version one", "version two"]);
    let check = texts(&[fenced_json(R1).as_str(), fenced_json(DONE).as_str()]);
    let plan = plan(vec![
        step("draft", draft.clone()),
        poisoned(looping("check", check.clone(), "draft", 2)),
    ]);

    let outcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let first = j.attempt("check", 1);
    assert_eq!(first.status, "looped_back", "{:?}", j.shape());
    assert_eq!(first.output.as_deref(), Some(fenced_json(R1).as_str()));
    assert_eq!(first.taint, Taint::Tainted);
    let again = j.attempt("draft", 2);
    assert_eq!(again.taint, Taint::Tainted, "the target is tainted");
    let parts = user_parts(&draft.requests()[1]);
    let reasons = fenced(&parts, "loop-back:check@1");
    assert!(reasons.contains("r1 tighten the opening"), "{reasons}");
    assert!(!reasons.contains("```"), "{reasons}");
    assert!(no_trusted(&parts), "never a TrustedInput: {parts:#?}");
}
