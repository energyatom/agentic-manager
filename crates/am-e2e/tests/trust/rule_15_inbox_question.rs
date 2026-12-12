//! RULE-15 trust test for epic 3 story 10 (AD-14, AD-15, AD-24, AD-28;
//! ticket 4's Question 4; plan D11): a context-overflow Question is
//! answered over the API only by a person with the full browser session,
//! through the one resolve route, with a typed `choice`.
//!
//! - The CLI token alone (no Origin) is refused `ui-class-only` for an
//!   answer with any choice; nothing changes.
//! - A choice Question needs `choice` (422 `choice-required`), one it
//!   offers (422 `choice-not-offered`); a bad note is refused (422);
//!   nothing changes on any refusal.
//! - A good answer records the choice (and the note), is applied by the
//!   server as `System(engine)` (Split input finishes the run `failed`), and
//!   `GET` shows `choices` and `choice`; a second answer is 409
//!   `item-resolved`.
//!
//! The server rig is 3.2's and 3.4's (`support/server.rs`,
//! `support/inbox.rs`). No network beyond 127.0.0.1. Written before the
//! `choice` field exists (tester, 2026-12-01).
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "../engine/support/mod.rs"]
mod support;

use std::path::PathBuf;
use std::sync::Arc;

use am_api::InboxItemDetailDto;
use am_domain::local::{ContextWindows, KnownWindow, WindowRead, WindowSource};
use am_domain::{BoxFuture, InboxKind, QuestionChoice, UntrustedData};
use am_engine::run::{RunOutcome, RunPlan, run_plan};
use inbox::{item_path, resolve, resolve_path, with_project_writer};
use server::{Rig, TOKEN_HEADER, envelope};
use support::{Journal, journal, owner, plan, step, texts};
use tokio_util::sync::CancellationToken;

/// Every model is loaded at 4,096.
struct Small;

impl ContextWindows for Small {
    fn window(&self, _account: String, _model: String) -> BoxFuture<WindowRead> {
        Box::pin(async {
            WindowRead::Known(KnownWindow {
                tokens: 4096,
                source: WindowSource::Loaded,
                warning: None,
                thinks: false,
            })
        })
    }
}

/// One step with a big input and no fallback: its Question offers only
/// Split input.
fn overflowing() -> RunPlan {
    let mut text = String::from("a page");
    while text.len() < 30_000 {
        text.push_str(" lorem ipsum");
    }
    let mut work = step("work", texts(&["never"]));
    work.inputs = vec![UntrustedData::text("test:big-page", text)];
    RunPlan {
        windows: Some(Arc::new(Small) as Arc<dyn ContextWindows>),
        ..plan(vec![work])
    }
}

async fn waiting(rig: &Rig) -> RunOutcome {
    let outcome = run_plan(
        rig.store.as_ref().expect("a project"),
        owner(),
        "manual",
        &overflowing(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    outcome
}

fn db(rig: &Rig) -> PathBuf {
    rig.runtime.as_ref().unwrap().state_db()
}

fn unchanged(before: &Journal, rig: &Rig) {
    let now = journal(&db(rig));
    assert_eq!(now.steps, before.steps);
    assert_eq!(now.items, before.items);
    assert_eq!(now.inputs, before.inputs);
    // Story 4.3: a refusal by the guard is audited `api.refused` (route,
    // method, code); nothing else is written.
    let kept = |a: &[serde_json::Value]| {
        a.iter()
            .filter(|e| e["action"] != "api.refused")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(kept(&now.audit), kept(&before.audit));
}

/// Row 14: the CLI token alone answers nothing, whatever the choice.
#[tokio::test]
async fn the_cli_token_alone_answers_nothing() {
    let rig = with_project_writer().await;
    let run = waiting(&rig).await;
    let item = run.item.clone().unwrap();
    let before = journal(&db(&rig));
    for body in [
        r#"{"decision":"answer","choice":"split_input"}"#,
        r#"{"decision":"answer","choice":"use_fallback","note":"go"}"#,
        r#"{"decision":"answer"}"#,
    ] {
        let r = rig
            .send(
                "POST",
                &resolve_path(&item),
                &[(TOKEN_HEADER, rig.token())],
                body,
            )
            .await;
        envelope(&r, 403, "ui-class-only");
        unchanged(&before, &rig);
    }
}

/// D11: the choice is required and must be offered; a bad note is refused;
/// nothing changes on any of them.
#[tokio::test]
async fn a_choice_question_needs_an_offered_choice() {
    let rig = with_project_writer().await;
    let run = waiting(&rig).await;
    let item = run.item.clone().unwrap();
    let s = rig.sign_in().await;
    let before = journal(&db(&rig));

    envelope(
        &resolve(&rig, &s, &item, r#"{"decision":"answer"}"#).await,
        422,
        "choice-required",
    );
    unchanged(&before, &rig);
    envelope(
        &resolve(
            &rig,
            &s,
            &item,
            r#"{"decision":"answer","choice":"use_fallback"}"#,
        )
        .await,
        422,
        "choice-not-offered",
    );
    unchanged(&before, &rig);
    envelope(
        &resolve(
            &rig,
            &s,
            &item,
            r#"{"decision":"answer","choice":"something_else"}"#,
        )
        .await,
        422,
        "choice-not-offered",
    );
    unchanged(&before, &rig);
    let r = resolve(
        &rig,
        &s,
        &item,
        r#"{"decision":"answer","choice":"split_input","note":"one\ntwo"}"#,
    )
    .await;
    assert_eq!(r.status, 422, "{}", r.text());
    unchanged(&before, &rig);
}

/// D11 and row 12 over the API: a good answer is recorded and applied
/// (Split input fails the run), `GET` shows the choices and the choice, and
/// a second answer is 409 `item-resolved`.
#[tokio::test]
async fn an_answer_with_the_session_is_recorded_and_applied() {
    let rig = with_project_writer().await;
    let run = waiting(&rig).await;
    let item = run.item.clone().unwrap();
    let s = rig.sign_in().await;

    let r = rig.get(&item_path(&item), &s.auth()).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let open: InboxItemDetailDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(open.item.choices, vec!["split_input".to_string()]);
    assert_eq!(open.item.choice, None);

    let r = resolve(
        &rig,
        &s,
        &item,
        r#"{"decision":"answer","choice":"split_input","note":"I will split it."}"#,
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());

    let j = journal(&db(&rig));
    let q = j.items.iter().find(|i| i.id == item).unwrap();
    assert_eq!(q.kind, InboxKind::Question);
    assert_eq!(q.choice, Some(QuestionChoice::SplitInput));
    assert_eq!(j.runs[0].status, "failed");
    assert_eq!(j.entries("question.applied").len(), 1);

    let r = rig.get(&item_path(&item), &s.auth()).await;
    let done: InboxItemDetailDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(done.item.choice.as_deref(), Some("split_input"));
    assert_eq!(done.item.decision.as_deref(), Some("answer"));
    assert_eq!(done.item.resolved_by.as_deref(), Some("You (Reviewer)"));

    envelope(
        &resolve(
            &rig,
            &s,
            &item,
            r#"{"decision":"answer","choice":"split_input"}"#,
        )
        .await,
        409,
        "item-resolved",
    );
}
