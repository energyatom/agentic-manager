//! This Mac's user Accounts file (story 2.12; AD-15, AD-16, AD-17):
//! `<app data dir>/accounts.yaml`, the one list of Accounts every project on
//! this Mac names by id. Only this crate reads and writes it.
//!
//! - [`load`] is its only reader: the findings (each naming the file it was
//!   loaded from, with its line) and the [`UserAccounts`] list. Entries are
//!   `id`, `provider`, `name`, `description`, `base_url` and `secret_ref`,
//!   never a key; ids are kebab-case and unique, the reserved local ids are
//!   refused, and `secret_ref`, when present, must equal the id. Story 2.3's
//!   provider and `base_url` rules apply unchanged. A missing file is an
//!   empty list with no finding (the first add on a Mac).
//! - `local_windows` (epic 4 story 20; AD-31 as amended 2026-12-04, owner):
//!   a separate top-level map, not an Account entry, so AD-17's refusal of
//!   a reserved id as an entry is unchanged. Its one key is `local-ollama`
//!   (review round 2, owner 2026-12-04; `local-lmstudio` is refused, as its
//!   window is set in LM Studio itself), its value a whole number of
//!   tokens; it sets the window a model that is not loaded is loaded at
//!   (capped at the model's maximum when read).
//!   Not privilege-widening (AD-15; for story 4.17's exhaustive match;
//!   owner, 2026-12-04): it sizes a local model's context, adding no host,
//!   tool, spend ceiling or file access.
//! - `call_timeouts` (epic 4 story 25; AD-19 *Per-call limit*, AD-31 *Call
//!   time limits*): a second top-level map, of local Accounts only (the two
//!   built-in ids, or a listed keyless `openai-compatible` Account at
//!   `http://127.0.0.1:<port>`), each to a call limit from 30 seconds to 60
//!   minutes; without an entry a local Account has [`LOCAL_CALL_LIMIT`].
//!   Not privilege-widening (AD-15; for story 4.17's exhaustive match): it
//!   sets how long this Mac waits for its own model server, adding no host,
//!   tool, spend ceiling or file access.
//! - [`key_ref`] is the one predicate every key reader uses: the Keychain
//!   entry an Account's key is read from, which is only ever its own id,
//!   and only when `secret_ref` names it; [`key_state`] says whether the
//!   entry has the line at all (story 2.10: an entry without it is keyless).
//! - The writer of the file is [`crate::ConfigWriter::for_user_accounts`].

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use crate::finding::{Finding, Report};
use crate::{Account, checks, kinds};

/// The user Accounts file's name in the app data dir.
pub const USER_ACCOUNTS_FILE: &str = "accounts.yaml";

/// The per-project Accounts file of stories 2.1 and 2.3: an Error in a
/// project, never read as Accounts (AD-17).
pub const LEGACY_ACCOUNTS_FILE: &str = "models/accounts.yaml";

/// A local Account's call limit when `call_timeouts` sets none (story 4.25).
pub const LOCAL_CALL_LIMIT: Duration = Duration::from_secs(600);

/// Whether an Account entry stays on this Mac with no key: an
/// `openai-compatible` endpoint at `http://127.0.0.1:<port>`. One with a key
/// is not local.
pub(crate) fn local_entry(provider: &str, base_url: Option<&str>, key: KeyState) -> bool {
    // Story 4.43 (DR-274): a keyless `ollama` server at
    // `http://127.0.0.1:<port>` is one too, so its `call_timeouts` line and
    // the local call limit apply.
    key == KeyState::None
        && (provider == "openai-compatible" || provider == "ollama")
        && base_url.is_some_and(|u| crate::compatible_base_url(u).is_ok_and(|u| u.loopback))
}

/// Whether `id` is a local Account (story 4.25): a built-in local id, or a
/// local entry of `accounts`.
pub(crate) fn is_local(accounts: &[Account], id: &str) -> bool {
    crate::refs::RESERVED_ACCOUNTS.contains(&id)
        || accounts
            .iter()
            .find(|a| a.id == id)
            .is_some_and(|a| local_entry(&a.provider, a.base_url.as_deref(), key_state(a)))
}

/// The Accounts of this Mac, in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserAccounts {
    accounts: Vec<Account>,
    /// `local_windows`: `local-ollama` to its window, in
    /// tokens (story 4.20).
    local_windows: BTreeMap<String, u32>,
    /// `call_timeouts`: a local Account to its call limit (story 4.25).
    call_timeouts: BTreeMap<String, Duration>,
}

impl UserAccounts {
    /// The list holding `accounts`.
    pub fn new(accounts: Vec<Account>) -> UserAccounts {
        UserAccounts {
            accounts,
            local_windows: BTreeMap::new(),
            call_timeouts: BTreeMap::new(),
        }
    }

    /// The window `local_windows` sets for the built-in local Account `id`
    /// (story 4.20), if any.
    pub fn local_window(&self, id: &str) -> Option<u32> {
        self.local_windows.get(id).copied()
    }

    /// The longest one model call on the local Account `id` may take
    /// (story 4.25): what `call_timeouts` sets, or [`LOCAL_CALL_LIMIT`];
    /// `None` when `id` is not a local Account.
    pub fn call_limit(&self, id: &str) -> Option<Duration> {
        is_local(&self.accounts, id).then(|| {
            self.call_timeouts
                .get(id)
                .copied()
                .unwrap_or(LOCAL_CALL_LIMIT)
        })
    }

    /// Every local Account, the built-in two included, with its call limit.
    pub fn call_limits(&self) -> BTreeMap<String, Duration> {
        crate::refs::RESERVED_ACCOUNTS
            .iter()
            .map(|id| id.to_string())
            .chain(self.ids())
            .filter_map(|id| self.call_limit(&id).map(|limit| (id, limit)))
            .collect()
    }

    /// Every Account's id, in file order.
    pub fn ids(&self) -> Vec<String> {
        self.accounts.iter().map(|a| a.id.clone()).collect()
    }

    /// The Account with this id (the first, should the file hold two).
    pub fn get(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    /// Every Account, in file order.
    pub fn accounts(&self) -> &[Account] {
        &self.accounts
    }

    pub fn is_empty(&self) -> bool {
        self.accounts.is_empty()
    }
}

/// Whether an Account's entry names a Keychain entry (story 2.10, AD-15
/// *Keyless loopback Account*): `Stored` when it has a `secret_ref` line,
/// `None` (keyless) when it has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    Stored,
    None,
}

impl KeyState {
    /// The state as an `account_added` or `account_changed` record names
    /// it in its `key` field: `stored` or `none`.
    pub fn recorded(self) -> &'static str {
        match self {
            KeyState::Stored => "stored",
            KeyState::None => "none",
        }
    }
}

/// The key state of `account`'s entry: the presence of its `secret_ref`
/// line, whatever it names (the loader refuses a line naming another
/// entry).
pub fn key_state(account: &Account) -> KeyState {
    match account.secret_ref {
        Some(_) => KeyState::Stored,
        None => KeyState::None,
    }
}

/// The Keychain entry the key of `account` is read from: its own id, and
/// only when its `secret_ref` names it. An Account with no `secret_ref` is
/// keyless (story 2.10) and one whose `secret_ref` names anything else has
/// none, so no key reader ever reads another entry (AD-17).
pub fn key_ref(account: &Account) -> Option<&str> {
    match &account.secret_ref {
        Some(entry) if *entry == account.id => Some(account.id.as_str()),
        _ => None,
    }
}

/// What [`load`] read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadedAccounts {
    /// Every problem, sorted by line; each names the file as it was given.
    pub findings: Vec<Finding>,
    /// The Accounts the file declares with an id and a known provider, also
    /// those whose entry has an error (the caller checks the entry).
    pub accounts: UserAccounts,
}

/// Reads and checks the user Accounts file at `path`. A missing file is an
/// empty list with no finding.
pub fn load(path: &Path) -> LoadedAccounts {
    let label = path.display().to_string();
    match std::fs::read(path) {
        Ok(bytes) => load_bytes(&label, &bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => LoadedAccounts::default(),
        Err(e) => {
            let mut rep = Report::new(&label);
            rep.error(
                1,
                format!("cannot read the file: {e}"),
                "check that the file exists and can be read",
            );
            LoadedAccounts {
                findings: rep.findings,
                accounts: UserAccounts::default(),
            }
        }
    }
}

/// [`load`] on the file's bytes; `label` names the file in the findings.
pub fn load_bytes(label: &str, bytes: &[u8]) -> LoadedAccounts {
    let mut rep = Report::new(label);
    let mut accounts = Vec::new();
    let mut local_windows = BTreeMap::new();
    let mut call_timeouts = BTreeMap::new();
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            if let Some(node) = kinds::yaml(&mut rep, text, 0) {
                accounts = kinds::accounts(&mut rep, &node);
                local_windows = kinds::local_windows(&mut rep, &node);
                call_timeouts = kinds::call_timeouts(&mut rep, &node, &accounts);
            }
        }
        Err(_) => rep.error(1, "the file is not UTF-8 text", "save the file as UTF-8"),
    }
    let mut findings = rep.findings;
    if let Ok(text) = std::str::from_utf8(bytes) {
        hide_values(&mut findings, text, &valid_ids(&accounts));
    }
    findings
        .sort_by(|a, b| (a.line, a.severity, &a.message).cmp(&(b.line, b.severity, &b.message)));
    findings.dedup();
    LoadedAccounts {
        findings,
        accounts: UserAccounts {
            accounts,
            local_windows,
            call_timeouts,
        },
    }
}

/// The one guard on every word the app shows about the user Accounts file
/// (the loader's findings, the entry errors and the `problem` of
/// [`crate::accounts_file`], AD-17): a value from the file is never
/// repeated, so a key pasted anywhere in it (quoted or not, in a key, a
/// host, a block scalar, a parse error) is never printed or audited. Every
/// maximal fragment of 6 or more characters (split on whitespace, quotes
/// and punctuation other than `-` and `_`) that occurs in the file's text,
/// compared ignoring case, is replaced by a fixed placeholder, unless it is
/// a schema field name, a known provider name, a reserved id, a fixed word
/// of the app's own messages, or the id of an entry that loaded as a valid
/// Account (`valid_ids`, parsed, never read from raw lines).
pub(crate) fn hide_text(words: &str, text: &str, valid_ids: &[String]) -> String {
    const HIDDEN: &str = "<value hidden>";
    let file = text.to_lowercase();
    let kept = |fragment: &str| -> bool {
        let lower = fragment.to_lowercase();
        SCHEMA_FIELDS.contains(&lower.as_str())
            || FIXED_WORDS.contains(&lower.as_str())
            || am_domain::capability::account_providers().contains(&lower)
            || crate::refs::RESERVED_ACCOUNTS.contains(&lower.as_str())
            || valid_ids.iter().any(|id| *id == fragment)
    };
    let part = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    let mut out = String::with_capacity(words.len());
    let mut fragment = String::new();
    let flush = |fragment: &mut String, out: &mut String| {
        if fragment.chars().count() >= 6
            && file.contains(&fragment.to_lowercase())
            && !kept(fragment)
        {
            out.push_str(HIDDEN);
        } else {
            out.push_str(fragment);
        }
        fragment.clear();
    };
    for c in words.chars() {
        if part(c) {
            fragment.push(c);
        } else {
            flush(&mut fragment, &mut out);
            out.push(c);
        }
    }
    flush(&mut fragment, &mut out);
    out
}

/// [`hide_text`] over every finding's message and fix.
pub(crate) fn hide_values(findings: &mut [Finding], text: &str, valid_ids: &[String]) {
    for f in findings.iter_mut() {
        f.message = hide_text(&f.message, text, valid_ids);
        f.fix = hide_text(&f.fix, text, valid_ids);
    }
}

/// The ids of the parsed entries that are valid Accounts: kebab-case, not
/// shaped like a key.
pub(crate) fn valid_ids(accounts: &[Account]) -> Vec<String> {
    accounts
        .iter()
        .map(|a| a.id.clone())
        .filter(|id| checks::is_kebab(id) && !checks::has_secret_prefix(id))
        .collect()
}

/// The field names of the user Accounts file.
const SCHEMA_FIELDS: &[&str] = &[
    "schema_version",
    "accounts",
    "account",
    "id",
    "provider",
    "name",
    "description",
    "base_url",
    "secret_ref",
    "local_windows",
    "call_timeouts",
];

/// Words of the app's own messages that a file may also hold.
/// Story 4.20, review round 2: `window` and `studio` are in the file as
/// part of `local_windows` and `local-lmstudio`, and in the words that
/// refuse an LM Studio window.
/// Story 4.25: `seconds` and `minutes` for the call limit's words.
const FIXED_WORDS: &[&str] = &["localhost", "window", "studio", "seconds", "minutes"];
