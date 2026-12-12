//! Epic 4 story 22 at the store (AD-42 *Reviewer sees the producing step's
//! inputs* and *Approve makes current what was seen*, AD-43, AD-10; matrix
//! row 8 and the shown record; migration 0027).
//!
//! - `WriteCommand::RecordReviewShown` (engine-only) records what a review
//!   was shown, keyed by its review step run (AI) or its Review item
//!   (person): the producing attempt, the sorted kinds and the bytes. It is
//!   idempotent when its values match and refused when they differ; it
//!   names an attempt of the producing step only. `insert_verdict` copies
//!   it into `VerdictRow.{shown_attempt, shown_kinds, shown_bytes}`; no
//!   copy of the edges is stored (AD-43). Its audit entry holds ids, kinds
//!   and bytes, never text.
//! - A verdict whose recorded attempt is not the held delivery's producing
//!   attempt is `failed` with the code `unshown_inputs` and a Failure item;
//!   nothing is made current (as `unshown_version` today).
//! - `WriteCommand::FailReview { producer_step_run_id, failure }`
//!   (engine-only) ends the hold `failed` through the existing
//!   `fail_gate` before any review step or item: the producer and the run
//!   fail, the delivery is not delivered, nothing is counted.
//! - The unread path (`CommitReview` from `queued` with no settle) takes
//!   the codes `reach` and `size` beside `payload`.
//!
//! The named-document input (AD-42's third kind) and its store reader come
//! with their tests in epic 7 story 2 (owner, 2026-12-05).
//!
//! The API pinned here (tester, 2026-12-05):
//!
//! ```text
//! SCHEMA_VERSION == 27                                   // 0027_review_shown.sql
//! WriteCommand::RecordReviewShown { review_step_run_id: Option<String>, item_id: Option<String>,
//!     producer_step_run_id: String, kinds: Vec<String>, bytes: i64 }     // System(engine)
//! WriteCommand::FailReview { producer_step_run_id: String, failure: NewInboxItem }  // System(engine)
//! VerdictRow { .., shown_attempt: Option<String>, shown_kinds: Option<String>, shown_bytes: Option<i64> }
//! ```
//!
//! Generic ids only. Written before migration 0027 and the commands exist
//! (tester, 2026-12-05).
#![forbid(unsafe_code)]

use std::path::PathBuf;

use am_domain::{Actor, Decision, HumanActor, InboxKind, REVIEWER_HAT, Taint};
use am_store::{
    AttemptWrites, CallPurpose, CallSettlement, DeliveryRow, HandOffPayload, InboxItemRow,
    NewHandOff, NewInboxItem, NewReview, Reader, ReviewOutcome, SCHEMA_VERSION, StepInput, StepRow,
    Store, StoreError, TryKind, VerdictRow, WriteCommand, new_id,
};
use serde_json::Value;
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
const TEAM_LEFT: &str = "team-left";
const TEAM_RIGHT: &str = "team-right";
const SEAT: &str = "seat-sender";
const REVIEWER: &str = "seat-reviewer";
const PERSON: &str = "seat-person";
const CANARY: &str = "canary-4-22-shown-7d3a";

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn ai_review() -> NewReview {
    NewReview {
        seat: REVIEWER.into(),
        team: TEAM_RIGHT.into(),
        person: false,
        max_returns: 2,
        timeout_ms: None,
    }
}

fn person_review() -> NewReview {
    NewReview {
        seat: PERSON.into(),
        team: TEAM_RIGHT.into(),
        person: true,
        max_returns: 2,
        timeout_ms: None,
    }
}

fn into_check(workflow: &str, payload: HandOffPayload, review: Option<NewReview>) -> NewHandOff {
    NewHandOff {
        from_step: "produce".into(),
        from_team: TEAM_LEFT.into(),
        to_teams: vec![TEAM_RIGHT.into()],
        to_workflow: workflow.into(),
        to_step: Some("check".into()),
        payload,
        review,
    }
}

fn failure(step: &str) -> NewInboxItem {
    NewInboxItem {
        id: new_id(),
        kind: InboxKind::Failure,
        payload: Some(step.into()),
        taint: Taint::Clean,
        title: "A reviewed hand-off stopped before its review".into(),
        body: "Step `produce` could not be reviewed.".into(),
        max_returns: None,
    }
}

fn edge(kind: &str, label: &str, taint: Taint) -> StepInput {
    StepInput {
        kind: kind.into(),
        from_step_run: None,
        from_item: None,
        from_row: None,
        label: label.into(),
        taint,
    }
}

fn shown(
    review: Option<&str>,
    item: Option<&str>,
    producer: &str,
    kinds: &[&str],
    bytes: i64,
) -> WriteCommand {
    WriteCommand::RecordReviewShown {
        review_step_run_id: review.map(str::to_string),
        item_id: item.map(str::to_string),
        producer_step_run_id: producer.into(),
        kinds: kinds.iter().map(|k| k.to_string()).collect(),
        bytes,
    }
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

#[derive(Debug, Clone)]
struct Held {
    run: String,
    producer: String,
    delivery: DeliveryRow,
}

impl Rig {
    fn reader(&self) -> Reader {
        Reader::open(&self.db).unwrap()
    }

    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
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

    fn start(
        &self,
        id: &str,
        seat: &str,
        taint: Taint,
        inputs: Vec<StepInput>,
        document: Option<&str>,
    ) -> Result<(), StoreError> {
        self.exec(WriteCommand::StartAttempt {
            step_run_id: id.into(),
            inputs,
            taint,
            prompt: vec![],
            writes: AttemptWrites {
                seat: seat.into(),
                table: None,
                document: document.map(str::to_string),
            },
            started_at: am_store::now(),
        })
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

    fn succeed(&self, step: &str) {
        let call = self.reserve(step, TEAM_LEFT);
        self.exec(WriteCommand::SettleAndFinishStep {
            call_id: call,
            usage: None,
            step_run_id: step.into(),
            status: "succeeded".into(),
            output: Some(format!("the output of {step}. {CANARY}")),
        })
        .unwrap_or_else(|e| panic!("succeed {step}: {e}"));
    }

    fn delivery_of(&self, run: &str, step: &str) -> DeliveryRow {
        let found: Vec<DeliveryRow> = self
            .reader()
            .deliveries_of_run(run)
            .unwrap()
            .into_iter()
            .filter(|d| d.from_step_run == step)
            .collect();
        assert_eq!(found.len(), 1, "{found:#?}");
        found.into_iter().next().unwrap()
    }

    /// A run of `workflow` whose `produce` (clean) hands its output into
    /// `check` under `review`; held.
    fn held(&self, workflow: &str, review: NewReview) -> Held {
        let run = self.create(
            workflow,
            &["produce", "check"],
            vec![into_check(workflow, HandOffPayload::Output, Some(review))],
        );
        let producer = self.latest(&run, "produce").id;
        self.start(&producer, SEAT, Taint::Clean, vec![], None)
            .unwrap_or_else(|e| panic!("start produce: {e}"));
        self.succeed(&producer);
        let delivery = self.delivery_of(&run, &producer);
        Held {
            run,
            producer,
            delivery,
        }
    }

    /// After a return: the producer's next attempt started and held.
    fn rerun(&self, held: &Held) -> Held {
        let next = self.latest(&held.run, "produce");
        assert_eq!(next.status, "queued", "{next:#?}");
        self.start(&next.id, SEAT, Taint::Clean, vec![], None)
            .unwrap_or_else(|e| panic!("start attempt {}: {e}", next.attempt));
        self.succeed(&next.id);
        let delivery = self.delivery_of(&held.run, &next.id);
        Held {
            run: held.run.clone(),
            producer: next.id,
            delivery,
        }
    }

    fn start_review(&self, producer: &str) -> String {
        let id = new_id();
        self.exec(WriteCommand::StartReview {
            producer_step_run_id: producer.into(),
            review_step_run_id: id.clone(),
        })
        .unwrap_or_else(|e| panic!("StartReview: {e}"));
        id
    }

    fn start_review_attempt(&self, review: &str, held: &Held) {
        let d = self.reader().delivery(&held.delivery.id).unwrap().unwrap();
        self.start(
            review,
            REVIEWER,
            Taint::Tainted,
            vec![edge("handoff", &d.label, d.taint)],
            None,
        )
        .unwrap_or_else(|e| panic!("start the review attempt: {e}"));
    }

    fn commit(
        &self,
        review: &str,
        outcome: ReviewOutcome,
        item: Option<NewInboxItem>,
    ) -> Result<(), StoreError> {
        let call = self.reserve(review, TEAM_RIGHT);
        self.exec(WriteCommand::CommitReview {
            review_step_run_id: review.into(),
            settle: Some(CallSettlement {
                call_id: call,
                usage: None,
            }),
            output: Some("{\"verdict\":\"approve\"}".into()),
            outcome,
            item,
        })
    }

    fn raise_item(&self, held: &Held) -> String {
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Review,
            payload: Some(held.producer.clone()),
            taint: Taint::Tainted,
            title: "Review the hand-off of step produce".into(),
            body: "Step `produce` hands its output on after your review.".into(),
            max_returns: Some(2),
        };
        let id = item.id.clone();
        self.exec(WriteCommand::RaiseReviewItem {
            producer_step_run_id: held.producer.clone(),
            item,
        })
        .unwrap_or_else(|e| panic!("RaiseReviewItem: {e}"));
        id
    }

    fn decide(&self, item: &str, decision: Decision, note: Option<&str>) -> Result<(), StoreError> {
        self.store
            .writer()
            .resolve_inbox_item(
                HumanActor::new("owner", REVIEWER_HAT),
                item,
                decision,
                note.map(Into::into),
            )
            .unwrap_or_else(|e| panic!("resolve {decision:?}: {e}"));
        self.exec(WriteCommand::ApplyResolution {
            item_id: item.into(),
            past_max: None,
        })
    }

    fn items(&self, run: &str) -> Vec<InboxItemRow> {
        self.reader().inbox_items(run).unwrap()
    }

    fn failures(&self, run: &str) -> Vec<InboxItemRow> {
        self.items(run)
            .into_iter()
            .filter(|i| i.kind == InboxKind::Failure)
            .collect()
    }

    fn verdicts(&self, run: &str) -> Vec<VerdictRow> {
        self.reader().verdicts_of_run(run).unwrap()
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
}

#[test]
fn migration_0027_is_the_schema() {
    // Story 4.28 adds 0030 (untrusted words); story 4.1 adds 0031 (schedules).
    assert_eq!(SCHEMA_VERSION, 35);
}

// ------------------------------------------------------------ the record

/// An AI review's record (by its review step run) is copied into its
/// verdict: the producing attempt, the kinds, the bytes. Recording it again
/// with the same values is accepted; with other values it is refused. Its
/// audit entry names the ids, the kinds and the bytes, never text.
#[test]
fn the_shown_record_is_copied_into_the_ai_verdict() {
    let r = rig();
    let held = r.held("flow-ai", ai_review());
    let review = r.start_review(&held.producer);
    let record = || {
        shown(
            Some(&review),
            None,
            &held.producer,
            &["handoff", "rows"],
            1234,
        )
    };

    r.exec(record()).expect("recorded");
    r.exec(record()).expect("idempotent when the values match");
    assert!(
        r.exec(shown(
            Some(&review),
            None,
            &held.producer,
            &["handoff"],
            1234
        ))
        .is_err(),
        "other kinds are refused"
    );
    assert!(
        r.exec(shown(
            Some(&review),
            None,
            &held.producer,
            &["handoff", "rows"],
            99
        ))
        .is_err(),
        "other bytes are refused"
    );
    r.start_review_attempt(&review, &held);
    r.commit(&review, ReviewOutcome::Approve { note: None }, None)
        .unwrap();

    let v = r.verdicts(&held.run);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "approve");
    assert_eq!(v[0].shown_attempt.as_deref(), Some(held.producer.as_str()));
    assert_eq!(v[0].shown_kinds.as_deref(), Some("handoff,rows"));
    assert_eq!(v[0].shown_bytes, Some(1234));
    let audit = r.audit();
    let entries: Vec<&Value> = audit
        .iter()
        .filter(|e| {
            let t = e.to_string();
            t.contains(&review) && t.contains("1234")
        })
        .collect();
    assert!(!entries.is_empty(), "the record is audited: {audit:#?}");
    for e in &audit {
        assert!(!e.to_string().contains(CANARY), "no text in the audit: {e}");
    }
}

/// A person's record (by the Review item) is copied into the person's
/// verdict.
#[test]
fn the_shown_record_is_copied_into_the_persons_verdict() {
    let r = rig();
    let held = r.held("flow-person", person_review());
    let item = r.raise_item(&held);
    r.exec(shown(None, Some(&item), &held.producer, &["handoff"], 77))
        .expect("recorded by item");

    r.decide(&item, Decision::Approve, None).unwrap();

    let v = r.verdicts(&held.run);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "approve");
    assert_eq!(v[0].shown_attempt.as_deref(), Some(held.producer.as_str()));
    assert_eq!(v[0].shown_kinds.as_deref(), Some("handoff"));
    assert_eq!(v[0].shown_bytes, Some(77));
}

/// The record is the engine's alone, names an attempt of the producing
/// step only, and its kinds come from the three.
#[test]
fn a_record_by_a_person_or_of_another_step_or_kind_is_refused() {
    let r = rig();
    let held = r.held("flow-refused", ai_review());
    let review = r.start_review(&held.producer);
    let other_step = r.latest(&held.run, "check").id;

    assert!(
        r.store
            .writer()
            .exec(
                owner(),
                shown(Some(&review), None, &held.producer, &["handoff"], 1)
            )
            .is_err(),
        "a person never records"
    );
    assert!(
        r.exec(shown(Some(&review), None, &other_step, &["handoff"], 1))
            .is_err(),
        "another step's attempt"
    );
    assert!(
        r.exec(shown(Some(&review), None, &held.producer, &["files"], 1))
            .is_err(),
        "a kind outside handoff, rows, documents"
    );
    assert!(
        r.exec(shown(None, None, &held.producer, &["handoff"], 1))
            .is_err(),
        "keyed by neither a review step nor an item"
    );
}

// ------------------------------------------------------------ row 8

/// Matrix row 8, AI: the producer's attempt 1 is returned; on attempt 2's
/// review the record names attempt 1, then the reviewer approves. The
/// verdict is `failed` with the code `unshown_inputs`, one Failure item is
/// raised, the producer and the run fail and nothing is delivered.
#[test]
fn an_approve_shown_another_attempts_inputs_fails_with_unshown_inputs() {
    let r = rig();
    let first = r.held("flow-mismatch", ai_review());
    let review = r.start_review(&first.producer);
    r.exec(shown(
        Some(&review),
        None,
        &first.producer,
        &["handoff"],
        10,
    ))
    .unwrap();
    r.start_review_attempt(&review, &first);
    r.commit(
        &review,
        ReviewOutcome::Return {
            note: "again".into(),
            branch: None,
        },
        None,
    )
    .unwrap();
    let second = r.rerun(&first);
    let review = r.start_review(&second.producer);
    r.exec(shown(
        Some(&review),
        None,
        &first.producer,
        &["handoff"],
        10,
    ))
    .expect("an attempt of the producing step");
    r.start_review_attempt(&review, &second);

    r.commit(&review, ReviewOutcome::Approve { note: None }, None)
        .expect("the store fails the gate itself");

    let v = r.verdicts(&first.run);
    assert_eq!(v.len(), 2, "{v:#?}");
    assert_eq!(v[1].verdict, "failed");
    assert_eq!(v[1].code.as_deref(), Some("unshown_inputs"));
    assert_eq!(r.failures(&first.run).len(), 1);
    assert_eq!(r.step(&second.producer).status, "failed");
    assert_eq!(
        r.reader().run(&first.run).unwrap().unwrap().status,
        "failed"
    );
    let d = r.reader().delivery(&second.delivery.id).unwrap().unwrap();
    assert_ne!(d.status, "delivered", "nothing made current: {d:#?}");
}

/// Matrix row 8, a person: the same mismatch on a person's approve.
#[test]
fn a_persons_approve_shown_another_attempts_inputs_fails_with_unshown_inputs() {
    let r = rig();
    let first = r.held("flow-person-mismatch", person_review());
    let item = r.raise_item(&first);
    r.exec(shown(None, Some(&item), &first.producer, &["handoff"], 10))
        .unwrap();
    r.decide(&item, Decision::Return, Some("again")).unwrap();
    let second = r.rerun(&first);
    let item = r.raise_item(&second);
    r.exec(shown(None, Some(&item), &first.producer, &["handoff"], 10))
        .expect("an attempt of the producing step");

    r.decide(&item, Decision::Approve, None)
        .expect("the store fails the gate itself");

    let v = r.verdicts(&first.run);
    assert_eq!(v.last().unwrap().verdict, "failed", "{v:#?}");
    assert_eq!(v.last().unwrap().code.as_deref(), Some("unshown_inputs"));
    assert_eq!(r.failures(&first.run).len(), 1);
    assert_eq!(r.step(&second.producer).status, "failed");
    let d = r.reader().delivery(&second.delivery.id).unwrap().unwrap();
    assert_ne!(d.status, "delivered");
}

// ------------------------------------------------------------ FailReview

/// `FailReview` ends a hold before any review step or item: the producer
/// and the run fail with the one Failure item, nothing is delivered,
/// approved or returned. A person never sends it; a hold already ended is
/// refused.
#[test]
fn fail_review_ends_the_hold_before_any_review() {
    for review in [ai_review(), person_review()] {
        let r = rig();
        let held = r.held("flow-fail", review);
        let cmd = || WriteCommand::FailReview {
            producer_step_run_id: held.producer.clone(),
            failure: failure(&held.producer),
            item_id: None,
        };
        assert!(
            r.store.writer().exec(owner(), cmd()).is_err(),
            "engine only"
        );

        r.exec(cmd()).expect("FailReview");

        assert_eq!(r.step(&held.producer).status, "failed");
        assert_eq!(r.reader().run(&held.run).unwrap().unwrap().status, "failed");
        assert_eq!(r.failures(&held.run).len(), 1);
        assert!(
            r.items(&held.run)
                .iter()
                .all(|i| i.kind != InboxKind::Review),
            "no Review item"
        );
        assert_eq!(r.reader().review_step_of(&held.producer).unwrap(), None);
        let d = r.reader().delivery(&held.delivery.id).unwrap().unwrap();
        assert_ne!(d.status, "delivered");
        assert!(
            r.verdicts(&held.run)
                .iter()
                .all(|v| v.verdict != "approve" && v.verdict != "return")
        );
        assert_eq!(r.reader().returns_of_gate(&held.run, "produce").unwrap(), 0);
        assert!(r.exec(cmd()).is_err(), "the hold has ended");
    }
}

/// The unread path: a queued AI review a resume finds unstarted fails with
/// the code `reach` or `size` (beside `payload`), its verdict `failed`.
#[test]
fn an_unread_review_fails_with_code_reach_or_size() {
    for code in ["reach", "size"] {
        let r = rig();
        let held = r.held(&format!("flow-unread-{code}"), ai_review());
        let review = r.start_review(&held.producer);

        r.exec(WriteCommand::CommitReview {
            review_step_run_id: review.clone(),
            settle: None,
            output: None,
            outcome: ReviewOutcome::Failed { code: code.into() },
            item: Some(failure(&held.producer)),
        })
        .unwrap_or_else(|e| panic!("{code}: {e}"));

        let v = r.verdicts(&held.run);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].verdict, "failed");
        assert_eq!(v[0].code.as_deref(), Some(code));
        assert_eq!(r.step(&held.producer).status, "failed");
    }
}

// ------------------------------------------------------------ review fixes

/// Review fix (implementer, 2026-12-05; AD-10): a person shown any input
/// reviews on a tainted item, so a record with kinds on a clean Review item
/// is refused; with no kind it is taken.
#[test]
fn a_clean_review_item_records_no_shown_kind() {
    let r = rig();
    let held = r.held("flow-clean-item", person_review());
    let item = NewInboxItem {
        id: new_id(),
        kind: InboxKind::Review,
        payload: Some(held.producer.clone()),
        taint: Taint::Clean,
        title: "Review the hand-off of step produce".into(),
        body: "Step `produce` hands its output on after your review.".into(),
        max_returns: Some(2),
    };
    let id = item.id.clone();
    r.exec(WriteCommand::RaiseReviewItem {
        producer_step_run_id: held.producer.clone(),
        item,
    })
    .unwrap();
    assert!(
        r.exec(shown(None, Some(&id), &held.producer, &["handoff"], 10))
            .is_err(),
        "kinds on a clean item"
    );
    r.exec(shown(None, Some(&id), &held.producer, &[], 10))
        .expect("nothing shown on a clean item");
}

/// Review fix: a record past the 1 MiB a review is shown is refused;
/// exactly 1,048,576 bytes is taken.
#[test]
fn a_shown_record_over_one_mib_is_refused() {
    let r = rig();
    let held = r.held("flow-bound", ai_review());
    let review = r.start_review(&held.producer);
    assert!(
        r.exec(shown(Some(&review), None, &held.producer, &[], 1_048_577))
            .is_err()
    );
    r.exec(shown(Some(&review), None, &held.producer, &[], 1_048_576))
        .expect("exactly the bound");
}

/// Review fix (AD-42): any verdict, not only an approve, whose record
/// names another attempt fails the gate with `unshown_inputs`: here a
/// return within max_returns queues nothing.
#[test]
fn a_return_shown_another_attempts_inputs_fails_with_unshown_inputs() {
    let r = rig();
    let first = r.held("flow-return-mismatch", ai_review());
    let review = r.start_review(&first.producer);
    r.exec(shown(
        Some(&review),
        None,
        &first.producer,
        &["handoff"],
        10,
    ))
    .unwrap();
    r.start_review_attempt(&review, &first);
    r.commit(
        &review,
        ReviewOutcome::Return {
            note: "again".into(),
            branch: None,
        },
        None,
    )
    .unwrap();
    let second = r.rerun(&first);
    let review = r.start_review(&second.producer);
    r.exec(shown(
        Some(&review),
        None,
        &first.producer,
        &["handoff"],
        10,
    ))
    .unwrap();
    r.start_review_attempt(&review, &second);

    r.commit(
        &review,
        ReviewOutcome::Return {
            note: "again".into(),
            branch: None,
        },
        None,
    )
    .expect("the store fails the gate itself");

    let v = r.verdicts(&first.run);
    assert_eq!(v.last().unwrap().verdict, "failed", "{v:#?}");
    assert_eq!(v.last().unwrap().code.as_deref(), Some("unshown_inputs"));
    assert_eq!(r.failures(&first.run).len(), 1);
    assert_eq!(r.step(&second.producer).status, "failed");
    assert_eq!(
        r.latest(&first.run, "produce").id,
        second.producer,
        "nothing queued"
    );
}
