//! Pins two path values whose code was written by script after their
//! stories' tests (stories 4.6 and 4.7a), so a change to either fails here.
//!
//! - Story 4.6 (AD-30): a [`WorkspacePath`] keeps the canonical path of the
//!   grant root it was confined to; `root_path()` returns that root, not
//!   the file's folder, not the file. am-extract's open-time check reads it.
//! - Story 4.7a (AD-30, AD-32 as amended 2026-12-14, AD-39): a Local
//!   Repository Source's drop folder is `drop/<source>`, its archive is
//!   `drop-archive/<source>` beside the drop folders (never inside one),
//!   and its file records are `records/<source>`.
#![forbid(unsafe_code)]

use std::path::PathBuf;

use am_domain::runtime::RuntimeLayout;
use am_domain::{Access, GrantRoot, WorkspacePath};

#[test]
fn a_confined_path_keeps_its_grant_roots_canonical_path() {
    let root = GrantRoot::new("linked", PathBuf::from("/grant/root"), Access::Read);
    let path = WorkspacePath::confine(
        &root,
        "inner/deeper/file.pdf",
        PathBuf::from("/grant/root/inner/deeper/file.pdf"),
    )
    .expect("inside the root");

    assert_eq!(path.root_path(), root.path());
    assert_eq!(path.root_path(), PathBuf::from("/grant/root").as_path());
    assert_eq!(path.root_id(), "linked");
    assert_eq!(path.relative(), "inner/deeper/file.pdf");
}

#[test]
fn a_local_repository_sources_paths_are_its_drop_archive_and_records_folders() {
    let dir = PathBuf::from("/support/runtime");
    let layout = RuntimeLayout::at(dir.clone());

    assert_eq!(layout.drop("source-1"), dir.join("drop").join("source-1"));
    assert_eq!(
        layout.drop_archive("source-1"),
        dir.join("drop-archive").join("source-1")
    );
    assert!(
        !layout.drop_archive("source-1").starts_with(layout.drops()),
        "the archive lies beside the drop folders, never inside one"
    );
    assert_eq!(
        layout.records_of("source-1"),
        dir.join("records").join("source-1")
    );
}
