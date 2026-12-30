//! Story 12.26 trust test (AD-15, AD-16, AD-18): an import that brings a
//! Source pauses that Source's active schedule, as the person, before it
//! writes anything, so a replaced Source file loads nothing until a person
//! resumes it. No model, no network. Written before the import paused a
//! Source's schedule.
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

#[tokio::test]
async fn an_active_schedule_of_a_replaced_source_is_paused() {
    let cli = support::cli();
    let (template, fixture) = sample();
    let team = fixture["teams"][0]["id"].as_str().unwrap().to_string();
    let (out, _seat, _workflow) = edited_department(&cli, &template, &team);
    let brought = std::fs::read_dir(out.join("sources"))
        .expect("the department brings a Source")
        .map(|e| e.unwrap().path())
        .next()
        .unwrap();
    let text = std::fs::read_to_string(&brought).unwrap();
    let edited = text.replacen("description: ", "description: Imported. ", 1);
    assert_ne!(edited, text);
    std::fs::write(&brought, &edited).unwrap();
    let source = brought.file_stem().unwrap().to_str().unwrap().to_string();
    let (root, id) = opened_with(&cli, &template, &out).await;
    let p = served(&cli, &root).await;

    let schedule = |workflow: String| {
        let trigger = am_store::new_id();
        let w = p.store.writer();
        let next = "2030-01-07T09:00:00.000Z".to_string();
        w.exec(
            Actor::System {
                component: "scheduler".into(),
            },
            WriteCommand::SyncTrigger {
                trigger_id: trigger.clone(),
                workflow,
                index: 0,
                cron: "0 9 * * 1".into(),
                tz: "UTC".into(),
                catch_up: "once".into(),
                next_fire: Some(next.clone()),
            },
        )
        .unwrap();
        w.exec(
            support::owner(),
            WriteCommand::ResumeTrigger {
                trigger_id: trigger.clone(),
                next_fire: next,
            },
        )
        .unwrap();
        trigger
    };
    let brought_one = schedule(format!("source:{source}"));
    let other = schedule("source:not-in-the-import".into());

    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let (issued, token) = p.call_one(&s, &mut ws, &id).await;
    let words = format!("{issued:?}");
    assert!(words.contains("workflow or Source it brings"), "{words}");
    assert_eq!(trigger_state(&p.store, &brought_one), "active");
    let r = p.apply(&s, &id, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let applied: am_api::ImportAppliedDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join(format!("sources/{source}.yaml"))).unwrap(),
        edited,
        "the Source was replaced"
    );
    assert_eq!(trigger_state(&p.store, &brought_one), "paused:owner");
    assert!(applied.paused_schedules.contains(&brought_one));
    assert_eq!(trigger_state(&p.store, &other), "active");
}
