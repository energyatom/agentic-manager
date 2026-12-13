//! Trust test, epic 4 story 3 (AD-8, AD-14, AD-15, AD-18; plan matrix row
//! "Schedules API"): `POST /api/v1/schedules/{id}/pause` and `/resume`
//! (CLI class: the CLI token with no Origin, or a session; owner decision
//! Q5, 2026-12-12: the CLI token never resumes, until story 9.6) change one
//! schedule as the person (`HumanActor::new("owner", ..)`), audited as a
//! person: resume takes `paused:owner` or `paused:budget` to `active` with
//! its next fire computed from the server's clock (no catch-up); pause
//! takes `active` to `paused:owner` (reason owner). Refusals are AD-14's
//! envelope in words and write nothing: an unknown id (404), a resume of an
//! `active` schedule, a pause of one already paused, GET on either route
//! (a `paused:invalid-config` resume is allowed, story 4.1's rule).
//!
//! On 3.2's server rig with the project's writer. No network beyond
//! 127.0.0.1. Written before the routes exist (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

use am_domain::Actor;
use am_store::{Reader, WriteCommand};
use inbox::with_project_writer;
use server::{Resp, Rig, T0, TOKEN_HEADER, any_envelope};

fn scheduler() -> Actor {
    Actor::System {
        component: "scheduler".into(),
    }
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// A synced schedule of `workflow` (`paused:owner`), resumed when `active`.
fn schedule(rig: &Rig, workflow: &str, active: bool) -> String {
    let id = am_store::new_id();
    let w = rig.store.as_ref().unwrap().writer();
    w.exec(
        scheduler(),
        WriteCommand::SyncTrigger {
            trigger_id: id.clone(),
            workflow: workflow.into(),
            index: 0,
            cron: "0 8 * * 2".into(),
            tz: "UTC".into(),
            catch_up: "once".into(),
            next_fire: Some("2026-11-24T08:00:00Z".into()),
        },
    )
    .unwrap();
    if active {
        w.exec(
            owner(),
            WriteCommand::ResumeTrigger {
                trigger_id: id.clone(),
                next_fire: "2026-11-24T08:00:00Z".into(),
            },
        )
        .unwrap();
    }
    id
}

fn row(rig: &Rig, id: &str) -> am_store::TriggerRow {
    reader(rig).trigger(id).unwrap().unwrap()
}

fn reader(rig: &Rig) -> Reader {
    rig.store.as_ref().unwrap().reader().unwrap()
}

fn audit(rig: &Rig) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    reader(rig).export_audit_jsonl(&mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter(|e| e["action"] != "store.migrated" && e["action"] != "api.refused")
        .collect()
}

async fn post(rig: &Rig, id: &str, verb: &str) -> Resp {
    rig.send(
        "POST",
        &format!("/api/v1/schedules/{id}/{verb}"),
        &[(TOKEN_HEADER, rig.token())],
        "{}",
    )
    .await
}

/// A refusal in words that wrote nothing.
fn refused(r: &Resp, rig: &Rig, id: &str, before: &(am_store::TriggerRow, Vec<serde_json::Value>)) {
    assert!((400..500).contains(&r.status), "{}", r.text());
    any_envelope(r, r.status);
    assert_eq!(row(rig, id), before.0, "the schedule unchanged");
    assert_eq!(audit(rig), before.1, "nothing written");
}

/// A session's resume: `paused:owner` to `active`, its next fire after the
/// server's now, audited `trigger.resumed` as a person; the CLI token's
/// pause: back to `paused:owner`, audited `trigger.paused` with reason
/// owner.
///
/// Owner decision on PR 145 (Q5, 2026-12-12): no CLI-token resume over the
/// API until story 9.6, not even of a `paused:owner` schedule. This test
/// used to resume with the CLI token; it now expects that refusal (in
/// words, nothing written) and resumes with a session.
#[tokio::test]
async fn a_session_resumes_and_the_cli_token_pauses_one_schedule_as_the_person() {
    let rig = with_project_writer().await;
    let id = schedule(&rig, "wf", false);
    let other = schedule(&rig, "wf-other", false);

    let before = (row(&rig, &id), audit(&rig));
    let r = post(&rig, &id, "resume").await;
    refused(&r, &rig, &id, &before);
    assert!(r.body.contains("9.6"), "says when: {}", r.body);
    assert!(
        r.body.contains("agentic schedules resume"),
        "says where to resume it: {}",
        r.body
    );

    let s = rig.sign_in().await;
    let r = rig
        .send(
            "POST",
            &format!("/api/v1/schedules/{id}/resume"),
            &{
                let mut h = s.auth();
                h.push(("Origin", rig.origin()));
                h
            },
            "{}",
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.body.contains(&id), "{}", r.body);
    let t = row(&rig, &id);
    assert_eq!(t.state, "active");
    let next: jiff::Timestamp = t.next_fire.clone().unwrap().parse().unwrap();
    let now: jiff::Timestamp = T0.parse().unwrap();
    assert!(next > now, "next fire from now, no catch-up: {next}");
    assert_eq!(row(&rig, &other).state, "paused:owner", "one per call");
    let last = audit(&rig).last().cloned().unwrap();
    assert_eq!(last["action"], "trigger.resumed", "{last}");
    assert_eq!(last["actor"]["kind"], "human", "{last}");
    assert_eq!(last["target"], id.as_str());

    let r = post(&rig, &id, "pause").await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(row(&rig, &id).state, "paused:owner");
    let last = audit(&rig).last().cloned().unwrap();
    assert_eq!(last["action"], "trigger.paused", "{last}");
    assert_eq!(last["actor"]["kind"], "human", "{last}");
    assert_eq!(last["args"]["reason"], "owner", "{last}");
}

/// A session may resume too (CLI class); a schedule paused at its budget
/// is resumed the same way.
#[tokio::test]
async fn a_session_resumes_a_schedule_paused_at_its_budget() {
    let rig = with_project_writer().await;
    let id = schedule(&rig, "wf", true);
    // Pause it at its budget as the engine does: a run of `wf` breaches
    // its run cap and the store pauses the workflow's active schedules.
    pause_at_budget(&rig, "wf");
    assert_eq!(row(&rig, &id).state, "paused:budget");
    let s = rig.sign_in().await;
    let r = rig
        .send(
            "POST",
            &format!("/api/v1/schedules/{id}/resume"),
            &{
                let mut h = s.auth();
                h.push(("Origin", rig.origin()));
                h
            },
            "{}",
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(row(&rig, &id).state, "active");
}

/// A run of `workflow` whose one call breaches a run cap of 1 micro-unit,
/// paused with a Budget ask by the engine's commands.
fn pause_at_budget(rig: &Rig, workflow: &str) {
    let w = rig.store.as_ref().unwrap().writer();
    let engine = Actor::System {
        component: "engine".into(),
    };
    let run = am_store::new_id();
    w.exec(
        engine.clone(),
        WriteCommand::CreateRun {
            run_id: run.clone(),
            workflow: workflow.into(),
            origin: "manual".into(),
            steps: vec!["work".into()],
            config_hash: None,
            accounts_sha256: None,
            destinations: vec![],
            branches: vec![],
            hand_offs: vec![],
        },
    )
    .unwrap();
    let step = reader(rig).steps(&run).unwrap()[0].id.clone();
    w.exec(
        engine.clone(),
        WriteCommand::StartAttempt {
            step_run_id: step.clone(),
            inputs: vec![],
            taint: am_domain::Taint::Clean,
            prompt: vec![],
            writes: am_store::AttemptWrites {
                seat: "seat-a".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        },
    )
    .unwrap();
    let caps = am_store::CallCaps {
        run: Some(1),
        ..am_store::CallCaps::none("2026-11".to_string())
    };
    let refused = w.exec(
        engine.clone(),
        WriteCommand::ReserveCall {
            step_run_id: step.clone(),
            call_id: am_store::new_id(),
            call_seq: 1,
            price: am_domain::money::CallPrice {
                input_micro_usd_per_mtok: 0,
                output_micro_usd_per_mtok: 1_000_000,
                local: false,
            },
            rate: am_domain::money::Rate {
                currency: "EUR".into(),
                company_micro_per_usd: Some(1_000_000),
                snapshot: "b".repeat(64),
                prices_updated: None,
            },
            counted_input_tokens: 0,
            max_output_tokens: 1000,
            week: "2026-11-23".into(),
            team: "core".into(),
            taint: am_domain::Taint::Clean,
            purpose: am_store::CallPurpose::Turn,
            prompt: vec![],
            account: "test-account".into(),
            model: "test-model".into(),
            turn: 1,
            try_kind: am_store::TryKind::First,
            window: None,
            caps,
        },
    );
    let Err(am_store::StoreError::OverCap(breach)) = refused else {
        panic!("the call breaches the run cap: {refused:?}");
    };
    w.exec(
        engine,
        WriteCommand::PauseForBudget {
            step_run_id: step,
            breach: *breach,
            item: am_store::NewInboxItem {
                id: am_store::new_id(),
                kind: am_domain::InboxKind::BudgetAsk,
                payload: None,
                taint: am_domain::Taint::Clean,
                title: "Step work stopped at its budget".into(),
                body: "Nothing was called.".into(),
                max_returns: None,
            },
            start: None,
        },
    )
    .unwrap();
}

/// Refusals in words, nothing written: unknown id (404), resume of an
/// active schedule, pause of a paused one (a `paused:invalid-config`
/// resume is allowed, story 4.1's rule; manager fix); GET is not a state change.
#[tokio::test]
async fn the_schedule_routes_refuse_in_words_and_write_nothing() {
    let rig = with_project_writer().await;

    let r = post(&rig, &am_store::new_id(), "resume").await;
    assert_eq!(r.status, 404, "{}", r.text());
    any_envelope(&r, 404);
    let r = post(&rig, &am_store::new_id(), "pause").await;
    assert_eq!(r.status, 404, "{}", r.text());

    let active = schedule(&rig, "wf", true);
    let before = (row(&rig, &active), audit(&rig));
    let r = post(&rig, &active, "resume").await;
    refused(&r, &rig, &active, &before);

    let paused = schedule(&rig, "wf-paused", false);
    let before = (row(&rig, &paused), audit(&rig));
    let r = post(&rig, &paused, "pause").await;
    refused(&r, &rig, &paused, &before);

    for verb in ["pause", "resume"] {
        let r = rig
            .get(
                &format!("/api/v1/schedules/{paused}/{verb}"),
                &[(TOKEN_HEADER, rig.token())],
            )
            .await;
        assert_eq!(r.status, 405, "{}", r.text());
    }
    assert_eq!(row(&rig, &paused).state, "paused:owner");
}

/// Review (2026-12-12): a schedule paused at its budget is not resumed with
/// the CLI token (any program running as the owner can read it): refused
/// in words, nothing written; a session still resumes it.
#[tokio::test]
async fn the_cli_token_does_not_resume_a_schedule_paused_at_its_budget() {
    let rig = with_project_writer().await;
    let id = schedule(&rig, "wf", true);
    pause_at_budget(&rig, "wf");
    assert_eq!(row(&rig, &id).state, "paused:budget");
    let before = (row(&rig, &id), audit(&rig));

    let r = post(&rig, &id, "resume").await;

    assert!((400..500).contains(&r.status), "{}", r.text());
    any_envelope(&r, r.status);
    assert!(
        r.body.contains("agentic schedules resume"),
        "says where to resume it: {}",
        r.body
    );
    assert_eq!(row(&rig, &id), before.0, "the schedule unchanged");
    let kept: Vec<_> = audit(&rig)
        .into_iter()
        .filter(|e| e["action"] != "api.refused")
        .collect();
    assert_eq!(kept, before.1, "nothing written");

    let s = rig.sign_in().await;
    let r = rig
        .send(
            "POST",
            &format!("/api/v1/schedules/{id}/resume"),
            &{
                let mut h = s.auth();
                h.push(("Origin", rig.origin()));
                h
            },
            "{}",
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(row(&rig, &id).state, "active");
}
