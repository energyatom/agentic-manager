//! Epic 3 story 14, money per branch (AD-9 "Branches", AD-40 "Budget";
//! plan F13): every branch call reserves before it is made, in one writer
//! transaction, against its own branch step scope and the shared run, seat,
//! workflow and company scopes. No cap is checked here (epic 4 story 2).
//!
//! The rig is `support/fanout.rs`, every model priced as a cloud model in
//! EUR so each reservation has an amount. FakeLlm only. Written before the
//! run graph exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/fanout.rs"]
mod fanout;

use std::sync::Arc;

use am_domain::money::{CallPrice, Rate};
use am_engine::run::{RunMoney, RunPlan, StepPlan};
use am_testkit::{FakeLlm, ScriptedTurn};
use fanout::*;
use support::*;

fn cloud() -> CallPrice {
    CallPrice {
        input_micro_usd_per_mtok: 3_000_000,
        output_micro_usd_per_mtok: 15_000_000,
        local: false,
    }
}

fn eur() -> RunMoney {
    RunMoney {
        rate: Rate {
            currency: "EUR".into(),
            company_micro_per_usd: Some(920_000),
            snapshot: "a".repeat(64),
            prices_updated: Some("2026-11-20".into()),
        },
        ..money()
    }
}

fn priced(step: StepPlan, team: &str) -> StepPlan {
    StepPlan {
        price: Some(cloud()),
        seat_team: team.into(),
        ..step
    }
}

fn reporting(text: &str) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text(text).usage(1_000, 100),
    ]))
}

/// F13 (AD-9, AD-40): three priced branches, each of its own team, and a
/// priced fan-in. Each branch call has exactly one ledger row, written with
/// its `model_call.reserved` entry (one per call: one transaction each),
/// naming the branch's own step run, its branch key and seat, its team, the
/// run's workflow and week, at the call's reserved amount; the fan-in's row
/// names no branch; every row is settled; the run's ledger is exactly the
/// call list.
#[tokio::test]
async fn each_branch_call_writes_one_reservation_against_its_step_scope_and_the_shared_scopes_in_one_writer_transaction()
 {
    let p = project();
    let teams = ["core", "side", "core"];
    let branches: Vec<StepPlan> = SEATS
        .iter()
        .zip(teams)
        .map(|(seat, team)| priced(branch(seat, reporting(&says(seat))), team))
        .collect();
    let base = fan_plan(
        branches,
        4,
        Some((all(&SEATS), priced(fan_in(reporting(GATHERED)), "core"))),
    );
    let plan = RunPlan {
        money: eur(),
        steps: base
            .steps
            .iter()
            .map(|s| priced(s.clone(), if s.key == FAN { teams[0] } else { "core" }))
            .collect(),
        ..base
    };

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(j.ledger.len(), j.calls.len(), "one ledger row per call");
    let reserved = j.entries("model_call.reserved");
    assert_eq!(
        reserved.len(),
        j.calls.len(),
        "one reservation entry per call"
    );
    for (seat, team) in SEATS.iter().zip(teams) {
        let b = branch_row(&j, seat);
        let calls = j.calls_of(&b.id);
        assert_eq!(calls.len(), 1, "{seat}: {calls:#?}");
        let rows: Vec<_> = j
            .ledger
            .iter()
            .filter(|l| l.model_call_id == calls[0].id)
            .collect();
        assert_eq!(rows.len(), 1, "{seat}: one row");
        let l = rows[0];
        assert_eq!(l.step_run_id, b.id, "{seat}: its own step scope");
        assert_eq!(l.branch_key.as_deref(), Some(*seat));
        assert_eq!(l.seat.as_deref(), Some(*seat));
        assert_eq!(l.team.as_deref(), Some(team));
        assert_eq!(l.workflow, "wf");
        assert!(l.week.is_some());
        assert!(l.reserved_micro_usd > 0, "{l:#?}");
        assert_eq!(l.state, "settled");
        assert_eq!(
            reserved
                .iter()
                .filter(|e| e.to_string().contains(&calls[0].id))
                .count(),
            1,
            "{seat}: its reservation is one entry"
        );
    }
    let g = gather_row(&j);
    let gather_calls = j.calls_of(&g.id);
    assert_eq!(gather_calls.len(), 1);
    let l = j
        .ledger
        .iter()
        .find(|l| l.model_call_id == gather_calls[0].id)
        .unwrap();
    assert_eq!(l.branch_key, None);
    assert_eq!(l.step_run_id, g.id);
    let total: i64 = j.ledger.iter().map(|l| l.settled_micro_usd.unwrap()).sum();
    let spent: i64 = j
        .calls
        .iter()
        .map(|c| {
            j.ledger
                .iter()
                .find(|l| l.model_call_id == c.id)
                .unwrap()
                .settled_micro_usd
                .unwrap()
        })
        .sum();
    assert_eq!(total, spent, "the ledger totals equal the call list");
}
