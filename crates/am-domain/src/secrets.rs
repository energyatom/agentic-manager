//! Secrets port (AD-17). `SecretString` implements no Debug, Display,
//! Serialize or Clone; its value is opened with [`SecretString::expose_secret`]
//! only in the components AD-17 names (`cargo xtask check-deps` lists the
//! files, story 2.5). Every value made into one with [`SecretString::new`]
//! is registered with the redaction layer ([`crate::redaction`]); the one
//! value that is not, [`SecretString::derived`], is a fixed prefix and a
//! secret that is registered already (am-net's `Bearer <key>` header).
//!
//! **The `SecretStore` contract** (story 2.5, matrix row 24; AD-17, AD-32),
//! kept by every store (the Keychain adapter in am-secrets, am-testkit's
//! fake and every test double):
//! - a missing entry reads as `None`; [`SecretStore::exists`] answers
//!   whether an entry is there without ever reading its value;
//! - `set` is create-only: on an existing entry it answers
//!   [`SecretError::Exists`] and leaves the entry as it is (an entry is
//!   otherwise never overwritten; AD-15 *Change* deletes, then sets);
//! - [`SecretStore::list_names`] answers names only, never reading a value;
//! - deleting a missing entry is `Ok`;
//! - an empty account id, or one with whitespace at either end (the
//!   Keychain reads an empty attribute as a wildcard), is refused by every
//!   call with [`SecretError::Invalid`], and so is an empty value;
//! - no error's words hold a value.

/// A secret value. Deliberately has no `Debug`, `Display`, `Clone` or serde impls.
///
/// Story 2.5 (matrix row 22, AD-17): none of these compiles. Each block
/// fails only for the missing impl; `rule_12_secret_string.rs` holds the
/// same four checks as negative-impl probes.
///
/// ```compile_fail,E0277
/// let key = am_domain::SecretString::new("c25doctest-debug-canary".to_string());
/// let _ = format!("{:?}", key);
/// ```
///
/// ```compile_fail,E0277
/// let key = am_domain::SecretString::new("c25doctest-display-canary".to_string());
/// let _ = format!("{}", key);
/// let _ = key.to_string();
/// ```
///
/// ```compile_fail,E0599
/// let key = am_domain::SecretString::new("c25doctest-clone-canary".to_string());
/// let _copy = key.clone();
/// ```
///
/// ```compile_fail,E0277
/// fn stored<T: serde::Serialize>(_: &T) {}
/// let key = am_domain::SecretString::new("c25doctest-serialize-canary".to_string());
/// stored(&key);
/// ```
///
/// Story 2.5, review round 3, S2 (manager's triage, 2026-11-26):
/// `SecretString::derived` takes a fixed prefix and a secret that exists
/// already, never a raw key, so no caller can wrap text of its own as a
/// secret that is not registered (tester, 2026-11-26):
///
/// ```
/// let key = am_domain::SecretString::new("c25doctest-derived-key-0123456789".to_string());
/// let header = am_domain::SecretString::derived("Bearer ", &key);
/// drop(header);
/// ```
///
/// ```compile_fail
/// let _ = am_domain::SecretString::derived(String::from("c25doctest-derived-raw-0123456789"));
/// ```
///
/// ```compile_fail
/// let _ = am_domain::SecretString::derived("Bearer ", "c25doctest-derived-raw-0123456789");
/// ```
///
/// ```compile_fail
/// let raw = String::from("c25doctest-derived-raw-0123456789");
/// let _ = am_domain::SecretString::derived("Bearer ", raw);
/// ```
///
/// ```compile_fail
/// let key = am_domain::SecretString::new("c25doctest-derived-key-0123456789".to_string());
/// let prefix = String::from("Bearer ");
/// let _ = am_domain::SecretString::derived(&prefix, &key);
/// ```
pub struct SecretString(String);

impl SecretString {
    /// Wraps `value`, registering it with the redaction layer (16
    /// characters or more, `redaction::MIN_REGISTERED`), so every sink
    /// replaces it from now on.
    pub fn new(value: String) -> Self {
        crate::redaction::register(&value);
        SecretString(value)
    }
    /// A fixed `prefix` and `key` (am-net's `Bearer <key>` header value),
    /// not registered apart from `key`, which is: the registry then holds no
    /// second form whose pieces would let a probe tell `Bearer ` and a key's
    /// first characters from any other text (story 2.5, review round 2, R1).
    /// Only an existing secret goes in (review round 3, S2), and `cargo
    /// xtask check-deps` allows the call only in am-net.
    pub fn derived(prefix: &'static str, key: &SecretString) -> Self {
        SecretString(format!("{prefix}{}", key.0))
    }
    /// Opens the value. Called only in the files AD-17 allows (`cargo xtask
    /// check-deps`): am-net request building, the am-secrets stores, the
    /// Account commands' typed-key trim, stored-key check and masked last
    /// four, and am-testkit; never elsewhere in shipped code.
    pub fn expose_secret(&self) -> &str {
        &self.0
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        // Best effort without `unsafe` (owner Q8(a), 2026-11-25): overwrite
        // the buffer we own, and keep the optimiser from removing that store.
        // Copies outside it are not wiped (register row).
        let len = self.0.len();
        self.0.clear();
        self.0.extend(std::iter::repeat_n('\0', len));
        std::hint::black_box(&mut self.0);
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SecretError {
    #[error("the OS keychain is not supported on this platform yet")]
    NotSupported,
    #[error("keychain error: {0}")]
    Store(String),
    /// A `set` on an entry that already exists: refused, the entry as it was.
    #[error("the Keychain already holds this entry, and an entry is never overwritten")]
    Exists,
    /// An account id or value no store takes (never the value itself).
    #[error("not a Keychain entry this app makes: {0}")]
    Invalid(String),
}

/// Keys live under service `agentic-manager` and account `<account-id>`.
/// Every implementation keeps the contract in the module docs.
pub trait SecretStore: Send + Sync {
    /// Whether an entry exists for `account`, without reading its value.
    fn exists(&self, account: &str) -> Result<bool, SecretError>;
    fn get(&self, account: &str) -> Result<Option<SecretString>, SecretError>;
    /// Creates the entry; an existing one answers [`SecretError::Exists`].
    fn set(&self, account: &str, secret: SecretString) -> Result<(), SecretError>;
    fn delete(&self, account: &str) -> Result<(), SecretError>;
    /// The names of this service's entries, in no set order, without
    /// reading any value (story 4.53). Only `agentic accounts list` calls
    /// it (`cargo xtask check-deps`).
    fn list_names(&self) -> Result<Vec<String>, SecretError>;
}

/// The app's own entries that are no Account's, by the start of their name
/// (AD-17): a project's backup key (AD-32). A story that adds such an entry
/// adds it here, so `accounts list` never flags it as nobody's.
const APP_ENTRIES: [&str; 1] = ["backup-key:"];

/// Whether `name` is one of the app's own entries.
pub fn is_app_entry(name: &str) -> bool {
    APP_ENTRIES.iter().any(|own| name.starts_with(own))
}

/// The contract's id check, for every store: an empty account id, or one
/// with whitespace at either end, is [`SecretError::Invalid`].
pub fn check_account(account: &str) -> Result<(), SecretError> {
    if account.is_empty() {
        return Err(SecretError::Invalid("the account id is empty".into()));
    }
    if account.trim() != account {
        return Err(SecretError::Invalid(
            "the account id has whitespace at its start or end".into(),
        ));
    }
    Ok(())
}

/// The contract's check of a value to store: an empty one is
/// [`SecretError::Invalid`].
pub fn check_value(secret: &SecretString) -> Result<(), SecretError> {
    if secret.0.is_empty() {
        return Err(SecretError::Invalid("the value is empty".into()));
    }
    Ok(())
}
