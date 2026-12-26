//! Replacing an Account's key from its card (story 5.21; AD-12, AD-15 *Key
//! replacement*, AD-17): `agentic accounts change <id> --new-key` with the
//! new key checked first. The id, provider, endpoint and every reference
//! stay, and the Accounts file keeps its bytes.
//!
//! [`plan`] writes nothing, makes no Keychain call and sends nothing. It
//! makes the command's checks of the Account ([`change::target`],
//! [`change::key_is_replaceable`]), refuses an Account with no confirmation
//! on this Mac (which the command would also confirm), and gives the
//! sentence the person confirms with a hash of everything it read (the
//! binding).
//!
//! [`replace`] is the confirmed second call. In order, and the first that
//! fails ends it with nothing written: a person asks; the same plan still
//! gives the same binding; the key can be a key; the provider is asked about
//! it ([`super::key_check`]), with no lock held, unless the person chose not
//! to before any refusal; then, under `user.lock`, what was read is read
//! again ([`change::read_again`]), the confirmation too. Only then come the
//! command's three steps ([`change::replace_entry`]). One cut short after
//! its first step is finished by a new replacement, here or with the
//! command.

use am_api::AccountDoneDto;
use am_config::Account;
use am_domain::Actor;
use am_server::{AccountRefusal, AccountRefusalKind as Kind, NewKey, ReplaceAsk};

use super::card::{Desk, REPLACE, blocking, digest, host_words, no, person_only, stopped};
use super::change::{self, Before, NOT_CHANGED, NOT_CHANGED_NOR_STORED, NewEntry};
use super::key_check::{Outcome, check_new};
use super::*;
use crate::key_use::Destination;

pub(super) struct Plan {
    pub(super) sentence: String,
    pub(super) host_words: String,
    pub(super) binding: String,
    standing: Standing,
    current: Account,
    endpoint: AccountEndpoint,
    live: Option<(Destination, i64)>,
    record_seq: i64,
    scan: Scan,
}

fn failed(why: String) -> AccountRefusal {
    no(Kind::Failed, format!("{why}. {NOT_CHANGED}"))
}

/// What a new key on the card finishes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Finishes {
    Nothing,
    /// A replacement cut short, of an Account that was confirmed.
    Replacement,
    /// A first confirmation begun in a terminal with `--new-key`.
    TerminalConfirmation,
}

/// Owner, 2026-12-26: a confirmation begun in a terminal is finished on the
/// card only in these words, and by the person's own click.
fn finish_words(id: &str, endpoint: &AccountEndpoint) -> String {
    format!(
        "Finish the confirmation you started in the terminal for {id} → {}.",
        endpoint.base_url
    )
}

/// [`finish_words`] for the card of `account`, when a new key there finishes
/// such a confirmation: never for another endpoint than the one it was begun
/// for, which the replacement refuses.
pub(super) fn begun_in_terminal(places: &Places, account: &Account) -> Option<String> {
    let url = account.base_url.as_deref();
    let endpoint = endpoint_of(&account.provider, url, "base_url").ok()?;
    let begun = key_use::unfinished(places, &account.id).ok()??;
    let same_url = begun
        .base_url
        .as_deref()
        .is_none_or(|url| Some(url) == endpoint.written());
    (begun.key_replaced
        && begun.first
        && begun.dest.names(&account.provider, &endpoint)
        && same_url
        && !change::holds_a_key(&endpoint.base_url))
    .then(|| finish_words(&account.id, &endpoint))
}

/// The sentence the person confirms. Whether a key is stored is not known
/// (the Keychain is not read), so it says "any key".
fn sentence(
    desk: &Desk,
    current: &Account,
    endpoint: &AccountEndpoint,
    finishes: Finishes,
    scan: &Scan,
) -> String {
    let id = &current.id;
    let (begun, again) = match finishes {
        Finishes::Nothing => (String::new(), ""),
        Finishes::Replacement => (
            String::new(),
            " An earlier replacement of it did not finish; this finishes it.",
        ),
        Finishes::TerminalConfirmation => (format!("{} ", finish_words(id, endpoint)), ""),
    };
    let named = if scan.uses.is_empty() {
        "Nothing in the projects this Mac knows names it.".to_string()
    } else {
        format!(
            "Named by, and using the new key from now on: {}.",
            scan.uses_words()
        )
    };
    format!(
        "{begun}Replacing the key of the Account '{id}' (provider {}) on this Mac, for every project: its calls go to {}, and its provider and its endpoint stay as they are.{again} Any key stored under '{id}' is deleted from this Mac's Keychain and not kept, and the key you type now takes its place. An old key still works at the provider until you revoke it there. {named}{}",
        current.provider,
        endpoint.goes_to(),
        not_checked(&scan.unreachable_words(desk.identity.as_ref()))
    )
}

/// What a new key finishes, or `None` when it may not be taken: owner,
/// 2026-12-25, a new key on the card never begins an Account's first
/// confirmation, as the command's does; that is the card's *Confirm…*
/// ([`super::change_card`]).
/// `live`: it has a live record.
fn confirmed_or_finishes(
    places: &Places,
    id: &str,
    live: bool,
) -> Result<Option<Finishes>, String> {
    if live {
        return Ok(Some(Finishes::Nothing));
    }
    let unfinished = key_use::unfinished(places, id)?.filter(|u| u.key_replaced);
    Ok(unfinished.map(|u| {
        if u.first {
            Finishes::TerminalConfirmation
        } else {
            Finishes::Replacement
        }
    }))
}

/// Whether each unsettled write of the file is the last step of a
/// replacement of `id`'s key ([`change::replace_entry`]): the file as it was,
/// with the one record of the new key.
fn only_records_its_key(standing: &Standing, id: &str) -> bool {
    standing
        .pending
        .iter()
        .map(|p| &p.intent)
        .filter(|i| i.file == USER_ACCOUNTS_FILE)
        .all(|i| {
            let [note] = i.audit.as_slice() else {
                return false;
            };
            let is = |key: &str, value: &str| note.args.get(key).is_some_and(|v| v == value);
            i.before_sha256 == i.after_sha256
                && note.target == id
                && is("kind", "account_added")
                && is("confirmation", "typed_id_yes_new_key")
        })
}

fn unconfirmed(id: &str, did_not: &str) -> String {
    format!(
        "The Account '{id}' has no confirmation on this Mac (it was never confirmed, was moved here unconfirmed, was removed, or an earlier change did not finish), and replacing a key here never confirms an Account. First confirm where its calls go, with {}. {did_not}",
        key_use::confirm_on_card(id)
    )
}

pub(super) fn plan(desk: &Desk, ask: &ReplaceAsk) -> Result<Plan, AccountRefusal> {
    let (places, id) = (&desk.places, ask.id.as_str());
    let standing = stand(places, NOT_CHANGED).map_err(stopped(Kind::Failed))?;
    // Never another entry of the app's Keychain service (a project's backup
    // key): only an Account id gets past here, also when the file holds
    // another word as one.
    let known = am_config::is_config_id(id) && standing.file.has(id);
    if !reserved(id) && !known {
        return Err(no(
            Kind::NotFound,
            format!("on this Mac {}", no_such_account(NOT_CHANGED)),
        ));
    }
    // What such a write records of this Account is not known until the lock
    // settles it, and it may end its confirmation: nothing is asked before,
    // unless it is this Account's own replacement, finished here.
    if standing.pending_holds() && !only_records_its_key(&standing, id) {
        let why = key_use::interrupted_words();
        return Err(no(Kind::Invalid, format!("{why}. {NOT_CHANGED}")));
    }
    let invalid = stopped(Kind::Invalid);
    let current = change::target(&standing, id, true).map_err(&invalid)?;
    let endpoint = endpoint_of(&current.provider, current.base_url.as_deref(), "base_url")
        .map_err(|why| no(Kind::Invalid, format!("{why}. {NOT_CHANGED}")))?;
    not_a_taken_port(places, &endpoint, NOT_CHANGED).map_err(&invalid)?;
    let (live, record_seq) = key_use::record_state(places, id).map_err(failed)?;
    change::key_is_replaceable(places, &current, &endpoint, live.as_ref().map(|(d, _)| d))
        .map_err(&invalid)?;
    let finishes = confirmed_or_finishes(places, id, live.is_some())
        .map_err(failed)?
        .ok_or_else(|| no(Kind::Invalid, unconfirmed(id, NOT_CHANGED)))?;
    let scan = crate::user::scan(places, id);
    let sentence = sentence(desk, &current, &endpoint, finishes, &scan);
    // Owner answer (a), 2026-11-29 (AD-15): a person confirms only what they
    // can read whole.
    if !change::shown_whole(&sentence) {
        return Err(no(Kind::Invalid, change::not_shown_whole(NOT_CHANGED)));
    }
    let host_words = host_words(&endpoint);
    let binding = digest(&[
        &format!("{ask:?}"),
        &sentence,
        &host_words,
        &format!("{:?}", standing.file.sha256),
        &format!("{:?}", scan.uses),
        &format!("{:?}", scan.unreachable),
        &record_seq.to_string(),
    ]);
    Ok(Plan {
        sentence,
        host_words,
        binding,
        standing,
        current,
        endpoint,
        live,
        record_seq,
        scan,
    })
}

/// The confirmed replacement.
pub(super) async fn replace(
    desk: Arc<Desk>,
    by: Actor,
    ask: ReplaceAsk,
    binding: String,
    new: NewKey,
) -> Result<AccountDoneDto, AccountRefusal> {
    person_only(&by)?;
    let on = desk.clone();
    let (plan, key) = blocking(move || {
        let plan = plan(&on, &ask).map_err(add::again)?;
        if plan.binding != binding {
            return Err(no(
                Kind::Changed,
                format!(
                    "something this was built on changed since you were shown it: this Mac's Accounts, this one's confirmation, or what names it. {NOT_CHANGED_NOR_STORED}; start again to see how things are now"
                ),
            ));
        }
        let key = add::key_text(new.key, NOT_CHANGED_NOR_STORED)?;
        let provider = &plan.current.provider;
        add::usual_start(provider, &key, new.looks_wrong_ok, NOT_CHANGED_NOR_STORED)?;
        Ok((plan, key))
    })
    .await?;
    let checked = check_new(
        &desk,
        &plan.current.id,
        &plan.current.provider,
        &plan.endpoint,
        Some(&key),
        new.check,
    )
    .await?;
    blocking(move || card::telling(|told| commit(&desk, plan, key, checked, told))).await
}

/// Under `user.lock`: what was read, again, then the three steps.
fn commit(
    desk: &Desk,
    plan: Plan,
    key: SecretString,
    checked: Outcome,
    told: &mut String,
) -> Result<AccountDoneDto, AccountRefusal> {
    let places = &desk.places;
    let (id, provider) = (&plan.current.id, &plan.current.provider);
    let locked = card::lock(places, NOT_CHANGED_NOR_STORED, told)?;
    let before = Before {
        kind: change::Kind::Key,
        command_line: false,
        standing: &plan.standing,
        current: &plan.current,
        endpoint: &plan.endpoint,
        live: &plan.live,
        record_seq: plan.record_seq,
        scan: &plan.scan,
    };
    let again = change::read_again(places, &locked, &before, NOT_CHANGED_NOR_STORED)
        .map_err(stopped(Kind::Changed))?;
    // The lock may have settled a write that ended the confirmation, or the
    // replacement this one finishes: asked again, of the records as they are
    // now.
    confirmed_or_finishes(places, id, again.live.is_some())
        .map_err(|why| no(Kind::Failed, format!("{why}. {NOT_CHANGED_NOR_STORED}")))?
        .ok_or_else(|| {
            let words = unconfirmed(id, NOT_CHANGED_NOR_STORED);
            no(Kind::Changed, words)
        })?;
    let new = NewEntry {
        kind: change::Kind::Key,
        id,
        provider,
        endpoint: &plan.endpoint,
        again: &again,
        edit: None,
        finish: &format!(
            "with {REPLACE} on {CARD}, or with `agentic accounts change {id} --new-key` in a terminal"
        ),
        key_check: Some(&checked.recorded),
    };
    let entry = change::replace_entry(places, &locked, desk.secrets.as_ref(), new, key)
        .map_err(stopped(Kind::Failed))?;
    let said = checked.said.map_or_else(String::new, |s| format!(" {s}"));
    Ok(AccountDoneDto {
        id: id.clone(),
        words: format!(
            "Replaced the key of the Account '{id}' ({provider}, {}): the new key is in this Mac's Keychain, and no older one is left there. An old key still works at the provider until you revoke it there.{said}{}",
            plan.endpoint.base_url,
            card::settled(&locked)
        ),
        entry_id: Some(entry.id),
        models: checked.models,
        key_check: Some(checked.recorded),
    })
}
