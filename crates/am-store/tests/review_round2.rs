//! Epic 3 story 16a, review round 2, at the store (tester, 2026-12-03):
//! failing-first tests for the round 2 items the store owns.
//!
//! - Item 2: the database itself refuses a verdict row that names a
//!   person's Review item and carries a Seat actor. Actors are stored as
//!   `am_domain::Actor`'s serde JSON (`#[serde(tag = "kind", rename_all =
//!   "snake_case")]`, so a seat is `{"kind":"seat","seat":..}`); a Human or
//!   System actor with the item set is accepted.
//!
//! (Item 1's store half, an in-time resolve applied late, lives in
//! `review_round1.rs`'s item 1 test, updated in place.)
//!
//! Generic ids only: no department vocabulary.
#![forbid(unsafe_code)]

use std::path::PathBuf;

use am_domain::{Actor, InboxKind, Taint};
use am_store::{
    AttemptWrites, CallPurpose, HandOffPayload, NewHandOff, NewInboxItem, NewReview, Store,
    StoreError, TryKind, WriteCommand, new_id,
};
use rusqlite::{Connection, params};
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
const TEAM_LEFT: &str = "team-left";
const TEAM_RIGHT: &str = "team-right";
const SEAT: &str = "seat-sender";
const PERSON: &str = "seat-person";

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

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

struct Held {
    run: String,
    producer: String,
    delivery: String,
    item: String,
}

impl Rig {
    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
    }

    fn raw(&self) -> Connection {
        Connection::open(&self.db).unwrap()
    }

    /// A run whose `produce` hands its output to `check` under a person
    /// review; `produce` succeeded (held) and its Review item is raised.
    fn held_person(&self, workflow: &str) -> Held {
        let run = Uuid::now_v7().to_string();
        self.exec(WriteCommand::CreateRun {
            run_id: run.clone(),
            workflow: workflow.into(),
            origin: "manual".into(),
            steps: vec!["produce".into(), "check".into()],
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![NewHandOff {
                from_step: "produce".into(),
                from_team: TEAM_LEFT.into(),
                to_teams: vec![TEAM_RIGHT.into()],
                to_workflow: workflow.into(),
                to_step: Some("check".into()),
                payload: HandOffPayload::Output,
                review: Some(NewReview {
                    seat: PERSON.into(),
                    team: TEAM_RIGHT.into(),
                    person: true,
                    max_returns: 2,
                    timeout_ms: None,
                }),
            }],
        })
        .unwrap();
        let reader = self.store.reader().unwrap();
        let producer = reader
            .steps(&run)
            .unwrap()
            .into_iter()
            .find(|s| s.step_key == "produce")
            .unwrap()
            .id;
        self.exec(WriteCommand::StartAttempt {
            step_run_id: producer.clone(),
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
        let call = new_id();
        self.exec(WriteCommand::ReserveCall {
            step_run_id: producer.clone(),
            call_id: call.clone(),
            call_seq: 1,
            price: am_domain::money::CallPrice::local(),
            rate: am_domain::money::Rate::none("EUR"),
            counted_input_tokens: 0,
            max_output_tokens: 0,
            week: "2026-11-30".into(),
            team: TEAM_LEFT.into(),
            taint: Taint::Clean,
            purpose: CallPurpose::Turn,
            prompt: vec![],
            account: "test-account".into(),
            model: "test-model".into(),
            turn: 1,
            try_kind: TryKind::First,
            window: None,
            caps: am_store::CallCaps::none("2026-11".to_string()),
        })
        .unwrap();
        self.exec(WriteCommand::SettleAndFinishStep {
            call_id: call,
            usage: None,
            step_run_id: producer.clone(),
            status: "succeeded".into(),
            output: Some("the output of produce".into()),
        })
        .unwrap();
        let delivery = self
            .store
            .reader()
            .unwrap()
            .deliveries_of_run(&run)
            .unwrap()
            .into_iter()
            .find(|d| d.from_step_run == producer)
            .unwrap()
            .id;
        let item = new_id();
        self.exec(WriteCommand::RaiseReviewItem {
            producer_step_run_id: producer.clone(),
            item: NewInboxItem {
                id: item.clone(),
                kind: InboxKind::Review,
                payload: Some(producer.clone()),
                taint: Taint::Clean,
                title: "Review the hand-off of step produce".into(),
                body: "Step `produce` hands its output on after your review.".into(),
                max_returns: Some(2),
            },
        })
        .unwrap();
        Held {
            run,
            producer,
            delivery,
            item,
        }
    }

    /// A raw INSERT of a person's verdict row with `actor`, bypassing the
    /// writer: the database's own constraints are all that stand.
    fn insert_verdict(&self, held: &Held, actor: &Actor) -> rusqlite::Result<usize> {
        let json = serde_json::to_string(actor).unwrap();
        self.raw().execute(
            "INSERT INTO review_verdicts (id, run_id, producer_step_run_id, review_step_run_id, \
             item_id, delivery_id, verdict, code, note, branch, actor, taint, return_no, created_at) \
             VALUES (?1, ?2, ?3, NULL, ?4, ?5, 'approve', NULL, NULL, NULL, ?6, 0, 0, \
             '2026-12-03T10:00:00.000Z')",
            params![
                new_id(),
                held.run,
                held.producer,
                held.item,
                held.delivery,
                json
            ],
        )
    }
}

// ------------------------------------------------------------ item 2

/// Item 2: the actor JSON shape the store writes is `{"kind":"seat",..}`;
/// the CHECK must read that shape, so a Seat actor on a person's item is
/// refused by the database itself, whatever path tried to write it.
#[test]
fn the_database_refuses_a_seat_actor_on_a_persons_verdict_row() {
    let r = rig();
    let seat = Actor::Seat {
        seat: PERSON.into(),
        run: Uuid::now_v7(),
        step: "produce.review".into(),
    };
    // The shape the CHECK must match (guards the test's own premise).
    let json: serde_json::Value = serde_json::to_value(&seat).unwrap();
    assert_eq!(json["kind"], "seat", "Actor's serde shape: {json}");

    let held = r.held_person("flow-seat");
    let result = r.insert_verdict(&held, &seat);
    assert!(
        result.is_err(),
        "a Seat actor on a person's item was stored: {result:?}"
    );
    let rows: i64 = r
        .raw()
        .query_row("SELECT COUNT(*) FROM review_verdicts", [], |x| x.get(0))
        .unwrap();
    assert_eq!(rows, 0, "nothing stored");
}

/// Item 2's other half: a Human or System actor with `item_id` set is a
/// row the database accepts (the CHECK refuses the Seat actor only).
#[test]
fn the_database_accepts_a_human_or_system_actor_on_a_persons_verdict_row() {
    let r = rig();
    let human = Actor::Human {
        person: "owner".into(),
        hat: "Reviewer".into(),
    };
    let held = r.held_person("flow-human");
    r.insert_verdict(&held, &human)
        .unwrap_or_else(|e| panic!("a Human actor on a person's item: {e}"));

    let system = Actor::System {
        component: "engine".into(),
    };
    let held = r.held_person("flow-system");
    r.insert_verdict(&held, &system)
        .unwrap_or_else(|e| panic!("a System actor on a person's item: {e}"));

    let rows: i64 = r
        .raw()
        .query_row(
            "SELECT COUNT(*) FROM review_verdicts WHERE item_id IS NOT NULL",
            [],
            |x| x.get(0),
        )
        .unwrap();
    assert_eq!(rows, 2);
}
