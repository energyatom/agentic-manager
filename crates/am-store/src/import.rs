//! The import Proposal (epic 4 story 11, part b, '4.11b'; AD-15, AD-16,
//! AD-38): the exact bytes of every file an import plan reads, recorded by
//! a person's `agentic import` (migration 0050), and its application,
//! recorded once by a person after the UI-class apply.
//!
//! - [`crate::Writer::propose_import`] and [`crate::Writer::record_import_applied`]
//!   are typed commands (not `WriteCommand`s); any actor but `Actor::Human`
//!   is refused in the transaction before anything is written.
//! - The reader checks each file's sha256 and the set hash
//!   ([`crate::hash_files`]) and refuses a record that does not match.
//! - The audit log gets `import.proposed` (file count, hash) and
//!   `import.applied` (counts); never file content.

use std::collections::BTreeMap;

use am_domain::Actor;
use rusqlite::{OptionalExtension, params};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{Reader, StoreError, hash_files, new_id};

const PROPOSED: &str = "import.proposed";
const APPLIED: &str = "import.applied";

/// What `agentic import` records: where the files came from (a name the
/// person gave, shown as untrusted text) and every file the plan reads.
#[derive(Clone)]
pub struct NewImportProposal {
    pub source: String,
    pub files: BTreeMap<String, Vec<u8>>,
}

impl std::fmt::Debug for NewImportProposal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewImportProposal")
            .field("source", &self.source)
            .field("files", &self.files.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// A person's application of an import Proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportApplication {
    pub applied_at: String,
    pub actor: Actor,
    pub history_ids: Vec<String>,
    pub seed_files: Vec<String>,
}

/// One import Proposal, its hashes checked.
#[derive(Clone, PartialEq)]
pub struct ImportProposal {
    pub id: String,
    pub created_at: String,
    pub actor: Actor,
    pub source: String,
    pub files: BTreeMap<String, Vec<u8>>,
    pub files_hash: String,
    pub applied: Option<ImportApplication>,
}

impl std::fmt::Debug for ImportProposal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportProposal")
            .field("id", &self.id)
            .field("created_at", &self.created_at)
            .field("source", &self.source)
            .field("files", &self.files.keys().collect::<Vec<_>>())
            .field("files_hash", &self.files_hash)
            .field("applied", &self.applied)
            .finish()
    }
}

/// The commands [`crate::Writer`] sends.
pub(crate) enum ImportCommand {
    Propose {
        new: NewImportProposal,
        id: std::sync::mpsc::Sender<String>,
    },
    Applied {
        id: String,
        history_ids: Vec<String>,
        seed_files: Vec<String>,
    },
}

fn refused(msg: impl Into<String>) -> StoreError {
    StoreError::Invalid(format!("refused: {}; nothing was written", msg.into()))
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn plain(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(['\0', '\\'])
        && path.split('/').all(|c| !c.is_empty() && c != "..")
}

/// The transaction of an import command.
pub(crate) fn apply(
    conn: &mut rusqlite::Connection,
    actor: &Actor,
    cmd: &ImportCommand,
) -> Result<(), StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person records or applies an import (AD-15, AD-38); {} cannot",
            actor.describe()
        )));
    }
    let actor_json =
        serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    let now = crate::now_ts();
    match cmd {
        ImportCommand::Propose { new, id: reply } => {
            if new.files.is_empty() {
                return Err(refused("an import Proposal holds at least one file"));
            }
            if let Some(bad) = new.files.keys().find(|p| !plain(p)) {
                return Err(refused(format!("'{bad}' is not a project-relative path")));
            }
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let id = new_id();
            let hash = hash_files(&new.files);
            tx.execute(
                "INSERT INTO import_proposals (id, created_at, actor, source, files_hash) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, now, actor_json, new.source, hash],
            )?;
            for (path, bytes) in &new.files {
                tx.execute(
                    "INSERT INTO import_proposal_files (proposal_id, path, sha256, bytes) VALUES (?1, ?2, ?3, ?4)",
                    params![id, path, sha(bytes), bytes],
                )?;
            }
            let args = json!({"files": new.files.len().to_string(), "hash": hash});
            crate::audit::append(&tx, actor, PROPOSED, &id, "ok", Some(&args), &now)?;
            tx.commit()?;
            let _ = reply.send(id);
            Ok(())
        }
        ImportCommand::Applied {
            id,
            history_ids,
            seed_files,
        } => {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let known: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM import_proposals WHERE id = ?1)",
                params![id],
                |r| r.get(0),
            )?;
            if !known {
                return Err(refused(format!("there is no import Proposal {id}")));
            }
            let applied: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM import_applications WHERE proposal_id = ?1)",
                params![id],
                |r| r.get(0),
            )?;
            if applied {
                return Err(refused(format!(
                    "the import Proposal {id} was applied already"
                )));
            }
            let ids = serde_json::to_string(history_ids)
                .map_err(|e| StoreError::Invalid(e.to_string()))?;
            let seeds = serde_json::to_string(seed_files)
                .map_err(|e| StoreError::Invalid(e.to_string()))?;
            tx.execute(
                "INSERT INTO import_applications (proposal_id, applied_at, actor, history_ids, seed_files) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, now, actor_json, ids, seeds],
            )?;
            let args = json!({
                "history": history_ids.len().to_string(),
                "seed_files": seed_files.len().to_string(),
            });
            crate::audit::append(&tx, actor, APPLIED, id, "ok", Some(&args), &now)?;
            tx.commit()?;
            Ok(())
        }
    }
}

type Head = (String, String, String, String, String);

/// One import Proposal read on its own: its id, when it was recorded, and
/// the record or the refusal naming why it cannot be read.
pub type ImportRead = (String, String, Result<ImportProposal, StoreError>);

impl Reader {
    /// The import Proposal `id`, or none; refused when a file's bytes or
    /// the set do not match their recorded hashes.
    pub fn import_proposal(&self, id: &str) -> Result<Option<ImportProposal>, StoreError> {
        let head: Option<Head> = self
            .conn
            .query_row(
                "SELECT id, created_at, actor, source, files_hash FROM import_proposals WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        head.map(|h| self.import_of(h)).transpose()
    }

    /// Every import Proposal, oldest first, each checked as
    /// [`Reader::import_proposal`] checks one.
    pub fn import_proposals(&self) -> Result<Vec<ImportProposal>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT id, created_at, actor, source, files_hash FROM import_proposals ORDER BY created_at, id",
        )?;
        let heads: Vec<Head> = st
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<Result<_, _>>()?;
        heads.into_iter().map(|h| self.import_of(h)).collect()
    }

    /// Every import Proposal, oldest first, each read on its own (round
    /// 1): a record that fails its checks is the refusal naming its id,
    /// in its place, and the others are still read.
    pub fn import_proposals_each(&self) -> Result<Vec<ImportRead>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT id, created_at, actor, source, files_hash FROM import_proposals ORDER BY created_at, id",
        )?;
        let heads: Vec<Head> = st
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<Result<_, _>>()?;
        Ok(heads
            .into_iter()
            .map(|h| {
                let (id, created_at) = (h.0.clone(), h.1.clone());
                (id, created_at, self.import_of(h))
            })
            .collect())
    }

    fn import_of(
        &self,
        (id, created_at, actor, source, files_hash): Head,
    ) -> Result<ImportProposal, StoreError> {
        let unreadable = |why: String| {
            StoreError::Invalid(format!(
                "the import Proposal {id} {why}: the record was changed outside the app, so nothing of it is applied"
            ))
        };
        let mut st = self.conn.prepare(
            "SELECT path, sha256, bytes FROM import_proposal_files WHERE proposal_id = ?1 ORDER BY path",
        )?;
        let rows: Vec<(String, String, Vec<u8>)> = st
            .query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let mut files = BTreeMap::new();
        for (path, recorded, bytes) in rows {
            if sha(&bytes) != recorded {
                return Err(unreadable(format!("file {path} does not match its hash")));
            }
            files.insert(path, bytes);
        }
        if hash_files(&files) != files_hash {
            return Err(unreadable("does not match its hash".into()));
        }
        let actor: Actor = serde_json::from_str(&actor)
            .map_err(|e| unreadable(format!("names an actor that cannot be read ({e})")))?;
        let applied: Option<(String, String, String, String)> = self
            .conn
            .query_row(
                "SELECT applied_at, actor, history_ids, seed_files FROM import_applications WHERE proposal_id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let applied = match applied {
            None => None,
            Some((applied_at, by, ids, seeds)) => Some(ImportApplication {
                applied_at,
                actor: serde_json::from_str(&by)
                    .map_err(|e| unreadable(format!("names an actor that cannot be read ({e})")))?,
                history_ids: serde_json::from_str(&ids)
                    .map_err(|e| unreadable(format!("has unreadable History ids ({e})")))?,
                seed_files: serde_json::from_str(&seeds)
                    .map_err(|e| unreadable(format!("has unreadable seed files ({e})")))?,
            }),
        };
        Ok(ImportProposal {
            id,
            created_at,
            actor,
            source,
            files,
            files_hash,
            applied,
        })
    }
}
