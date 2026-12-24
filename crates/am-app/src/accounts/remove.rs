//! `agentic accounts remove <id> [--force] [--keep-key]` (story 4.52; AD-15
//! *Remove*, *Record*; AD-17; DR-425): removes an Account from this Mac and
//! deletes its key from the Keychain.
//!
//! Before any prompt, holding no lock: the terminal, the user store and an
//! outside change of the user file, the id, the scan (no child that runs as
//! the owner, no reference, no unreachable project without `--force`). Then
//! one sentence says what goes and what becomes of the key, and the owner
//! types the id and `yes`. Under `user.lock` everything the sentence said is
//! read again, and then:
//!
//! 1. `exists` for the entry named by the Account's own id, never `get`,
//!    and never the entry a `secret_ref` or a backup key names. `--keep-key`
//!    does not ask;
//! 2. `account_removed` with `reason: remove_started` commits on its own:
//!    from here no key is used for the Account ([`crate::key_use`]);
//! 3. the entry is deleted;
//! 4. the file is written without the Account, with its History entry and
//!    `reason: removed` in one user-store transaction. Both say what became
//!    of the key.
//!
//! A removal cut short is finished by the same command, with no second start
//! unless what `exists` says is not recorded yet. When the Account has left
//! the file meanwhile (this command's write that a crash cut, settled by the
//! lock, or another way), the owner has already confirmed: it asks nothing,
//! deletes nothing and records the end. When the file lost the Account and
//! no removal of it was confirmed, the whole flow runs on its live record.

use am_config::{Account, KeyState, SAID};
use am_domain::AuditNote;

use super::change::{not_shown_whole, note, read_answer, shown_whole, stop};
use super::*;
use crate::key_use::{Destination, UnfinishedRemoval};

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

    /// The one sentence the owner confirms.
    fn sentence(&self, id: &str, keep_key: bool, unreached: &str) -> String {
        let revoke = "it still works at the provider until you revoke it there";
        let kept = format!("(--keep-key), as the entry '{id}' of service agentic-manager");
        let key = match (self.keyless(), keep_key) {
            (false, false) => {
                format!("Its key will be deleted from this Mac's Keychain, and {revoke}.")
            }
            (false, true) => format!("Its key stays in this Mac's Keychain {kept}, and {revoke}."),
            (true, false) => format!(
                "It has no key, and any key an earlier setup of '{id}' left in this Mac's Keychain will be deleted."
            ),
            (true, true) => format!(
                "It has no key, and any key an earlier setup of '{id}' left stays in this Mac's Keychain {kept}."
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
            "Removing the Account '{id}' ({}) from this Mac, for every project. {key}{other}{again}{}\nTo confirm, type the Account's id ({id}) within 2 minutes: ",
            self.destination(),
            not_checked(unreached)
        )
    }
}

/// What became of the key, as History, the audit log and a refusal say it.
/// `flag` is whether `--keep-key` is why it was kept.
fn key_words(id: &str, outcome: &str, keyless: bool, flag: bool) -> String {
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
            let flag = if flag { " (--keep-key)" } else { "" };
            format!("{whose} was kept in this Mac's Keychain{flag}.")
        }
    }
}

/// What the command prints of a key it kept (DR-195: a keyless Account whose
/// last keyed confirmation stored a key, or whose records cannot be read to
/// tell, is told that key may still be there). `seen`: `exists` found it.
fn kept_words(id: &str, keyless: bool, seen: bool, keyed_before: &Result<bool, String>) -> String {
    let by_hand = format!(
        "delete the entry '{id}' of service agentic-manager in Keychain Access if nothing needs it."
    );
    if keyless && seen {
        format!("A key an earlier setup of '{id}' left stays in the Keychain; {by_hand}")
    } else if !keyless {
        format!("Its key stays in the Keychain; {by_hand}")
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

fn gone_file() -> String {
    format!(
        "{USER_ACCOUNTS_FILE} is gone, so the removal cannot be recorded. {NOT_REMOVED}; run the command again when the file is back"
    )
}

pub(super) fn remove(
    mut ctx: AccountsContext,
    id: &str,
    force: bool,
    keep_key: bool,
    out: &mut dyn Write,
) -> Result<(), Stop> {
    require_terminal(&ctx, "remove", NOT_REMOVED)?;
    let places = ctx.places.clone();
    let standing = stand(&places, NOT_REMOVED)?;
    if reserved(id) {
        return refuse(format!(
            "'{id}' is a reserved local Account: it is always available and cannot be removed. {NOT_REMOVED}"
        ));
    }
    // Never another entry of the app's Keychain service (a project's backup
    // key): only an Account id gets past here, also when the file holds
    // another word as one.
    if !am_config::is_config_id(id) {
        return refuse(no_such_account(NOT_REMOVED));
    }
    let known = Known::read(&places, &standing, id).map_err(stop(NOT_REMOVED))?;
    let present = standing.file.has(id);
    if !present {
        if known.unfinished.is_some() {
            return finish_left(&mut ctx, id, keep_key, out);
        }
        if known.live.is_none() {
            return refuse(no_such_account(NOT_REMOVED));
        }
    }
    let scan = crate::user::scan(&places, id);
    no_owner_child(&scan, "remove", NOT_REMOVED)?;
    if !scan.uses.is_empty() {
        return refuse(format!(
            "the Account '{id}' is still named by {}. {NOT_REMOVED}; point each at another Account first, then remove it",
            scan.uses_words()
        ));
    }
    let unreached = scan.unreachable_words(ctx.identity.as_ref());
    if !scan.unreachable.is_empty() && !force {
        return refuse(format!(
            "these projects this Mac knows could not be reached, and each might name the Account '{id}': {unreached}. {NOT_REMOVED}; make them reachable and run the command again, or run `agentic accounts remove {id} --force` to remove it without checking them"
        ));
    }

    let sentence = known.sentence(id, keep_key, &unreached);
    if !shown_whole(&sentence) {
        return refuse(not_shown_whole(NOT_REMOVED));
    }
    ctx.terminal.show(&sentence);
    let typed = read_answer(&mut ctx, "the Account's id", NOT_REMOVED)?;
    if typed.trim() != id {
        return refuse(format!(
            "what was typed is not the Account's id '{id}'. {NOT_REMOVED}"
        ));
    }
    ctx.terminal.discard_typed_ahead();
    ctx.terminal
        .show("Type yes to remove it (any other answer removes nothing): ");
    let answer = read_answer(&mut ctx, "yes", NOT_REMOVED)?;
    if answer.trim() != "yes" {
        return refuse(format!(
            "the removal was not confirmed (`yes` was not typed). {NOT_REMOVED}"
        ));
    }

    // Under `user.lock`: everything the sentence said, again.
    let locked = lock(&places, NOT_REMOVED, out)?;
    let shown = Shown {
        standing: &standing,
        scan: &scan,
    };
    let (now, scan_now) =
        nothing_changed_since(&places, &locked, id, present, shown, "remove", NOT_REMOVED)?;
    let since = key_use::notes_after(&places, id, known.seq).map_err(stop(NOT_REMOVED))?;
    let known = Known::read(&places, &now, id).map_err(stop(NOT_REMOVED))?;
    // The projects themselves: the sentence only counts those that are gone.
    if since.iter().any(|e| !locked.settled.contains(e))
        || scan_now.unreachable != scan.unreachable
        || known.sentence(id, keep_key, &unreached) != sentence
    {
        return refuse(format!(
            "what this Mac holds of the Account '{id}', or which projects it could not reach, changed while this command waited at its prompt. {NOT_REMOVED}; run the command again"
        ));
    }
    if ctx.terminal.interrupted() {
        return Err(interrupted(NOT_REMOVED));
    }
    let Some(built_on) = now.file.sha256.clone() else {
        return refuse(gone_file());
    };
    // Every check of the write runs before anything is recorded or deleted.
    let edit = am_config::remove_account_edit(&now.file, id);
    if edit.is_some() != present {
        return refuse(format!(
            "the entry of the Account '{id}' in {USER_ACCOUNTS_FILE} could not be found again. {NOT_REMOVED}; run the command again"
        ));
    }
    if let Some(edit) = &edit
        && let Err(e) = locked.writer.check_edit(edit.clone(), &built_on)
    {
        return refuse(format!(
            "the Account '{id}' cannot be removed from {USER_ACCOUNTS_FILE}: {}. {NOT_REMOVED}",
            write_words(&e)
        ));
    }

    // (1) Whether the entry is there. `--keep-key` asks only to tell whether
    // an earlier start's key is still there.
    let before = known.unfinished.unwrap_or_default();
    let there = if keep_key && !before.found {
        None
    } else {
        match ctx.secrets.exists(id) {
            Ok(there) => Some(there),
            Err(e) => {
                let or = if keep_key {
                    String::new()
                } else {
                    format!(
                        ", or run `agentic accounts remove {id} --keep-key` to remove the Account and leave its key there"
                    )
                };
                return refuse(format!(
                    "this Mac's Keychain could not tell whether it holds a key for '{id}' ({e}), so nothing was deleted or written. {NOT_REMOVED}; unlock the Keychain and run the command again{or}"
                ));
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
        let recorded = if now.last.is_none() {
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
            return refuse(format!(
                "the start of the removal of '{id}' could not be recorded ({why}), so no key was deleted. {NOT_REMOVED}; run the command again"
            ));
        }
    }
    let instead = known.account.as_ref().and_then(key_use::confirm_instead);
    let unfinished = key_use::removal_unfinished_words(id, instead.as_deref());

    // (3) The key, never read.
    let delete = there == Some(true) && !keep_key;
    if delete && let Err(e) = ctx.secrets.delete(id) {
        return refuse(format!(
            "the key of '{id}' could not be deleted from the Keychain ({e}). {NOT_REMOVED}; {unfinished}"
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
    let keyed_before = key_use::last_confirmed(&places, id).map(|d| d.is_some());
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
        let words = match written_pending(&places, locked.history.as_ref()) {
            _ if !present => format!(
                "the end of the removal of '{id}' was not recorded: {why}. {key} Run `agentic accounts remove {id}` again to finish it"
            ),
            // A failure after the file was replaced: the Account is gone
            // from the file, its History entry pending.
            Some(true) => format!(
                "the Account '{id}' was removed from {USER_ACCOUNTS_FILE}, but the write did not finish: {why}. {key} Its History entry is recorded the next time an Account command takes this Mac's Accounts lock"
            ),
            Some(false) => format!(
                "the Account '{id}' was not removed: {why}. This command did not change {USER_ACCOUNTS_FILE}. {key} So {unfinished}"
            ),
            None => format!(
                "the removal of the Account '{id}' stopped ({why}), and this Mac's user store could not be read to tell whether {USER_ACCOUNTS_FILE} was written; `agentic accounts list` shows what it holds. {key} Run `agentic accounts remove {id}` again to finish it"
            ),
        };
        Stop(EXIT_ERRORS, words)
    })?;

    let key = if outcome == key_use::KEPT {
        kept_words(id, keyless, there == Some(true), &keyed_before)
    } else {
        key
    };
    let undo = if keyless || outcome == key_use::KEPT {
        "Undo arrives in the app's History when the UI ships."
    } else {
        "Undo, in the app's History when the UI ships, brings no key back: the Account needs a new key."
    };
    let skipped = if unreached.is_empty() {
        String::new()
    } else {
        format!(
            " With --force it did not check these projects, which could not be reached: {unreached}."
        )
    };
    let _ = writeln!(
        out,
        "agentic: removed the Account '{id}' from this Mac's Accounts. {key} The change is recorded in History (entry {}). {undo}{skipped}",
        entry.id
    );
    Ok(())
}

/// The end of a removal the owner confirmed whose Account has left the file:
/// nothing is asked and nothing deleted. The lock settles this command's own
/// cut write, which commits its `removed`; with none, the end is recorded
/// here with a History entry that changes nothing.
fn finish_left(
    ctx: &mut AccountsContext,
    id: &str,
    keep_key: bool,
    out: &mut dyn Write,
) -> Result<(), Stop> {
    let places = &ctx.places.clone();
    let locked = lock(places, NOT_REMOVED, out)?;
    let now = locked.standing(places).map_err(stop(NOT_REMOVED))?;
    if now.outside_change() {
        return refuse(crate::user::outside_words(places, NOT_REMOVED));
    }
    let unfinished = key_use::unfinished_removal(places, id).map_err(stop(NOT_REMOVED))?;
    let finished = key_use::finished_removal(places, id).map_err(stop(NOT_REMOVED))?;
    let changed = || {
        format!(
            "what this Mac holds of the Account '{id}' changed while this command ran. {NOT_REMOVED}; run the command again"
        )
    };
    if now.file.has(id) {
        return refuse(changed());
    }
    let Some(before) = unfinished else {
        let Some(said) = finished else {
            return refuse(changed());
        };
        let _ = writeln!(
            out,
            "agentic: the removal of the Account '{id}' is finished and recorded in History. {said}"
        );
        return Ok(());
    };
    if ctx.terminal.interrupted() {
        return Err(interrupted(NOT_REMOVED));
    }
    let Some(built_on) = now.file.sha256.as_deref() else {
        return refuse(gone_file());
    };
    let outcome = if before.found {
        match ctx.secrets.exists(id) {
            Ok(true) => key_use::KEPT,
            Ok(false) => key_use::GONE,
            Err(e) => {
                return refuse(format!(
                    "this Mac's Keychain could not tell whether it still holds the key of '{id}' ({e}), so the end of its removal was not recorded; unlock the Keychain and run the command again"
                ));
            }
        }
    } else if before.found_none {
        key_use::ABSENT
    } else {
        key_use::KEPT
    };
    // A start that found the key meant to delete it, and nothing is deleted
    // here: unless this run keeps it on purpose, that is said plainly.
    let not_done = before.found && outcome == key_use::KEPT && !keep_key;
    let undone = "The deletion you confirmed did not happen: the removal was interrupted before it, and the key is still in this Mac's Keychain.";
    let keyed_before = key_use::last_confirmed(places, id).map(|d| d.is_some());
    let key = if not_done {
        undone.to_string()
    } else {
        // A start that did not find the key kept it for `--keep-key`.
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
            Stop(
                EXIT_ERRORS,
                format!(
                    "the end of the removal of '{id}' was not recorded: {}. Run `agentic accounts remove {id}` again to finish it",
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
    let _ = writeln!(
        out,
        "agentic: the removal of the Account '{id}' is finished: it was no longer in {USER_ACCOUNTS_FILE}. {key} Recorded in History (entry {})",
        entry.id
    );
    Ok(())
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
