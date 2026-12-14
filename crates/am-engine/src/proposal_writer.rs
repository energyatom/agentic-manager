//! The engine's Proposal writer (epic 4 story 10, part 1; AD-10, AD-11,
//! AD-24, AD-28): [`StoreProposalWriter`], over the store's
//! `RaiseProposal` command. ToolGate is its only caller: a granted
//! `propose_change` call it admitted goes here with the model's arguments
//! as they came, which the store parses (its one parse site) and checks,
//! and the run's config snapshot hash. Nothing here resolves, applies or
//! marks applied a Proposal.

use std::sync::Mutex;

use am_domain::Actor;
use am_store::{Reader, Store, StoreError, WriteCommand, Writer};

/// Why a Proposal was not raised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProposalWriteError {
    /// Words for the model (bad arguments, a second Proposal, an unknown
    /// source): the step goes on.
    Refused(String),
    /// The store failed: the step stops.
    Failed(String),
}

/// Where a `propose_change` call sits in the journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalPlace {
    pub step_run_id: String,
    pub call_seq: i64,
    pub tool_call_id: String,
}

/// The Proposal-writer port ToolGate raises a Proposal through.
pub trait ProposalWriter: Send + Sync {
    /// Raises the Proposal of the call at `place`, made by `actor` with
    /// `arguments_json`, pinned to `snapshot_hash`: its id.
    fn raise(
        &self,
        actor: Actor,
        place: ProposalPlace,
        arguments_json: &str,
        snapshot_hash: &str,
    ) -> Result<String, ProposalWriteError>;
}

/// The Proposal-writer port over a project's store.
pub struct StoreProposalWriter {
    writer: Writer,
    /// A read-only connection for the new Proposal's id, or why it did not
    /// open (then every raise fails in those words, before anything is
    /// sent).
    reader: Result<Mutex<Reader>, String>,
}

impl StoreProposalWriter {
    pub fn new(store: &Store) -> StoreProposalWriter {
        StoreProposalWriter {
            writer: store.writer(),
            reader: store.reader().map(Mutex::new).map_err(|e| {
                format!("the journal could not be read for a Proposal's receipt: {e}")
            }),
        }
    }
}

impl ProposalWriter for StoreProposalWriter {
    fn raise(
        &self,
        actor: Actor,
        place: ProposalPlace,
        arguments_json: &str,
        snapshot_hash: &str,
    ) -> Result<String, ProposalWriteError> {
        let reader = self
            .reader
            .as_ref()
            .map_err(|e| ProposalWriteError::Failed(e.clone()))?;
        let args = am_store::parse_proposal_args(arguments_json).map_err(|why| {
            ProposalWriteError::Refused(format!("Your proposed change was not recorded: {why}."))
        })?;
        let run_id = match &actor {
            Actor::Seat { run, .. } => run.to_string(),
            _ => String::new(),
        };
        self.writer
            .exec(
                actor,
                WriteCommand::RaiseProposal {
                    step_run_id: place.step_run_id.clone(),
                    tool_call_id: place.tool_call_id.clone(),
                    call_seq: place.call_seq,
                    args,
                    snapshot_hash: snapshot_hash.to_string(),
                },
            )
            .map_err(|e| match e {
                StoreError::Invalid(words) => ProposalWriteError::Refused(format!(
                    "Your proposed change was not recorded: {words}"
                )),
                other => ProposalWriteError::Failed(other.to_string()),
            })?;
        let reader = reader.lock().unwrap_or_else(|p| p.into_inner());
        reader
            .proposals(&run_id)
            .map_err(|e| ProposalWriteError::Failed(e.to_string()))?
            .into_iter()
            .find(|p| p.step_run_id == place.step_run_id)
            .map(|p| p.id)
            .ok_or_else(|| {
                ProposalWriteError::Failed(format!(
                    "the Proposal of call {} of step run {} committed, and the journal holds no record of it",
                    place.call_seq, place.step_run_id
                ))
            })
    }
}
