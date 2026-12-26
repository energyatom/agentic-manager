//! `agentic accounts change <id> --new-key` (story 4.48; AD-15 *Key
//! replacement*, *Terminal*, *Open*), and what every change of an Account
//! shares: the CLI's one form, the card's *Replace key…*
//! ([`super::replace_key`], story 5.21) and its *Change…* and *Confirm…*
//! ([`super::change_card`], story 5.5b, which took over every other form).
//!
//! `--new-key` replaces the key of a keyed Account and changes nothing else.
//! For one with no live record it is also its first confirmation, at the
//! destination the file holds. It never confirms a moved destination: when
//! the live record, or with none the unfinished one, names another
//! destination than the file ([`moved_words`]), it is refused before any
//! prompt, and again under the lock.
//!
//! Before any prompt, holding no lock: the terminal; the user store and an
//! outside change of the user file; the id ([`target`]); the endpoint; the
//! scan (no reachable project enables a child that runs as the owner). Then
//! the sentence, the id typed within 2 minutes, `yes`, and the new key at the
//! hidden prompt ([`read_new_key`]; the card checks its key by the same
//! [`has_key_characters`] and [`missing_prefix`]).
//!
//! Under `user.lock` the file's bytes, the Account's latest record and the
//! scan are read again ([`read_again`]): anything changed since refuses.
//! Then [`replace_entry`]: (1) `account_removed` (`reason: key_replaced`, or
//! `provider_change` for the card's change, with `key_for_…` the
//! destination) commits on its own; (2) the Keychain entry is deleted and the
//! new key set (never read, never updated in place), and `account_key_set`
//! (what the key was typed for; it grants nothing) is recorded; (3) the file,
//! its History entry and `account_added` (`replaces`,
//! `typed_id_yes_new_key`) commit together. A failure after (1) leaves the
//! Account with no live record, so no key is used until it is finished.

use std::collections::BTreeMap;
use std::io::Write;

use am_config::{Account, AccountsFile, ConfigEdit, KeyState, USER_ACCOUNTS_FILE};
use am_domain::widening::WideningConsent;
use am_domain::{AuditNote, HistoryEntry, SecretStore, SecretString, TerminalError};

use super::{
    AccountEndpoint, AccountsContext, CONFIRM_WITHIN, Stop, endpoint_of, interrupted,
    is_model_provider, lock, no_owner_child, not_a_taken_port, not_checked, refuse, reserved,
    stand, write_words, written_pending,
};
use crate::cli::EXIT_ERRORS;
use crate::key_use::{self, CARD, CONFIRM, Destination};
use crate::runtime::{Places, owner};
use crate::user::{Locked, Scan, Standing, shown};

/// What a refused `change` did not do, while no key has been read yet.
pub(super) const NOT_CHANGED: &str = "The Account was not changed and no key was read or stored";
/// What a refused `change` did not do, once a new key was typed.
pub(super) const NOT_CHANGED_NOR_STORED: &str = "The Account was not changed and no key was stored";

/// The one form of `change` the command line takes, as its refusals name it.
const NEW_KEY: &str = "change <id> --new-key";

pub(super) fn new_words(provider: &str, endpoint: &AccountEndpoint) -> String {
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
        "the key of '{0}' is not replaced: {recorded}, and {USER_ACCOUNTS_FILE} holds {1}, {2}. A new key never confirms another destination; first settle where its calls go with {CONFIRM} for '{0}' on {CARD}, which shows the old destination and the new",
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
            "the Account '{id_shown}' is a {} Account, not a model Account; only model Accounts are changed in this version. {NOT_CHANGED}",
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
            "the Account '{id_shown}' is an Ollama Account, which is not changed in this version; remove it and add it again at its new address on {CARD}. {NOT_CHANGED}"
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
        no_owner_child(&scan, NEW_KEY, did_not)?;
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
    /// the card's; the command makes none, and `crate::user` tells its
    /// record from the card's by that).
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
    // Story 5.5b: a change cut short before the key was set goes on at the
    // same address, path and all.
    let written_url = endpoint
        .written()
        .filter(|u| !am_config::looks_like_a_secret(u))
        .map(|url| ("key_for_base_url", url.to_string()));
    if kind != Kind::Key {
        args.extend(written_url.clone());
    }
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
    args.extend(written_url);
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
                "the new values of '{id_shown}' were written to {USER_ACCOUNTS_FILE}, but the write did not finish: {why}. Its History entry and confirmation are recorded with the next change to an Account on this Mac. The Keychain entry for '{id_shown}' was replaced: it holds the new key you typed (the old key was deleted)"
            ),
            Some(false) => format!(
                "the new values of '{id_shown}' were not written: {why}. {USER_ACCOUNTS_FILE} was not changed. {replaced}"
            ),
            None => format!(
                "the write of '{id_shown}' stopped ({why}), and this Mac's user store could not be read to tell whether {USER_ACCOUNTS_FILE} was written. {replaced}"
            ),
        })
    })
}

/// `change <id> --new-key` (story 4.48).
pub(super) fn new_key(mut ctx: AccountsContext, id: &str, out: &mut dyn Write) -> Result<(), Stop> {
    super::require_terminal(&ctx, NEW_KEY, NOT_CHANGED)?;
    let places = ctx.places.clone();
    let standing = stand(&places, NOT_CHANGED)?;
    let id_shown = shown(id);
    let current = target(&standing, id, true)?;
    let endpoint = endpoint_of(&current.provider, current.base_url.as_deref(), "base_url")
        .map_err(stop(NOT_CHANGED))?;
    // The app's own ports and the reserved local Accounts' (story 2.10,
    // review K4), as an add refuses them.
    not_a_taken_port(&places, &endpoint, NOT_CHANGED)?;
    // Both from one read of the notes (review follow-up).
    let (live, record_seq) = key_use::record_state(&places, id).map_err(stop(NOT_CHANGED))?;
    key_is_replaceable(&places, &current, &endpoint, live.as_ref().map(|(d, _)| d))?;
    let scan = crate::user::scan(&places, id);
    no_owner_child(&scan, NEW_KEY, NOT_CHANGED)?;

    let from = if live.is_some() {
        "confirmed now"
    } else {
        "in the file, not confirmed"
    };
    let named = if scan.uses.is_empty() {
        "Nothing in the projects this Mac knows names it.".to_string()
    } else {
        format!(
            "Named by, and using the new key from now on: {}.",
            scan.uses_words()
        )
    };
    let unchecked = not_checked(&scan.unreachable_words(ctx.identity.as_ref()));
    let first = also_confirms(live.is_some());
    let sentence = format!(
        "Replacing the key of the Account '{id_shown}' on this Mac, for every project.\n  {} ({from})\nIts provider and its endpoint stay as they are.{first} After you confirm, you type a new key now, and the key stored under '{id_shown}' is deleted from this Mac's Keychain and not kept. The old key still works at the provider until you revoke it there. {named}{unchecked}\nTo confirm, type the Account's id ({id_shown}) within 2 minutes: ",
        new_words(&current.provider, &endpoint)
    );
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
    let key = read_new_key(
        &mut ctx,
        &format!("New key for '{id_shown}' (not shown as you type or paste it): "),
        &current.provider,
        NOT_CHANGED_NOR_STORED,
    )?;

    // Under `user.lock`: the file, the Account's records and the scan again.
    let did_not = NOT_CHANGED_NOR_STORED;
    let locked = lock(&places, did_not, out)?;
    let before = Before {
        kind: Kind::Key,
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
    // A key replacement never edits the file (story 4.48).
    let new = NewEntry {
        kind: Kind::Key,
        id,
        provider: &current.provider,
        endpoint: &endpoint,
        again: &now,
        edit: None,
        finish: &format!("with `agentic accounts change {id_shown} --new-key`"),
        key_check: None,
    };
    replace_entry(&places, &locked, ctx.secrets.as_ref(), new, key)?;
    let _ = writeln!(
        out,
        "agentic: replaced the key of the Account '{id_shown}', {}: the new key is in the Keychain and the old one was deleted from it; nothing else changed\nagentic: the old key still works at the provider until you revoke it there",
        new_words(&current.provider, &endpoint)
    );
    Ok(())
}

/// Story 4.48 (AD-15 *Key shape*, DR-420): the key typed at the hidden
/// `prompt` for an Account of `provider`. Every prompt that takes a new key
/// reads it here, before anything is written or the Keychain is touched.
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
