//! The approved grant set (epic 4 story 18, '4.18a'; AD-15, AD-16; DR-037,
//! DR-038, DR-133): the config files a person approved on this Mac, kept
//! as a versioned, hashed, append-only record (migration 0049). Every start
//! compares the project it is about to use with the latest version (am-app's
//! hold); nothing runs while anything widens.
//!
//! - [`crate::Writer::approve_grant_set`] (a typed command, not a
//!   `WriteCommand`; any actor but `Actor::Human` is refused before
//!   anything is written) appends the next version: in one
//!   transaction the Reload's `outside_edit` History entries, one
//!   `config.widened` note per confirmed widening (as the person) and
//!   `config.grants_approved` (version, reason, hash, file count; never
//!   content). Any actor but a person is refused here again.
//! - [`follow`], called from the config History commit (and reconcile) of
//!   the project store: with a set, an entry that is not an `outside_edit`,
//!   whose `before_sha256` is the set's bytes of that file (absent and
//!   empty are equal) and whose intent's `tracked_before_sha256` (every
//!   tracked file as the writer read them before the write) is the set's
//!   hash (review round 1 of PR 213) makes the next version with that file replaced
//!   (empty `after`: removed), reason `apply`, the intent's actor; with no
//!   set, only a `create` of `company.yaml` makes version 1 (reason
//!   `create`, that file alone). Nothing else writes it: an app write over
//!   bytes no person approved never launders them into the set.
//! - The hash is sha256 over the files sorted by path, each as path, NUL,
//!   its length as 8 bytes big-endian, then its bytes. The reader
//!   recomputes it and refuses a version whose hash does not match.

use std::collections::BTreeMap;

use am_domain::{Actor, AuditNote, HistoryKind, NewIntent};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::config_history::AuditTriple;
use crate::{Reader, StoreError, new_id};

const COMPANY: &str = "company.yaml";
const WIDENED: &str = "config.widened";
const APPROVED: &str = "config.grants_approved";

/// Why a version of the approved grant set was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantReason {
    /// The app made the project: the `ConfigCreate` of `company.yaml`.
    Create,
    /// A person confirmed a project opened here with no approved set.
    FirstLoad,
    /// A person took outside changes in through Reload.
    Reload,
    /// An app write over the approved bytes of one file followed.
    Apply,
}

impl GrantReason {
    pub fn as_str(self) -> &'static str {
        match self {
            GrantReason::Create => "create",
            GrantReason::FirstLoad => "first_load",
            GrantReason::Reload => "reload",
            GrantReason::Apply => "apply",
        }
    }

    fn parse(text: &str) -> Option<GrantReason> {
        Some(match text {
            "create" => GrantReason::Create,
            "first_load" => GrantReason::FirstLoad,
            "reload" => GrantReason::Reload,
            "apply" => GrantReason::Apply,
            _ => return None,
        })
    }
}

/// A person's approval, as [`crate::Writer::approve_grant_set`] takes it:
/// every tracked file (project-relative path to bytes), the Reload's
/// `outside_edit` History entries and the `config.widened` notes of what
/// the person confirmed.
#[derive(Debug, Clone)]
pub struct GrantApproval {
    pub reason: GrantReason,
    pub files: BTreeMap<String, Vec<u8>>,
    pub outside_edits: Vec<NewIntent>,
    pub widened: Vec<AuditNote>,
}

/// Where one listed Account the project uses sends its calls, as a person
/// approved it (story 4.18b; AD-17; DR-093, DR-100): provider, scheme,
/// host, port and the base URL's path (review round 1 of PR 217: no
/// trailing `/`, empty for none). Never a key or a query.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ApprovedDestination {
    pub account_id: String,
    pub provider: String,
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path: String,
}

/// The destinations' hash (lowercase hex): sha256 over the rows sorted by
/// Account id, each as id, NUL, provider, NUL, scheme, NUL, host, NUL, port
/// in decimal, NUL, path, newline.
pub fn hash_destinations(destinations: &[ApprovedDestination]) -> String {
    let mut sorted: Vec<&ApprovedDestination> = destinations.iter().collect();
    sorted.sort();
    let mut h = Sha256::new();
    for d in sorted {
        h.update(
            format!(
                "{}\0{}\0{}\0{}\0{}\0{}\n",
                d.account_id, d.provider, d.scheme, d.host, d.port, d.path
            )
            .as_bytes(),
        );
    }
    hex::encode(h.finalize())
}

/// One version of the approved grant set, its hash checked.
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovedGrantSet {
    pub version: u32,
    pub approved_at: String,
    pub actor: Actor,
    pub reason: GrantReason,
    pub hash: String,
    pub files: BTreeMap<String, Vec<u8>>,
}

/// The set's hash (lowercase hex): sha256 over the files in path order,
/// each as path, NUL, its length as 8 bytes big-endian, then its bytes.
pub fn hash_files(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut h = Sha256::new();
    for (path, bytes) in files {
        h.update(path.as_bytes());
        h.update([0u8]);
        h.update((bytes.len() as u64).to_be_bytes());
        h.update(bytes);
    }
    hex::encode(h.finalize())
}

fn invalid(msg: impl Into<String>) -> StoreError {
    StoreError::Invalid(format!(
        "refused approval of the grant set: {}; nothing was written",
        msg.into()
    ))
}

/// The command [`crate::Writer::approve_grant_set`] sends; `version`
/// carries the new version back.
pub(crate) struct Approve {
    pub(crate) approval: GrantApproval,
    /// Story 4.18b: the destinations this approval records; none carries
    /// the latest version's forward (its record, or its lack of one).
    pub(crate) destinations: Option<Vec<ApprovedDestination>>,
    pub(crate) version: std::sync::mpsc::Sender<u32>,
}

/// Whether this store keeps the record (the project store does; the user
/// store does not).
fn kept_here(tx: &Transaction) -> Result<bool, StoreError> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'approved_grant_sets')",
        [],
        |r| r.get(0),
    )?)
}

/// A version's number, hash and files, read raw (unchecked).
type RawSet = (u32, String, BTreeMap<String, Vec<u8>>);

/// The latest version's number, hash and files, read raw (unchecked).
fn latest_raw(tx: &rusqlite::Connection) -> Result<Option<RawSet>, StoreError> {
    let head: Option<(u32, String)> = tx
        .query_row(
            "SELECT version, hash FROM approved_grant_sets ORDER BY version DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((version, hash)) = head else {
        return Ok(None);
    };
    Ok(Some((version, hash, files_of(tx, version)?)))
}

fn files_of(
    conn: &rusqlite::Connection,
    version: u32,
) -> Result<BTreeMap<String, Vec<u8>>, StoreError> {
    let mut st = conn
        .prepare("SELECT path, bytes FROM approved_grant_files WHERE version = ?1 ORDER BY path")?;
    let rows = st.query_map(params![version], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Inserts `files` as `version` with `destinations` (none: no record, its
/// hash NULL, as a version from before migration 0050); returns its
/// `config.grants_approved` entry.
fn insert(
    tx: &Transaction,
    version: u32,
    actor: &Actor,
    reason: GrantReason,
    files: &BTreeMap<String, Vec<u8>>,
    destinations: Option<&[ApprovedDestination]>,
    now: &str,
) -> Result<AuditTriple, StoreError> {
    let hash = hash_files(files);
    let destinations_hash = destinations.map(hash_destinations);
    let actor_json =
        serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    tx.execute(
        "INSERT INTO approved_grant_sets (version, approved_at, actor, reason, hash, destinations_sha256) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![version, now, actor_json, reason.as_str(), hash, destinations_hash],
    )?;
    for (path, bytes) in files {
        tx.execute(
            "INSERT INTO approved_grant_files (version, path, bytes) VALUES (?1, ?2, ?3)",
            params![version, path, bytes],
        )?;
    }
    for d in destinations.unwrap_or(&[]) {
        tx.execute(
            "INSERT INTO approved_destinations (version, account_id, provider, scheme, host, port, path) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![version, d.account_id, d.provider, d.scheme, d.host, d.port, d.path],
        )?;
    }
    Ok((
        APPROVED.into(),
        format!("v{version}"),
        Some(json!({
            "version": version.to_string(),
            "reason": reason.as_str(),
            "hash": hash,
            "files": files.len().to_string(),
            "destinations": destinations.map_or_else(|| "none recorded".to_string(), |d| d.len().to_string()),
        })),
    ))
}

/// A note as an audit entry: its args as a JSON object of strings.
fn note_entry(note: &AuditNote) -> AuditTriple {
    let args: Map<String, Value> = note
        .args
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect();
    (
        note.action.clone(),
        note.target.clone(),
        Some(Value::Object(args)),
    )
}

/// [`crate::Writer::approve_grant_set`]'s transaction.
pub(crate) fn apply_approve(
    conn: &mut rusqlite::Connection,
    actor: &Actor,
    cmd: &Approve,
) -> Result<(), StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(invalid(format!(
            "only a person approves what the project grants (AD-15, AD-16); {} cannot",
            actor.describe()
        )));
    }
    let a = &cmd.approval;
    if a.reason == GrantReason::Apply {
        return Err(invalid(
            "an `apply` version follows an app write; a person approves a first load, a Reload or a create",
        ));
    }
    for path in a.files.keys() {
        if path.is_empty() || path.starts_with('/') || path.contains('\0') || path.contains('\\') {
            return Err(invalid(format!("'{path}' is not a project-relative path")));
        }
    }
    if let Some(list) = &cmd.destinations {
        let mut ids = std::collections::BTreeSet::new();
        for d in list {
            if d.account_id.trim().is_empty()
                || d.host.trim().is_empty()
                || d.port == 0
                || !matches!(d.scheme.as_str(), "http" | "https")
            {
                return Err(invalid(format!(
                    "the destination of the Account '{}' is not a scheme, host and port",
                    d.account_id
                )));
            }
            if !(d.path.is_empty() || d.path.starts_with('/'))
                || d.path.ends_with('/')
                || d.path.chars().any(|c| c.is_control())
            {
                return Err(invalid(format!(
                    "the destination of the Account '{}' has a path that is not empty or `/…` with no trailing `/`",
                    d.account_id
                )));
            }
            if !ids.insert(d.account_id.as_str()) {
                return Err(invalid(format!(
                    "the Account '{}' has two destinations",
                    d.account_id
                )));
            }
        }
    }
    for i in &a.outside_edits {
        if i.kind != HistoryKind::OutsideEdit {
            return Err(invalid(format!(
                "a Reload records only outside edits, not a {} of {}",
                i.kind.as_str(),
                i.file
            )));
        }
    }
    for n in &a.widened {
        if n.action != WIDENED || n.target.trim().is_empty() {
            return Err(invalid(
                "a confirmed widening is noted as config.widened with its subject",
            ));
        }
    }
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now = crate::now_ts();
    let mut entries: Vec<AuditTriple> = Vec::new();
    for i in &a.outside_edits {
        let id = new_id();
        entries.push(crate::config_history::begin(
            &tx, actor, &id, i, None, &now,
        )?);
        let (entry, notes) = crate::config_history::complete(&tx, &id, false, &now)?;
        entries.push(entry);
        entries.extend(notes.into_iter().map(|(_, n)| n));
    }
    entries.extend(a.widened.iter().map(note_entry));
    let version = match latest_raw(&tx)? {
        Some((v, _, _)) => v + 1,
        None => 1,
    };
    let destinations = match &cmd.destinations {
        Some(list) => Some(list.clone()),
        // Carried forward only when the latest version's rows match its
        // hash; a record changed outside the app is never built on. A
        // version with no record (from before migration 0050) carries no
        // record forward, never an empty one.
        None if version > 1 => destinations_checked(&tx, version - 1)?,
        None => Some(Vec::new()),
    };
    entries.push(insert(
        &tx,
        version,
        actor,
        a.reason,
        &a.files,
        destinations.as_deref(),
        &now,
    )?);
    // Story 4.18c (review round 1 of PR 219): the hold this approval lifts
    // leaves the Inbox with it.
    entries.extend(crate::notice::close_held(&tx, actor, &now)?);
    for (action, target, args) in &entries {
        crate::audit::append(&tx, actor, action, target, "ok", args.as_ref(), &now)?;
    }
    tx.commit()?;
    let _ = cmd.version.send(version);
    Ok(())
}

/// The follow-on of the config History entry `entry_id` (a commit or a
/// reconcile, just made) by the intent's `asked` actor (see the module
/// docs). Returns the new version's `config.grants_approved` entry, if one
/// was written.
pub(crate) fn follow(
    tx: &Transaction,
    asked: &Actor,
    entry_id: &str,
    tracked_before: Option<&str>,
    now: &str,
) -> Result<Option<AuditTriple>, StoreError> {
    if !kept_here(tx)? {
        return Ok(None);
    }
    let (file, kind, before_sha256, after): (String, String, String, Vec<u8>) = tx.query_row(
        "SELECT file, kind, before_sha256, after_bytes FROM config_history WHERE id = ?1",
        params![entry_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let file = file.as_str();
    let kind = HistoryKind::parse(&kind);
    if kind == Some(HistoryKind::OutsideEdit) {
        return Ok(None);
    }
    match latest_raw(tx)? {
        None => {
            if kind != Some(HistoryKind::Create) || file != COMPANY {
                return Ok(None);
            }
            let files = BTreeMap::from([(file.to_string(), after)]);
            insert(tx, 1, asked, GrantReason::Create, &files, Some(&[]), now).map(Some)
        }
        Some((version, hash, mut files)) => {
            // A set whose hash does not match is never built on.
            if hash_files(&files) != hash {
                return Ok(None);
            }
            // The writer's guard judged this write against the tracked
            // files it read; it is a judgement against the approved set
            // only when those were exactly the set (none said: never).
            if tracked_before != Some(hash.as_str()) {
                return Ok(None);
            }
            let approved = files.get(file).map(Vec::as_slice).unwrap_or(&[]);
            if hex::encode(Sha256::digest(approved)) != before_sha256 {
                return Ok(None);
            }
            // Destinations whose rows do not match their hash are never
            // carried forward: the app write does not follow.
            let Ok(destinations) = destinations_checked(tx, version) else {
                return Ok(None);
            };
            if after.is_empty() {
                files.remove(file);
            } else {
                files.insert(file.to_string(), after);
            }
            insert(
                tx,
                version + 1,
                asked,
                GrantReason::Apply,
                &files,
                destinations.as_deref(),
                now,
            )
            .map(Some)
        }
    }
}

/// `version`'s destinations, sorted by Account id, refused when they do
/// not match the version's `destinations_sha256`; none for a version with
/// no record (NULL, from before migration 0050, and no rows).
fn destinations_checked(
    conn: &rusqlite::Connection,
    version: u32,
) -> Result<Option<Vec<ApprovedDestination>>, StoreError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT destinations_sha256 FROM approved_grant_sets WHERE version = ?1",
            params![version],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let mut st = conn.prepare(
        "SELECT account_id, provider, scheme, host, port, path FROM approved_destinations WHERE version = ?1 ORDER BY account_id",
    )?;
    let rows = st.query_map(params![version], |r| {
        Ok(ApprovedDestination {
            account_id: r.get(0)?,
            provider: r.get(1)?,
            scheme: r.get(2)?,
            host: r.get(3)?,
            port: r.get(4)?,
            path: r.get(5)?,
        })
    })?;
    let list: Vec<ApprovedDestination> = rows.collect::<Result<_, _>>()?;
    let ok = match &stored {
        Some(h) => hash_destinations(&list) == *h,
        None => list.is_empty(),
    };
    if !ok {
        return Err(StoreError::Invalid(format!(
            "the approved grant set's version {version} holds Account destinations that do not match its hash: the record was changed outside the app, so no Account it approves is trusted"
        )));
    }
    Ok(stored.map(|_| list))
}

impl Reader {
    /// Story 4.18b: the latest version's Account destinations, sorted by
    /// Account id (none with no set, or with no record); refused when they
    /// do not match the version's hash.
    pub fn approved_destinations(&self) -> Result<Vec<ApprovedDestination>, StoreError> {
        Ok(self.approved_destination_record()?.unwrap_or_default())
    }

    /// Review round 1 of PR 217: [`Reader::approved_destinations`], with
    /// none for a latest version that has no record (written before
    /// migration 0050); an empty list with no set.
    pub fn approved_destination_record(
        &self,
    ) -> Result<Option<Vec<ApprovedDestination>>, StoreError> {
        let latest: Option<u32> = self
            .conn
            .query_row(
                "SELECT version FROM approved_grant_sets ORDER BY version DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match latest {
            Some(v) => destinations_checked(&self.conn, v),
            None => Ok(Some(Vec::new())),
        }
    }

    /// The latest version of the approved grant set, or none; refused when
    /// its stored hash does not match its files (the hold fails closed).
    pub fn approved_grant_set(&self) -> Result<Option<ApprovedGrantSet>, StoreError> {
        self.grant_set_where(None)
    }

    /// Story 4.18b: version `version` of the approved grant set, or none,
    /// checked as [`Reader::approved_grant_set`] checks the latest.
    pub fn approved_grant_set_at(
        &self,
        version: u32,
    ) -> Result<Option<ApprovedGrantSet>, StoreError> {
        self.grant_set_where(Some(version))
    }

    fn grant_set_where(&self, at: Option<u32>) -> Result<Option<ApprovedGrantSet>, StoreError> {
        let head: Option<(u32, String, String, String, String)> = match at {
            None => self
                .conn
                .query_row(
                    "SELECT version, approved_at, actor, reason, hash FROM approved_grant_sets ORDER BY version DESC LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?,
            Some(v) => self
                .conn
                .query_row(
                    "SELECT version, approved_at, actor, reason, hash FROM approved_grant_sets WHERE version = ?1",
                    params![v],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?,
        };
        let Some((version, approved_at, actor, reason, hash)) = head else {
            return Ok(None);
        };
        let files = files_of(&self.conn, version)?;
        if hash_files(&files) != hash {
            return Err(StoreError::Invalid(format!(
                "the approved grant set's version {version} does not match its hash: the record was changed outside the app, so nothing it approves is trusted"
            )));
        }
        let actor: Actor = serde_json::from_str(&actor).map_err(|e| {
            StoreError::Invalid(format!(
                "the approved grant set's version {version} names an actor that cannot be read: {e}"
            ))
        })?;
        let reason = GrantReason::parse(&reason).ok_or_else(|| {
            StoreError::Invalid(format!(
                "the approved grant set's version {version} has an unknown reason '{reason}'"
            ))
        })?;
        Ok(Some(ApprovedGrantSet {
            version,
            approved_at,
            actor,
            reason,
            hash,
            files,
        }))
    }
}
