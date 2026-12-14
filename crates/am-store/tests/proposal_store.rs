//! Story 4.10 (part 1), the Proposal at the store (AD-8, AD-10, AD-15,
//! AD-24, AD-25, AD-28; plan matrix rows "Clean propose" (store half),
//! "Tainted, clean citations", "Clean, tainted citations", "Class fixed",
//! "second call", "Non-seat create", "Dismiss", "Apply refused" (store
//! half), "Mark applied (store)").
//!
//! The API pinned here (tester, 2026-12-15; the plan's Code Map):
//!
//! ```text
//! am_store::WriteCommand::RaiseProposal { step_run_id: String, tool_call_id: String,
//!     call_seq: i64, args: am_domain::proposal::ProposalArgs, snapshot_hash: String }
//!     (actor: the running attempt's own Actor::Seat; class from the attempt's committed taint)
//! am_store::ProposalRow { id: String, item_id: String, run_id: String, step_run_id: String,
//!     call_seq: i64, class: ProposalClass, patches: Vec<ConfigPatch>,
//!     privilege_widening: bool, sources: Vec<ProposalSource>, snapshot_hash: String,
//!     estimate_micro: Option<i64>, predecessor_id: Option<String>, created_at: String, .. }
//! am_store::ProposalSource { kind: SourceKind, id: String, taint: Taint }
//! am_store::Reader::proposals(&self, run_id: &str) -> Result<Vec<ProposalRow>, StoreError>
//! am_store::Reader::proposal(&self, id: &str) -> Result<Option<ProposalRow>, StoreError>
//! am_store::Reader::proposal_by_item(&self, item_id: &str) -> Result<Option<ProposalRow>, StoreError>
//! am_store::Reader::approvable_proposals(&self) -> Result<Vec<ProposalRow>, StoreError>
//! am_store::Writer::mark_proposal_applied(&self, by: HumanActor, item_id: &str,
//!     history_ids: Vec<String>) -> Result<(), StoreError>
//! am_domain::Decision::Apply ("apply"); Decision::allowed_for(Proposal) == [Apply, Dismiss]
//! am_store::SCHEMA_VERSION == 46 (migration 0046_proposals.sql)
//! ```
//!
//! Written before migration 0046 or any of it exists.
#![forbid(unsafe_code)]

use std::path::PathBuf;

use am_domain::proposal::{ProposalArgs, ProposalClass, SourceKind};
use am_domain::rows::{RowOp, RowWrite};
use am_domain::{Actor, Decision, HumanActor, InboxKind, REVIEWER_HAT, Taint};
use am_store::{
    AttemptWrites, CallPurpose, ProposalRow, Reader, RowImport, SCHEMA_VERSION, StepInput, StepRow,
    Store, StoreError, WriteCommand, new_id,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
const SEAT: &str = "seat-proposer";
const TOOL: &str = "propose_change";
const TABLE: &str = "entries";
/// The model's effect summary: never in the audit (AD-25).
const SUMMARY_CANARY: &str = "canary-proposal-summary-3f1";

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

fn owner() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

fn audited_true(arg: &Value) -> bool {
    arg == &Value::from(1) || arg == &Value::Bool(true)
}

/// Arguments citing `sources` (`(kind, id)`).
fn args(sources: &[(&str, &str)]) -> ProposalArgs {
    let sources: Vec<Value> = sources
        .iter()
        .map(|(k, id)| json!({"kind": k, "id": id}))
        .collect();
    am_store::parse_proposal_args(
        &json!({
            "patches": [{"file": "seats/a-seat.yaml", "ops": [
                {"op": "set", "path": ["limits", "max_turns"], "value": 3}
            ]}],
            "summary": format!("Raise the cap. {SUMMARY_CANARY}"),
            "sources": sources,
            "estimate_micro": 1200
        })
        .to_string(),
    )
    .expect("good arguments")
}

#[derive(Debug, Clone)]
struct Attempt {
    run: String,
    uuid: Uuid,
    key: String,
    id: String,
}

impl Attempt {
    fn actor(&self) -> Actor {
        Actor::Seat {
            seat: SEAT.into(),
            run: self.uuid,
            step: self.key.clone(),
        }
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
}

#[derive(Debug, PartialEq)]
struct State {
    proposals: i64,
    items: i64,
    audit: usize,
}

fn rig() -> Rig {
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
    fn reader(&self) -> Reader {
        self.store.reader().unwrap()
    }

    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
    }

    /// A new run (config hash [`HASH`]) of `propose` and `other`.
    fn run(&self) -> (String, Uuid) {
        let uuid = Uuid::now_v7();
        let id = uuid.to_string();
        self.exec(WriteCommand::CreateRun {
            run_id: id.clone(),
            // One active run per workflow (AD-19): each run its own.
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

    fn latest(&self, run: &str, key: &str) -> StepRow {
        self.reader()
            .steps(run)
            .unwrap()
            .into_iter()
            .filter(|s| s.step_key == key)
            .max_by_key(|s| s.attempt)
            .unwrap()
    }

    /// Starts `propose` of a new run, tainted (an untrusted input) or not.
    fn begin(&self, taint: Taint) -> Attempt {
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

    /// Reserves model call `seq` with `taint` and journals the
    /// `propose_change` call it asked for, `issued`: the tool call's id.
    fn issue(&self, a: &Attempt, seq: i64, taint: Taint) -> String {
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

    fn raise_as(
        &self,
        actor: Actor,
        a: &Attempt,
        tool_call_id: &str,
        seq: i64,
        args: ProposalArgs,
    ) -> Result<(), StoreError> {
        self.store.writer().exec(
            actor,
            WriteCommand::RaiseProposal {
                step_run_id: a.id.clone(),
                tool_call_id: tool_call_id.into(),
                call_seq: seq,
                args,
                snapshot_hash: HASH.into(),
            },
        )
    }

    /// Issues call 1 and raises a Proposal citing `sources` as the seat.
    fn propose(&self, a: &Attempt, sources: &[(&str, &str)]) -> ProposalRow {
        let taint = self.attempt_taint(a);
        let call = self.issue(a, 1, taint);
        self.raise_as(a.actor(), a, &call, 1, args(sources))
            .expect("the seat's propose");
        let mut all = self.reader().proposals(&a.run).unwrap();
        assert_eq!(all.len(), 1, "{all:#?}");
        all.remove(0)
    }

    fn attempt_taint(&self, a: &Attempt) -> Taint {
        self.reader()
            .steps(&a.run)
            .unwrap()
            .into_iter()
            .find(|s| s.id == a.id)
            .unwrap()
            .taint
    }

    /// An imported row (tainted at rest): its id.
    fn tainted_row(&self) -> String {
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

    fn audit(&self) -> Vec<Value> {
        let mut out = Vec::new();
        self.reader().export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn entries(&self, action: &str) -> Vec<Value> {
        self.audit()
            .into_iter()
            .filter(|e| e["action"] == action)
            .collect()
    }

    fn state(&self) -> State {
        let c = Connection::open(&self.db).unwrap();
        let count = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        State {
            proposals: count("SELECT COUNT(*) FROM proposals"),
            items: count("SELECT COUNT(*) FROM inbox_items"),
            audit: self.audit().len(),
        }
    }
}

#[test]
fn the_schema_is_version_46() {
    assert_eq!(SCHEMA_VERSION, 46);
    let r = rig();
    assert_eq!(r.reader().schema_version().unwrap(), 46);
}

/// Matrix row "Clean propose" (store half): one ordinary Proposal with the
/// run's snapshot hash, widening true, one open Proposal item, audited
/// without the model's text.
#[test]
fn a_clean_attempts_proposal_is_ordinary_with_one_open_item() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[]);
    assert_eq!(p.class, ProposalClass::Ordinary);
    assert_eq!(p.run_id, a.run);
    assert_eq!(p.step_run_id, a.id);
    assert_eq!(p.call_seq, 1);
    assert_eq!(p.snapshot_hash, HASH);
    assert!(p.privilege_widening, "true for every Proposal until 4.17");
    assert_eq!(p.estimate_micro, Some(1200));
    assert_eq!(p.predecessor_id, None);
    assert_eq!(p.patches.len(), 1);
    assert_eq!(p.patches[0].file, "seats/a-seat.yaml");

    let item = r
        .reader()
        .inbox_item(&p.item_id)
        .unwrap()
        .expect("its item");
    assert_eq!(item.kind, InboxKind::Proposal);
    assert_eq!(item.status, "open");
    assert_eq!(item.step_run_id, a.id);
    assert_eq!(item.taint, Taint::Clean);
    assert_eq!(item.title, "A proposed change waits for you");
    assert!(
        !item.body.words().contains(SUMMARY_CANARY),
        "the body is engine words: {:?}",
        item.body.words()
    );
    assert_eq!(
        r.reader().proposal(&p.id).unwrap().as_ref(),
        Some(&p),
        "read by id"
    );
    assert_eq!(
        r.reader().proposal_by_item(&p.item_id).unwrap().as_ref(),
        Some(&p),
        "read by item"
    );
    assert_eq!(
        r.reader()
            .approvable_proposals()
            .unwrap()
            .iter()
            .map(|x| x.id.clone())
            .collect::<Vec<_>>(),
        vec![p.id.clone()]
    );

    let raised = r.entries("proposal.raised");
    assert_eq!(raised.len(), 1, "{raised:#?}");
    assert_eq!(raised[0]["args"]["class"], "ordinary");
    assert!(audited_true(&raised[0]["args"]["widening"]), "{raised:#?}");
    let all = serde_json::to_string(&r.audit()).unwrap();
    assert!(!all.contains(SUMMARY_CANARY), "no model text in the audit");
    assert!(!all.contains("max_turns"), "no patch text in the audit");
}

/// Matrix rows "Tainted propose" (store half) and "Tainted, clean
/// citations": a tainted attempt's Proposal is tainted-origin even when it
/// cites only clean things, and is never approvable.
#[test]
fn a_tainted_attempts_proposal_is_tainted_origin_whatever_it_cites() {
    let r = rig();
    let (clean_run, _) = r.run();
    let a = r.begin(Taint::Tainted);
    assert_eq!(r.attempt_taint(&a), Taint::Tainted);
    let p = r.propose(&a, &[("run", &clean_run)]);
    assert_eq!(p.class, ProposalClass::TaintedOrigin);
    assert_eq!(p.sources.len(), 1);
    assert_eq!(p.sources[0].kind, SourceKind::Run);
    assert_eq!(p.sources[0].id, clean_run);
    assert_eq!(p.sources[0].taint, Taint::Clean);
    let item = r.reader().inbox_item(&p.item_id).unwrap().unwrap();
    assert_eq!(item.taint, Taint::Tainted);
    assert!(r.reader().approvable_proposals().unwrap().is_empty());
    let raised = r.entries("proposal.raised");
    assert_eq!(raised[0]["args"]["class"], "tainted_origin");
}

/// Matrix row "Clean, tainted citations": the class is the attempt's, not
/// its citations'; the source keeps the row's taint.
#[test]
fn a_clean_attempt_citing_a_tainted_row_is_ordinary_and_records_the_rows_taint() {
    let r = rig();
    let row = r.tainted_row();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[("row", &row)]);
    assert_eq!(p.class, ProposalClass::Ordinary);
    assert_eq!(p.sources.len(), 1);
    assert_eq!(p.sources[0].kind, SourceKind::Row);
    assert_eq!(p.sources[0].id, row);
    assert_eq!(p.sources[0].taint, Taint::Tainted);
}

/// An unknown source id is refused, nothing written.
#[test]
fn an_unknown_source_is_refused() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let call = r.issue(&a, 1, Taint::Clean);
    for (kind, id) in [
        ("row", Uuid::now_v7().to_string()),
        ("run", Uuid::now_v7().to_string()),
        ("document", "no-such-document".to_string()),
    ] {
        let before = r.state();
        let words = r
            .raise_as(a.actor(), &a, &call, 1, args(&[(kind, &id)]))
            .expect_err("an unknown source")
            .to_string();
        assert!(!words.trim().is_empty());
        assert_eq!(r.state(), before, "{kind}");
    }
}

/// Matrix row "Class fixed": the attempt's later taint, an UPDATE of any
/// column and a DELETE change nothing.
#[test]
fn a_proposals_class_and_columns_never_change() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[]);
    // A later tainted call raises the attempt's taint after the Proposal.
    r.issue(&a, 2, Taint::Tainted);
    assert_eq!(r.attempt_taint(&a), Taint::Tainted);
    let again = r.reader().proposal(&p.id).unwrap().unwrap();
    assert_eq!(again, p, "nothing changed");
    assert_eq!(again.class, ProposalClass::Ordinary);

    let c = Connection::open(&r.db).unwrap();
    for sql in [
        "UPDATE proposals SET class = 'tainted_origin' WHERE id = ?1",
        "UPDATE proposals SET class = 'ordinary' WHERE id = ?1",
        "UPDATE proposals SET privilege_widening = 0 WHERE id = ?1",
        "UPDATE proposals SET patches_json = '[]' WHERE id = ?1",
        "UPDATE proposals SET summary = 'x' WHERE id = ?1",
        "UPDATE proposals SET sources_json = '[]' WHERE id = ?1",
        "UPDATE proposals SET snapshot_hash = 'x' WHERE id = ?1",
        "DELETE FROM proposals WHERE id = ?1",
    ] {
        assert!(c.execute(sql, params![p.id]).is_err(), "aborted: {sql}");
    }
    assert!(
        c.execute(
            "INSERT INTO proposals (id, item_id, run_id, step_run_id, call_seq, created_by, class, \
             patches_json, summary, privilege_widening, sources_json, snapshot_hash, created_at) \
             VALUES ('x', 'y', ?1, ?2, 9, '{}', 'clean', '[]', 's', 1, '[]', 'h', '2026-12-15T00:00:00.000Z')",
            params![a.run, a.id],
        )
        .is_err(),
        "a class outside the two is refused by the CHECK"
    );
    drop(c);
    assert_eq!(r.reader().proposal(&p.id).unwrap().unwrap(), p);
}

/// Matrix row "Class fixed: later the source row's taint rises" (review
/// fix): a clean attempt cites a clean row; the row's taint then rises
/// through a seat's tainted write; the Proposal's class and its recorded
/// source taint stay as they were.
#[test]
fn a_cited_rows_later_taint_changes_nothing_in_the_proposal() {
    let r = rig();
    let w = r.begin_writer();
    let row_id = Uuid::now_v7();
    r.write_row(
        &w,
        1,
        Taint::Clean,
        RowOp::Insert {
            row_id,
            data_json: r#"{"title":"x"}"#.into(),
        },
    );
    let row = row_id.to_string();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[("row", &row)]);
    assert_eq!(p.class, ProposalClass::Ordinary);
    assert_eq!(p.sources[0].taint, Taint::Clean);

    r.write_row(
        &w,
        2,
        Taint::Tainted,
        RowOp::Update {
            row_id,
            expected_version: 1,
            patch_json: r#"{"title":"y"}"#.into(),
        },
    );
    let risen: i64 = Connection::open(&r.db)
        .unwrap()
        .query_row(
            "SELECT taint FROM table_rows WHERE row_id = ?1",
            params![row],
            |x| x.get(0),
        )
        .unwrap();
    assert_eq!(risen, 1, "the row's taint rose");
    let again = r.reader().proposal(&p.id).unwrap().unwrap();
    assert_eq!(again, p);
    assert_eq!(again.class, ProposalClass::Ordinary);
    assert_eq!(again.sources[0].taint, Taint::Clean);
}

/// Matrix row "second call": one Proposal per attempt.
#[test]
fn a_second_proposal_in_the_attempt_is_refused() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    r.propose(&a, &[]);
    let call = r.issue(&a, 2, Taint::Clean);
    let before = r.state();
    let words = r
        .raise_as(a.actor(), &a, &call, 2, args(&[]))
        .expect_err("one Proposal per attempt")
        .to_string();
    assert!(!words.trim().is_empty());
    assert_eq!(r.state(), before);
}

/// Matrix row "Non-seat create": System, Human, Assistant, Import, another
/// seat, a seat of another step, and the seat of a finished attempt.
#[test]
fn only_the_running_attempts_own_seat_raises_one() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let call = r.issue(&a, 1, Taint::Clean);
    let other = Uuid::now_v7();
    for actor in [
        engine(),
        Actor::Human {
            person: "owner".into(),
            hat: REVIEWER_HAT.into(),
        },
        Actor::Assistant { proposal: other },
        Actor::Import {
            source: "an import".into(),
        },
        Actor::Seat {
            seat: "seat-other".into(),
            run: a.uuid,
            step: a.key.clone(),
        },
        Actor::Seat {
            seat: SEAT.into(),
            run: a.uuid,
            step: "other".into(),
        },
        Actor::Seat {
            seat: SEAT.into(),
            run: other,
            step: a.key.clone(),
        },
    ] {
        let before = r.state();
        assert!(
            r.raise_as(actor.clone(), &a, &call, 1, args(&[])).is_err(),
            "{actor:?}"
        );
        assert_eq!(r.state(), before, "{actor:?}");
    }

    // The attempt finishes: its own seat no longer raises one.
    r.exec(WriteCommand::FinishStep {
        step_run_id: a.id.clone(),
        status: "succeeded".into(),
        output: Some("done".into()),
    })
    .unwrap();
    let before = r.state();
    assert!(r.raise_as(a.actor(), &a, &call, 1, args(&[])).is_err());
    assert_eq!(r.state(), before);
}

/// Matrix rows "Dismiss" and "Apply refused" (store half): the generic
/// resolve dismisses (Human only) and refuses Apply in words.
#[test]
fn a_person_dismisses_and_the_generic_resolve_refuses_apply() {
    assert_eq!(Decision::Apply.as_str(), "apply");
    assert_eq!(Decision::parse("apply"), Some(Decision::Apply));
    assert_eq!(
        Decision::allowed_for(InboxKind::Proposal),
        &[Decision::Apply, Decision::Dismiss]
    );
    let r = rig();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[]);
    let before = r.state();
    let words = r
        .store
        .writer()
        .resolve_inbox_item(owner(), &p.item_id, Decision::Apply, None)
        .expect_err("apply carries its History")
        .to_string();
    assert!(!words.trim().is_empty());
    assert_eq!(r.state(), before);

    r.store
        .writer()
        .resolve_inbox_item(owner(), &p.item_id, Decision::Dismiss, None)
        .expect("a person dismisses");
    let item = r.reader().inbox_item(&p.item_id).unwrap().unwrap();
    assert_eq!(item.status, "resolved");
    assert_eq!(item.decision, Some(Decision::Dismiss));
    assert!(matches!(item.resolver(), Some(Actor::Human { .. })));
    assert!(r.reader().approvable_proposals().unwrap().is_empty());
    assert_eq!(r.reader().proposal(&p.id).unwrap().unwrap(), p);
}

/// Matrix row "Mark applied (store)": an ordinary open item is marked
/// applied by a person with its History ids audited.
#[test]
fn a_person_marks_an_ordinary_proposal_applied() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[]);
    // Review fix: the History ids must be entries this store recorded, and
    // there is at least one; each refusal writes nothing.
    for (what, ids) in [
        ("no History id", vec![]),
        ("an id History does not hold", vec![new_id()]),
    ] {
        let before = r.state();
        let words = r
            .store
            .writer()
            .mark_proposal_applied(owner(), &p.item_id, ids)
            .expect_err(what)
            .to_string();
        assert!(!words.trim().is_empty(), "{what}");
        assert_eq!(r.state(), before, "{what}");
    }
    let history = vec![r.history_entry(1), r.history_entry(2)];
    r.store
        .writer()
        .mark_proposal_applied(owner(), &p.item_id, history.clone())
        .expect("an ordinary open Proposal");
    let item = r.reader().inbox_item(&p.item_id).unwrap().unwrap();
    assert_eq!(item.status, "resolved");
    assert_eq!(item.decision, Some(Decision::Apply));
    assert!(matches!(item.resolver(), Some(Actor::Human { .. })));
    let all = serde_json::to_string(&r.audit()).unwrap();
    for h in &history {
        assert!(all.contains(h.as_str()), "history id {h} audited");
    }
    // A closed item is refused.
    let before = r.state();
    assert!(
        r.store
            .writer()
            .mark_proposal_applied(owner(), &p.item_id, vec![history[0].clone()])
            .is_err()
    );
    assert_eq!(r.state(), before);
}

/// Matrix row "Apply refused": `mark_proposal_applied` refuses a
/// tainted-origin Proposal in words naming why and the own edit; and a
/// dismissed item.
#[test]
fn mark_applied_refuses_tainted_origin_and_closed_items() {
    let r = rig();
    let a = r.begin(Taint::Tainted);
    let p = r.propose(&a, &[]);
    let before = r.state();
    let words = r
        .store
        .writer()
        .mark_proposal_applied(owner(), &p.item_id, vec![new_id()])
        .expect_err("a tainted-origin Proposal is never applied")
        .to_string();
    assert!(words.contains("untrusted"), "{words}");
    assert!(words.contains("Start my own edit from this"), "{words}");
    assert_eq!(r.state(), before);

    let b = r.begin(Taint::Clean);
    let q = r.propose_in_new_run(&b);
    r.store
        .writer()
        .resolve_inbox_item(owner(), &q.item_id, Decision::Dismiss, None)
        .unwrap();
    let before = r.state();
    assert!(
        r.store
            .writer()
            .mark_proposal_applied(owner(), &q.item_id, vec![new_id()])
            .is_err(),
        "a dismissed item"
    );
    assert_eq!(r.state(), before);
}

impl Rig {
    /// Records one config History entry through the store's adapter (as
    /// the config writer does): its id.
    fn history_entry(&self, n: u32) -> String {
        use am_domain::{ConfigHistory, HistoryKind, NewIntent};
        use sha2::{Digest, Sha256};
        let sha = |b: &[u8]| hex::encode(Sha256::digest(b));
        let file = "seats/a-seat.yaml";
        let before = format!("name: A{n}\n").into_bytes();
        let after = format!("name: B{n}\n").into_bytes();
        let history = am_store::StoreConfigHistory::new(&self.store).unwrap();
        let person: Actor = owner().into();
        let id = history
            .begin_intent(
                person.clone(),
                NewIntent {
                    file: file.into(),
                    kind: HistoryKind::Edit,
                    ref_entry: None,
                    before_sha256: sha(&before),
                    after_sha256: sha(&after),
                    diff: format!("--- a/{file}\n+++ b/{file}\n"),
                    before,
                    after,
                    audit: Vec::new(),
                },
            )
            .unwrap();
        history.commit_entry(person, id).unwrap().id
    }

    /// A writing attempt of a new run, granted the table [`TABLE`], whose
    /// call `seq` (reserved with `taint`) is an issued `table_write`.
    fn write_row(&self, a: &Attempt, seq: i64, taint: Taint, op: RowOp) {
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
        let call = new_id();
        self.exec(WriteCommand::RecordToolCall {
            tool_call_id: call.clone(),
            step_run_id: a.id.clone(),
            call_seq: seq,
            tool: "table_write".into(),
            status: "issued".into(),
        })
        .unwrap();
        self.store
            .writer()
            .apply_row_write(
                a.actor(),
                RowWrite {
                    tool_call_id: call,
                    step_run_id: a.id.clone(),
                    call_seq: seq,
                    table_id: TABLE.into(),
                    op,
                    taint,
                },
            )
            .unwrap();
    }

    /// Starts `propose` of a new run as a clean attempt that writes
    /// [`TABLE`].
    fn begin_writer(&self) -> Attempt {
        let (run, uuid) = self.run();
        let row = self.latest(&run, "propose");
        self.exec(WriteCommand::StartAttempt {
            step_run_id: row.id.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: SEAT.into(),
                table: Some(TABLE.into()),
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

    fn propose_in_new_run(&self, a: &Attempt) -> ProposalRow {
        self.propose(a, &[])
    }
}

/// `mark_proposal_applied` takes a person by type.
#[test]
fn mark_applied_has_a_compile_fail_doctest() {
    let src = include_str!("../src/lib.rs");
    let at = src
        .find("pub fn mark_proposal_applied")
        .expect("Writer::mark_proposal_applied exists");
    let before = &src[..at];
    let doc_start = before.rfind("\n\n").unwrap_or(0);
    assert!(
        before[doc_start..].contains("compile_fail"),
        "a compile_fail doctest above mark_proposal_applied"
    );
}
