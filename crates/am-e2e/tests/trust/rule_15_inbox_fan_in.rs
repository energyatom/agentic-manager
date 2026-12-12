//! RULE-15 trust test for epic 3 story 14 (AD-14, AD-15, AD-24, AD-28,
//! AD-40; owner Q1: Retry through 3.4's Human-only path; D9, D14; matrix
//! rows 14 and 26; plan R1): a fan-in Question is answered over the API only
//! by a person with the full browser session, through the one resolve
//! route, with one of its three choices; once a stop closed it, it is
//! refused.
//!
//! - The CLI token alone (no Origin) is refused `ui-class-only` for each of
//!   the three choices; nothing changes.
//! - `GET` shows the three choice ids; a choice the item does not offer
//!   (`split_input`, an unknown word) is 422 `choice-not-offered`.
//! - A good answer is recorded with the choice and its resolver (the
//!   person); a second answer is 409 `item-resolved`.
//! - On a second run, the owner's direct stop (`StopRun` as the person)
//!   closes the open fan-in Question `run_cancelled`; every answer is then
//!   409 `run-cancelled` and writes nothing.
//!
//! The server rig is 3.2's and 3.4's (`support/server.rs`,
//! `support/inbox.rs`). No network beyond 127.0.0.1. Written before the run
//! graph exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/fanout.rs"]
mod fanout;

use std::path::PathBuf;
use std::time::Duration;

use am_api::InboxItemDetailDto;
use am_domain::{InboxKind, QuestionChoice};
use am_engine::run::{BranchFailure, JoinWait, RunOutcome};
use am_store::{StopBy, WriteCommand};
use fanout::*;
use inbox::{item_path, resolve, resolve_path, with_project_writer};
use server::{Rig, TOKEN_HEADER, envelope};
use support::{Journal, journal, owner};

const CHOICES: [&str; 3] = ["continue_with_finished", "retry_branches", "fail_run"];

fn db(rig: &Rig) -> PathBuf {
    rig.runtime.as_ref().unwrap().state_db()
}

/// A run on the server's project waiting at its fan-in Question: every
/// branch hangs past a short timeout (real time: the server's sockets)
/// under `ask`. `workflow` names the run's workflow: a second run while the
/// first still waits needs its own, or 3.8's one-active-run rule (AD-19)
/// queues it, which this test does not exercise.
async fn asked(rig: &Rig, workflow: &str) -> RunOutcome {
    let mut join = join_of(&SEATS, JoinWait::All, 3, BranchFailure::Ask);
    join.timeout = Duration::from_millis(300);
    let mut plan = three([hangs(), hangs(), hangs()], join, answers("never"));
    plan.workflow = workflow.into();
    let outcome = run_on(rig.store.as_ref().expect("a project"), &plan).await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    outcome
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

/// R1 (rows 14 and 26): only a person answers a fan-in Question over the
/// API, and once closed by a stop it is refused.
#[tokio::test]
async fn a_fan_in_question_is_answered_over_the_api_only_by_a_person_and_refused_once_closed() {
    let rig = with_project_writer().await;
    let run = asked(&rig, "asking").await;
    let item = run.item.clone().unwrap();
    let before = journal(&db(&rig));

    for choice in CHOICES {
        let r = rig
            .send(
                "POST",
                &resolve_path(&item),
                &[(TOKEN_HEADER, rig.token())],
                &format!(r#"{{"decision":"answer","choice":"{choice}"}}"#),
            )
            .await;
        envelope(&r, 403, "ui-class-only");
        unchanged(&before, &rig);
    }

    let s = rig.sign_in().await;
    let r = rig.get(&item_path(&item), &s.auth()).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let open: InboxItemDetailDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(
        open.item.choices,
        CHOICES.iter().map(|c| c.to_string()).collect::<Vec<_>>()
    );
    for bad in ["split_input", "use_fallback", "retry_everything"] {
        envelope(
            &resolve(
                &rig,
                &s,
                &item,
                &format!(r#"{{"decision":"answer","choice":"{bad}"}}"#),
            )
            .await,
            422,
            "choice-not-offered",
        );
        unchanged(&before, &rig);
    }

    let r = resolve(
        &rig,
        &s,
        &item,
        r#"{"decision":"answer","choice":"retry_branches"}"#,
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = journal(&db(&rig));
    let q = j.items.iter().find(|i| i.id == item).unwrap();
    assert_eq!(q.kind, InboxKind::Question);
    assert_eq!(q.choice, Some(QuestionChoice::RetryBranches));
    assert!(
        q.resolved_by
            .as_deref()
            .is_some_and(|b| b.contains("\"kind\":\"human\"") || b.contains("owner")),
        "{q:#?}"
    );
    envelope(
        &resolve(
            &rig,
            &s,
            &item,
            r#"{"decision":"answer","choice":"fail_run"}"#,
        )
        .await,
        409,
        "item-resolved",
    );

    // A second run: its open fan-in Question is closed by the owner's stop.
    let second = asked(&rig, "asking-again").await;
    let closed = second.item.clone().unwrap();
    rig.store
        .as_ref()
        .unwrap()
        .writer()
        .exec(
            owner(),
            WriteCommand::StopRun {
                run_id: second.run_id.clone(),
                calls: vec![],
                by: StopBy::Direct,
                nonce: None,
            },
        )
        .unwrap();
    let before = journal(&db(&rig));
    for choice in CHOICES {
        let r = resolve(
            &rig,
            &s,
            &closed,
            &format!(r#"{{"decision":"answer","choice":"{choice}"}}"#),
        )
        .await;
        let e = envelope(&r, 409, "run-cancelled");
        assert!(!e.message.is_empty(), "refused in words");
        unchanged(&before, &rig);
    }
}
