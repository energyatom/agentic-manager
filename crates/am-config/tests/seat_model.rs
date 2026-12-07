//! Epic 3 story 13 (the story plan of ticket 3.13; owner,
//! 2026-12-03: golden-local sets one local model in a scratch copy, never
//! in the reference sample): `am_config::set_every_seat_model`, the one
//! writer that points every model seat of a project at one model.
//!
//! The API pinned here (the plan's "API the tests fix"):
//!
//! ```text
//! am_config::set_every_seat_model(root: &Path, account: &str, model: &str)
//!     -> Result<Vec<String>, String>        // the seat ids changed
//! ```
//!
//! It rewrites each model seat's `model:` and drops its `fallback:`, before
//! the project's first open, atomically per file; a seat with no model (a
//! Human seat) and every other file are left byte for byte. The sample's
//! ids are read from `fixtures/templates/sample.json` (AD-23).
//!
//! Written before the function exists (tests first, 2026-12-04).
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use am_config::{ConfigSnapshot, LoadOptions, ModelRef, set_every_seat_model, set_seat_models};

const ACCOUNT: &str = "local-ollama";
const MODEL: &str = "qwen3.5:4b";

fn sample() -> PathBuf {
    let path = am_testkit::fixture("templates/sample.json");
    let text = std::fs::read_to_string(&path).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    am_testkit::repo_root()
        .join("templates/samples")
        .join(json["sample"].as_str().expect("sample.json: `sample`"))
}

/// A stream copy of the sample in a temporary folder.
fn copy() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    am_testkit::copy_tree(&sample(), &root);
    (dir, root)
}

fn snapshot(root: &Path) -> ConfigSnapshot {
    let loaded = am_config::load_in(root, LoadOptions::template(root)).unwrap();
    loaded
        .snapshot
        .unwrap_or_else(|| panic!("does not load: {:#?}", loaded.findings))
}

/// Every file under `dir`, by its path relative to `dir`, with its bytes.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let rel = path
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

/// The body of a seat file: what follows its frontmatter's closing `---`.
fn body(text: &str) -> &str {
    let rest = text
        .strip_prefix("---\n")
        .expect("a seat file opens with ---");
    let end = rest.find("\n---\n").expect("and closes its frontmatter");
    &rest[end + 5..]
}

/// Every model seat gets the one model and loses its fallbacks; the ids
/// returned are exactly the seats that had a model; every other field of
/// every seat is as it was, and the copy still loads with no error.
#[test]
fn every_model_seat_gets_the_one_model_and_no_fallback() {
    let (_dir, root) = copy();
    let before = snapshot(&root);
    let with_models: BTreeSet<String> = before
        .seats()
        .iter()
        .filter(|(_, s)| s.model.is_some())
        .map(|(id, _)| id.clone())
        .collect();
    assert!(
        before.seats().values().any(|s| !s.fallback.is_empty()),
        "setup: the sample has a seat with a fallback"
    );
    assert!(
        before.seats().values().any(|s| s.model.is_none()),
        "setup: the sample has a seat with no model"
    );

    let changed = set_every_seat_model(&root, ACCOUNT, MODEL).unwrap();

    let changed: BTreeSet<String> = changed.into_iter().collect();
    assert_eq!(changed, with_models, "the seat ids changed");
    let after = snapshot(&root);
    assert_eq!(
        after.seats().keys().collect::<Vec<_>>(),
        before.seats().keys().collect::<Vec<_>>()
    );
    let wanted = ModelRef {
        account: ACCOUNT.into(),
        model: MODEL.into(),
    };
    for (id, seat) in after.seats() {
        let was = &before.seats()[id];
        let mut expected = was.clone();
        if was.model.is_some() {
            expected.model = Some(wanted.clone());
            expected.fallback = Vec::new();
        }
        assert_eq!(seat, &expected, "seat `{id}`");
    }
}

/// A seat with no model (the Owner's Human seat) and every file that is not
/// a model seat's are left byte for byte; a changed seat's body (its
/// instructions) is left byte for byte too.
#[test]
fn nothing_else_changes_byte_for_byte() {
    let (_dir, root) = copy();
    let snap = snapshot(&root);
    let model_files: BTreeSet<String> = snap
        .seats()
        .iter()
        .filter(|(_, s)| s.model.is_some())
        .map(|(id, _)| format!("seats/{id}.md"))
        .collect();
    let before = files(&root);

    set_every_seat_model(&root, ACCOUNT, MODEL).unwrap();

    let after = files(&root);
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        before.keys().collect::<Vec<_>>(),
        "no file added or removed (no temporary file left behind)"
    );
    for (rel, bytes) in &before {
        if model_files.contains(rel) {
            let was = String::from_utf8(bytes.clone()).unwrap();
            let now = String::from_utf8(after[rel].clone()).unwrap();
            assert_ne!(was, now, "{rel} was rewritten");
            assert_eq!(body(&now), body(&was), "{rel}'s body is kept");
            assert!(
                !now.lines().any(|l| l.starts_with("fallback:")),
                "{rel}: {now}"
            );
        } else {
            assert_eq!(&after[rel], bytes, "{rel} is untouched");
        }
    }
}

/// The function writes only the folder it is given: the reference sample
/// itself is byte-identical after a copy of it is changed.
#[test]
fn the_reference_sample_is_never_touched() {
    let before = files(&sample());
    let (_dir, root) = copy();

    set_every_seat_model(&root, ACCOUNT, MODEL).unwrap();

    assert_eq!(files(&sample()), before);
}

/// Run twice, the second run leaves the files as the first left them.
#[test]
fn a_second_run_leaves_the_files_as_they_are() {
    let (_dir, root) = copy();
    set_every_seat_model(&root, ACCOUNT, MODEL).unwrap();
    let once = files(&root);

    set_every_seat_model(&root, ACCOUNT, MODEL).unwrap();

    assert_eq!(files(&root), once);
}

/// Another model and Account (LM Studio's) is set the same way.
#[test]
fn another_reserved_account_and_model_are_set_the_same_way() {
    let (_dir, root) = copy();

    set_every_seat_model(&root, "local-lmstudio", "qwen3.8:27b").unwrap();

    for (id, seat) in snapshot(&root).seats() {
        if let Some(model) = &seat.model {
            assert_eq!(model.account, "local-lmstudio", "{id}");
            assert_eq!(model.model, "qwen3.8:27b", "{id}");
            assert!(seat.fallback.is_empty(), "{id}");
        }
    }
}

/// A folder that is not a project is refused in words, and nothing is made.
#[test]
fn a_folder_that_is_not_a_project_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("nothing");

    let refused = set_every_seat_model(&root, ACCOUNT, MODEL);

    assert!(refused.is_err(), "{refused:?}");
    assert!(!refused.unwrap_err().is_empty());
    assert!(!root.exists(), "nothing was made");
}

/// Owner, 2026-12-07 (golden-local's reviewer model): only the named model
/// seats are set; every other file is byte for byte as it was. A named seat
/// with no model, or no such seat, is not among those returned.
#[test]
fn only_the_named_model_seats_are_set() {
    let (_dir, root) = copy();
    let snap = snapshot(&root);
    let named = snap
        .seats()
        .iter()
        .find(|(_, s)| s.model.is_some())
        .map(|(id, _)| id.clone())
        .unwrap();
    let human = snap
        .seats()
        .iter()
        .find(|(_, s)| s.model.is_none())
        .map(|(id, _)| id.clone())
        .unwrap();
    let before = files(&root);

    let changed = set_seat_models(
        &root,
        &[named.clone(), human, "no-such-seat".into()],
        ACCOUNT,
        "qwen3.8:27b",
    )
    .unwrap();

    assert_eq!(changed, vec![named.clone()]);
    let after = files(&root);
    let rel = format!("seats/{named}.md");
    for (path, bytes) in &before {
        if *path == rel {
            assert_ne!(&after[path], bytes);
        } else {
            assert_eq!(&after[path], bytes, "{path} is untouched");
        }
    }
    assert_eq!(after.len(), before.len());
    let seat = snapshot(&root).seats()[&named].clone();
    assert_eq!(
        seat.model,
        Some(ModelRef {
            account: ACCOUNT.into(),
            model: "qwen3.8:27b".into()
        })
    );
    assert!(seat.fallback.is_empty());
}

/// Review round 1: the ids come back in id order, as the function says, also
/// where one id extends another with a hyphen (file-path order differs).
#[test]
fn the_ids_returned_are_in_id_order() {
    let (_dir, root) = copy();
    let seat = "---\nschema_version: 2\nmodel:\n  account: a\n  model: m\n---\nBody.\n";
    for id in ["zz", "zz-2"] {
        std::fs::write(root.join(format!("seats/{id}.md")), seat).unwrap();
    }

    let changed = set_seat_models(&root, &["zz".into(), "zz-2".into()], ACCOUNT, MODEL).unwrap();

    assert_eq!(changed, vec!["zz".to_string(), "zz-2".to_string()]);
}
