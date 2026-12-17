//! Trust test, story 4.11b (R12; AD-15, AD-16, AD-38; part b conditions):
//! the apply recomputes the plan from the stored sha-pinned bytes and
//! applies only the plan the person was shown.
//!
//! - A project file the import replaces, changed by hand after call 1:
//!   call 2's token is refused (403 `confirm-token-invalid`), nothing is
//!   written, and the token is used up.
//! - Stored bytes changed in the database: the apply is refused, nothing
//!   written.
//! - A department carrying a workflow whose schedule is active in the
//!   project: after the apply that schedule is `paused:owner` (imported
//!   schedules arrive paused).
//!
//! The API pinned is in `support/import.rs`. No model, no network.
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
async fn a_project_file_changed_after_the_diff_refuses_the_token_and_writes_nothing() {
    let cli = support::cli();
    let (template, _) = sample();
    let (root, id) = opened_with(&cli, &blank_template(), &template).await;
    let p = served(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let (_, token) = p.call_one(&s, &mut ws, &id).await;

    let company = root.join("company.yaml");
    let text = std::fs::read_to_string(&company).unwrap();
    std::fs::write(&company, text.replacen("New company", "Edited by hand", 1)).unwrap();
    let before = project_tree(&root);
    let history = p.history_count();

    let r = p.apply(&s, &id, &with_token(&token)).await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert_eq!(code(&r), "confirm-token-invalid");
    assert_eq!(project_tree(&root), before, "nothing written");
    assert_eq!(p.history_count(), history, "no History");
    assert!(recorded(&cli, &root).applied.is_none());
    // Used up.
    let r = p.apply(&s, &id, &with_token(&token)).await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert_eq!(project_tree(&root), before);
}

#[tokio::test]
async fn stored_bytes_changed_in_the_database_refuse_the_apply() {
    let cli = support::cli();
    let (template, _) = sample();
    let (root, id) = opened_with(&cli, &blank_template(), &template).await;
    {
        let c = rusqlite::Connection::open(cli.db(&root)).unwrap();
        c.execute_batch("DROP TRIGGER import_proposal_files_no_update;")
            .unwrap();
        c.execute(
            "UPDATE import_proposal_files SET bytes = CAST('changed' AS BLOB) WHERE proposal_id = ?1 AND path = 'company.yaml'",
            rusqlite::params![id],
        )
        .unwrap();
    }
    let p = served(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let _ws = p.rig.events_with_session(&s, None).await;
    let before = project_tree(&root);
    let r = p.apply(&s, &id, "{}").await;
    assert!(r.status >= 400, "{}", r.text());
    assert!(r.body.contains("does not match"), "{}", r.body);
    assert_eq!(project_tree(&root), before);
}

/// Round 1: the source folder changed after `agentic import` changes
/// nothing: the apply writes the stored bytes.
#[tokio::test]
async fn the_stored_bytes_win_over_the_source_folder_changed_after_the_import() {
    let cli = support::cli();
    let (template, _) = sample();
    let copy = cli.dir.path().join("src").join("sample");
    support::copy_files(&template, &copy);
    let (root, id) = opened_with(&cli, &blank_template(), &copy).await;
    let seat = files_of(&copy)
        .into_keys()
        .find(|k| k.starts_with("seats/"))
        .expect("a seat");
    let original = std::fs::read(copy.join(&seat)).unwrap();
    let mut changed = original.clone();
    changed.extend_from_slice(b"\nChanged in the source after the import.\n");
    std::fs::write(copy.join(&seat), &changed).unwrap();

    let p = served(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let (_, token) = p.call_one(&s, &mut ws, &id).await;
    let r = p.apply(&s, &id, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        std::fs::read(root.join(&seat)).unwrap(),
        original,
        "{seat}: the recorded bytes, not the source's change"
    );
}

/// Round 1: the list names a record that fails its hash check by id and
/// still lists the good ones.
#[tokio::test]
async fn the_list_names_a_broken_record_and_lists_the_good_ones() {
    let cli = support::cli();
    let (template, _) = sample();
    let (root, good) = opened_with(&cli, &blank_template(), &template).await;
    let ran = import_cli(&cli, &template, &root).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let all = am_store::Reader::open(&cli.db(&root))
        .unwrap()
        .import_proposals()
        .unwrap();
    let broken = all
        .iter()
        .find(|r| r.id != good)
        .expect("a second record")
        .id
        .clone();
    {
        let c = rusqlite::Connection::open(cli.db(&root)).unwrap();
        c.execute_batch("DROP TRIGGER import_proposal_files_no_update;")
            .unwrap();
        c.execute(
            "UPDATE import_proposal_files SET bytes = CAST('changed' AS BLOB) WHERE proposal_id = ?1 AND path = 'company.yaml'",
            rusqlite::params![broken],
        )
        .unwrap();
    }
    let p = served(&cli, &root).await;
    let r = p
        .rig
        .get(IMPORTS, &[(server::TOKEN_HEADER, p.rig.token())])
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let listed: Vec<am_api::ImportProposalDto> = serde_json::from_str(&r.body).unwrap();
    assert_eq!(listed.len(), 2, "{}", r.body);
    let ok = listed.iter().find(|d| d.id == good).expect("the good one");
    assert!(ok.unreadable.is_none(), "{ok:?}");
    assert!(!ok.files.is_empty());
    let bad = listed
        .iter()
        .find(|d| d.id == broken)
        .expect("the broken one");
    let words = bad.unreadable.as_deref().expect("named as unreadable");
    assert!(words.contains(&broken), "{words}");
    assert!(words.contains("does not match"), "{words}");
    assert!(bad.files.is_empty(), "no unverified content is listed");
}

#[tokio::test]
async fn an_active_schedule_of_an_imported_workflow_is_paused_by_the_apply() {
    let cli = support::cli();
    let (template, fixture) = sample();
    let team = fixture["teams"][0]["id"].as_str().unwrap().to_string();

    // The department, exported from a copy of the sample, one seat's
    // description changed so that the import writes something.
    let source_root = cli.dir.path().join("source");
    support::copy_files(&template, &source_root);
    let exported = am_config::department::export(&source_root, &team)
        .unwrap_or_else(|e| panic!("{e}"))
        .files;
    let out = cli.dir.path().join("department");
    for (path, bytes) in &exported {
        let at = out.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, bytes).unwrap();
    }
    let seat = exported
        .keys()
        .find(|k| k.starts_with("seats/"))
        .expect("a seat")
        .clone();
    let text = std::fs::read_to_string(out.join(&seat)).unwrap();
    let edited = text.replacen("description: ", "description: Imported. ", 1);
    assert_ne!(edited, text, "{seat} has a description");
    std::fs::write(out.join(&seat), edited).unwrap();
    let workflow = exported
        .keys()
        .find_map(|k| {
            k.strip_prefix("workflows/")
                .and_then(|w| w.strip_suffix(".yaml"))
        })
        .expect("the department has a workflow")
        .to_string();

    let (root, id) = opened_with(&cli, &template, &out).await;
    let p = served(&cli, &root).await;
    let trigger = am_store::new_id();
    let w = p.store.writer();
    w.exec(
        Actor::System {
            component: "scheduler".into(),
        },
        WriteCommand::SyncTrigger {
            trigger_id: trigger.clone(),
            workflow: workflow.clone(),
            index: 0,
            cron: "0 8 * * 2".into(),
            tz: "UTC".into(),
            catch_up: "once".into(),
            next_fire: Some("2026-11-24T08:00:00Z".into()),
        },
    )
    .unwrap();
    w.exec(
        Actor::Human {
            person: "owner".into(),
            hat: "Owner".into(),
        },
        WriteCommand::ResumeTrigger {
            trigger_id: trigger.clone(),
            next_fire: "2026-11-24T08:00:00Z".into(),
        },
    )
    .unwrap();
    let state = |p: &Served| {
        p.store
            .reader()
            .unwrap()
            .trigger(&trigger)
            .unwrap()
            .unwrap()
            .state
    };
    assert_eq!(state(&p), "active");

    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let (_, token) = p.call_one(&s, &mut ws, &id).await;
    assert_eq!(state(&p), "active", "call 1 pauses nothing");
    let r = p.apply(&s, &id, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let applied: am_api::ImportAppliedDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(state(&p), "paused:owner", "{workflow}'s schedule");
    assert!(applied.paused_schedules.contains(&trigger));
    assert_eq!(
        std::fs::read(root.join(&seat)).unwrap(),
        std::fs::read(out.join(&seat)).unwrap()
    );
}
