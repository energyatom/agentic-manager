//! Changing where an Account's calls go, and confirming it on this Mac, from
//! its card (story 5.5b; AD-12, AD-15 *Change*, *New-key check*, AD-17).
//!
//! [`plan`] writes nothing, makes no Keychain call and sends nothing. It
//! gives the old and the new destination side by side, the sentence the
//! person confirms, and a hash of everything it read (the binding). The path
//! follows from the Account's live confirmation record (its latest
//! `account_added` or `account_changed`, with no `account_removed` or
//! `account_listed` after it):
//!
//! - **Address change** (a live record, the same provider): the key state is
//!   kept, and the Keychain is not touched. The file, its History entry and
//!   `account_changed` commit together.
//! - **Provider change or first confirmation** (another provider, or no live
//!   record): a new key is typed, checked at the new endpoint with no lock
//!   held, and takes the old one's place in the three steps of
//!   [`change::replace_entry`]. With neither provider nor address given, it
//!   is made where an unfinished change was going, else where the file says.
//! - **With no key** (an OpenAI-compatible server on this Mac only): as the
//!   last, with no key and no Keychain call; `account_removed` and
//!   `account_added` commit with the write.
//!
//! [`change`] is the confirmed second call. In order, and the first that
//! fails ends it with nothing written: a person asks; the same plan still
//! gives the same binding; the key can be a key, and the provider is asked
//! about it; then, under `user.lock`, what was read is read again
//! ([`change::read_again`]) and the write is checked, before any record or
//! Keychain call.
//!
//! A project whose recorded destination this moves is held until a person
//! confirms the new one there (AD-16); it never refuses the change.

use am_api::AccountDoneDto;
use am_config::{Account, AccountsFile, ConfigEdit};
use am_domain::widening::WideningConsent;
use am_domain::{Actor, AuditNote, HistoryEntry};
use am_server::{AccountRefusal, AccountRefusalKind as Kind, ChangeAsk, ChangeKey, NewKey};

use super::card::{Desk, blocking, digest, host_words, no, person_only, stopped};
use super::change::{
    self, Again, Before, NOT_CHANGED, NOT_CHANGED_NOR_STORED, NewEntry, new_words, note,
};
use super::key_check::{Outcome, check_new};
use super::*;
use crate::key_use::{CONFIRM, Destination, Unfinished};
use crate::runtime::owner;

/// Where the Account's calls go before the change, and its key state.
struct Old {
    provider: String,
    scheme: String,
    host: String,
    port: String,
    key: KeyState,
}

impl Old {
    fn of(
        live: Option<&Destination>,
        current: &Account,
        in_file: Option<&AccountEndpoint>,
    ) -> Option<Old> {
        if let Some(d) = live {
            return Some(Old {
                provider: d.provider.clone(),
                scheme: d.scheme.clone(),
                host: d.host.clone(),
                port: d.port.clone(),
                key: d.key_state(),
            });
        }
        in_file.map(|e| Old {
            provider: current.provider.clone(),
            scheme: e.scheme.to_string(),
            host: e.host.clone(),
            port: e.port.to_string(),
            key: am_config::key_state(current),
        })
    }

    fn words(&self) -> String {
        format!(
            "provider {} at {}://{}:{}",
            self.provider, self.scheme, self.host, self.port
        )
    }
}

pub(super) struct Plan {
    pub(super) sentence: String,
    pub(super) host_words: String,
    pub(super) from: String,
    pub(super) to: String,
    pub(super) key: ChangeKey,
    pub(super) binding: String,
    standing: Standing,
    current: Account,
    old: Old,
    provider: String,
    endpoint: AccountEndpoint,
    /// The same provider on a live record: the key state is kept.
    address: bool,
    /// The key state the change writes.
    key_state: KeyState,
    /// The file already holds every new value.
    file_holds: bool,
    live: Option<(Destination, i64)>,
    record_seq: i64,
    scan: Scan,
}

impl Plan {
    /// What a refusal of the confirmed change says was not done.
    fn did_not(&self) -> &'static str {
        did_not(self.key)
    }

    fn to_words(&self) -> String {
        new_words(&self.provider, &self.endpoint)
    }
}

fn did_not(key: ChangeKey) -> &'static str {
    match key {
        ChangeKey::New => NOT_CHANGED_NOR_STORED,
        ChangeKey::Kept | ChangeKey::None => NOT_CHANGED,
    }
}

fn failed(why: String) -> AccountRefusal {
    no(Kind::Failed, format!("{why}. {NOT_CHANGED}"))
}

fn invalid(why: impl std::fmt::Display) -> AccountRefusal {
    no(Kind::Invalid, format!("{why}. {NOT_CHANGED}"))
}

/// True when the file's entry for `id` already holds `provider`, the
/// `base_url` the endpoint writes and the key state `key`.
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

/// A provider or an address the change never takes; neither is repeated.
fn check_ask(ask: &ChangeAsk) -> Result<(), AccountRefusal> {
    match ask.provider.as_deref() {
        Some(OLLAMA_PROVIDER) => {
            return Err(invalid(format!(
                "an Account's provider is not changed to {OLLAMA_PROVIDER} in this version; add a new Ollama Account on {CARD}"
            )));
        }
        Some(p) if !is_model_provider(p) => {
            return Err(invalid(format!(
                "the provider given is not a model provider; an Account is changed to {FIRST_PROVIDERS} only"
            )));
        }
        _ => {}
    }
    if ask.base_url.as_deref().is_some_and(change::holds_a_key) {
        return Err(invalid(
            "the address given holds a secret-looking value (a key prefix such as `sk-`); a key is never part of an address, it is typed in the key field",
        ));
    }
    Ok(())
}

/// Why a change with no key is not made, or `None` when it may be.
fn keyless_refusal(id: &str, plan: &Shape) -> Option<String> {
    if !plan.endpoint.loopback {
        return Some(format!(
            "an Account with no key is only for an {OPENAI_COMPATIBLE} server on this Mac, at http://127.0.0.1:<port>: a remote endpoint always needs a key"
        ));
    }
    (plan.address && plan.old.key == KeyState::Stored).then(|| {
        format!(
            "a new address of '{id}' with no key is not accepted: a change of address keeps the key as it is, and '{id}' has one. To drop its key, remove the Account and add it again with no key"
        )
    })
}

/// What a change is, before its sentence is written.
struct Shape<'a> {
    old: &'a Old,
    provider: &'a str,
    endpoint: &'a AccountEndpoint,
    /// A live record stands.
    live: bool,
    address: bool,
    no_key: bool,
    /// The endpoint is the one it has, its path too.
    same_endpoint: bool,
    pending: Option<&'a Unfinished>,
}

impl Shape<'_> {
    /// What happens to the key, and where the calls go.
    fn how(&self, id: &str) -> String {
        let (provider, endpoint) = (self.provider, self.endpoint);
        let target = if self.same_endpoint { "same" } else { "new" };
        if self.address && self.old.key == KeyState::None {
            return format!(
                "The provider stays {provider} and the Account stays keyless: its calls to the {target} endpoint, {}, carry no credential. No key is asked for, and no Keychain entry is read or changed.",
                endpoint.base_url
            );
        }
        if self.address {
            return format!(
                "The provider stays {provider}: the key stored under '{id}' in this Mac's Keychain will now be sent to the {target} endpoint, {}. No key is asked for, and the Keychain entry is not read or changed.",
                endpoint.base_url
            );
        }
        let why = if self.live {
            "The provider changes".to_string()
        } else {
            format!(
                "'{id}' has no confirmation on this Mac (it was never confirmed, was moved here unconfirmed, was removed, or an earlier change did not finish), so this confirms it"
            )
        };
        if self.no_key {
            return format!(
                "{why}, with no key: its calls go to {} and carry no credential. No key is asked for, and no Keychain entry is read, changed or deleted.",
                endpoint.goes_to()
            );
        }
        let held = self.pending.filter(|p| p.key_set).map_or_else(String::new, |p| {
            format!(
                " This Mac's Keychain entry for '{id}' already holds a key typed for {} by an earlier change that did not finish; it is replaced by the key you type now.",
                p.dest.words()
            )
        });
        format!(
            "{why}: a key stored under '{id}' before will not be sent to {}. You type a new key now, and the old key is deleted from this Mac's Keychain and not kept.{held}",
            endpoint.goes_to()
        )
    }

    /// What names the Account, and whether it is held after this.
    fn named(&self, scan: &Scan) -> String {
        if scan.uses.is_empty() {
            return "Nothing in the projects this Mac knows names it.".to_string();
        }
        // A project is held only when its recorded destination moves.
        let held = if !self.same_endpoint || !self.address {
            " Each is held until a person confirms the new destination there (Reload)."
        } else {
            ""
        };
        format!(
            "Named by, and moved by this change: {}.{held}",
            scan.uses_words()
        )
    }
}

pub(super) fn plan(desk: &Desk, ask: &ChangeAsk) -> Result<Plan, AccountRefusal> {
    let (places, id) = (&desk.places, ask.id.as_str());
    check_ask(ask)?;
    let standing = stand(places, NOT_CHANGED).map_err(stopped(Kind::Failed))?;
    let known = am_config::is_config_id(id) && standing.file.has(id);
    if !reserved(id) && !known {
        return Err(no(
            Kind::NotFound,
            format!("on this Mac {}", no_such_account(NOT_CHANGED)),
        ));
    }
    let current = change::target(&standing, id, false).map_err(stopped(Kind::Invalid))?;
    // A change cut short goes on where its key was typed for, unless the
    // person says otherwise.
    let pending = if ask.no_key || ask.provider.is_some() || ask.base_url.is_some() {
        None
    } else {
        key_use::pending_change(places, id).map_err(failed)?
    };
    let provider = ask
        .provider
        .as_deref()
        .or(pending.as_ref().map(|p| p.dest.provider.as_str()))
        .unwrap_or(&current.provider)
        .to_string();
    // The file's address only while the provider stays.
    let base = match (&ask.base_url, &pending) {
        (Some(url), _) => Some(url.as_str()),
        (None, Some(p)) => p.base_url.as_deref(),
        (None, None) if provider == current.provider => current.base_url.as_deref(),
        (None, None) => None,
    };
    let endpoint = endpoint_of(&provider, base, "base_url").map_err(invalid)?;
    not_a_taken_port(places, &endpoint, NOT_CHANGED).map_err(stopped(Kind::Invalid))?;
    let in_file = endpoint_of(&current.provider, current.base_url.as_deref(), "base_url");
    let (live, record_seq) = key_use::record_state(places, id).map_err(failed)?;
    let old = Old::of(
        live.as_ref().map(|(d, _)| d),
        &current,
        in_file.as_ref().ok(),
    )
    .ok_or_else(|| {
        invalid(
            in_file
                .as_ref()
                .err()
                .map_or("its address cannot be read", String::as_str),
        )
    })?;
    let address = live.as_ref().is_some_and(|(d, _)| d.provider == provider);
    if live.is_some() && old.key == KeyState::None && !endpoint.loopback {
        return Err(invalid(format!(
            "the Account '{id}' has no key, and an Account with no key stays on this Mac; a remote endpoint needs an Account with a key"
        )));
    }
    let same_endpoint = old.scheme == endpoint.scheme
        && old.host == endpoint.host
        && old.port == endpoint.port.to_string()
        && in_file.as_ref().is_ok_and(|e| e.path() == endpoint.path());
    let shape = Shape {
        old: &old,
        provider: &provider,
        endpoint: &endpoint,
        live: live.is_some(),
        address,
        no_key: ask.no_key,
        same_endpoint,
        pending: pending.as_ref(),
    };
    if let Some(why) = ask.no_key.then(|| keyless_refusal(id, &shape)).flatten() {
        return Err(invalid(why));
    }
    let (key, key_state) = match (address, ask.no_key) {
        (true, _) if old.key == KeyState::Stored => (ChangeKey::Kept, KeyState::Stored),
        (true, _) | (false, true) => (ChangeKey::None, KeyState::None),
        (false, false) => (ChangeKey::New, KeyState::Stored),
    };
    let file_holds = holds(&standing.file, id, &provider, &endpoint, key_state);
    let to = new_words(&provider, &endpoint);
    if address
        && file_holds
        && live
            .as_ref()
            .is_some_and(|(d, _)| d.names(&provider, &endpoint))
    {
        return Err(invalid(format!(
            "the Account '{id}' is already confirmed for {to}, as {USER_ACCOUNTS_FILE} holds it; there is nothing to change. Give another provider or address"
        )));
    }
    let scan = crate::user::scan(places, id);
    let from = format!(
        "{} ({})",
        old.words(),
        if live.is_some() {
            "confirmed now"
        } else {
            "in the file, not confirmed"
        }
    );
    let sentence = format!(
        "Changing the Account '{id}' on this Mac, for every project. {} {}{}",
        shape.how(id),
        shape.named(&scan),
        not_checked(&scan.unreachable_words(desk.identity.as_ref()))
    );
    // A person confirms only what they can read whole (AD-15).
    if ![&sentence, &from, &to]
        .into_iter()
        .all(|shown| change::shown_whole(shown))
    {
        return Err(no(Kind::Invalid, change::not_shown_whole(NOT_CHANGED)));
    }
    let host_words = host_words(&endpoint);
    let binding = digest(&[
        &format!("{ask:?}"),
        &sentence,
        &host_words,
        &from,
        &to,
        &format!("{key:?}"),
        &format!("{:?}", standing.file.sha256),
        &format!("{:?}", scan.uses),
        &format!("{:?}", scan.unreachable),
        &record_seq.to_string(),
    ]);
    Ok(Plan {
        sentence,
        host_words,
        from,
        to,
        key,
        binding,
        standing,
        current,
        old,
        provider,
        endpoint,
        address,
        key_state,
        file_holds,
        live,
        record_seq,
        scan,
    })
}

/// The key as typed, once it can be used; `None` when none is asked for.
fn typed_key(plan: &Plan, new: NewKey) -> Result<Option<SecretString>, AccountRefusal> {
    if plan.key != ChangeKey::New {
        return match new.key {
            None => Ok(None),
            Some(_) => Err(invalid(
                "a key was sent, and none is asked for; it was dropped",
            )),
        };
    }
    let key = add::key_text(new.key, NOT_CHANGED_NOR_STORED)?;
    add::usual_start(
        &plan.provider,
        &key,
        new.looks_wrong_ok,
        NOT_CHANGED_NOR_STORED,
    )?;
    Ok(Some(key))
}

/// The confirmed change.
pub(super) async fn change(
    desk: Arc<Desk>,
    by: Actor,
    ask: ChangeAsk,
    binding: String,
    new: NewKey,
) -> Result<AccountDoneDto, AccountRefusal> {
    person_only(&by)?;
    let wanted = new.check;
    let on = desk.clone();
    let (plan, key) = blocking(move || {
        let plan = plan(&on, &ask).map_err(add::again)?;
        if plan.binding != binding {
            return Err(no(
                Kind::Changed,
                format!(
                    "something this was built on changed since you were shown it: this Mac's Accounts, this one's confirmation, or what names it. {}; start again to see how things are now",
                    plan.did_not()
                ),
            ));
        }
        let key = typed_key(&plan, new)?;
        Ok((plan, key))
    })
    .await?;
    let Some(key) = key else {
        return blocking(move || card::telling(|told| commit_kept(&desk, &plan, told))).await;
    };
    let checked = check_new(
        &desk,
        &plan.current.id,
        &plan.provider,
        &plan.endpoint,
        Some(&key),
        wanted,
    )
    .await?;
    blocking(move || card::telling(|told| commit_new_key(&desk, &plan, key, checked, told))).await
}

/// Under `user.lock`: what was read, again, and the edit, with every check
/// of its write made.
fn built(
    desk: &Desk,
    locked: &Locked,
    plan: &Plan,
) -> Result<(Again, Option<ConfigEdit>), AccountRefusal> {
    let (id, did_not) = (&plan.current.id, plan.did_not());
    let before = Before {
        kind: if plan.address {
            change::Kind::Address
        } else {
            change::Kind::Provider
        },
        command_line: false,
        standing: &plan.standing,
        current: &plan.current,
        endpoint: &plan.endpoint,
        live: &plan.live,
        record_seq: plan.record_seq,
        scan: &plan.scan,
    };
    let now = change::read_again(&desk.places, locked, &before, did_not)
        .map_err(stopped(Kind::Changed))?;
    if plan.file_holds {
        return Ok((now, None));
    }
    let edit = am_config::change_account_edit(
        &now.file,
        id,
        &plan.provider,
        plan.endpoint.written(),
        plan.key_state,
    )
    .ok_or_else(|| {
        no(
            Kind::Changed,
            format!(
                "there is no Account '{id}' on this Mac any more. {did_not}; run the command again"
            ),
        )
    })?;
    locked
        .writer
        .check_edit(edit.clone(), &now.built_on)
        .map_err(|e| {
            no(
                Kind::Invalid,
                format!(
                    "the change of '{id}' cannot be written to {USER_ACCOUNTS_FILE}: {}. {did_not}",
                    write_words(&e)
                ),
            )
        })?;
    Ok((now, Some(edit)))
}

/// The records of a change that asks for no key.
fn kept_notes(plan: &Plan, now: &Again) -> Vec<AuditNote> {
    let id = &plan.current.id;
    let (old, endpoint) = (&plan.old, &plan.endpoint);
    if plan.address {
        let args = vec![
            ("kind", "account_changed".to_string()),
            ("old_provider", old.provider.clone()),
            ("old_scheme", old.scheme.clone()),
            ("old_host", old.host.clone()),
            ("old_port", old.port.clone()),
            ("new_provider", plan.provider.clone()),
            ("new_scheme", endpoint.scheme.to_string()),
            ("new_host", endpoint.host.clone()),
            ("new_port", endpoint.port.to_string()),
            ("references", now.references.clone()),
            ("key", old.key.recorded().to_string()),
            ("confirmation", "typed_id_yes".to_string()),
        ];
        return vec![note("config.widened", id, args)];
    }
    // The old confirmation ends and the new one starts together: no key is
    // replaced, so no `key_for_…`.
    let removed = vec![
        ("kind", "account_removed".to_string()),
        ("reason", key_use::PROVIDER_CHANGE.to_string()),
    ];
    let replaces = now
        .live
        .as_ref()
        .map_or_else(|| "none".to_string(), |(d, _)| d.replaces());
    let added = vec![
        ("kind", "account_added".to_string()),
        ("provider", plan.provider.clone()),
        ("scheme", endpoint.scheme.to_string()),
        ("host", endpoint.host.clone()),
        ("port", endpoint.port.to_string()),
        ("references", now.references.clone()),
        ("key", KeyState::None.recorded().to_string()),
        ("replaces", replaces),
        ("confirmation", "typed_id_yes_new_key".to_string()),
    ];
    vec![
        note("config.narrowed", id, removed),
        note("config.widened", id, added),
    ]
}

/// An address change, or a confirmation with no key: no Keychain call.
fn commit_kept(
    desk: &Desk,
    plan: &Plan,
    told: &mut String,
) -> Result<AccountDoneDto, AccountRefusal> {
    let places = &desk.places;
    let id = &plan.current.id;
    let locked = card::lock(places, NOT_CHANGED, told)?;
    let (now, edit) = built(desk, &locked, plan)?;
    let notes = kept_notes(plan, &now);
    let written = match edit {
        None => locked
            .writer
            .apply_unchanged_with_audit(owner(), &now.built_on, notes),
        Some(edit) => locked.writer.apply_with_audit_confirmed(
            owner(),
            edit,
            &now.built_on,
            notes,
            &WideningConsent::typed_account_ids([id.clone()]),
        ),
    };
    let entry = written.map_err(|e| {
        let why = write_words(&e);
        no(
            Kind::Failed,
            match written_pending(places, locked.history.as_ref()) {
                Some(true) => format!(
                    "the change of '{id}' was written to {USER_ACCOUNTS_FILE}, but the write did not finish: {why}. Its History entry and confirmation are recorded by the next change to this Mac's Accounts"
                ),
                Some(false) => format!(
                    "the Account '{id}' was not changed: {why}. {USER_ACCOUNTS_FILE} is as it was, and no Keychain call was made"
                ),
                None => format!(
                    "the change of '{id}' stopped ({why}), and this Mac's user store could not be read to tell whether {USER_ACCOUNTS_FILE} was written; its card shows what it holds"
                ),
            },
        )
    })?;
    let to = plan.to_words();
    let said = match (plan.address, plan.old.key) {
        (false, _) => format!(
            "Confirmed the Account '{id}' for {to} with no key: its calls carry no credential, and no Keychain entry was read or changed."
        ),
        (true, KeyState::None) => format!(
            "Changed the Account '{id}' to {to}: it stays keyless, and its calls carry no credential."
        ),
        (true, KeyState::Stored) => format!(
            "Changed the Account '{id}' to {to}: the key this Mac's Keychain holds for it now goes there."
        ),
    };
    Ok(finished(id, said, &locked, entry, None))
}

/// A provider change or a first confirmation, with the new key.
fn commit_new_key(
    desk: &Desk,
    plan: &Plan,
    key: SecretString,
    checked: Outcome,
    told: &mut String,
) -> Result<AccountDoneDto, AccountRefusal> {
    let places = &desk.places;
    let id = &plan.current.id;
    let locked = card::lock(places, NOT_CHANGED_NOR_STORED, told)?;
    let (again, edit) = built(desk, &locked, plan)?;
    let new = NewEntry {
        kind: change::Kind::Provider,
        id,
        provider: &plan.provider,
        endpoint: &plan.endpoint,
        again: &again,
        edit,
        finish: &format!("with {CONFIRM} on {CARD}"),
        key_check: Some(&checked.recorded),
    };
    let entry = change::replace_entry(places, &locked, desk.secrets.as_ref(), new, key)
        .map_err(stopped(Kind::Failed))?;
    let said = checked
        .said
        .as_ref()
        .map_or_else(String::new, |s| format!(" {s}"));
    let words = format!(
        "Confirmed the Account '{id}' for {}: the new key is in this Mac's Keychain, and the old one was deleted from it.{said}",
        plan.to_words()
    );
    Ok(finished(id, words, &locked, entry, Some(checked)))
}

fn finished(
    id: &str,
    words: String,
    locked: &Locked,
    entry: HistoryEntry,
    checked: Option<Outcome>,
) -> AccountDoneDto {
    let (key_check, models) = match checked {
        Some(c) => (Some(c.recorded), c.models),
        None => (None, Vec::new()),
    };
    AccountDoneDto {
        id: id.to_string(),
        words: format!("{words}{}", card::settled(locked)),
        entry_id: Some(entry.id),
        models,
        key_check,
    }
}
