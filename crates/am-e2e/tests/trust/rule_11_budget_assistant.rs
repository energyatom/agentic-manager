//! Trust test, RULE-11 (epic 4 story 2; AD-9; plan matrix row "Assistant"):
//! the Assistant's spend (no seat, no run) is reserved with
//! `WriteCommand::ReserveAssistantCall` and settled with
//! `SettleAssistantCall` in `assistant_spend`; it counts toward the
//! company week, and it is refused past the call cap or the company week
//! with `StoreError::OverCap`, nothing written and no Inbox item.
//!
//! Store level, on `support/budget.rs` (its header pins the API). Written
//! before the API exists (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "support/budget.rs"]
mod budget;

use am_store::{BreachKind, CallCaps, CapScope, StoreError, WriteCommand, new_id};
use budget::*;

const R: u32 = 100_000;
const RI: i64 = R as i64;

fn reserve_assistant(
    r: &Rig,
    max: u32,
    week: &str,
    call_cap: Option<i64>,
    company_week: Option<i64>,
) -> Result<String, StoreError> {
    let call = new_id();
    r.exec(WriteCommand::ReserveAssistantCall {
        call_id: call.clone(),
        price: per_token(),
        rate: eur(),
        counted_input_tokens: 0,
        max_output_tokens: max,
        week: week.into(),
        month: MONTH.into(),
        call_cap,
        company_week,
    })?;
    Ok(call)
}

fn settle_assistant(r: &Rig, call: &str, usage: Option<u64>) {
    r.exec(WriteCommand::SettleAssistantCall {
        call_id: call.into(),
        usage: usage.and_then(out),
    })
    .unwrap_or_else(|e| panic!("settle the Assistant's call: {e}"));
}

/// Assistant spend counts toward a run call's company week.
#[test]
fn assistant_spend_counts_toward_the_company_week_of_a_run_call() {
    let r = rig();
    let call = reserve_assistant(&r, R, WEEK, None, None).unwrap();
    settle_assistant(&r, &call, None);
    assert_eq!(r.count("assistant_spend"), 1);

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
    assert_eq!(b.spend_micro, RI, "the Assistant's settled spend");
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

/// A missing usage settles at the reservation; a reported one at its
/// amount; an unsettled reservation counts at the reservation.
#[test]
fn assistant_spend_counts_settled_or_reserved() {
    let r = rig();
    let a = reserve_assistant(&r, R, WEEK, None, None).unwrap();
    settle_assistant(&r, &a, Some(10_000));
    reserve_assistant(&r, R, WEEK, None, None).unwrap();
    let before = r.count("assistant_spend");
    let res = reserve_assistant(&r, R, WEEK, None, Some(2 * RI + 10_000 - 1));
    let (b, words) = breach_of(res);
    assert_eq!(b.scope, CapScope::CompanyWeek);
    assert_eq!(b.spend_micro, RI + 10_000);
    assert!(words.contains("nothing was written"), "{words}");
    assert_eq!(r.count("assistant_spend"), before);
}

/// Run spend counts toward the Assistant's company week; another week's
/// does not.
#[test]
fn the_assistant_is_refused_past_the_company_week_with_nothing_written() {
    let r = rig();
    r.spent_run("wf", "seat-a", R, WEEK);
    r.spent_run("wf-other", "seat-b", R, EARLY_WEEK);
    let res = reserve_assistant(&r, R, WEEK, None, Some(2 * RI - 1));
    let (b, _) = breach_of(res);
    assert_eq!(b.scope, CapScope::CompanyWeek);
    assert_eq!(b.scope_key, "");
    assert_eq!(b.period, WEEK);
    assert_eq!(b.spend_micro, RI);
    assert_eq!(b.cap_micro, 2 * RI - 1);
    assert!(matches!(b.kind, BreachKind::Over));
    assert_eq!(r.count("assistant_spend"), 0);
    assert_eq!(r.count("inbox_items"), 0, "no Inbox item for the Assistant");
    reserve_assistant(&r, R, WEEK, None, Some(2 * RI)).expect("at the cap");
}

#[test]
fn the_assistant_is_refused_past_its_call_cap() {
    let r = rig();
    let res = reserve_assistant(&r, R, WEEK, Some(RI - 1), None);
    let (b, words) = breach_of(res);
    assert_eq!(b.scope, CapScope::Call);
    assert_eq!(b.cap_micro, RI - 1);
    assert_eq!(b.reservation_micro, RI);
    assert!(words.contains("refused"), "{words}");
    assert_eq!(r.count("assistant_spend"), 0);
    assert_eq!(r.count("inbox_items"), 0);
    reserve_assistant(&r, R, WEEK, Some(RI), None).expect("at the call cap");
}

/// An Assistant reservation settles once only.
#[test]
fn an_assistant_call_settles_once() {
    let r = rig();
    let call = reserve_assistant(&r, R, WEEK, None, None).unwrap();
    // Review round 1: only the app settles it; any other actor is refused.
    let by_person = r.store.writer().exec(
        am_domain::Actor::Assistant {
            proposal: uuid::Uuid::nil(),
        },
        WriteCommand::SettleAssistantCall {
            call_id: call.clone(),
            usage: None,
        },
    );
    assert!(
        by_person.is_err(),
        "only Actor::System settles the Assistant's call"
    );
    settle_assistant(&r, &call, None);
    let again = r.exec(WriteCommand::SettleAssistantCall {
        call_id: call,
        usage: None,
    });
    assert!(again.is_err(), "a second settle is refused");
}
