//! The grant hold and the Reload confirmation (epic 4 story 18, '4.18a';
//! AD-15, AD-16; DR-037, DR-038, DR-072, DR-106, DR-133, DR-263, DR-377).
//!
//! - [`check`]: every start (a run, a schedule's fire, a queued or
//!   triggered start, a Source load, a drop folder's load) compares the
//!   snapshot it is about to use with the store's approved grant set
//!   through `am_config::held_widenings` (the one classifier). Anything it
//!   widens beyond what a person approved on this Mac, or a set that cannot
//!   be read, refuses the start, naming each widening.
//! - [`reloader`]: the server's [`ConfigReloader`], which takes outside
//!   changes in for a person at the app's window (the UI-class Reload
//!   route, after the confirm token when they widen): in one store
//!   transaction the `outside_edit` History entries, one `config.widened`
//!   note per widening and the approved set's next version.
//!
//! A project opened here with no approved set (a copy, a restore, a first
//! open on this Mac) is held until a person confirms it; a project the app
//! made itself (`company.yaml` created through the config writer) starts
//! from that create.
//!
//! Story 4.18b (AD-15, AD-16, AD-17; DR-093, DR-100, DR-066; PR 211 Q3):
//! - each approved version records where the listed Accounts the project
//!   uses send their calls; [`check_destinations`] holds every start while
//!   a recorded destination differs from this Mac's Accounts file now (an
//!   unrecorded one is not a hold: a run refuses to call it, and Reload
//!   lists it), while that record cannot be trusted, or (review round 1 of
//!   PR 217) while the latest version has no record at all (from before
//!   migration 0050) and the project uses an Account called only through
//!   one; the destination includes the base URL's path;
//! - [`check`] judges a declaration of a document id no approved step
//!   declares against its last owner in the approved set's history;
//! - Reload lists unrecorded and moved destinations and the user Accounts
//!   file's outside change, and on confirmation records both;
//! - the hold line says held, naming the error, when the migration listing
//!   fails.
//!
//! Story 4.18c: [`notice_hold`] puts the hold in the Inbox (one open
//! `config_held` notice), raised when `agentic serve` starts held.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_config::{LastOwner, Patch};
use am_domain::widening::WideningKind;
use am_store::ApprovedDestination;

use am_api::{ConfigHoldDto, ConfigReloadedDto, UntrustedTextDto};
use am_config::ConfigSnapshot;
use am_domain::widening::{Widening, fingerprint};
use am_domain::{Actor, ConfigHistory, HistoryKind, NewIntent};
use am_server::{ConfigReloader, ReloadPreview, ReloadRefusal, ReloadRefusalKind};
use am_store::{ApprovedGrantSet, GrantApproval, GrantReason, Store, StoreConfigHistory};

use crate::runtime::Places;

/// What every hold refusal asks of the person.
pub const HOLD_FIX: &str = "Review it in the app (Reload) before anything runs";

/// Story 4.18c (ticket 18: the Inbox says why; AD-16, AD-28): raises one
/// `config_held` notice for a hold, its `words` stored as untrusted detail.
/// The store checks and writes in one transaction: while one is open, its
/// detail is refreshed instead (review round 1 of PR 219); a person's
/// confirmed Reload closes it only when a fresh hold then says not held.
pub fn notice_hold(store: &Store, words: &str) -> Result<(), String> {
    let id = am_store::new_id();
    let notice = am_store::NewNotice {
        id: id.clone(),
        kind: am_store::NOTICE_CONFIG_HELD.into(),
        title: "A file changed outside the app and gives more access".into(),
        body: format!("Nothing runs on its own or by hand until a person confirms it. {HOLD_FIX}."),
        detail: am_domain::UntrustedData::text(format!("notice:{id}"), words),
    };
    store
        .writer()
        .exec(
            Actor::System {
                component: "server".into(),
            },
            am_store::WriteCommand::RaiseNotice { notice },
        )
        .map_err(|e| e.to_string())
}

/// `agentic serve`'s startup (story 4.18a's line, 4.18c's notice): says
/// whether the project is held, through `say`, and while it is, puts the
/// hold in the Inbox.
pub fn announce_hold(reloader: &dyn ConfigReloader, store: &Store, say: &mut dyn FnMut(&str)) {
    match reloader.hold() {
        Ok(hold) if hold.held => {
            say(&format!(
                "agentic: held: nothing starts on its own or by hand: {}",
                hold.words
            ));
            if let Err(e) = notice_hold(store, &hold.words) {
                say(&format!(
                    "agentic: the hold's Inbox notice could not be written ({e})"
                ));
            }
        }
        Ok(_) => {}
        Err(e) => say(&format!(
            "agentic: held: the approved grant set could not be read ({e}); nothing starts until it can"
        )),
    }
}

/// The fix of a hold that lists its changes. Story 4.55 (DR-431; AD-16):
/// with the dialog's button to click, since Return in that dialog keeps
/// current access.
fn listed_fix(button: Option<String>) -> String {
    match button {
        Some(label) => format!("{HOLD_FIX}: click '{label}'"),
        None => HOLD_FIX.to_string(),
    }
}

/// Story 4.55: the confirmation dialog's button for `count` changes, as the
/// web's `confirmLabel` names it (`web/src/confirm/confirm.ts`); none for no
/// change.
fn confirm_label(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("Yes, allow this access".to_string()),
        n => Some(format!("Yes, apply all {n}")),
    }
}

/// Story 4.55: the button the dialog shows for the project at `root` as it
/// is on disk now, counted on the preview the dialog itself lists; none
/// when the Reload would be refused, so no dialog opens. That includes a
/// `project_id` changed on disk: the id counts only when this Mac's record
/// of it names this folder.
pub(crate) fn dialog_button(
    places: &Places,
    root: &Path,
    reader: &am_store::Reader,
    history: &dyn ConfigHistory,
) -> Option<String> {
    let id = am_config::read_company(root).ok()?.project_id?;
    let record = crate::runtime::read_record(&places.base.project(&id))?;
    if record.root.path != root.canonicalize().ok()? {
        return None;
    }
    let project_id = id.to_string();
    let view = View {
        places,
        root,
        project_id: &project_id,
        reader,
        history,
    };
    view.button(&view.look().ok()?)
}

/// The words of a hold: why, each widening's sentence, the fix (with the
/// dialog's `button`, when there is one) and `not_done`.
fn hold_words(
    first_load: bool,
    widenings: &[Widening],
    button: Option<String>,
    not_done: &str,
) -> String {
    let why = if first_load {
        "this project has not been confirmed on this Mac yet, and its config grants"
    } else {
        "the project's config on disk grants more than a person approved on this Mac"
    };
    let list: Vec<String> = widenings
        .iter()
        .map(|w| format!("- {}", w.sentence))
        .collect();
    let mut words = format!("{why}:\n{}\n{}", list.join("\n"), listed_fix(button));
    if !not_done.is_empty() {
        words.push_str(&format!(". {not_done}"));
    }
    words
}

/// Story 4.18a: refuses a start on `snapshot` (the project at `root`, as
/// the start is about to use it) while it widens anything beyond the
/// store's approved grant set, or while that set cannot be read (fail
/// closed); `not_done` ends the words. It has no places, so it names no
/// button (story 4.55); every start goes through [`check_all`] or
/// `serving::current_snapshot`, which do.
pub fn check(
    store: &Store,
    root: &Path,
    snapshot: &ConfigSnapshot,
    not_done: &str,
) -> Result<(), String> {
    let reader = store.reader().map_err(|e| {
        format!(
            "the record of what a person approved for this project cannot be read ({e}), so nothing it approves is used. {HOLD_FIX}. {not_done}"
        )
    })?;
    check_reader(&reader, None, root, snapshot, &|| None, not_done)
}

/// Story 5.5b (AD-16): `files` without the project's old Accounts file, which
/// holds the project by itself ([`Reloader::hold_now`]) and grants nothing.
fn without_old_file(mut files: BTreeMap<String, Vec<u8>>) -> BTreeMap<String, Vec<u8>> {
    files.remove(am_config::LEGACY_ACCOUNTS_FILE);
    files
}

/// Story 5.5b (DR-400): the widenings of `snapshot` over the `approved`
/// files, told which Accounts' calls stay on this Mac: after, the confirmed
/// keyless ones at a loopback address; before, those and any that a person
/// approved at a loopback address and that is not there now: it goes
/// elsewhere, or the project names it no more or it was removed. So what
/// left it for an Account off this Mac is reported.
///
/// One still where it was approved, but not counted as on this Mac now (an
/// edit of the Accounts file waits, a write is under way, or it has a key),
/// is taken as here on both sides in a second look, for files leaving this
/// Mac alone: a seat that left it is reported, one that stayed is not.
fn held_widenings_here(
    root: &Path,
    approved: Option<&BTreeMap<String, Vec<u8>>>,
    snapshot: &ConfigSnapshot,
    patch: Patch,
    places: &Places,
    recorded: &Recorded,
    now: &BTreeMap<String, ApprovedDestination>,
) -> Vec<Widening> {
    let after = crate::key_use::local_accounts(places);
    let (mut before, mut stayed) = (after.clone(), after.clone());
    let record = recorded.as_ref().ok().and_then(Option::as_ref);
    for (id, was) in record.into_iter().flatten() {
        if !is_loopback(&was.host) {
            continue;
        }
        if now.get(id) == Some(was) {
            stayed.insert(id.clone());
        } else {
            before.insert(id.clone());
        }
    }
    let look = |before, after| {
        let patch = patch.clone().with_local_accounts(before, after);
        am_config::held_widenings_with(root, approved, snapshot, &patch)
    };
    let second = (stayed != after).then(|| {
        let was_here = before.union(&stayed).cloned().collect();
        look(was_here, stayed)
    });
    let mut found = look(before, after);
    for w in second.into_iter().flatten() {
        if w.kind == WideningKind::FolderToCloud && !found.contains(&w) {
            found.push(w);
        }
    }
    found
}

fn is_loopback(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// [`check`] reading the approved set through `reader` (a read connection
/// of the project's store, as the server's pin check keeps one). `button`
/// is asked only when it holds: the dialog's button ([`dialog_button`]).
/// Without `places` every listed Account is taken as off this Mac.
pub(crate) fn check_reader(
    reader: &am_store::Reader,
    places: Option<&Places>,
    root: &Path,
    snapshot: &ConfigSnapshot,
    button: &dyn Fn() -> Option<String>,
    not_done: &str,
) -> Result<(), String> {
    let approved = reader.approved_grant_set().map_err(|e| e.to_string());
    let approved = approved.map_err(|e| {
        format!(
            "the record of what a person approved for this project cannot be trusted ({e}), so nothing it approves is used. {HOLD_FIX}. {not_done}"
        )
    })?;
    let owners = match &approved {
        Some(set) => last_owners(reader, root, set, snapshot).map_err(|e| {
            format!(
                "the documents this project keeps cannot be read ({e}), so whose they are cannot be checked. {HOLD_FIX}. {not_done}"
            )
        })?,
        None => BTreeMap::new(),
    };
    let patch = Patch::plain().with_last_owners(owners);
    let first = approved.is_none();
    let files = approved.map(|s| without_old_file(s.files));
    let files = files.as_ref();
    let found = match places {
        Some(places) => {
            let now = used_now(places, snapshot)
                .into_iter()
                .map(|(id, (d, _))| (id, d))
                .collect();
            let recorded = recorded_of(reader);
            held_widenings_here(root, files, snapshot, patch, places, &recorded, &now)
        }
        None => am_config::held_widenings_with(root, files, snapshot, &patch),
    };
    if found.is_empty() {
        return Ok(());
    }
    Err(hold_words(first, &found, button(), not_done))
}

/// Story 4.18b (PR 211 question 3): for each document id `current`
/// declares, `approved`'s files do not, and the store holds versions of,
/// the team of the latest earlier approved version that declared it, and
/// the version count (an empty team when no approved version did).
fn last_owners(
    reader: &am_store::Reader,
    root: &Path,
    approved: &ApprovedGrantSet,
    current: &ConfigSnapshot,
) -> Result<BTreeMap<String, LastOwner>, String> {
    let owners_of = |files: &BTreeMap<String, Vec<u8>>| {
        am_config::approved_snapshot(root, &without_old_file(files.clone()))
            .map(|s| am_config::document_owners(&s))
    };
    // An approved set that does not load is held as unclassified anyway.
    let Some(before) = owners_of(&approved.files) else {
        return Ok(BTreeMap::new());
    };
    let mut out = BTreeMap::new();
    for doc in am_config::document_owners(current).keys() {
        if before.contains_key(doc) {
            continue;
        }
        let versions = reader
            .document_versions(doc)
            .map_err(|e| e.to_string())?
            .len();
        if versions == 0 {
            continue;
        }
        let mut team = String::new();
        for v in (1..approved.version).rev() {
            let set = reader.approved_grant_set_at(v).map_err(|e| e.to_string())?;
            if let Some(set) = set
                && let Some(t) = owners_of(&set.files).and_then(|o| o.get(doc).cloned())
            {
                team = t;
                break;
            }
        }
        out.insert(
            doc.clone(),
            LastOwner {
                team,
                versions: u32::try_from(versions).unwrap_or(u32::MAX),
            },
        );
    }
    Ok(out)
}

/// Story 4.18b (AD-17; DR-093, DR-100): the listed Accounts the project's
/// config names (each seat's model and fallbacks, the company default),
/// with the destination each has in this Mac's Accounts file now. One the
/// file does not hold, or cannot place, is left out (a run refuses it in
/// its own words).
/// Each comes with whether a run may call it only through the record
/// (every listed Account but a keyless loopback one).
fn used_now(
    places: &Places,
    snapshot: &ConfigSnapshot,
) -> BTreeMap<String, (ApprovedDestination, bool)> {
    let (loaded, _) = crate::prices::this_macs_accounts(places);
    let mut refs: Vec<&am_config::ModelRef> = Vec::new();
    refs.extend(snapshot.company().default_model.iter());
    for seat in snapshot.seats().values() {
        refs.extend(seat.model.iter());
        refs.extend(seat.fallback.iter());
    }
    // Story 4.18d (PR 219 question 1 (d)): also the Account a Source
    // names, each seat capability's Account provider and `tools.yaml`'s
    // search provider (never the built-in one), where this Mac's Accounts
    // file places them; one it cannot place is left out, as above.
    let builtin = am_domain::capability::BUILTIN_PROVIDER;
    let mut others: Vec<am_config::ModelRef> = Vec::new();
    let mut other = |account: &str| {
        if account != builtin {
            others.push(am_config::ModelRef {
                account: account.to_string(),
                model: String::new(),
            });
        }
    };
    for source in snapshot.sources().values() {
        if let Some(a) = &source.account {
            other(a);
        }
    }
    for seat in snapshot.seats().values() {
        for setting in seat.capabilities.values() {
            other(&setting.provider);
        }
    }
    if let Some(a) = &snapshot.tools().search_provider {
        other(a);
    }
    refs.extend(others.iter());
    let mut out = BTreeMap::new();
    for m in refs {
        if let Ok(place) = crate::prices::locality(&loaded, "", m, "")
            && let Some(d) = crate::providers::destination_of(&place)
        {
            let needs_record = !crate::providers::keyless_loopback(&place);
            out.insert(d.account_id.clone(), (d, needs_record));
        }
    }
    out
}

/// The used Accounts a run may call only through the record.
fn needing_record(
    used: &BTreeMap<String, (ApprovedDestination, bool)>,
) -> Vec<ApprovedDestination> {
    used.values()
        .filter(|(_, needs)| *needs)
        .map(|(d, _)| d.clone())
        .collect()
}

/// The approved destinations by Account id (none: the latest version has
/// no record, from before migration 0050), or why they cannot be trusted.
type Recorded = Result<Option<BTreeMap<String, ApprovedDestination>>, String>;

fn recorded_of(reader: &am_store::Reader) -> Recorded {
    reader
        .approved_destination_record()
        .map(|l| l.map(|l| l.into_iter().map(|d| (d.account_id.clone(), d)).collect()))
        .map_err(|e| e.to_string())
}

/// Story 4.18b and review round 1 of PR 217 (item 9): the words of the
/// destination hold, ending with [`HOLD_FIX`] (and the dialog's `button`
/// when it lists changes, story 4.55), or none: a record that
/// cannot be trusted; a latest version with no record while the project
/// uses an Account a run may call only through one; a used Account whose
/// recorded destination is not the one it has now.
fn destination_hold(
    recorded: &Recorded,
    now: &BTreeMap<String, ApprovedDestination>,
    needing: &[ApprovedDestination],
    button: &dyn Fn() -> Option<String>,
) -> Option<String> {
    match recorded {
        Err(e) => Some(format!(
            "the record of where this project's Accounts send their calls cannot be trusted ({e}), so nothing it approves is used. {HOLD_FIX}"
        )),
        Ok(None) if needing.is_empty() => None,
        Ok(None) => {
            let list: Vec<String> = needing
                .iter()
                .map(|d| {
                    format!(
                        "- the Account {} sends this project's calls to {}",
                        d.account_id,
                        crate::providers::shown_destination(d)
                    )
                })
                .collect();
            Some(format!(
                "this project's approved record was made before the app recorded where its Accounts send their calls, and its config uses Accounts that are called only where a person approved:\n{}\n{}",
                list.join("\n"),
                listed_fix(button())
            ))
        }
        Ok(Some(map)) => {
            let moved = moved_words(map, now);
            (!moved.is_empty()).then(|| {
                format!(
                    "this Mac's Accounts changed where this project's calls go:\n{}\n{}",
                    moved.join("\n"),
                    listed_fix(button())
                )
            })
        }
    }
}

/// Each used Account whose recorded destination is not the one it has now,
/// as a sentence.
fn moved_words(
    recorded: &BTreeMap<String, ApprovedDestination>,
    now: &BTreeMap<String, ApprovedDestination>,
) -> Vec<String> {
    now.iter()
        .filter_map(|(id, d)| {
            let was = recorded.get(id)?;
            (was != d).then(|| {
                format!(
                    "- the Account {id} now sends this project's calls to {}, not to {} where a person approved them for this project",
                    crate::providers::shown_destination(d),
                    crate::providers::shown_destination(was)
                )
            })
        })
        .collect()
}

/// Story 4.18b: refuses a start on `snapshot` while a listed Account it
/// uses sends its calls somewhere else than the project's record says a
/// person approved, or while that record cannot be trusted.
pub(crate) fn check_destinations(
    reader: &am_store::Reader,
    places: &Places,
    snapshot: &ConfigSnapshot,
    button: &dyn Fn() -> Option<String>,
    not_done: &str,
) -> Result<(), String> {
    let recorded = recorded_of(reader);
    let used = used_now(places, snapshot);
    let now = used
        .iter()
        .map(|(id, (d, _))| (id.clone(), d.clone()))
        .collect();
    let Some(mut words) = destination_hold(&recorded, &now, &needing_record(&used), button) else {
        return Ok(());
    };
    if !not_done.is_empty() {
        words.push_str(&format!(". {not_done}"));
    }
    Err(words)
}

/// [`check`] and [`check_destinations`]: every start's hold.
pub(crate) fn check_all(
    store: &Store,
    places: &Places,
    root: &Path,
    snapshot: &ConfigSnapshot,
    not_done: &str,
) -> Result<(), String> {
    let reader = store.reader().map_err(|e| {
        format!(
            "the record of what a person approved for this project cannot be read ({e}), so nothing it approves is used. {HOLD_FIX}. {not_done}"
        )
    })?;
    let button = || {
        let history = StoreConfigHistory::new(store).ok()?;
        dialog_button(places, root, &reader, &history)
    };
    check_reader(&reader, Some(places), root, snapshot, &button, not_done)?;
    check_destinations(&reader, places, snapshot, &button, not_done)
}

/// The server's config reloader over the project at `root` (its id
/// `project_id`) and its store.
pub fn reloader(
    places: &Places,
    root: &Path,
    store: Arc<Store>,
    project_id: &(impl std::fmt::Display + ?Sized),
) -> Arc<dyn ConfigReloader> {
    // The files are read exactly as on disk (default load options), as the
    // approved set is: the places name only this Mac's Accounts file (story
    // 4.18b).
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    Arc::new(Reloader {
        places: places.clone(),
        root,
        store,
        project_id: project_id.to_string(),
    })
}

struct Reloader {
    places: Places,
    root: PathBuf,
    store: Arc<Store>,
    project_id: String,
}

fn refuse(kind: ReloadRefusalKind, words: impl Into<String>) -> ReloadRefusal {
    ReloadRefusal {
        kind,
        words: words.into(),
    }
}

fn failed(what: impl std::fmt::Display) -> ReloadRefusal {
    refuse(
        ReloadRefusalKind::Failed,
        format!("The Reload could not be done: {what}. Nothing was written."),
    )
}

/// What a History entry holds for a deleted file's content that held a
/// secret-looking value (story 12.49).
const WITHHELD: &str =
    "# The content of this file is not kept here: it held a secret-looking value.\n";

/// Story 12.49 (DR-653): why `files` are not approved when a model's name in
/// them is shaped as a key: an approval stores a copy of each. It names the
/// file and the field, never the value; `None` when there is none.
fn key_model_words(files: &BTreeMap<String, Vec<u8>>) -> Option<String> {
    let named: Vec<String> = am_config::key_models(files)
        .iter()
        .map(|k| format!("{} ({}, line {})", k.file, k.field, k.line))
        .collect();
    (!named.is_empty()).then(|| {
        format!(
            "a model's name looks like a key in {}; keys live in the Keychain, so put the model's own name there by hand, and if it is a key, replace the key at its provider",
            named.join(", ")
        )
    })
}

/// What one look at the files found.
struct Looked {
    /// What is loaded and compared: never the old Accounts file (story 5.5b).
    files: BTreeMap<String, Vec<u8>>,
    /// The bytes on disk, the old Accounts file's too, that an approval is
    /// keyed to, so a move's own writes still advance it. An old file with a
    /// secret-looking value is left out: no key reaches the store.
    on_disk: BTreeMap<String, Vec<u8>>,
    /// Whether the project still has its old Accounts file.
    old_file: bool,
    /// `Ok(None)`: no approved set; `Err`: a set that cannot be trusted. Its
    /// `files` are without the old Accounts file, its `hash` as stored.
    approved: Result<Option<ApprovedGrantSet>, String>,
    /// The files no Reload has taken in since the app last wrote them.
    outside: Vec<String>,
    /// `Ok`: the project loaded from the files; `Err`: why not.
    snapshot: Result<ConfigSnapshot, String>,
    /// Story 4.18b: the recorded Account destinations, or why they cannot
    /// be trusted.
    recorded: Recorded,
    /// The used listed Accounts' destinations now (none when the project
    /// does not load).
    now: BTreeMap<String, ApprovedDestination>,
    /// Those a run may call only through the record.
    needing: Vec<ApprovedDestination>,
    /// This Mac's Accounts file, when it changed outside the app since the
    /// app last wrote it: its bytes' hash and the change's widenings.
    user: Option<UserChange>,
}

/// An outside change of this Mac's Accounts file (story 4.18b).
struct UserChange {
    sha256: String,
    widenings: Vec<Widening>,
}

impl Looked {
    fn approved_files(&self) -> Option<&BTreeMap<String, Vec<u8>>> {
        match &self.approved {
            Ok(Some(s)) => Some(&s.files),
            _ => None,
        }
    }
}

impl Reloader {
    fn history(&self) -> Result<StoreConfigHistory, ReloadRefusal> {
        StoreConfigHistory::new(&self.store).map_err(failed)
    }

    /// Runs `f` on a view of the project now.
    fn viewed<T>(
        &self,
        f: impl FnOnce(&View<'_>) -> Result<T, ReloadRefusal>,
    ) -> Result<T, ReloadRefusal> {
        let history = self.history()?;
        let reader = self.store.reader().map_err(failed)?;
        f(&View {
            places: &self.places,
            root: &self.root,
            project_id: &self.project_id,
            reader: &reader,
            history: &history,
        })
    }

    fn look(&self) -> Result<Looked, ReloadRefusal> {
        self.viewed(|v| v.look())
    }

    fn preview(&self, looked: &Looked) -> Result<ReloadPreview, ReloadRefusal> {
        self.viewed(|v| v.preview(looked))
    }
}

/// What a look at the project, and the preview the dialog lists, read: the
/// server's Reload and (story 4.55) a refused start's words use the same.
struct View<'a> {
    places: &'a Places,
    root: &'a Path,
    project_id: &'a str,
    reader: &'a am_store::Reader,
    history: &'a dyn ConfigHistory,
}

impl View<'_> {
    /// Story 4.55: the button the dialog shows for `looked`; none when its
    /// Reload would be refused.
    fn button(&self, looked: &Looked) -> Option<String> {
        confirm_label(self.preview(looked).ok()?.widenings.len())
    }

    fn look(&self) -> Result<Looked, ReloadRefusal> {
        let old = am_config::LEGACY_ACCOUNTS_FILE;
        let mut on_disk = am_config::grant_files(self.root);
        let old_file = std::fs::symlink_metadata(self.root.join(old)).is_ok();
        if on_disk
            .get(old)
            .is_some_and(|bytes| !am_config::legacy_accounts(bytes).secret_lines.is_empty())
        {
            on_disk.remove(old);
        }
        let files = without_old_file(on_disk.clone());
        let approved = self
            .reader
            .approved_grant_set()
            .map(|set| {
                set.map(|set| ApprovedGrantSet {
                    files: without_old_file(set.files),
                    ..set
                })
            })
            .map_err(|e| e.to_string());
        let mut outside = am_config::outside_changes(self.root, self.history).map_err(failed)?;
        outside.retain(|file| file != old);
        // DR-058 (AD-30): a folder of another project opened here is refused.
        let others = crate::cli::other_recorded_roots(self.places, self.root);
        let loaded = am_config::snapshot_of_files_beside(self.root, files.clone(), others);
        let snapshot = match loaded {
            Ok(loaded) => match loaded.snapshot {
                Some(s) => Ok(s),
                None => {
                    let errors: Vec<String> = loaded
                        .findings
                        .iter()
                        .filter(|f| f.severity == am_config::Severity::Error)
                        .map(|f| f.to_string())
                        .collect();
                    Err(errors.join("\n"))
                }
            },
            Err(e) => Err(e.to_string()),
        };
        let recorded = recorded_of(self.reader);
        let used = match &snapshot {
            Ok(snap) => used_now(self.places, snap),
            Err(_) => BTreeMap::new(),
        };
        let needing = needing_record(&used);
        let now = used.into_iter().map(|(id, (d, _))| (id, d)).collect();
        let user = self.user_change()?;
        Ok(Looked {
            files,
            on_disk,
            old_file,
            approved,
            outside,
            snapshot,
            recorded,
            now,
            needing,
            user,
        })
    }

    /// Story 4.18b: this Mac's Accounts file's outside change, if any, and
    /// what it widens (`accounts_widening`, the one classifier of that
    /// file); a change that widens nothing is still one to take in.
    fn user_change(&self) -> Result<Option<UserChange>, ReloadRefusal> {
        // Review round 1 of PR 217 (item 7): no user store yet reads as
        // no History entry (`UserReader::open`), so `outside_change` is
        // false; any error is a store that cannot be read, never "no
        // change", and the Reload is refused.
        let standing = crate::user::Standing::read(self.places).map_err(|e| {
            failed(format!(
                "this Mac's Accounts records cannot be read ({e}), so whether its Accounts file changed outside the app cannot be told"
            ))
        })?;
        if !standing.outside_change() {
            return Ok(None);
        }
        let file = am_config::USER_ACCOUNTS_FILE;
        let before = standing
            .last
            .as_ref()
            .map(|e| e.after.clone())
            .unwrap_or_default();
        let after = std::fs::read(self.places.user.accounts_file()).unwrap_or_default();
        let parse = |bytes: &[u8]| am_config::user_accounts::load_bytes(file, bytes);
        let (b, a) = (parse(&before), parse(&after));
        if let Some(e) = a
            .findings
            .iter()
            .find(|f| f.severity == am_config::Severity::Error)
        {
            return Err(refuse(
                ReloadRefusalKind::Invalid,
                format!(
                    "Refused: this Mac's Accounts file has an error ({}:{}: {}), so nothing was taken in. Nothing was written.",
                    e.file, e.line, e.message
                ),
            ));
        }
        Ok(Some(UserChange {
            sha256: am_config::sha256_hex(&after),
            widenings: am_config::accounts_widening(
                b.accounts.accounts(),
                a.accounts.accounts(),
                file,
            ),
        }))
    }

    fn widenings_of(&self, looked: &Looked) -> Vec<Widening> {
        let Ok(snap) = &looked.snapshot else {
            return Vec::new();
        };
        let owners = match &looked.approved {
            Ok(Some(set)) => last_owners(self.reader, self.root, set, snap).unwrap_or_default(),
            _ => BTreeMap::new(),
        };
        held_widenings_here(
            self.root,
            looked.approved_files(),
            snap,
            Patch::plain().with_last_owners(owners),
            self.places,
            &looked.recorded,
            &looked.now,
        )
    }

    /// Story 4.18b: each used listed Account whose destination the record
    /// does not hold as it is now, as a widening a person confirms.
    fn destination_items(looked: &Looked) -> Vec<Widening> {
        let recorded = looked.recorded.as_ref().ok().and_then(Option::as_ref);
        looked
            .now
            .iter()
            .filter_map(|(id, d)| {
                let was = recorded.and_then(|r| r.get(id));
                if was == Some(d) {
                    return None;
                }
                let shown = crate::providers::shown_destination(d);
                let (kind, sentence) = match was {
                    None => (
                        WideningKind::AccountAdded,
                        format!(
                            "Records that this project's calls to the Account {id} go to {shown}: runs of this project then call it there, and read its key."
                        ),
                    ),
                    Some(was) => (
                        WideningKind::AccountMoved,
                        format!(
                            "Moves where this project's calls to the Account {id} go, from {} to {shown}: runs of this project then call it there, and read its key.",
                            crate::providers::shown_destination(was)
                        ),
                    ),
                };
                Some(Widening {
                    kind,
                    file: am_config::USER_ACCOUNTS_FILE.to_string(),
                    subject: id.clone(),
                    value: shown,
                    sentence,
                })
            })
            .collect()
    }

    /// Every check of a Reload; its preview.
    fn preview(&self, looked: &Looked) -> Result<ReloadPreview, ReloadRefusal> {
        let files_hash = am_store::hash_files(&looked.on_disk);
        let destinations = Self::destination_items(looked);
        if let Ok(Some(set)) = &looked.approved
            && set.hash == files_hash
            && looked.outside.is_empty()
            && destinations.is_empty()
            && looked.user.is_none()
            && looked.recorded.is_ok()
        {
            return Err(refuse(
                ReloadRefusalKind::NothingPending,
                "Nothing to reload: the config files on disk are what a person approved on this Mac, and no change made outside the app waits. Nothing was written.",
            ));
        }
        let on_disk = am_config::read_company(self.root)
            .ok()
            .and_then(|c| c.project_id)
            .map(|id| id.to_string());
        if on_disk.as_deref() != Some(self.project_id) {
            return Err(refuse(
                ReloadRefusalKind::IdentityChange,
                format!(
                    "Refused: company.yaml's project_id on disk ({}) is not this project's ({}); it ties the folder to its runtime folder, so Reload never takes it in. Nothing was written.",
                    on_disk.as_deref().unwrap_or("none"),
                    self.project_id
                ),
            ));
        }
        if let Some(words) = key_model_words(&looked.on_disk) {
            return Err(refuse(
                ReloadRefusalKind::Invalid,
                format!("Refused: {words}. Nothing was written."),
            ));
        }
        if let Err(errors) = &looked.snapshot {
            return Err(refuse(
                ReloadRefusalKind::Invalid,
                format!(
                    "Refused: the config on disk has errors, so nothing was taken in:\n{errors}"
                ),
            ));
        }
        let base: BTreeMap<String, Vec<u8>> = looked.approved_files().cloned().unwrap_or_default();
        let changes = am_config::file_changes(&base, &looked.files);
        if changes.iter().any(|c| c.secret) {
            let named: Vec<&str> = changes
                .iter()
                .filter(|c| c.secret)
                .map(|c| c.file.as_str())
                .collect();
            return Err(refuse(
                ReloadRefusalKind::Invalid,
                format!(
                    "Refused: {} holds a secret-looking value; keys live in the Keychain, so remove it by hand (reference an Account instead). Nothing was written.",
                    named.join(", ")
                ),
            ));
        }
        let diff: Vec<String> = changes.iter().map(|c| c.diff.clone()).collect();
        let mut widenings = self.widenings_of(looked);
        if let Some(user) = &looked.user {
            widenings.extend(user.widenings.iter().cloned());
        }
        widenings.extend(destinations);
        let first = matches!(looked.approved, Ok(None));
        let words = if widenings.is_empty() {
            "Taking these changes in widens nothing a person approved on this Mac.".to_string()
        } else if first {
            format!(
                "This project has not been confirmed on this Mac yet. Confirming approves everything its config grants ({} item(s)); read each before you confirm.",
                widenings.len()
            )
        } else {
            format!(
                "Taking these changes in widens access in {} way(s); read each before you confirm.",
                widenings.len()
            )
        };
        Ok(ReloadPreview {
            diff: diff.join("\n"),
            words,
            widenings,
            files_hash,
        })
    }
}

impl Reloader {
    /// The `outside_edit` History entries of the files changed outside the
    /// app since its last write of each.
    fn outside_edits(
        &self,
        history: &dyn ConfigHistory,
        looked: &Looked,
    ) -> Result<Vec<NewIntent>, ReloadRefusal> {
        let mut out = Vec::new();
        for file in &looked.outside {
            let entries = history.entries(Some(file.clone())).map_err(failed)?;
            let before = entries.last().map(|e| e.after.clone()).unwrap_or_default();
            let after = looked.files.get(file).cloned().unwrap_or_default();
            if before == after {
                continue;
            }
            let changes = am_config::file_changes(
                &BTreeMap::from([(file.clone(), before.clone())]),
                &BTreeMap::from([(file.clone(), after.clone())]),
            );
            // Story 12.49: the History already holds the old content once; a
            // secret-looking value in it is not stored a second time. An
            // Undo of this entry is refused either way: it starts from no
            // file, or it ends with none (then a note stands for the old
            // content, as an entry has to change something).
            let before = match changes.iter().any(|c| c.before_secret) {
                true if after.is_empty() => WITHHELD.as_bytes().to_vec(),
                true => Vec::new(),
                false => before,
            };
            let diff = changes
                .into_iter()
                .map(|c| c.diff)
                .collect::<Vec<_>>()
                .join("\n");
            out.push(NewIntent {
                file: file.clone(),
                kind: HistoryKind::OutsideEdit,
                ref_entry: None,
                before_sha256: am_config::sha256_hex(&before),
                after_sha256: am_config::sha256_hex(&after),
                before,
                after,
                diff,
                audit: Vec::new(),
                // An outside edit: the approval itself writes the new set.
                tracked_before_sha256: None,
            });
        }
        Ok(out)
    }
}

impl ConfigReloader for Reloader {
    fn check(&self) -> Result<ReloadPreview, ReloadRefusal> {
        let looked = self.look()?;
        self.preview(&looked)
    }

    fn reload(
        &self,
        by: Actor,
        files_hash: &str,
        shown: &[Widening],
        typed_source_ids: &[String],
    ) -> Result<ConfigReloadedDto, ReloadRefusal> {
        let looked = self.look()?;
        let preview = self.preview(&looked)?;
        if preview.files_hash != files_hash || fingerprint(&preview.widenings) != fingerprint(shown)
        {
            return Err(refuse(
                ReloadRefusalKind::Changed,
                "The config files changed while the Reload was being written, so nothing was taken in. Nothing was written.",
            ));
        }
        // Story 4.18c (review round 1 of PR 219): `cleanup: delete` is
        // taken in only with each such Source id typed, whatever route
        // calls this.
        let missing = am_server::untyped_sources(&preview.widenings, typed_source_ids);
        if !missing.is_empty() {
            return Err(refuse(
                ReloadRefusalKind::UntypedSource,
                am_server::untyped_words(&missing),
            ));
        }
        let history = self.history()?;
        let outside_edits = self.outside_edits(&history, &looked)?;
        let reason = match &looked.approved {
            Ok(None) => GrantReason::FirstLoad,
            _ => GrantReason::Reload,
        };
        let changed: Vec<String> = outside_edits.iter().map(|i| i.file.clone()).collect();
        // Review round 1 of PR 217 (item 6): the project's approval is
        // written first, then this Mac's Accounts file's outside change is
        // taken in (its own writer under `user.lock`, only while the file
        // still holds the bytes shown). The two stores share no
        // transaction; in this order a failed approval leaves the user
        // file not taken in for every project, and a failed take-in leaves
        // only this project's record written: Key use keeps refusing a key
        // while the file is not taken in, and the next Reload takes it in.
        let destinations: Vec<ApprovedDestination> = looked.now.values().cloned().collect();
        let version = self
            .store
            .writer()
            .approve_grant_set_with_destinations(
                by.clone(),
                GrantApproval {
                    reason,
                    files: looked.on_disk.clone(),
                    outside_edits,
                    widened: preview
                        .widenings
                        .iter()
                        .map(am_config::widened_note)
                        .collect(),
                },
                destinations,
            )
            .map_err(failed)?;
        // Verify of PR 219's round-1 commit (MEDIUM): the approval never
        // closes the hold notice itself; once the Reload is over (taken in
        // or not), a fresh hold decides: not held closes it as dismissed
        // by this person, held refreshes it with the hold's words.
        let finished = self.take_in_after_approval(by.clone(), &looked, changed, reason, version);
        settle_hold_notice(self, &self.store, by);
        finished
    }

    fn hold(&self) -> Result<ConfigHoldDto, String> {
        self.hold_now()
    }
}

/// After a person's confirmed Reload (story 4.18c, verify of PR 219's
/// round-1 commit): a fresh [`ConfigReloader::hold`] decides the hold
/// notice. Not held: the open `config_held` notices close, dismissed by
/// `by`; held (or the hold cannot be read): the notice is raised or
/// refreshed with the hold's words. A failure to write it is not the
/// Reload's: the next start raises it again.
///
/// Verify of 27de355 (LOW 1): the store cannot see the files on disk, so
/// after the close the hold is read again; an outside edit that landed
/// between the first read and the close holds then, and its notice is
/// raised.
pub fn settle_hold_notice(reloader: &dyn ConfigReloader, store: &Store, by: Actor) {
    if let Some(words) = held_words(reloader) {
        let _ = notice_hold(store, &words);
        return;
    }
    let _ = store
        .writer()
        .exec(by, am_store::WriteCommand::CloseHeldNotice);
    if let Some(words) = held_words(reloader) {
        let _ = notice_hold(store, &words);
    }
}

/// The hold's words while the project is held (or the hold cannot be
/// read); `None` when it is not held.
fn held_words(reloader: &dyn ConfigReloader) -> Option<String> {
    match reloader.hold() {
        Ok(hold) if !hold.held => None,
        Ok(hold) => Some(hold.words),
        Err(e) => Some(format!(
            "The approved grant set could not be read ({e}), so nothing runs until it can. {HOLD_FIX}."
        )),
    }
}

impl Reloader {
    /// The rest of a confirmed Reload once the project's approval is
    /// written: this Mac's Accounts file's take-in and the History ids.
    fn take_in_after_approval(
        &self,
        by: Actor,
        looked: &Looked,
        changed: Vec<String>,
        reason: GrantReason,
        version: u32,
    ) -> Result<ConfigReloadedDto, ReloadRefusal> {
        if let Some(user) = &looked.user {
            let not_taken = "This project's approval was recorded, but this Mac's Accounts file was not taken in, so its keys stay unread until a Reload takes it in";
            let not_done = |what: String| {
                refuse(
                    ReloadRefusalKind::Failed,
                    format!("The Reload could not be finished: {what}. {not_taken}."),
                )
            };
            let locked =
                crate::user::Locked::take(&self.places).map_err(|e| not_done(e.to_string()))?;
            locked
                .writer
                .take_in_outside_edit(by, &user.sha256)
                .map_err(|e| match e {
                    am_config::WriteError::ChangedOnDisk { .. } => refuse(
                        ReloadRefusalKind::Changed,
                        format!(
                            "This Mac's Accounts file changed while the Reload was being written. {not_taken}."
                        ),
                    ),
                    other => not_done(other.to_string()),
                })
                .map_err(|mut refusal| {
                    // DR-460: a terminal confirmation the lock finished.
                    refusal.words.push_str(&locked.finished_words());
                    refusal
                })?;
        }
        let reader = self.store.reader().map_err(failed)?;
        let mut history_ids = Vec::new();
        for file in changed {
            if let Some(e) = reader.latest_config_entry(&file).map_err(failed)?
                && e.kind == HistoryKind::OutsideEdit
            {
                history_ids.push(e.id);
            }
        }
        Ok(ConfigReloadedDto {
            version,
            reason: reason.as_str().to_string(),
            history_ids,
        })
    }

    /// [`ConfigReloader::hold`]'s body.
    fn hold_now(&self) -> Result<ConfigHoldDto, String> {
        // Owner, 2026-12-17: a migration listing that fails holds (fail
        // closed), naming the error; it is never read as "none waits".
        let migrations = match am_config::migration_offers(&self.root) {
            Ok(offers) => offers,
            Err(e) => {
                return Ok(ConfigHoldDto {
                    held: true,
                    first_load: false,
                    widenings: Vec::new(),
                    changed_files: Vec::new(),
                    words: format!(
                        "The app cannot tell whether a config migration waits in {} ({e}), so nothing runs until it can. {HOLD_FIX}.",
                        self.root.display()
                    ),
                });
            }
        };
        // Review round 2 of PR 217 (L3): a look that fails (this Mac's
        // Accounts records cannot be read, say) holds, naming the error, as
        // a migration listing that fails does; it is never an error page.
        let looked = match self.look() {
            Ok(looked) => looked,
            Err(refused) => {
                return Ok(ConfigHoldDto {
                    held: true,
                    first_load: false,
                    widenings: Vec::new(),
                    changed_files: Vec::new(),
                    words: format!(
                        "The app cannot tell what waits for a Reload ({}), so nothing runs until it can. {HOLD_FIX}.",
                        refused.words
                    ),
                });
            }
        };
        let first_load = matches!(looked.approved, Ok(None));
        let base: BTreeMap<String, Vec<u8>> = looked.approved_files().cloned().unwrap_or_default();
        // Story 5.28: an approved record that cannot be read leaves nothing
        // to compare with, so no file is named as changed.
        let changed_files: Vec<String> = match &looked.approved {
            Err(_) => Vec::new(),
            Ok(_) => am_config::file_changes(&base, &looked.files)
                .into_iter()
                .map(|c| c.file)
                .collect(),
        };
        // Review round 2 of PR 213 (L5): a waiting migration, and an outside
        // change waiting for Reload, refuse every start, so the hold says
        // held for them too.
        let migrations: Vec<String> = migrations
            .iter()
            .map(|o| format!("{} from schema_version {} to {}", o.file, o.from, o.to))
            .collect();
        let outside_words = (!looked.outside.is_empty()).then(|| {
            format!(
                "{} changed on disk outside the app since the app last wrote it, and nothing runs on that change until a person takes it in with Reload.",
                looked.outside.join(", ")
            )
        });
        // Story 5.28 (DR-440): what the dialog lists for these files, so the
        // hold page offers Review with the dialog's number. When the Reload
        // would be refused no confirmation clears the hold: it lists
        // nothing, and its words say why instead of sending the person to
        // the Reload.
        let (dialog, refused) = match self.preview(&looked) {
            Ok(preview) => (preview.widenings, None),
            Err(refusal) => (
                Vec::new(),
                Some(format!(
                    "What waits here cannot be confirmed yet. {} Put that right by hand first.",
                    refusal.words
                )),
            ),
        };
        let button = || confirm_label(dialog.len());
        let destination = destination_hold(&looked.recorded, &looked.now, &looked.needing, &button);
        let (held, widenings, words) = match (&looked.approved, &looked.snapshot) {
            (Err(e), _) => (
                true,
                Vec::new(),
                format!(
                    "the record of what a person approved for this project cannot be trusted ({e}), so nothing it approves is used. {HOLD_FIX}."
                ),
            ),
            _ if !migrations.is_empty() => (
                true,
                Vec::new(),
                format!(
                    "The project waits for a config migration ({}), and nothing runs on config a person has not accepted. `agentic validate` names each file and its fix.",
                    migrations.join(", ")
                ),
            ),
            // Review round 1 of PR 213: nothing starts on a config with
            // errors, so the hold says held, naming them.
            (_, Err(errors)) => (
                true,
                Vec::new(),
                format!(
                    "The project's config has errors, so nothing runs until they are fixed:\n{errors}"
                ),
            ),
            // Story 4.18b: a destination record that cannot be trusted, a
            // used Account that moved, or (review round 1 of PR 217) a
            // version with no record while the project uses an Account
            // called only through one, holds every start. Story 5.28: it
            // lists what the dialog lists, unless the record cannot be
            // trusted.
            (Ok(_), Ok(_)) if destination.is_some() => (
                true,
                match &looked.recorded {
                    Ok(_) => dialog.clone(),
                    Err(_) => Vec::new(),
                },
                match &refused {
                    Some(why) if looked.recorded.is_ok() => why.clone(),
                    _ => format!("{}.", destination.clone().unwrap_or_default()),
                },
            ),
            (Ok(_), Ok(_)) => {
                let found = self
                    .viewed(|v| Ok(v.widenings_of(&looked)))
                    .map_err(|e| e.words)?;
                match (found.is_empty(), outside_words) {
                    (true, None) => (
                        false,
                        Vec::new(),
                        "Nothing is held: the config on disk grants nothing beyond what a person approved on this Mac.".to_string(),
                    ),
                    (true, Some(outside)) => (true, dialog.clone(), refused.unwrap_or(outside)),
                    (false, outside) => {
                        let mut words = hold_words(first_load, &found, button(), "");
                        if let Some(outside) = outside {
                            words.push('\n');
                            words.push_str(&outside);
                        }
                        (true, dialog.clone(), refused.unwrap_or(words))
                    }
                }
            }
        };
        // Story 5.5b (AD-16): the old Accounts file holds the project by
        // itself, and no confirmation lifts that; what else holds is said
        // after it, as without it.
        let (held, words) = if looked.old_file {
            let old = format!(
                "This project still has its old Accounts file, {}, and nothing in it runs until its Accounts are moved to this Mac: choose {} on {}.",
                am_config::LEGACY_ACCOUNTS_FILE,
                crate::key_use::MIGRATE,
                crate::key_use::CARD
            );
            (true, if held { format!("{old}\n{words}") } else { old })
        } else {
            (held, words)
        };
        Ok(ConfigHoldDto {
            held,
            first_load,
            widenings: widenings
                .iter()
                .enumerate()
                .map(|(i, w)| UntrustedTextDto {
                    text: w.sentence.clone(),
                    label: format!("config:hold:widening-{i}"),
                    untrusted: true,
                })
                .collect(),
            changed_files,
            words,
        })
    }
}

/// Story 4.18a (owner question 2): opens the project the app just made at
/// `root` (`what` names it in the words) once and records its files as
/// version 1 of its approved grant set ([`created_baseline`]).
pub(crate) fn baseline_created(
    places: &Places,
    identity: &dyn am_domain::ProjectIdentity,
    root: &Path,
    what: &str,
) -> Result<(), String> {
    let req = crate::runtime::OpenRequest {
        root: root.to_path_buf(),
        confirm_move: false,
        take_over: false,
    };
    let opened = crate::runtime::open_project(places, identity, &req, &mut crate::run::NoQuestion)
        .map_err(|e| format!("cannot open the {what} {}: {e}", root.display()))?;
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    created_baseline(&opened.store, &root).map_err(|e| {
        format!("cannot record the {what}'s files as made: {e}. Nothing was run or sent.")
    })?;
    drop(opened);
    Ok(())
}

/// Story 4.18a (owner question 2): the app's own create of a scratch copy
/// (`agentic golden-local` from the template, `agentic smoke-local` from
/// its fixture, each named by the owner at the terminal): version 1 of its
/// approved grant set, reason `create`, the files as the copy and its edits
/// left them, before anything runs.
pub(crate) fn created_baseline(store: &Store, root: &Path) -> Result<u32, String> {
    let files = am_config::grant_files(root);
    if let Some(words) = key_model_words(&files) {
        return Err(words);
    }
    store
        .writer()
        .approve_grant_set(
            crate::runtime::owner(),
            GrantApproval {
                reason: GrantReason::Create,
                files,
                outside_edits: Vec::new(),
                widened: Vec::new(),
            },
        )
        .map_err(|e| e.to_string())
}
