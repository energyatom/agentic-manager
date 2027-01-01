//! Trust test, RULE-11 (story 12.38; AD-9 as amended 2026-12-31, DR-559):
//! above a cap a use goes through only if its price is known to be 0 and it
//! runs on this Mac; every other use is refused as before. The refused fires
//! of a schedule at one cap share one Budget ask, also after the person
//! answered 'Leave stopped', until another cap, a new period or a changed
//! cap. The chain's cap is in `../engine/trigger_chain_budget.rs`, a load
//! through the app in `connectors_caps_spend.rs`. No network, no real model.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_ask.rs"]
mod budget_ask;

#[path = "support/budget_run.rs"]
mod budget_run;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Barrier};

use am_domain::money::{CallPrice, ServicePrice};
use am_domain::{
    Actor, BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EventSink, LlmProvider,
    ModelCapabilities, ProviderError,
};
use am_engine::run::{ModelLink, RunPlan, StepPlan, run_plan};
use am_store::{
    Budgets, CallCaps, CapScope, LoadCommand, NewServiceCall, ORIGIN_SCHEDULED, SeatCaps,
    ServiceCommand, StopBy, StoreError, WorkflowCaps, WriteCommand, new_id,
};
use am_testkit::{FakeClock, FakeLlm, ScriptedTurn};
use budget::*;
use budget_ask::ask_item;
use budget_run::*;
use support::{journal, owner, step};
use tokio_util::sync::CancellationToken;

const SEAT: &str = "seat-a";
/// What is spent in every scope before a test's own use: 0.1 EUR.
const R: u32 = 100_000;
/// A cap that spend is over.
const CAP: i64 = R as i64 / 2;

fn seat_caps(caps: SeatCaps) -> Budgets {
    Budgets {
        seats: BTreeMap::from([(SEAT.to_string(), caps)]),
        ..Budgets::default()
    }
}

fn seat_week(cap: i64) -> Budgets {
    seat_caps(SeatCaps {
        per_week: Some(cap),
        ..no_seat_caps(&[WF])
    })
}

/// A store in which [`SEAT`] and [`WF`] spent [`R`] in [`WEEK`].
fn spent() -> Rig {
    let r = rig();
    r.spent_run(WF, SEAT, R, WEEK);
    r
}

fn says(text: &str) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![ScriptedTurn::text(text).usage(10, 20)]))
}

/// A step of [`SEAT`] on a model of this Mac.
fn free_step(key: &str, provider: Arc<dyn LlmProvider>) -> StepPlan {
    StepPlan {
        seat: SEAT.into(),
        ..step(key, provider)
    }
}

/// The Budget asks of every run, each once.
fn asks(r: &Rig) -> Vec<am_store::InboxItemRow> {
    budget_asks(&journal(&r.db))
}

// ------------------------------------------------------------ what goes on

#[tokio::test]
async fn over_a_cap_a_model_on_this_mac_goes_on_and_a_paid_one_does_not() {
    let cases: [(&str, Budgets); 5] = [
        ("seat week", seat_week(CAP)),
        (
            "seat month",
            seat_caps(SeatCaps {
                per_month: Some(CAP),
                ..no_seat_caps(&[WF])
            }),
        ),
        (
            "workflow week",
            workflow_caps(WorkflowCaps {
                per_week: Some(CAP),
                ..no_workflow_caps()
            }),
        ),
        (
            "workflow month",
            workflow_caps(WorkflowCaps {
                per_month: Some(CAP),
                ..no_workflow_caps()
            }),
        ),
        (
            "company week",
            Budgets {
                company_week: Some(CAP),
                ..Budgets::default()
            },
        ),
    ];
    for (cap, budgets) in cases {
        let r = spent();
        let here = says("done here");
        let plan = capped_plan(vec![free_step("work", here.clone())], budgets.clone());
        let ran = run_from(&r.store, &plan, "manual").await;
        assert_eq!(ran.status, "succeeded", "{cap}: {ran:?}");
        assert_eq!(here.calls(), 1, "{cap}");
        let ledger = r.reader().ledger_for_run(&ran.run_id).unwrap();
        assert_eq!(ledger.len(), 1, "{cap}");
        assert_eq!(
            (
                ledger[0].reserved_micro_company,
                ledger[0].settled_micro_company
            ),
            (Some(0), Some(0)),
            "{cap}"
        );
        assert!(asks(&r).is_empty(), "{cap}");

        let paid = paying("never said", 1);
        let plan = capped_plan(vec![priced_step("work", SEAT, 1, paid.clone())], budgets);
        let ran = run_from(&r.store, &plan, "manual").await;
        assert_eq!(ran.status, "waiting_human", "{cap}");
        assert_eq!(paid.calls(), 0, "{cap}");
    }
}

/// The run's own caps, passed by a call that used more than it reserved.
#[tokio::test]
async fn over_a_runs_own_cap_a_model_on_this_mac_goes_on() {
    for (cap, budgets) in [
        (
            "run",
            workflow_caps(WorkflowCaps {
                per_run: Some(R.into()),
                ..no_workflow_caps()
            }),
        ),
        (
            "seat per run",
            seat_caps(SeatCaps {
                per_run: Some(R.into()),
                ..no_seat_caps(&[WF])
            }),
        ),
    ] {
        let r = rig();
        let here = says("done here");
        let plan = capped_plan(
            vec![
                priced_step("first", SEAT, R, paying("over", 3 * u64::from(R))),
                free_step("second", here.clone()),
            ],
            budgets,
        );
        let ran = run_from(&r.store, &plan, "manual").await;
        assert_eq!(
            (ran.status.as_str(), here.calls()),
            ("succeeded", 1),
            "{cap}"
        );
    }
}

// --------------------------------------------------------- what is refused

/// A model behind a local server that says it runs elsewhere, or whose place
/// could not be read.
struct Elsewhere(Arc<FakeLlm>);

impl LlmProvider for Elsewhere {
    fn account_id(&self) -> String {
        self.0.account_id()
    }
    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.0.capabilities(model)
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        self.0.check_file_parts(request)
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        self.0.stream(request, cancel, sink)
    }
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        true
    }
}

fn cloud_at_zero() -> CallPrice {
    CallPrice {
        input_micro_usd_per_mtok: 0,
        output_micro_usd_per_mtok: 0,
        local: false,
    }
}

#[tokio::test]
async fn over_a_cap_a_model_that_costs_0_but_is_not_known_to_be_here_is_refused() {
    let llm = says("never said");
    let cases = [
        (
            "a cloud Account priced at 0",
            StepPlan {
                price: Some(cloud_at_zero()),
                ..free_step("work", llm.clone())
            },
        ),
        (
            "a local server's cloud model",
            StepPlan {
                model: "example:cloud".into(),
                ..free_step("work", llm.clone())
            },
        ),
        (
            "a model that its server reports elsewhere",
            free_step("work", Arc::new(Elsewhere(llm.clone()))),
        ),
    ];
    for (what, step) in cases {
        let r = spent();
        let ran = run_from(&r.store, &capped_plan(vec![step], seat_week(CAP)), "manual").await;
        assert_eq!(ran.status, "waiting_human", "{what}");
        let asked = asks(&r);
        assert_eq!(asked.len(), 1, "{what}");
        let body = asked[0].body.words();
        assert!(body.contains("seat week cap"), "{what}: {body}");
        assert!(body.contains(ONLY_FREE_HERE), "{what}: {body}");
    }
    assert_eq!(llm.calls(), 0);
}

/// What a Budget ask says still goes on once spend is over the cap.
const ONLY_FREE_HERE: &str =
    "Once spend is over the cap, only a use that costs nothing and runs on this Mac goes on.";

#[tokio::test]
async fn a_model_with_no_price_is_never_called() {
    let r = spent();
    let llm = says("never said");
    let unpriced = StepPlan {
        price: None,
        ..free_step("work", llm.clone())
    };
    let plan = capped_plan(vec![unpriced], seat_week(CAP));
    let ran = run_plan(&r.store, owner(), "manual", &plan, CancellationToken::new()).await;
    assert!(
        ran.as_ref().map_or(true, |o| o.status != "succeeded"),
        "{ran:?}"
    );
    assert_eq!(llm.calls(), 0);
    assert_eq!(r.count("ledger"), 1, "only what was spent before");
}

/// Each try is decided by its own link.
#[tokio::test(start_paused = true)]
async fn over_a_cap_a_free_models_paid_fallback_is_refused() {
    let r = spent();
    let here = Arc::new(FakeLlm::new(vec![ScriptedTurn::fail(
        ProviderError::Http {
            status: 400,
            body: "test".into(),
            retry_after_ms: None,
        },
    )]));
    let paid = paying("never said", 1);
    let step = StepPlan {
        fallbacks: vec![ModelLink {
            account: "paid".into(),
            model: "paid-model".into(),
            display: "paid-model".into(),
            provider: paid.clone(),
            price: per_token(),
        }],
        ..free_step("work", here.clone())
    };
    let plan = capped_plan(vec![step], seat_week(CAP));
    let ran = run_from(&r.store, &plan, "manual").await;
    assert_eq!(ran.status, "waiting_human");
    assert_eq!((here.calls(), paid.calls()), (1, 0));
}

#[tokio::test]
async fn a_cap_that_cannot_be_checked_refuses_a_free_use_too() {
    let r = rig();
    let run = r.run(WF, "manual", &["work"]);
    let step = r.begin(&run, "work", SEAT);
    let call = r.reserve_at(&step, R, WEEK, usd(), no_caps()).unwrap();
    r.settle(&call, None);
    r.finish_step(&step);
    r.finish_run(&run);

    let here = says("never said");
    let plan = capped_plan(vec![free_step("work", here.clone())], seat_week(CAP));
    let ran = run_from(&r.store, &plan, "manual").await;
    assert_eq!(
        (ran.status.as_str(), here.calls()),
        ("waiting_human", 0),
        "a model"
    );
    let body = asks(&r)[0].body.words().to_string();
    assert!(body.contains("cannot be checked"), "{body}");
    assert!(!body.contains(ONLY_FREE_HERE), "{body}");

    let load = begin_load(&r, "a-source", app(), "trigger");
    let (breach, _) = breach_of(reserve(&r, service(&load, HERE, WEEK, CAP)));
    assert_eq!(breach.scope, CapScope::SeatWeek);
}

#[tokio::test]
async fn the_call_count_holds_for_a_free_use_over_a_cap() {
    let r = spent();
    let (first, second) = (says("one"), says("never said"));
    let plan = capped_plan(
        vec![
            free_step("first", first.clone()),
            free_step("second", second.clone()),
        ],
        workflow_caps(WorkflowCaps {
            per_week: Some(CAP),
            max_calls: 1,
            ..no_workflow_caps()
        }),
    );
    let ran = run_from(&r.store, &plan, "manual").await;
    assert_eq!(ran.status, "waiting_human");
    assert_eq!((first.calls(), second.calls()), (1, 0));
    let breach = &r.reader().budget_breaches(&ran.run_id).unwrap()[0];
    assert_eq!(breach.scope, "call");
}

/// Stop everything on: no scheduled run of a free model, and no free use of
/// a load that is under way.
#[tokio::test]
async fn stop_everything_holds_a_free_use_over_a_cap() {
    let r = spent();
    let load = begin_load(&r, "a-source", app(), "trigger");
    r.store
        .writer()
        .exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
        .unwrap();
    let refused = reserve(&r, service(&load, HERE, WEEK, CAP)).unwrap_err();
    assert!(!matches!(refused, StoreError::OverCap(_)), "{refused}");

    let here = says("never said");
    let plan = capped_plan(vec![free_step("work", here.clone())], seat_week(CAP));
    let ran = run_plan(
        &r.store,
        scheduler(),
        ORIGIN_SCHEDULED,
        &plan,
        CancellationToken::new(),
    )
    .await;
    assert!(ran.is_err(), "{ran:?}");
    assert_eq!(here.calls(), 0);
}

// ---------------------------------------------------------------- services

const HERE: ServicePrice = ServicePrice {
    micro_usd_per_unit: 0,
    local: true,
};
const ELSEWHERE_AT_0: ServicePrice = ServicePrice {
    micro_usd_per_unit: 0,
    local: false,
};
const PAID: ServicePrice = ServicePrice {
    micro_usd_per_unit: 1,
    local: false,
};

/// The app's own actor.
fn app() -> Actor {
    engine()
}

struct Load {
    run: String,
    step: String,
}

fn begin_load(r: &Rig, source: &str, by: Actor, origin: &str) -> Load {
    let (run, step) = (new_id(), new_id());
    let begin = LoadCommand::Begin {
        run_id: run.clone(),
        step_run_id: step.clone(),
        source_id: source.into(),
        origin: origin.into(),
    };
    r.store
        .writer()
        .exec(by, WriteCommand::Load(begin))
        .unwrap();
    Load { run, step }
}

/// A use of one unit by `load`, in `week`, under the seat's week cap `cap`.
fn service(load: &Load, price: ServicePrice, week: &str, cap: i64) -> NewServiceCall {
    NewServiceCall {
        id: new_id(),
        step_run_id: load.step.clone(),
        load_seat: Some(SEAT.into()),
        service_id: "a-service".into(),
        unit: "credit".into(),
        units: 1,
        price,
        rate: eur(),
        team: "core".into(),
        week: week.into(),
        caps: CallCaps {
            seat_week: Some(cap),
            ..no_caps()
        },
    }
}

fn reserve(r: &Rig, new: NewServiceCall) -> Result<String, StoreError> {
    let id = new.id.clone();
    let reserve = ServiceCommand::Reserve(Box::new(new));
    r.exec(WriteCommand::Service(reserve)).map(|()| id)
}

/// Uses at the same moment: every free one on this Mac goes through and no
/// other does.
#[test]
fn uses_at_the_same_moment_never_let_a_paid_one_through() {
    let r = spent();
    let loads: Vec<(Load, ServicePrice)> = (0..24)
        .map(|n| {
            let price = [HERE, PAID, ELSEWHERE_AT_0][n % 3].clone();
            (
                begin_load(&r, &format!("source-{n}"), app(), "trigger"),
                price,
            )
        })
        .collect();
    let together = Barrier::new(loads.len());
    std::thread::scope(|s| {
        for (load, price) in &loads {
            let (writer, together) = (r.store.writer(), &together);
            s.spawn(move || {
                let new = service(load, price.clone(), WEEK, CAP);
                let reserve = WriteCommand::Service(ServiceCommand::Reserve(Box::new(new)));
                together.wait();
                let got = writer.exec(engine(), reserve);
                assert_eq!(got.is_ok(), price.local, "{price:?}: {got:?}");
            });
        }
    });
    assert_eq!(r.count("service_spend"), 8);
}

/// The caps of one call and of one step hold for a free use (AD-9). Its
/// reservation is 0, so only a cap that spend is over can show it.
#[test]
fn a_steps_cap_and_a_loads_limit_hold_for_a_free_use() {
    for scope in [CapScope::Step, CapScope::Run] {
        let r = rig();
        let load = begin_load(&r, "a-source", app(), "trigger");
        let spent = NewServiceCall {
            units: R.into(),
            caps: no_caps(),
            ..service(&load, PAID, WEEK, CAP)
        };
        reserve(&r, spent).unwrap();
        let mut caps = no_caps();
        match scope {
            CapScope::Step => caps.step = Some(CAP),
            _ => caps.run = Some(CAP),
        }
        let free = NewServiceCall {
            caps,
            ..service(&load, HERE, WEEK, CAP)
        };
        let (breach, _) = breach_of(reserve(&r, free));
        assert_eq!(breach.scope, scope);
    }
}

// ------------------------------------------------------------- one shared ask

/// A load of `source` that is refused at its first use and ended: its ask.
fn refused_load(
    r: &Rig,
    source: &str,
    (by, origin): (Actor, &str),
    week: &str,
    cap: i64,
) -> String {
    let load = begin_load(r, source, by, origin);
    end_refused(r, &load, service(&load, ELSEWHERE_AT_0, week, cap))
}

fn end_refused(r: &Rig, load: &Load, new: NewServiceCall) -> String {
    let (breach, _) = breach_of(reserve(r, new));
    r.exec(WriteCommand::Service(ServiceCommand::EndAtBudget {
        run_id: load.run.clone(),
        step_run_id: load.step.clone(),
        output: "stopped".into(),
        breach: Box::new(breach),
        item: Box::new(ask_item("load")),
    }))
    .unwrap();
    r.reader()
        .budget_breaches(&load.run)
        .unwrap()
        .remove(0)
        .item_id
}

/// A load that no person started.
fn fire() -> (Actor, &'static str) {
    (app(), "trigger")
}

#[test]
fn the_refused_loads_of_a_schedule_share_one_ask_also_after_leave_stopped() {
    let r = spent();
    let first = refused_load(&r, "a-source", fire(), WEEK, CAP);
    r.leave(&first).unwrap();
    for source in ["a-source", "a-source", "b-source"] {
        assert_eq!(refused_load(&r, source, fire(), WEEK, CAP), first);
    }
    assert_eq!(asks(&r).len(), 1);
    assert_eq!(r.count("budget_breaches"), 4, "each refusal is recorded");

    // Another period, with its own spend.
    r.spent_run(WF, SEAT, R, NEXT_WEEK);
    let next = refused_load(&r, "a-source", fire(), NEXT_WEEK, CAP);
    assert_ne!(next, first);
    // A changed cap that is passed again, and the first one set once more.
    let changed = refused_load(&r, "a-source", fire(), WEEK, CAP + 1);
    r.leave(&changed).unwrap();
    let back = refused_load(&r, "a-source", fire(), WEEK, CAP);
    let all = BTreeSet::from([first, next, changed, back]);
    assert_eq!(all.len(), 4);
}

/// A person who starts the load again may raise the cap once, so is asked.
#[test]
fn a_persons_own_load_asks_again_after_leave_stopped() {
    let r = spent();
    let first = refused_load(&r, "a-source", fire(), WEEK, CAP);
    r.leave(&first).unwrap();
    let own = refused_load(&r, "a-source", (owner(), "manual"), WEEK, CAP);
    assert_ne!(own, first);
    assert_eq!(refused_load(&r, "a-source", fire(), WEEK, CAP), own);
    r.raise(&own, i64::from(R) + 1).unwrap();
    // Raised once, and passed again: asked anew.
    r.spent_run(WF, SEAT, 10, WEEK);
    let after = refused_load(&r, "a-source", fire(), WEEK, CAP);
    assert!(after != own && after != first);
}

/// A load's own limit is its Source's: another Source's ask is its own.
#[test]
fn a_loads_own_limit_is_asked_about_once_for_each_source() {
    let r = rig();
    let past_its_limit = |source: &str| {
        let load = begin_load(&r, source, app(), "trigger");
        let new = NewServiceCall {
            units: R.into(),
            caps: CallCaps {
                run: Some(CAP),
                ..no_caps()
            },
            ..service(&load, PAID, WEEK, CAP)
        };
        end_refused(&r, &load, new)
    };
    let first = past_its_limit("a-source");
    r.leave(&first).unwrap();
    assert_eq!(past_its_limit("a-source"), first);
    assert_ne!(past_its_limit("b-source"), first);
}

/// Runs `plan` from `origin` to its refusal, then stops it, as a person does
/// before the schedule can start another: the ask it waited on.
async fn refused_run(r: &Rig, plan: &RunPlan, origin: &str, leave: bool) -> String {
    let ran = run_from(&r.store, plan, origin).await;
    assert_eq!(ran.status, "waiting_human", "{ran:?}");
    let ask = r.reader().budget_breaches(&ran.run_id).unwrap()[0]
        .item_id
        .clone();
    if leave {
        r.leave(&ask).unwrap();
    }
    let stop = WriteCommand::StopRun {
        run_id: ran.run_id,
        calls: vec![],
        by: StopBy::Direct,
        nonce: None,
    };
    r.store.writer().exec(owner(), stop).unwrap();
    ask
}

fn paid_plan(budgets: Budgets) -> RunPlan {
    capped_plan(
        vec![priced_step("work", SEAT, R, paying("never said", 1))],
        budgets,
    )
}

#[tokio::test]
async fn a_workflows_refused_fires_share_one_ask_after_leave_stopped() {
    let r = spent();
    let plan = paid_plan(seat_week(CAP));
    let first = refused_run(&r, &plan, ORIGIN_SCHEDULED, true).await;
    for _ in 0..2 {
        assert_eq!(refused_run(&r, &plan, ORIGIN_SCHEDULED, false).await, first);
    }
    assert_eq!(asks(&r).len(), 1);

    let own = refused_run(&r, &plan, "manual", true).await;
    assert_ne!(own, first, "a person's own run is asked about");
    let changed = paid_plan(seat_week(CAP + 1));
    let changed = refused_run(&r, &changed, ORIGIN_SCHEDULED, true).await;
    r.spent_run(WF, SEAT, R, NEXT_WEEK);
    let next = RunPlan {
        clock: FakeClock::at("2026-12-01T10:00:00Z"),
        ..plan
    };
    let next = refused_run(&r, &next, ORIGIN_SCHEDULED, true).await;
    assert_eq!(BTreeSet::from([first, own, changed, next]).len(), 4);
}

/// Owner, 2027-01-01: a person may be asked again after Leave stopped, and a
/// fire still is not, also when the person stopped their run with no answer.
/// (No fire starts while the person's run waits: a workflow has one run.)
#[tokio::test]
async fn a_persons_unanswered_ask_does_not_let_a_fire_ask_again() {
    let r = spent();
    let plan = paid_plan(seat_week(CAP));
    let first = refused_run(&r, &plan, ORIGIN_SCHEDULED, true).await;
    assert_ne!(refused_run(&r, &plan, "manual", false).await, first);
    let fire = refused_run(&r, &plan, ORIGIN_SCHEDULED, false).await;
    assert_eq!(fire, first);
    assert_eq!(asks(&r).len(), 2);

    // Another cap that was asked about and not answered is a change.
    let changed = paid_plan(seat_week(CAP + 1));
    refused_run(&r, &changed, ORIGIN_SCHEDULED, false).await;
    let back = refused_run(&r, &plan, ORIGIN_SCHEDULED, false).await;
    assert_ne!(back, first);
    assert_eq!(asks(&r).len(), 4);
}

/// Another workflow of the same seat is another schedule.
#[tokio::test]
async fn another_workflow_at_the_same_cap_is_asked_about() {
    let r = spent();
    let plan = paid_plan(seat_week(CAP));
    let first = refused_run(&r, &plan, ORIGIN_SCHEDULED, true).await;
    let other = RunPlan {
        workflow: "wf-other".into(),
        ..plan
    };
    assert_ne!(refused_run(&r, &other, ORIGIN_SCHEDULED, true).await, first);
}

/// A run's own cap has a new period with each run, and a raise holds for
/// that run alone.
#[tokio::test]
async fn each_run_is_asked_about_at_its_own_cap() {
    let r = rig();
    let plan = paid_plan(workflow_caps(WorkflowCaps {
        per_run: Some(CAP),
        ..no_workflow_caps()
    }));
    let first = refused_run(&r, &plan, ORIGIN_SCHEDULED, true).await;
    assert_ne!(refused_run(&r, &plan, ORIGIN_SCHEDULED, true).await, first);
}
