//! Story 5.19 (AD-32, DR-036): the one line the app may add to a project's
//! root `.gitignore`, on a person's click only: appended through am-config,
//! every other byte kept, recorded before the file changes. Written before
//! any of it exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use am_config::{add_ignore_line, lacks_ignore_line};
use am_domain::Actor;

const LINE: &str = ".open-marker";

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn repo(ignore: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    if let Some(text) = ignore {
        std::fs::write(dir.path().join(".gitignore"), text).unwrap();
    }
    dir
}

fn read(root: &Path) -> String {
    std::fs::read_to_string(root.join(".gitignore")).unwrap()
}

fn names(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn it_is_lacking_only_in_a_work_tree_that_does_not_list_it() {
    assert!(lacks_ignore_line(repo(None).path(), LINE).unwrap());
    assert!(lacks_ignore_line(repo(Some("target\n")).path(), LINE).unwrap());
    assert!(lacks_ignore_line(repo(Some("# .open-marker\n")).path(), LINE).unwrap());
    for listed in [
        ".open-marker\n",
        "target\n/.open-marker\n",
        "a\r\n.open-marker\r\n",
        ".open-marker",
        "  .open-marker  \n",
    ] {
        assert!(!lacks_ignore_line(repo(Some(listed)).path(), LINE).unwrap());
    }
    let plain = tempfile::tempdir().unwrap();
    assert!(!lacks_ignore_line(plain.path(), LINE).unwrap());
    // A folder inside a work tree, and a linked one (`.git` is a file).
    let outer = repo(None);
    let inner = outer.path().join("projects/a");
    std::fs::create_dir_all(&inner).unwrap();
    assert!(lacks_ignore_line(&inner, LINE).unwrap());
    std::fs::write(plain.path().join(".git"), "gitdir: elsewhere\n").unwrap();
    assert!(lacks_ignore_line(plain.path(), LINE).unwrap());
}

#[test]
fn one_line_is_appended_and_the_rest_and_the_mode_are_kept() {
    for (before, after) in [
        (None, ".open-marker\n"),
        (Some(""), ".open-marker\n"),
        (Some("target\n\n# x\n"), "target\n\n# x\n.open-marker\n"),
        (Some("target"), "target\n.open-marker\n"),
        (Some("a\r\nb\r\n"), "a\r\nb\r\n.open-marker\r\n"),
    ] {
        let dir = repo(before);
        let file = dir.path().join(".gitignore");
        if before.is_some() {
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o664)).unwrap();
        }
        let mut recorded = 0;
        add_ignore_line(&owner(), dir.path(), LINE, || {
            recorded += 1;
            assert_eq!(std::fs::read_to_string(&file).ok().as_deref(), before);
            Ok(())
        })
        .unwrap();
        assert_eq!(recorded, 1);
        assert_eq!(read(dir.path()), after);
        if before.is_some() {
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o664);
        }
        assert_eq!(names(dir.path()), [".git", ".gitignore"], "no temp file");
        assert!(!lacks_ignore_line(dir.path(), LINE).unwrap());
    }
}

#[test]
fn a_refusal_writes_and_records_nothing() {
    let nothing = || -> Result<(), String> { panic!("nothing is recorded") };
    let system = Actor::System {
        component: "runtime".into(),
    };
    let dir = repo(Some("target\n"));
    let e = add_ignore_line(&system, dir.path(), LINE, nothing).unwrap_err();
    assert!(e.contains("person"), "{e}");
    // Already listed; not a work tree.
    let listed = repo(Some(".open-marker\n"));
    add_ignore_line(&owner(), listed.path(), LINE, nothing).unwrap_err();
    let plain = tempfile::tempdir().unwrap();
    add_ignore_line(&owner(), plain.path(), LINE, nothing).unwrap_err();
    assert!(names(plain.path()).is_empty());
    // A link is never written through.
    let linked = repo(None);
    let outside = linked.path().join("elsewhere");
    std::fs::write(&outside, "x\n").unwrap();
    std::os::unix::fs::symlink(&outside, linked.path().join(".gitignore")).unwrap();
    let e = add_ignore_line(&owner(), linked.path(), LINE, nothing).unwrap_err();
    assert!(e.contains(".gitignore"), "{e}");
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "x\n");
    // What could not be recorded is not written.
    let e = add_ignore_line(&owner(), dir.path(), LINE, || Err("no store".into())).unwrap_err();
    assert!(e.contains("no store"), "{e}");
    assert_eq!(read(dir.path()), "target\n");
    assert_eq!(names(dir.path()), [".git", ".gitignore"]);
}
