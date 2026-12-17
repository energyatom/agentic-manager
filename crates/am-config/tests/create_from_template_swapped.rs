//! Story 4.18b, from PR 213's round-2 lows (L3; AD-15, AD-16): the copy
//! behind `agentic golden-local` and `agentic smoke-local` checks the
//! template for links, then copies it. Two gaps remained: a template folder
//! that is itself a symbolic link was walked through, and a file swapped for
//! a link after the check was read through the link.
//!
//! Pinned (plan, Boundaries): `create_project_from_template` refuses a
//! template root that is a link, naming it and "link"; each file is opened
//! and checked against the file the walk saw, so a link swapped in after
//! the check is refused with nothing made. The swap is made by a test-only
//! hook, `am_config::create_project_from_template_with(template, dest, id,
//! after_check: &dyn Fn())` (feature `test-support`), run once after the
//! link check and before the copy. Written before the fix.
#![forbid(unsafe_code)]
#![cfg(unix)]

mod common;

use std::os::unix::fs::symlink;
use std::path::Path;

use common::copy_of;

const ID: &str = "0193f6c2-7a4e-7000-8000-000000000001";
const CANARY: &str = "am-swapped-link-canary-5c1e";

fn nothing_made(parent: &Path, dest: &Path) {
    assert!(!dest.exists(), "{} was made", dest.display());
    let left: Vec<String> = std::fs::read_dir(parent)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(left.is_empty(), "left beside the destination: {left:?}");
}

#[test]
fn a_template_folder_that_is_a_link_is_refused_and_nothing_is_made() {
    let template = copy_of("valid");
    let links = tempfile::tempdir().unwrap();
    let linked = links.path().join("linked-template");
    symlink(template.path(), &linked).unwrap();

    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("made");
    let words = am_config::create_project_from_template(&linked, &dest, ID)
        .expect_err("a linked template folder is copied");
    assert!(words.contains("linked-template"), "names it: {words}");
    assert!(words.contains("link"), "says link: {words}");
    nothing_made(out.path(), &dest);
}

#[test]
fn a_file_swapped_for_a_link_after_the_check_is_refused_and_nothing_is_made() {
    let template = copy_of("valid");
    let t = template.path().to_path_buf();
    let elsewhere = tempfile::tempdir().unwrap();
    let outside = elsewhere.path().join("outside.md");
    std::fs::write(&outside, format!("---\nname: x\n---\n{CANARY}\n")).unwrap();

    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("made");
    let swap = || {
        let place = t.join("seats/alpha.md");
        std::fs::remove_file(&place).unwrap();
        symlink(&outside, &place).unwrap();
    };
    let words = am_config::create_project_from_template_with(&t, &dest, ID, &swap)
        .expect_err("a file swapped for a link after the check is copied through it");
    assert!(words.contains("alpha.md"), "names the file: {words}");
    assert!(words.contains("link"), "says link: {words}");
    nothing_made(out.path(), &dest);
}

#[test]
fn with_no_swap_the_hooked_copy_still_copies() {
    let template = copy_of("valid");
    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("made");
    am_config::create_project_from_template_with(template.path(), &dest, ID, &|| {}).unwrap();
    assert!(dest.join("seats/alpha.md").is_file());
}
