//! Story 3.26 review round 1: `create_project_from_template` copies a
//! template project into a new folder with its fixed `project_id`, built in
//! a temporary sibling and renamed into place; `seed_project_id` replaces
//! the file atomically.
#![forbid(unsafe_code)]

use std::path::Path;

const ID: &str = "0193a4b2-7c3e-7a10-8f5d-6b2e9c41d0a7";

fn template(dir: &Path) -> std::path::PathBuf {
    let t = dir.join("template");
    std::fs::create_dir_all(t.join("seats")).unwrap();
    std::fs::write(t.join("company.yaml"), "schema_version: 2\nname: T\n").unwrap();
    std::fs::write(t.join("seats/a.md"), "---\nname: A\n---\nbody\n").unwrap();
    t
}

fn siblings(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn it_copies_the_tree_and_sets_the_id_and_leaves_no_temporary_folder() {
    let dir = tempfile::tempdir().unwrap();
    let t = template(dir.path());
    let dest = dir.path().join("out").join("project");

    am_config::create_project_from_template(&t, &dest, ID).unwrap();

    assert_eq!(
        std::fs::read_to_string(dest.join("company.yaml")).unwrap(),
        format!("schema_version: 2\nproject_id: {ID}\nname: T\n")
    );
    assert_eq!(
        std::fs::read_to_string(dest.join("seats/a.md")).unwrap(),
        "---\nname: A\n---\nbody\n"
    );
    assert_eq!(siblings(dest.parent().unwrap()), ["project"]);
    assert!(
        !std::fs::read_to_string(t.join("company.yaml"))
            .unwrap()
            .contains("project_id"),
        "the template is untouched"
    );
}

#[test]
fn a_failure_leaves_neither_the_folder_nor_a_temporary_one() {
    let dir = tempfile::tempdir().unwrap();
    let t = template(dir.path());
    let dest = dir.path().join("out").join("project");
    // Not a project id.
    assert!(am_config::create_project_from_template(&t, &dest, "nope").is_err());
    // A template with no company.yaml.
    std::fs::remove_file(t.join("company.yaml")).unwrap();
    assert!(am_config::create_project_from_template(&t, &dest, ID).is_err());
    assert!(!dest.exists());
    let out = dir.path().join("out");
    assert!(
        !out.exists() || siblings(&out).is_empty(),
        "{:?}",
        siblings(&out)
    );
}

#[test]
fn an_existing_destination_is_refused_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let t = template(dir.path());
    let dest = dir.path().join("project");
    std::fs::create_dir(&dest).unwrap();
    std::fs::write(dest.join("mine.txt"), "kept").unwrap();

    assert!(am_config::create_project_from_template(&t, &dest, ID).is_err());

    assert_eq!(
        std::fs::read_to_string(dest.join("mine.txt")).unwrap(),
        "kept"
    );
    assert_eq!(siblings(dir.path()), ["project", "template"]);
}

#[test]
fn seed_project_id_leaves_no_temporary_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("company.yaml"),
        "schema_version: 2\nname: T\n",
    )
    .unwrap();
    am_config::seed_project_id(dir.path(), ID).unwrap();
    assert_eq!(siblings(dir.path()), ["company.yaml"]);
}
