//! Story 4.18c, review round 1 of PR 219 (owner, 2026-12-17: PR 211 Q1;
//! AD-15): `cleanup: delete` is taken in only by a Reload confirmed with
//! the Source id typed. Every app write reaches the writer's one consent
//! check, so a Proposal's edit and an import's batch that set it are each
//! refused with nothing written, even with a consent listing exactly what
//! they widen.
//!
//! Written before the review fixes (they guard what 4.18c built).
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_config::department::plan_import;
use am_config::{ConfigEdit, ConfigWriter, EditOp, WriteError};
use am_domain::widening::{WideningConsent, WideningKind};
use am_domain::{Actor, ConfigHistory};
use am_testkit::InMemoryConfigHistory;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn files_of(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            if e.file_type().unwrap().is_dir() {
                stack.push(p);
            } else {
                out.insert(rel, std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

/// A Proposal's edit setting `cleanup: delete`: classified as the
/// `cleanup_delete` widening, and refused even under a listed consent of
/// exactly that list; the file and History are untouched.
#[test]
fn a_proposal_that_sets_cleanup_delete_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    am_testkit::copy_tree(&repo().join("fixtures/projects/drop-folder"), &root);
    let root = root.canonicalize().unwrap();
    let history = Arc::new(InMemoryConfigHistory::default());
    let writer = ConfigWriter::open(&root, history.clone()).unwrap();
    let before = files_of(&root);
    let edit = ConfigEdit {
        file: "sources/drops.yaml".into(),
        ops: vec![EditOp::Set {
            path: vec!["cleanup".into()],
            value: serde_json::json!("delete"),
        }],
        body: None,
    };
    let found = writer.classify_edit(&edit).unwrap();
    assert!(
        found.iter().any(|w| w.kind == WideningKind::CleanupDelete),
        "{found:?}"
    );
    let refused = writer.apply_confirmed(owner(), edit, &WideningConsent::listed(&found));
    assert!(
        matches!(refused, Err(WriteError::Widening { .. })),
        "{refused:?}"
    );
    assert_eq!(files_of(&root), before, "no file written");
    assert!(history.entries(None).unwrap().is_empty(), "no History");
}

/// An import whose Local Repository Source sets `cleanup: delete`: refused
/// under a listed consent of exactly the plan's widenings; nothing written.
#[test]
fn an_import_that_sets_cleanup_delete_is_refused() {
    let samples: Vec<PathBuf> = std::fs::read_dir(repo().join("templates/samples"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("company.yaml").is_file())
        .collect();
    assert_eq!(samples.len(), 1, "{samples:?}");
    let mut files = files_of(&samples[0]);
    let (name, bytes) = files
        .iter()
        .find(|(k, v)| {
            k.starts_with("sources/")
                && String::from_utf8_lossy(v).contains("type: local-repository")
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .expect("the sample has a Local Repository Source");
    let text = String::from_utf8(bytes).unwrap();
    let deleting = text.replacen("output:", "cleanup: delete\noutput:", 1);
    assert_ne!(deleting, text);
    files.insert(name, deleting.into_bytes());

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("blank");
    am_testkit::copy_tree(&repo().join("templates/departments/blank"), &root);
    let root = root.canonicalize().unwrap();
    let history = Arc::new(InMemoryConfigHistory::default());
    let writer = ConfigWriter::open(&root, history.clone()).unwrap();
    let before = files_of(&root);
    let plan = plan_import(&root, &files).unwrap_or_else(|e| panic!("{e}"));
    assert!(plan.can_apply(), "{:#?}", plan.errors);
    assert!(
        plan.widenings
            .iter()
            .any(|w| w.kind == WideningKind::CleanupDelete),
        "{:?}",
        plan.widenings
    );
    let refused = writer.apply_import(
        owner(),
        &plan.writes,
        &WideningConsent::listed(&plan.widenings),
    );
    assert!(
        matches!(refused, Err(WriteError::Widening { .. })),
        "{refused:?}"
    );
    assert_eq!(files_of(&root), before, "no file written");
    assert!(history.entries(None).unwrap().is_empty(), "no History");
}
