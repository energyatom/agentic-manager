//! Story 4.17 (AD-15 *Record*, *Change*; DR-189, DR-312; part a), T6: the
//! user Accounts file's writer classifies every write. An Account added,
//! its provider or `base_url` changed (a path-only change included), and
//! its key state flipped either way are widening; the typed id stands in
//! for the confirm token only for that one Account. Written first.
#![forbid(unsafe_code)]

use std::sync::Arc;

use am_config::{
    ConfigCreate, ConfigWriter, KeyState, USER_ACCOUNTS_FILE, WriteError, accounts_file,
    add_account_edit, change_account_edit, new_accounts_file,
};
use am_domain::Actor;
use am_domain::widening::WideningConsent;
use am_testkit::InMemoryConfigHistory;

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn typed(id: &str) -> WideningConsent {
    WideningConsent::typed_account_ids([id.to_string()])
}

/// A user writer whose file holds the keyed Account `cloud`.
fn with_cloud() -> (tempfile::TempDir, ConfigWriter) {
    let dir = tempfile::tempdir().unwrap();
    let w = ConfigWriter::for_user_accounts(dir.path(), Arc::new(InMemoryConfigHistory::default()))
        .unwrap();
    let bytes = new_accounts_file("cloud", "anthropic", None, None, KeyState::Stored).unwrap();
    let create = ConfigCreate {
        file: USER_ACCOUNTS_FILE.into(),
        bytes,
        audit: Vec::new(),
    };
    // The first add is a widening too.
    let found = w.classify_create(&create).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind.as_str(), "account_added");
    assert_eq!(found[0].subject, "cloud");
    assert!(matches!(
        w.create(owner(), create.clone()).unwrap_err(),
        WriteError::Widening { .. }
    ));
    w.create_confirmed(owner(), create, &typed("cloud"))
        .unwrap();
    (dir, w)
}

#[test]
fn an_account_added_needs_its_own_typed_id() {
    let (dir, w) = with_cloud();
    let now = accounts_file(dir.path());
    let add = add_account_edit(&now, "oa", "openai", None, None, KeyState::Stored);
    let built_on = now.sha256.clone().unwrap();
    let err = w
        .apply_with_audit(owner(), add.clone(), &built_on, Vec::new())
        .unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
    let err = w
        .apply_with_audit_confirmed(owner(), add.clone(), &built_on, Vec::new(), &typed("cloud"))
        .unwrap_err();
    assert!(
        matches!(err, WriteError::Widening { .. }),
        "another Account's id: {err}"
    );
    w.apply_with_audit_confirmed(owner(), add, &built_on, Vec::new(), &typed("oa"))
        .unwrap();
}

#[test]
fn a_base_url_path_change_is_a_new_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    let w = ConfigWriter::for_user_accounts(dir.path(), Arc::new(InMemoryConfigHistory::default()))
        .unwrap();
    let bytes = new_accounts_file(
        "compat",
        "openai-compatible",
        None,
        Some("https://models.example.org/v1"),
        KeyState::Stored,
    )
    .unwrap();
    w.create_confirmed(
        owner(),
        ConfigCreate {
            file: USER_ACCOUNTS_FILE.into(),
            bytes,
            audit: Vec::new(),
        },
        &typed("compat"),
    )
    .unwrap();
    let now = accounts_file(dir.path());
    let change = change_account_edit(
        &now,
        "compat",
        "openai-compatible",
        Some("https://models.example.org/other/v1"),
        KeyState::Stored,
    )
    .unwrap();
    let found = w.classify_edit(&change).unwrap();
    assert!(
        found
            .iter()
            .any(|f| f.kind.as_str() == "account_moved" && f.subject == "compat"),
        "{found:?}"
    );
}

#[test]
fn a_key_state_flip_is_widening_both_ways() {
    let (dir, w) = with_cloud();
    let path = dir.path().join(USER_ACCOUNTS_FILE);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("secret_ref"), "{text}");
    // Keyed to keyless: the `secret_ref` line removed.
    let edit = am_config::ConfigEdit {
        file: USER_ACCOUNTS_FILE.into(),
        ops: vec![am_config::EditOp::Remove {
            path: vec!["accounts".into(), "0".into(), "secret_ref".into()],
        }],
        body: None,
    };
    let found = w.classify_edit(&edit).unwrap();
    assert!(
        found
            .iter()
            .any(|f| f.kind.as_str() == "account_key_state" && f.subject == "cloud"),
        "{found:?}"
    );
}
