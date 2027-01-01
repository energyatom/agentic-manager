//! *Migrate…* on the Accounts page (stories 2.13 and 5.5b; AD-15 *Migrate*,
//! *Migrate while the project is open*, *Record*; AD-16; AD-17 *Old project
//! files*; AD-32): moves the open project's old `models/accounts.yaml`
//! (stories 2.1 and 2.3) to this Mac's user list, one entry at a time, and
//! removes the file with one `ConfigMigration`, through serve's own store.
//!
//! **Per entry** it decides one of four outcomes:
//!
//! - *present*: this Mac's list holds the id at the same provider, scheme,
//!   host and port; nothing is done;
//! - *clash*: it holds the id at another destination; the whole move is
//!   refused, giving both, unless the person gives it a new id;
//! - *carried over*: the project store (read-only, its audit chain
//!   verifying) holds a latest `account_added` of the id, with no
//!   `account_removed` after it, naming the entry's provider, scheme, host
//!   and port, while the user store holds no record at all for the id and
//!   is not marked `recovered`: the user store gets an `account_added` with
//!   `confirmation: migrated`, the project id and the source entry's
//!   sequence number and hash;
//! - *unconfirmed*: otherwise; the user store gets an `account_listed`
//!   record, which is no confirmation, so the Key-use check refuses it
//!   until the card's *Confirm…* confirms it.
//!
//! **No key, ever:** nothing here is given a `SecretStore`; both calls take
//! the [`Site`], which has none.
//!
//! **First call** ([`plan`]): reads only, with no lock: the refusals (no
//! project open, a link, an outside change of another project file or of
//! the user file), the old file, what happens to each entry, what the person
//! types, and a hash of everything read (the binding).
//!
//! **Second call** ([`migrate`]): the same plan with the same binding; then
//! `user.lock`, a fresh read of everything the sentences were built on (any
//! change refuses), and one user-store transaction per new Account. The lock
//! goes; the backup and its manifest are written to
//! `<app data dir>/backups/accounts-migrate/<project-id>/` and checked by
//! hash; and last one `ConfigMigration` (the renames, then the removal)
//! commits in the project store. A crash between leaves the file to move
//! again; the next move finds its entries present.
//!
//! **A rollback** re-creates the file byte for byte from the latest backup (a
//! `create` in the project's History), and leaves the renames, this Mac's
//! list, its records and the Keychain as they are. It too is planned again
//! under `user.lock`, and any change refuses; the lock goes before the
//! project's writer is waited for.
//!
//! The running project takes in what either wrote (`after_migrate`).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use am_api::{AccountDoneDto, MigrateEntryDto, MigrateOfferDto};
use am_config::{
    AccountsFile, ConfigCreate, ConfigMigration, ConfigWriter, LEGACY_ACCOUNTS_FILE,
    LegacyAccounts, MigrationStep, RenamedFile, USER_ACCOUNTS_FILE, sha256_hex,
};
use am_domain::widening::WideningConsent;
use am_domain::{Actor, AuditNote, ProjectId, ProjectIdentity};
use am_server::{AccountRefusal, AccountRefusalKind as Kind, MigrateAsk, MigratePlanned};
use am_store::ConfigNote;

use super::card::{self, ProjectReads, digest, no, person_only, stopped};
use super::{
    AccountEndpoint, Stop, add, change, endpoint_of, is_model_provider, not_checked, refuse,
    reserved, stand, write_words,
};
use crate::cli::EXIT_ERRORS;
use crate::key_use::{self, MIGRATE};
use crate::runtime::{Places, owner};
use crate::user::{Locked, Scan, Standing, shown};

/// What a refused move did not do.
const NOT_MOVED: &str = "No Account was moved and nothing was written";
/// What a refused rollback did not do.
const NOT_ROLLED_BACK: &str = "Nothing was restored and nothing was written";
/// The word a rollback asks for.
const ROLLBACK_WORD: &str = "rollback";
/// Why a word given in an id's place is not repeated.
const NOT_SHOWN: &str = "It is not shown here, as it may be a key";

/// What a move works with: never the Keychain.
pub(super) struct Site<'a> {
    pub(super) places: &'a Places,
    pub(super) identity: &'a dyn ProjectIdentity,
    pub(super) project: Option<&'a ProjectReads>,
}

impl<'a> Site<'a> {
    fn open(&self) -> Result<&'a ProjectReads, AccountRefusal> {
        self.project.ok_or_else(|| {
            no(
                Kind::Invalid,
                format!("no project is open, and only the open project's old Accounts file is moved. {NOT_MOVED}"),
            )
        })
    }
}

// ------------------------------------------------------------------ the plan

/// What becomes of one entry of the old file.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    /// This Mac's list holds the id (or its new id) at the same destination.
    Present,
    /// This Mac's list holds the id at another destination (in words).
    Clash { here: String },
    /// The project's confirmation is carried over (its audit entry).
    Carried { seq: i64, hash: String },
    /// Added unconfirmed (why, in words).
    Unconfirmed { why: String },
}

/// One entry of the old file and its outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// The id in the old file.
    id: String,
    /// The id on this Mac's list: `id`, or the new id given to it.
    target: String,
    provider: String,
    name: Option<String>,
    endpoint: AccountEndpoint,
    outcome: Outcome,
}

impl Entry {
    fn renamed(&self) -> bool {
        self.id != self.target
    }

    fn is_new(&self) -> bool {
        matches!(
            self.outcome,
            Outcome::Carried { .. } | Outcome::Unconfirmed { .. }
        )
    }

    /// `provider p, https://host:port`.
    fn destination(&self) -> String {
        format!("provider {} at {}", self.provider, self.endpoint.goes_to())
    }
}

/// The notes a store holds for one Account id: `config_note_args` of the
/// user store's reader or guard.
type Notes<'a> = &'a dyn Fn(&str, &str) -> Result<Vec<ConfigNote>, String>;

/// What the plan is made from.
struct Inputs<'a> {
    legacy: &'a LegacyAccounts,
    user: &'a AccountsFile,
    renames: &'a [(String, String)],
    recovered: bool,
    user_notes: Notes<'a>,
    project: &'a ProjectRecords,
    /// The renames this project's latest backup manifest records (a re-run
    /// after a crash finds their new ids present).
    manifest_renames: &'a [(String, String)],
}

/// The project store's records, read once (read-only).
struct ProjectRecords {
    /// The store's audit chain verifies and every read succeeded; when
    /// not, nothing is carried over (fails closed).
    usable: bool,
    /// The owner's `account_added` and `account_removed` notes on the old
    /// file, by Account id, oldest first.
    notes: BTreeMap<String, Vec<ConfigNote>>,
    /// Every History entry of the old file, oldest first.
    history: Vec<am_domain::HistoryEntry>,
}

impl ProjectRecords {
    /// Reads the records of `ids` from the project store at `db` (none when
    /// it cannot be read: nothing is then carried over).
    fn read(db: &Path, ids: &[String]) -> ProjectRecords {
        let mut out = ProjectRecords {
            usable: false,
            notes: BTreeMap::new(),
            history: Vec::new(),
        };
        if !db.is_file() {
            return out;
        }
        let Ok(reader) = am_store::Reader::open(db) else {
            return out;
        };
        let mut usable = matches!(reader.verify_audit_chain(), Ok(None));
        match reader.config_history(Some(LEGACY_ACCOUNTS_FILE)) {
            Ok(history) => out.history = history,
            Err(_) => usable = false,
        }
        for id in ids {
            let mut all = Vec::new();
            for action in ["config.widened", "config.narrowed"] {
                match reader.config_note_args(action, id) {
                    Ok(notes) => all.extend(notes),
                    Err(_) => usable = false,
                }
            }
            all.retain(|n| {
                matches!(n.actor, Actor::Human { .. })
                    && n.file == LEGACY_ACCOUNTS_FILE
                    && matches!(
                        n.args.get("kind").map(String::as_str),
                        Some("account_added" | "account_removed")
                    )
            });
            all.sort_by_key(|n| n.seq);
            out.notes.insert(id.clone(), all);
        }
        out.usable = usable;
        out
    }

    /// The live `account_added` of `id` that names exactly this provider
    /// and endpoint: its sequence number and hash. Only when every History
    /// entry of the old file from the record's own entry through the latest
    /// holds the id at that destination (a write that dropped it, a removal
    /// or a re-created file breaks it).
    fn matching(
        &self,
        id: &str,
        provider: &str,
        endpoint: &AccountEndpoint,
    ) -> Option<(i64, String)> {
        if !self.usable {
            return None;
        }
        let latest = self.notes.get(id)?.last()?;
        let arg = |k: &str| latest.args.get(k).map(String::as_str);
        let matches = arg("kind") == Some("account_added")
            && arg("provider") == Some(provider)
            && arg("scheme") == Some(endpoint.scheme)
            && arg("host") == Some(endpoint.host.as_str())
            && arg("port") == Some(endpoint.port.to_string().as_str())
            && matches!(arg("key"), None | Some("stored"));
        if !matches {
            return None;
        }
        let start = self.history.iter().position(|h| h.id == latest.entry_id)?;
        let held = self.history[start..].iter().all(|h| {
            let file = am_config::legacy_accounts(&h.after);
            file.accounts.get(id).is_some_and(|a| {
                a.provider == provider
                    && endpoint_of(&a.provider, a.base_url.as_deref(), "base_url")
                        .is_ok_and(|e| same_destination(&e, endpoint))
            })
        });
        held.then(|| (latest.seq, latest.entry_hash.clone()))
    }
}

/// The destination this Mac's list holds for `id`: `Some(Ok(endpoint))`, or
/// `Some(Err(words))` for an entry whose endpoint cannot be read.
fn user_destination(
    user: &AccountsFile,
    id: &str,
) -> Option<(String, Result<AccountEndpoint, String>)> {
    if !user.has(id) {
        return None;
    }
    let Some(account) = user.accounts.iter().find(|a| a.id == id) else {
        return Some((String::new(), Err("its entry has an error".into())));
    };
    if !user.entry_errors(id).is_empty() {
        return Some((
            account.provider.clone(),
            Err("its entry has an error".into()),
        ));
    }
    Some((
        account.provider.clone(),
        endpoint_of(&account.provider, account.base_url.as_deref(), "base_url"),
    ))
}

fn same_destination(a: &AccountEndpoint, b: &AccountEndpoint) -> bool {
    a.scheme == b.scheme && a.host == b.host && a.port == b.port
}

/// What happens to each Account of the old file, in file order.
fn outcomes(inputs: &Inputs<'_>) -> Result<Vec<Entry>, Stop> {
    let did_not = NOT_MOVED;
    let mut out = Vec::new();
    for account in inputs.legacy.accounts.accounts() {
        let id = account.id.clone();
        // Story 4.43: an `ollama` entry does not move in this version (add it
        // on the Account card), as before.
        if !is_model_provider(&account.provider) || account.provider == super::OLLAMA_PROVIDER {
            return refuse(format!(
                "the entry '{id}' of {LEGACY_ACCOUNTS_FILE} is a {} Account, and only model Accounts (anthropic, openai or openai-compatible) move to this Mac in this version. {did_not}",
                account.provider
            ));
        }
        let endpoint = endpoint_of(&account.provider, account.base_url.as_deref(), "base_url")
            .map_err(|why| {
                Stop(
                    EXIT_ERRORS,
                    format!("the entry '{id}' of {LEGACY_ACCOUNTS_FILE} cannot be moved: {why}. {did_not}"),
                )
            })?;
        let rename = inputs
            .renames
            .iter()
            .find(|(old, _)| *old == id)
            .map(|(_, new)| new.clone());
        let same_on_list = |target: &str| {
            user_destination(inputs.user, target).is_some_and(|(provider, dest)| {
                provider == account.provider && dest.is_ok_and(|d| same_destination(&d, &endpoint))
            })
        };
        let mut entry = Entry {
            id: id.clone(),
            target: id.clone(),
            provider: account.provider.clone(),
            name: account.name.clone(),
            endpoint: endpoint.clone(),
            outcome: Outcome::Present,
        };
        if let Some((provider, dest)) = user_destination(inputs.user, &id) {
            if same_on_list(&id) {
                out.push(entry);
                continue;
            }
            match rename {
                Some(new) => {
                    entry.target = new.clone();
                    let recorded = inputs
                        .manifest_renames
                        .iter()
                        .any(|(o, n)| *o == id && *n == new);
                    entry.outcome = if same_on_list(&new) && recorded {
                        Outcome::Present
                    } else {
                        Outcome::Unconfirmed {
                            why: format!(
                                "it is added under the new id '{new}', and the Keychain entry under '{id}' belongs to the existing Account"
                            ),
                        }
                    };
                }
                None => {
                    let here = match dest {
                        Ok(d) => format!("provider {provider} at {}", d.goes_to()),
                        Err(why) => format!("provider {provider} ({why})"),
                    };
                    entry.outcome = Outcome::Clash { here };
                }
            }
            out.push(entry);
            continue;
        }
        let mut known = Vec::new();
        for action in ["config.widened", "config.narrowed"] {
            known.extend(
                (inputs.user_notes)(action, &id)
                    .map_err(|why| Stop(EXIT_ERRORS, format!("{why}. {did_not}")))?,
            );
        }
        let knows = known.iter().any(|n| {
            n.args
                .get("kind")
                .is_some_and(|k| k.starts_with("account_"))
        });
        entry.outcome = if inputs.recovered {
            Outcome::Unconfirmed {
                why: "this Mac's user store was created again after it was lost (marked recovered), so no project's confirmation is carried over".into(),
            }
        } else if knows {
            Outcome::Unconfirmed {
                why: format!(
                    "this Mac's user store already holds records of '{id}', so no project's confirmation is carried over"
                ),
            }
        } else if let Some((seq, hash)) = inputs.project.matching(&id, &account.provider, &endpoint)
        {
            Outcome::Carried { seq, hash }
        } else if !inputs.project.usable {
            Outcome::Unconfirmed {
                why: "this project's records cannot be read or its audit log does not verify, so no confirmation of it is carried over".into(),
            }
        } else {
            Outcome::Unconfirmed {
                why: "this project holds no confirmation of it for this provider and endpoint"
                    .into(),
            }
        };
        out.push(entry);
    }
    Ok(out)
}

/// `Notes` over a user-store reader that holds no store yet when `None`.
fn reader_notes(
    reader: &am_store::user::UserReader,
) -> impl Fn(&str, &str) -> Result<Vec<ConfigNote>, String> + '_ {
    move |action, target| {
        reader
            .config_note_args(action, target)
            .map_err(|e| e.to_string())
    }
}

/// The rule of a new id (owner, 2026-11-22, AD-15 *Migrate*): only on a real
/// clash, a new id the owner typed that is an Account id, not reserved,
/// named nowhere in this project and not on this Mac's list, unless the
/// list already holds it at this entry's destination (a re-run after a
/// crash).
fn check_renames(
    root: &Path,
    base: &[Entry],
    legacy: &LegacyAccounts,
    user: &AccountsFile,
    renames: &[(String, String)],
    manifest_renames: &[(String, String)],
) -> Result<(), Stop> {
    let mut olds: Vec<&str> = Vec::new();
    let mut news: Vec<&str> = Vec::new();
    for (old, new) in renames {
        // Story 4.49, review round 1: either id may be a key typed in its
        // place, so each is named only once it is known to be an id that
        // the project's file or this Mac's list holds.
        if olds.contains(&old.as_str()) {
            return refuse(format!(
                "one Account is given a new id twice. {NOT_SHOWN}. {NOT_MOVED}"
            ));
        }
        if news.contains(&new.as_str()) {
            return refuse(format!(
                "two Accounts are given the same new id. {NOT_SHOWN}. {NOT_MOVED}"
            ));
        }
        olds.push(old);
        news.push(new);
        let Some(entry) = base.iter().find(|e| e.id == *old) else {
            return refuse(format!(
                "a new id is refused: the id it replaces is not an entry of this project's {LEGACY_ACCOUNTS_FILE}; only an entry that clashes with this Mac's Accounts gets one. {NOT_SHOWN}. {NOT_MOVED}"
            ));
        };
        if !matches!(entry.outcome, Outcome::Clash { .. }) {
            return refuse(format!(
                "the new id for '{old}' is refused: '{old}' does not clash with this Mac's Accounts (it is {}), and a new id is only for one this Mac holds at another destination. {NOT_MOVED}",
                outcome_word(&entry.outcome)
            ));
        }
        // A re-run after a crash: the new id is there at this destination,
        // and this project's latest manifest, or the new id's own
        // `account_listed` record, records this very rename.
        let present = manifest_renames.iter().any(|(o, n)| o == old && n == new)
            && user_destination(user, new).is_some_and(|(provider, dest)| {
                provider == entry.provider
                    && dest.is_ok_and(|d| same_destination(&d, &entry.endpoint))
            });
        if present {
            continue;
        }
        if !am_config::is_config_id(new) {
            return refuse(format!(
                "the new id for '{old}' is refused: it is not an Account id; use lowercase letters, digits and single hyphens (kebab-case), for example {old}-old. {NOT_SHOWN}. {NOT_MOVED}"
            ));
        }
        if reserved(new) {
            return refuse(format!(
                "the new id for '{old}' is refused: '{new}' is a reserved local Account id. {NOT_MOVED}"
            ));
        }
        let uses = am_config::account_uses(root, new);
        if !uses.is_empty()
            || legacy
                .ids
                .iter()
                .any(|i| i.as_deref() == Some(new.as_str()))
        {
            let where_ = if uses.is_empty() {
                format!("an entry of {LEGACY_ACCOUNTS_FILE}")
            } else {
                uses.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            return refuse(format!(
                "the new id for '{old}' is refused: it is already named in this project ({}); choose an id named nowhere in it. {NOT_MOVED}",
                shown(&where_)
            ));
        }
        if user.has(new) {
            return refuse(format!(
                "the new id for '{old}' is refused: this Mac's Accounts already hold '{new}' (and no earlier move of this file added it there); choose an id this Mac does not have. {NOT_MOVED}"
            ));
        }
    }
    Ok(())
}

fn outcome_word(outcome: &Outcome) -> &'static str {
    match outcome {
        Outcome::Present => "present",
        Outcome::Clash { .. } => "clash",
        Outcome::Carried { .. } => "carried over",
        Outcome::Unconfirmed { .. } => "unconfirmed",
    }
}

/// The outcome as the page's answer spells it.
fn outcome_code(outcome: &Outcome) -> &'static str {
    match outcome {
        Outcome::Carried { .. } => "carried-over",
        other => outcome_word(other),
    }
}

/// The refusal of a clash without a new id, giving both destinations: `ours`
/// is this Mac's, `theirs` the project's.
fn clash_refusal(entries: &[Entry]) -> Result<(), AccountRefusal> {
    let clashes: Vec<(&Entry, &String)> = entries
        .iter()
        .filter_map(|e| match &e.outcome {
            Outcome::Clash { here } => Some((e, here)),
            _ => None,
        })
        .collect();
    if clashes.is_empty() {
        return Ok(());
    }
    let words: Vec<String> = clashes
        .iter()
        .map(|(e, here)| {
            format!(
                "'{0}' in this project's {LEGACY_ACCOUNTS_FILE} goes to {1}, and this Mac's Accounts hold '{0}' at {here}",
                e.id,
                e.destination()
            )
        })
        .collect();
    let details: Vec<serde_json::Value> = clashes
        .iter()
        .map(|(e, here)| serde_json::json!({ "id": e.id, "ours": here, "theirs": e.destination() }))
        .collect();
    Err(AccountRefusal {
        details: Some(serde_json::json!({ "clashes": details })),
        ..no(
            Kind::Clash,
            format!(
                "{}. Choose a new id for this project's one: it is added to this Mac under it, and what names it in this project is renamed. {NOT_MOVED}",
                words.join("; ")
            ),
        )
    })
}

// ------------------------------------------------------------ the sentences

/// The references of one id in the projects this Mac knows.
fn named(scan: &Scan) -> String {
    if scan.uses.is_empty() {
        "Nothing in the projects this Mac knows names it.".to_string()
    } else {
        format!("Named by {}.", scan.uses_words())
    }
}

/// One entry's words (one line; the page shows its id, its destination and
/// its outcome before them). `checked` is what the projects not checked add,
/// `here` where this Mac's Account of a renamed one's old id goes.
fn entry_words(
    e: &Entry,
    scan: &Scan,
    checked: &str,
    renamed: &[RenamedFile],
    here: Option<&str>,
) -> String {
    let (id, target, to) = (&e.id, &e.target, e.endpoint.goes_to());
    let named = named(scan);
    let after_rename = || {
        format!(
            "Renamed in this project, each keeping its destination: {} (each now names '{target}'). A template, another project or another Mac that names '{id}' will reach the existing '{id}' at its own destination, not this one, and this project's exports will carry '{target}'. {named}{checked}",
            renamed_lines(renamed)
        )
    };
    match &e.outcome {
        Outcome::Present if e.renamed() => format!(
            "This Mac's Accounts already hold '{target}' there, added by an earlier move of this file; nothing to add. {}",
            after_rename()
        ),
        Outcome::Present | Outcome::Clash { .. } => format!(
            "This Mac's Accounts already hold '{target}' at the same provider and endpoint; nothing to add."
        ),
        Outcome::Carried { seq, .. } => format!(
            "It moves to this Mac's Accounts, for every project: its calls go to {to}. This project's confirmation of it for that provider and endpoint (its audit entry {seq}) is carried over, so the key stored under '{id}' in this Mac's Keychain, if one exists, will be used for that destination; no key is read, asked for or stored now. {named}{checked}"
        ),
        Outcome::Unconfirmed { why } if e.renamed() => format!(
            "This project's '{id}' goes to {to}, and this Mac's Accounts hold '{id}' at {}; it is added to this Mac's Accounts as '{target}', unconfirmed ({why}): no key will be used for it until you confirm it with {} (a new key typed then). {}",
            here.unwrap_or("another destination"),
            key_use::confirm_on_card(target),
            after_rename()
        ),
        Outcome::Unconfirmed { why } => format!(
            "It moves to this Mac's Accounts, for every project: its calls go to {to}. It enters this Mac's list unconfirmed ({why}): no key will be used for it until you confirm it with {} (a new key typed then). {named}{checked}",
            key_use::confirm_on_card(target)
        ),
    }
}

/// The lines a new id renames in this project, in words.
fn renamed_lines(renamed: &[RenamedFile]) -> String {
    let lines: Vec<String> = renamed
        .iter()
        .map(|r| {
            let at: Vec<String> = r.lines.iter().map(u32::to_string).collect();
            format!("{} line {}", shown(&r.file), at.join(", "))
        })
        .collect();
    if lines.is_empty() {
        "nothing in this project names it".to_string()
    } else {
        lines.join("; ")
    }
}

/// The user file's audit note for a new Account (AD-15 *Record*).
fn note(e: &Entry, project: &ProjectId, references: &[String]) -> AuditNote {
    let mut args = BTreeMap::from([
        ("file".to_string(), USER_ACCOUNTS_FILE.to_string()),
        ("account".to_string(), e.target.clone()),
        ("provider".to_string(), e.provider.clone()),
        ("scheme".to_string(), e.endpoint.scheme.to_string()),
        ("host".to_string(), e.endpoint.host.clone()),
        ("port".to_string(), e.endpoint.port.to_string()),
        ("references".to_string(), references.join(", ")),
        ("project".to_string(), project.to_string()),
    ]);
    match &e.outcome {
        Outcome::Carried { seq, hash } => {
            args.insert("kind".into(), "account_added".into());
            args.insert("key".into(), "stored".into());
            args.insert("confirmation".into(), "migrated".into());
            args.insert("source_seq".into(), seq.to_string());
            args.insert("source_hash".into(), hash.clone());
        }
        _ => {
            args.insert("kind".into(), "account_listed".into());
            args.insert("confirmation".into(), "none".into());
        }
    }
    AuditNote {
        action: "config.widened".into(),
        target: e.target.clone(),
        args,
    }
}

/// The scans of every id the entries name on this Mac's list (references
/// and projects not checked), and one of no id.
fn scans(places: &Places, entries: &[Entry]) -> BTreeMap<String, Scan> {
    let mut out = BTreeMap::new();
    for e in entries {
        out.entry(e.target.clone())
            .or_insert_with(|| crate::user::scan(places, &e.target));
    }
    out.entry(String::new())
        .or_insert_with(|| crate::user::scan(places, ""));
    out
}

/// Refuses while a file of the project has an outside change not reloaded
/// (AD-16), but the old file itself, which no Reload takes in.
fn no_outside_change(project: &ProjectReads, did_not: &str) -> Result<(), Stop> {
    let history = am_store::StoreConfigHistory::new(&project.store)
        .map_err(|e| Stop(EXIT_ERRORS, format!("{e}. {did_not}")))?;
    let mut changed = am_config::outside_changes(&project.root, &history)
        .map_err(|e| Stop(EXIT_ERRORS, format!("{e}. {did_not}")))?;
    changed.retain(|file| file != LEGACY_ACCOUNTS_FILE);
    if changed.is_empty() {
        return Ok(());
    }
    refuse(format!(
        "{} in the project {} changed on disk outside the app and the change is not reloaded, so nothing is written over it. {did_not}. Put each file back as the app last wrote it, or choose Reload at the top of the page, then try again",
        shown(&changed.join(", ")),
        shown(&project.root.display().to_string())
    ))
}

/// The old file's errors as a refusal (no value from the file is shown).
fn legacy_problems(legacy: &LegacyAccounts, root: &Path, did_not: &str) -> Result<(), Stop> {
    let file = shown(&root.join(LEGACY_ACCOUNTS_FILE).display().to_string());
    // Only an id that is one and looks like no key.
    let ids: Vec<String> = legacy
        .entries
        .iter()
        .filter(|e| !e.clean)
        .filter_map(|e| e.id.as_ref().map(|id| format!("'{id}'")))
        .collect();
    let named = if ids.is_empty() {
        String::new()
    } else {
        format!(", in the entry {}", ids.join(", "))
    };
    if !legacy.secret_lines.is_empty() {
        let lines: Vec<String> = legacy.secret_lines.iter().map(u32::to_string).collect();
        return refuse(format!(
            "{file} holds a secret-looking value (line {}{named}), and no key may reach this Mac's list, History or a backup; remove it from the file by hand (keys live in the Keychain), then run this command again. {did_not}",
            lines.join(", ")
        ));
    }
    // Never the errors' own words, which may quote a value.
    if !legacy.errors.is_empty() {
        let lines: Vec<String> = legacy.error_lines.iter().map(u32::to_string).collect();
        let at = if lines.is_empty() {
            String::new()
        } else {
            format!(" (line {}{named})", lines.join(", "))
        };
        return refuse(format!(
            "{file} has errors{at}, which `agentic validate` names; fix them by hand, then run this command again. {did_not}"
        ));
    }
    Ok(())
}

fn read_legacy(root: &Path, did_not: &str) -> Result<Option<Vec<u8>>, Stop> {
    match std::fs::read(root.join(LEGACY_ACCOUNTS_FILE)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => refuse(format!(
            "{} cannot be read ({e}). {did_not}",
            shown(&root.join(LEGACY_ACCOUNTS_FILE).display().to_string())
        )),
    }
}

// -------------------------------------------------------------------- move

/// A planned move: what the person is shown, and what it was built on, read
/// again under `user.lock`.
struct Move {
    sentence: String,
    shown: Vec<MigrateEntryDto>,
    typed: Vec<String>,
    binding: String,
    standing: Standing,
    entries: Vec<Entry>,
    scans: BTreeMap<String, Scan>,
    bytes: Vec<u8>,
    /// The new ids given: `(old, new)`.
    pairs: Vec<(String, String)>,
    /// What each of `pairs` renames on its own.
    renamed_by: BTreeMap<String, Vec<RenamedFile>>,
    /// The whole rename, in order, as the writer applies it.
    planned: Vec<RenamedFile>,
}

/// What a move or a rollback would do: reads only.
pub(super) fn plan(site: &Site<'_>, ask: &MigrateAsk) -> Result<MigratePlanned, AccountRefusal> {
    let project = site.open()?;
    if ask.rollback {
        let back = plan_rollback(site, project, ask)?;
        return Ok(MigratePlanned {
            sentence: back.sentence,
            entries: Vec::new(),
            typed: vec![ROLLBACK_WORD.to_string()],
            binding: back.binding,
        });
    }
    let planned = plan_move(site, project, &ask.renames)?;
    Ok(MigratePlanned {
        sentence: planned.sentence,
        entries: planned.shown,
        typed: planned.typed,
        binding: planned.binding,
    })
}

/// The confirmed move or rollback; the open project then takes it in, also
/// when it failed, which may be after it changed the project's files.
pub(super) fn migrate(
    site: &Site<'_>,
    by: &Actor,
    ask: &MigrateAsk,
    binding: &str,
) -> Result<AccountDoneDto, AccountRefusal> {
    person_only(by)?;
    let project = site.open()?;
    let done = card::telling(|told| {
        if ask.rollback {
            roll_back(site, project, ask, binding, told)
        } else {
            move_accounts(site, project, &ask.renames, binding, told)
        }
    });
    (project.after_migrate)();
    done
}

/// What the page offers for the open project's old file: *Migrate…* while it
/// is there, *Put the old file back…* once it is gone and its backup fits.
pub(super) fn offer(places: &Places, project: &ProjectReads) -> Option<MigrateOfferDto> {
    if std::fs::symlink_metadata(project.root.join(LEGACY_ACCOUNTS_FILE)).is_ok() {
        return Some(MigrateOfferDto {
            words: format!(
                "This project still has its old Accounts file ({LEGACY_ACCOUNTS_FILE}), so nothing in it can run. Accounts are kept on this Mac now, for every project: {MIGRATE} moves them here and removes the file, after a backup. No key is read."
            ),
            rollback: false,
        });
    }
    latest_backup(places, &project.project_id, NOT_ROLLED_BACK).ok()?;
    Some(MigrateOfferDto {
        words: format!(
            "This project's Accounts were moved to this Mac, and its old file ({LEGACY_ACCOUNTS_FILE}) is kept as a backup. With the old file back, nothing in this project runs."
        ),
        rollback: true,
    })
}

fn plan_move(
    site: &Site<'_>,
    project: &ProjectReads,
    renames: &[(String, String)],
) -> Result<Move, AccountRefusal> {
    let invalid = stopped(Kind::Invalid);
    let unread = |why: String| no(Kind::Failed, format!("{why}. {NOT_MOVED}"));
    let (places, root) = (site.places, project.root.as_path());
    no_links(root, NOT_MOVED).map_err(&invalid)?;
    no_outside_change(project, NOT_MOVED).map_err(&invalid)?;
    let standing = stand(places, NOT_MOVED).map_err(&invalid)?;
    let Some(bytes) = read_legacy(root, NOT_MOVED).map_err(&invalid)? else {
        return Err(no(
            Kind::Invalid,
            format!(
                "there is nothing to move: the project {} has no {LEGACY_ACCOUNTS_FILE}, and its Accounts are on this Mac already. {NOT_MOVED}",
                shown(&root.display().to_string())
            ),
        ));
    };
    let legacy = am_config::legacy_accounts(&bytes);
    legacy_problems(&legacy, root, NOT_MOVED).map_err(&invalid)?;
    let recovered = crate::user::recovered(places).map_err(unread)?;
    let user_reader = crate::user::reader(places).map_err(unread)?;
    let notes = reader_notes(&user_reader);
    let records = ProjectRecords::read(&project.layout.state_db(), &legacy.accounts.ids());
    let mut recorded = recorded_renames(places, &project.project_id);
    recorded.extend(listed_renames(renames, &legacy, &notes, &project.project_id).map_err(unread)?);
    let mut inputs = Inputs {
        legacy: &legacy,
        user: &standing.file,
        renames: &[],
        recovered,
        user_notes: &notes,
        project: &records,
        manifest_renames: &recorded,
    };
    let base = outcomes(&inputs).map_err(&invalid)?;
    check_renames(root, &base, &legacy, &standing.file, renames, &recorded).map_err(&invalid)?;
    inputs.renames = renames;
    let entries = outcomes(&inputs).map_err(&invalid)?;
    clash_refusal(&entries)?;
    let scans = scans(places, &entries);
    // The renames, as they would be written (named in the sentence and
    // recorded in the manifest).
    let pairs: Vec<(String, String)> = entries
        .iter()
        .filter(|e| e.renamed())
        .map(|e| (e.id.clone(), e.target.clone()))
        .collect();
    let renamed_files = |pairs: &[(String, String)]| {
        am_config::account_renames(root, pairs)
            .map_err(|e| no(Kind::Invalid, format!("{}. {NOT_MOVED}", write_words(&e))))
    };
    let mut renamed_by: BTreeMap<String, Vec<RenamedFile>> = BTreeMap::new();
    for pair in &pairs {
        renamed_by.insert(pair.0.clone(), renamed_files(std::slice::from_ref(pair))?);
    }
    // The whole rename, planned in order as the writer applies it: its
    // before and after bytes are what the manifest records and what the
    // writer must still find.
    let planned = renamed_files(&pairs)?;
    let sentence = format!(
        "This moves the Accounts of {} to this Mac's Accounts ({}). Each new one is added only once you type its id; then {LEGACY_ACCOUNTS_FILE} is backed up to {} and removed from the project (you can put it back from there on this page). No key is read, asked for or stored.",
        shown(&root.join(LEGACY_ACCOUNTS_FILE).display().to_string()),
        shown(&places.user.accounts_file().display().to_string()),
        shown(
            &places
                .user
                .accounts_migrate_backups(&project.project_id)
                .display()
                .to_string()
        ),
    );
    // The same projects for every id, from the scan the recheck under the
    // lock compares.
    let checked = scans.get("").map_or_else(String::new, |scan| {
        not_checked(&scan.unreachable_words(site.identity))
    });
    let shown_entries: Vec<MigrateEntryDto> = entries
        .iter()
        .map(|e| {
            let scan = scans.get(&e.target).cloned().unwrap_or_default();
            let here = user_destination(&standing.file, &e.id).map(|(provider, dest)| match dest {
                Ok(d) => format!("provider {provider} at {}", d.goes_to()),
                Err(why) => format!("provider {provider} ({why})"),
            });
            let renamed = renamed_by.get(&e.id).cloned().unwrap_or_default();
            MigrateEntryDto {
                id: e.id.clone(),
                new_id: e.renamed().then(|| e.target.clone()),
                destination: e.destination(),
                outcome: outcome_code(&e.outcome).to_string(),
                words: entry_words(e, &scan, &checked, &renamed, here.as_deref()),
            }
        })
        .collect();
    // What the person cannot read whole, they cannot confirm.
    if !change::shown_whole(&sentence)
        || !shown_entries
            .iter()
            .all(|e| change::shown_whole(&e.destination) && change::shown_whole(&e.words))
    {
        return Err(no(Kind::Invalid, change::not_shown_whole(NOT_MOVED)));
    }
    let binding = digest(&[
        "migrate",
        &format!("{renames:?}"),
        &sentence,
        &format!("{shown_entries:?}"),
        &format!("{entries:?}"),
        &format!("{:?}", standing.file.sha256),
        &sha256_hex(&bytes),
        &planned
            .iter()
            .map(|r| format!("{:?} {}", r.file, r.before_sha256()))
            .collect::<Vec<_>>()
            .join("\n"),
        &scans
            .iter()
            .map(|(id, s)| format!("{id:?} {:?} {:?}", s.uses, s.unreachable))
            .collect::<Vec<_>>()
            .join("\n"),
    ]);
    Ok(Move {
        sentence,
        shown: shown_entries,
        typed: entries
            .iter()
            .filter(|e| e.is_new() || e.renamed())
            .map(|e| e.target.clone())
            .collect(),
        binding,
        standing,
        entries,
        scans,
        bytes,
        pairs,
        renamed_by,
        planned,
    })
}

/// The project's writer the desk holds, never one opened here: that would
/// remove the temp file of a save under way.
fn project_writer<'a>(
    project: &'a ProjectReads,
    did_not: &str,
) -> Result<&'a ConfigWriter, AccountRefusal> {
    let writer = project
        .writer
        .as_deref()
        .map_err(|why| no(Kind::Failed, format!("{why}. {did_not}")))?;
    #[cfg(feature = "test-support")]
    writer.fail_at(crate::runtime::testing::writer_fail_point(&project.root));
    Ok(writer)
}

fn move_accounts(
    site: &Site<'_>,
    project: &ProjectReads,
    renames: &[(String, String)],
    binding: &str,
    told: &mut String,
) -> Result<AccountDoneDto, AccountRefusal> {
    let places = site.places;
    let root = project.root.as_path();
    let root_shown = shown(&root.display().to_string());
    let then = plan_move(site, project, renames).map_err(add::again)?;
    if then.binding != binding {
        return Err(no(
            Kind::Changed,
            format!(
                "something this was built on changed since you were shown it: the project's {LEGACY_ACCOUNTS_FILE}, this Mac's Accounts, their records, or what names them. {NOT_MOVED}; start again to see how things are now"
            ),
        ));
    }
    // Before the lock: a project that cannot be written is refused before
    // this Mac's Accounts are.
    let writer = project_writer(project, NOT_MOVED)?;
    // Under `user.lock`: everything again on a fresh read, then one
    // user-store transaction per new Account.
    let (written, settled) = {
        let locked = card::lock(places, NOT_MOVED, told)?;
        let (entries, scans) = still_as_shown(places, &locked, project, renames, &then)
            .map_err(stopped(Kind::Changed))?;
        let mut written: Vec<String> = Vec::new();
        for e in entries.iter().filter(|e| e.is_new()) {
            let references: Vec<String> = scans
                .get(&e.target)
                .map(|s| {
                    s.uses
                        .iter()
                        .map(|(root, u)| format!("{}:{u}", root.display()))
                        .collect()
                })
                .unwrap_or_default();
            let note = note(e, &project.project_id, &references);
            let file = am_config::accounts_file(places.user.dir());
            // Story 4.17 (AD-15 *Record*): the new id typed for this Account
            // confirms its widening only.
            let typed = WideningConsent::typed_account_ids([e.target.clone()]);
            let result = match (&file.sha256, file.exists) {
                (Some(built_on), true) => locked.writer.apply_with_audit_confirmed(
                    owner(),
                    am_config::add_account_edit(
                        &file,
                        &e.target,
                        &e.provider,
                        e.name.as_deref(),
                        e.endpoint.written(),
                        // A migrated Account keeps its key (story 2.10).
                        am_config::KeyState::Stored,
                    ),
                    built_on,
                    vec![note],
                    &typed,
                ),
                _ => am_config::new_accounts_file(
                    &e.target,
                    &e.provider,
                    e.name.as_deref(),
                    e.endpoint.written(),
                    am_config::KeyState::Stored,
                )
                .and_then(|bytes| {
                    locked.writer.create_confirmed(
                        owner(),
                        ConfigCreate {
                            file: USER_ACCOUNTS_FILE.into(),
                            bytes,
                            audit: vec![note],
                        },
                        &typed,
                    )
                }),
            };
            if let Err(err) = result {
                let done = if written.is_empty() {
                    "No Account was added".to_string()
                } else {
                    format!(
                        "Already added to this Mac's Accounts: {} (they count as present from now on)",
                        written.join(", ")
                    )
                };
                return Err(no(
                    Kind::Failed,
                    format!(
                        "the Account '{}' was not added: {}. {done}; {LEGACY_ACCOUNTS_FILE} was not removed. Choose {MIGRATE} again",
                        e.target,
                        write_words(&err)
                    ),
                ));
            }
            written.push(format!("{} ({})", e.target, outcome_word(&e.outcome)));
        }
        (written, card::settled(&locked))
    };
    let (entries, bytes) = (&then.entries, &then.bytes);
    const FINISH: &str = "choose Migrate… again to finish (the Accounts count as present)";
    let added = if written.is_empty() {
        "no Account needed adding".to_string()
    } else {
        format!("added {}", written.join(", "))
    };
    // The backup, then its checks, then the removal.
    let backup = write_backup(
        places,
        &project.project_id,
        bytes,
        &then.pairs,
        &then.renamed_by,
        &then.planned,
    )
    .map_err(|why| {
        no(
            Kind::Failed,
            format!(
                "this Mac's Accounts are updated ({added}), but the backup of {LEGACY_ACCOUNTS_FILE} could not be written ({}), so the file was not removed; {FINISH}",
                shown(&why)
            ),
        )
    })?;
    #[cfg(feature = "test-support")]
    crate::runtime::testing::run_before_backup_check(root);
    let parsed = sha256_hex(bytes);
    let copy_ok = std::fs::read(&backup.0).is_ok_and(|b| sha256_hex(&b) == parsed);
    let file_ok =
        std::fs::read(root.join(LEGACY_ACCOUNTS_FILE)).is_ok_and(|b| sha256_hex(&b) == parsed);
    if !copy_ok || !file_ok {
        let which = if file_ok {
            "the backup copy"
        } else {
            "the project's file"
        };
        return Err(no(
            Kind::Failed,
            format!(
                "{which} no longer holds the bytes read from {LEGACY_ACCOUNTS_FILE}, so nothing was removed. This Mac's Accounts are updated ({added}); {FINISH}"
            ),
        ));
    }
    let mut steps: Vec<MigrationStep> = then
        .pairs
        .iter()
        .map(|(old, new)| MigrationStep::RenameAccount {
            old: old.clone(),
            new: new.clone(),
        })
        .collect();
    // The exact files the renames may write, as shown (empty included).
    steps.push(MigrationStep::Expects {
        files: then
            .planned
            .iter()
            .map(|r| (r.file.clone(), r.before_sha256()))
            .collect(),
    });
    steps.push(MigrationStep::Remove {
        file: LEGACY_ACCOUNTS_FILE.into(),
        before_sha256: parsed,
    });
    let history = writer
        .apply_migration(owner(), ConfigMigration { steps })
        .map_err(|e| {
            no(
                Kind::Failed,
                format!(
                    "this Mac's Accounts are updated ({added}) and {LEGACY_ACCOUNTS_FILE} is backed up to {}, but the project's files were not changed to the end: {}. To go on, {FINISH}",
                    shown(&backup.0.display().to_string()),
                    write_words(&e)
                ),
            )
        })?;
    let entry_id = history
        .iter()
        .find(|h| h.file == LEGACY_ACCOUNTS_FILE)
        .map(|h| h.id.to_string());
    let removal = entry_id
        .as_ref()
        .map_or_else(String::new, |id| format!(" (History entry {id})"));
    let renamed: Vec<String> = history
        .iter()
        .filter(|h| h.file != LEGACY_ACCOUNTS_FILE)
        .map(|h| shown(&h.file))
        .collect();
    let renamed = if renamed.is_empty() {
        String::new()
    } else {
        format!(" Renamed in this project: {}.", renamed.join(", "))
    };
    let unconfirmed: Vec<&str> = entries
        .iter()
        .filter(|e| matches!(e.outcome, Outcome::Unconfirmed { .. }))
        .map(|e| e.target.as_str())
        .collect();
    let confirm = if unconfirmed.is_empty() {
        String::new()
    } else {
        format!(
            " Unconfirmed, so no key is used until each is confirmed with {} on its card: {}.",
            key_use::CONFIRM,
            unconfirmed.join(", ")
        )
    };
    let words = format!(
        "Moved the Accounts of {root_shown} to this Mac's Accounts ({}): {added}.{confirm}{renamed} Removed {LEGACY_ACCOUNTS_FILE}{removal}; its backup is {}, and Put the old file back… restores it.{settled}",
        shown(&places.user.accounts_file().display().to_string()),
        shown(&backup.0.display().to_string())
    );
    Ok(AccountDoneDto {
        id: project.project_id.to_string(),
        words,
        entry_id,
        models: Vec::new(),
        key_check: None,
    })
}

/// Under `user.lock`: the user file, the ids and their records, the old
/// file's bytes and the references read again; anything that changed since
/// the sentences refuses, to start again. Returns the fresh entries and
/// scans (equal to what was shown).
fn still_as_shown(
    places: &Places,
    locked: &Locked,
    project: &ProjectReads,
    renames: &[(String, String)],
    then: &Move,
) -> Result<(Vec<Entry>, BTreeMap<String, Scan>), Stop> {
    let root = project.root.as_path();
    let changed = |what: &str| -> Result<(), Stop> {
        refuse(format!(
            "{what} changed since you were shown this, so what you confirmed is not what would be written. {NOT_MOVED}; start again"
        ))
    };
    let now = locked
        .standing(places)
        .map_err(|why| Stop(EXIT_ERRORS, format!("{why}. {NOT_MOVED}")))?;
    if now.outside_change() {
        return refuse(crate::user::outside_words(places, NOT_MOVED));
    }
    // The project as shown: no link, no outside change, the old file's
    // bytes.
    no_links(root, NOT_MOVED)?;
    no_outside_change(project, NOT_MOVED)?;
    if read_legacy(root, NOT_MOVED)?.as_deref() != Some(then.bytes.as_slice()) {
        changed(&format!("the project's {LEGACY_ACCOUNTS_FILE}"))?;
    }
    // The whole file, so the app's own write of another Account since then
    // refuses too (AD-15; story 5.77). An unreadable file has no hash, as no
    // file has.
    if now.file.problem.is_some() || now.file.sha256 != then.standing.file.sha256 {
        changed(&format!("this Mac's {USER_ACCOUNTS_FILE}"))?;
    }
    let legacy = am_config::legacy_accounts(&then.bytes);
    let guard = locked.history.clone();
    let notes = move |action: &str, target: &str| {
        guard
            .config_note_args(action, target)
            .map_err(|e| e.to_string())
    };
    let recovered = locked
        .history
        .is_recovered()
        .map_err(|e| Stop(EXIT_ERRORS, format!("{e}. {NOT_MOVED}")))?;
    let records = ProjectRecords::read(&project.layout.state_db(), &legacy.accounts.ids());
    let mut recorded = recorded_renames(places, &project.project_id);
    recorded.extend(
        listed_renames(renames, &legacy, &notes, &project.project_id)
            .map_err(|why| Stop(EXIT_ERRORS, format!("{why}. {NOT_MOVED}")))?,
    );
    let mut inputs = Inputs {
        legacy: &legacy,
        user: &now.file,
        renames: &[],
        recovered,
        user_notes: &notes,
        project: &records,
        manifest_renames: &recorded,
    };
    // A new id's rule again: it may have been named meanwhile.
    let base = outcomes(&inputs)?;
    check_renames(root, &base, &legacy, &now.file, renames, &recorded)?;
    inputs.renames = renames;
    let entries = outcomes(&inputs)?;
    if entries != then.entries {
        changed("this Mac's Accounts or their records (or this project's records)")?;
    }
    let scans = scans(places, &entries);
    for (id, scan) in &scans {
        let before = then.scans.get(id);
        if before.map(|s| (&s.uses, &s.unreachable)) != Some((&scan.uses, &scan.unreachable)) {
            changed(&format!("what names the Account '{id}'"))?;
        }
    }
    Ok((entries, scans))
}

// ------------------------------------------------------------------ backup

/// Writes `<ts>.yaml` (the parsed bytes) and `<ts>.manifest.yaml` (0600)
/// in the project's backup folder (0700), each fsynced, and returns their
/// paths. A name already taken gets `~<n>`, which sorts after it.
fn write_backup(
    places: &Places,
    project: &ProjectId,
    bytes: &[u8],
    pairs: &[(String, String)],
    renamed_by: &BTreeMap<String, Vec<RenamedFile>>,
    planned: &[RenamedFile],
) -> Result<(PathBuf, PathBuf), String> {
    let dir = places.user.accounts_migrate_backups(project);
    for d in [
        places
            .user
            .accounts_migrate_backups_root()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default(),
        places.user.accounts_migrate_backups_root(),
        dir.clone(),
    ] {
        crate::runtime::ensure_private_dir(&d).map_err(|r| r.0)?;
    }
    let stamp = jiff::Timestamp::now()
        .strftime("%Y%m%dT%H%M%S%.6fZ")
        .to_string();
    let backup_sha = sha256_hex(bytes);
    let mut n = 1;
    let (backup, manifest, name) = loop {
        let stem = if n == 1 {
            stamp.clone()
        } else {
            format!("{stamp}~{n}")
        };
        let backup = dir.join(format!("{stem}.yaml"));
        let manifest = dir.join(format!("{stem}.manifest.yaml"));
        if !backup.exists() && !manifest.exists() {
            break (backup, manifest, format!("{stem}.yaml"));
        }
        if n >= 100 {
            return Err(format!("no free backup name in {}", dir.display()));
        }
        n += 1;
    };
    write_new(&backup, bytes)?;
    let mut text = format!(
        "schema_version: 1\nproject_id: {project}\nfile: {LEGACY_ACCOUNTS_FILE}\nbackup: {name}\nbackup_sha256: {backup_sha}\ncreated_at: {}\n",
        am_store::ts(jiff::Timestamp::now())
    );
    if pairs.is_empty() {
        text.push_str("renames: []\n");
    } else {
        text.push_str("renames:\n");
        for (old, new) in pairs {
            text.push_str(&format!("  - old: {old}\n    new: {new}\n"));
            let files = renamed_by.get(old).cloned().unwrap_or_default();
            if files.is_empty() {
                text.push_str("    files: []\n");
                continue;
            }
            text.push_str("    files:\n");
            for f in files {
                // The hashes of the whole rename as written, not of this
                // pair's preview on its own.
                let f = planned
                    .iter()
                    .find(|p| p.file == f.file)
                    .map(|p| RenamedFile {
                        lines: f.lines.clone(),
                        ..p.clone()
                    })
                    .unwrap_or(f);
                let lines: Vec<String> = f.lines.iter().map(u32::to_string).collect();
                text.push_str(&format!(
                    "      - file: \"{}\"\n        lines: [{}]\n        before_sha256: {}\n        after_sha256: {}\n",
                    f.file.replace('\\', "\\\\").replace('"', "\\\""),
                    lines.join(", "),
                    f.before_sha256(),
                    f.after_sha256()
                ));
            }
        }
    }
    write_new(&manifest, text.as_bytes())?;
    std::fs::File::open(&dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| format!("cannot sync {}: {e}", dir.display()))?;
    Ok((backup, manifest))
}

/// A new owner-only file holding `bytes`, fsynced; never over a file.
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut f = crate::runtime::private_options()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// The latest backup of a project and what its manifest records.
struct Backup {
    path: PathBuf,
    bytes: Vec<u8>,
    manifest_sha256: String,
    /// The ids the manifest lists as given a new id (`old`, `new`).
    renames: Vec<(String, String)>,
}

/// Reads the latest backup of `project` and checks it against its
/// manifest; refused in words when there is none, a half is missing, or
/// the hash differs.
fn latest_backup(places: &Places, project: &ProjectId, did_not: &str) -> Result<Backup, Stop> {
    let dir = places.user.accounts_migrate_backups(project);
    let none = || {
        refuse(format!(
            "there is no backup of this project's {LEGACY_ACCOUNTS_FILE} on this Mac ({MIGRATE} writes one in {} before it removes the file), so there is nothing to put back. {did_not}",
            shown(&dir.display().to_string())
        ))
    };
    let Ok(read) = std::fs::read_dir(&dir) else {
        return none();
    };
    let mut stems: BTreeMap<String, (bool, bool)> = BTreeMap::new();
    for e in read.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(stem) = name.strip_suffix(".manifest.yaml") {
            stems.entry(stem.to_string()).or_default().1 = true;
        } else if let Some(stem) = name.strip_suffix(".yaml") {
            stems.entry(stem.to_string()).or_default().0 = true;
        }
    }
    let Some((stem, (has_backup, has_manifest))) = stems.into_iter().next_back() else {
        return none();
    };
    let path = dir.join(format!("{stem}.yaml"));
    let manifest_path = dir.join(format!("{stem}.manifest.yaml"));
    if !has_manifest {
        return refuse(format!(
            "the manifest of the latest backup ({}) is missing, so the backup cannot be checked. {did_not}",
            shown(&manifest_path.display().to_string())
        ));
    }
    if !has_backup {
        return refuse(format!(
            "the latest backup ({}) is missing beside its manifest. {did_not}",
            shown(&path.display().to_string())
        ));
    }
    let bytes = std::fs::read(&path).map_err(|e| {
        Stop(
            EXIT_ERRORS,
            format!(
                "the backup {} cannot be read ({e}). {did_not}",
                shown(&path.display().to_string())
            ),
        )
    })?;
    let manifest = std::fs::read_to_string(&manifest_path).map_err(|e| {
        Stop(
            EXIT_ERRORS,
            format!(
                "the manifest {} cannot be read ({e}). {did_not}",
                shown(&manifest_path.display().to_string())
            ),
        )
    })?;
    let field = |key: &str| {
        manifest.lines().find_map(|l| {
            l.strip_prefix(key)
                .and_then(|rest| rest.strip_prefix(": "))
                .map(str::trim)
        })
    };
    let fits = field("backup_sha256") == Some(sha256_hex(&bytes).as_str())
        && field("project_id") == Some(project.to_string().as_str())
        && field("backup") == Some(format!("{stem}.yaml").as_str());
    if !fits {
        return refuse(format!(
            "the latest backup {} does not match the hash its manifest records (it was changed or replaced), so it is not restored. {did_not}",
            shown(&path.display().to_string())
        ));
    }
    let renames = manifest_renames(&manifest);
    Ok(Backup {
        path,
        bytes,
        manifest_sha256: sha256_hex(manifest.as_bytes()),
        renames,
    })
}

/// The renames a manifest lists (`old`, `new`).
fn manifest_renames(manifest: &str) -> Vec<(String, String)> {
    let mut renames = Vec::new();
    let mut old: Option<String> = None;
    for line in manifest.lines() {
        if let Some(id) = line.strip_prefix("  - old: ") {
            old = Some(id.trim().to_string());
        } else if let Some(id) = line.strip_prefix("    new: ")
            && let Some(o) = old.take()
        {
            renames.push((o, id.trim().to_string()));
        }
    }
    renames
}

/// The renames this project's latest manifest records (none when there is
/// no manifest, or it names another project): a re-run after a crash finds
/// their new ids present (story 2.13).
fn recorded_renames(places: &Places, project: &ProjectId) -> Vec<(String, String)> {
    let dir = places.user.accounts_migrate_backups(project);
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let latest = read
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_string_lossy()
                .strip_suffix(".manifest.yaml")
                .map(str::to_string)
        })
        .max();
    let Some(stem) = latest else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(dir.join(format!("{stem}.manifest.yaml"))) else {
        return Vec::new();
    };
    let ours = text.lines().any(|l| {
        l.strip_prefix("project_id: ").map(str::trim) == Some(project.to_string().as_str())
    });
    if ours {
        manifest_renames(&text)
    } else {
        Vec::new()
    }
}

/// The renames whose new id an earlier move already listed (an owner
/// `account_listed` record of `new` naming this project and the old entry's
/// provider, scheme, host and port): a move stopped after the user records
/// committed and before the manifest existed is completed by the next one
/// (story 2.13).
fn listed_renames(
    renames: &[(String, String)],
    legacy: &LegacyAccounts,
    notes: Notes<'_>,
    project: &ProjectId,
) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (old, new) in renames {
        let Some(account) = legacy.accounts.get(old) else {
            continue;
        };
        let Ok(endpoint) = endpoint_of(&account.provider, account.base_url.as_deref(), "base_url")
        else {
            continue;
        };
        let port = endpoint.port.to_string();
        let project = project.to_string();
        let listed = notes("config.widened", new)?.iter().any(|n| {
            let arg = |k: &str| n.args.get(k).map(String::as_str);
            matches!(n.actor, Actor::Human { .. })
                && n.file == USER_ACCOUNTS_FILE
                && arg("kind") == Some("account_listed")
                && arg("project") == Some(project.as_str())
                && arg("provider") == Some(account.provider.as_str())
                && arg("scheme") == Some(endpoint.scheme)
                && arg("host") == Some(endpoint.host.as_str())
                && arg("port") == Some(port.as_str())
        });
        if listed {
            out.push((old.clone(), new.clone()));
        }
    }
    Ok(out)
}

/// Refuses a project whose `models/` or `models/accounts.yaml` is a link
/// (Adversarial 8): the file could be read through it but never removed, so
/// nothing is asked or written.
fn no_links(root: &Path, did_not: &str) -> Result<(), Stop> {
    for path in [root.join("models"), root.join(LEGACY_ACCOUNTS_FILE)] {
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            return refuse(format!(
                "{} is a link, and the app moves and removes only a project's own files, never through a link; replace the link with the file itself, then run this command again. {did_not}",
                shown(&path.display().to_string())
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- rollback

/// Refuses a restored id this Mac's list holds at another destination than
/// the backup's entry (renamed ids are exempt: the project names their new
/// ids).
fn restorable(backup: &Backup, user: &AccountsFile, did_not: &str) -> Result<(), Stop> {
    let legacy = am_config::legacy_accounts(&backup.bytes);
    for account in legacy.accounts.accounts() {
        if backup.renames.iter().any(|(old, _)| *old == account.id) {
            continue;
        }
        let Some((provider, dest)) = user_destination(user, &account.id) else {
            continue;
        };
        let ours = endpoint_of(&account.provider, account.base_url.as_deref(), "base_url");
        let same = provider == account.provider
            && matches!((&dest, &ours), (Ok(a), Ok(b)) if same_destination(a, b));
        if !same {
            return refuse(format!(
                "this Mac's Accounts hold '{}' at another destination than the backup's '{}' ({}), so restoring the file would name an Account this project never confirmed there. {did_not}",
                account.id,
                account.id,
                match dest {
                    Ok(d) => format!("provider {provider} at {}", d.goes_to()),
                    Err(why) => format!("provider {provider}: {why}"),
                }
            ));
        }
    }
    Ok(())
}

/// A planned rollback.
struct Back {
    sentence: String,
    binding: String,
    backup: Backup,
}

fn plan_rollback(
    site: &Site<'_>,
    project: &ProjectReads,
    ask: &MigrateAsk,
) -> Result<Back, AccountRefusal> {
    let invalid = stopped(Kind::Invalid);
    if !ask.renames.is_empty() {
        return Err(no(
            Kind::Invalid,
            format!("putting the old file back takes no new ids. {NOT_ROLLED_BACK}"),
        ));
    }
    let places = site.places;
    let file = project.root.join(LEGACY_ACCOUNTS_FILE);
    if std::fs::symlink_metadata(&file).is_ok() {
        return Err(no(
            Kind::Invalid,
            format!(
                "the project's {LEGACY_ACCOUNTS_FILE} ({}) exists again, and it is put back only when it is absent. {NOT_ROLLED_BACK}",
                shown(&file.display().to_string())
            ),
        ));
    }
    no_outside_change(project, NOT_ROLLED_BACK).map_err(&invalid)?;
    let standing = stand(places, NOT_ROLLED_BACK).map_err(&invalid)?;
    let backup = latest_backup(places, &project.project_id, NOT_ROLLED_BACK).map_err(&invalid)?;
    let legacy = am_config::legacy_accounts(&backup.bytes);
    if !legacy.secret_lines.is_empty() {
        return Err(no(
            Kind::Invalid,
            format!(
                "the backup {} holds a secret-looking value, so it is not restored. {NOT_ROLLED_BACK}",
                shown(&backup.path.display().to_string())
            ),
        ));
    }
    restorable(&backup, &standing.file, NOT_ROLLED_BACK).map_err(&invalid)?;
    let renames = if backup.renames.is_empty() {
        "The move renamed nothing in this project.".to_string()
    } else {
        let all: Vec<String> = backup
            .renames
            .iter()
            .map(|(old, new)| format!("'{new}' (was '{old}')"))
            .collect();
        shown(&format!(
            "The new ids given when it was moved stay: this project's references keep {}, because each keeps its original destination, while '{}' on this Mac's Accounts is another Account at another destination; reverting them would move them there.",
            all.join(", "),
            backup
                .renames
                .iter()
                .map(|(old, _)| old.as_str())
                .collect::<Vec<_>>()
                .join("', '")
        ))
    };
    let sentence = format!(
        "This puts the old Accounts file of {} back: {LEGACY_ACCOUNTS_FILE} is re-created byte for byte from the backup {}. It is a project file again, read by nothing, and nothing in this project runs while it is there. {renames} This Mac's Accounts, their records and the Keychain are left as they are, so the Accounts moved stay on this Mac.",
        shown(&project.root.display().to_string()),
        shown(&backup.path.display().to_string())
    );
    if !change::shown_whole(&sentence) {
        return Err(no(Kind::Invalid, change::not_shown_whole(NOT_ROLLED_BACK)));
    }
    let binding = digest(&[
        "rollback",
        &sentence,
        &sha256_hex(&backup.bytes),
        &backup.manifest_sha256,
        &format!("{:?}", standing.file.sha256),
    ]);
    Ok(Back {
        sentence,
        binding,
        backup,
    })
}

/// The rollback planned again, refused unless it is the one confirmed.
fn rollback_as_shown(
    site: &Site<'_>,
    project: &ProjectReads,
    ask: &MigrateAsk,
    binding: &str,
) -> Result<Back, AccountRefusal> {
    let back = plan_rollback(site, project, ask).map_err(add::again)?;
    if back.binding != binding {
        return Err(no(
            Kind::Changed,
            format!(
                "the backup or this Mac's Accounts changed since you were shown this. {NOT_ROLLED_BACK}; start again to see how things are now"
            ),
        ));
    }
    Ok(back)
}

fn roll_back(
    site: &Site<'_>,
    project: &ProjectReads,
    ask: &MigrateAsk,
    binding: &str,
    told: &mut String,
) -> Result<AccountDoneDto, AccountRefusal> {
    rollback_as_shown(site, project, ask, binding)?;
    // Before the lock, as in a move.
    let writer = project_writer(project, NOT_ROLLED_BACK)?;
    // Under `user.lock`: everything again. The lock goes before the restore,
    // which waits for the project's writer (AD-15).
    let (back, settled) = {
        let locked = card::lock(site.places, NOT_ROLLED_BACK, told)?;
        let back = rollback_as_shown(site, project, ask, binding)?;
        (back, card::settled(&locked))
    };
    let entry = writer
        .restore_legacy_accounts(owner(), back.backup.bytes)
        .map_err(|e| {
            no(
                Kind::Failed,
                format!("{}. {NOT_ROLLED_BACK}", write_words(&e)),
            )
        })?;
    // A write the lock settled may have changed them.
    let this_mac = if settled.is_empty() {
        " This Mac's Accounts are unchanged.".to_string()
    } else {
        settled
    };
    Ok(AccountDoneDto {
        id: project.project_id.to_string(),
        words: format!(
            "Put {LEGACY_ACCOUNTS_FILE} back in {} from {} (History entry {}).{this_mac}",
            shown(&project.root.display().to_string()),
            shown(&back.backup.path.display().to_string()),
            entry.id
        ),
        entry_id: Some(entry.id.to_string()),
        models: Vec::new(),
        key_check: None,
    })
}
