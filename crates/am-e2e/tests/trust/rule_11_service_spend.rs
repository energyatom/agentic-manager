//! Trust test, RULE-11 (story 12.25; AD-9, AD-39): what a paid service's
//! call reserves, settles and releases in the writer, beside the ledger and
//! in the same caps as a model call. The load that uses it is
//! `connectors_caps_spend.rs`. No network, no real model.
#![forbid(unsafe_code)]

#[path = "support/budget.rs"]
mod budget;

use am_domain::money::{Rate, ServicePrice};
use am_domain::{Actor, HumanActor};
use am_store::{
    CallCaps, CapScope, LoadCommand, NewServiceCall, ServiceCommand, StopBy, StoreError,
    WriteCommand, new_id,
};
use budget::*;
use rusqlite::Connection;

const SOURCE: &str = "a-source";
const SEAT: &str = "seat-a";
const SERVICE: &str = "a-service";

/// One credit costs one micro-USD, so with [`eur`] one micro-EUR.
fn call(step: &str, seat: Option<&str>, units: u64, caps: CallCaps) -> NewServiceCall {
    NewServiceCall {
        id: new_id(),
        step_run_id: step.into(),
        load_seat: seat.map(String::from),
        service_id: SERVICE.into(),
        unit: "credit".into(),
        units,
        price: ServicePrice {
            micro_usd_per_unit: 1,
            local: false,
        },
        rate: eur(),
        team: "core".into(),
        week: WEEK.into(),
        caps,
    }
}

fn do_it(r: &Rig, cmd: ServiceCommand) -> Result<(), StoreError> {
    r.exec(WriteCommand::Service(cmd))
}

fn reserve(r: &Rig, new: NewServiceCall) -> Result<String, StoreError> {
    let id = new.id.clone();
    do_it(r, ServiceCommand::Reserve(Box::new(new))).map(|()| id)
}

fn sent(r: &Rig, id: &str) -> Result<(), StoreError> {
    do_it(r, ServiceCommand::Sent { id: id.into() })
}

fn settle(r: &Rig, id: &str, units: Option<u64>) -> Result<(), StoreError> {
    do_it(
        r,
        ServiceCommand::Settle {
            id: id.into(),
            units,
        },
    )
}

fn release(r: &Rig, id: &str) -> Result<(), StoreError> {
    do_it(r, ServiceCommand::Release { id: id.into() })
}

/// A call reserved, sent and settled at `units`.
fn used(r: &Rig, step: &str, seat: Option<&str>, units: u64) {
    let id = reserve(r, call(step, seat, units, no_caps())).unwrap();
    sent(r, &id).unwrap();
    settle(r, &id, Some(units)).unwrap();
}

/// A load run the app started: `(run, step)`.
fn load(r: &Rig) -> (String, String) {
    let (run, step) = (new_id(), new_id());
    r.exec(WriteCommand::Load(LoadCommand::Begin {
        run_id: run.clone(),
        step_run_id: step.clone(),
        source_id: SOURCE.into(),
        origin: "trigger".into(),
    }))
    .unwrap();
    (run, step)
}

fn finish(r: &Rig, run: &str, step: &str) {
    r.exec(WriteCommand::Load(LoadCommand::Finish {
        run_id: run.into(),
        step_run_id: step.into(),
        output: "done".into(),
        failure: None,
    }))
    .unwrap();
}

#[derive(Debug, PartialEq)]
struct Row {
    state: String,
    sent: String,
    ended_as: Option<String>,
    settled: Option<i64>,
    excess: i64,
    reported: Option<i64>,
}

fn row(r: &Rig, id: &str) -> Row {
    Connection::open(&r.db)
        .unwrap()
        .query_row(
            "SELECT state, sent, ended_as, settled_micro_company, excess_micro_company, units_reported
             FROM service_spend WHERE id = ?1",
            [id],
            |r| {
                Ok(Row {
                    state: r.get(0)?,
                    sent: r.get(1)?,
                    ended_as: r.get(2)?,
                    settled: r.get(3)?,
                    excess: r.get(4)?,
                    reported: r.get(5)?,
                })
            },
        )
        .unwrap()
}

fn ended(ended_as: &str, sent: &str, settled: i64, excess: i64, reported: Option<i64>) -> Row {
    Row {
        state: "settled".into(),
        sent: sent.into(),
        ended_as: Some(ended_as.into()),
        settled: Some(settled),
        excess,
        reported,
    }
}

fn refused(what: &str, result: Result<(), StoreError>) {
    let words = result.expect_err(what).to_string();
    assert!(words.contains("nothing was written"), "{what}: {words}");
}

#[test]
fn a_call_is_reserved_sent_and_settled_once_in_that_order() {
    let r = rig();
    let (_, step) = load(&r);
    let id = reserve(&r, call(&step, Some(SEAT), 10, no_caps())).unwrap();
    refused("settled before it was sent", settle(&r, &id, Some(1)));
    sent(&r, &id).unwrap();
    refused("sent twice", sent(&r, &id));
    refused("released after it was sent", release(&r, &id));
    settle(&r, &id, Some(4)).unwrap();
    assert_eq!(row(&r, &id), ended("usage", "yes", 4, 0, Some(4)));
    refused("settled twice", settle(&r, &id, Some(5)));
    refused("sent after its end", sent(&r, &id));

    let unsent = reserve(&r, call(&step, Some(SEAT), 10, no_caps())).unwrap();
    release(&r, &unsent).unwrap();
    assert_eq!(row(&r, &unsent), ended("released", "no", 0, 0, None));
    refused("released twice", release(&r, &unsent));
    refused("an unknown call", sent(&r, "none"));
    assert_eq!(r.rows(), (0, 0), "the ledger holds model calls alone");
}

#[test]
fn only_the_app_reserves_and_only_on_a_running_step() {
    let r = rig();
    let (run, step) = load(&r);
    let new = || ServiceCommand::Reserve(Box::new(call(&step, Some(SEAT), 1, no_caps())));
    for by in [
        Actor::from(HumanActor::new("owner", "Owner")),
        Actor::Import {
            source: format!("source:{SOURCE}"),
        },
    ] {
        let result = r.store.writer().exec(by, WriteCommand::Service(new()));
        refused("not the app", result);
    }
    // A load says whose budget it spends; a step's seat is its own.
    refused(
        "a load with no seat",
        reserve(&r, call(&step, None, 1, no_caps())).map(|_| ()),
    );
    let wf = r.run("wf", "manual", &["work"]);
    let work = r.begin(&wf, "work", SEAT);
    refused(
        "a step that names another seat",
        reserve(&r, call(&work, Some("seat-b"), 1, no_caps())).map(|_| ()),
    );
    finish(&r, &run, &step);
    let ended = do_it(&r, new()).unwrap_err().to_string();
    assert!(ended.contains("only from running"), "{ended}");
    assert_eq!(r.count("service_spend"), 0);
}

#[test]
fn terms_that_cannot_be_reserved_are_refused() {
    let r = rig();
    let (_, step) = load(&r);
    let base = || call(&step, Some(SEAT), 2, no_caps());
    let bad: Vec<(&str, NewServiceCall)> = vec![
        (
            "no rate",
            NewServiceCall {
                rate: Rate::none("EUR"),
                ..base()
            },
        ),
        (
            "a currency that is no code",
            NewServiceCall {
                rate: Rate {
                    currency: "eur".into(),
                    ..eur()
                },
                ..base()
            },
        ),
        (
            "an amount that does not fit",
            NewServiceCall {
                price: ServicePrice {
                    micro_usd_per_unit: i64::MAX,
                    local: false,
                },
                ..base()
            },
        ),
        (
            "more than any sum could hold twice",
            NewServiceCall {
                units: 1,
                price: ServicePrice {
                    micro_usd_per_unit: i64::MAX / 2,
                    local: false,
                },
                ..base()
            },
        ),
        (
            "a price below 0",
            NewServiceCall {
                price: ServicePrice {
                    micro_usd_per_unit: -1,
                    local: false,
                },
                ..base()
            },
        ),
        (
            "a week that is no date",
            NewServiceCall {
                week: "2026-W48".into(),
                ..base()
            },
        ),
        (
            "a month that is none",
            NewServiceCall {
                caps: CallCaps::none("2026-13".into()),
                ..base()
            },
        ),
    ];
    for (what, new) in bad {
        refused(what, reserve(&r, new).map(|_| ()));
    }
    assert_eq!(r.count("service_spend"), 0);
}

/// Decisions 5 and 6: what a service reports is untrusted.
#[test]
fn a_report_never_lowers_overflows_or_frees_a_reservation() {
    let r = rig();
    let (_, step) = load(&r);
    let at = |units: Option<u64>| {
        let id = reserve(&r, call(&step, Some(SEAT), 10, no_caps())).unwrap();
        sent(&r, &id).unwrap();
        settle(&r, &id, units).unwrap();
        row(&r, &id)
    };
    assert_eq!(at(None), ended("reservation", "yes", 10, 0, None));
    assert_eq!(at(Some(0)), ended("usage", "yes", 0, 0, Some(0)));
    assert_eq!(at(Some(25)), ended("usage", "yes", 10, 15, Some(25)));
    // No amount of money: read as no report.
    for absurd in [u64::MAX, i64::MAX as u64, 1_000_000_000_000_000_000] {
        assert_eq!(at(Some(absurd)), ended("reservation", "yes", 10, 0, None));
    }
    // Nor is it one where the use costs nothing: the units are summed too.
    let free = reserve(
        &r,
        NewServiceCall {
            price: ServicePrice {
                micro_usd_per_unit: 0,
                local: true,
            },
            ..call(&step, Some(SEAT), 1, no_caps())
        },
    )
    .unwrap();
    sent(&r, &free).unwrap();
    settle(&r, &free, Some(i64::MAX as u64)).unwrap();
    assert_eq!(row(&r, &free), ended("reservation", "yes", 0, 0, None));
    // The sums stand: 10 + 0 + 25 + 3 x 10.
    let week = r.reader().company_week(CURRENCY, WEEK).unwrap();
    assert_eq!((week.settled_micro, week.reserved_micro), (65, 0));
}

/// Decision 11: a load the process left behind closes what it held as it is
/// ended: what was never sent costs nothing, the rest its reservation.
#[test]
fn an_interrupted_load_closes_what_it_left_open() {
    let r = rig();
    let (_, step) = load(&r);
    let unsent = reserve(&r, call(&step, Some(SEAT), 10, no_caps())).unwrap();
    let under_way = reserve(&r, call(&step, Some(SEAT), 20, no_caps())).unwrap();
    sent(&r, &under_way).unwrap();
    am_engine::sources::end_interrupted_loads(&r.store).unwrap();
    assert_eq!(row(&r, &unsent), ended("released", "no", 0, 0, None));
    assert_eq!(
        row(&r, &under_way),
        ended("reservation", "yes", 20, 0, None)
    );
}

/// So does every other command that ends a run whole: finished, stopped or
/// cancelled as interrupted, each with its audit entries.
#[test]
fn no_reservation_outlives_a_run_that_is_finished_stopped_or_cancelled() {
    let owner = || Actor::from(HumanActor::new("owner", "Owner"));
    for way in ["finish", "stop", "cancel"] {
        let r = rig();
        let (run, step) = load(&r);
        let unsent = reserve(&r, call(&step, Some(SEAT), 10, no_caps())).unwrap();
        let under_way = reserve(&r, call(&step, Some(SEAT), 20, no_caps())).unwrap();
        sent(&r, &under_way).unwrap();
        let (by, cmd) = match way {
            "finish" => (
                engine(),
                WriteCommand::FinishRun {
                    run_id: run.clone(),
                    status: "failed".into(),
                },
            ),
            "stop" => (
                owner(),
                WriteCommand::StopRun {
                    run_id: run.clone(),
                    calls: vec![],
                    by: StopBy::Direct,
                    nonce: None,
                },
            ),
            _ => (
                owner(),
                WriteCommand::CancelInterruptedRun {
                    run_id: run.clone(),
                },
            ),
        };
        r.store.writer().exec(by, cmd).unwrap();
        assert_eq!(
            row(&r, &unsent),
            ended("released", "no", 0, 0, None),
            "{way}"
        );
        assert_eq!(
            row(&r, &under_way),
            ended("reservation", "yes", 20, 0, None),
            "{way}"
        );
        let audit = r.audit();
        let said = |action: &str| audit.iter().filter(|e| e["action"] == action).count();
        assert_eq!(said("service_call.released"), 1, "{way}");
        assert_eq!(said("service_call.settled"), 1, "{way}");
        assert_eq!(said("run.finished") + said("run.cancelled"), 1, "{way}");
    }
}

/// A database trigger holds what the writer promises.
#[test]
fn a_row_is_inserted_reserved_never_rewritten_and_never_deleted() {
    let r = rig();
    let (_, step) = load(&r);
    let open = reserve(&r, call(&step, Some(SEAT), 10, no_caps())).unwrap();
    let done = reserve(&r, call(&step, Some(SEAT), 10, no_caps())).unwrap();
    sent(&r, &done).unwrap();
    settle(&r, &done, Some(3)).unwrap();
    let c = Connection::open(&r.db).unwrap();
    let columns: Vec<String> = c
        .prepare("SELECT name FROM pragma_table_info('service_spend')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let ends = [
        "state",
        "sent",
        "ended_as",
        "settled_micro_usd",
        "settled_micro_company",
        "excess_micro_usd",
        "excess_micro_company",
        "units_reported",
        "settled_at",
    ];
    for column in &columns {
        let set = format!("UPDATE service_spend SET {column} = 'x'");
        for id in [&open, &done] {
            let changed = c.execute(&format!("{set} WHERE id = ?1"), [id]);
            assert!(changed.is_err(), "{column} of {id} was rewritten");
        }
    }
    for end in ends {
        assert!(columns.iter().any(|c| c == end), "{end}: {columns:?}");
    }
    for sql in [
        "DELETE FROM service_spend",
        // It cannot settle in one step, before it was sent.
        "UPDATE service_spend SET state = 'settled', ended_as = 'usage', settled_micro_usd = 1,
             settled_micro_company = 1, units_reported = 1, settled_at = '2026-11-24T00:00:00.000Z'
         WHERE state = 'reserved'",
        "INSERT INTO service_spend SELECT * FROM service_spend WHERE state = 'settled'",
        "INSERT OR REPLACE INTO service_spend SELECT * FROM service_spend",
    ] {
        assert!(c.execute(sql, []).is_err(), "{sql}");
    }
    assert_eq!(row(&r, &open).state, "reserved");
    assert_eq!(row(&r, &done), ended("usage", "yes", 3, 0, Some(3)));
}

/// A run is put in a chain of its own (a trigger's row, written directly).
fn chained(r: &Rig, run: &str) {
    Connection::open(&r.db)
        .unwrap()
        .execute(
            "INSERT INTO trigger_chains (run_id, chain_id, depth, workflows, created_at)
             VALUES (?1, 'chain-1', 1, '[\"wf\"]', '2026-11-24T00:00:00.000Z')",
            [run],
        )
        .unwrap();
}

/// Decisions 1, 7 and 17: a step's paid tool meets every cap a model call
/// meets, and each counts the other's spend.
#[test]
fn every_cap_counts_model_calls_and_service_calls_together() {
    type Cap = fn(&mut CallCaps, i64);
    let scopes: [(CapScope, Cap); 9] = [
        (CapScope::Step, |c, n| c.step = Some(n)),
        (CapScope::Run, |c, n| c.run = Some(n)),
        (CapScope::SeatRun, |c, n| c.seat_run = Some(n)),
        (CapScope::SeatWeek, |c, n| c.seat_week = Some(n)),
        (CapScope::SeatMonth, |c, n| c.seat_month = Some(n)),
        (CapScope::WorkflowWeek, |c, n| c.workflow_week = Some(n)),
        (CapScope::WorkflowMonth, |c, n| c.workflow_month = Some(n)),
        (CapScope::CompanyWeek, |c, n| c.company_week = Some(n)),
        (CapScope::Chain, |c, n| c.chain = Some(n)),
    ];
    for (scope, set) in scopes {
        let r = rig();
        let run = r.run("wf", "manual", &["work"]);
        chained(&r, &run);
        let step = r.begin(&run, "work", SEAT);
        r.spend(&step, 40, WEEK);
        used(&r, &step, None, 30);
        let mut caps = no_caps();
        set(&mut caps, 100);

        let (by_service, _) = breach_of(reserve(&r, call(&step, None, 31, caps.clone())));
        let (by_model, _) = breach_of(r.reserve(&step, 31, WEEK, caps.clone()));
        for breach in [&by_service, &by_model] {
            assert_eq!(breach.scope, scope);
            assert_eq!(
                (breach.spend_micro, breach.reservation_micro),
                (70, 31),
                "{scope:?}"
            );
        }
        // Exactly the cap is allowed, and an open reservation counts.
        reserve(&r, call(&step, None, 30, caps.clone())).unwrap();
        breach_of(r.reserve(&step, 1, WEEK, caps.clone()));
        breach_of(reserve(&r, call(&step, None, 1, caps)));
        assert_eq!(r.count("service_spend"), 2, "{scope:?}");
    }
}

/// The call cap has no scope to sum: it is the one call's.
#[test]
fn a_call_cap_stops_a_service_call_over_it() {
    let r = rig();
    let (_, step) = load(&r);
    let caps = CallCaps {
        call: Some(5),
        ..no_caps()
    };
    reserve(&r, call(&step, Some(SEAT), 5, caps.clone())).unwrap();
    let (breach, _) = breach_of(reserve(&r, call(&step, Some(SEAT), 6, caps)));
    assert_eq!(breach.scope, CapScope::Call);
}

#[test]
fn spend_in_another_currency_cannot_be_checked_so_it_is_refused() {
    let r = rig();
    let (_, step) = load(&r);
    let foreign = NewServiceCall {
        rate: usd(),
        ..call(&step, Some(SEAT), 1, no_caps())
    };
    reserve(&r, foreign).unwrap();
    let caps = CallCaps {
        seat_week: Some(1_000),
        ..no_caps()
    };
    let (breach, words) = breach_of(reserve(&r, call(&step, Some(SEAT), 1, caps)));
    assert_eq!(breach.scope, CapScope::SeatWeek);
    assert!(words.contains("cannot be checked"), "{words}");
}

#[test]
fn a_service_call_raises_the_80_percent_alert() {
    let r = rig();
    let (_, step) = load(&r);
    let caps = CallCaps {
        seat_week: Some(100),
        ..no_caps()
    };
    reserve(&r, call(&step, Some(SEAT), 79, caps.clone())).unwrap();
    assert!(r.reader().budget_alerts().unwrap().is_empty());
    reserve(&r, call(&step, Some(SEAT), 1, caps)).unwrap();
    let alerts = r.reader().budget_alerts().unwrap();
    assert_eq!(alerts.len(), 1);
    assert_eq!(
        (alerts[0].scope, alerts[0].spend_micro),
        (CapScope::SeatWeek, 80)
    );
}

/// Decision 11: while Stop everything holds, the app reserves nothing.
#[test]
fn stop_everything_holds_the_apps_own_reservations() {
    let r = rig();
    let owner = || Actor::from(HumanActor::new("owner", "Owner"));
    let (run, step) = load(&r);
    r.store
        .writer()
        .exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
        .unwrap();
    refused(
        "a load of the app's",
        reserve(&r, call(&step, Some(SEAT), 1, no_caps())).map(|_| ()),
    );
    finish(&r, &run, &step);

    let (run, step) = (new_id(), new_id());
    r.store
        .writer()
        .exec(
            owner(),
            WriteCommand::Load(LoadCommand::Begin {
                run_id: run,
                step_run_id: step.clone(),
                source_id: SOURCE.into(),
                origin: "manual".into(),
            }),
        )
        .unwrap();
    reserve(&r, call(&step, Some(SEAT), 1, no_caps())).unwrap();
}

struct Rng(u64);

impl Rng {
    /// In `0..n`.
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// Any order of reserve, send, settle, release and the load's end: a
/// reservation is taken exactly while it fits every cap, spend passes a cap
/// only by what a service reported above its reservation, and no ended load
/// holds an open one.
#[test]
fn any_order_of_calls_keeps_the_caps_and_leaves_nothing_open() {
    for seed in 1..=40u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let r = rig();
        let (run_cap, seat_cap) = (60 + rng.below(60) as i64, 150 + rng.below(150) as i64);
        let caps = CallCaps {
            run: Some(run_cap),
            seat_week: Some(seat_cap),
            ..no_caps()
        };
        let mut spent = 0i64;
        for _ in 0..4 {
            let (run, step) = load(&r);
            let mut in_run = 0i64;
            // (id, units, sent)
            let mut open: Vec<(String, i64, bool)> = Vec::new();
            for _ in 0..14 {
                let pick = rng.below(open.len().max(1) as u64) as usize;
                match rng.below(4) {
                    0 | 1 => {
                        let units = 1 + rng.below(40) as i64;
                        let held: i64 = open.iter().map(|o| o.1).sum();
                        let fits = in_run + held + units <= run_cap
                            && spent + in_run + held + units <= seat_cap;
                        let got = reserve(&r, call(&step, Some(SEAT), units as u64, caps.clone()));
                        assert_eq!(got.is_ok(), fits, "seed {seed}: {got:?}");
                        if let Ok(id) = got {
                            open.push((id, units, false));
                        }
                    }
                    _ if open.is_empty() => {}
                    2 if !open[pick].2 && rng.below(3) > 0 => {
                        sent(&r, &open[pick].0).unwrap();
                        open[pick].2 = true;
                    }
                    _ => {
                        let (id, units, was_sent) = open.remove(pick);
                        if !was_sent {
                            release(&r, &id).unwrap();
                            continue;
                        }
                        let report = (rng.below(4) > 0).then(|| rng.below(60));
                        settle(&r, &id, report).unwrap();
                        in_run += report.map_or(units, |n| n as i64);
                    }
                }
            }
            finish(&r, &run, &step);
            // What was sent counts at its reservation, the rest at nothing.
            in_run += open.iter().filter(|o| o.2).map(|o| o.1).sum::<i64>();
            spent += in_run;
            let week = r.reader().company_week(CURRENCY, WEEK).unwrap();
            assert_eq!(
                (week.settled_micro, week.reserved_micro),
                (spent, 0),
                "seed {seed}"
            );
        }
        assert_eq!(r.reader().verify_audit_chain().unwrap(), None);
    }
}
