//! Trust test, story 4.38 (owner, PR 218 Q11; AD-15, AD-16, AD-41, AD-44):
//! an import apply also pauses, as the person (`paused:owner`), every
//! active schedule and event trigger of each workflow outside the import
//! that runs what it brings: one that hands off to the imported workflow,
//! one that hands off to that one (a chain), one that fans out over the
//! imported seat, one that runs it in a step and one whose hand-off it
//! reviews. The person reads them in the words and the diff of call 1,
//! before confirming. A workflow that only starts when the imported one
//! completes, and one that touches nothing imported, stay active.
//!
//! The project is `fixtures/projects/import-outside`; the import is its
//! landing workflow and brought seat, each description edited. No model, no
//! network.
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

const IMPORTED_WORKFLOW: &str = "landing";
const IMPORTED_SEAT: &str = "brought";
/// Paused by the apply: the imported workflow (story 4.11b) and the five
/// outside workflows that reach it.
const PAUSED: &[&str] = &[
    "fanned", "landing", "passer", "reviewed", "soloist", "starter",
];
const OUTSIDE: &[&str] = &["fanned", "passer", "reviewed", "soloist", "starter"];
/// Left active.
const ACTIVE: &[&str] = &["loner", "plugged", "practiced", "trailer"];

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

/// The import: the project's landing workflow and brought seat,
/// descriptions edited.
fn import_folder(project: &Path, out: &Path) {
    for path in [
        format!("workflows/{IMPORTED_WORKFLOW}.yaml"),
        format!("seats/{IMPORTED_SEAT}.md"),
    ] {
        let text = std::fs::read_to_string(project.join(&path)).unwrap();
        let edited = text.replacen("description: ", "description: Imported. ", 1);
        assert_ne!(edited, text, "{path} has a description");
        let at = out.join(&path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, edited).unwrap();
    }
}

#[tokio::test]
async fn the_apply_pauses_the_outside_workflows_that_reach_the_import_and_names_them_first() {
    let cli = support::cli();
    let project = repo("fixtures/projects/import-outside");
    let source = cli.dir.path().join("import");
    import_folder(&project, &source);
    let (root, id) = opened_with(&cli, &project, &source).await;
    let p = served(&cli, &root).await;

    let mut rows: BTreeMap<&str, (String, String)> = BTreeMap::new();
    for wf in PAUSED.iter().chain(ACTIVE) {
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
    // Verify-only check of PR 220 (2): the answer's list holds every
    // paused trigger of these workflows, and the words say some may have
    // been paused before.
    assert!(
        preview.words.contains("including any paused before"),
        "{}",
        preview.words
    );
    for (wf, (a, b)) in &rows {
        assert_eq!(
            trigger_state(&p.store, a),
            "active",
            "call 1 pauses nothing: {wf}"
        );
        assert_eq!(
            trigger_state(&p.store, b),
            "active",
            "call 1 pauses nothing: {wf}"
        );
    }

    let r = p.apply(&s, &id, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let applied: am_api::ImportAppliedDto = serde_json::from_str(&r.body).unwrap();

    for wf in PAUSED {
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
            assert!(!applied.paused_schedules.contains(t));
        }
    }
    assert_eq!(applied.paused_schedules.len(), PAUSED.len() * 2);
}

/// Round 2 of PR 220 (L3): an apply refused after its pause (here the
/// writer cannot write the workflows folder) leaves the triggers paused;
/// the apply that then succeeds lists them among its paused triggers,
/// though it found them paused already.
#[tokio::test]
async fn an_apply_after_a_refused_one_lists_the_triggers_the_refused_one_paused() {
    use std::os::unix::fs::PermissionsExt;
    let cli = support::cli();
    let project = repo("fixtures/projects/import-outside");
    let source = cli.dir.path().join("import");
    import_folder(&project, &source);
    let (root, id) = opened_with(&cli, &project, &source).await;
    let p = served(&cli, &root).await;
    let (schedule, event) = active_triggers(&p.store, "passer");

    let workflows = root.join("workflows");
    std::fs::set_permissions(&workflows, std::fs::Permissions::from_mode(0o555)).unwrap();
    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let (_, token) = p.call_one(&s, &mut ws, &id).await;
    let r = p.apply(&s, &id, &with_token(&token)).await;
    std::fs::set_permissions(&workflows, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_ne!(r.status, 200, "{}", r.text());
    assert_eq!(trigger_state(&p.store, &schedule), "paused:owner");

    let (_, token) = p.call_one(&s, &mut ws, &id).await;
    let r = p.apply(&s, &id, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let applied: am_api::ImportAppliedDto = serde_json::from_str(&r.body).unwrap();
    for t in [&schedule, &event] {
        assert_eq!(trigger_state(&p.store, t), "paused:owner");
        assert!(
            applied.paused_schedules.contains(t),
            "listed though paused by the refused attempt: {:?}",
            applied.paused_schedules
        );
    }
}

/// Round 1 of PR 220 (1): an import that brings only a skill an outside
/// seat attaches pauses the schedule of the workflow that runs that seat,
/// named first; the other outside workflows stay active.
#[tokio::test]
async fn an_imported_skill_pauses_the_workflow_whose_seat_attaches_it() {
    let cli = support::cli();
    let project = repo("fixtures/projects/import-outside");
    let source = cli.dir.path().join("import");
    let path = "skills/checklist/SKILL.md";
    let text = std::fs::read_to_string(project.join(path)).unwrap();
    std::fs::create_dir_all(source.join("skills/checklist")).unwrap();
    std::fs::write(source.join(path), format!("{text}Then check it again.\n")).unwrap();
    let (root, id) = opened_with(&cli, &project, &source).await;
    let p = served(&cli, &root).await;

    let (schedule, event) = active_triggers(&p.store, "practiced");
    let (other, _) = active_triggers(&p.store, "loner");

    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let (issued, token) = p.call_one(&s, &mut ws, &id).await;
    let preview = issued.preview.expect("the import's preview");
    assert!(preview.words.contains("practiced"), "{}", preview.words);
    assert!(
        preview.diff.text.contains("checklist"),
        "{}",
        preview.diff.text
    );

    let r = p.apply(&s, &id, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    for t in [&schedule, &event] {
        assert_eq!(trigger_state(&p.store, t), "paused:owner");
    }
    assert_eq!(trigger_state(&p.store, &other), "active");
}
