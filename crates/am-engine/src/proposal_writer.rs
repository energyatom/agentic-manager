//! The engine's Proposal writer (epic 4 story 10, part 1; AD-10, AD-11,
//! AD-24, AD-28): [`StoreProposalWriter`], over the store's
//! `RaiseProposal` command. ToolGate is its only caller: a granted
//! `propose_change` call it admitted goes here with the model's arguments
//! as they came, which the store parses (its one parse site) and checks,
//! and the run's config snapshot hash. Nothing here resolves, applies or
//! marks applied a Proposal.
//!
//! Story 4.33a (DR-367): the writer mints the Proposal's id and its
//! receipt (the model's tool result) before it sends the command, and the
//! store finishes the call with that receipt in the Proposal's own
//! transaction, so nothing is read back after the commit.

use am_domain::Actor;
use am_store::{Store, StoreError, WriteCommand, Writer, new_id};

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

/// A raised Proposal: its id and the receipt its call was finished with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raised {
    pub proposal_id: String,
    pub receipt: String,
}

/// The receipt a raised Proposal's call is finished with (and the model
/// is given): engine words naming the Proposal.
pub fn receipt_of(proposal_id: &str) -> String {
    format!(
        "Proposal {proposal_id} was recorded and waits for a person in the Inbox; nothing is applied until a person decides. Do not propose another change in this step."
    )
}

/// The Proposal-writer port ToolGate raises a Proposal through.
pub trait ProposalWriter: Send + Sync {
    /// Raises the Proposal of the call at `place`, made by `actor` with
    /// `arguments_json`, pinned to `snapshot_hash`, and finishes the call
    /// with its receipt in the same commit.
    fn raise(
        &self,
        actor: Actor,
        place: ProposalPlace,
        arguments_json: &str,
        snapshot_hash: &str,
    ) -> Result<Raised, ProposalWriteError>;
}

/// The Proposal-writer port over a project's store.
pub struct StoreProposalWriter {
    writer: Writer,
}

impl StoreProposalWriter {
    pub fn new(store: &Store) -> StoreProposalWriter {
        StoreProposalWriter {
            writer: store.writer(),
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
    ) -> Result<Raised, ProposalWriteError> {
        let args = am_store::parse_proposal_args(arguments_json).map_err(|why| {
            ProposalWriteError::Refused(format!("Your proposed change was not recorded: {why}."))
        })?;
        let proposal_id = new_id();
        let receipt = receipt_of(&proposal_id);
        self.writer
            .exec(
                actor,
                WriteCommand::RaiseProposal {
                    step_run_id: place.step_run_id,
                    tool_call_id: place.tool_call_id,
                    call_seq: place.call_seq,
                    proposal_id: proposal_id.clone(),
                    args,
                    snapshot_hash: snapshot_hash.to_string(),
                    receipt: receipt.clone(),
                },
            )
            .map_err(|e| match e {
                StoreError::Invalid(words) => ProposalWriteError::Refused(format!(
                    "Your proposed change was not recorded: {words}"
                )),
                other => ProposalWriteError::Failed(other.to_string()),
            })?;
        Ok(Raised {
            proposal_id,
            receipt,
        })
    }
}
