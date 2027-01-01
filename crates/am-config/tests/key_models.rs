//! Story 12.49 (DR-635, DR-653): the config writer refuses a model's name
//! that is shaped as a key, in every file that names a model and on every
//! write path, and `am_config::key_models` finds such names for an approval
//! and for the count. Canary values only. Written before the code.
//!
//! ```text
//! am_config::key_models(files: &BTreeMap<String, Vec<u8>>) -> Vec<KeyModel>
//! am_config::KeyModel { file: String, field: String, line: u32, sha256: String }
//! ```
#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use am_config::{ConfigCreate, ConfigEdit, ConfigWriter, EditOp, WriteError};
use am_domain::{Actor, ConfigHistory, HistoryKind, NewIntent};
use am_testkit::InMemoryConfigHistory;
use common::{confirmed, copy_of, edit, snapshot, write};
use serde_json::{Value, json};

const CANARIES: [&str; 7] = [
    "sk-ant-api03-Q7zcanary-0123456789-w9Kx",
    "sk-Q7zcanary9",
    "Q7z4canary8Kd02w9KxTm31PbV5canar",
    " sk-Q7zcanary9",
    "my sk-Q7zcanary9",
    "vendor/sk-Q7zcanary9",
    "vendor:sk-Q7zcanary9",
];
const SEAT: &str = "seats/alpha.md";
const COMPANY: &str = "company.yaml";
const PRICES: &str = "models/prices.yaml";
const CAPABILITIES: &str = "models/capabilities.yaml";

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn real_names() -> Vec<String> {
    let text = std::fs::read_to_string(am_testkit::fixture("model-names/real.txt")).unwrap();
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

fn writer(root: &Path) -> (ConfigWriter, Arc<InMemoryConfigHistory>) {
    let history = Arc::new(InMemoryConfigHistory::default());
    (ConfigWriter::open(root, history.clone()).unwrap(), history)
}

fn set(file: &str, path: &[&str], value: Value) -> ConfigEdit {
    ConfigEdit {
        file: file.into(),
        ops: vec![EditOp::Set {
            path: path.iter().map(|p| p.to_string()).collect(),
            value,
        }],
        body: None,
    }
}

/// An edit for each place a model's name is written.
fn edits(name: &str) -> Vec<(ConfigEdit, &'static str)> {
    let model = json!({"account": "local-lmstudio", "model": name});
    vec![
        (set(SEAT, &["model"], model.clone()), "model.model"),
        (
            set(SEAT, &["fallback"], json!([model])),
            "fallback[1].model",
        ),
        (
            set(COMPANY, &["default_model"], model.clone()),
            "default_model.model",
        ),
        (
            set(PRICES, &["models", "0", "model"], json!(name)),
            "models[1].model",
        ),
        (
            set(CAPABILITIES, &["models", "0", "model"], json!(name)),
            "models[1].model",
        ),
    ]
}

fn secret_in(e: WriteError, file: &str) {
    let words = e.to_string();
    assert!(!words.contains("Q7z"), "{words}");
    match e {
        WriteError::Secret { file: named, lines } => {
            assert_eq!(named, file);
            assert!(!lines.is_empty());
        }
        // A create of a file says it in its own words.
        WriteError::BadEdit(words) => {
            assert!(words.contains("secret-looking value (line"), "{words}");
            assert!(words.contains(file), "{words}");
        }
        other => panic!("{file}: {other}"),
    }
}

#[test]
fn no_edit_writes_a_key_as_a_models_name() {
    for canary in CANARIES {
        for (change, field) in edits(canary) {
            let dir = copy_of("valid");
            let (w, history) = writer(dir.path());
            let file = change.file.clone();
            let before = std::fs::read(dir.path().join(&file)).unwrap();
            let done = confirmed::apply(&w, owner(), change.clone());
            secret_in(done.expect_err(field), &file);
            let sha = am_config::sha256_hex(&before);
            let shown = w.preview_edit(change, &sha);
            secret_in(shown.expect_err(field), &file);
            assert_eq!(std::fs::read(dir.path().join(&file)).unwrap(), before);
            assert!(history.entries(None).unwrap().is_empty(), "{field}");
        }
    }
}

/// A file given whole, and a name that YAML reads as a number.
#[test]
fn no_create_writes_a_key_as_a_models_name() {
    for name in [
        "\"my sk-Q7zcanary9\"",
        "1234567890123456789",
        "12345678901234567890123",
    ] {
        let dir = copy_of("valid");
        let (w, history) = writer(dir.path());
        let text = std::fs::read_to_string(dir.path().join(SEAT))
            .unwrap()
            .replace("example-local", name);
        let done = confirmed::create(
            &w,
            owner(),
            ConfigCreate {
                file: "seats/gamma.md".into(),
                bytes: text.into_bytes(),
                audit: Vec::new(),
            },
        );
        secret_in(done.expect_err(name), "seats/gamma.md");
        assert!(!dir.path().join("seats/gamma.md").exists());
        assert!(history.entries(None).unwrap().is_empty());
    }
}

/// An entry from before this story holds such a name: neither undo nor
/// restore writes it back.
#[test]
fn no_undo_or_restore_writes_a_key_as_a_models_name() {
    for canary in CANARIES {
        let dir = copy_of("valid");
        let (w, history) = writer(dir.path());
        let clean = std::fs::read(dir.path().join(SEAT)).unwrap();
        let held = String::from_utf8(clean.clone())
            .unwrap()
            .replace("model: example-local", &format!("model: \"{canary}\""))
            .into_bytes();
        let keep = |before: &[u8], after: &[u8]| {
            let id = history
                .begin_intent(
                    owner(),
                    NewIntent {
                        file: SEAT.into(),
                        kind: HistoryKind::Edit,
                        ref_entry: None,
                        before_sha256: am_config::sha256_hex(before),
                        after_sha256: am_config::sha256_hex(after),
                        before: before.to_vec(),
                        after: after.to_vec(),
                        diff: String::new(),
                        audit: Vec::new(),
                        tracked_before_sha256: None,
                    },
                )
                .unwrap();
            history.commit_entry(owner(), id).unwrap().id
        };
        let wrote = keep(&clean, &held);
        let mended = keep(&held, &clean);
        secret_in(
            confirmed::undo(&w, owner(), &mended).expect_err("undo"),
            SEAT,
        );
        secret_in(
            confirmed::restore(&w, owner(), &wrote).expect_err("restore"),
            SEAT,
        );
        assert_eq!(std::fs::read(dir.path().join(SEAT)).unwrap(), clean);
        assert_eq!(history.entries(None).unwrap().len(), 2);
    }
}

#[test]
fn a_scratch_copys_model_is_not_a_key() {
    for canary in CANARIES {
        let dir = copy_of("valid");
        let before = std::fs::read(dir.path().join(SEAT)).unwrap();
        for done in [
            am_config::set_every_seat_model(dir.path(), "local-ollama", canary),
            am_config::set_seat_models(dir.path(), &["alpha".into()], "local-ollama", canary),
        ] {
            let words = done.expect_err("refused");
            assert!(!words.contains("Q7z"), "{words}");
            assert!(words.contains("looks like a key"), "{words}");
        }
        assert_eq!(std::fs::read(dir.path().join(SEAT)).unwrap(), before);
    }
}

#[test]
fn every_real_models_name_is_written_in_every_place() {
    let dir = copy_of("valid");
    let (w, _) = writer(dir.path());
    for name in real_names() {
        for (change, field) in edits(&name) {
            if let Err(e) = confirmed::apply(&w, owner(), change) {
                panic!("{name} at {field}: {e}");
            }
        }
    }
    assert!(am_config::key_models(&am_config::grant_files(dir.path())).is_empty());
}

#[test]
fn a_department_with_a_key_as_a_models_name_is_not_exported() {
    let dir = copy_of("valid");
    am_config::department::export(dir.path(), "core").expect("the fixture exports");
    edit(
        dir.path(),
        SEAT,
        "model: example-local",
        "model: vendor/sk-Q7zcanary9",
    );
    let e = am_config::department::export(dir.path(), "core").expect_err("refused");
    assert!(!e.to_string().contains("Q7z"), "{e}");
}

/// Each name's file, field and line, and a hash that tells two apart.
#[test]
fn a_projects_key_shaped_names_are_found_with_their_place() {
    let dir = copy_of("valid");
    let root = dir.path();
    edit(root, SEAT, "model: example-local", "model: sk-Q7zcanary9");
    edit(
        root,
        PRICES,
        "model: example-large",
        "model: a/sk-Q7zcanary9",
    );
    let company = std::fs::read_to_string(root.join(COMPANY)).unwrap();
    write(
        root,
        COMPANY,
        &format!("{company}default_model:\n  account: sk-Q7zcanary9\n  model: sk-Q7zcanary9\n"),
    );
    // No model's name: another field, another kind of file, a comment.
    edit(
        root,
        SEAT,
        "description: Gathers the new items.",
        "description: Not a model Q7z4canary8Kd02w9KxTm31PbV5canar.",
    );
    let found = am_config::key_models(&am_config::grant_files(root));
    let places: Vec<(&str, &str, u32)> = found
        .iter()
        .map(|k| (k.file.as_str(), k.field.as_str(), k.line))
        .collect();
    let line_of = |file: &str, text: &str| {
        let all = std::fs::read_to_string(root.join(file)).unwrap();
        all.lines().position(|l| l.contains(text)).unwrap() as u32 + 1
    };
    assert_eq!(
        places,
        vec![
            (COMPANY, "default_model.model", line_of(COMPANY, "  model:")),
            (PRICES, "models[1].model", line_of(PRICES, "a/sk-")),
            (SEAT, "model.model", line_of(SEAT, "  model: sk-")),
        ]
    );
    assert_eq!(found[0].sha256, found[2].sha256, "the same name");
    assert_ne!(found[0].sha256, found[1].sha256);
    assert!(!format!("{found:?}").contains("Q7z"));
    // The project still loads: one approved before this story goes on.
    edit(
        root,
        COMPANY,
        "account: sk-Q7zcanary9",
        "account: local-lmstudio",
    );
    snapshot(root);
}

/// A key typed as a field's name under a model is found as a name is, and
/// neither its place nor the project's errors show it.
#[test]
fn a_key_as_a_fields_name_under_a_model_is_found_and_not_shown() {
    for canary in CANARIES {
        for field in [format!("\"{canary}\": x"), format!("\"{canary}\":")] {
            let dir = copy_of("valid");
            edit(dir.path(), SEAT, "model: example-local", &field);
            let found = am_config::key_models(&am_config::grant_files(dir.path()));
            assert_eq!(found.len(), 1, "{canary}: {found:?}");
            assert_eq!(found[0].field, "model.[redacted]");
            let text = std::fs::read_to_string(dir.path().join(SEAT)).unwrap();
            let at = text.lines().position(|l| l.contains("Q7z")).unwrap() as u32 + 1;
            assert_eq!(found[0].line, at);
            let errors = common::findings(dir.path());
            assert!(!errors.is_empty());
            assert!(!format!("{errors:?}").contains("Q7z"), "{errors:#?}");
        }
    }
}

/// A model with a key-shaped name priced twice is an error that does not
/// show the name.
#[test]
fn a_duplicate_price_does_not_show_the_name() {
    let dir = copy_of("valid");
    let row = "  - provider: anthropic\n    model: sk-Q7zcanary9\n    input_usd_per_mtok: 3.0\n    output_usd_per_mtok: 15.0\n";
    write(
        dir.path(),
        PRICES,
        &format!("schema_version: 2\nupdated: 2026-11-01\nmodels:\n{row}{row}"),
    );
    let found = common::findings(dir.path());
    assert!(found.iter().any(|f| f.message.contains("priced twice")));
    assert!(!format!("{found:?}").contains("Q7z"), "{found:#?}");
}

/// A Reload's diff that takes such a name out does not show it, and says
/// which file it was in; a price that changes names no such model.
#[test]
fn a_change_away_from_a_key_shaped_name_does_not_show_it() {
    let dir = copy_of("valid");
    edit(
        dir.path(),
        PRICES,
        "model: example-large",
        "model: sk-Q7zcanary9",
    );
    let held: BTreeMap<String, Vec<u8>> = am_config::grant_files(dir.path());
    edit(
        dir.path(),
        PRICES,
        "model: sk-Q7zcanary9",
        "model: example-large",
    );
    let clean = am_config::grant_files(dir.path());
    let changes = am_config::file_changes(&held, &clean);
    assert_eq!(changes.len(), 1);
    assert!(!changes[0].secret, "the new bytes are clean");
    assert!(changes[0].before_secret);
    assert!(!changes[0].diff.contains("Q7z"), "{}", changes[0].diff);
    assert!(changes[0].diff.contains("not shown"), "{}", changes[0].diff);

    edit(
        dir.path(),
        PRICES,
        "model: example-large\n    input_usd_per_mtok: 3.0",
        "model: sk-Q7zcanary9\n    input_usd_per_mtok: 1.0",
    );
    let found = am_config::held_widenings(dir.path(), Some(&held), &snapshot(dir.path()));
    assert!(!found.is_empty(), "a lower price widens");
    assert!(!format!("{found:?}").contains("Q7z"), "{found:#?}");
}

/// The file that holds such a name takes no change until a person mends it.
#[test]
fn a_file_that_holds_a_key_shaped_name_takes_no_change() {
    let dir = copy_of("valid");
    let (w, history) = writer(dir.path());
    edit(
        dir.path(),
        SEAT,
        "model: example-local",
        "model: sk-Q7zcanary9",
    );
    let change = set(SEAT, &["description"], json!("Three."));
    let e = confirmed::apply(&w, owner(), change).expect_err("refused");
    secret_in(e, SEAT);
    assert!(history.entries(None).unwrap().is_empty());
}
