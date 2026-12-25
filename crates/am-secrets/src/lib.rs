//! `am-secrets`: the `SecretStore` adapter (AD-17, AD-47).
//!
//! v1 has one store, the macOS Keychain (keyring-core + the Apple native
//! store, the keyring 4 family). Keys live under service `agentic-manager`
//! and account `<account-id>`. On other platforms the store compiles and
//! answers "not supported on this platform yet".
//!
//! Story 2.5 (matrix rows 24 and 25, owner Q4(a)): the store keeps the
//! `SecretStore` contract (`am_domain::secrets`): `exists` and `list_names`
//! are attribute-only Keychain searches that never load a value, `set` is
//! create-only (an existing entry answers `SecretError::Exists`; a check,
//! then the set, so another process of the same user can slip in between,
//! AD-13, register row), and an empty or padded account id or an empty
//! value is refused before the Keychain is asked. [`self_test`] is the
//! spike's c7 round trip (`agentic spike c7`), kept here so the app opens
//! no Keychain value outside this crate.
#![forbid(unsafe_code)]

pub use am_domain::{SecretError, SecretStore, SecretString};

/// The keychain service every key is stored under.
pub const SERVICE: &str = "agentic-manager";

/// The OS keychain store.
pub struct KeychainStore {
    service: String,
}

impl KeychainStore {
    pub fn new() -> Self {
        KeychainStore {
            service: SERVICE.to_string(),
        }
    }

    /// A store under another service name, in the same (login) Keychain.
    /// Tests use it only with `CI=true`, so never in the commit gate, each
    /// on its own service `agentic-manager-test-<uuid>` (story 5.26).
    pub fn with_service(service: &str) -> Self {
        KeychainStore {
            service: service.to_string(),
        }
    }
}

impl Default for KeychainStore {
    fn default() -> Self {
        KeychainStore::new()
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use am_domain::{check_account, check_value};
    use keyring_core::api::CredentialStoreApi;

    fn store() -> Result<std::sync::Arc<apple_native_keyring_store::keychain::Store>, SecretError> {
        apple_native_keyring_store::keychain::Store::new()
            .map_err(|e| SecretError::Store(e.to_string()))
    }

    fn entry(service: &str, account: &str) -> Result<keyring_core::Entry, SecretError> {
        check_account(account)?;
        store()?
            .build(service, account, None)
            .map_err(|e| SecretError::Store(e.to_string()))
    }

    impl SecretStore for KeychainStore {
        fn exists(&self, account: &str) -> Result<bool, SecretError> {
            check_account(account)?;
            // A search on the service and account attributes, loading only
            // attributes, never the value (no Keychain dialog asks for it).
            let spec = std::collections::HashMap::from([
                ("service", self.service.as_str()),
                ("user", account),
            ]);
            store()?
                .search(&spec)
                .map(|found| !found.is_empty())
                .map_err(|e| SecretError::Store(e.to_string()))
        }
        fn get(&self, account: &str) -> Result<Option<SecretString>, SecretError> {
            match entry(&self.service, account)?.get_password() {
                Ok(v) => Ok(Some(SecretString::new(v))),
                Err(keyring_core::Error::NoEntry) => Ok(None),
                Err(e) => Err(SecretError::Store(e.to_string())),
            }
        }
        fn set(&self, account: &str, secret: SecretString) -> Result<(), SecretError> {
            let entry = entry(&self.service, account)?;
            check_value(&secret)?;
            if self.exists(account)? {
                return Err(SecretError::Exists);
            }
            entry
                .set_password(secret.expose_secret())
                .map_err(|e| SecretError::Store(e.to_string()))
        }
        fn delete(&self, account: &str) -> Result<(), SecretError> {
            match entry(&self.service, account)?.delete_credential() {
                Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
                Err(e) => Err(SecretError::Store(e.to_string())),
            }
        }
        fn list_names(&self) -> Result<Vec<String>, SecretError> {
            // The search `exists` makes, without the account: attributes
            // only, never a value.
            let spec = std::collections::HashMap::from([("service", self.service.as_str())]);
            let found = store()?
                .search(&spec)
                .map_err(|e| SecretError::Store(e.to_string()))?;
            Ok(found
                .iter()
                .filter_map(keyring_core::Entry::get_specifiers)
                .filter(|(service, _)| *service == self.service)
                .map(|(_, name)| name)
                .collect())
        }
    }

    /// The spike's c7 round trip under `service` (story 2.5, row 25).
    pub fn self_test(service: &str) -> Result<(), SecretError> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let account = format!(
            "spike-canary-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        );
        let canary = format!("am-canary-c7-{nanos:x}");
        let store = KeychainStore::with_service(service);
        let steps = || -> Result<(), SecretError> {
            store.set(&account, SecretString::new(canary.clone()))?;
            let got = store.get(&account)?;
            if got.as_ref().map(|s| s.expose_secret()) != Some(canary.as_str()) {
                return Err(SecretError::Store("read back a different value".into()));
            }
            if store.set(&account, SecretString::new(format!("{canary}-2")))
                != Err(SecretError::Exists)
            {
                return Err(SecretError::Store(
                    "a second set was not refused as an existing entry".into(),
                ));
            }
            if store.get(&account)?.map(|s| s.expose_secret() == canary) != Some(true) {
                return Err(SecretError::Store(
                    "the entry changed after a refused set".into(),
                ));
            }
            store.delete(&account)?;
            if store.exists(&account)? || store.get(&account)?.is_some() {
                return Err(SecretError::Store("still present after delete".into()));
            }
            Ok(())
        };
        let outcome = steps();
        // The canary entry never outlives the test, whatever happened.
        let _ = store.delete(&account);
        outcome
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;

    impl SecretStore for KeychainStore {
        fn exists(&self, _account: &str) -> Result<bool, SecretError> {
            Err(SecretError::NotSupported)
        }
        fn get(&self, _account: &str) -> Result<Option<SecretString>, SecretError> {
            Err(SecretError::NotSupported)
        }
        fn set(&self, _account: &str, _secret: SecretString) -> Result<(), SecretError> {
            Err(SecretError::NotSupported)
        }
        fn delete(&self, _account: &str) -> Result<(), SecretError> {
            Err(SecretError::NotSupported)
        }
        fn list_names(&self) -> Result<Vec<String>, SecretError> {
            Err(SecretError::NotSupported)
        }
    }

    pub fn self_test(_service: &str) -> Result<(), SecretError> {
        Err(SecretError::NotSupported)
    }
}

/// `agentic spike c7` (story 2.5, row 25): a fresh canary stored under
/// `service` (the command passes [`SERVICE`]), read back and compared, a
/// second set refused as an existing entry, then deleted, all inside this
/// crate, so no value reaches the caller; the entry is deleted whatever
/// happens. Off macOS it answers `NotSupported`.
pub fn self_test(service: &str) -> Result<(), SecretError> {
    imp::self_test(service)
}
