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
    let mut out = Vec::new();
    let reader = rig.store.as_ref().unwrap().reader().unwrap();
    reader.export_audit_jsonl(&mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|e| e["action"] == "trigger.event_dropped")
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

/// A run of `wf-to`, queued by the hand-off of a run of `wf-from` that ended.
fn hand_off_a_run(rig: &Rig) -> String {
    let store = rig.store.as_ref().unwrap();
    let engine = am_domain::Actor::System {
        component: "engine".into(),
    };
    let exec = |cmd| store.writer().exec(engine.clone(), cmd).unwrap();
    let from = am_store::new_id();
    exec(WriteCommand::CreateRun {
        run_id: from.clone(),
        workflow: "wf-from".into(),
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
            review: None,
        }],
    });
    let step_run_id = store.reader().unwrap().steps(&from).unwrap()[0].id.clone();
    exec(WriteCommand::StartAttempt {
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
    });
    let status = "succeeded".to_string();
    exec(WriteCommand::FinishStep {
        step_run_id,
        status: status.clone(),
        output: Some("done".into()),
    });
    exec(WriteCommand::FinishRun {
        run_id: from.clone(),
        status,
    });
    let delivery = store.reader().unwrap().deliveries_of_run(&from).unwrap()[0]
        .id
        .clone();
    let run_id = am_store::new_id();
    exec(WriteCommand::DeliverHandOff {
        delivery_id: delivery,
        run_id: run_id.clone(),
    });
    assert_eq!(runs_of(rig, "wf-to")[0].status, "queued");
    run_id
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
