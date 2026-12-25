//! The one way a test gets the real Keychain (story 5.26, DR-450; owner,
//! 2026-12-25): only with `CI=true`, so the commit gate never touches the
//! login Keychain, and only on a throwaway service of its own.
//! `rule_12_real_keychain.rs` scans for a test that goes another way.

/// The skip decision, on the value of `CI`: only `true` runs.
pub fn runs(ci: Option<&str>) -> bool {
    ci == Some("true")
}

/// A Keychain store on a fresh service `agentic-manager-test-<uuid>`.
/// Dropping it, on a panic too, deletes every entry the service holds.
#[cfg(target_os = "macos")]
pub struct Throwaway {
    service: String,
    store: Box<dyn am_domain::SecretStore>,
}

/// The store, or `None`, with the reason printed and no store built,
/// without `CI=true`.
#[cfg(target_os = "macos")]
pub fn throwaway() -> Option<Throwaway> {
    if !runs(std::env::var("CI").ok().as_deref()) {
        eprintln!("skipped: the real Keychain is used only with CI=true");
        return None;
    }
    let service = format!("agentic-manager-test-{}", uuid::Uuid::new_v4());
    let store = Box::new(am_secrets::KeychainStore::with_service(&service));
    Some(Throwaway { service, store })
}

#[cfg(target_os = "macos")]
impl Throwaway {
    pub fn store(&self) -> &dyn am_domain::SecretStore {
        self.store.as_ref()
    }

    /// The service, for `am_secrets::self_test`.
    #[allow(dead_code)] // not every test target that takes this file uses it
    pub fn service(&self) -> &str {
        &self.service
    }

    /// The test deleted all it made.
    pub fn assert_nothing_left(&self) {
        assert_eq!(self.store.list_names(), Ok(Vec::new()), "entries are left");
    }
}

#[cfg(target_os = "macos")]
impl Drop for Throwaway {
    fn drop(&mut self) {
        match self.store.list_names() {
            Ok(names) => {
                for name in names {
                    if let Err(e) = self.store.delete(&name) {
                        eprintln!("{name} was not deleted from {}: {e}", self.service);
                    }
                }
            }
            Err(e) => eprintln!("the entries of {} were not listed: {e}", self.service),
        }
    }
}
