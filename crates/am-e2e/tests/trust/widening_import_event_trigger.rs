//! Trust test, story 4.11b round 1 (M1; AD-15, AD-16, AD-20, AD-44): an
//! active event trigger of a workflow an import replaces is paused by the
//! apply, as the person (`paused:owner`), so the replaced workflow never
//! starts on the next matching event before a person resumes it. A
//! matching event after the apply is dropped and starts no run.
//!
//! The department is the sample's first team, exported from a copy of the
//! sample, its workflow's and one seat's descriptions edited, imported
//! back into a copy of the sample. The event trigger's source is a generic
//! workflow id. No model call (the source run's model is scripted), no
//! network.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/import.rs"]
mod import;

use am_domain::Actor;
use am_store::WriteCommand;
use import::*;

const SOURCE: &str = "wf-source";

#[tokio::test]
async fn an_active_event_trigger_of_a_replaced_workflow_is_paused_and_a_matching_event_starts_no_run()
 {
    let cli = support::cli();
    let (template, fixture) = sample();
    let team = fixture["teams"][0]["id"].as_str().unwrap().to_string();
    let (out, _seat, workflow) = edited_department(&cli, &template, &team);
    let (root, id) = opened_with(&cli, &template, &out).await;
    let p = served(&cli, &root).await;

    // An event trigger of the imported workflow, made active by a person.
    let trigger = am_store::new_id();
    let w = p.store.writer();
    w.exec(
        Actor::System {
            component: "scheduler".into(),
        },
        WriteCommand::SyncEventTrigger {
            trigger_id: trigger.clone(),
            workflow: workflow.clone(),
            index: 0,
            on: format!("workflow_completed:{SOURCE}"),
            only_if: "succeeded".into(),
            cross_team: false,
            max_chain_depth: 3,
        },
    )
    .unwrap();
    w.exec(
        support::owner(),
        WriteCommand::ResumeEventTrigger {
            trigger_id: trigger.clone(),
            confirmed: false,
        },
    )
    .unwrap();
    assert_eq!(trigger_state(&p.store, &trigger), "active");

    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let (_, token) = p.call_one(&s, &mut ws, &id).await;
    assert_eq!(
        trigger_state(&p.store, &trigger),
        "active",
        "call 1 pauses nothing"
    );
    let r = p.apply(&s, &id, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let applied: am_api::ImportAppliedDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(
        trigger_state(&p.store, &trigger),
        "paused:owner",
        "{workflow}'s event trigger"
    );
    assert!(
        applied.paused_schedules.contains(&trigger),
        "{:?}",
        applied.paused_schedules
    );
    assert_eq!(
        std::fs::read(root.join(format!("workflows/{workflow}.yaml"))).unwrap(),
        std::fs::read(out.join(format!("workflows/{workflow}.yaml"))).unwrap(),
        "the workflow was replaced"
    );

    // A matching event: the source workflow completes.
    let plan = am_engine::run::RunPlan {
        workflow: SOURCE.into(),
        ..support::plan(vec![support::step("work", support::texts(&["Done."]))])
    };
    am_engine::run::run_plan(
        &p.store,
        support::owner(),
        "manual",
        &plan,
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .expect("the source run is journaled");

    let c = rusqlite::Connection::open(&p.db).unwrap();
    let runs: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM runs WHERE workflow = ?1",
            rusqlite::params![workflow],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(runs, 0, "the replaced workflow starts no run");
    let dropped: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM audit_log WHERE action = 'trigger.event_dropped' AND target = ?1",
            rusqlite::params![trigger],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(dropped, 1, "the event is dropped, not queued");
    assert_eq!(trigger_state(&p.store, &trigger), "paused:owner");
}
