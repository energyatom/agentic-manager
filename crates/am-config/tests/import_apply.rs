//! Story 4.11b (AD-15, AD-16, AD-38): the config writer applies an import
//! plan's writes as one checked batch. Everything is checked before any
//! file is written: the actor (a person only), each path, each file's
//! bytes now against the plan's `before`, secrets, added errors and the
//! widening consent. Bytes are written exactly as imported, each file with
//! its History entry; the first entry carries the `config.widened` notes.
//! Written before `apply_import` exists.
//!
//! Pinned here (the part b plan's Code Map):
//!
//! ```text
//! am_config::ConfigWriter::apply_import(&self, by: Actor, writes: &[ImportWrite],
//!     consent: &WideningConsent) -> Result<Vec<HistoryEntry>, WriteError>
//! ```
//!
//! The sample company's ids never appear here (AD-23).
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_config::department::{ImportPlan, ImportWrite, plan_import};
use am_config::{ConfigWriter, WriteError};
use am_domain::widening::WideningConsent;
use am_domain::{Actor, ConfigHistory};
use am_testkit::InMemoryConfigHistory;

/// A canary key: key-shaped, so the secret scan finds it (never a real key).
const KEY: &str = "sk-ant-canary0canary0canary";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sample() -> PathBuf {
    let samples: Vec<PathBuf> = std::fs::read_dir(repo().join("templates/samples"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("company.yaml").is_file())
        .collect();
    assert_eq!(samples.len(), 1, "{samples:?}");
    samples[0].clone()
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// Every regular file under `root` (links not followed) with its bytes.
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

struct Blank {
    _dir: tempfile::TempDir,
    root: PathBuf,
    writer: ConfigWriter,
    history: Arc<InMemoryConfigHistory>,
}

fn blank() -> Blank {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("blank");
    am_testkit::copy_tree(&repo().join("templates/departments/blank"), &root);
    let root = root.canonicalize().unwrap();
    let history = Arc::new(InMemoryConfigHistory::default());
    let writer = ConfigWriter::open(&root, history.clone()).unwrap();
    Blank {
        _dir: dir,
        root,
        writer,
        history,
    }
}

/// Company A's template into the Blank project.
fn company_a_plan(root: &Path) -> ImportPlan {
    let plan = plan_import(root, &files_of(&sample())).unwrap_or_else(|e| panic!("{e}"));
    assert!(plan.can_apply(), "{:#?}", plan.errors);
    assert!(
        !plan.widenings.is_empty(),
        "Company A widens a Blank project"
    );
    plan
}

#[track_caller]
fn untouched(b: &Blank, before: &BTreeMap<String, Vec<u8>>) {
    assert_eq!(&files_of(&b.root), before, "no file written");
    assert!(b.history.entries(None).unwrap().is_empty(), "no History");
    assert!(b.history.pending_intents().unwrap().is_empty(), "no intent");
}

#[test]
fn a_persons_confirmed_import_writes_every_file_exactly_with_its_history() {
    let b = blank();
    let plan = company_a_plan(&b.root);
    let consent = WideningConsent::listed(&plan.widenings);
    let entries = b
        .writer
        .apply_import(owner(), &plan.writes, &consent)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(entries.len(), plan.writes.len());
    for (w, e) in plan.writes.iter().zip(&entries) {
        assert_eq!(e.file, w.path);
        assert_eq!(
            std::fs::read(b.root.join(&w.path)).unwrap(),
            w.after,
            "{}",
            w.path
        );
    }
    let widened: usize = entries
        .iter()
        .map(|e| {
            b.history
                .audits(&e.id)
                .iter()
                .filter(|a| a.action == "config.widened")
                .count()
        })
        .sum();
    assert_eq!(widened, plan.widenings.len(), "one note per widening");
    let loaded = am_config::load(&b.root).unwrap();
    let errors: Vec<_> = loaded
        .findings
        .iter()
        .filter(|f| f.severity == am_config::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "validate passes: {errors:#?}");
    assert!(!b.root.join("runtime-seed").exists());
    assert!(!b.root.join("models").exists() || files_of(&b.root.join("models")).is_empty());
}

#[test]
fn anyone_but_a_person_is_refused_and_nothing_is_written() {
    let b = blank();
    let plan = company_a_plan(&b.root);
    let consent = WideningConsent::listed(&plan.widenings);
    let before = files_of(&b.root);
    for actor in [
        Actor::Import {
            source: "folder".into(),
        },
        Actor::System {
            component: "test".into(),
        },
    ] {
        let err = b
            .writer
            .apply_import(actor, &plan.writes, &consent)
            .unwrap_err();
        assert!(err.to_string().contains("nothing was written"), "{err}");
        untouched(&b, &before);
    }
}

#[test]
fn a_widening_import_without_its_consent_is_refused() {
    let b = blank();
    let plan = company_a_plan(&b.root);
    let before = files_of(&b.root);
    let err = b
        .writer
        .apply_import(owner(), &plan.writes, &WideningConsent::listed(&[]))
        .unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
    untouched(&b, &before);
}

#[test]
fn a_file_changed_after_the_plan_refuses_the_whole_batch() {
    let b = blank();
    let plan = company_a_plan(&b.root);
    let consent = WideningConsent::listed(&plan.widenings);
    let company = b.root.join("company.yaml");
    let text = std::fs::read_to_string(&company).unwrap();
    std::fs::write(&company, text.replacen("New company", "Edited company", 1)).unwrap();
    let before = files_of(&b.root);
    let err = b
        .writer
        .apply_import(owner(), &plan.writes, &consent)
        .unwrap_err();
    assert!(
        matches!(err, WriteError::ChangedOnDisk { .. }),
        "refused as changed: {err}"
    );
    untouched(&b, &before);
}

#[test]
fn a_path_an_import_never_writes_is_refused_before_anything_is_written() {
    let b = blank();
    let plan = company_a_plan(&b.root);
    let consent = WideningConsent::listed(&plan.widenings);
    let before = files_of(&b.root);
    for bad in [
        "models/prices.yaml",
        "runtime-seed/knowledge/team-x/notes.md",
        "../outside.md",
        "/abs/seat.md",
        "seats/.hidden.md",
        "seats/caf\u{E9}.md",
        "accounts.yaml",
        "files/notes.txt",
    ] {
        let mut writes = plan.writes.clone();
        writes.push(ImportWrite {
            path: bad.into(),
            before: None,
            after: b"text\n".to_vec(),
        });
        let err = b
            .writer
            .apply_import(owner(), &writes, &consent)
            .unwrap_err();
        assert!(
            matches!(err, WriteError::BadPath { .. }),
            "{bad}: refused as a path: {err}"
        );
        untouched(&b, &before);
    }
}

#[test]
fn a_secret_in_an_imported_file_is_refused_and_never_shown() {
    let b = blank();
    let plan = company_a_plan(&b.root);
    let consent = WideningConsent::listed(&plan.widenings);
    let before = files_of(&b.root);
    let mut writes = plan.writes.clone();
    let seat = writes
        .iter_mut()
        .find(|w| w.path.starts_with("seats/"))
        .expect("a seat");
    seat.after
        .extend_from_slice(format!("\nUse {KEY} for the call.\n").as_bytes());
    let err = b
        .writer
        .apply_import(owner(), &writes, &consent)
        .unwrap_err();
    assert!(matches!(err, WriteError::Secret { .. }), "{err}");
    assert!(!err.to_string().contains("canary0"), "{err}");
    untouched(&b, &before);
}
