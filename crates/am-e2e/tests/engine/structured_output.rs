//! Epic 4 story 24 (AD-36 amended 2026-12-07, AD-42) at the engine: every
//! schema-validated model output goes through `am_engine::structured::read`
//! before any parse. It accepts the bare value (unchanged) or exactly one
//! fenced block (```` ```json ```` or ```` ``` ````, nothing around it);
//! everything else is refused in today's words, with today's one repair.
//!
//! - **Stored without the fence:** a fenced final message that matches its
//!   schema is the step's journal output as the reader returned it (the
//!   JSON between the fence lines), and so is what the next step reads.
//! - **Loop-back:** a fenced reasons object loops back; its stored output
//!   and the target's reasons are the JSON without the fence.
//! - **AI review:** gemma's recorded fenced verdict
//!   (`fixtures/structured-output/gemma_fenced_verdict.txt`) is a clear
//!   return with its note, where at baseline it was `unclear`/`shape`; the
//!   review step's output is the reader's text.
//! - **Refused:** each refused form gets exactly one repair and stays
//!   refused; an AI verdict still unclear after its repair counts as a
//!   return against `max_returns`, never an approve.
//! - **Bare:** unchanged, whitespace included.
//!
//! FakeLlm only; no network. Taint is `tests/trust/taint_structured_output.rs`.
//! Written before the reader exists (tester, 2026-12-08).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/review.rs"]
mod review;

use std::sync::Arc;

use am_engine::run::{RunOutcome, StepPlan, run_plan};
use am_testkit::{FakeLlm, ScriptedTurn};
use handoff::*;
use review::*;
use support::*;
use tokio_util::sync::CancellationToken;

const GOOD: &str = r#"{"line":"hello"}"#;
const R1: &str = r#"{"reasons":["r1 tighten the opening"]}"#;
const DONE: &str = r#"{"reasons":[]}"#;

fn fenced_json(value: &str) -> String {
    format!("```json\n{value}\n```")
}

/// Gemma's recorded reply, bytes verbatim.
fn gemma() -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/structured-output/gemma_fenced_verdict.txt"),
    )
    .expect("the fixture is readable")
}

/// The JSON between gemma's fence lines, and its note.
fn gemma_inner() -> (String, String) {
    let reply = gemma();
    let inner = reply["```json\n".len()..reply.len() - "\n```".len()].to_string();
    let value: serde_json::Value = serde_json::from_str(&inner).unwrap();
    let note = value["note"].as_str().unwrap().to_string();
    (inner, note)
}

/// The forms the reader refuses (the plan's matrix rows "Text before /
/// after" to "prose with an object"), around a schema-valid `line` object.
fn refused_forms() -> Vec<(&'static str, String)> {
    vec![
        ("text before", format!("Sure:\n```json\n{GOOD}\n```")),
        ("text after", format!("```json\n{GOOD}\n```\nThanks")),
        (
            "two blocks",
            format!("```json\n{GOOD}\n```\n```json\n{GOOD}\n```"),
        ),
        ("tag yaml", format!("```yaml\n{GOOD}\n```")),
        ("tag JSON", format!("```JSON\n{GOOD}\n```")),
        ("tag with a space", format!("```json \n{GOOD}\n```")),
        ("space before the tag", format!("``` json\n{GOOD}\n```")),
        ("unclosed", format!("```json\n{GOOD}")),
        ("empty", "```json\n\n```".to_string()),
        (
            "fence line inside",
            "```json\n{\n```\n\"line\":\"hello\"}\n```".to_string(),
        ),
        ("leading BOM", format!("\u{FEFF}```json\n{GOOD}\n```")),
        ("prose with an object", format!("Here it is: {GOOD}")),
    ]
}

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

// ------------------------------------------------------------ fenced output

/// A fenced final message passes its schema with one call (no repair); the
/// step's journal output is the JSON without the fence, and the next step
/// reads that JSON (its `step:write@1` input), never the fence. Tagged,
/// untagged and CRLF forms alike.
#[tokio::test]
async fn a_fenced_final_message_passes_and_is_stored_and_handed_on_without_the_fence() {
    for message in [
        fenced_json(GOOD),
        format!("```\n{GOOD}\n```"),
        format!("```json\r\n{GOOD}\r\n```\r\n"),
        format!("\n  ```json\n{GOOD}\n```\n\n"),
    ] {
        let p = project();
        let write = texts(&[message.as_str(), "never"]);
        let read = texts(&["read it"]);

        let outcome = run(
            &p,
            vec![
                with_schema(step("write", write.clone()), line_schema()),
                step("read", read.clone()),
            ],
        )
        .await;

        assert_eq!(outcome.status, "succeeded", "{message:?}: {outcome:?}");
        assert_eq!(write.calls(), 1, "{message:?}: no repair");
        let j = journal(&p.db);
        let row = j.attempt("write", 1);
        assert_eq!(row.output.as_deref(), Some(GOOD), "{message:?}: stored");
        assert!(
            j.steps
                .iter()
                .filter_map(|s| s.output.as_deref())
                .all(|o| !o.contains("```")),
            "{message:?}: the fenced original is not stored a second time"
        );
        let parts = user_parts(&read.requests()[0]);
        assert_eq!(
            trusted(&parts, "step:write@1").text(),
            GOOD,
            "{message:?}: the next step's input"
        );
        assert!(
            carriers(&read.requests()[0], "```").is_empty(),
            "{message:?}: no fence reaches the next step"
        );
    }
}

/// A bare message is unchanged on every path: stored as written (its
/// whitespace too) and handed on as written.
#[tokio::test]
async fn a_bare_message_is_unchanged() {
    let p = project();
    let message = format!("  {GOOD}\n");
    let write = texts(&[message.as_str()]);
    let read = texts(&["read it"]);

    let outcome = run(
        &p,
        vec![
            with_schema(step("write", write.clone()), line_schema()),
            step("read", read.clone()),
        ],
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(
        j.attempt("write", 1).output.as_deref(),
        Some(message.as_str())
    );
    assert_eq!(write.calls(), 1);
}

/// A step with no output schema (and no loop-back) keeps its final message
/// as it is, fence and all.
#[tokio::test]
async fn a_step_with_no_schema_keeps_its_message_as_it_is() {
    let p = project();
    let message = fenced_json(GOOD);
    let write = texts(&[message.as_str()]);

    let outcome = run(&p, vec![step("write", write.clone())]).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(
        j.attempt("write", 1).output.as_deref(),
        Some(message.as_str())
    );
}

// ------------------------------------------------------------ loop-back

/// A fenced reasons object loops back (no schema declared: AD-36 lists the
/// reasons object as a JSON-read output, read through the reader); with no
/// output schema the attempt's output is kept as written (AD-36), the
/// target's next attempt gets the reasons, and a fenced empty list moves on.
#[tokio::test]
async fn fenced_loop_back_reasons_loop_back() {
    let p = project();
    let draft = texts(&["version one", "version two"]);
    let check = texts(&[fenced_json(R1).as_str(), fenced_json(DONE).as_str()]);
    let steps = vec![
        step("draft", draft.clone()),
        looping("check", check.clone(), "draft", 2),
    ];

    let outcome = run(&p, steps).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let first = j.attempt("check", 1);
    assert_eq!(first.status, "looped_back", "{:?}", j.shape());
    assert_eq!(
        first.output.as_deref(),
        Some(fenced_json(R1).as_str()),
        "no output schema: stored as written"
    );
    let second = j.attempt("check", 2);
    assert_eq!(second.status, "succeeded");
    assert_eq!(
        second.output.as_deref(),
        Some(fenced_json(DONE).as_str()),
        "no output schema: stored as written"
    );
    assert_eq!(draft.calls(), 2);
    let reasons = trusted(&user_parts(&draft.requests()[1]), "loop-back:check@1")
        .text()
        .to_string();
    assert!(reasons.contains("r1 tighten the opening"), "{reasons}");
    assert!(!reasons.contains("```"), "{reasons}");
}

/// A fenced reasons object on a loop-back step that also declares a
/// schema: the schema passes on the reader's text and the loop-back reads
/// the same text.
#[tokio::test]
async fn a_fenced_reasons_object_with_a_schema_loops_back() {
    let reasons_schema = am_engine::schema::OutputSchema::new(
        "reasons",
        serde_json::json!({
            "type": "object",
            "required": ["reasons"],
            "properties": { "reasons": { "type": "array", "items": { "type": "string" } } }
        }),
        am_domain::Instruction::authored("Reply again with an object holding `reasons`."),
    );
    let p = project();
    let draft = texts(&["version one", "version two"]);
    let check = texts(&[fenced_json(R1).as_str(), fenced_json(DONE).as_str()]);
    let steps = vec![
        step("draft", draft.clone()),
        with_schema(looping("check", check.clone(), "draft", 2), reasons_schema),
    ];

    let outcome = run(&p, steps).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(check.calls(), 2, "no repair");
    let j = journal(&p.db);
    assert_eq!(j.attempt("check", 1).status, "looped_back");
    assert_eq!(j.attempt("check", 1).output.as_deref(), Some(R1));
}

/// A refused reasons reply on a loop-back step with no schema fails the
/// step in today's words ("…; its final message is not JSON"); nothing
/// loops back.
#[tokio::test]
async fn a_refused_loop_back_reply_fails_in_todays_words() {
    for (what, _) in refused_forms() {
        let p = project();
        let bad = refused_forms()
            .into_iter()
            .find(|(w, _)| *w == what)
            .unwrap()
            .1
            .replace(GOOD, R1);
        let draft = texts(&["version one", "version two"]);
        let check = texts(&[bad.as_str(), DONE]);
        let steps = vec![
            step("draft", draft.clone()),
            looping("check", check.clone(), "draft", 2),
        ];

        let outcome = run(&p, steps).await;

        assert_eq!(outcome.status, "failed", "{what}: {outcome:?}");
        let j = journal(&p.db);
        let words = format!(
            "{} {}",
            outcome.reason.clone().unwrap_or_default(),
            j.items
                .iter()
                .map(|i| format!("{} {}", i.title, i.body.words()))
                .collect::<Vec<_>>()
                .join(" ")
        );
        assert!(
            words.contains("its final message is not JSON"),
            "{what}: {words}"
        );
        assert_eq!(draft.calls(), 1, "{what}: no loop-back");
        assert_eq!(j.attempt("check", 1).status, "failed", "{what}");
    }
}

// ------------------------------------------------------------ refused + repair

/// Each refused form gets exactly one repair: refused twice, the step
/// fails after two calls with the schema's "not JSON" words and no output;
/// refused once then valid, the step succeeds on the repair's message.
#[tokio::test]
async fn each_refused_form_gets_one_repair_and_stays_refused() {
    for (what, bad) in refused_forms() {
        let p = project();
        let llm = texts(&[bad.as_str(), bad.as_str(), GOOD]);

        let outcome = run(
            &p,
            vec![with_schema(step("write", llm.clone()), line_schema())],
        )
        .await;

        assert_eq!(outcome.status, "failed", "{what}: {outcome:?}");
        assert_eq!(llm.calls(), 2, "{what}: one repair, then fail");
        let j = journal(&p.db);
        let row = j.attempt("write", 1);
        assert_eq!(row.output, None, "{what}: a refused message is no output");
        let words = format!(
            "{} {}",
            outcome.reason.clone().unwrap_or_default(),
            j.items
                .iter()
                .map(|i| format!("{} {}", i.title, i.body.words()))
                .collect::<Vec<_>>()
                .join(" ")
        );
        assert!(words.contains("not JSON"), "{what}: {words}");

        // Refused once, then a fenced valid repair: succeeded, stored bare.
        let p = project();
        let fixed = fenced_json(GOOD);
        let llm = texts(&[bad.as_str(), fixed.as_str()]);
        let outcome = run(
            &p,
            vec![with_schema(step("write", llm.clone()), line_schema())],
        )
        .await;
        assert_eq!(outcome.status, "succeeded", "{what}: {outcome:?}");
        assert_eq!(llm.calls(), 2, "{what}");
        assert_eq!(
            journal(&p.db).attempt("write", 1).output.as_deref(),
            Some(GOOD),
            "{what}"
        );
    }
}

// ------------------------------------------------------------ AI review

/// The ticket's verify: gemma's recorded reply as an AI review reply is a
/// clear return with the reply's note (at baseline `unclear`/`shape`). The
/// producer runs again with the note; the review step's output is the
/// JSON without the fence; no repair call is made for it.
#[tokio::test]
async fn gemmas_fenced_verdict_is_a_return_with_its_note() {
    let (inner, note) = gemma_inner();
    let p = project();
    let producer = drafts();
    let checker = says_in_turn(&[gemma(), approve()]);
    let plan = ai_flow(producer.clone(), checker.clone(), 2);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.len(), 2, "{v:#?}");
    assert_eq!(v[0].verdict, "return", "{v:#?}");
    assert_eq!(v[0].note.as_deref(), Some(note.as_str()));
    assert_eq!(v[1].verdict, "approve");
    assert_eq!(checker.calls(), 2, "no repair: one call per review");
    let j = journal(&p.db);
    let reviews = reviews_of(&j, PRODUCER);
    assert_eq!(reviews.len(), 2, "{:#?}", j.shape());
    assert_eq!(j.calls_of(&reviews[0].id).len(), 1, "no repair");
    assert_eq!(
        reviews[0].output.as_deref(),
        Some(inner.as_str()),
        "the review output is the reader's text"
    );
    let tries = j.attempts(PRODUCER);
    assert_eq!(tries.len(), 2);
    assert!(
        !carriers(&producer.requests()[1], &note).is_empty(),
        "the note reaches the producer"
    );
}

/// The untagged and CRLF forms of gemma's verdict read the same; a fenced
/// approve releases the hand-off.
#[tokio::test]
async fn an_untagged_or_crlf_fenced_verdict_reads_the_same() {
    let (inner, note) = gemma_inner();
    for reply in [
        gemma().replacen("```json\n", "```\n", 1),
        format!("```json\r\n{inner}\r\n```\r\n"),
    ] {
        let p = project();
        let checker = says_in_turn(&[reply.clone(), fenced_json(&approve())]);
        let plan = ai_flow(drafts(), checker.clone(), 2);

        let out = drive(&p.store, &plan).await;

        assert_eq!(out.status, "waiting_human", "{reply:?}: {out:?}");
        let v = verdicts(&p.db, &out.run_id);
        assert_eq!(
            v.iter().map(|v| v.verdict.as_str()).collect::<Vec<_>>(),
            ["return", "approve"],
            "{reply:?}"
        );
        assert_eq!(v[0].note.as_deref(), Some(note.as_str()));
        assert_eq!(checker.calls(), 2, "{reply:?}");
    }
}

/// A refused verdict form is repaired once; still refused after the
/// repair, it counts as a return (code `shape`, no note) against
/// `max_returns`, never an approve; the next review's approve releases.
#[tokio::test]
async fn a_refused_fenced_verdict_is_repaired_once_then_counts_as_a_return() {
    let approve_obj = approve();
    for bad in [
        format!("```JSON\n{approve_obj}\n```"),
        format!("```json\n{approve_obj}\n```\nApproved."),
        format!("Verdict:\n```json\n{approve_obj}\n```"),
        format!("```json\n{approve_obj}\n```\n```json\n{approve_obj}\n```"),
        format!("```json {approve_obj}```"),
    ] {
        let p = project();
        let producer = drafts();
        let checker = Arc::new(FakeLlm::new(vec![
            ScriptedTurn::text(bad.as_str()),
            ScriptedTurn::text(bad.as_str()),
            ScriptedTurn::text(approve()),
        ]));
        let plan = ai_flow(producer.clone(), checker.clone(), 1);

        let out = drive(&p.store, &plan).await;

        assert_eq!(out.status, "waiting_human", "{bad:?}: {out:?}");
        assert_eq!(
            checker.calls(),
            3,
            "{bad:?}: one repair, then the next review"
        );
        let j = journal(&p.db);
        let first = &reviews_of(&j, PRODUCER)[0];
        assert_eq!(j.calls_of(&first.id).len(), 2, "{bad:?}: one repair");
        let v = verdicts(&p.db, &out.run_id);
        assert_eq!(v.len(), 2, "{bad:?}: {v:#?}");
        assert_eq!(v[0].verdict, "unclear", "{bad:?}");
        assert_eq!(v[0].code.as_deref(), Some("shape"), "{bad:?}");
        assert_eq!(v[0].note, None, "{bad:?}");
        assert_eq!(v[1].verdict, "approve", "{bad:?}");
        assert_eq!(j.attempts(PRODUCER).len(), 2, "{bad:?}");
    }

    // Past `max_returns: 0`, the unclear verdict escalates to a person's
    // Review item (story 4.26; before it, it failed the gate); nothing is
    // approved.
    let p = project();
    let checker = texts(&[format!("```JSON\n{approve_obj}\n```").as_str()]);
    let plan = ai_flow(drafts(), checker.clone(), 0);
    let out = drive(&p.store, &plan).await;
    assert_eq!(out.status, "waiting_human", "{out:?}");
    assert!(out.item.is_some(), "the escalation's Review item: {out:?}");
    assert_eq!(checker.calls(), 2);
    assert!(
        verdicts(&p.db, &out.run_id)
            .iter()
            .all(|v| v.verdict != "approve")
    );
    assert!(never_started(&journal(&p.db), GATE));
}

/// A refused first reply whose repair is gemma's fenced return: the
/// repair reads clear (a return with its note), never an unclear.
#[tokio::test]
async fn a_fenced_repair_reply_reads_clear() {
    let (_, note) = gemma_inner();
    let p = project();
    let checker = says_in_turn(&["I would return this.".to_string(), gemma(), approve()]);
    let plan = ai_flow(drafts(), checker.clone(), 2);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v[0].verdict, "return", "{v:#?}");
    assert_eq!(v[0].note.as_deref(), Some(note.as_str()));
    assert_eq!(checker.calls(), 3, "turn, repair, then the next review");
}
