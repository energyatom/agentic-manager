//! Story 4.18a, review round 2 of PR 213, findings L3 and L6 (LOW; AD-15,
//! AD-16; owner question 2): `agentic golden-local` and `agentic
//! smoke-local` record their scratch copy's files as version 1 of the
//! approved grant set with no confirmation, so the copy must be exactly
//! the template's own files. The copy (`am_config::create_project_from_template`,
//! through `copy_tree`) followed linked files, so a template holding a
//! symbolic link copied whatever the link pointed at (even inside the
//! repository: another template's seat, a fixture of another project)
//! into a project approved as made by the app.
//!
//! Tested at the am-config level in a temporary folder (the tester may not
//! write into the repository tree, and a template under `templates/` or
//! `fixtures/` with a link cannot be made without doing so): both commands
//! copy only through `create_project_from_template`.
//!
//! Pinned (tester, review round 2): `create_project_from_template` refuses
//! a template holding a symbolic link anywhere in its tree (a linked file,
//! whether it points inside the template or outside it, or a linked
//! folder) with `Err(words)`, the words naming the link's path relative to
//! the template and the word "link"; nothing is made (no destination, no
//! temporary folder left beside it). A template with no link still copies.
//! Written before the fix.
#![forbid(unsafe_code)]
#![cfg(unix)]

mod common;

use std::os::unix::fs::symlink;
use std::path::Path;

use common::copy_of;

const ID: &str = "0193f6c2-7a4e-7000-8000-000000000001";

/// Nothing beside `dest` but what was there before (no temporary folder).
fn nothing_made(parent: &Path, dest: &Path) {
    assert!(!dest.exists(), "{} was made", dest.display());
    let left: Vec<String> = std::fs::read_dir(parent)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(left.is_empty(), "left beside the destination: {left:?}");
}

#[test]
fn a_template_holding_a_linked_file_is_refused_and_nothing_is_made() {
    for (what, link, target) in [
        ("a seat linked inside the template", "seats/gamma.md", None),
        (
            "a seat linked outside the template",
            "seats/delta.md",
            Some("outside.md"),
        ),
        ("a top-level file linked", "tools.yaml", None),
    ] {
        let template = copy_of("valid");
        let elsewhere = tempfile::tempdir().unwrap();
        let t = template.path();
        let pointed = match target {
            None => t.join("seats/alpha.md"),
            Some(name) => {
                let p = elsewhere.path().join(name);
                std::fs::write(&p, std::fs::read(t.join("seats/alpha.md")).unwrap()).unwrap();
                p
            }
        };
        let place = t.join(link);
        if place.exists() {
            let keep = elsewhere.path().join("kept");
            std::fs::rename(&place, &keep).unwrap();
            symlink(&keep, &place).unwrap();
        } else {
            symlink(&pointed, &place).unwrap();
        }

        let out = tempfile::tempdir().unwrap();
        let dest = out.path().join("made");
        let refused = am_config::create_project_from_template(t, &dest, ID);
        let words = match refused {
            Err(words) => words,
            Ok(()) => panic!("{what}: a template holding a link is copied"),
        };
        assert!(words.contains(link), "{what}: names {link}: {words}");
        assert!(words.contains("link"), "{what}: says link: {words}");
        nothing_made(out.path(), &dest);
    }
}

#[test]
fn a_template_holding_a_linked_folder_is_refused_and_nothing_is_made() {
    let template = copy_of("valid");
    let elsewhere = tempfile::tempdir().unwrap();
    let t = template.path();
    let folder = elsewhere.path().join("skills");
    std::fs::rename(t.join("skills"), &folder).unwrap();
    symlink(&folder, t.join("skills")).unwrap();

    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("made");
    let words = am_config::create_project_from_template(t, &dest, ID)
        .expect_err("a template holding a linked folder is copied");
    assert!(words.contains("skills"), "names skills: {words}");
    assert!(words.contains("link"), "says link: {words}");
    nothing_made(out.path(), &dest);
}

#[test]
fn a_template_with_no_link_still_copies() {
    let template = copy_of("valid");
    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("made");
    am_config::create_project_from_template(template.path(), &dest, ID).unwrap();
    assert!(dest.join("company.yaml").is_file());
}
