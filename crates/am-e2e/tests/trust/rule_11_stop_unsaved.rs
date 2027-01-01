//! Trust test, epic connectors-sources story 32 (DR-586, DR-589; AD-20;
//! RULE-11): Stop all in the app when its flag cannot be written.
//!
//! - The answer says that everything is stopped now, that the stop could not
//!   be saved, that it will not hold after a restart, and that only a restart
//!   ends it; `GET /api/v1/stop` says that it holds.
//! - The app's release cannot end it, alone (refused) or together with a stop
//!   that was saved (that one is released, and the words say what still
//!   holds).
//! - A stop that was saved, and its release, say nothing of it.
//! - Story 39 (DR-611): an event that arrives while it holds queues no run.
//! - Story 42 (DR-621): while the runs queued before it are not cancelled, the
//!   words say that they can start after a restart.
//! - Story 46 (DR-628): a queued run that a hand-off made is one of them.
//! - Story 65 (DR-648): so is a hand-off that made no run yet, and (option B)
//!   an interrupted run whose hand-off is held for an AI review.
//!
//! On 3.2's server rig with the project's writer (no run driver). No network
//! beyond 127.0.0.1.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

use am_store::WriteCommand;
use inbox::with_project_writer;
use serde_json::Value;
use server::{Resp, Rig, Session, TOKEN_HEADER, any_envelope};

const STOP: &str = "/api/v1/stop";
const RELEASE: &str = "/api/v1/stop/release";

fn sql(rig: &Rig, text: &str) {
    let db = rusqlite::Connection::open(rig.runtime.as_ref().unwrap().state_db()).unwrap();
    db.execute_batch(text).unwrap();
}

/// From here on the flag of a Stop everything cannot be written.
fn break_the_flag(rig: &Rig) {
    sql(
        rig,
        "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    );
}

fn is_saved(rig: &Rig) -> bool {
    let reader = rig.store.as_ref().unwrap().reader().unwrap();
    reader.global_stop().unwrap().is_some()
}

fn json(r: &Resp) -> Value {
    serde_json::from_str(&r.body).unwrap()
}

async fn post(rig: &Rig, s: &Session, path: &str) -> Resp {
    let mut h = s.auth();
    h.push(("Origin", rig.origin()));
    rig.send("POST", path, &h, "{}").await
}

/// `held` and `heldUntilRestart` as the app reads them.
async fn holds(rig: &Rig) -> (Value, Value) {
    let r = rig.get(STOP, &[(TOKEN_HEADER, rig.token())]).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let state = json(&r);
    (state["held"].clone(), state["heldUntilRestart"].clone())
}

#[tokio::test]
async fn a_stop_that_could_not_be_saved_says_so_and_no_release_ends_it() {
    let rig = with_project_writer().await;
    let s = rig.sign_in().await;
    break_the_flag(&rig);

    let r = post(&rig, &s, STOP).await;
    assert_eq!(r.status, 500, "{}", r.text());
    any_envelope(&r, 500);
    let said = json(&r);
    assert_eq!(said["code"], "stop-not-persisted");
    let message = said["message"].as_str().unwrap();
    for words in [
        "in force now",
        "could not be saved",
        "will not hold after a restart",
    ] {
        assert!(message.contains(words), "`{words}` in: {message}");
    }
    let fix = said["fix"].as_str().unwrap();
    assert!(fix.contains("the app's release cannot"), "{fix}");
    assert!(!fix.contains("--release"), "{fix}");
    assert!(!is_saved(&rig));
    assert_eq!(holds(&rig).await, (false.into(), true.into()));

    // Alone it is nothing that a release can end.
    let r = post(&rig, &s, RELEASE).await;
    assert_eq!(r.status, 409, "{}", r.text());
    let message = json(&r)["message"].as_str().unwrap().to_string();
    assert!(message.contains("could not be saved"), "{message}");
    assert!(message.contains("restart"), "{message}");

    // Pressed again, once it can be saved: both hold.
    sql(&rig, "DROP TRIGGER no_stop");
    let r = post(&rig, &s, STOP).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let words = json(&r)["words"].as_str().unwrap().to_string();
    assert!(words.contains("could not be saved"), "{words}");
    assert!(words.contains("restart"), "{words}");
    assert!(is_saved(&rig));
    assert_eq!(holds(&rig).await, (true.into(), true.into()));

    // The release ends the saved one, and does not say `released` alone.
    let r = post(&rig, &s, RELEASE).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = json(&r);
    assert_eq!(done["held"], true, "{done}");
    let words = done["words"].as_str().unwrap();
    assert!(words.contains("still holds"), "{words}");
    assert!(words.contains("restart"), "{words}");
    assert!(!is_saved(&rig));
    assert_eq!(holds(&rig).await, (false.into(), true.into()));
    assert_eq!(post(&rig, &s, RELEASE).await.status, 409);
}

/// The runs of `workflow`.
fn runs_of(rig: &Rig, workflow: &str) -> Vec<am_store::RunRow> {
    let reader = rig.store.as_ref().unwrap().reader().unwrap();
    let mut runs = reader.runs().unwrap();
    runs.retain(|r| r.workflow == workflow);
    runs
}

/// A run of `wf-first`, a person's, from its start to its end.
fn run_first_to_its_end(rig: &Rig) {
    let run_id = rig.create_run_of("wf-first", &["work"]);
    let reader = rig.store.as_ref().unwrap().reader().unwrap();
    let step_run_id = reader.steps(&run_id).unwrap()[0].id.clone();
    rig.exec(WriteCommand::StartStep {
        step_run_id: step_run_id.clone(),
    });
    let status = "succeeded".to_string();
    rig.exec(WriteCommand::FinishStep {
        step_run_id,
        status: status.clone(),
        output: Some("done".into()),
    });
    rig.exec(WriteCommand::FinishRun { run_id, status });
}

fn dropped(rig: &Rig) -> Vec<Value> {
    entries(rig, "trigger.event_dropped")
}

/// The audit entries of `action`.
fn entries(rig: &Rig, action: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let reader = rig.store.as_ref().unwrap().reader().unwrap();
    reader.export_audit_jsonl(&mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|e| e["action"] == action)
        .collect()
}

/// Story 39 (DR-611): an event that arrives after a Stop all in the app that
/// could not be saved starts nothing and queues nothing, also once a later
/// stop is saved and released and a person resumed the trigger. Without a
/// stop, and after a restart, it queues its run.
#[tokio::test]
async fn an_event_after_a_stop_that_could_not_be_saved_queues_nothing() {
    let mut rig = with_project_writer().await;
    let s = rig.sign_in().await;
    let id = am_store::new_id();
    rig.exec(WriteCommand::SyncEventTrigger {
        trigger_id: id.clone(),
        workflow: "wf-next".into(),
        index: 0,
        on: "workflow_completed:wf-first".into(),
        only_if: "succeeded".into(),
        cross_team: false,
        max_chain_depth: 3,
    });
    let resume = |rig: &Rig| {
        let person = am_domain::HumanActor::new("owner", "Owner");
        let resume = WriteCommand::ResumeEventTrigger {
            trigger_id: id.clone(),
            confirmed: false,
        };
        let writer = rig.store.as_ref().unwrap().writer();
        writer.exec(person.into(), resume).unwrap();
    };
    resume(&rig);

    break_the_flag(&rig);
    assert_eq!(post(&rig, &s, STOP).await.status, 500);
    run_first_to_its_end(&rig);
    let queued = runs_of(&rig, "wf-next");
    assert!(queued.is_empty(), "the event queued a run: {queued:#?}");
    let entries = dropped(&rig);
    assert_eq!(entries.len(), 1, "{entries:#?}");
    assert_eq!(entries[0]["args"]["reason"], "stopped", "{}", entries[0]);

    // A saved stop on top, released, and the trigger resumed by the person.
    sql(&rig, "DROP TRIGGER no_stop");
    assert_eq!(post(&rig, &s, STOP).await.status, 200);
    assert_eq!(post(&rig, &s, RELEASE).await.status, 200);
    resume(&rig);
    run_first_to_its_end(&rig);
    assert!(runs_of(&rig, "wf-next").is_empty(), "the release let it go");
    assert_eq!(dropped(&rig).len(), 2);

    // The restart opens the store anew.
    let db = rig.runtime.as_ref().unwrap().state_db();
    rig.store = Some(am_store::Store::open(&db).unwrap());
    assert!(runs_of(&rig, "wf-next").is_empty());
    run_first_to_its_end(&rig);
    let queued = runs_of(&rig, "wf-next");
    assert_eq!(queued.len(), 1, "a new event queues its run: {queued:#?}");
    assert_eq!(queued[0].status, "queued");
}

const CAN_START: &str = "can start after a restart";

/// `queuedCancelOwed` as the app reads it.
async fn owes(rig: &Rig) -> Value {
    let r = rig.get(STOP, &[(TOKEN_HEADER, rig.token())]).await;
    assert_eq!(r.status, 200, "{}", r.text());
    json(&r)["queuedCancelOwed"].clone()
}

/// Story 42 (DR-621): while the queued runs could not be cancelled either,
/// the words about the stop and the app's state say that they can start after
/// a restart; once the cancel is done they no longer do.
#[tokio::test]
async fn the_words_say_that_queued_runs_can_start_until_they_are_cancelled() {
    let rig = with_project_writer().await;
    let s = rig.sign_in().await;
    let id = am_store::new_id();
    rig.exec(WriteCommand::SyncEventTrigger {
        trigger_id: id.clone(),
        workflow: "wf-next".into(),
        index: 0,
        on: "workflow_completed:wf-first".into(),
        only_if: "succeeded".into(),
        cross_team: false,
        max_chain_depth: 3,
    });
    let person = am_domain::HumanActor::new("owner", "Owner");
    let resume = WriteCommand::ResumeEventTrigger {
        trigger_id: id,
        confirmed: false,
    };
    let writer = rig.store.as_ref().unwrap().writer();
    writer.exec(person.into(), resume).unwrap();
    run_first_to_its_end(&rig);
    assert_eq!(runs_of(&rig, "wf-next")[0].status, "queued");
    assert_eq!(owes(&rig).await, false);

    break_the_flag(&rig);
    sql(
        &rig,
        "CREATE TRIGGER no_cancel BEFORE UPDATE ON runs WHEN NEW.status = 'cancelled'
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    );
    let r = post(&rig, &s, STOP).await;
    assert_eq!(r.status, 500, "{}", r.text());
    assert!(r.body.contains(CAN_START), "{}", r.body);
    assert_eq!(owes(&rig).await, true);
    let r = post(&rig, &s, RELEASE).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert!(r.body.contains(CAN_START), "{}", r.body);

    // Writes work again: the next command brings the cancel with it.
    sql(&rig, "DROP TRIGGER no_cancel");
    rig.create_run_of("wf-other", &["work"]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while owes(&rig).await != false {
        assert!(std::time::Instant::now() < deadline, "it is still owed");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(runs_of(&rig, "wf-next")[0].status, "cancelled");
    assert_eq!(holds(&rig).await, (false.into(), true.into()));
    let r = post(&rig, &s, RELEASE).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert!(!r.body.contains(CAN_START), "{}", r.body);
}

/// As the engine.
fn engine(rig: &Rig, cmd: WriteCommand) {
    let engine = am_domain::Actor::System {
        component: "engine".into(),
    };
    let store = rig.store.as_ref().unwrap();
    store.writer().exec(engine, cmd).unwrap();
}

/// A person's run of `workflow`, at work on the step whose output it hands to
/// `wf-to`, past `review` when given: the run and the step.
fn a_sender_at_work(
    rig: &Rig,
    workflow: &str,
    review: Option<am_store::NewReview>,
) -> (String, String) {
    let from = am_store::new_id();
    let create = WriteCommand::CreateRun {
        run_id: from.clone(),
        workflow: workflow.into(),
        origin: "manual".into(),
        steps: vec!["send".into()],
        config_hash: None,
        accounts_sha256: None,
        destinations: vec![],
        branches: vec![],
        hand_offs: vec![am_store::NewHandOff {
            from_step: "send".into(),
            from_team: "team-a".into(),
            to_teams: vec!["team-b".into()],
            to_workflow: "wf-to".into(),
            to_step: None,
            payload: am_store::HandOffPayload::Output,
            review,
        }],
    };
    engine(rig, create);
    let reader = rig.store.as_ref().unwrap().reader().unwrap();
    let step_run_id = reader.steps(&from).unwrap()[0].id.clone();
    let start = WriteCommand::StartAttempt {
        step_run_id: step_run_id.clone(),
        inputs: vec![],
        taint: am_domain::Taint::Clean,
        prompt: vec![],
        writes: am_store::AttemptWrites {
            seat: "seat-a".into(),
            table: None,
            document: None,
        },
        started_at: am_store::now(),
    };
    engine(rig, start);
    (from, step_run_id)
}

/// The step of `sender` succeeds, and that commit sends its hand-off.
fn it_sends((run_id, step_run_id): &(String, String), rig: &Rig) -> am_store::DeliveryRow {
    let done = WriteCommand::FinishStep {
        step_run_id: step_run_id.clone(),
        status: "succeeded".into(),
        output: Some("done".into()),
    };
    engine(rig, done);
    let reader = rig.store.as_ref().unwrap().reader().unwrap();
    let mut sent = reader.deliveries_of_run(run_id).unwrap();
    assert_eq!(sent.len(), 1, "{sent:#?}");
    sent.remove(0)
}

/// A hand-off of a run of `wf-from` that ended, not delivered yet.
fn a_pending_hand_off(rig: &Rig) -> am_store::DeliveryRow {
    let sender = a_sender_at_work(rig, "wf-from", None);
    let sent = it_sends(&sender, rig);
    assert_eq!(sent.status, "pending");
    let status = "succeeded".to_string();
    let run_id = sender.0;
    engine(rig, WriteCommand::FinishRun { run_id, status });
    sent
}

/// A run of `wf-to`, queued by the hand-off of a run of `wf-from` that ended.
fn hand_off_a_run(rig: &Rig) -> String {
    let run_id = am_store::new_id();
    let deliver = WriteCommand::DeliverHandOff {
        delivery_id: a_pending_hand_off(rig).id,
        run_id: run_id.clone(),
    };
    engine(rig, deliver);
    let runs = runs_of(rig, "wf-to");
    assert_eq!(
        runs.iter().find(|r| r.id == run_id).unwrap().status,
        "queued"
    );
    run_id
}

fn delivery(rig: &Rig, id: &str) -> am_store::DeliveryRow {
    let reader = rig.store.as_ref().unwrap().reader().unwrap();
    reader.delivery(id).unwrap().unwrap()
}

/// `was` is cancelled once, by the person, and its payload kept.
fn is_cancelled(rig: &Rig, was: &am_store::DeliveryRow) {
    let want = am_store::DeliveryRow {
        status: "cancelled".into(),
        ..was.clone()
    };
    assert_eq!(delivery(rig, &was.id), want);
    let mut cancelled = entries(rig, "handoff.cancelled");
    cancelled.retain(|e| e["target"] == was.id.as_str());
    assert_eq!(cancelled.len(), 1, "{cancelled:#?}");
    let entry = &cancelled[0];
    assert_eq!(entry["args"]["run_id"], was.from_run.as_str(), "{entry}");
    assert_eq!(entry["args"]["reason"], "stopped", "{entry}");
}

/// What the loop and `agentic resume` do with the hand-offs not delivered yet:
/// the runs that they made.
fn delivered(rig: &Rig) -> Vec<String> {
    am_engine::handoff::deliver_pending(rig.store.as_ref().unwrap()).unwrap()
}

/// `activeSchedules` and `queuedRuns` as the app reads them.
async fn counts(rig: &Rig) -> (Value, Value) {
    let r = rig.get(STOP, &[(TOKEN_HEADER, rig.token())]).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let state = json(&r);
    (
        state["activeSchedules"].clone(),
        state["queuedRuns"].clone(),
    )
}

/// Story 46 (DR-628): the app counts a queued run that a hand-off made, with
/// no schedule at all, and Stop all cancels it.
#[tokio::test]
async fn a_queued_run_that_a_hand_off_made_is_counted_and_cancelled() {
    let rig = with_project_writer().await;
    let s = rig.sign_in().await;
    hand_off_a_run(&rig);
    assert_eq!(counts(&rig).await, (0.into(), 1.into()));

    assert_eq!(post(&rig, &s, STOP).await.status, 200);

    assert_eq!(runs_of(&rig, "wf-to")[0].status, "cancelled");
    assert_eq!(counts(&rig).await, (0.into(), 0.into()));
}

/// Story 46: while the cancel of such a run is owed, the app counts it and
/// every answer says that it can start after a restart.
#[tokio::test]
async fn the_words_count_a_hand_offs_run_until_it_is_cancelled() {
    let rig = with_project_writer().await;
    let s = rig.sign_in().await;
    hand_off_a_run(&rig);
    break_the_flag(&rig);
    sql(
        &rig,
        "CREATE TRIGGER no_cancel BEFORE UPDATE ON runs WHEN NEW.status = 'cancelled'
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    );

    let r = post(&rig, &s, STOP).await;
    assert_eq!(r.status, 500, "{}", r.text());
    assert!(r.body.contains(CAN_START), "{}", r.body);
    assert_eq!(owes(&rig).await, true);
    assert_eq!(counts(&rig).await, (0.into(), 1.into()));
    let r = post(&rig, &s, RELEASE).await;
    assert!(r.body.contains(CAN_START), "{}", r.body);

    // Writes work again: the next command brings the cancel with it.
    sql(&rig, "DROP TRIGGER no_cancel");
    rig.create_run_of("wf-other", &["work"]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while owes(&rig).await != false {
        assert!(std::time::Instant::now() < deadline, "it is still owed");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(runs_of(&rig, "wf-to")[0].status, "cancelled");
    assert_eq!(counts(&rig).await, (0.into(), 0.into()));
}

/// Story 65 (DR-648): the app counts a hand-off that made no run yet, and
/// Stop all cancels it in the stop's own transaction; nothing comes of it
/// after the release.
#[tokio::test]
async fn a_hand_off_that_is_not_delivered_is_counted_and_cancelled() {
    let rig = with_project_writer().await;
    let s = rig.sign_in().await;
    let sent = a_pending_hand_off(&rig);
    assert_eq!(counts(&rig).await, (0.into(), 1.into()));

    assert_eq!(post(&rig, &s, STOP).await.status, 200);

    is_cancelled(&rig, &sent);
    let by = entries(&rig, "handoff.cancelled")[0]["actor"]["kind"].clone();
    assert_eq!(by, "human");
    assert_eq!(counts(&rig).await, (0.into(), 0.into()));
    assert_eq!(post(&rig, &s, RELEASE).await.status, 200);
    assert!(delivered(&rig).is_empty());
    assert!(runs_of(&rig, "wf-to").is_empty());
}

/// Story 65: a run that began before the stop sends its hand-off after it, in
/// the hold or once it is released: cancelled by the commit that sends it. One
/// that a person started in the hold is left, and its run comes.
#[tokio::test]
async fn a_hand_off_sent_after_the_stop_is_cancelled_unless_its_run_began_after_it() {
    let rig = with_project_writer().await;
    let s = rig.sign_in().await;
    let ending = a_sender_at_work(&rig, "wf-ending", None);
    let slow = a_sender_at_work(&rig, "wf-slow", None);
    assert_eq!(post(&rig, &s, STOP).await.status, 200);

    let sent = it_sends(&ending, &rig);
    assert_eq!(sent.status, "cancelled", "{sent:#?}");
    is_cancelled(&rig, &sent);
    let mine = it_sends(&a_sender_at_work(&rig, "wf-mine", None), &rig);
    assert_eq!(mine.status, "pending", "a person started it in the hold");

    assert_eq!(post(&rig, &s, RELEASE).await.status, 200);
    let late = it_sends(&slow, &rig);
    is_cancelled(&rig, &late);
    assert_eq!(delivered(&rig).len(), 1);
    assert_eq!(delivery(&rig, &mine.id).status, "delivered");
    let after = it_sends(&a_sender_at_work(&rig, "wf-after", None), &rig);
    assert_eq!(after.status, "pending", "begun after the release");
}

/// Story 65 with a stop that could not be saved: counted and said while its
/// cancel is owed, cancelled once writes work. A run from before the stop
/// that sends later has its hand-off cancelled then too; what a run that a
/// person started in the hold sent is left, delivered or not.
#[tokio::test]
async fn the_words_count_a_hand_off_that_is_not_delivered_until_it_is_cancelled() {
    let rig = with_project_writer().await;
    let s = rig.sign_in().await;
    let sent = a_pending_hand_off(&rig);
    let slow = a_sender_at_work(&rig, "wf-slow", None);
    break_the_flag(&rig);
    sql(
        &rig,
        "CREATE TRIGGER no_drop BEFORE UPDATE ON handoff_deliveries WHEN NEW.status = 'cancelled'
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    );

    let r = post(&rig, &s, STOP).await;
    assert_eq!(r.status, 500, "{}", r.text());
    assert!(r.body.contains(CAN_START), "{}", r.body);
    assert_eq!(owes(&rig).await, true);
    assert_eq!(counts(&rig).await, (0.into(), 1.into()));
    let mine = it_sends(&a_sender_at_work(&rig, "wf-mine", None), &rig);
    let my_run = hand_off_a_run(&rig);

    // Writes work again: the next command brings the cancel with it.
    sql(&rig, "DROP TRIGGER no_drop");
    rig.create_run_of("wf-other", &["work"]);
    until_nothing_is_owed(&rig).await;
    is_cancelled(&rig, &sent);
    is_cancelled(&rig, &it_sends(&slow, &rig));
    assert_eq!(delivery(&rig, &mine.id).status, "pending");
    let run = runs_of(&rig, "wf-to");
    assert_eq!(run.len(), 1, "{run:#?}");
    assert_eq!((&run[0].id, run[0].status.as_str()), (&my_run, "queued"));
}

async fn until_nothing_is_owed(rig: &Rig) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while owes(rig).await != false {
        assert!(std::time::Instant::now() < deadline, "it is still owed");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// An interrupted run whose hand-off an AI seat is to review.
fn held_for_an_ai(rig: &Rig) -> am_store::DeliveryRow {
    let review = am_store::NewReview {
        seat: "seat-b".into(),
        team: "team-b".into(),
        person: false,
        max_returns: 1,
        timeout_ms: None,
    };
    let held = it_sends(&a_sender_at_work(rig, "wf-from", Some(review)), rig);
    assert_eq!(held.review.as_deref(), Some("held"));
    held
}

fn run_status(rig: &Rig, id: &str) -> String {
    let reader = rig.store.as_ref().unwrap().reader().unwrap();
    reader.run(id).unwrap().unwrap().status
}

/// `interruptedRuns` as the app reads it.
async fn interrupted(rig: &Rig) -> Value {
    let r = rig.get(STOP, &[(TOKEN_HEADER, rig.token())]).await;
    json(&r)["interruptedRuns"].clone()
}

/// Story 65, option B (owner, 2027-01-02): Stop all cancels an interrupted run
/// whose hand-off is held for an AI review, and says so.
#[tokio::test]
async fn an_interrupted_run_held_for_an_ai_review_is_counted_and_cancelled() {
    let rig = with_project_writer().await;
    let s = rig.sign_in().await;
    let held = held_for_an_ai(&rig);
    assert_eq!(interrupted(&rig).await, 1);
    assert_eq!(counts(&rig).await, (0.into(), 0.into()));

    let r = post(&rig, &s, STOP).await;

    assert_eq!(r.status, 200, "{}", r.text());
    let said = json(&r);
    assert_eq!(said["interruptedRuns"], 1, "{said}");
    let words = said["words"].as_str().unwrap();
    assert!(words.contains("cancelled 1 interrupted run"), "{words}");
    assert_eq!(run_status(&rig, &held.from_run), "cancelled");
    assert_eq!(delivery(&rig, &held.id).status, "cancelled");
    assert_eq!(interrupted(&rig).await, 0);
    assert_eq!(post(&rig, &s, RELEASE).await.status, 200);
    assert!(delivered(&rig).is_empty());
}

/// Option B with a stop that could not be saved, nor the run's cancel: the
/// words name `agentic resume`, not an Inbox item; the cancel is owed, and
/// done once writes work.
#[tokio::test]
async fn the_cancel_of_a_run_held_for_an_ai_review_is_said_to_be_owed() {
    let rig = with_project_writer().await;
    let s = rig.sign_in().await;
    let held = held_for_an_ai(&rig);
    break_the_flag(&rig);
    sql(
        &rig,
        "CREATE TRIGGER no_cancel BEFORE UPDATE ON runs WHEN NEW.status = 'cancelled'
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    );

    let r = post(&rig, &s, STOP).await;
    assert_eq!(r.status, 500, "{}", r.text());
    assert!(r.body.contains("`agentic resume`"), "{}", r.body);
    assert!(!r.body.contains("Inbox item"), "{}", r.body);
    assert_eq!(owes(&rig).await, true);
    assert_eq!(interrupted(&rig).await, 1);

    sql(&rig, "DROP TRIGGER no_cancel");
    rig.create_run_of("wf-other", &["work"]);
    until_nothing_is_owed(&rig).await;
    assert_eq!(run_status(&rig, &held.from_run), "cancelled");
    assert_eq!(delivery(&rig, &held.id).status, "cancelled");
    assert_eq!(interrupted(&rig).await, 0);
}

#[tokio::test]
async fn a_saved_stop_and_its_release_work_as_before() {
    let rig = with_project_writer().await;
    let s = rig.sign_in().await;
    assert_eq!(holds(&rig).await, (false.into(), false.into()));

    let r = post(&rig, &s, STOP).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!r.body.contains("could not be saved"), "{}", r.body);
    assert_eq!(holds(&rig).await, (true.into(), false.into()));

    let r = post(&rig, &s, RELEASE).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(json(&r)["held"], false);
    assert!(!r.body.contains("still holds"), "{}", r.body);
    assert_eq!(holds(&rig).await, (false.into(), false.into()));
}
