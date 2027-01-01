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
            ("core", "Core team", None, 2),
            ("support", "Support team", Some("core"), 1),
        ]
    );
}

// Story 5.2: the org chart draws seats, so the org names each one from the
// config: its role, team, who it reports to, its model, its avatar tint and
// the workflow steps it runs (the keys a `step.updated` event carries).
#[test]
fn the_org_names_each_seat_with_its_model_and_its_steps() {
    let org = project_org(&repo_root().join("fixtures/projects/valid")).unwrap();
    let seats: Vec<String> = org
        .seats
        .iter()
        .map(|s| {
            format!(
                "{}|{}|{}|{:?}|{}|{:?}|{:?}",
                s.id, s.role, s.team, s.reports_to, s.human, s.model, s.step_keys
            )
        })
        .collect();
    assert_eq!(
        seats,
        vec![
            r#"alpha|Analyst|core|None|false|Some("example-local")|["gather"]"#,
            r#"beta|Reviewer|support|Some("alpha")|false|Some("example-local")|["summarise"]"#,
            "owner|Human seat|core|None|true|None|[]",
        ]
    );
    assert_eq!(org.seats[0].account.as_deref(), Some("local-lmstudio"));
    assert_eq!(org.seats[0].name, "Alpha");
}

/// Story 12.67 (4): a key typed as a seat's model is not in the org's answer.
#[test]
fn the_org_does_not_show_a_key_shaped_model() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("seats")).unwrap();
    for (file, text) in [
        (
            "company.yaml",
            "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n",
        ),
        (
            "seats/scout.md",
            "---\nschema_version: 2\nname: Scout\nrole: Analyst\nteam: core\nmodel:\n  account: local-ollama\n  model: sk-Q7zcanary9\n---\nDo the work.\n",
        ),
    ] {
        std::fs::write(dir.path().join(file), text).unwrap();
    }
    let org = project_org(dir.path()).unwrap();
    assert_eq!(org.seats[0].model.as_deref(), Some("[redacted]"));
    let json = serde_json::to_string(&org).unwrap();
    assert!(!json.contains("Q7z"), "{json}");
}

#[test]
fn a_human_seat_has_no_model_and_is_marked_human() {
    let org = project_org(&repo_root().join("fixtures/projects/hand-offs")).unwrap();
    let owner = org
        .seats
        .iter()
        .find(|s| s.id == "owner")
        .expect("the owner seat");
    assert!(owner.human);
    assert_eq!(owner.role, "Human seat");
    assert_eq!(
        (owner.account.as_deref(), owner.model.as_deref()),
        (None, None)
    );
    assert!(
        org.seats
            .iter()
            .filter(|s| s.id != "owner")
            .all(|s| !s.human)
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
