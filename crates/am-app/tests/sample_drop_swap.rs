//! Story 4.19, review round 1: the runtime folder is checked again after
//! each file is created. The swap is injected between the check and the
//! copy (no timing).
//!
//! Pinned here (2026-12-18):
//!
//! ```text
//! am_app::sample_seed::seed_drop_files_with(template, layout, by, after_check: &dyn Fn())
//!     -> Result<DropSeedReport, String>      (test-support: `after_check` runs once,
//!                                              after every check and before the first copy)
//! ```
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};

use am_app::sample_seed::seed_drop_files_with;
use am_domain::{HumanActor, RuntimeLayout};

fn sample() -> PathBuf {
    let samples: Vec<PathBuf> =
        std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/samples"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.join("company.yaml").is_file())
            .collect();
    assert_eq!(samples.len(), 1, "{samples:?}");
    samples[0].clone()
}

#[test]
fn a_runtime_folder_swapped_after_the_check_is_refused_after_the_first_create() {
    let dir = tempfile::tempdir().unwrap();
    let template = dir.path().join("template");
    am_testkit::copy_tree(&sample(), &template);
    let runtime = dir.path().join("runtime");
    std::fs::create_dir(&runtime).unwrap();
    let moved = dir.path().join("moved");
    let swap = || {
        // The folder moved away, another plain folder put in its place.
        std::fs::rename(&runtime, &moved).unwrap();
        std::fs::create_dir(&runtime).unwrap();
    };
    let by = HumanActor::new("owner", "Owner").into();
    let refused = seed_drop_files_with(&template, &RuntimeLayout::at(runtime.clone()), &by, &swap)
        .unwrap_err();
    assert!(refused.contains("changed"), "{refused}");
    // Nothing was written into the folder that moved away.
    assert!(!moved.join("drop").exists());
}

#[test]
fn without_a_swap_the_hook_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let template = dir.path().join("template");
    am_testkit::copy_tree(&sample(), &template);
    let runtime = dir.path().join("runtime");
    std::fs::create_dir(&runtime).unwrap();
    let by = HumanActor::new("owner", "Owner").into();
    let report = seed_drop_files_with(&template, &RuntimeLayout::at(runtime), &by, &|| {}).unwrap();
    assert!(!report.copied.is_empty());
}
