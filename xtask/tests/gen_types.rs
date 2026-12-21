//! `cargo xtask gen-types` (story 5.1, AD-14): the TypeScript types in
//! `web/src/api/generated/` come from `am-api` through ts-rs, and CI fails
//! on drift. The tests drive the comparison with `--exported <dir>` (what
//! ts-rs wrote) and `--generated <dir>` (what is committed), so they run no
//! cargo. Written first.
#![forbid(unsafe_code)]

mod common;

use common::{stderr, stdout, write, xtask};
use std::path::Path;

fn run(args: &[&str], exported: &Path, generated: &Path) -> std::process::Output {
    let mut all = vec!["gen-types"];
    all.extend_from_slice(args);
    let (e, g) = (
        exported.to_string_lossy().into_owned(),
        generated.to_string_lossy().into_owned(),
    );
    all.extend_from_slice(&["--exported", &e, "--generated", &g]);
    xtask(&all)
}

#[test]
fn equal_trees_pass_the_check() {
    let tmp = tempfile::tempdir().unwrap();
    for side in ["exported", "generated"] {
        write(
            tmp.path(),
            &format!("{side}/OrgDto.ts"),
            "export type OrgDto = {};\n",
        );
    }
    let out = run(
        &["--check"],
        &tmp.path().join("exported"),
        &tmp.path().join("generated"),
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("1 file"), "{}", stdout(&out));
}

#[test]
fn a_changed_file_fails_the_check_and_names_it_and_the_fix() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "exported/OrgDto.ts",
        "export type OrgDto = { company: string };\n",
    );
    write(
        tmp.path(),
        "generated/OrgDto.ts",
        "export type OrgDto = {};\n",
    );
    let out = run(
        &["--check"],
        &tmp.path().join("exported"),
        &tmp.path().join("generated"),
    );
    let err = stderr(&out);
    assert!(!out.status.success(), "drift must fail: {err}");
    assert!(err.contains("OrgDto.ts"), "names the file: {err}");
    assert!(
        err.contains("cargo xtask gen-types"),
        "names the fix: {err}"
    );
}

#[test]
fn a_missing_and_an_extra_file_fail_the_check() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "exported/TeamDto.ts",
        "export type TeamDto = {};\n",
    );
    write(tmp.path(), "generated/Old.ts", "export type Old = {};\n");
    let out = run(
        &["--check"],
        &tmp.path().join("exported"),
        &tmp.path().join("generated"),
    );
    let err = stderr(&out);
    assert!(!out.status.success(), "{err}");
    assert!(
        err.contains("TeamDto.ts") && err.contains("missing"),
        "{err}"
    );
    assert!(
        err.contains("Old.ts") && err.contains("no longer generated"),
        "{err}"
    );
}

#[test]
fn generating_replaces_the_folder_and_removes_what_is_stale() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "exported/OrgDto.ts",
        "export type OrgDto = { company: string };\n",
    );
    write(tmp.path(), "generated/OrgDto.ts", "stale\n");
    write(tmp.path(), "generated/Old.ts", "stale\n");
    let out = run(
        &[],
        &tmp.path().join("exported"),
        &tmp.path().join("generated"),
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("generated/OrgDto.ts")).unwrap(),
        "export type OrgDto = { company: string };\n"
    );
    assert!(!tmp.path().join("generated/Old.ts").exists());
    // And the check now passes.
    let again = run(
        &["--check"],
        &tmp.path().join("exported"),
        &tmp.path().join("generated"),
    );
    assert!(again.status.success(), "{}", stderr(&again));
}

#[test]
fn it_refuses_a_folder_outside_the_web_ui_tree_unless_named() {
    // The default target is web/src/api/generated; a bare `gen-types` with
    // only --exported (no --generated) must not write anywhere else.
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "exported/OrgDto.ts", "x\n");
    let out = xtask(&[
        "gen-types",
        "--check",
        "--exported",
        &tmp.path().join("exported").to_string_lossy(),
        "--root",
        &tmp.path().to_string_lossy(),
    ]);
    // With --root at an empty tree there is no generated folder: drift.
    assert!(!out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("web/src/api/generated"),
        "{}",
        stderr(&out)
    );
}
