//! Epic 3 story 15, the sender's stop (DR-246; AD-8, AD-20, AD-41; plan
//! matrix rows 15 and 16, D9; owner Q6 (a) with the owner's addition: a
//! started receiving run keeps going, pending deliveries and never-started
//! queued receiving runs end with the sender's `StopRun`, and the stop
//! lists the receiving runs already started through
//! `Reader::started_hand_off_runs`).
//!
//! The stop is one Human `StopRun` (`agentic stop`'s direct path on a
//! killed run, or the run's cancel token as 3.11's watcher cancels it).
//! FakeLlm only. Written before the hand-off exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/fanout.rs"]
mod fanout;

#[path = "support/handoff.rs"]
mod handoff;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EventSink, LlmProvider, ModelCapabilities,
    ProviderError, StopReason,
};
use am_engine::run::{RunPlan, StepPlan, run_plan};
use am_store::{HandOffPayload, Reader, StopBy, Store, WriteCommand};
use am_testkit::{FakeLlm, ScriptedTurn};
use fanout::*;
use handoff::*;
use support::*;
use tokio_util::sync::CancellationToken;

/// The person's `agentic stop` of `run`, through the store (no live
/// holder: the run was killed).
fn stop(db: &Path, run: &str) {
    Store::open(db)
        .unwrap()
        .writer()
        .exec(
            owner(),
            WriteCommand::StopRun {
                run_id: run.into(),
                calls: vec![],
                by: StopBy::Direct,
                nonce: None,
            },
        )
        .unwrap_or_else(|e| panic!("stop {run}: {e}"));
}

/// The sending run of E15 and E17: `send` hands its output to `wf-recv`,
/// then `after` runs.
fn sending(after: Arc<dyn LlmProvider>) -> RunPlan {
    sending_to_workflow(
        step(SENDER, texts(&[SENT])),
        Some(step(AFTER, after)),
        HandOffPayload::Output,
    )
}

/// After the stop nothing is delivered or started: no pending delivery,
/// `deliver_pending` queues nothing, a queued start finds nothing, a
/// resume of the sender starts nothing, and the receiver's model is never
/// called; every run of `wf-recv` is `cancelled`.
async fn nothing_starts(db: &Path, run: &str) {
    assert!(
        Reader::open(db)
            .unwrap()
            .pending_hand_offs()
            .unwrap()
            .is_empty(),
        "no pending delivery"
    );
    assert!(deliver(db).is_empty(), "nothing delivered after the stop");
    let take = texts(&[TAKEN]);
    let store = Store::open(db).unwrap();
    let started = start_receiver(&store, &receiving(vec![step(TAKER, take.clone())])).await;
    assert!(started.is_none(), "{started:?}");
    let resumed = am_engine::resume::resume_run(
        &store,
        run,
        &sending(texts(&["never"])),
        CancellationToken::new(),
        owner(),
    )
    .await;
    if let Ok(r) = &resumed {
        assert_eq!(r.outcome.status, "cancelled", "{r:?}");
    }
    assert!(deliver(db).is_empty());
    assert_eq!(take.calls(), 0);
    for r in receiver_runs(db) {
        assert_eq!(r.status, "cancelled", "{r:?}");
    }
}

/// E15 (matrix row 15, DR-246): two kills right after the sending commit.
/// (a) Before `DeliverHandOff`: the stop marks the delivery `cancelled`.
/// (b) After it: the stop cancels the queued receiving run that never
/// started. Either way nothing is delivered or started afterwards.
#[tokio::test]
async fn a_stop_after_the_sending_commit_cancels_the_pending_delivery_and_nothing_starts_on_resume()
{
    // (a) the delivery is still pending.
    let p = project();
    let run = kill_on(&p.db, &sending(texts(&["after"])), |r: &Reader| {
        r.runs()
            .unwrap()
            .iter()
            .any(|run| !r.deliveries_of_run(&run.id).unwrap().is_empty())
    })
    .await;
    assert_eq!(delivery_from(&p.db, &run, SENDER).status, "pending");
    assert!(receiver_runs(&p.db).is_empty());

    stop(&p.db, &run);

    assert_eq!(sender_run(&p.db).status, "cancelled");
    assert_eq!(delivery_from(&p.db, &run, SENDER).status, "cancelled");
    assert!(!journal(&p.db).entries("handoff.cancelled").is_empty());
    nothing_starts(&p.db, &run).await;
    assert!(receiver_runs(&p.db).is_empty(), "no run was ever made");

    // (b) the receiving run is queued, never started.
    let p = project();
    let run = kill_on(&p.db, &sending(texts(&["after"])), |r: &Reader| {
        !r.queued_runs(RECV_WF).unwrap().is_empty()
    })
    .await;
    let queued = receiver_runs(&p.db);
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].status, "queued");

    stop(&p.db, &run);

    assert_eq!(sender_run(&p.db).status, "cancelled");
    let after = receiver_runs(&p.db);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].status, "cancelled", "never started, so cancelled");
    nothing_starts(&p.db, &run).await;
}

const STREAMED: &str = "partial words of a branch reading the payload";

/// A model that streams one delta, writes `marker`, then waits until
/// cancelled.
fn streaming(marker: &Path) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text(STREAMED).hang_after(1, marker),
    ]))
}

/// E16 (matrix row 16): a stop while the three branches read a delivered
/// payload ends the run `cancelled` as 3.14's `StopRun` does; the delivery
/// stays `delivered` (once), each branch journaled the one delivery once,
/// and nothing is re-delivered or started afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_mid_fan_out_of_a_delivered_payload_follows_3_14_and_re_delivers_nothing() {
    let p = project();
    let markers: Vec<PathBuf> = SEATS
        .iter()
        .map(|s| p.dir.path().join(format!("{s}.hung")))
        .collect();
    let branches: Vec<StepPlan> = SEATS
        .iter()
        .zip(&markers)
        .map(|(seat, m)| received(branch(seat, streaming(m))))
        .collect();
    let gather = answers("never");
    let plan = RunPlan {
        fan_outs: vec![am_engine::run::FanOutPlan {
            step: FAN.into(),
            branches: branches.clone(),
            max_parallel: 4,
            join: Some(all(&SEATS)),
        }],
        hand_offs: vec![into_step(
            SENDER,
            FAN,
            &[OTHER_TEAM],
            HandOffPayload::Output,
        )],
        ..support::plan(vec![
            step(SENDER, texts(&[SENT])),
            branches[0].clone(),
            received(fan_in(gather.clone())),
        ])
    };
    let token = CancellationToken::new();
    let stopper = {
        let token = token.clone();
        let markers = markers.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            while !markers.iter().all(|m| m.exists()) {
                assert!(started.elapsed() < Duration::from_secs(30), "never hung");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            token.cancel();
        })
    };

    let outcome = run_plan(&p.store, owner(), "manual", &plan, token)
        .await
        .unwrap();
    stopper.await.unwrap();

    assert_eq!(outcome.status, "cancelled", "{outcome:?}");
    let sent = deliveries(&p.db, &outcome.run_id);
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert_eq!(sent[0].status, "delivered", "a delivered payload stays");
    let j = journal(&p.db);
    for seat in SEATS {
        let b = branch_row(&j, seat);
        assert_eq!(b.status, "cancelled", "{seat}");
        assert_eq!(handoff_inputs(&j, &b.id).len(), 1, "{seat}");
    }
    assert_eq!(gather.calls(), 0);
    assert!(deliver(&p.db).is_empty(), "nothing re-delivered");
    assert!(receiver_runs(&p.db).is_empty());
    let again = journal(&p.db);
    assert_eq!(again.inputs, j.inputs);
    assert_eq!(deliveries(&p.db, &outcome.run_id), sent);
}

/// A model that writes `marker` when called, then answers `text` once
/// `release` exists (whatever the cancel says).
struct Held {
    marker: PathBuf,
    release: PathBuf,
    text: String,
}

impl LlmProvider for Held {
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        false
    }
    fn account_id(&self) -> String {
        "held".into()
    }
    fn capabilities(&self, _model: &str) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    fn check_file_parts(&self, _request: &ChatRequest) -> Result<(), ProviderError> {
        Ok(())
    }
    fn stream(
        &self,
        _request: ChatRequest,
        _cancel: Arc<dyn CancelSignal>,
        _sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let (marker, release, text) =
            (self.marker.clone(), self.release.clone(), self.text.clone());
        Box::pin(async move {
            std::fs::write(&marker, b"called").unwrap();
            let started = Instant::now();
            while !release.exists() {
                assert!(
                    started.elapsed() < Duration::from_secs(30),
                    "never released"
                );
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Ok(ChatOutcome {
                text,
                tool_calls: vec![],
                usage: None,
                stop: StopReason::EndTurn,
                reasoning_chars: 0,
            })
        })
    }
}

/// E17 (owner Q6 (a) and addition): the receiving run is started and its
/// model is mid-call when the person stops the sending run. The sender
/// ends `cancelled`; the receiving run is still `running` after the stop
/// and then succeeds on its own; `started_hand_off_runs(sender)` lists it
/// (its id and workflow), and its delivery stays `delivered`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_started_receiving_run_and_the_senders_stop() {
    let p = project();
    let run = kill_on(&p.db, &sending(texts(&["after"])), |r: &Reader| {
        !r.queued_runs(RECV_WF).unwrap().is_empty()
    })
    .await;
    let recv_id = receiver_runs(&p.db)[0].id.clone();
    let marker = p.dir.path().join("receiver.called");
    let release = p.dir.path().join("receiver.release");
    let held = Arc::new(Held {
        marker: marker.clone(),
        release: release.clone(),
        text: TAKEN.into(),
    });

    let db = p.db.clone();
    let sender = run.clone();
    let stopper = tokio::spawn(async move {
        let started = Instant::now();
        while !marker.exists() {
            assert!(started.elapsed() < Duration::from_secs(30), "never called");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        stop(&db, &sender);
        let reader = Reader::open(&db).unwrap();
        let at_stop: Vec<(String, String)> = reader
            .runs()
            .unwrap()
            .into_iter()
            .map(|r| (r.id, r.status))
            .collect();
        let listed = reader.started_hand_off_runs(&sender).unwrap();
        std::fs::write(&release, b"go").unwrap();
        (at_stop, listed)
    });

    let got = start_receiver(&p.store, &receiving(vec![step(TAKER, held)]))
        .await
        .expect("the queued run starts");
    let (at_stop, listed) = stopper.await.unwrap();

    let status_at_stop = |id: &str| {
        at_stop
            .iter()
            .find(|(r, _)| r == id)
            .map(|(_, s)| s.clone())
            .unwrap()
    };
    assert_eq!(status_at_stop(&run), "cancelled");
    assert_eq!(status_at_stop(&recv_id), "running", "it keeps going");
    assert_eq!(listed.len(), 1, "{listed:#?}");
    assert_eq!(listed[0].id, recv_id);
    assert_eq!(listed[0].workflow, RECV_WF);
    assert_eq!(got.run_id, recv_id);
    assert_eq!(got.status, "succeeded", "{got:?}");
    let reader = Reader::open(&p.db).unwrap();
    assert_eq!(reader.run(&recv_id).unwrap().unwrap().status, "succeeded");
    assert_eq!(delivery_from(&p.db, &run, SENDER).status, "delivered");
    assert!(deliver(&p.db).is_empty());
}
