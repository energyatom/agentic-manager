//! Epic 3 story 16b at the store: the owner's document hold (owner,
//! 2026-12-03, verbatim: "hold a reviewed document step. Its version is
//! saved as "awaiting review", shown to the reviewer, never current, never
//! handed off or read by later steps until approved. On approve it becomes
//! current and raises its Draft. On return or fail it stays in history
//! marked as such, never deleted."; AD-8 and AD-29 "Held versions" as
//! amended by #81).
//!
//! - A document attempt whose pinned hand-off carries a review ends its
//!   success command `waiting_review` (never `succeeded`), its version is
//!   saved `awaiting_review`, and no Draft is raised.
//! - An awaiting version is never current (`latest_document_version`, a
//!   run's version, the Markdown reader `document_version_text`), never
//!   handed off; the reviewer reads it only through the delivery-keyed
//!   reader `delivered_document_text`.
//! - Approve (an AI `CommitReview`, a person's resolve and apply) marks it
//!   `approved`, succeeds the producer and raises its one Draft, in the
//!   verdict's transaction. Return marks it `returned`; reject, timeout,
//!   past `max_returns` and an infrastructure failure mark it `failed`. The
//!   row stays.
//! - Triggers: no version is deleted; its review state moves one way
//!   (`awaiting_review` → `approved | returned | failed`, nothing else).
//! - Migration 0023 re-creates `document_versions_name_their_attempt` and
//!   `step_runs_versioned_output_fixed` with the `waiting_review`
//!   exemption, and (because 0012's `document_versions_no_update` refuses
//!   every UPDATE, so the review column could never move) narrows that
//!   one guard to the new column; every other trigger stays byte for byte
//!   and no table is rebuilt.
//!
//! The API pinned here (tester, 2026-12-03; the coder builds to it):
//!
//! ```text
//! SCHEMA_VERSION == 23                                  // migration 0023
//! document_versions.review TEXT NOT NULL DEFAULT 'unreviewed'
//!   CHECK (review IN ('unreviewed','awaiting_review','approved','returned','failed'))
//! DocumentVersionRecord { .., review: String }          // the same five words
//! Reader::latest_document_version(doc) -> Option<i64>   // newest *current* (unreviewed | approved)
//! Reader::run_document_version(run, doc) -> Option<DocumentVersionRecord>   // new
//! Reader::document_version_text(id) -> None unless the version is unreviewed | approved
//! Reader::delivered_document_text(delivery)             // the reviewer's one read
//! Reader::document_versions(doc), document_version_of(step_run)   // history: every state
//! ```
//!
//! Generic ids only (`team-left`, `flow-one`, ...): no department
//! vocabulary. Written before migration 0023 (tester, 2026-12-03).
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use am_domain::{Actor, Decision, HumanActor, InboxKind, REVIEWER_HAT, RuntimeLayout, Taint};
use am_store::{
    AttemptWrites, CallPurpose, CallSettlement, DeliveryRow, DocumentVersionRecord, HandOffPayload,
    InboxItemRow, NewHandOff, NewInboxItem, NewReview, Reader, ReviewOutcome, SCHEMA_VERSION,
    StepInput, StepRow, Store, StoreError, TryKind, WriteCommand, new_id,
};
use rusqlite::{Connection, OpenFlags, params};
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
/// The schema version before migration 0023.
const BEFORE_HOLD: i64 = 22;

const TEAM_LEFT: &str = "team-left";
const TEAM_RIGHT: &str = "team-right";
const SEAT: &str = "seat-sender";
const REVIEWER: &str = "seat-reviewer";
const PERSON: &str = "seat-person";
/// The one document of these tests (a generic config id).
const DOC: &str = "doc-one";
const CANARY: &str = "canary-3-16b-hold-7d2a";
const TEN_MINUTES: i64 = 600_000;

/// The two triggers 0023 re-creates with the `waiting_review` exemption,
/// and the append-only guard it narrows to the review column.
const RECREATED: [&str; 2] = [
    "document_versions_name_their_attempt",
    "step_runs_versioned_output_fixed",
];
const NARROWED: &str = "document_versions_no_update";

const STATES: [&str; 5] = [
    "unreviewed",
    "awaiting_review",
    "approved",
    "returned",
    "failed",
];

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

fn reviewer_hat() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

fn refused(result: Result<(), StoreError>, what: &str) -> String {
    match result {
        Err(e) => e.to_string(),
        Ok(()) => panic!("{what}: refused, but it was written"),
    }
}

fn aborted_with(result: rusqlite::Result<usize>, what: &str) -> String {
    match result {
        Ok(n) => panic!("{what}: must abort, changed {n} row(s)"),
        Err(e) => {
            let words = e.to_string();
            assert!(
                !words.contains("no such column") && !words.contains("no such table"),
                "{what}: the schema has the column: {words}"
            );
            words
        }
    }
}

fn plus_ms(text: &str, ms: i64) -> String {
    let t = text
        .parse::<jiff::Timestamp>()
        .unwrap()
        .checked_add(jiff::SignedDuration::from_millis(ms))
        .unwrap();
    format!("{t:.3}")
}

fn ai_review(max_returns: u32) -> NewReview {
    NewReview {
        seat: REVIEWER.into(),
        team: TEAM_RIGHT.into(),
        person: false,
        max_returns,
        timeout_ms: Some(TEN_MINUTES),
    }
}

fn person_review(max_returns: u32) -> NewReview {
    NewReview {
        seat: PERSON.into(),
        team: TEAM_RIGHT.into(),
        person: true,
        max_returns,
        timeout_ms: Some(TEN_MINUTES),
    }
}

fn doc_payload() -> HandOffPayload {
    HandOffPayload::Document {
        document_id: DOC.into(),
        team: TEAM_LEFT.into(),
    }
}

/// `produce` hands its version into the step `check` of `workflow`.
fn into_check(workflow: &str, review: Option<NewReview>) -> NewHandOff {
    NewHandOff {
        from_step: "produce".into(),
        from_team: TEAM_LEFT.into(),
        to_teams: vec![TEAM_RIGHT.into()],
        to_workflow: workflow.into(),
        to_step: Some("check".into()),
        payload: doc_payload(),
        review,
    }
}

/// `produce` hands its version into the workflow `to`.
fn into_workflow(to: &str, review: Option<NewReview>) -> NewHandOff {
    NewHandOff {
        from_step: "produce".into(),
        from_team: TEAM_LEFT.into(),
        to_teams: vec![TEAM_RIGHT.into()],
        to_workflow: to.into(),
        to_step: None,
        payload: doc_payload(),
        review,
    }
}

fn handoff_input(label: &str, taint: Taint) -> StepInput {
    StepInput {
        kind: "handoff".into(),
        from_step_run: None,
        from_item: None,
        from_row: None,
        label: label.into(),
        taint,
    }
}

fn failure(step: &str) -> NewInboxItem {
    NewInboxItem {
        id: new_id(),
        kind: InboxKind::Failure,
        payload: Some(step.into()),
        taint: Taint::Clean,
        title: "A reviewed hand-off stopped".into(),
        body: "Step `produce` did not pass its review.".into(),
        max_returns: None,
    }
}

fn draft(step: &str) -> NewInboxItem {
    NewInboxItem {
        id: new_id(),
        kind: InboxKind::Draft,
        payload: Some(step.into()),
        taint: Taint::Clean,
        title: format!("Draft: {DOC}"),
        body: "A step wrote a version. Drafts only.".into(),
        max_returns: None,
    }
}

fn markdown(n: &str) -> String {
    format!("# Version of {n}\n\n{CANARY}\n")
}

// ------------------------------------------------------------ the rig

struct Rig {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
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

/// A document attempt that finished: its run, the attempt, its version and
/// (when it hands off) its delivery.
#[derive(Debug, Clone)]
struct Made {
    run: String,
    producer: String,
    version: String,
    delivery: Option<DeliveryRow>,
}

impl Made {
    fn delivery(&self) -> &DeliveryRow {
        self.delivery.as_ref().expect("a hand-off")
    }
}

impl Rig {
    fn reader(&self) -> Reader {
        self.store.reader().unwrap()
    }

    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
    }

    fn raw(&self) -> Connection {
        Connection::open(&self.db).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    }

    fn create(&self, workflow: &str, steps: &[&str], hand_offs: Vec<NewHandOff>) -> String {
        let run = Uuid::now_v7().to_string();
        self.exec(WriteCommand::CreateRun {
            run_id: run.clone(),
            workflow: workflow.into(),
            origin: "manual".into(),
            steps: steps.iter().map(|s| s.to_string()).collect(),
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs,
        })
        .unwrap_or_else(|e| panic!("create {workflow}: {e}"));
        run
    }

    fn latest(&self, run: &str, key: &str) -> StepRow {
        self.reader()
            .steps(run)
            .unwrap()
            .into_iter()
            .filter(|s| s.step_key == key && s.branch_key.is_none())
            .max_by_key(|s| s.attempt)
            .unwrap_or_else(|| panic!("no step {key} in {run}"))
    }

    fn step(&self, id: &str) -> StepRow {
        let reader = self.reader();
        reader
            .runs()
            .unwrap()
            .into_iter()
            .flat_map(|run| reader.steps(&run.id).unwrap())
            .find(|s| s.id == id)
            .unwrap_or_else(|| panic!("no step run {id}"))
    }

    fn reserve(&self, step: &str, team: &str) -> String {
        let call = new_id();
        let seq = self.reader().calls_for_step(step).unwrap().len() as i64 + 1;
        self.exec(WriteCommand::ReserveCall {
            step_run_id: step.into(),
            call_id: call.clone(),
            call_seq: seq,
            price: am_domain::money::CallPrice::local(),
            rate: am_domain::money::Rate::none("EUR"),
            counted_input_tokens: 0,
            max_output_tokens: 0,
            week: "2026-11-30".into(),
            team: team.into(),
            taint: Taint::Clean,
            purpose: CallPurpose::Turn,
            prompt: vec![],
            account: "test-account".into(),
            model: "test-model".into(),
            turn: seq,
            try_kind: TryKind::First,
            window: None,
            caps: am_store::CallCaps::none("2026-11".to_string()),
        })
        .unwrap();
        call
    }

    /// The version number the next version of [`DOC`] takes (every
    /// version counts, held ones too).
    fn next_number(&self) -> i64 {
        self.count(&format!(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM document_versions WHERE document_id = '{DOC}'"
        ))
    }

    /// Starts the latest `produce` attempt of `run` as a document writer
    /// and finishes it with its version (and the Draft the command
    /// carries).
    fn produce(&self, run: &str, text: &str) -> Result<(String, String), StoreError> {
        let id = self.latest(run, "produce").id;
        self.exec(WriteCommand::StartAttempt {
            step_run_id: id.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: SEAT.into(),
                table: None,
                document: Some(DOC.into()),
            },
            started_at: am_store::now(),
        })?;
        let call = self.reserve(&id, TEAM_LEFT);
        let version = new_id();
        self.exec(WriteCommand::SettleAndFinishDocumentStep {
            call_id: call,
            usage: None,
            step_run_id: id.clone(),
            output: text.into(),
            version_id: version.clone(),
            document_id: DOC.into(),
            expected_version: self.next_number(),
            item: draft(&id),
        })?;
        Ok((id, version))
    }

    fn delivery_of(&self, run: &str, step: &str) -> Option<DeliveryRow> {
        let found: Vec<DeliveryRow> = self
            .reader()
            .deliveries_of_run(run)
            .unwrap()
            .into_iter()
            .filter(|d| d.from_step_run == step)
            .collect();
        assert!(found.len() <= 1, "{found:#?}");
        found.into_iter().next()
    }

    fn delivery(&self, id: &str) -> DeliveryRow {
        self.reader().delivery(id).unwrap().unwrap()
    }

    /// A run of `workflow` whose `produce` versions [`DOC`] with no review.
    fn unreviewed(&self, workflow: &str) -> Made {
        let run = self.create(workflow, &["produce"], vec![]);
        let (producer, version) = self
            .produce(&run, &markdown(workflow))
            .unwrap_or_else(|e| panic!("produce {workflow}: {e}"));
        Made {
            run,
            producer,
            version,
            delivery: None,
        }
    }

    /// A run of `workflow` (`produce`, `check`) whose `produce` versions
    /// [`DOC`] and hands it into `check` under `review`.
    fn held(&self, workflow: &str, review: NewReview) -> Made {
        let run = self.create(
            workflow,
            &["produce", "check"],
            vec![into_check(workflow, Some(review))],
        );
        let (producer, version) = self
            .produce(&run, &markdown(workflow))
            .unwrap_or_else(|e| panic!("produce {workflow}: {e}"));
        let delivery = self.delivery_of(&run, &producer);
        Made {
            run,
            producer,
            version,
            delivery,
        }
    }

    /// As [`Rig::held`], into the workflow `to`.
    fn held_into_workflow(&self, to: &str, review: NewReview) -> Made {
        let run = self.create(
            &format!("{to}-sender"),
            &["produce", "tail"],
            vec![into_workflow(to, Some(review))],
        );
        let (producer, version) = self
            .produce(&run, &markdown(to))
            .unwrap_or_else(|e| panic!("produce {to}: {e}"));
        let delivery = self.delivery_of(&run, &producer);
        Made {
            run,
            producer,
            version,
            delivery,
        }
    }

    /// The producer's next attempt after a return, run again (held again).
    fn rerun(&self, made: &Made, text: &str) -> Made {
        let next = self.latest(&made.run, "produce");
        assert_eq!(next.status, "queued", "{next:#?}");
        let (producer, version) = self
            .produce(&made.run, text)
            .unwrap_or_else(|e| panic!("attempt {}: {e}", next.attempt));
        let delivery = self.delivery_of(&made.run, &producer);
        Made {
            run: made.run.clone(),
            producer,
            version,
            delivery,
        }
    }

    /// The AI review of `made` queued and started reading its held delivery.
    fn review(&self, made: &Made) -> String {
        let id = new_id();
        self.exec(WriteCommand::StartReview {
            producer_step_run_id: made.producer.clone(),
            review_step_run_id: id.clone(),
        })
        .unwrap_or_else(|e| panic!("StartReview: {e}"));
        let d = self.delivery(&made.delivery().id);
        self.exec(WriteCommand::StartAttempt {
            step_run_id: id.clone(),
            inputs: vec![handoff_input(&d.label, d.taint)],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: REVIEWER.into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        })
        .unwrap_or_else(|e| panic!("start the review attempt: {e}"));
        id
    }

    fn commit(
        &self,
        review: &str,
        call: &str,
        outcome: ReviewOutcome,
        item: Option<NewInboxItem>,
    ) -> Result<(), StoreError> {
        self.exec(WriteCommand::CommitReview {
            review_step_run_id: review.into(),
            settle: Some(CallSettlement {
                call_id: call.into(),
                usage: None,
            }),
            output: Some("{\"verdict\":\"...\"}".into()),
            outcome,
            item,
        })
    }

    /// An AI verdict on `made`: review, one call, commit.
    fn verdict(&self, made: &Made, outcome: ReviewOutcome, item: Option<NewInboxItem>) {
        let review = self.review(made);
        let call = self.reserve(&review, TEAM_RIGHT);
        self.commit(&review, &call, outcome, item)
            .unwrap_or_else(|e| panic!("CommitReview: {e}"));
    }

    /// A person's Review item on `made`: its id.
    fn raise_item(&self, made: &Made, max_returns: u32) -> String {
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Review,
            payload: Some(made.producer.clone()),
            taint: made.delivery().taint,
            title: "Review the hand-off of step produce".into(),
            body: "Step `produce` hands its document on after your review.".into(),
            max_returns: Some(max_returns),
        };
        let id = item.id.clone();
        self.exec(WriteCommand::RaiseReviewItem {
            producer_step_run_id: made.producer.clone(),
            item,
        })
        .unwrap_or_else(|e| panic!("RaiseReviewItem: {e}"));
        id
    }

    /// A person's decision on `made`, resolved and applied.
    fn person(&self, made: &Made, decision: Decision, note: Option<&str>) {
        let item = self.raise_item(made, 2);
        self.store
            .writer()
            .resolve_inbox_item(reviewer_hat(), &item, decision, note.map(Into::into))
            .unwrap_or_else(|e| panic!("resolve {decision:?}: {e}"));
        self.exec(WriteCommand::ApplyResolution {
            item_id: item,
            past_max: None,
        })
        .unwrap_or_else(|e| panic!("apply {decision:?}: {e}"));
    }

    fn version(&self, id: &str) -> DocumentVersionRecord {
        self.reader()
            .document_versions(DOC)
            .unwrap()
            .into_iter()
            .find(|v| v.id == id)
            .unwrap_or_else(|| panic!("version {id} is in the history"))
    }

    fn review_of(&self, id: &str) -> String {
        self.version(id).review
    }

    fn items(&self, run: &str) -> Vec<InboxItemRow> {
        self.reader().inbox_items(run).unwrap()
    }

    fn drafts(&self, run: &str) -> Vec<InboxItemRow> {
        self.items(run)
            .into_iter()
            .filter(|i| i.kind == InboxKind::Draft)
            .collect()
    }

    fn current(&self) -> Option<i64> {
        self.reader().latest_document_version(DOC).unwrap()
    }

    fn text(&self, version: &str) -> Option<String> {
        self.reader().document_version_text(version).unwrap()
    }

    fn run_version(&self, run: &str) -> Option<DocumentVersionRecord> {
        self.reader().run_document_version(run, DOC).unwrap()
    }

    fn versions_count(&self) -> i64 {
        self.count("SELECT COUNT(*) FROM document_versions")
    }
}

/// The held state of `made` before any verdict: producer waiting, version
/// awaiting, no Draft, not current, unreadable by any document reader.
fn assert_held(r: &Rig, made: &Made, what: &str) {
    assert_eq!(
        r.step(&made.producer).status,
        "waiting_review",
        "{what}: the producer waits for its review, never `succeeded`"
    );
    assert_eq!(r.review_of(&made.version), "awaiting_review", "{what}");
    assert!(
        r.drafts(&made.run).is_empty(),
        "{what}: no Draft before approve: {:#?}",
        r.items(&made.run)
    );
    assert_eq!(r.text(&made.version), None, "{what}: no document read");
    assert_eq!(
        r.run_version(&made.run),
        None,
        "{what}: not the run's version"
    );
}

// ------------------------------------------------------------ the hold

/// The success command of a reviewed document attempt ends it
/// `waiting_review`, never `succeeded`; its version is saved
/// `awaiting_review`; the Draft the command carries is not raised; the
/// delivery is held. An unreviewed document attempt still succeeds with an
/// `unreviewed` version and its Draft.
#[test]
fn a_reviewed_document_producer_waits_in_waiting_review() {
    let r = rig();
    let plain = r.unreviewed("flow-plain");
    assert_eq!(r.step(&plain.producer).status, "succeeded");
    assert_eq!(r.review_of(&plain.version), "unreviewed");
    assert_eq!(
        r.drafts(&plain.run).len(),
        1,
        "an unreviewed version raises its Draft"
    );

    for (what, made) in [
        ("an AI review", r.held("flow-ai", ai_review(2))),
        ("a person's review", r.held("flow-person", person_review(2))),
        (
            "into a workflow",
            r.held_into_workflow("flow-into", ai_review(2)),
        ),
    ] {
        assert_held(&r, &made, what);
        let s = r.step(&made.producer);
        assert!(s.output.is_some(), "{what}: the output is stored");
        assert!(
            r.reader()
                .calls_for_step(&made.producer)
                .unwrap()
                .iter()
                .all(|c| c.settled),
            "{what}: the call is settled"
        );
        let d = made.delivery();
        assert_eq!(d.review.as_deref(), Some("held"), "{what}");
        assert_eq!(d.status, "pending", "{what}");
        assert_eq!(
            d.payload_document_version.as_deref(),
            Some(made.version.as_str()),
            "{what}: the delivery names the held version"
        );
        let of = r
            .reader()
            .document_version_of(&made.producer)
            .unwrap()
            .expect("the history names the attempt's version");
        assert_eq!(of.review, "awaiting_review", "{what}");
        assert_eq!(
            r.reader().run(&made.run).unwrap().unwrap().status,
            "running",
            "{what}: the run waits"
        );
    }
}

/// An awaiting version is never current: `latest_document_version` skips
/// it, the run has no version, and the Markdown reader returns nothing;
/// the history lists it with its state. A run's version is its latest
/// approved or unreviewed one.
#[test]
fn an_awaiting_version_is_not_current() {
    let r = rig();
    let first = r.unreviewed("flow-first");
    assert_eq!(r.current(), Some(1));
    assert_eq!(
        r.run_version(&first.run).map(|v| v.id),
        Some(first.version.clone())
    );
    assert_eq!(r.text(&first.version), Some(markdown("flow-first")));

    let held = r.held("flow-held", ai_review(2));
    assert_eq!(
        r.version(&held.version).version,
        2,
        "numbered after every version"
    );
    assert_eq!(
        r.current(),
        Some(1),
        "version 2 awaits: version 1 stays current"
    );
    assert_eq!(
        r.run_version(&held.run),
        None,
        "the held run has no version yet"
    );
    assert_eq!(r.text(&held.version), None);
    assert_eq!(
        r.run_version(&first.run).map(|v| v.id),
        Some(first.version.clone()),
        "the other run's version is unchanged"
    );
    let history: Vec<(i64, String)> = r
        .reader()
        .document_versions(DOC)
        .unwrap()
        .into_iter()
        .map(|v| (v.version, v.review))
        .collect();
    assert_eq!(
        history,
        vec![(1, "unreviewed".into()), (2, "awaiting_review".into())],
        "the history lists every version with its state"
    );

    // A return: version 2 returned; attempt 2 writes version 3, held.
    r.verdict(
        &held,
        ReviewOutcome::Return {
            note: "redo it".into(),
            branch: None,
        },
        None,
    );
    let again = r.rerun(&held, &markdown("flow-held again"));
    assert_eq!(r.version(&again.version).version, 3);
    assert_eq!(r.current(), Some(1));
    assert_eq!(
        r.run_version(&held.run),
        None,
        "returned and awaiting: none current"
    );

    // Approve: version 3 is the run's version and current.
    r.verdict(&again, ReviewOutcome::Approve { note: None }, None);
    assert_eq!(r.current(), Some(3));
    let v = r.run_version(&held.run).expect("the approved version");
    assert_eq!(v.id, again.version);
    assert_eq!(v.review, "approved");
    assert_eq!(r.text(&again.version), Some(markdown("flow-held again")));
    assert_eq!(
        r.text(&held.version),
        None,
        "a returned version is never read"
    );
}

/// An awaiting version is never handed off: its delivery stays held; a
/// receiving step reading it is refused, `pending_hand_offs` leaves it
/// out and `DeliverHandOff` starts nothing. Only the delivery-keyed reader
/// (the reviewer's) returns its text. After a return it is never handed
/// off either.
#[test]
fn an_awaiting_version_is_not_handed_off() {
    let r = rig();
    let held = r.held("flow-one", ai_review(2));
    let d = held.delivery().clone();
    let check = r.latest(&held.run, "check").id;
    refused(
        r.exec(WriteCommand::StartAttempt {
            step_run_id: check.clone(),
            inputs: vec![handoff_input(&d.label, Taint::Tainted)],
            taint: Taint::Tainted,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-receiver".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        }),
        "a receiving step reading an awaiting version",
    );
    assert_eq!(
        r.reader().delivered_document_text(&d.id).unwrap(),
        Some(markdown("flow-one")),
        "the reviewer's read, by its delivery"
    );

    let into = r.held_into_workflow("flow-two", ai_review(2));
    assert!(
        r.reader().pending_hand_offs().unwrap().is_empty(),
        "no awaiting version is pending work"
    );
    let child = Uuid::now_v7().to_string();
    let _ = r.exec(WriteCommand::DeliverHandOff {
        delivery_id: into.delivery().id.clone(),
        run_id: child.clone(),
    });
    assert!(r.reader().run(&child).unwrap().is_none(), "no run started");
    assert_eq!(
        r.delivery(&into.delivery().id).review.as_deref(),
        Some("held")
    );

    // Returned: still never handed off.
    r.verdict(
        &held,
        ReviewOutcome::Return {
            note: "redo it".into(),
            branch: None,
        },
        None,
    );
    assert_eq!(r.review_of(&held.version), "returned");
    assert_ne!(r.delivery(&d.id).status, "delivered");
    refused(
        r.exec(WriteCommand::StartAttempt {
            step_run_id: check,
            inputs: vec![handoff_input(&d.label, Taint::Tainted)],
            taint: Taint::Tainted,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-receiver".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        }),
        "a receiving step reading a returned version",
    );
}

/// Approve, AI and person alike, in the verdict's transaction: the version
/// `approved`, the producer `succeeded`, exactly one Draft on the producer
/// (taint at least the version's), current. A refused approve changes none
/// of it.
#[test]
fn approve_makes_the_version_current_and_raises_its_draft_in_one_transaction() {
    let r = rig();

    // AI: a refused approve (an item it does not take) writes nothing.
    let ai = r.held("flow-ai", ai_review(2));
    let review = r.review(&ai);
    let call = r.reserve(&review, TEAM_RIGHT);
    refused(
        r.commit(
            &review,
            &call,
            ReviewOutcome::Approve { note: None },
            Some(failure(&ai.producer)),
        ),
        "an approve carrying an item",
    );
    assert_held(&r, &ai, "after a refused approve");
    r.commit(&review, &call, ReviewOutcome::Approve { note: None }, None)
        .unwrap_or_else(|e| panic!("approve: {e}"));

    // A person.
    let person = r.held("flow-person", person_review(2));
    assert_held(&r, &person, "a person's held version");
    r.person(&person, Decision::Approve, None);

    for (what, made) in [("AI", &ai), ("person", &person)] {
        assert_eq!(r.review_of(&made.version), "approved", "{what}");
        assert_eq!(r.step(&made.producer).status, "succeeded", "{what}");
        let drafts = r.drafts(&made.run);
        assert_eq!(drafts.len(), 1, "{what}: exactly one Draft: {drafts:#?}");
        assert_eq!(
            drafts[0].payload.as_deref(),
            Some(made.producer.as_str()),
            "{what}"
        );
        assert_eq!(drafts[0].status, "open", "{what}");
        assert!(
            drafts[0].taint >= r.version(&made.version).taint,
            "{what}: the Draft carries at least the version's taint"
        );
        assert_eq!(
            r.run_version(&made.run).map(|v| v.id),
            Some(made.version.clone()),
            "{what}: the run's version"
        );
        assert_eq!(
            r.text(&made.version),
            Some(markdown(&made_name(what))),
            "{what}"
        );
        assert_eq!(
            r.delivery(&made.delivery().id).review.as_deref(),
            Some("approved")
        );
    }
    assert_eq!(
        r.current(),
        Some(r.version(&person.version).version),
        "the newest approved version is current"
    );
    // Exactly one Draft per approved version in the whole journal.
    assert_eq!(
        r.count("SELECT COUNT(*) FROM inbox_items WHERE kind = 'draft'"),
        2
    );
}

fn made_name(what: &str) -> String {
    match what {
        "AI" => "flow-ai".into(),
        _ => "flow-person".into(),
    }
}

/// Return marks the version `returned`; reject, timeout, past
/// `max_returns`, an infrastructure failure (AI) and a person's reject and
/// expiry mark it `failed`. Every row stays, no Draft is raised, nothing is
/// current or readable from it.
#[test]
fn return_and_fail_keep_the_version_in_history_marked() {
    let r = rig();
    let ret = |n: &str| ReviewOutcome::Return {
        note: n.into(),
        branch: None,
    };
    type Case = (&'static str, u32, ReviewOutcome, bool, &'static str);
    let cases: Vec<Case> = vec![
        ("return", 2, ret("redo it"), false, "returned"),
        (
            "unclear within max",
            2,
            ReviewOutcome::Unclear {
                code: "shape".into(),
            },
            false,
            "returned",
        ),
        (
            "reject",
            2,
            ReviewOutcome::Reject {
                note: "not usable".into(),
            },
            true,
            "failed",
        ),
        ("timeout", 2, ReviewOutcome::TimedOut, true, "failed"),
        (
            "infrastructure failure",
            2,
            ReviewOutcome::Failed {
                code: "no_reply".into(),
            },
            true,
            "failed",
        ),
        // Story 4.26: a return past max escalates to a person and keeps
        // the version awaiting review (`review_escalation`'s engine tests).
    ];
    for (i, (what, max, outcome, fails, state)) in cases.into_iter().enumerate() {
        let made = r.held(&format!("flow-case-{i}"), ai_review(max));
        let rows = r.versions_count();
        let item = fails.then(|| failure(&made.producer));
        r.verdict(&made, outcome, item);
        assert_eq!(r.review_of(&made.version), state, "{what}");
        assert_eq!(r.versions_count(), rows, "{what}: the row stays");
        assert!(r.drafts(&made.run).is_empty(), "{what}: no Draft");
        assert_eq!(r.text(&made.version), None, "{what}: never read");
        assert_eq!(
            r.run_version(&made.run),
            None,
            "{what}: not the run's version"
        );
        let producer = r.step(&made.producer).status;
        assert_eq!(
            producer,
            if fails { "failed" } else { "looped_back" },
            "{what}"
        );
    }
    assert_eq!(r.current(), None, "no version was ever current");

    // A person's return and reject.
    let back = r.held("flow-person-return", person_review(2));
    r.person(&back, Decision::Return, Some("redo it"));
    assert_eq!(r.review_of(&back.version), "returned");
    assert_eq!(r.step(&back.producer).status, "looped_back");
    let no = r.held("flow-person-reject", person_review(2));
    r.person(&no, Decision::Reject, Some("not usable"));
    assert_eq!(r.review_of(&no.version), "failed");
    assert_eq!(r.step(&no.producer).status, "failed");

    // A person's item expired past its due time.
    let late = r.held("flow-person-late", person_review(2));
    let item = r.raise_item(&late, 2);
    let created = r.reader().inbox_item(&item).unwrap().unwrap().created_at;
    r.exec(WriteCommand::ExpireReview {
        item_id: item,
        now: plus_ms(&created, TEN_MINUTES + 1000),
        failure: failure(&late.producer),
    })
    .unwrap_or_else(|e| panic!("ExpireReview: {e}"));
    assert_eq!(r.review_of(&late.version), "failed");
    assert_eq!(r.step(&late.producer).status, "failed");

    for made in [&back, &no, &late] {
        assert!(r.drafts(&made.run).is_empty());
        assert_eq!(r.text(&made.version), None);
    }
    // Eight: story 4.26 dropped the "return past max" case (it escalates).
    assert_eq!(r.versions_count(), 8, "every version stays in history");
}

/// Triggers: no version is ever deleted (by any state); its review state
/// moves only `awaiting_review → approved | returned | failed` (the
/// writer's paths above); `approved`, `returned`, `failed` and
/// `unreviewed` never move; an `unreviewed` version never becomes
/// `awaiting_review`; no other column changes; an unknown state is
/// refused.
#[test]
fn a_version_is_never_deleted_and_its_review_state_moves_one_way() {
    let r = rig();
    let plain = r.unreviewed("flow-plain");
    let awaiting = r.held("flow-await", ai_review(2));
    let approved = r.held("flow-approve", ai_review(2));
    r.verdict(&approved, ReviewOutcome::Approve { note: None }, None);
    let returned = r.held("flow-return", ai_review(2));
    r.verdict(
        &returned,
        ReviewOutcome::Return {
            note: "redo it".into(),
            branch: None,
        },
        None,
    );
    let failed = r.held("flow-fail", ai_review(2));
    r.verdict(
        &failed,
        ReviewOutcome::Reject {
            note: "not usable".into(),
        },
        Some(failure(&failed.producer)),
    );
    let by_state = [
        ("unreviewed", &plain),
        ("awaiting_review", &awaiting),
        ("approved", &approved),
        ("returned", &returned),
        ("failed", &failed),
    ];
    for (state, made) in by_state {
        assert_eq!(r.review_of(&made.version), state);
    }

    let c = r.raw();
    let before = r.versions_count();
    for (state, made) in by_state {
        aborted_with(
            c.execute(
                "DELETE FROM document_versions WHERE id = ?1",
                params![made.version],
            ),
            &format!("delete a {state} version"),
        );
        for other in [
            "bytes = bytes + 1",
            "taint = 1 - taint",
            "version = version + 100",
        ] {
            aborted_with(
                c.execute(
                    &format!("UPDATE document_versions SET {other} WHERE id = ?1"),
                    params![made.version],
                ),
                &format!("{other} on a {state} version"),
            );
        }
        aborted_with(
            c.execute(
                "UPDATE document_versions SET review = 'bogus' WHERE id = ?1",
                params![made.version],
            ),
            &format!("an unknown state on a {state} version"),
        );
    }
    aborted_with(
        c.execute("DELETE FROM document_versions", []),
        "delete every version",
    );

    // The settled states and `unreviewed` never move.
    for (state, made) in [
        ("unreviewed", &plain),
        ("approved", &approved),
        ("returned", &returned),
        ("failed", &failed),
    ] {
        for to in STATES.iter().filter(|s| **s != state) {
            aborted_with(
                c.execute(
                    "UPDATE document_versions SET review = ?2 WHERE id = ?1",
                    params![made.version, to],
                ),
                &format!("{state} → {to}"),
            );
        }
    }
    // An awaiting version never goes back to `unreviewed`.
    aborted_with(
        c.execute(
            "UPDATE document_versions SET review = 'unreviewed' WHERE id = ?1",
            params![awaiting.version],
        ),
        "awaiting_review → unreviewed",
    );
    drop(c);
    assert_eq!(r.versions_count(), before, "every version stays");
    for (state, made) in by_state {
        assert_eq!(r.review_of(&made.version), state, "{state} unchanged");
    }
}

/// Guard (passes before 0023 too; it must stay green after): the
/// re-created `step_runs_versioned_output_fixed` exempts only the held
/// producer's status move to a verdict's state. A held version's text (the
/// producer's output) never changes, a held producer never goes back to
/// `queued`, and once approved neither its output nor its status moves.
#[test]
fn an_awaiting_versions_output_never_changes() {
    let r = rig();
    let held = r.held("flow-one", ai_review(2));
    let c = r.raw();
    aborted_with(
        c.execute(
            "UPDATE step_runs SET output = 'changed' WHERE id = ?1",
            params![held.producer],
        ),
        "an awaiting version's output",
    );
    aborted_with(
        c.execute(
            "UPDATE step_runs SET status = 'queued' WHERE id = ?1",
            params![held.producer],
        ),
        "a held producer back to queued",
    );
    drop(c);
    r.verdict(&held, ReviewOutcome::Approve { note: None }, None);
    let c = r.raw();
    for set in ["output = 'changed'", "status = 'failed'"] {
        aborted_with(
            c.execute(
                &format!("UPDATE step_runs SET {set} WHERE id = ?1"),
                params![held.producer],
            ),
            &format!("{set} on an approved version's attempt"),
        );
    }
}

// ------------------------------------------------------------ migration 0023

fn layout(root: &Path) -> RuntimeLayout {
    RuntimeLayout::at(root.join("rt"))
}

fn user_version(conn: &Connection) -> i64 {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap()
}

/// A schema-22 database in the runtime folder holding one document
/// version, made by hand.
fn database_at_22(root: &Path) -> PathBuf {
    let rt = layout(root).dir().to_path_buf();
    std::fs::create_dir(&rt).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let path = layout(root).state_db();
    am_store::testing::database_at_version(&path, BEFORE_HOLD).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            r#"
        INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
          VALUES ('r1', 'wf', 'manual', 'running', '2026-12-01T09:00:00.000Z', '2026-12-01T09:00:00.000Z', 'h');
        INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
          VALUES ('s1', 'r1', 'a', 0, 1, 'queued', NULL, 0, '2026-12-01T09:00:00.000Z');
        UPDATE step_runs SET status = 'running', seat = 'seat-a', writes_document = '{DOC}',
          started_at = '2026-12-01T09:00:01.000Z', updated_at = '2026-12-01T09:00:01.000Z' WHERE id = 's1';
        UPDATE step_runs SET status = 'succeeded', output = '# A version',
          finished_at = '2026-12-01T09:00:04.000Z', updated_at = '2026-12-01T09:00:04.000Z' WHERE id = 's1';
        INSERT INTO document_versions (id, document_id, version, run_id, attempt, step_run_id, taint, bytes, created_at)
          VALUES ('v1', '{DOC}', 1, 'r1', 1, 's1', 0, 11, '2026-12-01T09:00:04.000Z');
        "#
        ))
        .unwrap();
    path
}

fn objects(conn: &Connection, kind: &str) -> BTreeMap<String, (Option<String>, i64)> {
    conn.prepare("SELECT name, sql, rootpage FROM sqlite_master WHERE type = ?1")
        .unwrap()
        .query_map([kind], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    conn.prepare(&format!("PRAGMA table_info({table})"))
        .unwrap()
        .query_map([], |r| r.get::<_, String>(1))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Migration 0023 (AD-7, AD-35): a version-22 database migrates after
/// AD-7's pre-migration copy. Only [`RECREATED`] (now with the
/// `waiting_review` exemption) and [`NARROWED`] change SQL; every other
/// trigger of version 22 is kept byte for byte; no table is rebuilt (root
/// pages kept) and every index keeps its SQL; `document_versions` gains
/// `review`, and the old version reads `unreviewed` and stays current.
#[test]
fn migration_0023_recreates_the_two_triggers_and_keeps_every_other() {
    let dir = tempfile::tempdir().unwrap();
    let path = database_at_22(dir.path());
    let (before_triggers, before_tables, before_indexes) = {
        let c = Connection::open(&path).unwrap();
        (
            objects(&c, "trigger"),
            objects(&c, "table"),
            objects(&c, "index"),
        )
    };
    for name in RECREATED.iter().chain([&NARROWED]) {
        assert!(before_triggers.contains_key(*name), "{name} exists at 22");
    }

    let (store, report) = am_store::open_runtime(&layout(dir.path()), "test-mac".into()).unwrap();
    let step = report
        .applied
        .iter()
        .find(|m| (m.from, m.to) == (BEFORE_HOLD, BEFORE_HOLD + 1))
        .unwrap_or_else(|| panic!("22 → 23 is applied: {report:?}"));
    let backup = step.backup.clone().expect("AD-7's pre-migration copy");
    assert!(backup.is_file(), "{}", backup.display());
    assert_eq!(
        user_version(&Connection::open(&backup).unwrap()),
        BEFORE_HOLD
    );

    let conn = Connection::open(&path).unwrap();
    assert_eq!(user_version(&conn), SCHEMA_VERSION);
    let after_triggers = objects(&conn, "trigger");
    for (name, (sql, _)) in &before_triggers {
        let now = after_triggers
            .get(name)
            .unwrap_or_else(|| panic!("trigger {name} still exists"));
        if RECREATED.contains(&name.as_str()) {
            let text = now.0.clone().unwrap_or_default();
            assert_ne!(&now.0, sql, "{name} is re-created");
            assert!(
                text.contains("waiting_review"),
                "{name} carries the waiting_review exemption: {text}"
            );
        } else if name == NARROWED {
            assert!(
                now.0
                    .as_deref()
                    .unwrap_or_default()
                    .contains("document_versions"),
                "{name} still guards document_versions"
            );
        } else {
            assert_eq!(&now.0, sql, "{name} is kept byte for byte");
        }
    }
    assert!(
        after_triggers.len() > before_triggers.len(),
        "0023 adds its one-way and no-delete triggers"
    );
    let after_tables = objects(&conn, "table");
    for (name, (_, root)) in &before_tables {
        let kept = after_tables
            .get(name)
            .unwrap_or_else(|| panic!("table {name} is kept"));
        // Story 4.23: the later migration 0028 rebuilds `prompt_parts` (its
        // slot CHECK gains `today`); 0023 itself rebuilds nothing.
        // Story 4.26: the later migration 0029 rebuilds `review_verdicts`.
        // Story 4.33a: the later migration 0047 rebuilds `inbox_items`.
        if name == "prompt_parts" || name == "review_verdicts" || name == "inbox_items" {
            continue;
        }
        assert_eq!(kept.1, *root, "{name} keeps its root page: not rebuilt");
    }
    let after_indexes = objects(&conn, "index");
    for (name, (sql, root)) in &before_indexes {
        // Story 4.26: rebuilt with its table by the later migration 0029
        // (its two column UNIQUEs become partial unique indexes).
        if name.starts_with("sqlite_autoindex_review_verdicts") {
            continue;
        }
        let kept = after_indexes
            .get(name)
            .unwrap_or_else(|| panic!("index {name} is kept"));
        assert_eq!(&kept.0, sql, "index {name} keeps its SQL");
        // Story 4.23: rebuilt with its table by the later migration 0028.
        // Story 4.33a: rebuilt with their table by the later migration 0047.
        if name.starts_with("sqlite_autoindex_prompt_parts")
            || name == "review_verdicts_by_run"
            || name.starts_with("sqlite_autoindex_inbox_items")
            || name == "inbox_items_by_status"
        {
            continue;
        }
        assert_eq!(kept.1, *root, "index {name} keeps its root page");
    }
    assert!(
        columns(&conn, "document_versions")
            .iter()
            .any(|c| c == "review"),
        "document_versions.review"
    );
    let state: String = conn
        .query_row(
            "SELECT review FROM document_versions WHERE id = 'v1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "unreviewed", "an old version reads unreviewed");
    drop(conn);

    let reader = store.reader().unwrap();
    assert_eq!(reader.latest_document_version(DOC).unwrap(), Some(1));
    assert_eq!(
        reader
            .run_document_version("r1", DOC)
            .unwrap()
            .map(|v| v.review),
        Some("unreviewed".into())
    );
    assert_eq!(reader.verify_audit_chain().unwrap(), None);
}

/// The schema is version 23.
#[test]
fn schema_is_version_23() {
    // Story 3.13 adds 0024 (offered tools per attempt).
    // Story 2.7 adds 0025 (capability probes).
    // Story 2.9 adds 0026 (file probes).
    // Story 4.22 adds 0027 (what a review is shown).
    // Story 4.28 adds 0030 (untrusted words); story 4.1 adds 0031 (schedules).
    // Story 4.3 adds 0034 (budget raises) and 0035 (notice kinds).
    assert_eq!(SCHEMA_VERSION, 54);
}

// ------------------------------------------------------------ review fixes

/// Review fix (HIGH; owner, 2026-12-03: "On return or fail it stays in
/// history marked as such"): a reviewed document producer whose hand-off
/// is refused at its commit FAILS. Into-workflow reviewed hand-off;
/// attempt 1 approved, its receiving run started; a later step loops back
/// and attempt 2's hand-off is refused (`already_started`, one receiving
/// run per sending step). Attempt 2 is `failed` (never `succeeded`) with
/// exactly one Failure item, the run `failed`, version 2 `failed`, version
/// 1 still current, and no later step starts on attempt 2's output.
#[test]
fn a_reviewed_document_producer_refused_at_its_commit_fails() {
    let r = rig();
    let first = r.held_into_workflow("flow-into", ai_review(2));
    r.verdict(&first, ReviewOutcome::Approve { note: None }, None);
    assert_eq!(r.review_of(&first.version), "approved");
    assert_eq!(r.current(), Some(1));

    // Attempt 1's delivery makes the receiving run, which starts.
    let child = Uuid::now_v7().to_string();
    r.exec(WriteCommand::DeliverHandOff {
        delivery_id: first.delivery().id.clone(),
        run_id: child.clone(),
    })
    .unwrap_or_else(|e| panic!("DeliverHandOff: {e}"));
    r.exec(WriteCommand::StartQueuedRun {
        run_id: child.clone(),
        steps: vec!["receive".into()],
        config_hash: Some(HASH.into()),
        accounts_sha256: None,
        destinations: Vec::new(),
        hand_offs: vec![],
    })
    .unwrap_or_else(|e| panic!("StartQueuedRun: {e}"));

    // `tail` loops back to `produce`.
    let tail = r.latest(&first.run, "tail").id;
    r.exec(WriteCommand::StartAttempt {
        step_run_id: tail.clone(),
        inputs: vec![],
        taint: Taint::Clean,
        prompt: vec![],
        writes: AttemptWrites {
            seat: SEAT.into(),
            table: None,
            document: None,
        },
        started_at: am_store::now(),
    })
    .unwrap_or_else(|e| panic!("start tail: {e}"));
    let call = r.reserve(&tail, TEAM_LEFT);
    r.exec(WriteCommand::SettleAndLoopBack {
        call_id: call,
        usage: None,
        step_run_id: tail,
        output: r#"{"reasons":["again"]}"#.into(),
        to: "produce".into(),
    })
    .unwrap_or_else(|e| panic!("SettleAndLoopBack: {e}"));

    // Attempt 2: its commit records the refusal.
    let second = r.rerun(&first, &markdown("flow-into-again"));
    let s = r.step(&second.producer);
    assert_eq!(s.attempt, 2);
    assert_eq!(
        s.status, "failed",
        "a reviewed document producer refused at its commit fails, never `succeeded`"
    );
    assert_eq!(
        r.reader().run(&first.run).unwrap().unwrap().status,
        "failed",
        "the run fails, never `succeeded`"
    );
    let failures: Vec<InboxItemRow> = r
        .items(&first.run)
        .into_iter()
        .filter(|i| {
            i.kind == InboxKind::Failure && i.step_run_id.as_deref() == Some(&second.producer[..])
        })
        .collect();
    assert_eq!(failures.len(), 1, "exactly one Failure item: {failures:#?}");
    assert_eq!(r.version(&second.version).version, 2);
    assert_eq!(r.review_of(&second.version), "failed");
    assert_eq!(r.current(), Some(1), "version 1 stays current");
    assert_eq!(r.text(&second.version), None, "never read");
    assert_eq!(
        r.drafts(&first.run).len(),
        1,
        "only attempt 1's Draft: {:#?}",
        r.items(&first.run)
    );

    // No step after the producer starts on attempt 2's output.
    let after = r.latest(&first.run, "tail");
    assert_eq!(after.attempt, 2, "{after:#?}");
    assert!(after.started_at.is_none(), "{after:#?}");
    refused(
        r.exec(WriteCommand::StartAttempt {
            step_run_id: after.id,
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: SEAT.into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        }),
        "a later step after a failed producer",
    );
}

/// Review fix (LOW): migration 0023's `step_runs_versioned_output_fixed`
/// lets a document producer leave `waiting_review` for `succeeded` only
/// when its version is `approved`: raw SQL with the version still
/// `awaiting_review` (or `failed`) is refused; once `approved`, accepted.
#[test]
fn migration_0023_succeeds_a_held_producer_only_with_its_version_approved() {
    let r = rig();
    let held = r.held("flow-one", ai_review(2));
    let gone = r.held("flow-two", ai_review(2));
    let c = r.raw();
    let to_succeeded = |id: &str| {
        c.execute(
            "UPDATE step_runs SET status = 'succeeded' WHERE id = ?1",
            params![id],
        )
    };
    aborted_with(
        to_succeeded(&held.producer),
        "waiting_review → succeeded with the version awaiting_review",
    );
    c.execute(
        "UPDATE document_versions SET review = 'failed' WHERE id = ?1",
        params![gone.version],
    )
    .unwrap();
    aborted_with(
        to_succeeded(&gone.producer),
        "waiting_review → succeeded with the version failed",
    );
    c.execute(
        "UPDATE document_versions SET review = 'approved' WHERE id = ?1",
        params![held.version],
    )
    .unwrap();
    assert_eq!(
        to_succeeded(&held.producer).unwrap(),
        1,
        "with the version approved"
    );
}

// ------------------------------------------------------------ round 2

/// The refused-at-commit scenario of
/// [`a_reviewed_document_producer_refused_at_its_commit_fails`]: attempt 1
/// approved and its receiving run started; `tail` loops back; attempt 2's
/// reviewed hand-off is refused at its commit (`already_started`). The two
/// attempts.
fn refused_at_commit(r: &Rig) -> (Made, Made) {
    let first = r.held_into_workflow("flow-into", ai_review(2));
    r.verdict(&first, ReviewOutcome::Approve { note: None }, None);
    let child = Uuid::now_v7().to_string();
    r.exec(WriteCommand::DeliverHandOff {
        delivery_id: first.delivery().id.clone(),
        run_id: child.clone(),
    })
    .unwrap_or_else(|e| panic!("DeliverHandOff: {e}"));
    r.exec(WriteCommand::StartQueuedRun {
        run_id: child,
        steps: vec!["receive".into()],
        config_hash: Some(HASH.into()),
        accounts_sha256: None,
        destinations: Vec::new(),
        hand_offs: vec![],
    })
    .unwrap_or_else(|e| panic!("StartQueuedRun: {e}"));
    let tail = r.latest(&first.run, "tail").id;
    r.exec(WriteCommand::StartAttempt {
        step_run_id: tail.clone(),
        inputs: vec![],
        taint: Taint::Clean,
        prompt: vec![],
        writes: AttemptWrites {
            seat: SEAT.into(),
            table: None,
            document: None,
        },
        started_at: am_store::now(),
    })
    .unwrap_or_else(|e| panic!("start tail: {e}"));
    let call = r.reserve(&tail, TEAM_LEFT);
    r.exec(WriteCommand::SettleAndLoopBack {
        call_id: call,
        usage: None,
        step_run_id: tail,
        output: r#"{"reasons":["again"]}"#.into(),
        to: "produce".into(),
    })
    .unwrap_or_else(|e| panic!("SettleAndLoopBack: {e}"));
    let second = r.rerun(&first, &markdown("flow-into-again"));
    assert_eq!(r.step(&second.producer).status, "failed");
    assert_eq!(r.review_of(&second.version), "failed");
    (first, second)
}

/// The `document.reviewed` audit entries (target, args) naming `step`.
fn reviewed_entries(r: &Rig, step: &str) -> Vec<(String, String)> {
    let c = Connection::open_with_flags(&r.db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut st = c
        .prepare(
            "SELECT target, COALESCE(args, '') FROM audit_log WHERE action = 'document.reviewed' ORDER BY seq",
        )
        .unwrap();
    st.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<Vec<(String, String)>, _>>()
        .unwrap()
        .into_iter()
        .filter(|(_, args)| args.contains(step))
        .collect()
}

/// 3.16b round 2: when a reviewed hand-off refused at its commit fails a
/// held version, the one Failure item says what happened: the version is
/// marked failed and the run failed. It never says the step's own work is
/// kept or that nothing was delivered (both are false for a failed held
/// producer).
#[test]
fn a_refusal_at_commit_that_fails_a_held_version_says_so() {
    let r = rig();
    let (first, second) = refused_at_commit(&r);
    let failures: Vec<InboxItemRow> = r
        .items(&first.run)
        .into_iter()
        .filter(|i| {
            i.kind == InboxKind::Failure && i.step_run_id.as_deref() == Some(&second.producer[..])
        })
        .collect();
    assert_eq!(failures.len(), 1, "{failures:#?}");
    let body = &failures[0].body.words();
    let lower = body.to_lowercase();
    assert!(
        !body.contains("the step's own work is kept") && !lower.contains("own work is kept"),
        "a failed held producer's work is not kept: {body}"
    );
    assert!(
        !lower.contains("nothing was delivered"),
        "the words do not repeat the kept-work sentence: {body}"
    );
    assert!(
        lower.contains("version") && lower.contains("marked failed"),
        "the words say the version is marked failed: {body}"
    );
    assert!(
        lower.contains("run failed")
            || lower.contains("run has failed")
            || lower.contains("run is failed"),
        "the words say the run failed: {body}"
    );
}

/// 3.16b round 2: every path that fails a held version writes its
/// `document.reviewed` audit entry (review `failed`, the version's
/// attempt), as `end_hold` does: a person's stop of a run whose producer
/// waits for its review (`fail_held`), and a hand-off refused at its
/// commit.
#[test]
fn every_path_that_fails_a_held_version_audits_document_reviewed() {
    // A stop.
    let r = rig();
    let made = r.held("flow-stopped", person_review(2));
    assert_held(&r, &made, "before the stop");
    r.store
        .writer()
        .exec(
            Actor::Human {
                person: "owner".into(),
                hat: "Owner".into(),
            },
            WriteCommand::StopRun {
                run_id: made.run.clone(),
                calls: vec![],
                by: am_store::StopBy::Direct,
                nonce: None,
            },
        )
        .unwrap_or_else(|e| panic!("StopRun: {e}"));
    assert_eq!(r.review_of(&made.version), "failed", "the stop fails it");
    let entries = reviewed_entries(&r, &made.producer);
    assert_eq!(
        entries.len(),
        1,
        "a stop that fails the held version audits document.reviewed once: {entries:#?}"
    );
    assert_eq!(entries[0].0, format!("document:{DOC}"));
    assert!(entries[0].1.contains("failed"), "{entries:#?}");

    // A refusal at the commit.
    let r = rig();
    let (_first, second) = refused_at_commit(&r);
    let entries = reviewed_entries(&r, &second.producer);
    assert_eq!(
        entries.len(),
        1,
        "a refusal at the commit audits document.reviewed once: {entries:#?}"
    );
    assert!(entries[0].1.contains("failed"), "{entries:#?}");
}
