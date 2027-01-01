//! Removing an Account from its card (stories 4.52 and 5.5a; AD-15 *Remove*,
//! *Record*; AD-17; DR-425): takes it off this Mac and deletes its key from
//! the Keychain.
//!
//! [`plan`] writes nothing and makes no Keychain call. It refuses while a
//! reference names the Account, or while a known project could not be
//! checked; nothing forces it. Then one sentence says what goes and what
//! becomes of the key, and the person confirms it (the typed id, a yes and
//! the token are am-server's to check). [`remove`] makes the same plan
//! again, and under `user.lock` everything the sentence said is read again,
//! and then:
//!
//! 1. `exists` for the entry named by the Account's own id, never `get`,
//!    and never the entry a `secret_ref` or a backup key names. Keeping the
//!    key does not ask;
//! 2. `account_removed` with `reason: remove_started` commits on its own:
//!    from here no key is used for the Account ([`crate::key_use`]);
//! 3. the entry is deleted;
//! 4. the file is written without the Account, with its History entry and
//!    `reason: removed` in one user-store transaction. Both say what became
//!    of the key.
//!
//! A removal cut short is finished the same way, with no second start
//! unless what `exists` says is not recorded yet. When the Account has left
//! the file meanwhile (a write that a crash cut, settled by the lock, or
//! another way), the person has already typed the id and the yes: only a
//! token for one sentence is asked for, and [`finish_left`] deletes nothing
//! and records the end. When the file lost the
//! Account and no removal of it was confirmed, the whole flow runs on its
//! live record.

use am_api::AccountDoneDto;
use am_config::{Account, KeyState, SAID};
use am_domain::{Actor, AuditNote};
use am_server::{AccountRefusal, AccountRefusalKind as Kind, RemoveAsk, RemovePlanned};

use super::card::{Desk, digest, no, person_only, stopped, used_by};
use super::change::{not_shown_whole, note, shown_whole};
use super::*;
use crate::key_use::{Destination, UnfinishedRemoval};
use crate::user::{Whereabouts, part_gone, whereabouts};

const NOT_REMOVED: &str = "No Account was removed";

/// What a removal knows of the Account beside its id.
struct Known {
    account: Option<Account>,
    live: Option<Destination>,
    unfinished: Option<UnfinishedRemoval>,
    /// The latest note of the id: a later one is a change.
    seq: i64,
}

impl Known {
    fn read(places: &Places, standing: &Standing, id: &str) -> Result<Known, String> {
        let (live, seq) = key_use::record_state(places, id)?;
        Ok(Known {
            account: standing.file.accounts.iter().find(|a| a.id == id).cloned(),
            live: live.map(|(d, _)| d),
            unfinished: key_use::unfinished_removal(places, id)?,
            seq,
        })
    }

    /// Story 2.10 (review K5): the live record's key state decides; with no
    /// live record, the entry's.
    fn keyless(&self) -> bool {
        match (&self.live, &self.account) {
            (Some(live), _) => live.key_state() == KeyState::None,
            (None, Some(account)) => is_keyless(account, None),
            (None, None) => false,
        }
    }

    /// The provider and where the calls go, as far as they can be told.
    fn destination(&self) -> String {
        let words = match (&self.account, &self.live) {
            (Some(a), _) => match endpoint_of(&a.provider, a.base_url.as_deref(), "base_url") {
                Ok(e) => format!("provider {}, {}", a.provider, e.base_url),
                Err(_) => format!("provider {}", a.provider),
            },
            (None, Some(d)) => format!(
                "provider {}, {}://{}:{}",
                d.provider, d.scheme, d.host, d.port
            ),
            (None, None) => "provider unknown".to_string(),
        };
        crate::user::shown(&words)
    }

    /// The one sentence the person confirms.
    fn sentence(&self, id: &str, keep_key: bool) -> String {
        let revoke = "it still works at the provider until you revoke it there";
        let kept = format!("as the entry '{id}' of service agentic-manager");
        let key = match (self.keyless(), keep_key) {
            (false, false) => {
                format!("The key will be deleted from this Mac's Keychain, and {revoke}.")
            }
            (false, true) => format!("Its key stays in this Mac's Keychain, {kept}, and {revoke}."),
            (true, false) => format!(
                "It has no key, and any key an earlier setup of '{id}' left in this Mac's Keychain will be deleted."
            ),
            (true, true) => format!(
                "It has no key, and any key an earlier setup of '{id}' left stays in this Mac's Keychain, {kept}."
            ),
        };
        // Never its name: what a hand-written `secret_ref` holds may be a key.
        let other = if self.account.as_ref().and_then(other_entry).is_some() {
            " The other Keychain entry its `secret_ref` names is left alone."
        } else {
            ""
        };
        let again = if self.unfinished.is_some() {
            " An earlier removal of it did not finish; this finishes it."
        } else {
            ""
        };
        format!(
            "Removing the Account '{id}' ({}) from this Mac, for every project. {key}{other}{again}",
            self.destination()
        )
    }
}

/// What became of the key, as History, the audit log and a refusal say it.
/// `chosen` is whether the person chose to keep it.
fn key_words(id: &str, outcome: &str, keyless: bool, chosen: bool) -> String {
    let revoke = "It still works at the provider until you revoke it there.";
    let whose = if keyless {
        format!("A key an earlier setup of '{id}' left")
    } else {
        "Its key".to_string()
    };
    match outcome {
        key_use::DELETED => format!("{whose} was deleted from this Mac's Keychain. {revoke}"),
        key_use::GONE => "The key was there when the removal started and is gone now.".to_string(),
        key_use::ABSENT => "There was no key in this Mac's Keychain to delete.".to_string(),
        _ => {
            let whose = if keyless {
                format!("Any key an earlier setup of '{id}' left")
            } else {
                whose
            };
            let chosen = if chosen { ", as you chose" } else { "" };
            format!("{whose} was kept in this Mac's Keychain{chosen}.")
        }
    }
}

/// What the person is told of a key that was kept (DR-195: a keyless Account
/// whose last keyed confirmation stored a key, or whose records cannot be
/// read to tell, is told that key may still be there). `seen`: `exists`
/// found it.
fn kept_words(id: &str, keyless: bool, seen: bool, keyed_before: &Result<bool, String>) -> String {
    let by_hand = format!(
        "delete the entry '{id}' of service agentic-manager in Keychain Access if nothing needs it."
    );
    if keyless && seen {
        format!("A key an earlier setup of '{id}' left stays in the Keychain; {by_hand}")
    } else if !keyless {
        format!("Its key was kept: it stays in the Keychain; {by_hand}")
    } else if *keyed_before == Ok(false) {
        "It had no key, so no Keychain entry was read or changed.".to_string()
    } else {
        format!(
            "It has no key now, so no Keychain entry was read or changed, but a key from an earlier setup of '{id}' may still be in the Keychain; {by_hand}"
        )
    }
}

/// An `account_removed` with `reason`, what is known of the Keychain entry
/// and, when it goes into History, what its entry says.
fn removal(id: &str, reason: &str, entry: &str, said: Option<String>) -> AuditNote {
    let mut args = vec![
        ("kind", "account_removed".to_string()),
        ("reason", reason.to_string()),
        (key_use::KEYCHAIN_ENTRY, entry.to_string()),
    ];
    args.extend(said.map(|words| (SAID, words)));
    note("config.narrowed", id, args)
}

fn failed(words: impl std::fmt::Display) -> AccountRefusal {
    no(Kind::Failed, format!("{words}. {NOT_REMOVED}"))
}

fn no_account() -> AccountRefusal {
    no(
        Kind::NotFound,
        format!("on this Mac {}", no_such_account(NOT_REMOVED)),
    )
}

fn changed(id: &str) -> AccountRefusal {
    no(
        Kind::Changed,
        format!(
            "what this Mac holds of the Account '{id}', or what names it, changed since you were shown this. {NOT_REMOVED}; start again to see how things are now"
        ),
    )
}

fn gone_file() -> AccountRefusal {
    no(
        Kind::Failed,
        format!(
            "{USER_ACCOUNTS_FILE} is gone, so the removal cannot be recorded. {NOT_REMOVED}; try again when the file is back"
        ),
    )
}

/// The checked state a removal is confirmed on.
struct Whole {
    standing: Standing,
    scan: Scan,
    known: Known,
    sentence: String,
}

impl Whole {
    fn binding(&self, ask: &RemoveAsk) -> String {
        digest(&[
            &format!("{ask:?}"),
            &self.sentence,
            &format!("{:?}", self.standing.file.sha256),
            &format!("{:?}", self.scan.uses),
            &format!("{:?}", self.scan.unreachable),
            &self.known.seq.to_string(),
        ])
    }

    /// Whether `now`, read under the lock, still stands where this read
    /// stood: the file's bytes too, so the app's own write of another
    /// Account since then refuses the removal (AD-15; story 5.77).
    fn still(&self, now: &Whole) -> bool {
        self.standing.file.sha256 == now.standing.file.sha256
            && self.scan.uses == now.scan.uses
            && self.scan.unreachable == now.scan.unreachable
            && self.sentence == now.sentence
    }
}

enum Planned {
    Whole(Box<Whole>),
    /// The person confirmed this removal and the Account has left the file.
    Finish {
        sentence: String,
        binding: String,
        /// The file's hash the sentence is bound to.
        sha256: Option<String>,
    },
}

/// The end of a removal that was confirmed before: what the token is for.
fn finish(ask: &RemoveAsk, standing: &Standing, known: &Known) -> Planned {
    let sentence = format!(
        "Finishing the removal of the Account '{}', which was confirmed before it was interrupted. It is no longer in {USER_ACCOUNTS_FILE}: this records the end in History, and no key is deleted now.",
        ask.id
    );
    let binding = digest(&[
        "finish",
        &format!("{ask:?}"),
        &sentence,
        &format!("{:?}", standing.file.sha256),
        &known.seq.to_string(),
    ]);
    Planned::Finish {
        sentence,
        binding,
        sha256: standing.file.sha256.clone(),
    }
}

fn planned(desk: &Desk, ask: &RemoveAsk) -> Result<Planned, AccountRefusal> {
    let (places, id) = (&desk.places, ask.id.as_str());
    let standing = stand(places, NOT_REMOVED).map_err(stopped(Kind::Failed))?;
    if reserved(id) {
        return Err(no(
            Kind::Invalid,
            format!(
                "'{id}' is a reserved local Account: it is always available and cannot be removed. {NOT_REMOVED}"
            ),
        ));
    }
    // Never another entry of the app's Keychain service (a project's backup
    // key): only an Account id gets past here, also when the file holds
    // another word as one.
    if !am_config::is_config_id(id) {
        return Err(no_account());
    }
    let known = Known::read(places, &standing, id).map_err(failed)?;
    if !standing.file.has(id) {
        if known.unfinished.is_some() {
            return Ok(finish(ask, &standing, &known));
        }
        if known.live.is_none() {
            return Err(no_account());
        }
    }
    let scan = crate::user::scan(places, id);
    let sentence = known.sentence(id, ask.keep_key);
    Ok(Planned::Whole(Box::new(Whole {
        standing,
        scan,
        known,
        sentence,
    })))
}

/// Why `whole` cannot be removed now, as the person reads it.
fn blocked(desk: &Desk, id: &str, whole: &Whole) -> Result<(), AccountRefusal> {
    let scan = &whole.scan;
    if !scan.uses.is_empty() {
        let mut refusal = no(
            Kind::InUse,
            format!(
                "the Account '{id}' is still named by {}. {NOT_REMOVED}; point each at another Account first",
                scan.uses_words()
            ),
        );
        refusal.details = Some(serde_json::json!({ "usedBy": used_by(scan) }));
        return Err(refusal);
    }
    if !scan.unreachable.is_empty() {
        let identity = desk.identity.as_ref();
        let mut refusal = no(
            Kind::Unreachable,
            format!(
                "these projects this Mac knows could not be checked, and each might name the Account '{id}': {}. {NOT_REMOVED}",
                scan.all_unreachable_words(identity)
            ),
        );
        // A folder that is gone has its way out in the words above.
        let (_, others) = part_gone(&scan.unreachable, identity);
        let fixes: Vec<String> = others
            .iter()
            .map(|root| {
                let path = crate::user::shown(&root.path.display().to_string());
                match whereabouts(root, identity) {
                    Whereabouts::Unmounted => format!("connect the disk that holds {path}"),
                    Whereabouts::Moved => format!("open {path} from where it is now"),
                    _ => format!("make {path} readable"),
                }
            })
            .collect();
        refusal.fix =
            (!fixes.is_empty()).then(|| format!("To go on, {}, then try again.", fixes.join("; ")));
        return Err(refusal);
    }
    if !shown_whole(&whole.sentence) {
        return Err(no(Kind::Invalid, not_shown_whole(NOT_REMOVED)));
    }
    Ok(())
}

pub(super) fn plan(desk: &Desk, ask: &RemoveAsk) -> Result<RemovePlanned, AccountRefusal> {
    match planned(desk, ask)? {
        Planned::Finish {
            sentence, binding, ..
        } => Ok(RemovePlanned::Finish { sentence, binding }),
        Planned::Whole(whole) => {
            blocked(desk, &ask.id, &whole)?;
            Ok(RemovePlanned::Confirm {
                binding: whole.binding(ask),
                sentence: whole.sentence,
            })
        }
    }
}

/// The confirmed removal; `told` is [`card::telling`]'s.
pub(super) fn remove(
    desk: &Desk,
    by: &Actor,
    ask: &RemoveAsk,
    binding: &str,
    told: &mut String,
) -> Result<AccountDoneDto, AccountRefusal> {
    person_only(by)?;
    let (places, id, keep_key) = (&desk.places, ask.id.as_str(), ask.keep_key);
    let whole = match planned(desk, ask)? {
        Planned::Finish {
            binding: now,
            sha256,
            ..
        } if now == binding => {
            return finish_left(desk, id, keep_key, sha256.as_deref(), told);
        }
        Planned::Whole(whole) if whole.binding(ask) == binding => whole,
        _ => return Err(changed(id)),
    };
    blocked(desk, id, &whole)?;

    // Under `user.lock`: everything the sentence said, again.
    let locked = card::lock(places, NOT_REMOVED, told)?;
    let since = key_use::notes_after(places, id, whole.known.seq).map_err(failed)?;
    let Planned::Whole(now) = planned(desk, ask)? else {
        return Err(changed(id));
    };
    if since.iter().any(|e| !locked.settled.contains(e)) || !whole.still(&now) {
        return Err(changed(id));
    }
    let Whole {
        standing, known, ..
    } = *now;
    let present = standing.file.has(id);
    let Some(built_on) = standing.file.sha256.clone() else {
        return Err(gone_file());
    };
    // Every check of the write runs before anything is recorded or deleted.
    let edit = am_config::remove_account_edit(&standing.file, id);
    if edit.is_some() != present {
        return Err(failed(format!(
            "the entry of the Account '{id}' in {USER_ACCOUNTS_FILE} could not be found again"
        )));
    }
    if let Some(edit) = &edit
        && let Err(e) = locked.writer.check_edit(edit.clone(), &built_on)
    {
        return Err(failed(format!(
            "the Account '{id}' cannot be removed from {USER_ACCOUNTS_FILE}: {}",
            write_words(&e)
        )));
    }

    // (1) Whether the entry is there. Keeping the key asks only to tell
    // whether an earlier start's key is still there.
    let before = known.unfinished.unwrap_or_default();
    let there = if keep_key && !before.found {
        None
    } else {
        match desk.secrets.exists(id) {
            Ok(there) => Some(there),
            Err(e) => {
                let mut refusal = failed(format!(
                    "this Mac's Keychain could not tell whether it holds a key for '{id}' ({e}), so nothing was deleted or written"
                ));
                let or = if keep_key {
                    ""
                } else {
                    ", or keep the key in the Keychain and remove only the Account"
                };
                refusal.fix = Some(format!("Unlock the Keychain and try again{or}."));
                return Err(refusal);
            }
        }
    };

    // (2) The start, unless an earlier one already records what is known.
    let start = match there {
        _ if keep_key => known.unfinished.is_none().then_some(key_use::KEPT),
        Some(true) => (!before.found).then_some(key_use::PRESENT),
        _ => (!before.found && !before.found_none).then_some(key_use::ABSENT),
    };
    let keyless = known.keyless();
    if let Some(entry) = start {
        let started = |said: Option<String>| {
            let state = if keyless {
                KeyState::None
            } else {
                KeyState::Stored
            };
            let mut note = removal(id, key_use::REMOVE_STARTED, entry, said);
            note.args
                .insert(key_use::KEY.to_string(), state.recorded().to_string());
            note
        };
        // A file the app never wrote has no History entry to record beside:
        // it gets one here that changes nothing.
        let recorded = if standing.last.is_none() {
            let said = format!("The removal of the Account '{id}' was confirmed and started.");
            locked
                .writer
                .apply_unchanged_with_audit(owner(), &built_on, vec![started(Some(said))])
                .map(|_| ())
                .map_err(|e| write_words(&e))
        } else {
            locked
                .history
                .record_config_notes(&owner(), USER_ACCOUNTS_FILE, &built_on, &[started(None)])
                .map_err(|e| e.to_string())
        };
        if let Err(why) = recorded {
            return Err(failed(format!(
                "the start of the removal of '{id}' could not be recorded ({why}), so no key was deleted"
            )));
        }
    }
    let instead = known.account.as_ref().and_then(key_use::confirm_instead);
    let unfinished = key_use::removal_unfinished_words(id, instead.as_deref());

    // (3) The key, never read.
    let delete = there == Some(true) && !keep_key;
    if delete && let Err(e) = desk.secrets.delete(id) {
        return Err(no(
            Kind::Failed,
            format!(
                "the key of '{id}' could not be deleted from the Keychain ({e}). {NOT_REMOVED}; {unfinished}"
            ),
        ));
    }
    let outcome = match there {
        Some(true) if delete => key_use::DELETED,
        Some(true) => key_use::KEPT,
        Some(false) if before.found => key_use::GONE,
        Some(false) => key_use::ABSENT,
        None if before.found_none => key_use::ABSENT,
        None => key_use::KEPT,
    };

    // (4) The file and its records.
    let keyed_before = key_use::last_confirmed(places, id).map(|d| d.is_some());
    let key = key_words(id, outcome, keyless, keep_key);
    let said = format!("Removed the Account '{id}'. {key}");
    let removed = vec![removal(id, key_use::REMOVED, outcome, Some(said))];
    let written = match edit {
        Some(edit) => locked
            .writer
            .apply_with_audit(owner(), edit, &built_on, removed),
        None => locked
            .writer
            .apply_unchanged_with_audit(owner(), &built_on, removed),
    };
    let entry = written.map_err(|e| {
        let why = write_words(&e);
        let words = match written_pending(places, locked.history.as_ref()) {
            _ if !present => format!(
                "the end of the removal of '{id}' was not recorded: {why}. {key} Finish it on {CARD}"
            ),
            // A failure after the file was replaced: the Account is gone
            // from the file, its History entry pending.
            Some(true) => format!(
                "the Account '{id}' was removed from {USER_ACCOUNTS_FILE}, but the write did not finish: {why}. {key} Its History entry is recorded the next time this Mac's Accounts are changed"
            ),
            Some(false) => format!(
                "the Account '{id}' was not removed: {why}. {USER_ACCOUNTS_FILE} was not changed. {key} So {unfinished}"
            ),
            None => format!(
                "the removal of the Account '{id}' stopped ({why}), and this Mac's user store could not be read to tell whether {USER_ACCOUNTS_FILE} was written; the Accounts page shows what it holds. {key} Finish it on {CARD}"
            ),
        };
        no(Kind::Failed, words)
    })?;

    let key = if outcome == key_use::KEPT {
        kept_words(id, keyless, there == Some(true), &keyed_before)
    } else {
        key
    };
    let undo = if keyless || outcome == key_use::KEPT {
        ""
    } else {
        " Undoing this in History brings no key back: the Account needs a new key."
    };
    Ok(done(
        id,
        format!(
            "Removed the Account '{id}' from this Mac's Accounts. {key}{undo}{}",
            card::settled(&locked)
        ),
        Some(entry.id),
    ))
}

fn done(id: &str, words: String, entry_id: Option<String>) -> AccountDoneDto {
    AccountDoneDto {
        id: id.to_string(),
        words,
        entry_id,
        models: Vec::new(),
        key_check: None,
    }
}

/// The end of a removal the person confirmed whose Account has left the
/// file: nothing is typed again and nothing deleted. The lock settles the cut
/// write, which commits its `removed`; with none, the end is recorded here
/// with a History entry that changes nothing, unless the file is no longer
/// the one (`shown`, its hash) the sentence was bound to.
fn finish_left(
    desk: &Desk,
    id: &str,
    keep_key: bool,
    shown: Option<&str>,
    told: &mut String,
) -> Result<AccountDoneDto, AccountRefusal> {
    let places = &desk.places;
    let locked = card::lock(places, NOT_REMOVED, told)?;
    let now = locked.standing(places).map_err(failed)?;
    if now.outside_change() {
        return Err(no(
            Kind::Failed,
            crate::user::outside_words(places, NOT_REMOVED),
        ));
    }
    let unfinished = key_use::unfinished_removal(places, id).map_err(failed)?;
    let finished = key_use::finished_removal(places, id).map_err(failed)?;
    if now.file.has(id) {
        return Err(changed(id));
    }
    let Some(before) = unfinished else {
        let Some(said) = finished else {
            return Err(changed(id));
        };
        return Ok(done(
            id,
            format!(
                "The removal of the Account '{id}' is finished and recorded in History. {said}{}",
                locked.finished_words()
            ),
            now.last.map(|e| e.id),
        ));
    };
    let Some(built_on) = now.file.sha256.as_deref() else {
        return Err(gone_file());
    };
    if shown != Some(built_on) {
        return Err(changed(id));
    }
    let outcome = if before.found {
        match desk.secrets.exists(id) {
            Ok(true) => key_use::KEPT,
            Ok(false) => key_use::GONE,
            Err(e) => {
                return Err(no(
                    Kind::Failed,
                    format!(
                        "this Mac's Keychain could not tell whether it still holds the key of '{id}' ({e}), so the end of its removal was not recorded; unlock the Keychain and try again"
                    ),
                ));
            }
        }
    } else if before.found_none {
        key_use::ABSENT
    } else {
        key_use::KEPT
    };
    // A start that found the key meant to delete it, and nothing is deleted
    // here: unless this call keeps it on purpose, that is said plainly.
    let not_done = before.found && outcome == key_use::KEPT && !keep_key;
    let undone = "The deletion you confirmed did not happen: the removal was interrupted before it, and the key is still in this Mac's Keychain.";
    let keyed_before = key_use::last_confirmed(places, id).map(|d| d.is_some());
    let key = if not_done {
        undone.to_string()
    } else {
        // A start that did not find the key was told to keep it.
        key_words(id, outcome, before.keyless, true)
    };
    let said = format!(
        "Finished the removal of the Account '{id}', which was no longer in {USER_ACCOUNTS_FILE}. {key}"
    );
    let removed = removal(id, key_use::REMOVED, outcome, Some(said));
    let entry = locked
        .writer
        .apply_unchanged_with_audit(owner(), built_on, vec![removed])
        .map_err(|e| {
            no(
                Kind::Failed,
                format!(
                    "the end of the removal of '{id}' was not recorded: {}. Finish it on {CARD}",
                    write_words(&e)
                ),
            )
        })?;
    let key = if not_done {
        format!(
            "{undone} To delete it, delete the entry '{id}' of service agentic-manager in Keychain Access."
        )
    } else if outcome == key_use::KEPT {
        kept_words(id, before.keyless, before.found, &keyed_before)
    } else {
        key
    };
    Ok(done(
        id,
        format!(
            "The removal of the Account '{id}' is finished: it was no longer in {USER_ACCOUNTS_FILE}. {key}{}",
            locked.finished_words()
        ),
        Some(entry.id),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DR-195, story 4.52: the words of a kept key never say there was none
    /// unless the Account is keyless, no key was seen and its records say
    /// none was ever stored.
    #[test]
    fn a_kept_key_is_never_told_as_none_when_one_may_remain() {
        let unread = || Err("store busy".to_string());
        for keyless in [false, true] {
            for seen in [false, true] {
                for before in [Ok(false), Ok(true), unread()] {
                    let words = kept_words("llama", keyless, seen, &before);
                    let none = keyless && !seen && before == Ok(false);
                    assert_eq!(words.contains("It had no key"), none, "{words}");
                    assert_eq!(words.contains("Keychain Access"), !none, "{words}");
                    assert_eq!(
                        words.contains("may still be in the Keychain"),
                        keyless && !seen && !none,
                        "{words}"
                    );
                }
            }
        }
    }

    /// Only a deleted key is said to be deleted, and only a kept one kept.
    #[test]
    fn the_words_say_what_became_of_the_key() {
        for keyless in [false, true] {
            for outcome in [
                key_use::DELETED,
                key_use::GONE,
                key_use::ABSENT,
                key_use::KEPT,
            ] {
                let words = key_words("llama", outcome, keyless, true);
                assert_eq!(
                    words.contains("was deleted"),
                    outcome == key_use::DELETED,
                    "{words}"
                );
                assert_eq!(
                    words.contains("was kept"),
                    outcome == key_use::KEPT,
                    "{words}"
                );
                assert_eq!(
                    words.contains("is gone now"),
                    outcome == key_use::GONE,
                    "{words}"
                );
            }
        }
    }
}
