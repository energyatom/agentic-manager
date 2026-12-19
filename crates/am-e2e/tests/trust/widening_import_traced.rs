//! Trust test, story 4.40 (owner, PR 220 Q4, 2026-12-18; AD-15, AD-16,
//! AD-21, AD-34, AD-39): an import that replaces a table, a schema and a
//! Source also pauses, as the person (`paused:owner`), every active
//! schedule and event trigger of each outside workflow that reads them: the
//! one whose step writes the table, the one whose seat's team is granted
//! it, the one whose step validates against the schema and the one whose
//! step reads the Source. The person reads them in the words and the diff
//! of call 1, with the dashboard that shows the table (a dashboard pauses
//! nothing). Workflows that touch none of it stay active.
//!
//! The project is `fixtures/projects/import-outside`. No model, no network.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/import.rs"]
mod import;

use std::collections::BTreeMap;
use std::path::Path;

use am_domain::Actor;
use am_store::{Store, WriteCommand};
use import::*;

/// Paused by the apply: the four outside workflows that read the import.
const OUTSIDE: &[&str] = &["fed", "kept", "shaped", "sided"];
/// Left active.
const ACTIVE: &[&str] = &["landing", "loner", "soloist"];

fn system() -> Actor {
    Actor::System {
        component: "scheduler".into(),
    }
}

/// One active schedule and one active event trigger of `workflow`, made
/// active by a person: (schedule id, event trigger id).
fn active_triggers(store: &Store, workflow: &str) -> (String, String) {
    let w = store.writer();
    let schedule = am_store::new_id();
    w.exec(
        system(),
        WriteCommand::SyncTrigger {
            trigger_id: schedule.clone(),
            workflow: workflow.into(),
            index: 0,
            cron: "0 9 * * 1".into(),
            tz: "UTC".into(),
            catch_up: "once".into(),
            next_fire: Some("2030-01-07T09:00:00.000Z".into()),
        },
    )
    .unwrap();
    w.exec(
        support::owner(),
        WriteCommand::ResumeTrigger {
            trigger_id: schedule.clone(),
            next_fire: "2030-01-07T09:00:00.000Z".into(),
        },
    )
    .unwrap();
    let event = am_store::new_id();
    w.exec(
        system(),
        WriteCommand::SyncEventTrigger {
            trigger_id: event.clone(),
            workflow: workflow.into(),
            index: 1,
            on: "workflow_completed:wf-source".into(),
            only_if: "succeeded".into(),
            cross_team: false,
            max_chain_depth: 3,
        },
    )
    .unwrap();
    w.exec(
        support::owner(),
        WriteCommand::ResumeEventTrigger {
            trigger_id: event.clone(),
            confirmed: false,
        },
    )
    .unwrap();
    assert_eq!(trigger_state(store, &schedule), "active");
    assert_eq!(trigger_state(store, &event), "active");
    (schedule, event)
}

/// The import: the project's tally table, shape schema and inbox Source,
/// each edited.
fn import_folder(project: &Path, out: &Path) {
    for path in [
        "tables/tally.yaml",
        "schemas/shape.json",
        "sources/inbox.yaml",
    ] {
        let text = std::fs::read_to_string(project.join(path)).unwrap();
        let edited = if path.ends_with(".json") {
            text.replacen(
                "\"type\": \"string\"",
                "\"type\": \"string\", \"minLength\": 1",
                1,
            )
        } else {
            text.replacen("description: ", "description: Imported. ", 1)
        };
        assert_ne!(edited, text, "{path} was edited");
        let at = out.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, edited).unwrap();
    }
}

#[tokio::test]
async fn the_apply_pauses_the_outside_workflows_that_read_the_replaced_table_schema_and_source() {
    let cli = support::cli();
    let project = repo("fixtures/projects/import-outside");
    let source = cli.dir.path().join("import");
    import_folder(&project, &source);
    let (root, id) = opened_with(&cli, &project, &source).await;
    let p = served(&cli, &root).await;

    let mut rows: BTreeMap<&str, (String, String)> = BTreeMap::new();
    for wf in OUTSIDE.iter().chain(ACTIVE) {
        rows.insert(wf, active_triggers(&p.store, wf));
    }

    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let (issued, token) = p.call_one(&s, &mut ws, &id).await;
    let preview = issued.preview.expect("the import's preview");
    for wf in OUTSIDE {
        assert!(
            preview.words.contains(wf),
            "the words name {wf}: {}",
            preview.words
        );
        assert!(
            preview.diff.text.contains(wf),
            "the diff names {wf}: {}",
            preview.diff.text
        );
    }
    for wf in ACTIVE {
        assert!(!preview.words.contains(wf), "{}", preview.words);
    }
    assert!(
        preview.words.contains("show a table it brings: board;"),
        "the words name the dashboard that shows the table: {}",
        preview.words
    );
    assert!(
        preview
            .diff
            .text
            .contains("board: its card count shows the imported table tally"),
        "{}",
        preview.diff.text
    );
    for (wf, (a, b)) in &rows {
        assert_eq!(trigger_state(&p.store, a), "active", "call 1: {wf}");
        assert_eq!(trigger_state(&p.store, b), "active", "call 1: {wf}");
    }

    let r = p.apply(&s, &id, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let applied: am_api::ImportAppliedDto = serde_json::from_str(&r.body).unwrap();
    for wf in OUTSIDE {
        let (schedule, event) = &rows[wf];
        for t in [schedule, event] {
            assert_eq!(
                trigger_state(&p.store, t),
                "paused:owner",
                "{wf}'s trigger {t}"
            );
            assert!(
                applied.paused_schedules.contains(t),
                "{wf}: {:?}",
                applied.paused_schedules
            );
        }
    }
    for wf in ACTIVE {
        let (schedule, event) = &rows[wf];
        for t in [schedule, event] {
            assert_eq!(trigger_state(&p.store, t), "active", "{wf} is not paused");
        }
    }
    assert_eq!(applied.paused_schedules.len(), OUTSIDE.len() * 2);
}
