//! Epic 3 story 16b at the engine: the owner's document hold (owner,
//! 2026-12-03, verbatim: "hold a reviewed document step. Its version is
//! saved as "awaiting review", shown to the reviewer, never current, never
//! handed off or read by later steps until approved. On approve it becomes
//! current and raises its Draft. On return or fail it stays in history
//! marked as such, never deleted."; AD-8, AD-29 "Held versions", AD-42),
//! and 3.16a's residual: an over-long first reviewer reply is journaled as
//! its sha256 hex in the repair call's `Reply` prompt part too.
//!
//! The API these tests pin (tester, 2026-12-03; see
//! `crates/am-store/tests/document_hold.rs`):
//!
//! ```text
//! DocumentVersionRecord.review: String   // unreviewed | awaiting_review | approved | returned | failed
//! Reader::latest_document_version(doc)   // the newest current version (unreviewed | approved)
//! Reader::run_document_version(run, doc) // a run's version: its latest approved or unreviewed
//! Reader::document_version_text(id)      // None unless unreviewed | approved
//! ```
//!
//! The engine still numbers a new version after every version (held ones
//! too): a second writer of the document while one is held writes the next
//! number with no `StaleVersion`.
//!
//! Generic ids only (AD-23). FakeLlm only; no network.
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/review.rs"]
mod review;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, ChatRequest, Decision, EventSink, HumanActor, InboxKind,
    LlmProvider, ModelCapabilities, ProviderError, REVIEWER_HAT,
};
use am_engine::run::{ReviewPlan, RunOutcome, RunPlan, continue_run, run_plan};
use am_store::{JOURNAL_ENTRY_LIMIT, PromptSlot, Reader};
use am_testkit::FakeLlm;
use handoff::*;
use review::*;
use sha2::{Digest, Sha256};
use support::*;
use tokio_util::sync::CancellationToken;

/// The receiving step of the producer's version (team [`OTHER_TEAM`]).
const RECEIVER: &str = "take";

/// What the document journal held when a [`Probe`] model was called.
#[derive(Debug, Clone)]
struct Held {
    /// Every version of [`DOCUMENT`]: (number, review state).
    versions: Vec<(i64, String)>,
    /// `latest_document_version`.
    current: Option<i64>,
    /// `document_version_text` of every version, in number order.
    texts: Vec<Option<String>>,
    /// Draft items in the journal.
    drafts: usize,
    /// The journal (steps, items).
    journal: Journal,
}

/// A provider that reads the document journal through its own read-only
/// connection when it is called, then plays its `FakeLlm`'s next turn.
struct Probe {
    db: PathBuf,
    llm: Arc<FakeLlm>,
    seen: Mutex<Vec<Held>>,
}

impl Probe {
    fn new(db: &Path, llm: Arc<FakeLlm>) -> Arc<Probe> {
        Arc::new(Probe {
            db: db.to_path_buf(),
            llm,
            seen: Mutex::new(Vec::new()),
        })
    }

    fn seen(&self) -> Vec<Held> {
        self.seen.lock().unwrap().clone()
    }

    fn requests(&self) -> Vec<ChatRequest> {
        self.llm.requests()
    }
}

fn held_now(db: &Path) -> Held {
    let reader = Reader::open(db).unwrap();
    let all = reader.document_versions(DOCUMENT).unwrap();
    let journal = journal(db);
    Held {
        versions: all.iter().map(|v| (v.version, v.review.clone())).collect(),
        current: reader.latest_document_version(DOCUMENT).unwrap(),
        texts: all
            .iter()
            .map(|v| reader.document_version_text(&v.id).unwrap())
            .collect(),
        drafts: journal
            .items
            .iter()
            .filter(|i| i.kind == InboxKind::Draft)
            .count(),
        journal,
    }
}

impl LlmProvider for Probe {
    fn reports_off_this_mac(&self, model: &str) -> bool {
        self.llm.reports_off_this_mac(model)
    }
    fn account_id(&self) -> String {
        "probe".into()
    }
    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.llm.capabilities(model)
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        self.llm.check_file_parts(request)
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        self.seen.lock().unwrap().push(held_now(&self.db));
        self.llm.stream(request, cancel, sink)
    }
}

/// [`PRODUCER`] versions [`DOCUMENT`] on `producer` and hands the version
/// into [`RECEIVER`] (team [`OTHER_TEAM`], on `receiver`) under `review`.
fn document_flow(
    producer: Arc<dyn LlmProvider>,
    receiver: Arc<dyn LlmProvider>,
    review: ReviewPlan,
) -> RunPlan {
    with_review(
        plan(vec![
            documenting(step(PRODUCER, producer), DOCUMENT),
            received(step(RECEIVER, receiver)),
        ]),
        into_step(PRODUCER, RECEIVER, &[OTHER_TEAM], document_payload()),
        review,
    )
}

fn states(db: &Path) -> Vec<(i64, String)> {
    versions(db)
        .into_iter()
        .map(|v| (v.version, v.review))
        .collect()
}

fn drafts_of(j: &Journal) -> Vec<am_store::InboxItemRow> {
    j.items
        .iter()
        .filter(|i| i.kind == InboxKind::Draft)
        .cloned()
        .collect()
}

/// Every request of `llm` as text.
fn said(requests: &[ChatRequest]) -> String {
    requests.iter().map(|r| format!("{r:?}")).collect()
}

// ------------------------------------------------------------ later readers

/// A person reviews the producer's version, so the run waits: the producer
/// is `waiting_review`, the version `awaiting_review`, no Draft; the
/// receiving step never starts; `latest_document_version`, the run's
/// version and the Markdown reader see nothing. A second workflow's
/// document step writing the same document meanwhile (its `write_document`
/// base) reads nothing of it, numbers its own version after it (2, no
/// stale refusal) and its later step reads only its own version.
#[tokio::test]
async fn an_awaiting_version_is_not_read_by_a_later_step_a_document_read_or_write_documents_base() {
    let p = project();
    let receiver = texts(&[TAKEN]);
    let held = document_flow(
        texts(&[FIRST_DRAFT]),
        receiver.clone(),
        person_review(PRODUCER, 2, None),
    );
    let out = drive(&p.store, &held).await;
    assert_eq!(out.status, "waiting_human", "{out:?}");

    let j = journal(&p.db);
    assert_eq!(
        j.attempt(PRODUCER, 1).status,
        "waiting_review",
        "a reviewed document producer waits, never `succeeded`"
    );
    assert!(never_started(&j, RECEIVER));
    assert_eq!(receiver.calls(), 0);
    assert_eq!(states(&p.db), vec![(1, "awaiting_review".to_string())]);
    let reader = Reader::open(&p.db).unwrap();
    let v1 = versions(&p.db).remove(0);
    assert_eq!(reader.latest_document_version(DOCUMENT).unwrap(), None);
    assert_eq!(reader.document_version_text(&v1.id).unwrap(), None);
    assert_eq!(
        reader.run_document_version(&out.run_id, DOCUMENT).unwrap(),
        None
    );
    assert!(drafts_of(&j).is_empty(), "no Draft: {:#?}", j.items);
    drop(reader);

    // Another workflow writes the same document, then a later step reads
    // the previous step's output.
    let writer = texts(&[SECOND_DRAFT]);
    let after = texts(&["read it"]);
    let other = RunPlan {
        workflow: "wf-other".into(),
        ..plan(vec![
            documenting(step("rewrite", writer.clone()), DOCUMENT),
            step("later", after.clone()),
        ])
    };
    let out2 = drive(&p.store, &other).await;
    assert_eq!(out2.status, "succeeded", "{out2:?}");
    assert!(
        !said(&writer.requests()).contains(FIRST_DRAFT),
        "the writer's base holds no awaiting version"
    );
    assert!(
        !said(&after.requests()).contains(FIRST_DRAFT),
        "a later step reads no awaiting version"
    );
    assert_eq!(
        states(&p.db),
        vec![
            (1, "awaiting_review".to_string()),
            (2, "unreviewed".to_string())
        ]
    );
    let reader = Reader::open(&p.db).unwrap();
    assert_eq!(reader.latest_document_version(DOCUMENT).unwrap(), Some(2));
    let j = journal(&p.db);
    let drafts = drafts_of(&j);
    assert_eq!(drafts.len(), 1, "only the unreviewed version's Draft");
    assert!(
        drafts[0].title.contains("version 2"),
        "{:?}",
        drafts[0].title
    );
    assert_eq!(
        reader
            .run_document_version(&out2.run_id, DOCUMENT)
            .unwrap()
            .map(|v| v.version),
        Some(2)
    );
    assert_eq!(
        reader.document_version_text(&v1.id).unwrap(),
        None,
        "still held"
    );
}

// ------------------------------------------------------------ the reviewer

/// An AI reviewer reads the awaiting version through its hand-off input
/// (fenced under the delivery's label); when it is called the version is
/// `awaiting_review`, not current, unreadable by the Markdown reader, no
/// Draft exists and the receiver has not started. After its approve the
/// version is `approved` and current, the producer `succeeded`, one Draft,
/// and only then does the receiver read it.
#[tokio::test]
async fn the_reviewer_sees_the_awaiting_version_through_the_hand_off_input_only() {
    let p = project();
    let producer = texts(&[FIRST_DRAFT]);
    let receiver = texts(&[TAKEN]);
    let checker = Probe::new(&p.db, says_in_turn(&[approve()]));
    let plan = document_flow(
        producer.clone(),
        receiver.clone(),
        ai_review(PRODUCER, checker.clone(), 2, None),
    );
    let out = drive(&p.store, &plan).await;
    assert_eq!(out.status, "succeeded", "{out:?}");

    let seen = checker.seen();
    assert_eq!(seen.len(), 1);
    let at = &seen[0];
    assert_eq!(at.versions, vec![(1, "awaiting_review".to_string())]);
    assert_eq!(at.current, None, "not current while reviewed");
    assert_eq!(at.texts, vec![None], "no document read while reviewed");
    assert_eq!(at.drafts, 0, "no Draft before approve");
    assert_eq!(at.journal.attempt(PRODUCER, 1).status, "waiting_review");
    assert!(never_started(&at.journal, RECEIVER), "the receiver waits");

    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    let request = &checker.requests()[0];
    assert_eq!(
        fenced(&user_parts(request), &d.label),
        FIRST_DRAFT,
        "the reviewer reads the version through its hand-off input"
    );
    assert!(
        !said(&producer.requests()).contains(FIRST_DRAFT),
        "no other request carried it before approve"
    );

    let j = journal(&p.db);
    assert_eq!(j.attempt(PRODUCER, 1).status, "succeeded");
    assert_eq!(states(&p.db), vec![(1, "approved".to_string())]);
    let reader = Reader::open(&p.db).unwrap();
    assert_eq!(reader.latest_document_version(DOCUMENT).unwrap(), Some(1));
    let v1 = versions(&p.db).remove(0);
    assert_eq!(
        reader.document_version_text(&v1.id).unwrap().as_deref(),
        Some(FIRST_DRAFT)
    );
    let drafts = drafts_of(&j);
    assert_eq!(drafts.len(), 1, "{:#?}", j.items);
    assert_eq!(
        drafts[0].payload.as_deref(),
        Some(j.attempt(PRODUCER, 1).id.as_str())
    );
    assert_eq!(receiver.calls(), 1, "the receiver reads it after approve");
    assert!(said(&receiver.requests()).contains(FIRST_DRAFT));
}

// ------------------------------------------------------------ loop-back

/// A return marks version 1 `returned`; the producer's attempt 2 writes
/// version 2, held `awaiting_review` (no Draft, not current) while the
/// reviewer reads it; the approve makes version 2 `approved` and current
/// with one Draft naming version 2; version 1 stays in history `returned`
/// and is never read by the receiver.
#[tokio::test]
async fn a_loop_back_after_a_return_writes_a_new_held_version() {
    let p = project();
    let producer = texts(&[FIRST_DRAFT, SECOND_DRAFT]);
    let receiver = texts(&[TAKEN]);
    let checker = Probe::new(
        &p.db,
        says_in_turn(&[returned("Tighten the summary."), approve()]),
    );
    let plan = document_flow(
        producer.clone(),
        receiver.clone(),
        ai_review(PRODUCER, checker.clone(), 2, None),
    );
    let out = drive(&p.store, &plan).await;
    assert_eq!(out.status, "succeeded", "{out:?}");

    let seen = checker.seen();
    assert_eq!(seen.len(), 2, "two reviews");
    assert_eq!(seen[0].versions, vec![(1, "awaiting_review".to_string())]);
    let second = &seen[1];
    assert_eq!(
        second.versions,
        vec![
            (1, "returned".to_string()),
            (2, "awaiting_review".to_string())
        ],
        "the loop-back writes a new held version"
    );
    assert_eq!(second.current, None);
    assert_eq!(second.texts, vec![None, None]);
    assert_eq!(second.drafts, 0);
    assert_eq!(second.journal.attempt(PRODUCER, 1).status, "looped_back");
    assert_eq!(second.journal.attempt(PRODUCER, 2).status, "waiting_review");

    assert_eq!(
        states(&p.db),
        vec![(1, "returned".to_string()), (2, "approved".to_string())]
    );
    let reader = Reader::open(&p.db).unwrap();
    assert_eq!(reader.latest_document_version(DOCUMENT).unwrap(), Some(2));
    assert_eq!(
        reader
            .run_document_version(&out.run_id, DOCUMENT)
            .unwrap()
            .map(|v| v.version),
        Some(2)
    );
    let all = versions(&p.db);
    assert_eq!(reader.document_version_text(&all[0].id).unwrap(), None);
    let j = journal(&p.db);
    let drafts = drafts_of(&j);
    assert_eq!(drafts.len(), 1, "{:#?}", j.items);
    assert_eq!(
        drafts[0].payload.as_deref(),
        Some(j.attempt(PRODUCER, 2).id.as_str())
    );
    assert!(
        drafts[0].title.contains("version 2"),
        "{:?}",
        drafts[0].title
    );
    // Two deliveries: attempt 1's (returned, superseded) and attempt 2's
    // (approved); the approved one carries version 2.
    let sent: Vec<_> = deliveries(&p.db, &out.run_id)
        .into_iter()
        .filter(|d| d.from_step == PRODUCER)
        .collect();
    assert_eq!(sent.len(), 2, "{sent:#?}");
    let d = sent
        .iter()
        .find(|d| d.review.as_deref() == Some("approved"))
        .expect("attempt 2's approved delivery");
    assert_eq!(
        d.payload_document_version.as_deref(),
        Some(all[1].id.as_str())
    );
    let taken = said(&receiver.requests());
    assert!(taken.contains(SECOND_DRAFT));
    assert!(
        !taken.contains(FIRST_DRAFT),
        "a returned version is never read"
    );
}

// ------------------------------------------------------------ repair prompt

/// 3.16a residual (round 2, item 4): the reviewer's first reply is longer
/// than `JOURNAL_ENTRY_LIMIT`. The repair call's `Reply` prompt part is
/// journaled as that reply's sha256 hex, never the reply; no store error;
/// the model is asked twice (the reply and its one repair), each call
/// settled once, none sent again.
#[tokio::test]
async fn an_over_long_first_reply_is_journaled_as_its_hash_in_the_repair_prompt() {
    let p = project();
    let huge = format!(
        "{{\"verdict\":\"approve\",\"note\":\"{}\"}}",
        "x".repeat(JOURNAL_ENTRY_LIMIT + 16)
    );
    let checker = says_in_turn(&[huge.clone(), approve()]);
    let plan = ai_flow(texts(&[FIRST_DRAFT]), checker.clone(), 2);

    let out: RunOutcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .unwrap_or_else(|e| panic!("the drive returns an outcome, never a store error: {e}"));
    assert_eq!(out.status, "waiting_human", "{out:?}");
    assert_eq!(checker.calls(), 2, "the reply and its one repair");

    let j = journal(&p.db);
    let review = &reviews_of(&j, PRODUCER)[0];
    let calls = j.calls_of(&review.id);
    assert_eq!(calls.len(), 2, "{calls:#?}");
    for c in &calls {
        assert!(c.settled, "settled: {c:#?}");
        assert_ne!(c.status, "lost", "{c:#?}");
    }
    let replies: Vec<_> = j
        .parts_of(&review.id)
        .into_iter()
        .filter(|part| part.slot == PromptSlot::Reply)
        .collect();
    assert_eq!(
        replies.len(),
        1,
        "one Reply part, on the repair: {replies:#?}"
    );
    let hash = hex::encode(Sha256::digest(huge.as_bytes()));
    assert_eq!(
        replies[0].text.as_deref(),
        Some(hash.as_str()),
        "the repair's Reply part is the reply's sha256 hex ({} bytes journaled)",
        replies[0].text.as_ref().map_or(0, |t| t.len())
    );
    let everything: String = j
        .parts_of(&review.id)
        .into_iter()
        .filter_map(|part| part.text)
        .collect();
    assert!(
        !everything.contains(&"x".repeat(1024)),
        "the reply is never journaled whole"
    );
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "approve");
}

// ------------------------------------------------------------ review fixes

/// Review fix (HIGH; owner, 2026-12-03: "On return or fail it stays in
/// history marked as such"): a reviewed document producer whose hand-off
/// is refused at its commit fails. The producer hands its version into
/// [`RECV_WF`] under an AI review, then a person's gate follows. Attempt 1
/// is approved and its receiving run starts; the gate's Return re-runs
/// the producer, and attempt 2's hand-off is refused (`already_started`:
/// one receiving run per sending step). Attempt 2 is `failed` with exactly
/// one Failure item, the run `failed` (never `succeeded`), version 2
/// `failed`, version 1 still current, no second review, and no step after
/// the producer starts on attempt 2's output.
#[tokio::test]
async fn a_reviewed_document_producer_refused_at_its_commit_fails_the_run() {
    let p = project();
    let producer = texts(&[FIRST_DRAFT, SECOND_DRAFT]);
    let checker = says_in_turn(&[approve()]);
    let sending = with_review(
        plan(vec![
            documenting(step(PRODUCER, producer.clone()), DOCUMENT),
            gate(GATE, never()),
        ]),
        into_workflow(PRODUCER, document_payload()),
        ai_review(PRODUCER, checker.clone(), 2, None),
    );
    let waiting = drive(&p.store, &sending).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    assert_eq!(states(&p.db), vec![(1, "approved".to_string())]);

    // Attempt 1's receiving run starts.
    deliver(&p.db);
    let take = texts(&[TAKEN]);
    start_receiver(&p.store, &receiving(vec![step(TAKER, take.clone())]))
        .await
        .expect("an outcome");
    assert_eq!(take.calls(), 1, "the receiving run started");

    // The gate returns: the producer runs again.
    let item = waiting.item.clone().expect("the gate's item");
    p.store
        .writer()
        .resolve_inbox_item(
            HumanActor::new("owner", REVIEWER_HAT),
            &item,
            Decision::Return,
            Some("again".into()),
        )
        .unwrap_or_else(|e| panic!("Return on {item}: {e}"));
    let out = continue_run(
        &p.store,
        &waiting.run_id,
        &sending,
        CancellationToken::new(),
    )
    .await
    .unwrap_or_else(|e| panic!("continue: {e}"));

    let j = journal(&p.db);
    let second = j.attempt(PRODUCER, 2);
    assert_eq!(
        second.status, "failed",
        "a reviewed document producer refused at its commit fails, never `succeeded`"
    );
    assert_eq!(out.status, "failed", "{out:?}");
    assert_eq!(sender_run(&p.db).status, "failed");
    let on_second: Vec<_> = failures(&j)
        .into_iter()
        .filter(|i| i.step_run_id.as_deref() == Some(&second.id[..]))
        .collect();
    assert_eq!(
        on_second.len(),
        1,
        "exactly one Failure item: {on_second:#?}"
    );
    assert_eq!(
        states(&p.db),
        vec![(1, "approved".to_string()), (2, "failed".to_string())]
    );
    let reader = Reader::open(&p.db).unwrap();
    assert_eq!(
        reader.latest_document_version(DOCUMENT).unwrap(),
        Some(1),
        "version 1 stays current"
    );
    assert_eq!(
        reader
            .document_version_text(&versions(&p.db)[1].id)
            .unwrap(),
        None
    );
    assert_eq!(reviews_of(&j, PRODUCER).len(), 1, "no second review");
    assert_eq!(checker.calls(), 1);
    assert!(
        j.attempts(GATE)
            .iter()
            .filter(|s| s.attempt > 1)
            .all(|s| s.started_at.is_none()),
        "no step after the producer starts on attempt 2's output: {:#?}",
        j.attempts(GATE)
    );
    assert_eq!(receiver_runs(&p.db).len(), 1, "no second receiving run");
    assert_eq!(take.calls(), 1);
    assert_eq!(drafts_of(&j).len(), 1, "only version 1's Draft");
}

// ------------------------------------------------------------ 3.16b (b) at run time

/// 3.16b owner item (b) at run time (AD-42 "Approve makes current what was
/// seen"): a plan forced past validation whose document step hands off
/// `payload: output` under a review (AI or person) is refused before
/// `CreateRun`: an error in words naming the step and `payload:
/// document:`, no run and no step run, exactly one audit entry, no
/// document version, no model called. The same plan with the document
/// payload runs.
#[tokio::test]
async fn a_reviewed_output_hand_off_from_a_document_step_is_refused_at_run_time() {
    for person in [false, true] {
        let what = if person {
            "a person's review"
        } else {
            "an AI review"
        };
        let p = project();
        let producer = texts(&[FIRST_DRAFT]);
        let receiver = texts(&[TAKEN]);
        let checker = says_in_turn(&[approve()]);
        let review = if person {
            person_review(PRODUCER, 2, None)
        } else {
            ai_review(PRODUCER, checker.clone(), 2, None)
        };
        let forced = with_review(
            plan(vec![
                documenting(step(PRODUCER, producer.clone()), DOCUMENT),
                received(step(RECEIVER, receiver.clone())),
            ]),
            into_step(
                PRODUCER,
                RECEIVER,
                &[OTHER_TEAM],
                am_store::HandOffPayload::Output,
            ),
            review,
        );

        let refused = run_plan(
            &p.store,
            owner(),
            "manual",
            &forced,
            CancellationToken::new(),
        )
        .await;

        let words = match refused {
            Err(e) => e.to_string(),
            Ok(out) => panic!("{what}: refused before CreateRun, but it ran: {out:?}"),
        };
        assert!(words.contains(PRODUCER), "{what}: names the step: {words}");
        assert!(
            words.contains("payload: document:"),
            "{what}: names the fix: {words}"
        );
        let j = journal(&p.db);
        assert!(j.runs.is_empty(), "{what}: no run: {:#?}", j.runs);
        assert!(j.steps.is_empty(), "{what}: no step run");
        assert_eq!(j.audit.len(), 1, "{what}: one audit entry: {:#?}", j.audit);
        assert!(versions(&p.db).is_empty(), "{what}: no version");
        assert_eq!(
            producer.calls() + receiver.calls() + checker.calls(),
            0,
            "{what}: no model called"
        );
    }

    // The document payload under the same review runs (the producer waits).
    let p = project();
    let ok = document_flow(
        texts(&[FIRST_DRAFT]),
        texts(&[TAKEN]),
        person_review(PRODUCER, 2, None),
    );
    let out = drive(&p.store, &ok).await;
    assert_eq!(out.status, "waiting_human", "{out:?}");
}

// ------------------------------------------------------------ 3.16b round 2: a queued start

/// 3.16b round 2 (AD-42 "Approve makes current what was seen"): a run 3.8
/// queued (a manual run queued behind an active run) and started later by
/// `start_queued` on a plan whose document step hands off `payload:
/// output` under a review (AI or person) is refused as `run_plan` refuses
/// it: no step starts, no model is called, no document version is written,
/// exactly one `handoff.refused` audit entry, and the queued run ends
/// `cancelled` (as the queued start's other refusals end it).
#[tokio::test]
async fn a_queued_start_of_a_reviewed_output_hand_off_from_a_document_step_is_refused() {
    for person in [false, true] {
        let what = if person {
            "a person's review"
        } else {
            "an AI review"
        };
        let p = project();
        let producer = texts(&[FIRST_DRAFT]);
        let receiver = texts(&[TAKEN]);
        let checker = says_in_turn(&[approve()]);
        let review = if person {
            person_review(PRODUCER, 2, None)
        } else {
            ai_review(PRODUCER, checker.clone(), 2, None)
        };
        let forced = with_review(
            plan(vec![
                documenting(step(PRODUCER, producer.clone()), DOCUMENT),
                received(step(RECEIVER, receiver.clone())),
            ]),
            into_step(
                PRODUCER,
                RECEIVER,
                &[OTHER_TEAM],
                am_store::HandOffPayload::Output,
            ),
            review,
        );
        let queued = am_store::new_id();
        p.store
            .writer()
            .exec(
                owner(),
                am_store::WriteCommand::QueueRun {
                    run_id: queued.clone(),
                    workflow: forced.workflow.clone(),
                    origin: "manual".into(),
                },
            )
            .unwrap_or_else(|e| panic!("{what}: QueueRun: {e}"));
        let audit_before = journal(&p.db).audit.len();

        let started =
            am_engine::run::start_queued(&p.store, &forced, CancellationToken::new()).await;

        match &started {
            Ok(Some(out)) => {
                assert_eq!(out.run_id, queued, "{what}: {out:?}");
                assert_eq!(
                    out.status, "cancelled",
                    "{what}: refused, never run: {out:?}"
                );
            }
            Ok(None) => panic!("{what}: the queued run was not taken up"),
            Err(e) => panic!("{what}: an outcome in words, not an error: {e}"),
        }
        assert_eq!(
            producer.calls() + receiver.calls() + checker.calls(),
            0,
            "{what}: no model called"
        );
        let reader = Reader::open(&p.db).unwrap();
        assert_eq!(
            reader.run(&queued).unwrap().unwrap().status,
            "cancelled",
            "{what}"
        );
        let steps = reader.steps(&queued).unwrap();
        assert!(
            steps.iter().all(|s| s.started_at.is_none()),
            "{what}: no step runs: {steps:#?}"
        );
        assert!(versions(&p.db).is_empty(), "{what}: no version");
        let j = journal(&p.db);
        assert_eq!(
            j.entries("handoff.refused").len(),
            1,
            "{what}: one handoff.refused: {:#?}",
            &j.audit[audit_before..]
        );
    }
}
