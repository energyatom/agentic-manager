//! Story 4.31 (owner answer to PR 161, question 5; its second review's test
//! gap): `PauseForBudget` begins a queued attempt only for a step-cap count
//! breach. Any other breach given with a `GateStart` is refused and nothing
//! is written.
#![forbid(unsafe_code)]

use am_domain::{Actor, InboxKind, Taint};
use am_store::{
    BreachKind, CapBreach, CapScope, CapUnit, GateStart, NewInboxItem, Store, StoreError,
    WriteCommand, new_id,
};

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

/// A breach whose numbers fit the queued second step (cap 1, one attempt
/// begun before it), so only its scope and unit can get it refused.
fn breach(run: &str, scope: CapScope, unit: CapUnit) -> CapBreach {
    CapBreach {
        scope,
        scope_key: run.into(),
        period: run.into(),
        spend_micro: 1,
        reservation_micro: 1,
        cap_micro: 1,
        currency: "EUR".into(),
        kind: BreachKind::Over,
        workflows: vec!["wf".into()],
        unit,
    }
}

#[test]
fn a_queued_attempt_is_held_only_by_a_step_cap_count_breach() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let exec = |cmd| store.writer().exec(engine(), cmd);
    let reader = || store.reader().unwrap();
    let run = new_id();
    exec(WriteCommand::CreateRun {
        run_id: run.clone(),
        workflow: "wf".into(),
        origin: "manual".into(),
        steps: vec!["a".into(), "gate".into()],
        config_hash: None,
        accounts_sha256: None,
        destinations: Vec::new(),
        branches: vec![],
        hand_offs: vec![],
    })
    .unwrap();
    let steps = reader().steps(&run).unwrap();
    exec(WriteCommand::StartAttempt {
        step_run_id: steps[0].id.clone(),
        inputs: vec![],
        taint: Taint::Clean,
        prompt: vec![],
        writes: am_store::AttemptWrites {
            seat: "seat-work".into(),
            table: None,
            document: None,
        },
        started_at: am_store::now(),
    })
    .unwrap();
    let gate = steps[1].id.clone();
    let hold = |scope, unit| {
        exec(WriteCommand::PauseForBudget {
            step_run_id: gate.clone(),
            breach: breach(&run, scope, unit),
            item: NewInboxItem {
                id: new_id(),
                kind: InboxKind::BudgetAsk,
                payload: None,
                taint: Taint::Clean,
                title: "stopped at its budget".into(),
                body: "the step cap".into(),
                max_returns: None,
            },
            start: Some(GateStart {
                inputs: vec![],
                taint: Taint::Clean,
            }),
        })
    };

    for (scope, unit) in [
        (CapScope::Call, CapUnit::Count),
        (CapScope::Step, CapUnit::Money),
        (CapScope::Run, CapUnit::Money),
    ] {
        let refused = hold(scope, unit);
        match refused {
            Err(StoreError::Invalid(why)) => assert!(
                why.contains("only a queued gate past the step cap begins at its budget"),
                "{scope:?} {unit:?}: {why}"
            ),
            other => panic!("{scope:?} {unit:?} was not refused: {other:?}"),
        }
        assert_eq!(reader().steps(&run).unwrap()[1].status, "queued");
        assert!(reader().inbox_items(&run).unwrap().is_empty());
        assert!(reader().budget_breaches(&run).unwrap().is_empty());
    }

    // The same numbers as a step-cap count breach are held, so the scope and
    // unit alone refused the others.
    hold(CapScope::Step, CapUnit::Count).unwrap();
    assert_eq!(reader().steps(&run).unwrap()[1].status, "waiting_human");
    assert_eq!(reader().budget_breaches(&run).unwrap().len(), 1);
}

/// The store decides the breach from the gate's own place: a step-cap
/// breach whose numbers do not match the place the queued gate takes by
/// beginning (it would be attempt 2 of the run) is refused, and nothing is
/// written, not even the start.
#[test]
fn a_queued_gate_is_held_only_by_the_breach_its_own_place_makes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let exec = |cmd| store.writer().exec(engine(), cmd);
    let reader = || store.reader().unwrap();
    let run = new_id();
    exec(WriteCommand::CreateRun {
        run_id: run.clone(),
        workflow: "wf".into(),
        origin: "manual".into(),
        steps: vec!["a".into(), "gate".into()],
        config_hash: None,
        accounts_sha256: None,
        destinations: Vec::new(),
        branches: vec![],
        hand_offs: vec![],
    })
    .unwrap();
    let steps = reader().steps(&run).unwrap();
    exec(WriteCommand::StartAttempt {
        step_run_id: steps[0].id.clone(),
        inputs: vec![],
        taint: Taint::Clean,
        prompt: vec![],
        writes: am_store::AttemptWrites {
            seat: "seat-work".into(),
            table: None,
            document: None,
        },
        started_at: am_store::now(),
    })
    .unwrap();
    let gate = steps[1].id.clone();
    let hold = |cap: i64, before: i64| {
        exec(WriteCommand::PauseForBudget {
            step_run_id: gate.clone(),
            breach: CapBreach {
                cap_micro: cap,
                spend_micro: before,
                ..breach(&run, CapScope::Step, CapUnit::Count)
            },
            item: NewInboxItem {
                id: new_id(),
                kind: InboxKind::BudgetAsk,
                payload: None,
                taint: Taint::Clean,
                title: "stopped at its budget".into(),
                body: "the step cap".into(),
                max_returns: None,
            },
            start: Some(GateStart {
                inputs: vec![],
                taint: Taint::Clean,
            }),
        })
    };

    // Cap 2: attempt 2 fits, so there is no breach to hold it at. Cap 1
    // with none or two before it: not the gate's place.
    for (cap, before) in [(2, 1), (1, 0), (1, 2)] {
        match hold(cap, before) {
            Err(StoreError::Invalid(why)) => assert!(
                why.contains("does not match this step-cap breach"),
                "cap {cap}, {before} before: {why}"
            ),
            other => panic!("cap {cap}, {before} before was not refused: {other:?}"),
        }
        let held = &reader().steps(&run).unwrap()[1];
        assert_eq!(held.status, "queued", "cap {cap}, {before} before");
        assert!(held.started_at.is_none(), "cap {cap}, {before} before");
        assert!(reader().inbox_items(&run).unwrap().is_empty());
        assert!(reader().budget_breaches(&run).unwrap().is_empty());
    }

    // Its own place (attempt 2, one before it, cap 1) holds it.
    hold(1, 1).unwrap();
    assert_eq!(reader().steps(&run).unwrap()[1].status, "waiting_human");
    assert_eq!(reader().budget_breaches(&run).unwrap().len(), 1);
}

/// A step-cap refusal counts the attempts begun before this one (migration
/// 0041 counts every attempt, with or without a model call), not those
/// started.
#[test]
fn a_step_cap_refusal_counts_the_attempts_begun_before_it() {
    let words = breach("run-1", CapScope::Step, CapUnit::Count).words();
    assert!(
        words.contains("1 step attempts begun before it in this run"),
        "{words}"
    );
}
