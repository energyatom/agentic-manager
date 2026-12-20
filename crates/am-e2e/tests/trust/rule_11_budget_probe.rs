//! Trust test, RULE-11 (story 4.18d, PR 219 question 1 (a); AD-9; DR-276,
//! DR-285): a capability probe on a paid key is reserved with
//! `WriteCommand::ReserveProbeCall` and settled with `SettleProbeCall` in
//! `probe_spend` (migration 0053); it counts toward the company week, it is
//! refused past the company week with `StoreError::OverCap`, nothing
//! written and no Inbox item, and only a person (the probe is the owner's
//! command) reserves or settles it.
//!
//! Pins (plan, Boundaries):
//!
//! ```text
//! WriteCommand::ReserveProbeCall { call_id: String, account_id: String, model: String,
//!     price: CallPrice, rate: Rate, counted_input_tokens: u64, max_output_tokens: u32,
//!     week: String, month: String, company_week: Option<i64> }
//! WriteCommand::SettleProbeCall { call_id: String, usage: Option<Usage> }
//! audit `probe_call.reserved`, `probe_call.settled`
//! ```
//!
//! Store level, on `support/budget.rs`. Written before the API exists.
#![forbid(unsafe_code)]

#[path = "support/budget.rs"]
mod budget;

use am_domain::Actor;
use am_store::{CallCaps, CapScope, StoreError, WriteCommand, new_id};
use budget::*;

const R: u32 = 100_000;
const RI: i64 = R as i64;

fn person() -> Actor {
    am_domain::HumanActor::new("owner", "Owner").into()
}

fn reserve_cmd(call: &str, max: u32, week: &str, company_week: Option<i64>) -> WriteCommand {
    WriteCommand::ReserveProbeCall {
        call_id: call.to_string(),
        account_id: "cloud".into(),
        model: "m".into(),
        price: per_token(),
        rate: eur(),
        counted_input_tokens: 0,
        max_output_tokens: max,
        week: week.into(),
        month: MONTH.into(),
        company_week,
    }
}

fn reserve_probe(
    r: &Rig,
    max: u32,
    week: &str,
    company_week: Option<i64>,
) -> Result<String, StoreError> {
    let call = new_id();
    r.store
        .writer()
        .exec(person(), reserve_cmd(&call, max, week, company_week))?;
    Ok(call)
}

fn settle_probe(r: &Rig, call: &str, usage: Option<u64>) -> Result<(), StoreError> {
    r.store.writer().exec(
        person(),
        WriteCommand::SettleProbeCall {
            call_id: call.into(),
            usage: usage.and_then(out),
        },
    )
}

/// A probe's spend counts toward a run call's company week.
#[test]
fn probe_spend_counts_toward_the_company_week_of_a_run_call() {
    let r = rig();
    let call = reserve_probe(&r, R, WEEK, None).unwrap();
    settle_probe(&r, &call, None).unwrap();
    assert_eq!(r.count("probe_spend"), 1);

    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let before = r.rows();
    let res = r.reserve(
        &step,
        R,
        WEEK,
        CallCaps {
            company_week: Some(2 * RI - 1),
            ..no_caps()
        },
    );
    let (b, _) = breach_of(res);
    assert_eq!(b.scope, CapScope::CompanyWeek);
    assert_eq!(b.spend_micro, RI, "the probe's settled spend");
    assert_eq!(r.rows(), before);
    r.reserve(
        &step,
        R,
        WEEK,
        CallCaps {
            company_week: Some(2 * RI),
            ..no_caps()
        },
    )
    .expect("equal to the cap passes");
}

/// Run spend and an open probe reservation count toward a probe's company
/// week; past it the probe is refused with nothing written and no Inbox
/// item.
#[test]
fn a_probe_is_refused_past_the_company_week_with_nothing_written() {
    let r = rig();
    r.spent_run("wf", "seat-a", R, WEEK);
    r.spent_run("wf-other", "seat-b", R, EARLY_WEEK);
    let open = reserve_probe(&r, R, WEEK, None).unwrap();
    let res = reserve_probe(&r, R, WEEK, Some(3 * RI - 1));
    let (b, words) = breach_of(res);
    assert_eq!(b.scope, CapScope::CompanyWeek);
    assert_eq!(b.period, WEEK);
    assert_eq!(b.spend_micro, 2 * RI, "run spend and the open probe");
    assert!(words.contains("nothing was written"), "{words}");
    assert_eq!(r.count("probe_spend"), 1);
    assert_eq!(r.count("inbox_items"), 0, "no Inbox item for a probe");
    reserve_probe(&r, R, WEEK, Some(3 * RI)).expect("at the cap");
    settle_probe(&r, &open, Some(10)).unwrap();
}

/// Usage settles at its amount, once; a missing usage at the reservation.
#[test]
fn a_probe_call_settles_once_from_usage() {
    let r = rig();
    let a = reserve_probe(&r, R, WEEK, None).unwrap();
    settle_probe(&r, &a, Some(10_000)).unwrap();
    assert!(settle_probe(&r, &a, None).is_err(), "a second settle");
    let b = reserve_probe(&r, R, WEEK, None).unwrap();
    settle_probe(&r, &b, None).unwrap();
    let lines = r
        .reader()
        .budget_lines(
            &am_store::Budgets {
                company_week: Some(10 * RI),
                ..Default::default()
            },
            CURRENCY,
            WEEK,
            MONTH,
        )
        .unwrap();
    let week = lines
        .iter()
        .find(|l| l.scope == CapScope::CompanyWeek)
        .expect("the company week line");
    assert_eq!(week.settled_micro, RI + 10_000);
    assert_eq!(r.actions("probe_call.reserved").len(), 2);
    let settled = r.actions("probe_call.settled");
    assert_eq!(settled.len(), 2);
    assert!(settled.iter().any(|e| e.to_string().contains("cloud")));
}

/// Review round 1 (low 2): a reply's usage that costs more than the
/// reservation settles at the reservation; the excess is in the audit.
#[test]
fn a_probe_settles_at_most_at_its_reservation_and_audits_the_excess() {
    let r = rig();
    let a = reserve_probe(&r, R, WEEK, None).unwrap();
    settle_probe(&r, &a, Some(2 * u64::from(R))).unwrap();
    let lines = r
        .reader()
        .budget_lines(
            &am_store::Budgets {
                company_week: Some(10 * RI),
                ..Default::default()
            },
            CURRENCY,
            WEEK,
            MONTH,
        )
        .unwrap();
    let week = lines
        .iter()
        .find(|l| l.scope == CapScope::CompanyWeek)
        .expect("the company week line");
    assert_eq!(week.settled_micro, RI, "clamped to the reservation");
    let settled = r.actions("probe_call.settled");
    assert_eq!(settled.len(), 1);
    let entry = &settled[0];
    let details = &entry["args"];
    assert_eq!(
        details["excess_micro_usd"].as_i64(),
        Some(RI),
        "2R tokens settled against an R reservation: {entry}"
    );
    assert_eq!(details["settled_micro_usd"].as_i64(), Some(RI), "{entry}");
}

/// Review round 1 (low 3): while Stop everything holds, a probe's call is
/// not reserved (so not sent), with nothing written.
#[test]
fn a_probe_is_not_reserved_while_stop_everything_holds() {
    let r = rig();
    r.store
        .writer()
        .exec(person(), WriteCommand::SetGlobalStop { nonce: None })
        .unwrap();
    let res = reserve_probe(&r, R, WEEK, None);
    let words = res.expect_err("refused while stopped").to_string();
    assert!(words.contains("Stop everything"), "{words}");
    assert!(words.contains("nothing was written"), "{words}");
    assert_eq!(r.count("probe_spend"), 0);
}

/// Only a person reserves or settles a probe's call; every other actor is
/// refused with nothing written.
#[test]
fn only_a_person_reserves_or_settles_a_probe() {
    let r = rig();
    let others: Vec<Actor> = vec![
        engine(),
        Actor::Assistant {
            proposal: uuid::Uuid::nil(),
        },
    ];
    for actor in &others {
        let call = new_id();
        let res = r
            .store
            .writer()
            .exec(actor.clone(), reserve_cmd(&call, R, WEEK, None));
        assert!(res.is_err(), "{actor:?} reserved a probe");
    }
    assert_eq!(r.count("probe_spend"), 0);
    let call = reserve_probe(&r, R, WEEK, None).unwrap();
    for actor in &others {
        let res = r.store.writer().exec(
            actor.clone(),
            WriteCommand::SettleProbeCall {
                call_id: call.clone(),
                usage: None,
            },
        );
        assert!(res.is_err(), "{actor:?} settled a probe");
    }
    settle_probe(&r, &call, None).unwrap();
}

/// `probe_spend` keeps its rows: a delete is refused by the store itself.
#[test]
fn probe_spend_rows_are_never_deleted() {
    let r = rig();
    reserve_probe(&r, R, WEEK, None).unwrap();
    let conn = rusqlite::Connection::open(&r.db).unwrap();
    assert!(conn.execute("DELETE FROM probe_spend", []).is_err());
    assert_eq!(r.count("probe_spend"), 1);
}
