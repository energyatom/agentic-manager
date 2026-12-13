//! Shared rig of epic 4 story 15's engine tests (event triggers between
//! workflows, chain context and loop protection; AD-9, AD-10, AD-18,
//! AD-19, AD-20, AD-44). Included by path next to `support/mod.rs` (as
//! `crate::support`) and `support/schedule.rs` (as `crate::schedule`), from
//! the `trigger_chain_*` engine targets only.
//!
//! The sample's ids are read from `fixtures/templates/sample.json`
//! (AD-23: no sample id in `crates/`); every other workflow id here is
//! generic.
//!
//! The API these tests pin (tester, 2026-12-13; the plan's Code Map):
//!
//! ```text
//! am_engine::scheduler:
//!   struct EventSpec { workflow: String, index: u32, on: String,
//!                      only_if: String /* "succeeded" | "any" */, cross_team: bool }
//!   enum ScheduleConfig { Valid(Vec<ScheduleSpec>), Invalid(Vec<ConfigProblem>),
//!                         Triggers { schedules: Vec<ScheduleSpec>, events: Vec<EventSpec>,
//!                                    max_chain_depth: u8 } }   // Valid(s) = Triggers { s, [], 3 }
//!   ScheduleEntry gains `event: Option<String>` (the `on` of an event trigger; `None`
//!     for a schedule) and `cross_team: bool`; an event entry has cron "" and timezone "",
//!     its words start "When "
//!   resume_trigger(store, by, id, now): an event trigger from another team is refused
//!     (in words: the app, its confirm token); any other event trigger -> active
//!   resume_trigger_confirmed(store, by, id): the API's resume after the confirm token
//! am_app::schedules::schedule_config(root) -> ScheduleConfig::Triggers (the events of
//!   every workflow, `cross_team` when the source is another team's)
//! am_store:
//!   WriteCommand::SyncEventTrigger { trigger_id, workflow, index: u32, on, only_if,
//!                                    cross_team: bool, max_chain_depth: u8 } // new: paused:owner
//!   WriteCommand::ResumeEventTrigger { trigger_id, confirmed: bool }   // Human only;
//!       a cross-team trigger needs confirmed = true
//!   Reader::run_chain(run_id) -> Option<ChainRow { run_id, chain_id, depth: i64,
//!       workflows: Vec<String>, parent_run: Option<String>, taint: Taint }>
//!   Reader::event_triggers() -> Vec<EventTriggerRow { id, workflow, index, on, only_if,
//!       cross_team, state, last_fired }>
//!   Budgets gains `chain: Option<i64>`; CapScope::Chain
//! audit: `trigger.refused` (target the trigger; args name the chain), `trigger.coalesced`,
//!   `trigger.event_dropped` (args.reason "stopped" | "not_serving")
//! runs a trigger starts: origin `triggered`
//! ```
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_domain::Actor;
use am_engine::scheduler::{EventSpec, ScheduleConfig, ScheduleEntry};
use am_store::{ChainRow, Reader, Store, WriteCommand};
use serde_json::Value;

use crate::schedule::{Config, schedule_entries};
use crate::support::*;

/// The repo's root.
pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `fixtures/templates/sample.json`.
pub fn sample_json() -> Value {
    let text = std::fs::read_to_string(repo().join("fixtures/templates/sample.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

pub fn s(v: &Value) -> String {
    v.as_str()
        .unwrap_or_else(|| panic!("not a string: {v}"))
        .to_string()
}

/// The sample company's folder under `templates/samples/`.
pub fn sample_dir() -> PathBuf {
    repo()
        .join("templates/samples")
        .join(s(&sample_json()["sample"]))
}

/// The sample's chain: the scheduled update, the workflow its completion
/// starts, and the workflow that one's completion starts.
pub fn chain_ids() -> (String, String, String) {
    let j = sample_json();
    let update = s(&j["chained_flows"]["update"]);
    let follow = s(&j["chained_flows"]["follow"]);
    let last = s(&j["report_flow"]["workflow"]);
    assert_eq!(
        s(&j["events"][&follow]),
        format!("workflow_completed:{update}")
    );
    assert_eq!(
        s(&j["events"][&last]),
        format!("workflow_completed:{follow}")
    );
    (update, follow, last)
}

/// An event trigger of `workflow` (index 0) on `on`, only when the source
/// succeeded, from the same team.
pub fn event(workflow: &str, on: &str) -> EventSpec {
    EventSpec {
        workflow: workflow.into(),
        index: 0,
        on: on.into(),
        only_if: "succeeded".into(),
        cross_team: false,
    }
}

/// `workflow_completed:<workflow>`.
pub fn completed(workflow: &str) -> String {
    format!("workflow_completed:{workflow}")
}

/// The loop's config: these event triggers, no schedule, `max` deep.
pub fn triggers(events: Vec<EventSpec>, max: u8) -> Config {
    let c = Config::valid(vec![]);
    c.set(ScheduleConfig::Triggers {
        schedules: vec![],
        events,
        max_chain_depth: max,
    });
    c
}

/// Every event trigger as the list shows it.
pub fn event_entries(db: &Path) -> Vec<ScheduleEntry> {
    schedule_entries(db)
        .into_iter()
        .filter(|e| e.event.is_some())
        .collect()
}

/// The event trigger of `workflow` (one).
pub fn event_entry(db: &Path, workflow: &str) -> ScheduleEntry {
    let found: Vec<ScheduleEntry> = event_entries(db)
        .into_iter()
        .filter(|e| e.workflow == workflow)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "one event trigger of {workflow}: {found:#?}"
    );
    found[0].clone()
}

/// The person resumes every event trigger (confirmed, as the app does
/// after its confirm token).
pub fn resume_all(store: &Store, db: &Path) {
    for e in event_entries(db) {
        store
            .writer()
            .exec(
                owner(),
                WriteCommand::ResumeEventTrigger {
                    trigger_id: e.id.clone(),
                    confirmed: true,
                },
            )
            .unwrap_or_else(|err| panic!("the owner resumes {}: {err}", e.id));
    }
}

/// The chain row of `run`.
pub fn chain_of(db: &Path, run: &str) -> ChainRow {
    Reader::open(db)
        .unwrap()
        .run_chain(run)
        .unwrap()
        .unwrap_or_else(|| panic!("{run} is in no chain"))
}

pub fn origin_of(db: &Path, run: &str) -> String {
    Reader::open(db)
        .unwrap()
        .run_origin(run)
        .unwrap()
        .unwrap()
        .origin
}

/// A one-step plan of `workflow` whose step answers `text`.
pub fn plan_of(workflow: &str, text: &str) -> am_engine::run::RunPlan {
    am_engine::run::RunPlan {
        workflow: workflow.into(),
        ..plan(vec![step("work", texts(&[text]))])
    }
}

/// Runs `plan` to its end as the owner, origin `manual`.
pub async fn run_manual(store: &Store, plan: &am_engine::run::RunPlan) -> String {
    am_engine::run::run_plan(
        store,
        owner(),
        "manual",
        plan,
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .expect("the run is journaled")
    .run_id
}

/// Runs `plan` to its end as the scheduler, origin `scheduled`.
pub async fn run_scheduled(store: &Store, plan: &am_engine::run::RunPlan) -> String {
    am_engine::run::run_plan(
        store,
        Actor::System {
            component: "scheduler".into(),
        },
        "scheduled",
        plan,
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .expect("the run is journaled")
    .run_id
}

/// A shared store as the loop holds it.
pub fn arc(store: Store) -> Arc<Store> {
    Arc::new(store)
}
