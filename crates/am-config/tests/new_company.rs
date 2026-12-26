//! Story 5.16 (AD-15, AD-16, AD-32): the bytes of a new project's
//! `company.yaml`, made only by am-config. They load with no error, hold
//! exactly the name, timezone and currency given (whatever the name looks
//! like in YAML) and the project's id, and grant nothing, so their
//! `ConfigCreate` is not widening while one carrying a grant is.
//!
//! The API pinned here (tester, 2026-12-26):
//!
//! ```text
//! am_config::NewCompany { project_id: ProjectId, name: String, timezone: String, currency: String }
//! am_config::new_company(&NewCompany) -> Result<Vec<u8>, String>   // Err: words for the owner
//! ```
//!
//! Written before either exists.
#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::Arc;

use am_config::{ConfigCreate, ConfigWriter, NewCompany, WriteError, load, new_company};
use am_domain::{Actor, ConfigHistory, HistoryKind, ProjectId};
use am_testkit::InMemoryConfigHistory;

const FILE: &str = "company.yaml";

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn company(name: &str, timezone: &str, currency: &str) -> NewCompany {
    NewCompany {
        project_id: ProjectId::mint(),
        name: name.into(),
        timezone: timezone.into(),
        currency: currency.into(),
    }
}

fn create(bytes: Vec<u8>) -> ConfigCreate {
    ConfigCreate {
        file: FILE.into(),
        bytes,
        audit: Vec::new(),
    }
}

fn open(root: &Path) -> (ConfigWriter, Arc<InMemoryConfigHistory>) {
    let history = Arc::new(InMemoryConfigHistory::default());
    (ConfigWriter::open(root, history.clone()).unwrap(), history)
}

/// `bytes` as the only file of a project holds exactly what `asked` says.
fn assert_holds(bytes: &[u8], asked: &NewCompany) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE), bytes).unwrap();
    let text = String::from_utf8_lossy(bytes);
    let loaded = load(dir.path()).unwrap();
    assert_eq!(loaded.error_count(), 0, "{:#?}\n{text}", loaded.findings);
    let snapshot = loaded.snapshot.expect("a snapshot");
    let got = snapshot.company();
    assert_eq!(got.name, asked.name, "{text}");
    assert_eq!(got.timezone, asked.timezone, "{text}");
    assert_eq!(got.currency, asked.currency, "{text}");
    assert_eq!(
        got.project_id.as_deref(),
        Some(asked.project_id.to_string().as_str()),
        "{text}"
    );
    assert!(got.teams.is_empty(), "{text}");
    assert!(got.default_model.is_none(), "{text}");
    let head = am_config::read_company(dir.path()).unwrap();
    assert_eq!(head.project_id, Some(asked.project_id));
}

#[test]
fn a_new_company_loads_with_what_was_asked_and_nothing_else() {
    for (timezone, currency) in [
        ("Europe/Berlin", "EUR"),
        ("America/New_York", "USD"),
        ("Asia/Kolkata", "INR"),
    ] {
        let asked = company("Example", timezone, currency);
        assert_holds(&new_company(&asked).unwrap(), &asked);
    }
}

/// A name that YAML would read as something else, or as more keys, is a
/// name and nothing more.
#[test]
fn any_name_is_quoted_safely() {
    for name in [
        "yes",
        "null",
        "~",
        "12",
        "1.5",
        "2026-12-26",
        "- item",
        "{a: 1}",
        "[a]",
        "Acme: Sons # and \"Co\"",
        "O'Neill & Söhne",
        "@home",
        "%x",
        "!tag",
        "*alias",
        "back\\slash",
        "日本の会社",
    ] {
        let asked = company(name, "UTC", "EUR");
        let bytes = new_company(&asked).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_holds(&bytes, &asked);
    }
}

/// A line break in a name never becomes a key of the file: it is refused,
/// or it stays inside the name.
#[test]
fn a_line_break_in_a_name_never_adds_a_key() {
    let asked = company(
        "Example\ndefault_model:\n  account: cloud\n  model: example-large",
        "UTC",
        "EUR",
    );
    match new_company(&asked) {
        Err(words) => assert!(!words.trim().is_empty()),
        Ok(bytes) => assert_holds(&bytes, &asked),
    }
}

#[test]
fn an_empty_name_or_an_unknown_timezone_or_currency_is_refused_in_words() {
    for (name, timezone, currency) in [
        ("", "UTC", "EUR"),
        ("   ", "UTC", "EUR"),
        ("Example", "", "EUR"),
        ("Example", "Mars/Olympus", "EUR"),
        ("Example", "UTC", ""),
        ("Example", "UTC", "euro"),
        ("Example", "UTC", "E1"),
    ] {
        let words = new_company(&company(name, timezone, currency))
            .expect_err(&format!("{name:?} {timezone:?} {currency:?}"));
        assert!(!words.trim().is_empty());
    }
}

/// Acceptance: the created file grants nothing, so a person's create needs
/// no confirmation, whatever its currency; it is a `create` entry.
#[test]
fn creating_a_new_company_is_not_widening() {
    for currency in ["EUR", "USD", "INR"] {
        let dir = tempfile::tempdir().unwrap();
        let bytes = new_company(&company("Example", "UTC", currency)).unwrap();
        let (writer, history) = open(dir.path());
        let found = writer.classify_create(&create(bytes.clone())).unwrap();
        assert!(found.is_empty(), "{currency}: {found:?}");
        let entry = writer.create(owner(), create(bytes.clone())).unwrap();
        assert_eq!(entry.kind, HistoryKind::Create);
        assert_eq!(entry.after, bytes, "it is written as it was made");
        assert_eq!(std::fs::read(dir.path().join(FILE)).unwrap(), bytes);
        assert_eq!(history.entries(None).unwrap().len(), 1);
    }
}

/// Acceptance: the same file with a grant in it is widening, and is not
/// written without its confirmation.
#[test]
fn creating_a_company_that_carries_a_grant_is_widening() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = new_company(&company("Example", "UTC", "EUR")).unwrap();
    bytes.extend_from_slice(b"default_model:\n  account: cloud\n  model: example-large\n");
    let (writer, history) = open(dir.path());
    let found = writer.classify_create(&create(bytes.clone())).unwrap();
    assert!(
        found
            .iter()
            .any(|w| w.kind.as_str() == "default_model_account"
                && w.subject == FILE
                && w.value == "cloud"),
        "{found:?}"
    );
    let refused = writer.create(owner(), create(bytes)).unwrap_err();
    assert!(matches!(refused, WriteError::Widening { .. }), "{refused}");
    assert!(!dir.path().join(FILE).exists());
    assert!(history.entries(None).unwrap().is_empty());
}
