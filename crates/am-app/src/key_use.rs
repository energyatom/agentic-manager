//! AD-15 *Key use* (story 2.12): the one check before any key of a
//! user-level Account is read. `agentic accounts test` and the egress
//! directory ([`crate::egress::ProjectDirectory`]) both call it, so every
//! path that sends a key gets it.
//!
//! The check is read-only (a user-store reader, no lock) and runs over the
//! exact bytes the endpoint is taken from:
//!
//! 1. the app data dir is owner-only and the user store is this Mac's (not a
//!    project's, not a newer app's);
//! 2. the Account is in the user Accounts file, its entry has no error, it
//!    is a model Account with an endpoint an add accepts,
//!    and its key is read only from the entry named by its own id
//!    (`am_config::key_ref`; story 2.10: an entry with no `secret_ref` is
//!    keyless, `am_config::key_state`);
//! 3. those bytes hash to the after-hash of the file's latest History entry
//!    in the user store;
//! 4. the Account's latest confirmation record (`account_added`, or
//!    `account_changed` from story 14), with no `account_removed` after it,
//!    written by the owner with an intent of the user file, names the same
//!    provider, scheme, host, port and key state (story 2.10: a record with
//!    `key: stored` needs `secret_ref: <id>` in the entry, one with `key:
//!    none` needs no `secret_ref`, at `http://127.0.0.1:<port>` only; any
//!    other pairing refuses). An Account whose latest
//!    record is `account_listed` (story 2.13: listed unconfirmed by a
//!    migrate) is refused naming the card's *Confirm…* (story 5.5b),
//!    one whose key replacement did not finish (story 4.48) naming
//!    `agentic accounts change <id> --new-key`, and one whose removal did
//!    not finish (story 4.52) naming the Account card (story 5.5a).
//!
//! A hash that fails while another process holds `user.lock`, or after
//! which the file or its History moved (a write that finished between the
//! read and the lock probe, DR-357), or that
//! equals a pending intent's new hash, is a write in flight: the check waits
//! for the lock (bounded) and runs once more. After the key is read and
//! before it is sent, the caller compares [`stamp`] with the one the check
//! gave; a record that moved meanwhile drops the key unsent and the check
//! runs again. Any failure reads no key and says in words what to do.

use std::collections::BTreeSet;
use std::time::Instant;

use am_config::{Account, KeyState, USER_ACCOUNTS_FILE};
use am_domain::Actor;
use am_store::ConfigNote;

use crate::accounts::{self, AccountEndpoint};
use crate::runtime::Places;
use crate::user::{LOCK_WAIT, Standing};

/// Where a person adds, changes, confirms or removes an Account (stories
/// 5.5a and 5.5b), as every refusal names it.
pub(crate) const CARD: &str = "the Account card in Models & Costs";
/// Story 5.5b: the card's button that confirms an Account on this Mac.
pub(crate) const CONFIRM: &str = "Confirm…";
/// Story 5.5b: the page's button that moves a project's old Accounts file to
/// this Mac's Accounts.
pub(crate) const MIGRATE: &str = "Migrate…";

/// Why a key may not be read for an Account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The app data dir, the user store or the file cannot be used (loose
    /// permissions, a project's store at `user.db`, a newer store, a file
    /// that is not YAML).
    Store(String),
    /// The user list holds no Account with that id.
    NoAccount,
    /// Its entry in the file has an error (each `line N: message`).
    Entry(Vec<String>),
    /// Not a model Account (its provider).
    NotModel(String),
    /// Its endpoint is not one `add` accepts (why).
    Endpoint(String),
    /// `secret_ref` names another Keychain entry.
    SecretRef(String),
    /// Not confirmed by the owner for what the file holds (why).
    NotConfirmed(String),
    /// The file holds the bytes of a write that was interrupted (its
    /// History entry not recorded yet) and no process is finishing it.
    Interrupted,
    /// Listed unconfirmed by a migrate (story 2.13, an `account_listed`
    /// record with no confirmation after it): no key is used until the
    /// card's *Confirm…* confirms it.
    Unconfirmed,
    /// Story 4.48: `change <id> --new-key` ended its confirmation and did
    /// not finish: no key is used until that command runs again.
    KeyNotReplaced,
    /// Story 4.52: `remove <id>` ended its confirmation and did not finish:
    /// no key is used until it runs again, or until the command given here,
    /// when there is one, confirms the Account again instead.
    RemovalUnfinished(Option<String>),
    /// Story 2.10: confirmed with a key, but its entry has no `secret_ref`.
    KeyedWithoutLine,
    /// Story 2.10: confirmed with no key, but its entry has a `secret_ref`.
    KeylessWithLine,
}

impl Refused {
    /// The refusal in words, for a caller with no wording of its own.
    pub fn words(&self, id: &str) -> String {
        match self {
            Refused::Store(why) => why.clone(),
            Refused::NoAccount => no_account_words(id),
            Refused::Entry(errors) => format!(
                "its entry in {USER_ACCOUNTS_FILE} has an error ({}); `agentic validate` names the line and the fix",
                errors.join("; ")
            ),
            Refused::NotModel(provider) => format!(
                "a {provider} Account is not a model Account, and only model Accounts are called in this version"
            ),
            Refused::Endpoint(why) => why.clone(),
            Refused::SecretRef(_) => "its `secret_ref` names another Keychain entry; a key is only ever read from the entry named by the Account's own id".to_string(),
            Refused::NotConfirmed(why) => {
                format!(
                    "it is not confirmed on this Mac ({why}); confirm it with {}",
                    confirm_on_card(id)
                )
            }
            Refused::Interrupted => interrupted_words(),
            Refused::Unconfirmed => unconfirmed_words(id),
            Refused::KeyNotReplaced => key_not_replaced_words(id),
            Refused::RemovalUnfinished(instead) => {
                removal_unfinished_words(id, instead.as_deref())
            }
            Refused::KeyedWithoutLine => keyed_without_line_words(id),
            Refused::KeylessWithLine => keyless_with_line_words(id),
        }
    }
}

/// Story 2.10 (matrix row 14; review K1): an Account confirmed with a key
/// whose entry lost its `secret_ref`. `change` repairs it (an address
/// change keeps the confirmed key state); a hand edit would be refused as
/// an outside change, so none is offered.
pub fn keyed_without_line_words(id: &str) -> String {
    format!(
        "it was confirmed with a key, but its entry in {USER_ACCOUNTS_FILE} has no `secret_ref`, so no key is read for it and nothing is sent; use {}: it confirms it again with its key and writes `secret_ref: {id}` to its entry",
        confirm_on_card(id)
    )
}

/// Story 2.10 (matrix row 16; review K1): an Account confirmed with no key
/// whose entry names a Keychain entry. `change` confirms it keyless again;
/// a key is given only by removing it and adding it again.
pub fn keyless_with_line_words(id: &str) -> String {
    format!(
        "it was confirmed with no key, but its entry in {USER_ACCOUNTS_FILE} has a `secret_ref`, so nothing is read or sent for it; use {}: it confirms it keyless again and removes its `secret_ref` line. To give it a key instead, remove it and add it again with one, on {CARD}",
        confirm_on_card(id)
    )
}

/// The words for a write of the user file that was interrupted.
pub fn interrupted_words() -> String {
    format!(
        "a write of this Mac's {USER_ACCOUNTS_FILE} was interrupted before its History entry was recorded, so no key is read until it is settled; the next change to an Account on {CARD} settles it ({CONFIRM} for one that is not confirmed), then run this command again"
    )
}

/// The words for an Account a migrate listed unconfirmed.
pub fn unconfirmed_words(id: &str) -> String {
    format!(
        "'{id}' was moved to this Mac's Accounts from a project's old file unconfirmed, so no key is used for it until you confirm it with {}, which asks for a new key",
        confirm_on_card(id)
    )
}

/// The card's *Confirm…* of `id`, as a refusal names it.
pub(crate) fn confirm_on_card(id: &str) -> String {
    format!("{CONFIRM} for '{id}' on {CARD}")
}

/// The words for an Account whose key replacement did not finish (story
/// 4.48).
pub fn key_not_replaced_words(id: &str) -> String {
    format!(
        "a replacement of the key of '{id}' did not finish, so no key is used for it until you finish with `{}` in a terminal, typing the new key again",
        new_key_command(id)
    )
}

/// The words for an Account whose removal did not finish (story 4.52): it is
/// still in the file, so never that it was removed. `instead` is what
/// confirms it again ([`confirm_instead`]).
pub fn removal_unfinished_words(id: &str, instead: Option<&str>) -> String {
    let instead = instead.map_or_else(String::new, |with| {
        format!(", or keep the Account and confirm it again with {with}")
    });
    format!(
        "the removal of '{id}' did not finish, so no key is used for it; finish it on {CARD}{instead}"
    )
}

/// The words for an id this Mac's list lacks.
pub fn no_account_words(id: &str) -> String {
    format!("the Account '{id}' is not on this Mac; add that Account on this Mac: {CARD}")
}

/// Where things stood for one Account when the check passed: the user
/// file's hash (as its latest History entry wrote it) and the sequence of
/// the Account's latest confirmation record. With the confirmed endpoint it
/// is the directory's `AccountStamp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    file: String,
    record: i64,
}

impl Stamp {
    /// The sha256 of the user Accounts file the check read (its latest
    /// History entry's after-hash): what a run pins (story 2.6, DR-092).
    pub fn file(&self) -> &str {
        &self.file
    }
}

impl std::fmt::Display for Stamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.file, self.record)
    }
}

/// An Account the check passed, with its endpoint, its stamp and its key
/// state (story 2.10: `None` for a keyless Account, whose calls carry no
/// credential and read no Keychain entry).
#[derive(Debug, Clone)]
pub struct Confirmed {
    pub account: Account,
    pub(crate) endpoint: AccountEndpoint,
    pub stamp: Stamp,
    pub key: KeyState,
}

impl Confirmed {
    /// The endpoint the Account is pinned to (scheme, host, port).
    pub fn endpoint(&self) -> am_domain::Endpoint {
        self.endpoint.to_domain()
    }
}

/// One outcome of a single check: in flight, or settled.
enum Once {
    InFlight(String),
    Done(Box<Result<Confirmed, Refused>>),
}

/// AD-15's check for the Account `id`, waiting once (bounded) for a write
/// in flight.
pub fn check(places: &Places, id: &str) -> Result<Confirmed, Refused> {
    match once(places, id) {
        Once::Done(done) => *done,
        Once::InFlight(_) => {
            wait_for_lock(places);
            match once(places, id) {
                Once::Done(done) => *done,
                Once::InFlight(why) => Err(Refused::NotConfirmed(why)),
            }
        }
    }
}

/// Waits while another process holds `user.lock`, at most [`LOCK_WAIT`];
/// false when it still does.
pub(crate) fn wait_for_lock(places: &Places) -> bool {
    let started = Instant::now();
    while am_store::user::user_lock_is_held(&places.user) {
        if started.elapsed() >= LOCK_WAIT {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    true
}

/// The owner's confirmation records of `id` on the user file, oldest first:
/// `account_added`, `account_changed` and `account_removed`.
fn records(reader: &am_store::user::UserReader, id: &str) -> Result<Vec<ConfigNote>, String> {
    Ok(records_and_listed(reader, id)?.0)
}

/// The owner's notes of `id` on the user file (story 2.6, DR-086): one
/// indexed read per action, on one reader. Gives the confirmation records
/// ([`records`]) and whether an `account_listed` record (story 2.13) comes
/// after the latest of them.
fn records_and_listed(
    reader: &am_store::user::UserReader,
    id: &str,
) -> Result<(Vec<ConfigNote>, bool), String> {
    let owners =
        |n: &ConfigNote| matches!(n.actor, Actor::Human { .. }) && n.file == USER_ACCOUNTS_FILE;
    let kind = |n: &ConfigNote| n.args.get("kind").cloned().unwrap_or_default();
    let widened = reader
        .config_note_args("config.widened", id)
        .map_err(|e| e.to_string())?;
    let narrowed = reader
        .config_note_args("config.narrowed", id)
        .map_err(|e| e.to_string())?;
    let mut all: Vec<ConfigNote> = widened
        .iter()
        .chain(narrowed.iter())
        .filter(|n| {
            owners(n)
                && matches!(
                    kind(n).as_str(),
                    "account_added" | "account_changed" | "account_removed"
                )
        })
        .cloned()
        .collect();
    all.sort_by_key(|n| n.seq);
    let latest = all.last().map_or(0, |n| n.seq);
    let listed = widened
        .iter()
        .any(|n| owners(n) && kind(n) == "account_listed" && n.seq > latest);
    Ok((all, listed))
}

/// What the latest record of an Account confirms: provider, scheme, host,
/// port and key state; `None` when there is none or it was removed.
pub(crate) struct Destination {
    pub provider: String,
    pub scheme: String,
    pub host: String,
    pub port: String,
    pub key: String,
}

impl Destination {
    fn of(note: &ConfigNote) -> Option<Destination> {
        let kind = note.args.get("kind").map(String::as_str)?;
        if kind == "account_removed" {
            return None;
        }
        // A change records the old and the new values; the new ones govern.
        let get = |key: &str| {
            let new = format!("new_{key}");
            note.args
                .get(&new)
                .or_else(|| note.args.get(key))
                .cloned()
                .unwrap_or_default()
        };
        Some(Destination {
            provider: get("provider"),
            scheme: get("scheme"),
            host: get("host"),
            port: get("port"),
            key: note
                .args
                .get("key")
                .cloned()
                .unwrap_or_else(|| "stored".into()),
        })
    }

    /// The destination an `account_key_set` names in its `key_for_…`
    /// fields (story 2.14, review fix G-keyfor: written only after the
    /// Keychain `set` succeeded); `None` for any other record.
    fn key_set(note: &ConfigNote) -> Option<Destination> {
        if note.args.get("kind").map(String::as_str) != Some("account_key_set") {
            return None;
        }
        Self::key_for(note)
    }

    /// The destination in a note's `key_for_…` fields: an
    /// `account_key_set`'s, or that of the `account_removed` a replacement
    /// of the key starts with (story 4.48). `None` when it has none.
    fn key_for(note: &ConfigNote) -> Option<Destination> {
        let get = |key: &str| note.args.get(&format!("key_for_{key}")).cloned();
        Some(Destination {
            provider: get("provider")?,
            scheme: get("scheme")?,
            host: get("host")?,
            port: get("port")?,
            key: "stored".into(),
        })
    }

    /// The destination as `account_added`'s `replaces` names it (story
    /// 2.14): `<provider> <scheme>://<host>:<port>`.
    pub fn replaces(&self) -> String {
        format!(
            "{} {}://{}:{}",
            self.provider, self.scheme, self.host, self.port
        )
    }

    /// True when this names `provider` at `endpoint` (whatever its key
    /// state; story 2.10 compares that apart, [`Destination::key_state`]).
    pub fn names(&self, provider: &str, endpoint: &AccountEndpoint) -> bool {
        self.provider == provider
            && self.scheme == endpoint.scheme
            && self.host == endpoint.host
            && self.port == endpoint.port.to_string()
    }

    /// The key state the record confirms: `none` is keyless, anything else
    /// (a record from before story 2.10 has no `key`) a stored key.
    pub fn key_state(&self) -> KeyState {
        if self.key == KeyState::None.recorded() {
            KeyState::None
        } else {
            KeyState::Stored
        }
    }

    pub fn words(&self) -> String {
        format!(
            "provider {} at {}://{}:{}",
            self.provider, self.scheme, self.host, self.port
        )
    }
}

/// The latest confirmed destination of `id`, read-only: what the owner
/// confirmed last, with no removal after it.
pub(crate) fn confirmed_destination(
    places: &Places,
    id: &str,
) -> Result<Option<Destination>, String> {
    let reader = crate::user::reader(places)?;
    Ok(records(&reader, id)?.last().and_then(Destination::of))
}

/// Every note of `id` on the user file by the owner that the change
/// command compares or reads: `account_added`, `account_changed`,
/// `account_removed`, `account_listed` and `account_key_set`, oldest first.
fn all_notes(reader: &am_store::user::UserReader, id: &str) -> Result<Vec<ConfigNote>, String> {
    let mut all = Vec::new();
    for action in ["config.widened", "config.narrowed"] {
        all.extend(
            reader
                .config_note_args(action, id)
                .map_err(|e| e.to_string())?,
        );
    }
    all.retain(|n| {
        matches!(n.actor, Actor::Human { .. })
            && n.file == USER_ACCOUNTS_FILE
            && matches!(
                n.args.get("kind").map(String::as_str),
                Some(
                    "account_added"
                        | "account_changed"
                        | "account_removed"
                        | "account_listed"
                        | "account_key_set"
                )
            )
    });
    all.sort_by_key(|n| n.seq);
    Ok(all)
}

/// Where the key the Keychain holds for `id` was last confirmed or typed
/// for: the latest `account_added` or `account_changed` record, also when
/// an `account_removed` follows it, or a later `account_key_set` (story
/// 2.14: the entry was replaced for that destination). An
/// `account_removed`'s `key_for_…` never names it (the Keychain may have
/// refused the replacement), and neither does a keyless record (story
/// 2.10, review K3: `key: none` confirmed no key). Nothing from before a
/// finished removal that left no entry counts (story 4.52).
pub(crate) fn last_confirmed(places: &Places, id: &str) -> Result<Option<Destination>, String> {
    let reader = crate::user::reader(places)?;
    let all = all_notes(&reader, id)?;
    let emptied = |n: &ConfigNote| {
        reason(n) == Some(REMOVED)
            && matches!(
                n.args.get(KEYCHAIN_ENTRY).map(String::as_str),
                Some(DELETED | GONE | ABSENT)
            )
    };
    Ok(all.iter().rev().take_while(|n| !emptied(n)).find_map(|n| {
        match n.args.get("kind").map(String::as_str) {
            Some("account_added" | "account_changed") => {
                Destination::of(n).filter(|d| d.key_state() == KeyState::Stored)
            }
            Some("account_key_set") => Destination::key_set(n),
            _ => None,
        }
    }))
}

/// The Account's live confirmation record (story 2.14, AD-15 *Change*): its
/// latest `account_added` or `account_changed`, with no `account_removed`
/// and no `account_listed` after it, and that record's sequence number.
/// `None` when it has none (never confirmed, listed unconfirmed by
/// `accounts migrate`, removed, or a change cut short).
pub(crate) fn live_record(places: &Places, id: &str) -> Result<Option<(Destination, i64)>, String> {
    Ok(record_state(places, id)?.0)
}

/// The live record ([`live_record`]) and the sequence number of the latest
/// note of `id` ([`all_notes`]; 0 with none), both from one read of the
/// notes (review follow-up: never two snapshots).
pub(crate) fn record_state(
    places: &Places,
    id: &str,
) -> Result<(Option<(Destination, i64)>, i64), String> {
    let reader = crate::user::reader(places)?;
    let all = all_notes(&reader, id)?;
    let latest = all.last().map_or(0, |n| n.seq);
    let kind = |n: &ConfigNote| n.args.get("kind").cloned().unwrap_or_default();
    let Some(record) = all.iter().rev().find(|n| {
        matches!(
            kind(n).as_str(),
            "account_added" | "account_changed" | "account_removed"
        )
    }) else {
        return Ok((None, latest));
    };
    let listed = all
        .iter()
        .any(|n| n.seq > record.seq && kind(n) == "account_listed");
    if listed {
        return Ok((None, latest));
    }
    Ok((Destination::of(record).map(|d| (d, record.seq)), latest))
}

/// The History entry ids of the notes of `id` after `seq` ([`all_notes`]).
pub(crate) fn notes_after(places: &Places, id: &str, seq: i64) -> Result<Vec<String>, String> {
    let reader = crate::user::reader(places)?;
    Ok(all_notes(&reader, id)?
        .into_iter()
        .filter(|n| n.seq > seq)
        .map(|n| n.entry_id)
        .collect())
}

/// The `reason` of the `account_removed` that a provider change or a first
/// confirmation with a new key (story 2.14) starts with.
pub(crate) const PROVIDER_CHANGE: &str = "provider_change";
/// The `reason` of the one that `change <id> --new-key` starts with (story
/// 4.48).
pub(crate) const KEY_REPLACED: &str = "key_replaced";
/// The `reason` of the one a removal starts with, written only after the
/// typed id and `yes` (story 4.52), and of the one it ends with.
pub(crate) const REMOVE_STARTED: &str = "remove_started";
pub(crate) const REMOVED: &str = "removed";

/// The field of both that says what is known of the Keychain entry. A start
/// records what `exists` said ([`PRESENT`] or [`ABSENT`]), or [`KEPT`] for
/// `--keep-key`, which does not ask.
pub(crate) const KEYCHAIN_ENTRY: &str = "keychain_entry";
/// The field of a start that says the Account's key state, as
/// `account_added` does: the file may no longer hold it at the end.
pub(crate) const KEY: &str = "key";
pub(crate) const PRESENT: &str = "present";
/// There at no time.
pub(crate) const ABSENT: &str = "absent";
/// Left in the Keychain.
pub(crate) const KEPT: &str = "kept";
/// Deleted by the run that recorded the end.
pub(crate) const DELETED: &str = "deleted";
/// There at the start and not at the end, whoever deleted it.
pub(crate) const GONE: &str = "gone";

/// The `reason` of an `account_removed` note; `None` for any other.
fn reason(note: &ConfigNote) -> Option<&str> {
    let removed = note
        .args
        .get("kind")
        .is_some_and(|k| k == "account_removed");
    note.args
        .get("reason")
        .filter(|_| removed)
        .map(String::as_str)
}

/// A removal that did not finish (story 4.52): the latest record of its id
/// is `remove_started`. More than one start in a row is one removal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct UnfinishedRemoval {
    /// A start found the Keychain entry.
    pub found: bool,
    /// A start found none.
    pub found_none: bool,
    /// The Account had no key of its own ([`KEY`]).
    pub keyless: bool,
}

/// The removal of `id` that did not finish, if any.
pub(crate) fn unfinished_removal(
    places: &Places,
    id: &str,
) -> Result<Option<UnfinishedRemoval>, String> {
    let reader = crate::user::reader(places)?;
    let all = all_notes(&reader, id)?;
    let mut starts = all
        .iter()
        .rev()
        .take_while(|n| reason(n) == Some(REMOVE_STARTED))
        .peekable();
    if starts.peek().is_none() {
        return Ok(None);
    }
    let mut removal = UnfinishedRemoval::default();
    for start in starts {
        let is = |key: &str, value: &str| start.args.get(key).is_some_and(|v| v == value);
        let said = start.args.get(KEYCHAIN_ENTRY).map(String::as_str);
        removal.keyless |= is(KEY, KeyState::None.recorded());
        removal.found |= said == Some(PRESENT);
        removal.found_none |= said == Some(ABSENT);
    }
    Ok(Some(removal))
}

/// Story 5.5a: every id with a removal that did not finish, also one whose
/// Account has left the file.
pub(crate) fn unfinished_removals(places: &Places) -> Result<Vec<String>, String> {
    let removed = crate::user::reader(places)?
        .audit_targets("config.narrowed")
        .map_err(|e| e.to_string())?;
    let mut ids = Vec::new();
    for id in removed {
        if unfinished_removal(places, &id)?.is_some() {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// Story 5.5a: every id with a live record ([`live_record`]) and what it
/// confirms, whether or not the file holds the Account.
pub(crate) fn live_records(places: &Places) -> Result<Vec<(String, Destination)>, String> {
    let reader = crate::user::reader(places)?;
    let mut ids = std::collections::BTreeSet::new();
    for action in ["config.widened", "config.narrowed"] {
        ids.extend(reader.audit_targets(action).map_err(|e| e.to_string())?);
    }
    let mut live = Vec::new();
    for id in ids {
        if let Some((destination, _)) = live_record(places, &id)? {
            live.push((id, destination));
        }
    }
    Ok(live)
}

/// Story 5.5a: when the key of `id` was last confirmed or typed (UTC RFC
/// 3339 with ms): a refusal from before that is of another key.
pub(crate) fn confirmed_at(places: &Places, id: &str) -> Result<Option<String>, String> {
    let reader = crate::user::reader(places)?;
    let notes = all_notes(&reader, id)?;
    let Some(note) = notes.iter().rev().find(|n| {
        matches!(
            n.args.get("kind").map(String::as_str),
            Some("account_added" | "account_changed" | "account_key_set")
        )
    }) else {
        return Ok(None);
    };
    let history = reader
        .config_history(Some(USER_ACCOUNTS_FILE))
        .map_err(|e| e.to_string())?;
    Ok(history
        .into_iter()
        .find(|e| e.id == note.entry_id)
        .map(|e| e.at))
}

/// What the latest finished removal of `id` said in History, when that is
/// its latest record.
pub(crate) fn finished_removal(places: &Places, id: &str) -> Result<Option<String>, String> {
    let reader = crate::user::reader(places)?;
    Ok(all_notes(&reader, id)?
        .last()
        .filter(|n| reason(n) == Some(REMOVED))
        .map(|n| n.args.get(am_config::SAID).cloned().unwrap_or_default()))
}

/// What confirms `account` again instead of finishing its removal (story
/// 4.52): the command that types a new key, or the card for a keyless one on
/// this Mac. `None` when no change takes it.
pub(crate) fn confirm_instead(account: &Account) -> Option<String> {
    let endpoint =
        accounts::endpoint_of(&account.provider, account.base_url.as_deref(), "base_url").ok()?;
    if account.provider == accounts::OLLAMA_PROVIDER {
        return None;
    }
    match am_config::key_state(account) {
        KeyState::Stored => Some(format!("`{}`", new_key_command(&account.id))),
        KeyState::None if endpoint.loopback => Some(confirm_on_card(&account.id)),
        KeyState::None => None,
    }
}

/// A replacement of `id`'s key that did not finish (story 2.14, review fix
/// Adversarial 1; story 4.48): its latest record is an `account_removed`
/// with a `reason` above and the `key_for_…` destination of the new key, or
/// the `account_key_set` after it.
pub(crate) struct Unfinished {
    /// Where the new key was to be sent.
    pub dest: Destination,
    /// The `base_url` typed for it: for a key replacement known once the key
    /// was set, and none for a provider with one endpoint.
    pub base_url: Option<String>,
    /// It was `change <id> --new-key`, not a provider change.
    pub key_replaced: bool,
    /// The Keychain entry holds the key typed for `dest`.
    pub key_set: bool,
    /// No confirmation was live when it began (nor before an earlier try of
    /// it), so it is the first one of `dest`. Only `change <id> --new-key` in
    /// a terminal begins such a key replacement: the card refuses to (story
    /// 5.21).
    pub first: bool,
}

/// The replacement of `id`'s key that did not finish, if any (see
/// [`Unfinished`]).
pub(crate) fn unfinished(places: &Places, id: &str) -> Result<Option<Unfinished>, String> {
    let reader = crate::user::reader(places)?;
    let all = all_notes(&reader, id)?;
    let is = |n: &ConfigNote, kind: &str| n.args.get("kind").is_some_and(|k| k == kind);
    let (removed, set) = match all.as_slice() {
        [.., removed, set] if is(set, "account_key_set") => (removed, Some(set)),
        [.., removed] => (removed, None),
        [] => return Ok(None),
    };
    let reason = removed.args.get("reason").map(String::as_str);
    if !is(removed, "account_removed") || !matches!(reason, Some(PROVIDER_CHANGE | KEY_REPLACED)) {
        return Ok(None);
    }
    let a_try = |n: &ConfigNote| is(n, "account_key_set") || self::reason(n) == Some(KEY_REPLACED);
    let first = !all
        .iter()
        .rev()
        .find(|n| !a_try(n))
        .is_some_and(|n| is(n, "account_added") || is(n, "account_changed"));
    Ok(
        Destination::key_for(set.unwrap_or(removed)).map(|dest| Unfinished {
            first,
            dest,
            base_url: set.unwrap_or(removed).args.get("key_for_base_url").cloned(),
            key_replaced: reason == Some(KEY_REPLACED),
            key_set: set.is_some(),
        }),
    )
}

/// The unfinished replacement that the card's *Confirm…* finishes at its
/// destination: one whose new key the Keychain entry already holds, or a
/// provider change cut before that (story 5.5b) whose records tell its whole
/// address. Never one whose URL the secret check flags (review follow-up):
/// it is neither used nor offered.
pub(crate) fn pending_change(places: &Places, id: &str) -> Result<Option<Unfinished>, String> {
    Ok(unfinished(places, id)?.filter(|u| {
        let url = u.base_url.as_deref();
        let whole = || {
            !u.key_replaced
                && accounts::endpoint_of(&u.dest.provider, url, "base_url")
                    .is_ok_and(|e| u.dest.names(&u.dest.provider, &e))
        };
        (u.key_set || whole()) && !url.is_some_and(am_config::looks_like_a_secret)
    }))
}

/// What confirms `id`: the card's *Confirm…* (story 5.5b), or for an
/// interrupted key replacement (story 4.48) the command that finishes it.
pub(crate) fn confirm_with(places: &Places, id: &str) -> String {
    match unfinished(places, id) {
        Ok(Some(Unfinished {
            key_replaced: true, ..
        })) => format!("`{}` in a terminal", new_key_command(id)),
        _ => confirm_on_card(id),
    }
}

/// Story 5.5b (DR-400): the listed Accounts whose calls stay on this Mac, as
/// the widening classifier takes them: confirmed ([`check`]), with no key,
/// at a loopback endpoint. Whatever cannot be read gives none, and so does a
/// write in flight: this never waits for `user.lock`, because the holds and
/// pin checks that ask run on the async runtime (RULE-9, story 2.6). No
/// Keychain call.
pub fn local_accounts(places: &Places) -> BTreeSet<String> {
    let Ok(standing) = Standing::read(places) else {
        return BTreeSet::new();
    };
    let keyless = standing
        .file
        .accounts
        .iter()
        .filter(|a| am_config::key_state(a) == KeyState::None);
    keyless
        .filter(|a| match once(places, &a.id) {
            Once::Done(done) => done.is_ok_and(|c| c.key == KeyState::None && c.endpoint.loopback),
            Once::InFlight(_) => false,
        })
        .map(|a| a.id.clone())
        .collect()
}

/// `agentic accounts change <id> --new-key` (story 4.48).
fn new_key_command(id: &str) -> String {
    format!("agentic accounts change {id} --new-key")
}

fn done(result: Result<Confirmed, Refused>) -> Once {
    Once::Done(Box::new(result))
}

fn once(places: &Places, id: &str) -> Once {
    let reader = match crate::user::reader(places) {
        Ok(r) => r,
        Err(why) => return done(Err(Refused::Store(why))),
    };
    let standing = match Standing::read_with(places, &reader) {
        Ok(s) => s,
        Err(why) => return done(Err(Refused::Store(why))),
    };
    let file = &standing.file;
    if let Some(problem) = &file.problem {
        return done(Err(Refused::Store(format!(
            "{USER_ACCOUNTS_FILE} ({}) cannot be read as Accounts because {problem} (`agentic validate` names the line)",
            places.user.accounts_file().display()
        ))));
    }
    let Some(account) = file.accounts.iter().find(|a| a.id == id).cloned() else {
        return done(Err(Refused::NoAccount));
    };
    let errors = file.entry_errors(id);
    if !errors.is_empty() {
        return done(Err(Refused::Entry(errors)));
    }
    if !accounts::is_model_provider(&account.provider) {
        return done(Err(Refused::NotModel(account.provider)));
    }
    let endpoint =
        match accounts::endpoint_of(&account.provider, account.base_url.as_deref(), "base_url") {
            Ok(e) => e,
            Err(why) => return done(Err(Refused::Endpoint(why))),
        };
    if let Some(entry) = account.secret_ref.clone().filter(|e| e != id) {
        return done(Err(Refused::SecretRef(entry)));
    }
    // The bytes the endpoint was taken from are the bytes the app wrote.
    let Some(last) = &standing.last else {
        return done(Err(Refused::NotConfirmed(format!(
            "the app has never written {USER_ACCOUNTS_FILE} on this Mac"
        ))));
    };
    if file.sha256.as_deref() != Some(last.after_sha256.as_str()) {
        let why = format!(
            "{USER_ACCOUNTS_FILE} was changed on disk outside the app since the app last wrote it"
        );
        // DR-357: a write that began and finished between this read and
        // the lock probe left the lock free; the store having moved since
        // the read says so. Either way the check waits and runs once more,
        // and a file that still differs then is refused.
        if am_store::user::user_lock_is_held(&places.user) || moved(places, &standing) {
            return Once::InFlight(why);
        }
        if standing.pending_holds() {
            return done(Err(Refused::Interrupted));
        }
        return done(Err(Refused::NotConfirmed(why)));
    }
    // Listed unconfirmed by `accounts migrate`, with no confirmation since.
    let (records, listed) = match records_and_listed(&reader, id) {
        Ok(r) => r,
        Err(why) => return done(Err(Refused::Store(why))),
    };
    if listed {
        return done(Err(Refused::Unconfirmed));
    }
    let Some(latest) = records.last() else {
        return done(Err(Refused::NotConfirmed(format!(
            "no confirmed add of '{id}' is recorded on this Mac"
        ))));
    };
    let Some(confirmed) = Destination::of(latest) else {
        let reason = reason(latest);
        if reason == Some(KEY_REPLACED) {
            return done(Err(Refused::KeyNotReplaced));
        }
        if reason == Some(REMOVE_STARTED) {
            let instead = confirm_instead(&account);
            return done(Err(Refused::RemovalUnfinished(instead)));
        }
        let why = if reason == Some(PROVIDER_CHANGE) {
            format!(
                "a confirmation of '{id}' with a new key ended its last confirmation and did not finish"
            )
        } else {
            format!("'{id}' was removed after it was last added")
        };
        return done(Err(Refused::NotConfirmed(why)));
    };
    if !confirmed.names(&account.provider, &endpoint) {
        return done(Err(Refused::NotConfirmed(format!(
            "the last confirmation of '{id}' recorded {}, and {USER_ACCOUNTS_FILE} now holds provider {} at {}://{}:{}",
            confirmed.words(),
            account.provider,
            endpoint.scheme,
            endpoint.host,
            endpoint.port
        ))));
    }
    // Story 2.10: the file's key state is the record's, and a keyless
    // Account is called only on this Mac.
    let key = am_config::key_state(&account);
    match (confirmed.key_state(), key) {
        (KeyState::Stored, KeyState::None) => return done(Err(Refused::KeyedWithoutLine)),
        (KeyState::None, KeyState::Stored) => return done(Err(Refused::KeylessWithLine)),
        (KeyState::None, KeyState::None) if !endpoint.loopback => {
            return done(Err(Refused::NotConfirmed(format!(
                "'{id}' has no key, and an Account with no key is called only at http://127.0.0.1:<port>"
            ))));
        }
        _ => {}
    }
    done(Ok(Confirmed {
        account,
        endpoint,
        stamp: Stamp {
            file: last.after_sha256.clone(),
            record: latest.seq,
        },
        key,
    }))
}

/// DR-357: true when the user Accounts file or its latest History entry is
/// no longer what `standing` read (a write in between). Read-only; a store
/// that cannot be read again counts as moved, and the check's next run
/// refuses it in its own words. Never a reason to pass: the run after it
/// compares the hashes afresh.
fn moved(places: &Places, standing: &Standing) -> bool {
    match Standing::read(places) {
        Ok(now) => now.file.sha256 != standing.file.sha256 || now.seq() != standing.seq(),
        Err(_) => true,
    }
}

/// Where the user store stands for `id` now (read-only): compared with a
/// check's stamp after the key is read and before it is sent. `None` when
/// it cannot be read (which the caller treats as moved).
pub fn stamp(places: &Places, id: &str) -> Option<Stamp> {
    let reader = crate::user::reader(places).ok()?;
    let standing = Standing::read_with(places, &reader).ok()?;
    // The file itself must still hold what its latest entry wrote.
    let file = standing.last.as_ref()?.after_sha256.clone();
    if Some(file.as_str()) != standing.file.sha256.as_deref() {
        return None;
    }
    let record = records(&reader, id).ok()?.last().map_or(0, |n| n.seq);
    Some(Stamp { file, record })
}
