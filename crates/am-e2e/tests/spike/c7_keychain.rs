//! Criterion 7: store, read and delete a key through `SecretStore` in the
//! macOS Keychain, with a canary value. Off macOS the store compiles and
//! answers "not supported on this platform yet".
//!
//! Story 5.26 (owner, 2026-12-25): the tests on the real Keychain run only
//! with `CI=true`, each on its own throwaway service that a guard empties
//! (`trust/support/real_keychain.rs`), never on the app's service
//! `agentic-manager`. Without it each prints why it was skipped and returns
//! before a store is built.
//!
//! Story 2.5 (matrix rows 24 and 25, owner Q4(a)): `set` is create-only, so
//! the spike's "overwrite keeps one entry" step is superseded by "a second
//! set is refused with `SecretError::Exists` and the value kept", and
//! `agentic spike c7`'s round trip runs inside am-secrets
//! (`am_secrets::self_test`), so am-app opens no Keychain value. Written
//! first (tester, 2026-11-25).

use am_domain::SecretError;
#[cfg(target_os = "macos")]
use am_domain::SecretString;
use am_secrets::SERVICE;

#[cfg(target_os = "macos")]
#[path = "../trust/support/real_keychain.rs"]
mod real_keychain;

#[test]
fn service_name_is_agentic_manager() {
    assert_eq!(SERVICE, "agentic-manager");
}

#[cfg(target_os = "macos")]
#[test]
fn keychain_store_read_delete_with_canary() {
    let Some(real) = real_keychain::throwaway() else {
        return;
    };
    let store = real.store();
    let account = format!(
        "spike-test-canary-{}-{}",
        std::process::id(),
        jiff::Timestamp::now().as_millisecond()
    );
    let canary = "am-canary-c7-3b9f1e";
    assert!(store.get(&account).unwrap().is_none());
    store
        .set(&account, SecretString::new(canary.into()))
        .unwrap();
    let got = store.get(&account).unwrap().expect("stored");
    assert_eq!(got.expose_secret(), canary);
    store.delete(&account).unwrap();
    assert!(store.get(&account).unwrap().is_none());
    // Deleting an absent key is not an error.
    store.delete(&account).unwrap();
    real.assert_nothing_left();
}

/// Story 2.5 (supersedes the spike's overwrite step): a second `set` on
/// an existing entry is refused with `SecretError::Exists`, and the entry
/// keeps its first value; the entry is deleted even when the test fails.
#[cfg(target_os = "macos")]
#[test]
fn a_second_set_is_refused_and_the_value_kept() {
    let Some(real) = real_keychain::throwaway() else {
        return;
    };
    let store = real.store();
    let account = format!(
        "spike-test-canary-{}-{}-second",
        std::process::id(),
        jiff::Timestamp::now().as_millisecond()
    );
    let canary = "am-canary-c7-5d2a8c";
    store
        .set(&account, SecretString::new(canary.into()))
        .unwrap();
    assert_eq!(
        store.set(&account, SecretString::new(format!("{canary}-2"))),
        Err(SecretError::Exists),
        "a set on an existing entry is refused"
    );
    assert_eq!(
        store.get(&account).unwrap().unwrap().expose_secret(),
        canary,
        "the entry keeps its first value"
    );
    store.delete(&account).unwrap();
    real.assert_nothing_left();
}

/// Story 2.5 (row 25): `agentic spike c7`'s round trip, inside am-secrets:
/// a fresh canary stored, read back and compared, a second set refused,
/// and the entry deleted, with no value returned to the caller.
#[cfg(target_os = "macos")]
#[test]
fn the_self_test_round_trips_a_fresh_canary() {
    let Some(real) = real_keychain::throwaway() else {
        return;
    };
    assert_eq!(am_secrets::self_test(real.service()), Ok(()));
    real.assert_nothing_left();
}

#[cfg(not(target_os = "macos"))]
#[test]
fn keychain_is_not_supported_off_macos() {
    use am_domain::SecretStore;
    let store = am_secrets::KeychainStore::new();
    assert_eq!(store.get("x").err(), Some(SecretError::NotSupported));
    assert_eq!(store.exists("x"), Err(SecretError::NotSupported));
    assert_eq!(
        am_secrets::self_test(SERVICE),
        Err(SecretError::NotSupported)
    );
    assert_eq!(
        SecretError::NotSupported.to_string(),
        "the OS keychain is not supported on this platform yet"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn not_supported_error_is_worded() {
    assert_eq!(
        SecretError::NotSupported.to_string(),
        "the OS keychain is not supported on this platform yet"
    );
}
