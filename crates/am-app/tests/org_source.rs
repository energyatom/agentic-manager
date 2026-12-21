//! Story 5.1 (R15, AD-14): `GET /api/v1/org` reads the company name and the
//! teams (with their seat counts) from the project's current config.
//! Written first.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use am_app::org::{ProjectOrg, project_org};
use am_server::OrgSource;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_valid_project_names_its_company_and_teams() {
    let org = project_org(&repo_root().join("fixtures/projects/valid")).unwrap();
    assert_eq!(org.company, "Example Project");
    let teams: Vec<(&str, &str, Option<&str>, u32)> = org
        .teams
        .iter()
        .map(|t| {
            (
                t.id.as_str(),
                t.name.as_str(),
                t.parent.as_deref(),
                t.seat_count,
            )
        })
        .collect();
    assert_eq!(
        teams,
        vec![
            ("core", "Core team", None, 1),
            ("support", "Support team", Some("core"), 1),
        ]
    );
}

#[test]
fn the_source_reads_the_project_each_time() {
    let source = ProjectOrg::new(repo_root().join("fixtures/projects/valid"));
    assert_eq!(source.org().unwrap().company, "Example Project");
}

#[test]
fn a_project_that_does_not_load_is_an_error_in_words() {
    // Review round 1: assert which error, not just that there is one. The
    // detail stays in this error (the route keeps it out of the response).
    let why = project_org(&repo_root().join("fixtures/projects/no-such-project")).unwrap_err();
    assert!(why.starts_with("no project folder at "), "{why}");
    assert!(why.contains("no-such-project"), "{why}");
    let why = project_org(&repo_root().join("fixtures/projects/broken")).unwrap_err();
    assert!(!why.starts_with("no project folder"), "{why}");
    assert!(
        !why.contains("it does not load"),
        "names its findings: {why}"
    );
    assert!(
        why.contains(".yaml: "),
        "names the file and its problem: {why}"
    );
}
