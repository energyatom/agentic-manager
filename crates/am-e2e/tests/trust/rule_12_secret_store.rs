//! RULE-12 trust test (story 2.5, AD-17, AD-32; matrix row 24): the
//! `SecretStore` port's contract, one suite run against every store.
//!
//! - A missing entry reads as `None`, and `exists` answers `false`.
//! - A `set` then a `get` round-trips the value, Unicode included, and
//!   `exists` answers `true` (it never returns the value).
//! - `set` is create-only: on an existing entry it answers
//!   `SecretError::Exists` and the entry keeps its value (AD-17: an entry
//!   is otherwise never overwritten; AD-32: the backup key is a set on the
//!   missing entry that never replaces).
//! - Deleting a missing entry is `Ok`; after a delete, `get` is `None`.
//! - Ids are isolated from each other.
//! - An empty or padded account id (the Keychain reads an empty attribute
//!   as a wildcard) is refused by every call with `SecretError::Invalid`,
//!   and so is an empty value; nothing is stored.
//! - No error's words hold a value.
//!
//! `FakeSecretStore` keeps it on every platform (the Linux job included);
//! `KeychainStore` keeps it on macOS under the separate service
//! `agentic-manager-test`, with account names made from the process id,
//! the time and a counter, and a guard that deletes every entry it may
//! have made, even on a panic. Off macOS every Keychain call answers
//! `NotSupported`. The real-Keychain half runs in `just check` on this Mac
//! and on the macOS CI runner (it reads only entries it created a moment
//! before, so no dialog is expected). The one exception is the Keychain's
//! `list_names` (story 4.53): it runs only with `CI=true`, under its own
//! throwaway service `agentic-manager-test-<uuid>`.
//!
//! Red before the story: `exists`, `SecretError::Exists` and
//! `SecretError::Invalid` do not exist, and `set` overwrites. Written
//! first (tester, 2026-11-25).
#![forbid(unsafe_code)]

use am_domain::{SecretError, SecretStore, SecretString};
use am_testkit::FakeSecretStore;

/// Test values only (never real keys).
const VALUE: &str = "c25contract-value-canary-0f1e2d3c";
const OTHER_VALUE: &str = "c25contract-other-canary-4b5a6978";
const UNICODE_VALUE: &str = "c25contract-ünïcødé-ключ-鍵-🔑-canary";

fn secret(value: &str) -> SecretString {
    SecretString::new(value.to_string())
}

/// The value `store` holds for `account`, for comparison only.
fn read(store: &dyn SecretStore, account: &str) -> Option<String> {
    store
        .get(account)
        .unwrap_or_else(|e| panic!("get {account}: {e}"))
        .map(|s| s.expose_secret().to_string())
}

/// No error's words or Debug text hold a value.
fn wordless(e: &SecretError, what: &str) {
    let text = format!("{e} {e:?}");
    for value in [VALUE, OTHER_VALUE, UNICODE_VALUE] {
        assert!(!text.contains(value), "{what}: the error holds a value");
    }
}

/// The contract, on `store`, with three fresh account ids it may use.
fn contract(store: &dyn SecretStore, ids: &[String; 3]) {
    let [a, b, c] = ids;

    // Missing.
    assert_eq!(read(store, a), None, "a missing entry reads as None");
    assert_eq!(store.exists(a), Ok(false), "a missing entry does not exist");

    // A round trip, Unicode included; exists without the value.
    store
        .set(a, secret(VALUE))
        .expect("a set on a missing entry");
    assert_eq!(store.exists(a), Ok(true));
    assert_eq!(read(store, a).as_deref(), Some(VALUE));
    store
        .set(b, secret(UNICODE_VALUE))
        .expect("a Unicode value is stored");
    assert_eq!(read(store, b).as_deref(), Some(UNICODE_VALUE));

    // Create-only: the second set is refused and the value kept.
    let refused = store
        .set(a, secret(OTHER_VALUE))
        .expect_err("a set on an existing entry is refused");
    assert_eq!(refused, SecretError::Exists, "{refused}");
    wordless(&refused, "Exists");
    assert_eq!(read(store, a).as_deref(), Some(VALUE), "the value is kept");

    // Ids are isolated.
    assert_eq!(read(store, c), None, "another id holds nothing");
    assert_eq!(store.exists(c), Ok(false));
    store.delete(b).expect("delete b");
    assert_eq!(read(store, b), None, "b is gone");
    assert_eq!(
        read(store, a).as_deref(),
        Some(VALUE),
        "a is untouched by b"
    );

    // Deletes.
    store.delete(c).expect("deleting a missing entry is Ok");
    store.delete(a).expect("delete a");
    assert_eq!(read(store, a), None, "delete then get is None");
    assert_eq!(store.exists(a), Ok(false));
    store
        .set(a, secret(OTHER_VALUE))
        .expect("a set after the delete");
    assert_eq!(read(store, a).as_deref(), Some(OTHER_VALUE));
    store.delete(a).expect("delete a again");

    // Empty or padded ids, and an empty value, are refused by every call.
    for bad in [
        "",
        " ",
        "\t",
        &format!(" {a}"),
        &format!("{a} "),
        &format!("{a}\n"),
    ] {
        let shown = format!("{bad:?}");
        let invalid = |r: Result<(), SecretError>, call: &str| match r {
            Err(e @ SecretError::Invalid(_)) => wordless(&e, call),
            other => panic!("{call} with the id {shown}: expected Invalid, got {other:?}"),
        };
        invalid(store.set(bad, secret(VALUE)), "set");
        invalid(store.get(bad).map(|_| ()), "get");
        invalid(store.exists(bad).map(|_| ()), "exists");
        invalid(store.delete(bad), "delete");
    }
    assert_eq!(read(store, a), None, "nothing was stored under a padded id");
    match store.set(c, secret("")) {
        Err(e @ SecretError::Invalid(_)) => wordless(&e, "empty value"),
        other => panic!("an empty value: expected Invalid, got {other:?}"),
    }
    assert_eq!(store.exists(c), Ok(false), "no entry for an empty value");
}

/// Row 24, every platform: am-testkit's `FakeSecretStore` keeps the
/// contract, as the Keychain does, so no test passes on the fake that the
/// real store would fail.
#[test]
fn the_fake_store_keeps_the_port_contract() {
    let store = FakeSecretStore::new();
    contract(
        store.as_ref(),
        &[
            "contract-a".into(),
            "contract-b".into(),
            "contract-c".into(),
        ],
    );
}

/// Row 24, macOS: the Keychain store keeps the same contract under the
/// service `agentic-manager-test`, never `agentic-manager`.
#[cfg(target_os = "macos")]
#[test]
fn the_keychain_store_keeps_the_port_contract() {
    let store = am_secrets::KeychainStore::with_service("agentic-manager-test");
    let ids = [unique("a"), unique("b"), unique("c")];
    let _cleanup = Cleanup {
        store: &store,
        ids: ids.to_vec(),
    };
    contract(&store, &ids);
}

/// Story 4.48: a key replacement on `store`, as `accounts change` makes it:
/// one delete, then one set, with nothing read in between; the entry then
/// holds the new value only, and a second replacement works the same.
fn replaced(store: &dyn SecretStore, id: &str) {
    store.set(id, secret(VALUE)).expect("the old key");
    for new in [OTHER_VALUE, UNICODE_VALUE] {
        store.delete(id).expect("delete the old key");
        store.set(id, secret(new)).expect("set the new key");
        assert!(read(store, id).as_deref() == Some(new), "the new key only");
    }
    store.delete(id).expect("delete the entry");
    assert_eq!(store.exists(id), Ok(false));
}

#[test]
fn the_fake_store_replaces_a_key_by_delete_then_set() {
    replaced(FakeSecretStore::new().as_ref(), "contract-replaced");
}

/// The same on the real Keychain, on a test entry of the service
/// `agentic-manager-test`.
#[cfg(target_os = "macos")]
#[test]
fn the_keychain_store_replaces_a_key_by_delete_then_set() {
    let store = am_secrets::KeychainStore::with_service("agentic-manager-test");
    let id = unique("replaced");
    let _cleanup = Cleanup {
        store: &store,
        ids: vec![id.clone()],
    };
    replaced(&store, &id);
}

/// Story 4.52: a removal on `store`, as `accounts remove` makes it: `exists`
/// then `delete`, the value never read; the same again with the entry
/// missing. Another entry stays.
fn removed(store: &dyn SecretStore, id: &str, other: &str) {
    store.set(id, secret(VALUE)).expect("the key");
    store.set(other, secret(OTHER_VALUE)).expect("another key");
    assert_eq!(store.exists(id), Ok(true));
    store.delete(id).expect("delete the entry");
    assert_eq!(store.exists(id), Ok(false));
    store.delete(id).expect("a missing entry is no error");
    assert_eq!(store.exists(id), Ok(false));
    assert_eq!(store.exists(other), Ok(true), "another entry stays");
    store.delete(other).expect("delete the other");
}

#[test]
fn the_fake_store_removes_a_key_by_exists_then_delete() {
    removed(
        FakeSecretStore::new().as_ref(),
        "contract-removed",
        "contract-stays",
    );
}

/// The same on the real Keychain, on test entries of the service
/// `agentic-manager-test`.
#[cfg(target_os = "macos")]
#[test]
fn the_keychain_store_removes_a_key_by_exists_then_delete() {
    let store = am_secrets::KeychainStore::with_service("agentic-manager-test");
    let ids = [unique("removed"), unique("stays")];
    let _cleanup = Cleanup {
        store: &store,
        ids: ids.to_vec(),
    };
    removed(&store, &ids[0], &ids[1]);
}

/// Story 4.53: `list_names` gives the names of the entries, each once and
/// exactly as stored, until they are deleted, and no value. `store` must
/// hold no entry at the start.
fn listed(store: &dyn SecretStore, a: &str, b: &str) {
    let names = || {
        let mut names = store.list_names().expect("the names");
        names.sort();
        for name in &names {
            for value in [VALUE, OTHER_VALUE] {
                assert!(!name.contains(value), "a listed name holds a value");
            }
        }
        names
    };
    assert_eq!(names(), Vec::<String>::new(), "an empty store");
    store.set(a, secret(VALUE)).expect("one key");
    assert_eq!(names(), vec![a]);
    store.set(b, secret(OTHER_VALUE)).expect("another");
    assert_eq!(names(), vec![a, b]);
    store.delete(a).expect("delete one");
    assert_eq!(names(), vec![b]);
    store.delete(b).expect("delete the other");
    assert_eq!(names(), Vec::<String>::new(), "nothing is left");
}

#[test]
fn the_fake_store_lists_its_names() {
    listed(FakeSecretStore::new().as_ref(), "listed-a", "listed-b");
}

/// The same on the real Keychain, in CI only (owner, 2026-12-24): without
/// `CI=true` it returns before it builds a store. Its service is a fresh
/// throwaway name, never `agentic-manager`, so it lists only what it made.
#[cfg(target_os = "macos")]
#[test]
fn the_keychain_store_lists_its_names_in_ci() {
    if std::env::var("CI").as_deref() != Ok("true") {
        eprintln!("skipped: the Keychain's list_names is tested only with CI=true");
        return;
    }
    let service = format!("agentic-manager-test-{}", uuid::Uuid::new_v4());
    let store = am_secrets::KeychainStore::with_service(&service);
    let ids = [unique("listed-a"), unique("listed-b")];
    let _cleanup = Cleanup {
        store: &store,
        ids: ids.to_vec(),
    };
    listed(&store, &ids[0], &ids[1]);
}

/// Row 24, off macOS: every call of the Keychain store, `exists`
/// included, answers "not supported on this platform yet".
#[cfg(not(target_os = "macos"))]
#[test]
fn every_keychain_call_is_not_supported_off_macos() {
    let store = am_secrets::KeychainStore::with_service("agentic-manager-test");
    assert_eq!(store.exists("x"), Err(SecretError::NotSupported));
    assert_eq!(store.get("x").err(), Some(SecretError::NotSupported));
    assert_eq!(
        store.set("x", secret(VALUE)),
        Err(SecretError::NotSupported)
    );
    assert_eq!(store.delete("x"), Err(SecretError::NotSupported));
    assert_eq!(store.list_names(), Err(SecretError::NotSupported));
    assert_eq!(
        SecretError::NotSupported.to_string(),
        "the OS keychain is not supported on this platform yet"
    );
}

/// An account name no other run uses: the process id, the time and a
/// counter.
#[cfg(target_os = "macos")]
fn unique(tag: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "rule12-contract-{tag}-{}-{}-{}",
        std::process::id(),
        jiff::Timestamp::now().as_millisecond(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

/// Deletes every entry the test may have made, even when it panics.
#[cfg(target_os = "macos")]
struct Cleanup<'a> {
    store: &'a dyn SecretStore,
    ids: Vec<String>,
}

#[cfg(target_os = "macos")]
impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        for id in &self.ids {
            let _ = self.store.delete(id);
        }
    }
}
