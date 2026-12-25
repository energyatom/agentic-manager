//! `agentic accounts change <id> [--provider P] [--base-url U] [--no-key]`
//! (story 2.14; AD-15 *Change*, *Terminal*, *Open*, *Record*, *Key use*)
//! and `agentic accounts change <id> --new-key` (story 4.48; AD-15 *Key
//! replacement*): the CLI's only way to confirm or re-confirm an Account on this Mac.
//!
//! Before any prompt, holding no lock, in this order (the first that fails
//! is what the owner reads; nothing is read from the terminal, written or
//! stored before all passed): the terminal; the provider (a model provider
//! only); the user store and an outside change of the user file, naming
//! it; the id (not reserved, in the file, its entry without error, its key
//! under its own id); the new endpoint (2.3's rules, never the app's own
//! port); the scan (no reachable project enables a child that runs as the
//! owner, loopback-HTTP MCP servers included). Story 4.45 (DR-396): a move
//! to a remote endpoint or another host while a project names the Account
//! is no longer refused here; the sentence names every project it reaches,
//! and story 4.18b's hold keeps each one from running until a person
//! confirms the new destination there (Reload).
//!
//! The path follows from the Account's live confirmation record (its latest
//! `account_added` or `account_changed`, with no `account_removed` or
//! `account_listed` after it):
//!
//! - **Address change** (a live record, the same provider): the key stored
//!   under the id goes to the new endpoint. No Keychain call. The file is
//!   written with its History entry and `account_changed` in one user-store
//!   transaction (an entry whose before equals its after when the file
//!   already holds the values).
//! - **Provider change or first confirmation** (another provider, or no live
//!   record): a remove and an add of the same id. After the typed id and
//!   `yes`, a new key is read at the hidden prompt; then, under `user.lock`,
//!   (1) `account_removed` (`reason: provider_change`, `key_for_…` the new
//!   destination) commits on its own, (2) the Keychain entry is deleted and
//!   the new key set (never read, never updated in place), and
//!   `account_key_set` (what the key was typed for; it grants nothing) is
//!   recorded, (3) the file is written with its History entry and
//!   `account_added` (`replaces`, `typed_id_yes_new_key`) in one
//!   transaction. A failure after (1) leaves the Account with no live
//!   record, so no key is used until `change` runs again; after (2), the
//!   words name the exact flags, and `change <id>` with no flags finishes at
//!   that destination.
//! - **Story 2.10 (AD-15 *Keyless loopback Account*, owner Q5):** a keyless
//!   Account's address change stays keyless and makes no Keychain call. A
//!   provider change or first confirmation to `http://127.0.0.1:<port>`
//!   may take `--no-key`: no key prompt and no Keychain call, `secret_ref`
//!   removed, and `account_removed` (`provider_change`, no `key_for_…`) and
//!   `account_added` (`key: none`) commit with the write in one
//!   transaction. A keyed confirmation writes `secret_ref: <id>` when the
//!   entry lacks it. `--no-key` is refused for a remote endpoint and on a
//!   keyed Account's address change (a key is dropped only by `remove`,
//!   then `add --no-key`).
//!
//! - **Key replacement** (story 4.48, AD-15 *Key replacement*):
//!   `change <id> --new-key`, with no other flag, replaces the key of a
//!   keyed Account and changes nothing else: the same three steps, with
//!   `reason: key_replaced` and `key_for_…` the unchanged destination, and
//!   a History entry whose before equals its after. For a keyed Account
//!   with no live record it is the first confirmation, at the destination
//!   the file holds. It never confirms a moved destination: when the live
//!   record, or with none the unfinished one, names another destination
//!   than the file ([`moved_words`]), it is refused before any prompt, and
//!   again under the lock.
//!
//! The card's *Replace key…* ([`super::replace_key`], story 5.21) runs the
//! same [`target`], [`key_is_replaceable`], [`read_again`] and
//! [`replace_entry`] as `--new-key`, after its own check of the new key.
//!
//! Every new key typed here is read and checked in [`read_new_key`]; the
//! Account card's (story 5.5a) by the same [`has_key_characters`] and
//! [`missing_prefix`].
//!
//! The sentence shows the old values (the live record's; for a first
//! confirmation, the file's) beside the new, and every reference found,
//! with the projects not checked; then the id typed within 2 minutes and
//! `yes`. Under `user.lock` the file's bytes, the Account's latest record
//! and the scan are read again: anything changed since refuses the command,
//! to be run again.

use std::collections::BTreeMap;
use std::io::Write;

use am_config::{Account, AccountsFile, ConfigEdit, KeyState, USER_ACCOUNTS_FILE};
use am_domain::widening::WideningConsent;
use am_domain::{AuditNote, HistoryEntry, SecretStore, SecretString, TerminalError};

use super::{
    AccountEndpoint, AccountsContext, CONFIRM_WITHIN, Stop, endpoint_of, interrupted,
    is_model_provider, lock, no_key_refusal, no_owner_child, not_a_taken_port, not_checked, refuse,
    reserved, stand, write_words, written_pending,
};
use crate::cli::EXIT_ERRORS;
use crate::key_use::{self, CARD, Destination};
use crate::runtime::{Places, owner};
use crate::user::{Locked, Scan, Standing, shown};

/// The providers `change` takes (story 4.43: not `ollama` yet).
const CHANGE_PROVIDERS: &str = super::FIRST_PROVIDERS;

/// What a refused `change` did not do, while no key has been read yet.
pub(super) const NOT_CHANGED: &str = "The Account was not changed and no key was read or stored";
/// What a refused `change` did not do, once a new key was typed.
pub(super) const NOT_CHANGED_NOR_STORED: &str = "The Account was not changed and no key was stored";

/// Where the Account's calls go before the change: provider, scheme, host
/// and port, and its key state.
struct Old {
    provider: String,
    scheme: String,
    host: String,
    port: String,
    key: KeyState,
}

impl Old {
    fn of(d: &Destination) -> Old {
        Old {
            provider: d.provider.clone(),
            scheme: d.scheme.clone(),
            host: d.host.clone(),
            port: d.port.clone(),
            key: d.key_state(),
        }
    }

    fn words(&self) -> String {
        format!(
            "provider {} at {}://{}:{}",
            self.provider, self.scheme, self.host, self.port
        )
    }
}

fn new_words(provider: &str, endpoint: &AccountEndpoint) -> String {
    format!(
        "provider {provider} at {}://{}:{} ({})",
        endpoint.scheme, endpoint.host, endpoint.port, endpoint.base_url
    )
}

pub(super) fn stop(did_not: &str) -> impl Fn(String) -> Stop + '_ {
    move |why| Stop(EXIT_ERRORS, format!("{why}. {did_not}"))
}

pub(super) fn note(action: &str, id: &str, args: Vec<(&str, String)>) -> AuditNote {
    let mut all = BTreeMap::from([
        ("file".to_string(), USER_ACCOUNTS_FILE.to_string()),
        ("account".to_string(), id.to_string()),
    ]);
    all.extend(args.into_iter().map(|(k, v)| (k.to_string(), v)));
    AuditNote {
        action: action.into(),
        target: id.to_string(),
        args: all,
    }
}

/// True when the file's entry for `id` already holds `provider`, the
/// `base_url` the endpoint writes and the key state `key` (story 2.10).
fn holds(
    file: &AccountsFile,
    id: &str,
    provider: &str,
    endpoint: &AccountEndpoint,
    key: KeyState,
) -> bool {
    file.accounts.iter().find(|a| a.id == id).is_some_and(|a| {
        a.provider == provider
            && a.base_url.as_deref() == endpoint.written()
            && am_config::key_state(a) == key
    })
}

/// Owner answer (a), 2026-11-29 (the AD-15 terminal guard's tightened
/// exception): whether a confirmation sentence reads the same after the
/// redaction layer. The owner must see exactly what they confirm, so `add`
/// and `change` refuse a sentence this would change, never show it masked.
pub(super) fn shown_whole(sentence: &str) -> bool {
    am_domain::redaction::redact(sentence) == sentence
}

/// True when an address looks like it holds a key.
pub(super) fn holds_a_key(url: &str) -> bool {
    am_config::looks_like_a_secret(url)
}

/// The refusal of a sentence [`shown_whole`] would not show whole: never
/// the value, and what to do.
pub(super) fn not_shown_whole(did_not: &str) -> String {
    format!(
        "the sentence you would confirm cannot be shown in full: part of it is text the redaction layer hides (a key shape, or a secret value this process holds, in the Account's id, its address or a project folder that names it), and you confirm only what you can read whole. Use an id, address or folder name that is not a secret, then run the command again. {did_not}"
    )
}

/// Story 4.48 (AD-15 *Key replacement*): why `--new-key` does not go on for
/// the Account `current`, whose calls go to `endpoint` by the file: its live
/// record names another destination or key state, or there is none and its
/// latest record is an unfinished one that names another destination. A key
/// replacement never confirms a moved destination. `None` when it goes on.
fn moved_words(
    places: &crate::runtime::Places,
    current: &am_config::Account,
    endpoint: &AccountEndpoint,
    live: Option<&Destination>,
) -> Result<Option<String>, String> {
    let id = &current.id;
    let key = am_config::key_state(current);
    let with = |key: KeyState| match key {
        KeyState::Stored => "with a key",
        KeyState::None => "with no key",
    };
    let mut settle = key_use::change_command(places, id);
    let recorded = match live {
        Some(d) if d.names(&current.provider, endpoint) && d.key_state() == key => return Ok(None),
        Some(d) => format!(
            "its confirmation on this Mac is for {}, {}",
            d.words(),
            with(d.key_state())
        ),
        None => {
            let Some(u) = key_use::unfinished(places, id)? else {
                return Ok(None);
            };
            let same_url = u
                .base_url
                .as_deref()
                .is_none_or(|url| Some(url) == endpoint.written());
            if u.dest.names(&current.provider, endpoint) && same_url {
                return Ok(None);
            }
            if u.key_replaced {
                // Never this command, which was just refused.
                settle = format!("agentic accounts change {id}");
            }
            format!(
                "a change of it to {} did not finish",
                u.base_url.as_ref().map_or_else(
                    || u.dest.words(),
                    |url| format!("{} ({url})", u.dest.words())
                )
            )
        }
    };
    Ok(Some(format!(
        "the key of '{}' is not replaced: {recorded}, and {USER_ACCOUNTS_FILE} holds {}, {}. A new key never confirms another destination; first settle where its calls go with `{settle}`, which shows the old destination and the new",
        shown(id),
        new_words(&current.provider, endpoint),
        with(key),
    )))
}

/// The entry of the Account `id` that a change starts from, or why there is
/// none: a reserved id, one the file lacks, an entry with an error, another
/// kind of Account, or a file the app never wrote. `replace_key` is a
/// replacement of its key alone, here or on its card (story 5.21).
pub(super) fn target(standing: &Standing, id: &str, replace_key: bool) -> Result<Account, Stop> {
    let id_shown = shown(id);
    if reserved(id) {
        return refuse(format!(
            "'{id_shown}' is a reserved local Account: it is always available and is never changed. {NOT_CHANGED}"
        ));
    }
    if !standing.file.has(id) {
        // Stories 4.48 and 4.49: it may be a key typed in the id's place.
        // From here on the id is an existing Account's.
        return refuse(super::no_such_account(NOT_CHANGED));
    }
    let errors = standing.file.entry_errors(id);
    let current = standing.file.accounts.iter().find(|a| a.id == id).cloned();
    let Some(current) = current.filter(|_| errors.is_empty()) else {
        return refuse(format!(
            "the Account '{id_shown}' cannot be changed: its entry in {USER_ACCOUNTS_FILE} has an error ({}); `agentic validate` names the line and the fix. {NOT_CHANGED}",
            errors.join("; ")
        ));
    };
    if !is_model_provider(&current.provider) {
        return refuse(format!(
            "the Account '{id_shown}' is a {} Account, not a model Account; only model Accounts are changed from the command line. {NOT_CHANGED}",
            shown(&current.provider)
        ));
    }
    // Story 4.43 (DR-274): an Ollama Account is not changed in this
    // version; it is removed and added again.
    if current.provider == super::OLLAMA_PROVIDER {
        if replace_key {
            return refuse(format!(
                "the Account '{id_shown}' is an Ollama Account, which has no key to replace: its calls carry no credential. {NOT_CHANGED}"
            ));
        }
        return refuse(format!(
            "the Account '{id_shown}' is an Ollama Account, which is not changed from the command line in this version; remove it and add it again at its new address on {CARD}. {NOT_CHANGED}"
        ));
    }
    if current.secret_ref.as_deref().is_some_and(|e| e != id) {
        return refuse(format!(
            "the Account '{id_shown}' has a `secret_ref` that names another Keychain entry; a key is kept only under the Account's own id. Set `secret_ref: {id_shown}` in {USER_ACCOUNTS_FILE} first. {NOT_CHANGED}"
        ));
    }
    if standing.last.is_none() {
        return refuse(format!(
            "the app has never written {USER_ACCOUNTS_FILE} on this Mac, so it has nothing to confirm against; add the Account on {CARD}. {NOT_CHANGED}"
        ));
    }
    Ok(current)
}

/// Whether the key of `current`, whose calls go to `endpoint` by the file,
/// may be replaced: never at a moved destination ([`moved_words`]), and
/// only when it has one.
pub(super) fn key_is_replaceable(
    places: &Places,
    current: &Account,
    endpoint: &AccountEndpoint,
    live: Option<&Destination>,
) -> Result<(), Stop> {
    if let Some(why) = moved_words(places, current, endpoint, live).map_err(stop(NOT_CHANGED))? {
        return refuse(format!("{why}. {NOT_CHANGED}"));
    }
    if am_config::key_state(current) == KeyState::None {
        return refuse(format!(
            "the Account '{}' has no key to replace: its calls stay on this Mac and carry no credential. To give it a key, remove it and add it again with one on {CARD}. {NOT_CHANGED}",
            shown(&current.id)
        ));
    }
    Ok(())
}

/// What `--new-key`'s sentence adds for an Account with no live record: it
/// is also its confirmation (never on the card, story 5.21).
fn also_confirms(live: bool) -> &'static str {
    if live {
        ""
    } else {
        " It has no confirmation on this Mac (it was never confirmed, was moved here unconfirmed, was removed, or an earlier change did not finish), so this also confirms it for that destination."
    }
}

/// Which change of an Account is made.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// The same provider and key at another address: it stands on the very
    /// record the person was shown.
    Address,
    /// Another provider, or a first confirmation.
    Provider,
    /// Only the key is replaced.
    Key,
}

/// What a change was confirmed on, as read before the person was asked.
pub(super) struct Before<'a> {
    pub(super) kind: Kind,
    /// Typed at the command line, where a program that runs as the owner
    /// could type too ([`no_owner_child`]).
    pub(super) command_line: bool,
    pub(super) standing: &'a Standing,
    pub(super) current: &'a Account,
    /// Where the calls go after the change.
    pub(super) endpoint: &'a AccountEndpoint,
    pub(super) live: &'a Option<(Destination, i64)>,
    pub(super) record_seq: i64,
    pub(super) scan: &'a Scan,
}

/// The same, read again under the lock.
pub(super) struct Again {
    pub(super) file: AccountsFile,
    /// The hash of the file's bytes.
    pub(super) built_on: String,
    pub(super) live: Option<(Destination, i64)>,
    /// What names the Account, as its record holds it.
    pub(super) references: String,
}

/// Under `user.lock`: the file, the Account's records and the scan again;
/// anything that changed since `before` refuses the change.
pub(super) fn read_again(
    places: &Places,
    locked: &Locked,
    before: &Before,
    did_not: &str,
) -> Result<Again, Stop> {
    let id = before.current.id.as_str();
    let id_shown = shown(id);
    let again = format!("{did_not}; run the command again");
    let now = locked.standing(places).map_err(stop(did_not))?;
    if now.outside_change() {
        return refuse(crate::user::outside_words(places, did_not));
    }
    if now.file.problem.is_some() || now.file.sha256 != before.standing.file.sha256 {
        return refuse(format!(
            "{USER_ACCOUNTS_FILE} changed while this command waited at its prompt, so the change was built on what the file no longer holds. {again}"
        ));
    }
    // A record written since is a change, unless it is a note of the write
    // this lock just settled (its bytes are what the sentence was built on).
    let since = key_use::notes_after(places, id, before.record_seq).map_err(stop(did_not))?;
    if since.iter().any(|e| !locked.settled.contains(e)) {
        return refuse(format!(
            "this Mac's confirmation of '{id_shown}' changed while this command waited. {again}"
        ));
    }
    // Review fix Adversarial 6: the app's own ports (and the reserved
    // local Accounts'), again.
    not_a_taken_port(places, before.endpoint, did_not)?;
    // The address path stands on the live record the sentence showed: the
    // same record (sequence and destination) under the lock (review
    // follow-up).
    let (live, _) = key_use::record_state(places, id).map_err(stop(did_not))?;
    let same = |a: &Option<(Destination, i64)>, b: &Option<(Destination, i64)>| match (a, b) {
        (Some((x, i)), Some((y, j))) => i == j && x.replaces() == y.replaces() && x.key == y.key,
        (None, None) => true,
        _ => false,
    };
    if before.kind == Kind::Address && !same(before.live, &live) {
        return refuse(format!(
            "this Mac's confirmation of '{id_shown}' changed while this command waited. {again}"
        ));
    }
    // Story 4.48: a write this lock settled may have moved the record.
    if before.kind == Kind::Key {
        let live = live.as_ref().map(|(d, _)| d);
        if let Some(why) =
            moved_words(places, before.current, before.endpoint, live).map_err(stop(did_not))?
        {
            return refuse(format!("{why}. {did_not}"));
        }
    }
    let scan = crate::user::scan(places, id);
    if before.command_line {
        no_owner_child(&scan, "change", did_not)?;
    }
    if scan.uses != before.scan.uses || scan.unreachable != before.scan.unreachable {
        return refuse(format!(
            "what names the Account '{id_shown}', or which projects this Mac could not reach, changed while this command waited (now named by {}). {again}",
            scan.uses_words()
        ));
    }
    let Some(built_on) = now.file.sha256.clone() else {
        return refuse(format!("{USER_ACCOUNTS_FILE} is gone. {again}"));
    };
    let references: Vec<String> = scan
        .uses
        .iter()
        .map(|(root, u)| format!("{}:{u}", root.display()))
        .collect();
    Ok(Again {
        file: now.file,
        built_on,
        live,
        references: references.join(", "),
    })
}

/// A confirmed change that replaces the key: a provider change, a first
/// confirmation or a key replacement.
pub(super) struct NewEntry<'a> {
    pub(super) kind: Kind,
    pub(super) id: &'a str,
    pub(super) provider: &'a str,
    pub(super) endpoint: &'a AccountEndpoint,
    pub(super) again: &'a Again,
    /// What the file changes by; `None` when it already holds it all.
    pub(super) edit: Option<ConfigEdit>,
    /// Where a change cut short is finished: "until you finish …".
    pub(super) finish: &'a str,
    /// What the new-key check said, when there was one to make (story 5.21:
    /// the card's; the command makes none).
    pub(super) key_check: Option<&'a str>,
}

/// The three steps that replace a key, under `user.lock`: the old
/// confirmation ends; the Keychain entry is deleted and set, never read, and
/// what the new key is for is recorded; the file, its History entry (given
/// back) and the new confirmation commit together. The words of a failure
/// say what was done and where to finish.
pub(super) fn replace_entry(
    places: &Places,
    locked: &Locked,
    secrets: &dyn SecretStore,
    new: NewEntry,
    key: SecretString,
) -> Result<HistoryEntry, Stop> {
    let NewEntry {
        kind,
        id,
        provider,
        endpoint,
        again,
        edit,
        finish,
        key_check,
    } = new;
    let id_shown = shown(id);
    let built_on = &again.built_on;
    // `replaces` is the live record now (a write this lock settled may have
    // committed one).
    let replaces = again
        .live
        .as_ref()
        .map_or_else(|| "none".to_string(), |(d, _)| d.replaces());
    let destination = [
        ("key_for_provider", provider.to_string()),
        ("key_for_scheme", endpoint.scheme.to_string()),
        ("key_for_host", endpoint.host.clone()),
        ("key_for_port", endpoint.port.to_string()),
    ];
    // (1) The removal on its own.
    let reason = if kind == Kind::Key {
        key_use::KEY_REPLACED
    } else {
        key_use::PROVIDER_CHANGE
    };
    let mut args = vec![
        ("kind", "account_removed".to_string()),
        ("reason", reason.to_string()),
    ];
    args.extend(destination.iter().cloned());
    let removed = note("config.narrowed", id, args);
    if let Err(e) =
        locked
            .history
            .record_config_notes(&owner(), USER_ACCOUNTS_FILE, built_on, &[removed])
    {
        drop(key);
        return refuse(format!(
            "the old confirmation of '{id_shown}' could not be ended ({e}). {NOT_CHANGED_NOR_STORED}; run the command again"
        ));
    }
    let ended = format!(
        "Its old confirmation has ended, so no key is used for '{id_shown}' until you finish {finish} (typing a new key again)"
    );
    // (2) The Keychain entry replaced: deleted, then set; never read.
    if let Err(e) = secrets.delete(id) {
        drop(key);
        return refuse(format!(
            "the old key of '{id_shown}' could not be deleted from the Keychain ({e}), so the Keychain entry was not replaced and the new key was not stored. {ended}"
        ));
    }
    if let Err(e) = secrets.set(id, key) {
        return refuse(format!(
            "the new key of '{id_shown}' could not be stored in the Keychain ({e}); the old key was deleted. {ended}"
        ));
    }
    // From here the Keychain entry holds the new key: every refusal says so.
    let replaced = format!(
        "The Keychain entry for '{id_shown}' was replaced: it holds the new key you typed (the old key was deleted). {ended}"
    );
    // The key now held, and for where (review fix G-keyfor): grants nothing.
    let mut args = vec![("kind", "account_key_set".to_string())];
    args.extend(destination.iter().cloned());
    if let Some(url) = endpoint
        .written()
        .filter(|u| !am_config::looks_like_a_secret(u))
    {
        args.push(("key_for_base_url", url.to_string()));
    }
    let key_set = note("config.narrowed", id, args);
    if let Err(e) =
        locked
            .history
            .record_config_notes(&owner(), USER_ACCOUNTS_FILE, built_on, &[key_set])
    {
        return refuse(format!(
            "what the new key of '{id_shown}' is for could not be recorded ({e}). {replaced}"
        ));
    }
    // (3) The file with its History entry and, in its transaction, the new
    // confirmation (review fix G-record; an entry whose before equals its
    // after when the file already holds the values).
    let mut args = vec![
        ("kind", "account_added".to_string()),
        ("provider", provider.to_string()),
        ("scheme", endpoint.scheme.to_string()),
        ("host", endpoint.host.clone()),
        ("port", endpoint.port.to_string()),
        ("references", again.references.clone()),
        ("key", "stored".to_string()),
        ("replaces", replaces),
        ("confirmation", "typed_id_yes_new_key".to_string()),
    ];
    args.extend(key_check.map(|said| ("key_check", said.to_string())));
    let added = note("config.widened", id, args);
    let written = match edit {
        None => locked
            .writer
            .apply_unchanged_with_audit(owner(), built_on, vec![added]),
        Some(edit) => locked.writer.apply_with_audit_confirmed(
            owner(),
            edit,
            built_on,
            vec![added],
            &WideningConsent::typed_account_ids([id.to_string()]),
        ),
    };
    written.or_else(|e| {
        let why = write_words(&e);
        if kind == Kind::Key {
            // The file holds the same bytes either way.
            return refuse(format!(
                "the replacement of the key of '{id_shown}' did not finish: {why}. {USER_ACCOUNTS_FILE} is as it was. {replaced}"
            ));
        }
        refuse(match written_pending(places, locked.history.as_ref()) {
            Some(true) => format!(
                "the new values of '{id_shown}' were written to {USER_ACCOUNTS_FILE}, but the write did not finish: {why}. Its History entry and confirmation are recorded the next time an Account command takes this Mac's Accounts lock. The Keychain entry for '{id_shown}' was replaced: it holds the new key you typed (the old key was deleted)"
            ),
            Some(false) => format!(
                "the new values of '{id_shown}' were not written: {why}. This command did not change {USER_ACCOUNTS_FILE}. {replaced}"
            ),
            None => format!(
                "the write of '{id_shown}' stopped ({why}), and this Mac's user store could not be read to tell whether {USER_ACCOUNTS_FILE} was written. {replaced}"
            ),
        })
    })
}

/// `change`. `replace_key` is story 4.48's `--new-key`, which the command
/// line accepts with no other flag only.
pub(super) fn change(
    mut ctx: AccountsContext,
    id: &str,
    provider_flag: Option<&str>,
    base_url_flag: Option<&str>,
    no_key: bool,
    replace_key: bool,
    out: &mut dyn Write,
) -> Result<(), Stop> {
    super::require_terminal(&ctx, "change", NOT_CHANGED)?;
    // A refused provider is not repeated: it is never echoed.
    if provider_flag.is_some_and(|p| !is_model_provider(p)) {
        return refuse(format!(
            "the `--provider` given is not a model provider; an Account is changed from the command line to {CHANGE_PROVIDERS} only. {NOT_CHANGED}"
        ));
    }
    // Story 4.43 (DR-274): not into an Ollama Account in this version.
    if provider_flag == Some(super::OLLAMA_PROVIDER) {
        return refuse(format!(
            "an Account is not changed into an ollama Account from the command line in this version; add a new one on {CARD}. {NOT_CHANGED}"
        ));
    }
    let places = ctx.places.clone();
    let standing = stand(&places, NOT_CHANGED)?;
    let id_shown = shown(id);
    let current = target(&standing, id, replace_key)?;
    // A key pasted into the address is never shown, recorded or written
    // (review follow-up): refused before anything else reads it.
    if base_url_flag.is_some_and(holds_a_key) {
        return refuse(format!(
            "the `--base-url` given holds a secret-looking value (a key prefix such as `sk-`); a key is never part of an address, it is typed at the hidden key prompt. {NOT_CHANGED}"
        ));
    }
    // An interrupted provider change (review fix Adversarial 1): with no
    // flags, `change` finishes it at the destination its key was typed for
    // (never with `--no-key`, which types no key, nor with `--new-key`,
    // which stays at the file's destination).
    let pending = if !no_key && !replace_key && provider_flag.is_none() && base_url_flag.is_none() {
        key_use::pending_change(&places, id).map_err(stop(NOT_CHANGED))?
    } else {
        None
    };
    // The new values: a flag, or the file's for what the flags leave out
    // (no `base_url` once the provider changes).
    let new_provider = provider_flag
        .or(pending.as_ref().map(|p| p.dest.provider.as_str()))
        .unwrap_or(&current.provider)
        .to_string();
    let (new_base, flag) = match (base_url_flag, &pending) {
        (Some(url), _) => (Some(url), "--base-url"),
        (None, Some(p)) => (p.base_url.as_deref(), "base_url"),
        (None, None) if new_provider == current.provider => {
            (current.base_url.as_deref(), "base_url")
        }
        (None, None) => (None, "--base-url"),
    };
    let endpoint = endpoint_of(&new_provider, new_base, flag).map_err(stop(NOT_CHANGED))?;
    // The app's own ports and the reserved local Accounts' (story 2.10,
    // review K4), as `add` refuses them.
    not_a_taken_port(&places, &endpoint, NOT_CHANGED)?;
    // The live confirmation record decides the path, and the old values.
    // Both from one read of the notes (review follow-up).
    let (live, record_seq) = key_use::record_state(&places, id).map_err(stop(NOT_CHANGED))?;
    let old = match &live {
        Some((d, _)) => Old::of(d),
        None => {
            let e = endpoint_of(&current.provider, current.base_url.as_deref(), "base_url")
                .map_err(stop(NOT_CHANGED))?;
            Old {
                provider: current.provider.clone(),
                scheme: e.scheme.to_string(),
                host: e.host.clone(),
                port: e.port.to_string(),
                key: am_config::key_state(&current),
            }
        }
    };
    let address = !replace_key
        && live
            .as_ref()
            .is_some_and(|(d, _)| d.provider == new_provider);
    if replace_key {
        key_is_replaceable(&places, &current, &endpoint, live.as_ref().map(|(d, _)| d))?;
    }
    // A confirmed keyless Account (story 2.10) never becomes remote.
    if live.is_some() && old.key == KeyState::None && !endpoint.loopback {
        return refuse(format!(
            "the Account '{id_shown}' has no key, and an Account with no key stays on this Mac; a remote endpoint needs an Account with a key. {NOT_CHANGED}"
        ));
    }
    // Story 2.10: `--no-key` only on this Mac, and never drops the key of
    // an address change (a key state changes only where a key would be
    // replaced).
    if no_key {
        if let Some(why) = no_key_refusal(&new_provider, &endpoint, NOT_CHANGED) {
            return refuse(why);
        }
        if address && old.key == KeyState::Stored {
            return refuse(format!(
                "`--no-key` is not accepted for a new address of '{id_shown}': an address change keeps the key state, and '{id_shown}' has a key. {NOT_CHANGED}; to drop its key, remove the Account and add it again with no key on {CARD}"
            ));
        }
    }
    // The key state the change writes: an address change keeps the
    // confirmed one; otherwise a new key, or none with `--no-key`.
    let new_key_state = match (address, no_key) {
        (true, _) => old.key,
        (false, true) => KeyState::None,
        (false, false) => KeyState::Stored,
    };
    // A key replacement never edits the file (story 4.48).
    let file_holds =
        replace_key || holds(&standing.file, id, &new_provider, &endpoint, new_key_state);
    if address
        && file_holds
        && live
            .as_ref()
            .is_some_and(|(d, _)| d.names(&new_provider, &endpoint))
    {
        return refuse(format!(
            "the Account '{id_shown}' is already confirmed for {}, as {USER_ACCOUNTS_FILE} holds it; there is nothing to change. Give `--provider` or `--base-url` for a new destination. {NOT_CHANGED}",
            new_words(&new_provider, &endpoint)
        ));
    }
    let scan = crate::user::scan(&places, id);
    no_owner_child(&scan, "change", NOT_CHANGED)?;

    // The sentence. A key-state repair keeps its endpoint and says so; a
    // change of the base URL's path is a new endpoint (DR-312), compared
    // as a project records a destination (review round 1 of PR 238: the
    // path with a trailing `/` trimmed; the host lowercased). The file's
    // `base_url` is what the app last wrote, as an outside change is
    // refused above.
    let old_path = endpoint_of(&current.provider, current.base_url.as_deref(), "base_url")
        .ok()
        .map(|e| e.path());
    let same_endpoint = old.scheme == endpoint.scheme
        && old.host == endpoint.host
        && old.port == endpoint.port.to_string()
        && old_path == Some(endpoint.path());
    let target = if same_endpoint { "same" } else { "new" };
    let how = if address && old.key == KeyState::None {
        format!(
            "The provider stays {new_provider} and the Account stays keyless: its calls to the {target} endpoint, {}, carry no credential. No key is asked for, and no Keychain entry is read or changed.",
            endpoint.base_url
        )
    } else if address {
        format!(
            "The provider stays {new_provider}: the key stored under '{id_shown}' in this Mac's Keychain will now be sent to the {target} endpoint, {}. No key is asked for, and the Keychain entry is not read or changed.",
            endpoint.base_url
        )
    } else {
        let why = if live.is_some() {
            "The provider changes".to_string()
        } else {
            format!(
                "'{id_shown}' has no confirmation on this Mac (it was never confirmed, was moved here unconfirmed, was removed, or an earlier change did not finish), so this confirms it"
            )
        };
        if no_key {
            format!(
                "{why}, with no key: its calls go to {} and carry no credential. No key is asked for, and no Keychain entry is read, changed or deleted.",
                endpoint.goes_to()
            )
        } else {
            let held = match &pending {
                Some(p) => format!(
                    " This Mac's Keychain entry for '{id_shown}' already holds a key typed for {} by an earlier change that did not finish; it is replaced by the key you type now.",
                    p.dest.words()
                ),
                None => String::new(),
            };
            format!(
                "{why}: the key stored under '{id_shown}' will not be sent to the new provider. After you confirm, you type a new key now, and the old key is deleted from this Mac's Keychain and not kept.{held}"
            )
        }
    };
    let from = if live.is_some() {
        "confirmed now"
    } else {
        "in the file, not confirmed"
    };
    let named = if scan.uses.is_empty() {
        "Nothing in the projects this Mac knows names it.".to_string()
    } else {
        // Verify-only low on PR 238: a project is held only when its
        // recorded destination moves (a new endpoint, or a provider change
        // or first confirmation), so only then does the sentence say so.
        let held = if !same_endpoint || !address {
            " Each is held until a person confirms the new destination there (Reload)."
        } else {
            ""
        };
        format!(
            "Named by, and moved by this change: {}.{held}",
            scan.uses_words()
        )
    };
    let unchecked = not_checked(&scan.unreachable_words(ctx.identity.as_ref()));
    let sentence = if replace_key {
        let first = also_confirms(live.is_some());
        let named = if scan.uses.is_empty() {
            named
        } else {
            format!(
                "Named by, and using the new key from now on: {}.",
                scan.uses_words()
            )
        };
        format!(
            "Replacing the key of the Account '{id_shown}' on this Mac, for every project.\n  {} ({from})\nIts provider and its endpoint stay as they are.{first} After you confirm, you type a new key now, and the key stored under '{id_shown}' is deleted from this Mac's Keychain and not kept. The old key still works at the provider until you revoke it there. {named}{unchecked}\nTo confirm, type the Account's id ({id_shown}) within 2 minutes: ",
            new_words(&new_provider, &endpoint)
        )
    } else {
        format!(
            "Changing the Account '{id_shown}' on this Mac, for every project.\n  from: {} ({from})\n  to:   {}\n{how} {named}{unchecked}\nTo confirm, type the Account's id ({id_shown}) within 2 minutes: ",
            old.words(),
            new_words(&new_provider, &endpoint)
        )
    };
    // Owner answer (a), 2026-11-29 (AD-15): before any read, prompt or
    // Keychain call, a sentence the redaction layer would change is refused
    // in words, never shown masked.
    if !shown_whole(&sentence) {
        return refuse(not_shown_whole(NOT_CHANGED));
    }
    ctx.terminal.show(&sentence);
    let typed = read_answer(&mut ctx, "the Account's id", NOT_CHANGED)?;
    if typed.trim() != id {
        return refuse(format!(
            "what was typed is not the Account's id '{id_shown}'. {NOT_CHANGED}"
        ));
    }
    ctx.terminal
        .show("Type yes to make this change (any other answer changes nothing): ");
    let answer = read_answer(&mut ctx, "yes", NOT_CHANGED)?;
    if answer.trim() != "yes" {
        return refuse(format!(
            "the change was not confirmed (`yes` was not typed). {NOT_CHANGED}"
        ));
    }
    let new_key = if address || no_key {
        None
    } else {
        Some(read_new_key(
            &mut ctx,
            &format!("New key for '{id_shown}' (not shown as you type or paste it): "),
            &new_provider,
            NOT_CHANGED_NOR_STORED,
        )?)
    };

    // Under `user.lock`: the file, the Account's records and the scan again.
    let did_not = if address || no_key {
        NOT_CHANGED
    } else {
        NOT_CHANGED_NOR_STORED
    };
    let locked = lock(&places, did_not, out)?;
    let again = format!("{did_not}; run the command again");
    let kind = match (replace_key, address) {
        (true, _) => Kind::Key,
        (false, true) => Kind::Address,
        (false, false) => Kind::Provider,
    };
    let before = Before {
        kind,
        command_line: true,
        standing: &standing,
        current: &current,
        endpoint: &endpoint,
        live: &live,
        record_seq,
        scan: &scan,
    };
    let now = read_again(&places, &locked, &before, did_not)?;
    if ctx.terminal.interrupted() {
        return Err(interrupted(did_not));
    }
    let built_on = now.built_on.clone();
    // Built before any Keychain call, so no refusal after it is about the
    // edit.
    let edit = if file_holds {
        None
    } else {
        Some(
            am_config::change_account_edit(
                &now.file,
                id,
                &new_provider,
                endpoint.written(),
                new_key_state,
            )
            .ok_or_else(|| {
                Stop(
                    EXIT_ERRORS,
                    format!("there is no Account '{id_shown}' on this Mac any more. {again}"),
                )
            })?,
        )
    };
    // Every check of the write (a secret-looking value, an error it adds)
    // runs now, before anything is recorded or the Keychain is touched
    // (review follow-up).
    if let Some(edit) = &edit
        && let Err(e) = locked.writer.check_edit(edit.clone(), &built_on)
    {
        return refuse(format!(
            "the change of '{id_shown}' cannot be written to {USER_ACCOUNTS_FILE}: {}. {did_not}",
            write_words(&e)
        ));
    }

    let Some(key) = new_key else {
        // Address change, or (story 2.10) a confirmation with no key: no
        // Keychain call; the records with the write.
        let notes = if address {
            let args = vec![
                ("kind", "account_changed".to_string()),
                ("old_provider", old.provider.clone()),
                ("old_scheme", old.scheme.clone()),
                ("old_host", old.host.clone()),
                ("old_port", old.port.clone()),
                ("new_provider", new_provider.clone()),
                ("new_scheme", endpoint.scheme.to_string()),
                ("new_host", endpoint.host.clone()),
                ("new_port", endpoint.port.to_string()),
                ("references", now.references),
                ("key", old.key.recorded().to_string()),
                ("confirmation", "typed_id_yes".to_string()),
            ];
            vec![note("config.widened", id, args)]
        } else {
            // The old confirmation ends and the new one starts in the
            // write's transaction: no Keychain step sits between them, and
            // no key is replaced (so no `key_for_…`).
            let removed = vec![
                ("kind", "account_removed".to_string()),
                ("reason", "provider_change".to_string()),
            ];
            let replaces = now
                .live
                .as_ref()
                .map_or_else(|| "none".to_string(), |(d, _)| d.replaces());
            let added = vec![
                ("kind", "account_added".to_string()),
                ("provider", new_provider.clone()),
                ("scheme", endpoint.scheme.to_string()),
                ("host", endpoint.host.clone()),
                ("port", endpoint.port.to_string()),
                ("references", now.references),
                ("key", KeyState::None.recorded().to_string()),
                ("replaces", replaces),
                ("confirmation", "typed_id_yes_new_key".to_string()),
            ];
            vec![
                note("config.narrowed", id, removed),
                note("config.widened", id, added),
            ]
        };
        // The confirmation commits with its History entry (review fix
        // G-record): an entry whose before equals its after when the file
        // already holds the values.
        let written = match edit {
            None => locked
                .writer
                .apply_unchanged_with_audit(owner(), &built_on, notes),
            // Story 4.17 (AD-15): the typed id confirms this Account's
            // widening only.
            Some(edit) => locked.writer.apply_with_audit_confirmed(
                owner(),
                edit,
                &built_on,
                notes,
                &WideningConsent::typed_account_ids([id.to_string()]),
            ),
        };
        let entry = {
            match written {
                Ok(entry) => format!("History entry {}", entry.id),
                Err(e) => {
                    let why = write_words(&e);
                    return refuse(match written_pending(&places, locked.history.as_ref()) {
                        Some(true) => format!(
                            "the change of '{id_shown}' was written to {USER_ACCOUNTS_FILE}, but the write did not finish: {why}. Its History entry and confirmation are recorded the next time an Account command takes this Mac's Accounts lock"
                        ),
                        Some(false) => format!(
                            "the Account '{id_shown}' was not changed: {why}. This command did not change {USER_ACCOUNTS_FILE} and made no Keychain call"
                        ),
                        None => format!(
                            "the change of '{id_shown}' stopped ({why}), and this Mac's user store could not be read to tell whether {USER_ACCOUNTS_FILE} was written; `agentic accounts list` shows what it holds"
                        ),
                    });
                }
            }
        };
        let said = match (address, old.key) {
            (false, _) => format!(
                "confirmed the Account '{id_shown}' for {} with no key ({entry}); its calls carry no credential, and no Keychain entry was read or changed",
                new_words(&new_provider, &endpoint)
            ),
            (true, KeyState::None) => format!(
                "changed the Account '{id_shown}' to {} ({entry}); it stays keyless, and its calls carry no credential",
                new_words(&new_provider, &endpoint)
            ),
            (true, KeyState::Stored) => format!(
                "changed the Account '{id_shown}' to {} ({entry}); the key the Keychain holds for it now goes there",
                new_words(&new_provider, &endpoint)
            ),
        };
        let _ = writeln!(out, "agentic: {said}");
        return Ok(());
    };

    // Provider change, first confirmation or key replacement.
    let finish = match endpoint.written() {
        _ if replace_key => format!("agentic accounts change {id_shown} --new-key"),
        Some(url) => {
            format!("agentic accounts change {id_shown} --provider {new_provider} --base-url {url}")
        }
        None => format!("agentic accounts change {id_shown} --provider {new_provider}"),
    };
    let new = NewEntry {
        kind,
        id,
        provider: &new_provider,
        endpoint: &endpoint,
        again: &now,
        edit,
        finish: &format!("with `{finish}`"),
        key_check: None,
    };
    replace_entry(&places, &locked, ctx.secrets.as_ref(), new, key)?;
    if replace_key {
        let _ = writeln!(
            out,
            "agentic: replaced the key of the Account '{id_shown}', {}: the new key is in the Keychain and the old one was deleted from it; nothing else changed\nagentic: the old key still works at the provider until you revoke it there",
            new_words(&new_provider, &endpoint)
        );
        return Ok(());
    }
    let _ = writeln!(
        out,
        "agentic: confirmed the Account '{id_shown}' for {} with a new key in the Keychain; the old key was deleted ({})",
        new_words(&new_provider, &endpoint),
        places.user.accounts_file().display()
    );
    Ok(())
}

/// Story 4.48 (AD-15 *Key shape*, DR-420): the key typed at the hidden
/// `prompt` for an Account of `provider`. Every prompt that takes a new key
/// reads it here (`add`, a provider change, a first confirmation,
/// `--new-key`), before anything is written or the Keychain is touched;
/// `add`'s stored-key check takes no new key and does not come here.
///
/// The whitespace around it is trimmed. What is left is refused when it
/// holds whitespace, a control or invisible character or a quote (a pasted
/// command line, say). Without the known prefix of its provider it gets a warning and is
/// accepted only after a typed `yes`. No message repeats the value, a part
/// of it or its length. `did_not` is what a refusal says was not done.
pub(super) fn read_new_key(
    ctx: &mut AccountsContext,
    prompt: &str,
    provider: &str,
    did_not: &str,
) -> Result<SecretString, Stop> {
    ctx.terminal.show(prompt);
    let typed = match ctx.terminal.read_secret() {
        Ok(key) => key,
        Err(TerminalError::Interrupted) => return Err(interrupted(did_not)),
        Err(e) => return refuse(format!("no key was read ({e}). {did_not}")),
    };
    let key = SecretString::new(typed.expose_secret().trim().to_string());
    drop(typed);
    if key.expose_secret().is_empty() {
        return refuse(format!("no key was typed. {did_not}"));
    }
    if !has_key_characters(key.expose_secret()) {
        return refuse(format!(
            "what was typed is not a key: it holds a space, a quote, or a control or invisible character, which no key does (a command or other text may have been pasted). It is not shown here. {did_not}; copy the key again, then run the command again"
        ));
    }
    if let Some(starts) = missing_prefix(provider, key.expose_secret()) {
        // Only an answer typed after the warning counts, never the rest of
        // a paste.
        ctx.terminal.discard_typed_ahead();
        ctx.terminal.show(&format!(
            "Warning: what you typed does not look like an {provider} key, which {starts}. It is not shown here.\nType yes to store it anyway (any other answer stores nothing): "
        ));
        let answer = read_answer(ctx, "yes", did_not)?;
        if answer.trim() != "yes" {
            return refuse(format!(
                "the key was not stored, because it does not look like an {provider} key and `yes` was not typed. {did_not}"
            ));
        }
    }
    Ok(key)
}

/// False when `key` holds whitespace, a control character, a character
/// nobody can see (zero-width, bidi, format; `am_domain::text::is_hidden`,
/// review round 1) or a quote (straight, a backtick, or typographic).
pub(super) fn has_key_characters(key: &str) -> bool {
    const QUOTES: [char; 9] = [
        '"', '\'', '`', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{ab}', '\u{bb}',
    ];
    !key.chars().any(|c| {
        c.is_whitespace() || c.is_control() || am_domain::text::is_hidden(c) || QUOTES.contains(&c)
    })
}

/// How a key of `provider` starts, when `key` does not start so; `None`
/// when it does, or for a provider with no known prefix.
pub(super) fn missing_prefix(provider: &str, key: &str) -> Option<&'static str> {
    let anthropic = key.starts_with("sk-ant-");
    match provider {
        super::ANTHROPIC if !anthropic => Some("starts with `sk-ant-`"),
        super::OPENAI if anthropic || !key.starts_with("sk-") => {
            Some("starts with `sk-` (and not with `sk-ant-`, an Anthropic key)")
        }
        _ => None,
    }
}

/// One line typed within 2 minutes: the id or `yes`. `did_not` is what a
/// refusal says was not done.
pub(super) fn read_answer(
    ctx: &mut AccountsContext,
    what: &str,
    did_not: &str,
) -> Result<String, Stop> {
    match ctx.terminal.read_line(Some(CONFIRM_WITHIN)) {
        Ok(line) => Ok(line),
        Err(TerminalError::TimedOut) => {
            ctx.terminal.show("\n");
            refuse(format!("{what} was not typed within 2 minutes. {did_not}"))
        }
        Err(TerminalError::Interrupted) => {
            ctx.terminal.show("\n");
            Err(interrupted(did_not))
        }
        Err(e) => refuse(format!("{what} was not typed ({e}). {did_not}")),
    }
}
