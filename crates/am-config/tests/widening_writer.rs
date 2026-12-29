//! Story 4.17 (AD-15, AD-16; part a), T2: the writer enforces the
//! classifier on every write it makes. A widening write without a consent
//! covering exactly what it widens changes no file and records nothing;
//! with one it applies and records one `config.widened` audit entry per
//! widening in the commit. ConfigCreate, the shipped-template exception,
//! Undo and the Account rename migration are classified too. Written
//! before the enforcement exists.
#![forbid(unsafe_code)]

mod common;

use std::path::Path;
use std::sync::Arc;

use am_config::{
    ConfigCreate, ConfigEdit, ConfigMigration, ConfigWriter, EditOp, MigrationStep, NewSeat,
    NewSeatModel, WriteError,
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

fn importer() -> Actor {
    Actor::Import {
        source: "folder".into(),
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

const ALPHA: &str = "seats/alpha.md";

/// Three widenings in one edit of alpha: a cap raised, a host added and a
/// capability switched on (which also grants its tools).
fn three() -> ConfigEdit {
    edit(
        ALPHA,
        vec![
            set(&["budget", "per_run"], json!(3)),
            set(&["allowed_hosts"], json!(["example.org", "example.net"])),
            set(
                &["capabilities", "browse"],
                json!({"on": true, "provider": "builtin"}),
            ),
        ],
    )
}

#[test]
fn a_widening_edit_without_a_consent_changes_no_file_and_records_nothing() {
    let p = copy_of("valid");
    let r = p.path();
    let (w, h) = open(r);
    let before = read(r, ALPHA);
    let err = w.apply(owner(), three()).unwrap_err();
    let WriteError::Widening { widenings } = &err else {
        panic!("refused as widening: {err}");
    };
    assert!(widenings.len() >= 3, "{widenings:?}");
    assert!(err.to_string().contains("nothing was written"), "{err}");
    assert_eq!(read(r, ALPHA), before);
    assert!(h.entries(None).unwrap().is_empty());
    assert!(h.pending_intents().unwrap().is_empty());
}

#[test]
fn one_consent_covers_a_batch_and_writes_one_audit_entry_per_widening() {
    let p = copy_of("valid");
    let r = p.path();
    let (w, h) = open(r);
    let shown: Vec<Widening> = w.classify_edit(&three()).unwrap();
    let kinds: Vec<&str> = shown.iter().map(|w| w.kind.as_str()).collect();
    for k in ["cap_raised", "host_added", "capability_on"] {
        assert!(kinds.contains(&k), "{kinds:?}");
    }
    let consent = WideningConsent::listed(&shown);
    let entry = w.apply_confirmed(owner(), three(), &consent).unwrap();
    let audits = h.audits(&entry.id);
    let widened: Vec<_> = audits
        .iter()
        .filter(|a| a.action == "config.widened")
        .collect();
    assert_eq!(widened.len(), shown.len(), "{audits:?}");
    for (a, w) in widened.iter().zip(&shown) {
        assert_eq!(
            a.args.get("kind").map(String::as_str),
            Some(w.kind.as_str())
        );
        assert_eq!(a.args.get("file").map(String::as_str), Some(ALPHA));
        assert_eq!(a.target, w.subject);
        assert_eq!(a.args.get("value"), Some(&w.value));
    }
}

#[test]
fn a_consent_for_another_list_is_refused() {
    let p = copy_of("valid");
    let r = p.path();
    let (w, h) = open(r);
    let one = edit(ALPHA, vec![set(&["budget", "per_run"], json!(3))]);
    let consent = WideningConsent::listed(&w.classify_edit(&one).unwrap());
    let before = read(r, ALPHA);
    let err = w.apply_confirmed(owner(), three(), &consent).unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
    assert_eq!(read(r, ALPHA), before);
    assert!(h.entries(None).unwrap().is_empty());
    // A non-widening edit needs none and writes no widening entry.
    let plain = edit(ALPHA, vec![set(&["description"], json!("Reads."))]);
    let entry = w.apply(owner(), plain).unwrap();
    assert!(h.audits(&entry.id).is_empty());
}

#[test]
fn a_typed_account_consent_does_not_cover_a_project_widening() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    let consent = WideningConsent::typed_account_ids(["alpha".to_string()]);
    let err = w.apply_confirmed(owner(), three(), &consent).unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
}

const RESEARCHER: &str = include_str!("../../../templates/roles/researcher/seats/researcher.md");

#[test]
fn a_seat_from_the_shipped_template_needs_no_consent_while_the_same_seat_by_import_does() {
    let p = copy_of("valid");
    let r = p.path();
    let (w, _) = open(r);
    let entry = w
        .create_seat(
            owner(),
            &NewSeat {
                role: "researcher".into(),
                id: "finder".into(),
                name: "Finder".into(),
                team: "core".into(),
                reports_to: None,
                model: NewSeatModel::Template,
            },
            None,
        )
        .unwrap();
    assert_eq!(entry.file, "seats/finder.md");
    // The same bytes created plainly (an import of that seat).
    let bytes = RESEARCHER.replacen("team: team", "team: core", 1);
    let create = ConfigCreate {
        file: "seats/seeker.md".into(),
        bytes: bytes.into_bytes(),
        audit: Vec::new(),
    };
    let found = w.classify_create(&create).unwrap();
    assert!(
        found.iter().any(|w| w.kind.as_str() == "capability_on"),
        "{found:?}"
    );
    let err = w.create(importer(), create.clone()).unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
    assert!(!r.join("seats/seeker.md").exists());
    w.create_confirmed(importer(), create, &WideningConsent::listed(&found))
        .unwrap();
}

#[test]
fn a_created_seat_with_a_tool_grant_is_widening_and_a_created_company_with_no_grant_is_not() {
    let p = copy_of("valid");
    let r = p.path();
    let (w, _) = open(r);
    let seat = ConfigCreate {
        file: "seats/gamma.md".into(),
        bytes: b"---\nschema_version: 2\nname: Gamma\nrole: Analyst\nteam: core\ncapabilities:\n  folder_access:\n    on: false\ntools:\n  - notes/list_notes\n---\nAnswer.\n".to_vec(),
        audit: Vec::new(),
    };
    let found = w.classify_create(&seat).unwrap();
    assert!(
        found
            .iter()
            .any(|w| w.kind.as_str() == "tool_granted" && w.value == "notes/list_notes"),
        "{found:?}"
    );
    // A Blank project: company.yaml created with no grants.
    let blank = tempfile::tempdir().unwrap();
    let (w, _) = open(blank.path());
    let company = ConfigCreate {
        file: "company.yaml".into(),
        bytes: b"schema_version: 2\nname: Blank\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core\n".to_vec(),
        audit: Vec::new(),
    };
    assert!(w.classify_create(&company).unwrap().is_empty());
    w.create(owner(), company).unwrap();
}

#[test]
fn an_undo_that_widens_again_needs_a_consent() {
    let p = copy_of("valid");
    let r = p.path();
    let (w, _) = open(r);
    // Lowering a cap narrows; its Undo raises it again.
    let lower = edit(ALPHA, vec![set(&["budget", "per_run"], json!(1))]);
    let entry = w.apply(owner(), lower).unwrap();
    let found = w.classify_undo(&entry.id).unwrap();
    assert!(
        found.iter().any(|w| w.kind.as_str() == "cap_raised"),
        "{found:?}"
    );
    let before = read(r, ALPHA);
    let err = w.undo(owner(), &entry.id).unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
    assert_eq!(read(r, ALPHA), before);
    w.undo_confirmed(owner(), &entry.id, &WideningConsent::listed(&found))
        .unwrap();
}

#[test]
fn the_account_rename_migration_is_not_widening() {
    let p = copy_of("valid");
    let r = p.path();
    // beta's fallback names `cloud`; the migration renames it inside this
    // project, keeping its destination (AD-15 *Migrate*).
    let (w, _) = open(r);
    let entries = w
        .apply_migration(
            owner(),
            ConfigMigration {
                steps: vec![MigrationStep::RenameAccount {
                    old: "cloud".into(),
                    new: "cloud-two".into(),
                }],
            },
        )
        .unwrap();
    assert!(!entries.is_empty());
}

#[test]
fn an_import_actor_is_held_to_the_same_rule() {
    let p = copy_of("valid");
    let r = p.path();
    let (w, _) = open(r);
    let before = read(r, ALPHA);
    let err = w.apply(importer(), three()).unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
    assert_eq!(read(r, ALPHA), before);
}

#[test]
fn a_broken_project_needs_a_consent_for_any_write() {
    let p = copy_of("valid");
    let r = p.path();
    write(
        r,
        "seats/beta.md",
        &String::from_utf8(read(r, "seats/beta.md"))
            .unwrap()
            .replacen("team: support", "team: nowhere", 1),
    );
    let (w, _) = open(r);
    let plain = edit(ALPHA, vec![set(&["description"], json!("Reads."))]);
    let found = w.classify_edit(&plain).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind.as_str(), "unclassified");
    assert!(matches!(
        w.apply(owner(), plain.clone()).unwrap_err(),
        WriteError::Widening { .. }
    ));
    w.apply_confirmed(owner(), plain, &WideningConsent::listed(&found))
        .unwrap();
}
