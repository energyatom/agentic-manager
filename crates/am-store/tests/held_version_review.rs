//! Epic 3 story 16b, owner items (a) and the general rule, at the store
//! (owner, 2026-12-03, verbatim: "(a) A gate-only reader: only agentic
//! gate, only for an open Review item, enforced by the build check... (b)
//! ... Record the general rule: what an approval makes current must be
//! what the reviewer saw."; AD-29 "Person review reads", AD-42 "Approve
//! makes current what was seen").
//!
//! - `Reader::held_version_text_for_review(item_id)` returns the text of
//!   the held version an open, unexpired, unclosed hand-off Review item
//!   names, only while that version is `awaiting_review`; it refuses (an
//!   `Err` in words) a resolved item, an expired item (`ExpireReview` ran,
//!   or simply at or past its due time by the writer's clock), an item
//!   closed `run_cancelled`, a step gate's Review item (no hand-off), any
//!   other kind of item, an unknown item, and a version that is no longer
//!   awaiting. `document_version_text` never returns an awaiting version.
//! - The general rule: the version a reviewer was shown is the version the
//!   held delivery carries (an AI reviewer through the hand-off input
//!   assembly, a person through the gate-only reader). The verdict records
//!   it as `VerdictRow.version_id`. An approve whose shown version is not
//!   the producer's held version (a reviewed `payload: output` hand-off
//!   from a document step, forced past validation) fails the gate with a
//!   Failure item the store raises itself, never approves: the version
//!   ends `failed`, never current, no Draft.
//!
//! The API pinned here (tester, 2026-12-03; the coder builds to it):
//!
//! ```text
//! Reader::held_version_text_for_review(&self, item_id: &str) -> Result<String, StoreError>
//!     // Ok(text) or Err(refusal in words); judged against the writer's clock
//!     // (`am_store::testing::set_writer_clock` in tests, the system clock otherwise)
//! VerdictRow.version_id: Option<String>   // the shown version (the held delivery's
//!                                         // payload_document_version); None for a
//!                                         // non-document payload
//! WriteCommand::CommitReview / ApplyResolution: unchanged fields; an approve
//!     whose shown version is not the held version fails the gate (producer and
//!     run `failed`, version `failed`, delivery cancelled, one Failure item the
//!     store words itself from journal values), with `item` / `past_max` None
//! ```
//!
//! Generic ids only. Written before the reader exists (tester, 2026-12-03).
#![forbid(unsafe_code)]

use std::path::PathBuf;

use am_domain::rows::{RowOp, RowWrite};
use am_domain::{Actor, Decision, HumanActor, InboxKind, REVIEWER_HAT, Taint};
use am_store::{
    AttemptWrites, CallPurpose, CallSettlement, DeliveryRow, HandOffPayload, InboxItemRow,
    NewHandOff, NewInboxItem, NewReview, Reader, ReviewOutcome, StepInput, StepRow, StopBy, Store,
    StoreError, TryKind, VerdictRow, WriteCommand, new_id,
};
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
const TEAM_LEFT: &str = "team-left";
const TEAM_RIGHT: &str = "team-right";
const SEAT: &str = "seat-sender";
const REVIEWER: &str = "seat-reviewer";
const PERSON: &str = "seat-person";
const DOC: &str = "doc-one";
const CANARY: &str = "canary-3-16b-held-read-5e1c";
const TEN_MINUTES: i64 = 600_000;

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

fn reviewer_hat() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

fn plus_ms(text: &str, ms: i64) -> String {
    let t = text
        .parse::<jiff::Timestamp>()
        .unwrap()
        .checked_add(jiff::SignedDuration::from_millis(ms))
        .unwrap();
    format!("{t:.3}")
}

fn ai_review() -> NewReview {
    NewReview {
        seat: REVIEWER.into(),
        team: TEAM_RIGHT.into(),
        person: false,
        max_returns: 2,
        timeout_ms: Some(TEN_MINUTES),
    }
}

fn person_review() -> NewReview {
    NewReview {
        seat: PERSON.into(),
        team: TEAM_RIGHT.into(),
        person: true,
        max_returns: 2,
        timeout_ms: Some(TEN_MINUTES),
    }
}

fn doc_payload() -> HandOffPayload {
    HandOffPayload::Document {
        document_id: DOC.into(),
        team: TEAM_LEFT.into(),
    }
}

fn into_check(workflow: &str, payload: HandOffPayload, review: NewReview) -> NewHandOff {
    NewHandOff {
        from_step: "produce".into(),
        from_team: TEAM_LEFT.into(),
        to_teams: vec![TEAM_RIGHT.into()],
        to_workflow: workflow.into(),
        to_step: Some("check".into()),
        payload,
        review: Some(review),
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

fn held_text(n: &str) -> String {
    format!("# Held text of {n}\n\n{CANARY}\n")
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
struct Made {
    run: String,
    producer: String,
    version: String,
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

    fn next_number(&self) -> i64 {
        self.reader()
            .document_versions(DOC)
            .unwrap()
            .iter()
            .map(|v| v.version)
            .max()
            .unwrap_or(0)
            + 1
    }

    /// The latest attempt of `key` in `run`, started as a document writer
    /// and finished with `text` as its version.
    fn produce_at(&self, run: &str, key: &str, text: &str) -> (String, String) {
        let id = self.latest(run, key).id;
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
        })
        .unwrap_or_else(|e| panic!("start {key}: {e}"));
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
        })
        .unwrap_or_else(|e| panic!("finish {key}: {e}"));
        (id, version)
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

    /// A run of `workflow` whose `produce` versions [`DOC`] and hands
    /// `payload` into `check` under `review`.
    fn held(&self, workflow: &str, payload: HandOffPayload, review: NewReview) -> Made {
        let run = self.create(
            workflow,
            &["produce", "check"],
            vec![into_check(workflow, payload, review)],
        );
        let (producer, version) = self.produce_at(&run, "produce", &held_text(workflow));
        let delivery = self.delivery_of(&run, &producer);
        Made {
            run,
            producer,
            version,
            delivery,
        }
    }

    fn rerun(&self, made: &Made, text: &str) -> Made {
        let (producer, version) = self.produce_at(&made.run, "produce", text);
        let delivery = self.delivery_of(&made.run, &producer);
        Made {
            run: made.run.clone(),
            producer,
            version,
            delivery,
        }
    }

    fn raise_item(&self, made: &Made) -> String {
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Review,
            payload: Some(made.producer.clone()),
            taint: made.delivery.taint,
            title: "Review the hand-off of step produce".into(),
            body: "Step `produce` hands its document on after your review.".into(),
            max_returns: Some(2),
        };
        let id = item.id.clone();
        self.exec(WriteCommand::RaiseReviewItem {
            producer_step_run_id: made.producer.clone(),
            item,
        })
        .unwrap_or_else(|e| panic!("RaiseReviewItem: {e}"));
        id
    }

    fn resolve(&self, item: &str, decision: Decision, note: Option<&str>) {
        self.store
            .writer()
            .resolve_inbox_item(reviewer_hat(), item, decision, note.map(Into::into))
            .unwrap_or_else(|e| panic!("resolve {decision:?}: {e}"));
    }

    fn apply(&self, item: &str) -> Result<(), StoreError> {
        self.exec(WriteCommand::ApplyResolution {
            item_id: item.into(),
            past_max: None,
        })
    }

    /// The AI review of `made` started on its held delivery: its id.
    fn review(&self, made: &Made) -> String {
        let id = new_id();
        self.exec(WriteCommand::StartReview {
            producer_step_run_id: made.producer.clone(),
            review_step_run_id: id.clone(),
        })
        .unwrap_or_else(|e| panic!("StartReview: {e}"));
        let d = self.reader().delivery(&made.delivery.id).unwrap().unwrap();
        self.exec(WriteCommand::StartAttempt {
            step_run_id: id.clone(),
            inputs: vec![StepInput {
                kind: "handoff".into(),
                from_step_run: None,
                from_item: None,
                from_row: None,
                label: d.label.clone(),
                taint: d.taint,
            }],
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

    fn ai_approve(&self, made: &Made) -> Result<(), StoreError> {
        let review = self.review(made);
        let call = self.reserve(&review, TEAM_RIGHT);
        self.exec(WriteCommand::CommitReview {
            review_step_run_id: review,
            settle: Some(CallSettlement {
                call_id: call,
                usage: None,
            }),
            output: Some("{\"verdict\":\"approve\"}".into()),
            outcome: ReviewOutcome::Approve { note: None },
            item: None,
        })
    }

    fn held_read(&self, item: &str) -> Result<String, StoreError> {
        self.reader().held_version_text_for_review(item)
    }

    fn item(&self, run: &str, id: &str) -> InboxItemRow {
        self.reader()
            .inbox_items(run)
            .unwrap()
            .into_iter()
            .find(|i| i.id == id)
            .unwrap_or_else(|| panic!("no item {id}"))
    }

    fn items(&self, run: &str) -> Vec<InboxItemRow> {
        self.reader().inbox_items(run).unwrap()
    }

    fn review_state(&self, version: &str) -> String {
        self.reader()
            .document_versions(DOC)
            .unwrap()
            .into_iter()
            .find(|v| v.id == version)
            .unwrap_or_else(|| panic!("version {version} is in the history"))
            .review
    }

    fn verdicts(&self, run: &str) -> Vec<VerdictRow> {
        self.reader().verdicts_of_run(run).unwrap()
    }
}

/// The reader refuses `item`: an `Err` in words, never the held text.
fn assert_refused(r: &Rig, item: &str, what: &str) {
    match r.held_read(item) {
        Ok(text) => panic!("{what}: refused, but the reader returned {text:?}"),
        Err(e) => {
            let words = e.to_string();
            assert!(!words.contains(CANARY), "{what}: no text in the refusal");
            assert!(!words.trim().is_empty(), "{what}: in words");
        }
    }
}

// ------------------------------------------------------------ (a) the reader

/// The reader returns the held version's text for an open, unexpired,
/// unclosed hand-off Review item while the version awaits review; the
/// Markdown reader `document_version_text` still returns nothing for it.
#[test]
fn an_open_hand_off_review_item_reads_its_held_version() {
    let r = rig();
    let made = r.held("flow-open", doc_payload(), person_review());
    assert_eq!(r.review_state(&made.version), "awaiting_review");
    let item = r.raise_item(&made);

    let text = r
        .held_read(&item)
        .unwrap_or_else(|e| panic!("the open item reads its held version: {e}"));

    assert_eq!(text, held_text("flow-open"));
    assert_eq!(
        r.reader().document_version_text(&made.version).unwrap(),
        None,
        "document_version_text never returns an awaiting version"
    );
    // Reading changes nothing.
    assert_eq!(r.review_state(&made.version), "awaiting_review");
    assert_eq!(r.item(&made.run, &item).status, "open");
    assert_eq!(r.step(&made.producer).status, "waiting_review");
}

/// Refused once the item is resolved and applied: approve (the version is
/// then `approved`), reject (`failed`) and return (`returned`; the next
/// attempt's new item reads only the new held version).
#[test]
fn a_resolved_item_is_refused_and_the_version_must_still_await() {
    let r = rig();
    // Approve.
    let a = r.held("flow-approve", doc_payload(), person_review());
    let ai = r.raise_item(&a);
    assert!(r.held_read(&ai).is_ok());
    r.resolve(&ai, Decision::Approve, None);
    // Resolved, not yet applied: refused already.
    assert_refused(&r, &ai, "resolved, before apply");
    r.apply(&ai).unwrap();
    assert_eq!(r.review_state(&a.version), "approved");
    assert_refused(&r, &ai, "approved");

    // Reject.
    let j = r.held("flow-reject", doc_payload(), person_review());
    let ji = r.raise_item(&j);
    r.resolve(&ji, Decision::Reject, Some("no"));
    r.apply(&ji).unwrap();
    assert_eq!(r.review_state(&j.version), "failed");
    assert_refused(&r, &ji, "rejected");

    // Return, then the next attempt's new item.
    let b = r.held("flow-return", doc_payload(), person_review());
    let bi = r.raise_item(&b);
    r.resolve(&bi, Decision::Return, Some("again"));
    r.apply(&bi).unwrap();
    assert_eq!(r.review_state(&b.version), "returned");
    assert_refused(&r, &bi, "returned");
    let again = r.rerun(&b, &held_text("flow-return-two"));
    let ni = r.raise_item(&again);
    assert_eq!(
        r.held_read(&ni).unwrap(),
        held_text("flow-return-two"),
        "the new item reads the new held version, never the returned one"
    );
    assert_refused(&r, &bi, "the old item stays refused");
}

/// Refused for an item `ExpireReview` expired, and for an open item simply
/// at or past its due time by the writer's clock (no `ExpireReview` yet).
#[test]
fn an_expired_or_overdue_item_is_refused() {
    let r = rig();
    let e = r.held("flow-expired", doc_payload(), person_review());
    let ei = r.raise_item(&e);
    let created = r.item(&e.run, &ei).created_at;
    r.exec(WriteCommand::ExpireReview {
        item_id: ei.clone(),
        now: plus_ms(&created, TEN_MINUTES + 1000),
        failure: failure(&e.producer),
    })
    .unwrap_or_else(|e| panic!("ExpireReview: {e}"));
    assert_refused(&r, &ei, "expired");

    let o = r.held("flow-overdue", doc_payload(), person_review());
    let oi = r.raise_item(&o);
    assert!(r.held_read(&oi).is_ok(), "in time: read");
    let created = r.item(&o.run, &oi).created_at;
    let due = plus_ms(&created, TEN_MINUTES);
    for at in [due.clone(), plus_ms(&due, 1000)] {
        let fixed: jiff::Timestamp = at.parse().unwrap();
        am_store::testing::set_writer_clock(Some(Box::new(move || fixed)));
        assert_refused(&r, &oi, &format!("overdue at {at}, not yet expired"));
    }
    let just_before: jiff::Timestamp = plus_ms(&due, -1000).parse().unwrap();
    am_store::testing::set_writer_clock(Some(Box::new(move || just_before)));
    assert!(
        r.held_read(&oi).is_ok(),
        "a second before its due time: read"
    );
    am_store::testing::set_writer_clock(None);
    assert_eq!(
        r.item(&o.run, &oi).status,
        "open",
        "reading expires nothing"
    );
}

/// Refused for an item closed `run_cancelled` by a person's stop.
#[test]
fn a_closed_item_is_refused() {
    let r = rig();
    let made = r.held("flow-closed", doc_payload(), person_review());
    let item = r.raise_item(&made);
    r.store
        .writer()
        .exec(
            owner(),
            WriteCommand::StopRun {
                run_id: made.run.clone(),
                calls: vec![],
                by: StopBy::Direct,
                nonce: None,
            },
        )
        .unwrap_or_else(|e| panic!("stop: {e}"));
    assert_eq!(
        r.item(&made.run, &item).closed.as_deref(),
        Some("run_cancelled")
    );
    assert_refused(&r, &item, "closed run_cancelled");
}

/// Refused for a step gate's Review item (no hand-off), a Draft item, a
/// Failure item and an unknown id.
#[test]
fn other_items_are_refused() {
    let r = rig();
    // A step gate's Review of an unreviewed document producer.
    let run = r.create("flow-gate", &["produce", "gate"], vec![]);
    let (producer, version) = r.produce_at(&run, "produce", &held_text("flow-gate"));
    assert_eq!(r.review_state(&version), "unreviewed");
    let gate = r.latest(&run, "gate").id;
    let gate_item = new_id();
    r.exec(WriteCommand::PauseStep {
        step_run_id: gate,
        inputs: vec![],
        taint: Taint::Clean,
        item: NewInboxItem {
            id: gate_item.clone(),
            kind: InboxKind::Review,
            payload: Some(producer.clone()),
            taint: Taint::Clean,
            title: "Review the step".into(),
            body: "A step gate.".into(),
            max_returns: Some(2),
        },
    })
    .unwrap_or_else(|e| panic!("a step gate's Review item: {e}"));
    assert_refused(&r, &gate_item, "a step gate's Review item");
    let draft_item = r
        .items(&run)
        .into_iter()
        .find(|i| i.kind == InboxKind::Draft)
        .expect("the unreviewed version's Draft")
        .id;
    assert_refused(&r, &draft_item, "a Draft item");

    // A Failure item (an AI reviewer's reject).
    let made = r.held("flow-failure", doc_payload(), ai_review());
    let review = r.review(&made);
    let call = r.reserve(&review, TEAM_RIGHT);
    r.exec(WriteCommand::CommitReview {
        review_step_run_id: review,
        settle: Some(CallSettlement {
            call_id: call,
            usage: None,
        }),
        output: Some("{\"verdict\":\"reject\"}".into()),
        outcome: ReviewOutcome::Reject { note: "no".into() },
        item: Some(failure(&made.producer)),
    })
    .unwrap();
    let failure_item = r
        .items(&made.run)
        .into_iter()
        .find(|i| i.kind == InboxKind::Failure)
        .expect("the Failure item")
        .id;
    assert_refused(&r, &failure_item, "a Failure item");
    assert_refused(&r, &new_id(), "an unknown item");
}

// ------------------------------------------------------------ the general rule

/// The verdict records the shown version id as its payload ref: an AI
/// approve and a person's approve of a document hand-off each record the
/// held version; that version is the one made current.
#[test]
fn the_verdict_records_the_shown_version_and_that_version_is_made_current() {
    let r = rig();
    let ai = r.held("flow-ai", doc_payload(), ai_review());
    assert_eq!(
        ai.delivery.payload_document_version.as_deref(),
        Some(ai.version.as_str())
    );
    r.ai_approve(&ai).unwrap();
    let v = r.verdicts(&ai.run);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "approve");
    assert_eq!(v[0].version_id.as_deref(), Some(ai.version.as_str()));
    assert_eq!(r.review_state(&ai.version), "approved");
    assert_eq!(
        r.reader()
            .run_document_version(&ai.run, DOC)
            .unwrap()
            .map(|v| v.id),
        Some(ai.version.clone())
    );

    let person = r.held("flow-person", doc_payload(), person_review());
    let item = r.raise_item(&person);
    let shown = r.held_read(&item).unwrap();
    assert_eq!(shown, held_text("flow-person"));
    r.resolve(&item, Decision::Approve, None);
    r.apply(&item).unwrap();
    let v = r.verdicts(&person.run);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "approve");
    assert_eq!(v[0].version_id.as_deref(), Some(person.version.as_str()));
    assert_eq!(
        r.reader()
            .run_document_version(&person.run, DOC)
            .unwrap()
            .map(|v| v.id),
        Some(person.version.clone())
    );
    assert_eq!(
        r.reader().document_version_text(&person.version).unwrap(),
        Some(shown),
        "what was made current is exactly what was shown"
    );

    // A reviewed output hand-off of a step that writes no document records
    // no version.
    let run = r.create(
        "flow-plain-output",
        &["produce", "check"],
        vec![into_check(
            "flow-plain-output",
            HandOffPayload::Output,
            ai_review(),
        )],
    );
    let id = r.latest(&run, "produce").id;
    r.exec(WriteCommand::StartAttempt {
        step_run_id: id.clone(),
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
    .unwrap();
    let call = r.reserve(&id, TEAM_LEFT);
    r.exec(WriteCommand::SettleAndFinishStep {
        call_id: call,
        usage: None,
        step_run_id: id.clone(),
        status: "succeeded".into(),
        output: Some("A plain answer.".into()),
    })
    .unwrap_or_else(|e| panic!("finish the plain producer: {e}"));
    let plain = Made {
        run: run.clone(),
        producer: id.clone(),
        version: String::new(),
        delivery: r.delivery_of(&run, &id),
    };
    r.ai_approve(&plain).unwrap();
    let v = r.verdicts(&run);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "approve");
    assert_eq!(v[0].version_id, None, "no document, no version");
}

/// The shown version must be the held version: a reviewed `payload:
/// output` hand-off from a document step (forced past validation) shows
/// the reviewer the final message, not the held version, so an approve
/// (AI or person) fails the gate, never approves: the producer and the run
/// `failed`, the version `failed` (never current, not deleted), no Draft,
/// the delivery never released, exactly one Failure item (raised by the
/// store), and the verdict is not an approve.
#[test]
fn an_approve_whose_shown_version_is_not_the_held_version_fails_the_gate() {
    let r = rig();
    for (what, person) in [("an AI approve", false), ("a person's approve", true)] {
        let workflow = if person {
            "flow-out-person"
        } else {
            "flow-out-ai"
        };
        let review = if person { person_review() } else { ai_review() };
        let made = r.held(workflow, HandOffPayload::Output, review);
        assert_eq!(
            r.review_state(&made.version),
            "awaiting_review",
            "{what}: the reviewed document step's version is held"
        );
        assert_eq!(
            made.delivery.payload_document_version, None,
            "{what}: an output payload carries no version"
        );
        let current_before = r.reader().latest_document_version(DOC).unwrap();

        if person {
            let item = r.raise_item(&made);
            r.resolve(&item, Decision::Approve, None);
            r.apply(&item)
                .unwrap_or_else(|e| panic!("{what}: the apply fails the gate, not refused: {e}"));
        } else {
            r.ai_approve(&made)
                .unwrap_or_else(|e| panic!("{what}: the commit fails the gate, not refused: {e}"));
        }

        assert_eq!(r.step(&made.producer).status, "failed", "{what}");
        assert_eq!(
            r.reader().run(&made.run).unwrap().unwrap().status,
            "failed",
            "{what}"
        );
        assert_eq!(r.review_state(&made.version), "failed", "{what}");
        assert_eq!(
            r.reader().latest_document_version(DOC).unwrap(),
            current_before,
            "{what}: nothing made current"
        );
        assert_eq!(
            r.reader().document_version_text(&made.version).unwrap(),
            None,
            "{what}"
        );
        let items = r.items(&made.run);
        assert!(
            !items.iter().any(|i| i.kind == InboxKind::Draft),
            "{what}: no Draft: {items:#?}"
        );
        let failures: Vec<&InboxItemRow> = items
            .iter()
            .filter(|i| i.kind == InboxKind::Failure)
            .collect();
        assert_eq!(failures.len(), 1, "{what}: one Failure item: {items:#?}");
        let d = r.reader().delivery(&made.delivery.id).unwrap().unwrap();
        assert_ne!(d.review.as_deref(), Some("approved"), "{what}: {d:#?}");
        // A delivery into a step names its own run from its write (3.15),
        // so "never delivered" is its status: cancelled, never `delivered`.
        assert_eq!(d.status, "cancelled", "{what}: never delivered: {d:#?}");
        let v = r.verdicts(&made.run);
        assert_eq!(v.len(), 1, "{what}: {v:#?}");
        assert_ne!(v[0].verdict, "approve", "{what}: never an approve");
        assert_eq!(v[0].version_id, None, "{what}: nothing was shown");
    }
}

// ------------------------------------------------------------ round 2: the words

const TABLE: &str = "table-one";

impl Rig {
    /// A run of `workflow` whose `produce` writes one row of [`TABLE`] and
    /// a version of [`DOC`], and hands `payload` into `check` under
    /// `review`.
    fn held_writing_rows(
        &self,
        workflow: &str,
        payload: HandOffPayload,
        review: NewReview,
    ) -> Made {
        let run = self.create(
            workflow,
            &["produce", "check"],
            vec![into_check(workflow, payload, review)],
        );
        let id = self.latest(&run, "produce").id;
        self.exec(WriteCommand::StartAttempt {
            step_run_id: id.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: SEAT.into(),
                table: Some(TABLE.into()),
                document: Some(DOC.into()),
            },
            started_at: am_store::now(),
        })
        .unwrap_or_else(|e| panic!("start produce: {e}"));
        let tool_call = new_id();
        self.exec(WriteCommand::RecordToolCall {
            tool_call_id: tool_call.clone(),
            step_run_id: id.clone(),
            call_seq: 1,
            tool: "table_write".into(),
            status: "issued".into(),
        })
        .unwrap_or_else(|e| panic!("RecordToolCall: {e}"));
        self.store
            .writer()
            .apply_row_write(
                Actor::Seat {
                    seat: SEAT.into(),
                    run: Uuid::parse_str(&run).unwrap(),
                    step: "produce".into(),
                },
                RowWrite {
                    tool_call_id: tool_call,
                    step_run_id: id.clone(),
                    call_seq: 1,
                    table_id: TABLE.into(),
                    op: RowOp::Insert {
                        row_id: Uuid::now_v7(),
                        data_json: format!("{{\"ref\":\"{CANARY}\"}}"),
                    },
                    taint: Taint::Clean,
                },
            )
            .unwrap_or_else(|e| panic!("row write: {e}"));
        let call = self.reserve(&id, TEAM_LEFT);
        let version = new_id();
        self.exec(WriteCommand::SettleAndFinishDocumentStep {
            call_id: call,
            usage: None,
            step_run_id: id.clone(),
            output: held_text(workflow),
            version_id: version.clone(),
            document_id: DOC.into(),
            expected_version: self.next_number(),
            item: draft(&id),
        })
        .unwrap_or_else(|e| panic!("finish produce: {e}"));
        let delivery = self.delivery_of(&run, &id);
        Made {
            run,
            producer: id,
            version,
            delivery,
        }
    }
}

/// 3.16b round 2: the store's words for an unshown approve name what the
/// reviewer was shown. A reviewed `payload: rows:<table>` hand-off from a
/// document step showed its rows: the Failure item says rows, never "was
/// shown its output". A reviewed `payload: output` hand-off showed its
/// output: the Failure item says output.
#[test]
fn the_unshown_approve_failure_names_the_payload_kind() {
    let r = rig();
    for (what, person) in [("an AI approve", false), ("a person's approve", true)] {
        let review = || if person { person_review() } else { ai_review() };
        let approve = |made: &Made| {
            if person {
                let item = r.raise_item(made);
                r.resolve(&item, Decision::Approve, None);
                r.apply(&item)
                    .unwrap_or_else(|e| panic!("{what}: the apply fails the gate: {e}"));
            } else {
                r.ai_approve(made)
                    .unwrap_or_else(|e| panic!("{what}: the commit fails the gate: {e}"));
            }
        };
        let failure_body = |made: &Made| -> String {
            let failures: Vec<InboxItemRow> = r
                .items(&made.run)
                .into_iter()
                .filter(|i| i.kind == InboxKind::Failure)
                .collect();
            assert_eq!(failures.len(), 1, "{what}: one Failure item: {failures:#?}");
            format!("{}\n{}", failures[0].title, failures[0].body.words())
        };

        // Rows.
        let flow = if person {
            "flow-rows-person"
        } else {
            "flow-rows-ai"
        };
        let rows = r.held_writing_rows(
            flow,
            HandOffPayload::Rows {
                table_id: TABLE.into(),
            },
            review(),
        );
        assert_eq!(r.review_state(&rows.version), "awaiting_review", "{what}");
        approve(&rows);
        assert_eq!(r.review_state(&rows.version), "failed", "{what}: rows");
        let words = failure_body(&rows);
        assert!(
            !words.contains("was shown its output"),
            "{what}: a rows payload was not shown its output: {words}"
        );
        assert!(
            words.to_lowercase().contains("rows"),
            "{what}: the words name the rows it was shown: {words}"
        );
        assert!(words.contains(DOC), "{what}: names the document: {words}");

        // Output.
        let flow = if person {
            "flow-output-person"
        } else {
            "flow-output-ai"
        };
        let out = r.held(flow, HandOffPayload::Output, review());
        approve(&out);
        let words = failure_body(&out);
        assert!(
            words.to_lowercase().contains("output"),
            "{what}: the words name the output it was shown: {words}"
        );
        assert!(
            !words.to_lowercase().contains("rows"),
            "{what}: an output payload showed no rows: {words}"
        );
    }
}
