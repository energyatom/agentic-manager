//! Shared rig of story 4.33a's store tests: a store with a run whose step
//! `propose` runs as [`SEAT`], an issued `propose_change` call and the
//! store's own `RaiseProposal`.
//!
//! The API pinned here (tester, 2026-12-16; the plan's Code Map):
//!
//! ```text
//! am_store::WriteCommand::RaiseProposal { step_run_id, tool_call_id, call_seq,
//!     proposal_id: String, args: ProposalArgs, snapshot_hash: String, receipt: String }
//!     (one transaction: the Proposal, its item and the call finished `succeeded`
//!     with the receipt as its untrusted result)
//! am_store::ProposalRow { summary: am_store::UntrustedText, patches: am_store::UntrustedPatches,
//!     run_id: String, step_run_id: Option<String>, call_seq: Option<i64>, .. }
//! am_store::UntrustedPatches::{text() -> UntrustedText, edit_ops() -> &[ConfigPatch], len(), file_count()}
//! am_store::Writer::repropose(HumanActor, item_id: &str, snapshot_hash: &str) -> Result<String, StoreError>
//! am_store::Reader::proposal_card(item_id: &str) -> Result<ProposalRow, StoreError>
//! am_store::InboxItemRow { step_run_id: Option<String>, .. }
//! am_domain::Decision::Repropose ("repropose")
//! ```
#![allow(dead_code)]

use std::path::PathBuf;

use am_domain::proposal::ProposalArgs;
use am_domain::{Actor, HumanActor, REVIEWER_HAT, Taint};
use am_store::{
    AttemptWrites, CallPurpose, ProposalRow, Reader, RowImport, StepInput, StepRow, Store,
    StoreError, WriteCommand, new_id,
};
use rusqlite::Connection;
use serde_json::{Value, json};
use uuid::Uuid;

pub const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
pub const NOW_HASH: &str = "1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90a";
pub const SEAT: &str = "seat-proposer";
pub const TOOL: &str = "propose_change";
pub const TABLE: &str = "entries";
pub const SUMMARY_CANARY: &str = "canary-proposal-summary-7d2";
pub const PATCH_CANARY: &str = "canary_patch_key_5e1";
pub const RECEIPT: &str = "Proposal recorded; it waits for a person.";

pub fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

pub fn owner() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

/// The JSON arguments of a good Proposal citing `sources` (`(kind, id)`).
pub fn args_json(sources: &[(&str, &str)]) -> Value {
    let sources: Vec<Value> = sources
        .iter()
        .map(|(k, id)| json!({"kind": k, "id": id}))
        .collect();
    json!({
        "patches": [{"file": "seats/a-seat.yaml", "ops": [
            {"op": "set", "path": ["limits", PATCH_CANARY], "value": 3}
        ]}],
        "summary": format!("Raise the cap. {SUMMARY_CANARY}"),
        "sources": sources,
        "estimate_micro": 1200
    })
}

pub fn args(sources: &[(&str, &str)]) -> ProposalArgs {
    am_store::parse_proposal_args(&args_json(sources).to_string()).expect("good arguments")
}

#[derive(Debug, Clone)]
pub struct Attempt {
    pub run: String,
    pub uuid: Uuid,
    pub key: String,
    pub id: String,
}

impl Attempt {
    pub fn actor(&self) -> Actor {
        Actor::Seat {
            seat: SEAT.into(),
            run: self.uuid,
            step: self.key.clone(),
        }
    }
}

pub struct Rig {
    pub _dir: tempfile::TempDir,
    pub db: PathBuf,
    pub store: Store,
}

#[derive(Debug, PartialEq)]
pub struct State {
    pub proposals: i64,
    pub items: i64,
    pub resolved: i64,
    pub finished_calls: i64,
    pub audit: usize,
}

pub fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = Store::open(&db).unwrap();
    Rig {
        _dir: dir,
        db,
        store,
    }
}

impl Rig {
    pub fn reader(&self) -> Reader {
        self.store.reader().unwrap()
    }

    pub fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
    }

    pub fn run(&self) -> (String, Uuid) {
        let uuid = Uuid::now_v7();
        let id = uuid.to_string();
        self.exec(WriteCommand::CreateRun {
            run_id: id.clone(),
            workflow: format!("wf-{id}"),
            origin: "manual".into(),
            steps: vec!["propose".into(), "other".into()],
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![],
        })
        .unwrap();
        (id, uuid)
    }

    pub fn latest(&self, run: &str, key: &str) -> StepRow {
        self.reader()
            .steps(run)
            .unwrap()
            .into_iter()
            .filter(|s| s.step_key == key)
            .max_by_key(|s| s.attempt)
            .unwrap()
    }

    /// Starts `propose` of a new run, tainted (an untrusted input) or not.
    pub fn begin(&self, taint: Taint) -> Attempt {
        let (run, uuid) = self.run();
        let row = self.latest(&run, "propose");
        let inputs = if taint.is_tainted() {
            vec![StepInput {
                kind: "untrusted".into(),
                from_step_run: None,
                from_item: None,
                from_row: None,
                label: "test:poisoned-page".into(),
                taint: Taint::Tainted,
            }]
        } else {
            vec![]
        };
        self.exec(WriteCommand::StartAttempt {
            step_run_id: row.id.clone(),
            inputs,
            taint,
            prompt: vec![],
            writes: AttemptWrites {
                seat: SEAT.into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        })
        .unwrap();
        Attempt {
            run,
            uuid,
            key: "propose".into(),
            id: row.id,
        }
    }

    /// Reserves model call `seq` and journals the `propose_change` call it
    /// asked for, `issued`: the tool call's id.
    pub fn issue(&self, a: &Attempt, seq: i64, taint: Taint) -> String {
        self.exec(WriteCommand::ReserveCall {
            step_run_id: a.id.clone(),
            call_id: new_id(),
            call_seq: seq,
            price: am_domain::money::CallPrice::local(),
            rate: am_domain::money::Rate::none("EUR"),
            counted_input_tokens: 0,
            max_output_tokens: 0,
            week: "2026-11-23".into(),
            team: "core".into(),
            taint,
            purpose: CallPurpose::Turn,
            prompt: vec![],
            account: "test-account".into(),
            model: "test-model".into(),
            turn: seq,
            try_kind: am_store::TryKind::First,
            window: None,
            caps: am_store::CallCaps::none("2026-11".to_string()),
        })
        .unwrap();
        let id = new_id();
        self.exec(WriteCommand::RecordToolCall {
            tool_call_id: id.clone(),
            step_run_id: a.id.clone(),
            call_seq: seq,
            tool: TOOL.into(),
            status: "issued".into(),
        })
        .unwrap();
        id
    }

    pub fn raise_as(
        &self,
        actor: Actor,
        a: &Attempt,
        tool_call_id: &str,
        seq: i64,
        args: ProposalArgs,
    ) -> Result<String, StoreError> {
        let proposal_id = new_id();
        self.store.writer().exec(
            actor,
            WriteCommand::RaiseProposal {
                step_run_id: a.id.clone(),
                tool_call_id: tool_call_id.into(),
                call_seq: seq,
                proposal_id: proposal_id.clone(),
                args,
                snapshot_hash: HASH.into(),
                receipt: RECEIPT.into(),
            },
        )?;
        Ok(proposal_id)
    }

    /// Issues call 1 and raises a Proposal citing `sources` as the seat.
    pub fn propose(&self, a: &Attempt, sources: &[(&str, &str)]) -> ProposalRow {
        let taint = self.attempt_taint(a);
        let call = self.issue(a, 1, taint);
        let id = self
            .raise_as(a.actor(), a, &call, 1, args(sources))
            .expect("the seat's propose");
        self.reader().proposal(&id).unwrap().expect("its row")
    }

    pub fn attempt_taint(&self, a: &Attempt) -> Taint {
        self.reader()
            .steps(&a.run)
            .unwrap()
            .into_iter()
            .find(|s| s.id == a.id)
            .unwrap()
            .taint
    }

    /// An imported row (tainted at rest): its id.
    pub fn tainted_row(&self) -> String {
        let id = Uuid::now_v7();
        self.store
            .writer()
            .apply_row_import(
                Actor::Import {
                    source: "a test import".into(),
                },
                RowImport {
                    table_id: TABLE.into(),
                    row_id: id,
                    data_json: r#"{"title":"x"}"#.into(),
                },
            )
            .unwrap();
        id.to_string()
    }

    pub fn audit(&self) -> Vec<Value> {
        let mut out = Vec::new();
        self.reader().export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    pub fn entries(&self, action: &str) -> Vec<Value> {
        self.audit()
            .into_iter()
            .filter(|e| e["action"] == action)
            .collect()
    }

    pub fn state(&self) -> State {
        let c = Connection::open(&self.db).unwrap();
        let count = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        State {
            proposals: count("SELECT COUNT(*) FROM proposals"),
            items: count("SELECT COUNT(*) FROM inbox_items"),
            resolved: count("SELECT COUNT(*) FROM inbox_items WHERE status = 'resolved'"),
            finished_calls: count("SELECT COUNT(*) FROM tool_calls WHERE status <> 'issued'"),
            audit: self.audit().len(),
        }
    }
}
