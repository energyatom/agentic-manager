//! Story 4.17 (AD-15; part a), review round 1: the cases the security
//! review found unflagged. A company currency change, a step moved to a
//! seat the workflow did not use (by a new step id, or a fan-out step
//! turned into a plain one), a team change that makes an event trigger
//! cross teams, a created `company.yaml` compared against an empty grant
//! set, an Account migration of a project with another error (fail
//! closed), a built-in tool cap override removed or raised past its
//! default, a service price's unit changed, the confirmation sentences of
//! a capability and a folder link, and a consent bound to the amounts it
//! was shown. Written before the fixes.
#![forbid(unsafe_code)]

mod common;

use std::path::Path;
use std::sync::Arc;

use am_config::{
    ConfigCreate, ConfigEdit, ConfigMigration, ConfigWriter, EditOp, MigrationStep, WriteError,
};
use am_domain::widening::{Widening, WideningConsent};
use am_domain::{Actor, ConfigHistory};
use am_testkit::InMemoryConfigHistory;
use common::{copy_of, write};
use serde_json::{Value, json};

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn open(root: &Path) -> (ConfigWriter, Arc<InMemoryConfigHistory>) {
    let h = Arc::new(InMemoryConfigHistory::default());
    (ConfigWriter::open(root, h.clone()).unwrap(), h)
}

fn set(path: &[&str], value: Value) -> EditOp {
    EditOp::Set {
        path: path.iter().map(|s| s.to_string()).collect(),
        value,
    }
}

fn edit(file: &str, ops: Vec<EditOp>) -> ConfigEdit {
    ConfigEdit {
        file: file.into(),
        ops,
        body: None,
    }
}

fn read(root: &Path, rel: &str) -> Vec<u8> {
    std::fs::read(root.join(rel)).unwrap()
}

fn has(found: &[Widening], kind: &str, value: &str) -> bool {
    found
        .iter()
        .any(|w| w.kind.as_str() == kind && w.value == value)
}

/// A seat of team `team` on the local model, with no tool.
fn plain_seat(name: &str, team: &str) -> Vec<u8> {
    format!("---\nschema_version: 2\nname: {name}\nrole: Analyst\nteam: {team}\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nAnswer.\n").into_bytes()
}

fn create_confirmed(w: &ConfigWriter, file: &str, bytes: Vec<u8>) {
    let create = ConfigCreate {
        file: file.into(),
        bytes,
        audit: Vec::new(),
    };
    let found = w.classify_create(&create).unwrap();
    w.create_confirmed(owner(), create, &WideningConsent::listed(&found))
        .unwrap();
}

// ------------------------------------------------------------- 1 currency

#[test]
fn a_company_currency_change_is_widening_naming_both_currencies() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    let found = w
        .classify_edit(&edit(
            "company.yaml",
            vec![set(&["currency"], json!("USD"))],
        ))
        .unwrap();
    let c = found
        .iter()
        .find(|x| x.kind.as_str() == "currency_changed")
        .unwrap_or_else(|| panic!("currency_changed: {found:?}"));
    assert_eq!(c.file, "company.yaml");
    assert_eq!(c.value, "USD");
    assert!(
        c.sentence.contains("EUR") && c.sentence.contains("USD"),
        "{}",
        c.sentence
    );
    assert!(c.sentence.contains("keeps its number"), "{}", c.sentence);
    let err = w
        .apply(
            owner(),
            edit("company.yaml", vec![set(&["currency"], json!("USD"))]),
        )
        .unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
}

// ----------------------------------------------------------- 2 step seats

#[test]
fn a_step_replaced_by_one_on_a_seat_the_workflow_did_not_use_is_widening() {
    let p = copy_of("valid");
    let r = p.path();
    let (w, _) = open(r);
    create_confirmed(&w, "seats/gamma.md", plain_seat("Gamma", "core"));
    // `gather` (alpha) is deleted and `collect` (gamma) added in one edit.
    let steps = json!([
        {"id": "collect", "seat": "gamma", "instruction": "List the items added since the last run."},
        {"id": "summarise", "seat": "beta", "instruction": "Write the summary.", "output_schema": "summary"}
    ]);
    let found = w
        .classify_edit(&edit("workflows/digest.yaml", vec![set(&["steps"], steps)]))
        .unwrap();
    assert!(has(&found, "step_seat", "gamma"), "{found:?}");
    // Changing the words of the two existing steps brings no seat in (a
    // renamed step is a new step since review round 2).
    let same = json!([
        {"id": "gather", "seat": "alpha", "instruction": "List the new items.", "max_tokens": 4096},
        {"id": "summarise", "seat": "beta", "instruction": "Write the summary.", "output_schema": "summary"}
    ]);
    let found = w
        .classify_edit(&edit("workflows/digest.yaml", vec![set(&["steps"], same)]))
        .unwrap();
    assert!(
        !found
            .iter()
            .any(|x| x.kind.as_str() == "step_seat" || x.kind.as_str() == "unclassified"),
        "{found:?}"
    );
}

#[test]
fn a_fan_out_step_turned_into_a_plain_step_on_another_seat_is_widening() {
    let p = copy_of("rows-documents");
    let (w, _) = open(p.path());
    // A seat that may write tables, as `share` declares one.
    let writer = String::from_utf8(read(p.path(), "seats/writer.md")).unwrap();
    create_confirmed(
        &w,
        "seats/third.md",
        writer
            .replacen("name: Writer", "name: Third", 1)
            .into_bytes(),
    );
    // `share` ran on writer and copier; now it runs on third alone.
    let found = w
        .classify_edit(&edit(
            "workflows/spread.yaml",
            vec![
                EditOp::Remove {
                    path: vec!["steps".into(), "0".into(), "seats".into()],
                },
                set(&["steps", "0", "seat"], json!("third")),
            ],
        ))
        .unwrap();
    assert!(
        found
            .iter()
            .any(|x| matches!(x.kind.as_str(), "step_seat" | "fan_out_seat") && x.value == "third"),
        "{found:?}"
    );
}

// --------------------------------------------------------------- 3 triggers

const ORIGIN: &str = "schema_version: 2\nname: Origin\nteam: core\ndescription: Makes the work.\nsteps:\n  - id: make\n    seat: alpha\n    instruction: Make it.\n";

const FOLLOW: &str = "schema_version: 2\nname: Follow\nteam: core\ndescription: Runs after the origin.\ntriggers:\n  - event:\n      on: workflow_completed:origin\nsteps:\n  - id: read\n    seat: alpha\n    instruction: Read the work.\n";

#[test]
fn a_team_change_that_makes_a_trigger_cross_teams_is_widening() {
    let p = copy_of("valid");
    let r = p.path();
    let (w, _) = open(r);
    create_confirmed(&w, "workflows/origin.yaml", ORIGIN.as_bytes().to_vec());
    create_confirmed(&w, "workflows/follow.yaml", FOLLOW.as_bytes().to_vec());
    // The producing workflow moves to another team: `follow` (core) is now
    // started by support's work.
    let found = w
        .classify_edit(&edit(
            "workflows/origin.yaml",
            vec![set(&["team"], json!("support"))],
        ))
        .unwrap();
    assert!(
        found
            .iter()
            .any(|x| x.kind.as_str() == "trigger_into_team" && x.subject == "follow"),
        "{found:?}"
    );
    // The started workflow moves to another team.
    let found = w
        .classify_edit(&edit(
            "workflows/follow.yaml",
            vec![set(&["team"], json!("support"))],
        ))
        .unwrap();
    assert!(
        found
            .iter()
            .any(|x| x.kind.as_str() == "trigger_into_team" && x.subject == "follow"),
        "{found:?}"
    );
}

// ------------------------------------------------------- 4 company create

const COMPANY_CLOUD: &str = "schema_version: 2\nname: Blank\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core\ndefault_model:\n  account: cloud\n  model: example-large\n";

#[test]
fn a_created_company_is_compared_against_an_empty_grant_set() {
    let blank = tempfile::tempdir().unwrap();
    let (w, _) = open(blank.path());
    let create = ConfigCreate {
        file: "company.yaml".into(),
        bytes: COMPANY_CLOUD.as_bytes().to_vec(),
        audit: Vec::new(),
    };
    let found = w.classify_create(&create).unwrap();
    assert!(has(&found, "default_model_account", "cloud"), "{found:?}");
    let err = w.create(owner(), create).unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
    assert!(!blank.path().join("company.yaml").exists());
}

#[test]
fn a_company_re_created_after_a_hand_delete_is_compared_against_an_empty_grant_set() {
    let p = copy_of("valid");
    let r = p.path();
    let text = String::from_utf8(read(r, "company.yaml")).unwrap();
    std::fs::remove_file(r.join("company.yaml")).unwrap();
    let (w, _) = open(r);
    let with_model = format!("{text}default_model:\n  account: cloud\n  model: example-large\n");
    let create = ConfigCreate {
        file: "company.yaml".into(),
        bytes: with_model.into_bytes(),
        audit: Vec::new(),
    };
    let found = w.classify_create(&create).unwrap();
    assert!(has(&found, "default_model_account", "cloud"), "{found:?}");
    assert!(has(&found, "accepts_added", "core/digest"), "{found:?}");
}

// ------------------------------------------------- 6 Account migration

#[test]
fn an_account_migration_of_a_project_with_another_error_fails_closed() {
    let p = copy_of("legacy-accounts");
    let r = p.path();
    write(
        r,
        "seats/beta.md",
        &String::from_utf8(read(r, "seats/beta.md"))
            .unwrap()
            .replacen("team: ", "team: nowhere-", 1),
    );
    let legacy = read(r, "models/accounts.yaml");
    let (w, h) = open(r);
    let err = w
        .apply_migration(
            owner(),
            ConfigMigration {
                steps: vec![MigrationStep::Remove {
                    file: "models/accounts.yaml".into(),
                    before_sha256: hex_sha(&legacy),
                }],
            },
        )
        .unwrap_err();
    let WriteError::Widening { widenings } = &err else {
        panic!("refused as unclassified: {err}");
    };
    assert_eq!(widenings[0].kind.as_str(), "unclassified");
    assert!(r.join("models/accounts.yaml").exists());
    assert!(h.entries(None).unwrap().is_empty());
}

#[test]
fn an_account_migration_of_a_project_whose_only_error_is_the_old_file_applies() {
    let p = copy_of("legacy-accounts");
    let r = p.path();
    let legacy = read(r, "models/accounts.yaml");
    let (w, _) = open(r);
    w.apply_migration(
        owner(),
        ConfigMigration {
            steps: vec![
                MigrationStep::RenameAccount {
                    old: "spare".into(),
                    new: "spare-two".into(),
                },
                MigrationStep::Remove {
                    file: "models/accounts.yaml".into(),
                    before_sha256: hex_sha(&legacy),
                },
            ],
        },
    )
    .unwrap();
    assert!(!r.join("models/accounts.yaml").exists());
}

fn hex_sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

// ------------------------------------------------- 8 built-in tool caps

#[test]
fn a_built_in_tool_cap_override_removed_or_set_past_its_default_is_widening() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    // web_search: 5 here, 10 by default.
    let found = w
        .classify_edit(&edit("tools.yaml", vec![set(&["builtin"], json!([]))]))
        .unwrap();
    assert!(
        found
            .iter()
            .any(|x| x.kind.as_str() == "cap_raised" && x.subject == "web_search"),
        "{found:?}"
    );
    // read_url: 20 by default.
    let found = w
        .classify_edit(&edit(
            "tools.yaml",
            vec![set(
                &["builtin"],
                json!([{"id": "web_search", "max_uses_per_step": 5}, {"id": "read_url", "max_uses_per_step": 50}]),
            )],
        ))
        .unwrap();
    assert!(
        found
            .iter()
            .any(|x| x.kind.as_str() == "cap_raised" && x.subject == "read_url"),
        "{found:?}"
    );
    // Below the default narrows.
    let found = w
        .classify_edit(&edit(
            "tools.yaml",
            vec![set(
                &["builtin"],
                json!([{"id": "web_search", "max_uses_per_step": 5}, {"id": "read_url", "max_uses_per_step": 3}]),
            )],
        ))
        .unwrap();
    assert!(found.is_empty(), "{found:?}");
}

// -------------------------------------------------- 10 service price unit

#[test]
fn a_service_price_unit_change_is_widening() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    let found = w
        .classify_edit(&edit(
            "models/prices.yaml",
            vec![set(
                &["services"],
                json!([{"id": "crawl-credits", "unit": "batch", "usd_per_unit": 0.001}]),
            )],
        ))
        .unwrap();
    assert!(
        found
            .iter()
            .any(|x| x.kind.as_str() == "price_lowered" && x.subject == "crawl-credits"),
        "{found:?}"
    );
}

// ------------------------------------------------------ 9 sentences, keys

#[test]
fn a_capability_sentence_names_its_provider_and_a_folder_sentence_its_access() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    let found = w
        .classify_edit(&edit(
            "seats/beta.md",
            vec![
                set(
                    &["capabilities", "browse"],
                    json!({"on": true, "provider": "builtin"}),
                ),
                set(
                    &["folders"],
                    json!([{"id": "notes", "path": "~/widening-check/notes", "access": "read_write"}]),
                ),
            ],
        ))
        .unwrap();
    let cap = found
        .iter()
        .find(|x| x.kind.as_str() == "capability_on")
        .unwrap_or_else(|| panic!("{found:?}"));
    assert!(cap.sentence.contains("built-in"), "{}", cap.sentence);
    let folder = found
        .iter()
        .find(|x| x.kind.as_str() == "folder_linked")
        .unwrap_or_else(|| panic!("{found:?}"));
    assert!(
        folder.sentence.contains("read_write"),
        "{}",
        folder.sentence
    );
}

#[test]
fn a_consent_shown_one_amount_does_not_cover_another() {
    let p = copy_of("valid");
    let r = p.path();
    let (w, _) = open(r);
    let three = edit(
        "seats/alpha.md",
        vec![set(&["budget", "per_run"], json!(3))],
    );
    let consent = WideningConsent::listed(&w.classify_edit(&three).unwrap());
    let before = read(r, "seats/alpha.md");
    let big = edit(
        "seats/alpha.md",
        vec![set(&["budget", "per_run"], json!(300))],
    );
    let err = w.apply_confirmed(owner(), big, &consent).unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
    assert_eq!(read(r, "seats/alpha.md"), before);
    w.apply_confirmed(owner(), three, &consent).unwrap();
}
