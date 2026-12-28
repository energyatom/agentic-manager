//! Story 5.19 (AD-32, AD-15, AD-16), am-config's side: a person's decision
//! on a project's id. `decide_identity` replaces the `project_id` value (or
//! puts a missing line back) and leaves every other byte of `company.yaml`;
//! its audit is in the intent, so it stands before the file changes, and
//! the caller's own step (the root record) runs between the two. Written
//! before any of it exists.
#![forbid(unsafe_code)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use am_config::{
    ConfigIdentityDecision, ConfigWriter, FailPoint, WriteError, load, read_company, sha256_hex,
};
use am_domain::{Actor, AuditNote, ConfigHistory, HistoryKind, ProjectId};
use am_testkit::InMemoryConfigHistory;
use common::write;

const OLD: &str = "01936f2e-7a10-7c3e-9b1d-2f4a6c8e0a11";

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn project(text: &str) -> (tempfile::TempDir, ConfigWriter, Arc<InMemoryConfigHistory>) {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "company.yaml", text);
    let history = Arc::new(InMemoryConfigHistory::default());
    let w = ConfigWriter::open(dir.path(), history.clone()).unwrap();
    (dir, w, history)
}

fn text(root: &Path) -> String {
    std::fs::read_to_string(root.join("company.yaml")).unwrap()
}

fn note() -> AuditNote {
    AuditNote {
        action: "project.treated_as_new".into(),
        target: "example".into(),
        args: [("reason".to_string(), "copy".to_string())].into(),
    }
}

fn decision(root: &Path, id: &str) -> ConfigIdentityDecision {
    ConfigIdentityDecision {
        project_id: id.into(),
        before_sha256: sha256_hex(text(root).as_bytes()),
        audit: vec![note()],
    }
}

fn with_line(line: &str, end: &str) -> String {
    format!(
        "# By hand.{end}schema_version: 2  # first{end}{line}name: Example   {end}{end}currency: EUR{end}# zone{end}timezone: UTC{end}"
    )
}

#[test]
fn only_the_id_changes_whatever_stands_around_it() {
    for end in ["\n", "\r\n"] {
        for (before, after) in [
            (
                format!("project_id: {OLD}{end}"),
                "project_id: NEW".to_string() + end,
            ),
            (
                format!("project_id:   {OLD}   # keep: this{end}"),
                "project_id:   NEW   # keep: this".to_string() + end,
            ),
            (
                format!("project_id: \"{OLD}\" # q{end}"),
                "project_id: NEW # q".to_string() + end,
            ),
            (
                format!("project_id: not an id{end}"),
                "project_id: NEW".to_string() + end,
            ),
            (
                format!("project_id:{end}"),
                "project_id: NEW".to_string() + end,
            ),
            // Removed: put back after schema_version, as a mint does.
            (String::new(), "project_id: NEW".to_string() + end),
        ] {
            let (dir, w, history) = project(&with_line(&before, end));
            let root = dir.path();
            let id = ProjectId::mint();
            let entry = w
                .decide_identity(owner(), decision(root, &id.to_string()), &mut || Ok(()))
                .unwrap_or_else(|e| panic!("{before:?}: {e}"))
                .expect("a History entry");
            let want = with_line(&after.replace("NEW", &id.to_string()), end);
            assert_eq!(text(root), want, "from {before:?}");
            assert_eq!(read_company(root).unwrap().project_id, Some(id));
            assert_eq!(load(root).unwrap().error_count(), 0);
            assert_eq!(entry.kind, HistoryKind::Edit);
            assert_eq!(entry.actor, owner());
            let entries = history.entries(None).unwrap();
            assert_eq!(entries.len(), 1);
            assert!(history.pending_intents().unwrap().is_empty());
            assert_eq!(history.audits(&entry.id), [note()]);
        }
    }
}

#[test]
fn the_callers_step_runs_after_the_audit_and_before_the_file() {
    let (dir, w, history) = project(&with_line(&format!("project_id: {OLD}\n"), "\n"));
    let root: PathBuf = dir.path().into();
    let before = text(&root);
    let id = ProjectId::mint().to_string();
    let seen = Mutex::new(Vec::new());
    w.decide_identity(owner(), decision(&root, &id), &mut || {
        let pending = history.pending_intents().unwrap();
        assert_eq!(pending.len(), 1, "the intent is committed");
        assert_eq!(history.audits(&pending[0].id), [note()], "with its audit");
        seen.lock().unwrap().push(text(&root));
        Ok(())
    })
    .unwrap();
    assert_eq!(*seen.lock().unwrap(), [before]);
}

#[test]
fn a_step_that_fails_leaves_the_file_and_no_intent() {
    let (dir, w, history) = project(&with_line(&format!("project_id: {OLD}\n"), "\n"));
    let before = text(dir.path());
    let id = ProjectId::mint().to_string();
    let e = w
        .decide_identity(owner(), decision(dir.path(), &id), &mut || {
            Err("the disk is full".into())
        })
        .unwrap_err();
    assert!(e.to_string().contains("the disk is full"), "{e}");
    assert_eq!(text(dir.path()), before);
    assert!(history.entries(None).unwrap().is_empty());
    assert!(history.pending_intents().unwrap().is_empty());
}

#[test]
fn a_file_changed_since_it_was_shown_is_refused_before_anything() {
    let (dir, w, history) = project(&with_line(&format!("project_id: {OLD}\n"), "\n"));
    let root = dir.path();
    let d = decision(root, &ProjectId::mint().to_string());
    let changed = text(root).replace("Example", "Another");
    write(root, "company.yaml", &changed);
    let e = w
        .decide_identity(owner(), d, &mut || panic!("nothing runs"))
        .unwrap_err();
    assert!(matches!(e, WriteError::ChangedOnDisk { .. }), "{e:?}");
    assert_eq!(text(root), changed);
    assert!(history.entries(None).unwrap().is_empty());
    assert!(history.pending_intents().unwrap().is_empty());
}

#[test]
fn only_a_person_decides_and_only_with_an_id() {
    let (dir, w, history) = project(&with_line(&format!("project_id: {OLD}\n"), "\n"));
    let root = dir.path();
    let before = text(root);
    let id = ProjectId::mint().to_string();
    let system = Actor::System {
        component: "runtime".into(),
    };
    let e = w
        .decide_identity(system, decision(root, &id), &mut || panic!("nothing runs"))
        .unwrap_err();
    assert!(matches!(e, WriteError::NotOwner { .. }), "{e:?}");
    let e = w
        .decide_identity(owner(), decision(root, "not-an-id"), &mut || {
            panic!("nothing runs")
        })
        .unwrap_err();
    assert!(matches!(e, WriteError::BadEdit(_)), "{e:?}");
    assert_eq!(text(root), before);
    assert!(history.pending_intents().unwrap().is_empty());
}

#[test]
fn a_crash_before_the_rename_leaves_the_file_and_an_intent_the_next_start_drops() {
    let (dir, w, history) = project(&with_line(&format!("project_id: {OLD}\n"), "\n"));
    let before = text(dir.path());
    w.fail_at(Some(FailPoint::BeforeRename));
    w.decide_identity(
        owner(),
        decision(dir.path(), &ProjectId::mint().to_string()),
        &mut || Ok(()),
    )
    .unwrap_err();
    assert_eq!(text(dir.path()), before);
    w.fail_at(None);
    let report = w
        .reconcile(Actor::System {
            component: "config-writer".into(),
        })
        .unwrap();
    assert!(report.completed.is_empty());
    assert!(history.pending_intents().unwrap().is_empty());
}
