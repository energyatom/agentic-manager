//! Shared rig of epic 4 story 1's engine and trust tests (the scheduler
//! loop; AD-8, AD-18, AD-19, AD-20, AD-40, AD-41, AD-42). Included by path,
//! next to `support/mod.rs` (which it uses as `crate::support`), from the
//! `schedule_*` engine targets and the `schedule_*` / `rule_15_run_start`
//! trust targets only.
//!
//! The loop's `tick()` is driven directly on a FakeClock, never slept on.
//! Runs are started through [`FakeDriver`], this rig's `RunDriver`: it
//! drives the engine's own `run_plan_probed` (origin `scheduled`, as
//! `System(scheduler)`) and `start_queued` on the test's plans, each drive
//! on a thread of its own, and answers `start` once the run row is
//! committed (or the writer refused it).
//!
//! The API these tests pin (tester, 2026-12-12; the plan's Code Map). The
//! implementer builds exactly these names:
//!
//! ```text
//! am_domain (crate root):
//!   trait RunDriver: Send + Sync {
//!       fn start(&self, request: RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>>;
//!           // resolves once the run row is committed (or refused); the drive goes on
//!       fn start_queued(&self, workflow: String) -> BoxFuture<Result<Option<String>, RunDriverError>>;
//!       fn driving(&self) -> Vec<String>;      // the run ids this process drives now
//!       fn cancel_all(&self);                  // the stop: every driven run, through its token
//!   }
//!   enum RunStartRequest { Scheduled { workflow: String, trigger_id: String },
//!                          Manual { workflow: String, key: String, by: Actor } }
//!   enum RunStarted { Started { run_id: String }, Queued { run_id: String },
//!                     Busy { blocking_run: String } }           // Debug, Clone, PartialEq
//!   struct RunDriverError(pub String)                            // Debug, Display (the words)
//! am_engine::scheduler:
//!   struct ScheduleSpec { workflow: String, index: u32, cron: String, timezone: String, catch_up: CatchUp }
//!   enum ScheduleConfig { Valid(Vec<ScheduleSpec>), Invalid(Vec<ConfigProblem>) }
//!       // Clone; Invalid = no valid snapshot, with the loader's problems (Q8 addendum)
//!   struct ConfigProblem { file: String, message: String }      // Debug, Clone, PartialEq, Eq
//!   type ConfigSource = Arc<dyn Fn() -> ScheduleConfig + Send + Sync>;  // read each tick
//!   struct StopWatch { layout: RuntimeLayout, pid: u32, started_at: String,
//!                      owner: Actor /* story 4.4: the actor the taken stop is persisted as */ }
//!   struct LoopParts { clock: Arc<dyn Clock>, store: Arc<Store>, driver: Arc<dyn RunDriver>,
//!                      config: ConfigSource, stop: Option<StopWatch>,
//!                      project: PathBuf /* story 4.3 (DR-323): the project folder as shown */ }
//!   config_notice / schedule_notice name `agentic validate <project>` (story 4.3, DR-323)
//!   ScheduleLoop::new(LoopParts) -> ScheduleLoop
//!   async ScheduleLoop::tick(&mut self) -> Result<(), ScheduleError>
//!   ScheduleLoop::held(&self) -> bool           // a stop request was taken: starts nothing until restart
//!   struct ScheduleEntry { id, workflow, index: u32, cron, timezone, catch_up: CatchUp, words,
//!                          state /* "active" | "paused:owner" | "paused:invalid-config" */,
//!                          next_fire: Option<String>, last_fired: Option<String>,
//!                          resume: Option<String> /* "agentic schedules resume <id>" when paused */ }
//!   list(&Reader) -> Result<Vec<ScheduleEntry>, ScheduleError>   // by workflow, then index
//!   resume_trigger(&Store, by: Actor, trigger_id: &str, now: jiff::Timestamp) -> Result<(), ScheduleError>
//! am_engine::schedule_words::describe(cron: &str, catch_up: CatchUp) -> String
//! am_engine::run::RunError::Busy { workflow: String, blocking_run: String }
//!     // run_plan with origin `scheduled` when the writer refused the create
//! am_store::WriteCommand::ResumeTrigger { trigger_id: String, next_fire: String }   // Human only
//! am_store::WriteCommand::ScheduleNotice { trigger_id: String, run_id: String, item: NewInboxItem }
//!     // one per (trigger, run), unique in the store
//! am_store::WriteCommand::CreateRun { origin: "scheduled", .. }: refused, naming the blocking
//!     run, while the workflow has any unfinished run (active or queued); nothing written
//! audit `trigger.skipped` (target: the trigger id; args name the blocking run) per skipped fire
//! ```
#![allow(dead_code)]

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use am_domain::{Actor, BoxFuture, Clock, RunDriver, RunDriverError, RunStartRequest, RunStarted};
use am_engine::run::{CommitProbe, RunError, RunPlan};
use am_engine::scheduler::{
    CatchUp, ConfigProblem, ConfigSource, LoopParts, ScheduleConfig, ScheduleEntry, ScheduleLoop,
    ScheduleSpec, StopWatch,
};
use am_store::{Reader, RunRow, Store};
use am_testkit::FakeClock;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

use crate::support::*;

/// The tracer's cron and its words (once, the default catch-up).
pub const TUESDAY_8: &str = "0 8 * * 2";
pub const TUESDAY_WORDS: &str = "Every Tuesday at 08:00 · if the Mac was asleep, run once on wake";
/// A Monday noon (UTC), the day before the first fire.
pub const MONDAY: &str = "2026-12-14T12:00:00Z";
/// The Tuesdays at 08:00 after [`MONDAY`], as the store writes times.
pub const FIRST_FIRE: &str = "2026-12-15T08:00:00.000Z";
pub const SECOND_FIRE: &str = "2026-12-22T08:00:00.000Z";
pub const THIRD_FIRE: &str = "2026-12-29T08:00:00.000Z";
/// Story 4.3 (DR-323): the project folder the rig's loops are given, as
/// a notice shows it (`agentic validate <PROJECT_FOLDER>`).
pub const PROJECT_FOLDER: &str = "/projects/example";

/// The workflow of [`plan`] (every engine-built run's).
pub const WF: &str = "wf";

pub fn scheduler() -> Actor {
    Actor::System {
        component: "scheduler".into(),
    }
}

/// A schedule of `workflow`'s trigger `index` on `cron`, in UTC, catch-up once.
pub fn spec(workflow: &str, index: u32, cron: &str) -> ScheduleSpec {
    ScheduleSpec {
        workflow: workflow.into(),
        index,
        cron: cron.into(),
        timezone: "UTC".into(),
        catch_up: CatchUp::Once,
    }
}

/// Q8 addendum: a config that does not load, with one loader problem in
/// `file`.
pub fn invalid(file: &str, message: &str) -> ScheduleConfig {
    ScheduleConfig::Invalid(vec![ConfigProblem {
        file: file.into(),
        message: message.into(),
    }])
}

/// A store at a bare path, shared as the loop holds it.
pub struct Shared {
    pub dir: tempfile::TempDir,
    pub db: PathBuf,
    pub store: Arc<Store>,
}

pub fn shared() -> Shared {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = Arc::new(Store::open(&db).unwrap());
    Shared { dir, db, store }
}

// ------------------------------------------------------------------ config

/// The config the loop reads at each tick; the test changes it between
/// ticks (an edit, a removal, a broken file).
#[derive(Clone)]
pub struct Config(Arc<Mutex<ScheduleConfig>>);

impl Config {
    pub fn valid(specs: Vec<ScheduleSpec>) -> Config {
        Config(Arc::new(Mutex::new(ScheduleConfig::Valid(specs))))
    }

    pub fn set(&self, config: ScheduleConfig) {
        *self.0.lock().unwrap() = config;
    }

    pub fn set_valid(&self, specs: Vec<ScheduleSpec>) {
        self.set(ScheduleConfig::Valid(specs));
    }

    pub fn source(&self) -> ConfigSource {
        let me = self.0.clone();
        Arc::new(move || me.lock().unwrap().clone())
    }
}

/// The loop over `store`, `clock`, `driver` and `config`, with no stop
/// watch.
pub fn schedule_loop(
    store: &Arc<Store>,
    clock: &Arc<FakeClock>,
    driver: Arc<dyn RunDriver>,
    config: &Config,
) -> ScheduleLoop {
    ScheduleLoop::new(LoopParts {
        clock: clock.clone() as Arc<dyn Clock>,
        store: store.clone(),
        driver,
        config: config.source(),
        stop: None,
        project: PathBuf::from(PROJECT_FOLDER),
    })
}

/// [`schedule_loop`] watching for a stop request at `stop`.
pub fn watched_loop(
    store: &Arc<Store>,
    clock: &Arc<FakeClock>,
    driver: Arc<dyn RunDriver>,
    config: &Config,
    stop: StopWatch,
) -> ScheduleLoop {
    ScheduleLoop::new(LoopParts {
        clock: clock.clone() as Arc<dyn Clock>,
        store: store.clone(),
        driver,
        config: config.source(),
        stop: Some(stop),
        project: PathBuf::from(PROJECT_FOLDER),
    })
}

/// One tick, which must not fail.
pub async fn tick(l: &mut ScheduleLoop) {
    l.tick().await.unwrap_or_else(|e| panic!("the tick: {e}"));
}

// ------------------------------------------------------------------ reads

/// Every schedule as the CLI and the API list it.
pub fn schedule_entries(db: &Path) -> Vec<ScheduleEntry> {
    am_engine::scheduler::list(&Reader::open(db).unwrap()).unwrap()
}

/// The one entry of `workflow`'s trigger `index`.
pub fn entry(db: &Path, workflow: &str, index: u32) -> ScheduleEntry {
    let found: Vec<ScheduleEntry> = schedule_entries(db)
        .into_iter()
        .filter(|e| e.workflow == workflow && e.index == index)
        .collect();
    assert_eq!(found.len(), 1, "one entry {workflow}#{index}: {found:#?}");
    found[0].clone()
}

/// The person's resume of trigger `id` at `now` (RFC 3339).
pub fn resume_trigger(store: &Store, id: &str, now: &str) {
    am_engine::scheduler::resume_trigger(store, owner(), id, now.parse().unwrap())
        .unwrap_or_else(|e| panic!("the owner resumes {id}: {e}"));
}

/// The runs of `workflow`, newest first.
pub fn runs_of(db: &Path, workflow: &str) -> Vec<RunRow> {
    Reader::open(db)
        .unwrap()
        .runs()
        .unwrap()
        .into_iter()
        .filter(|r| r.workflow == workflow)
        .collect()
}

/// The `trigger.skipped` audit entries.
pub fn skips(db: &Path) -> Vec<Value> {
    journal(db).entries("trigger.skipped")
}

/// The actor of the `run.created` entry of `run`.
pub fn created_by(db: &Path, run: &str) -> Value {
    let found: Vec<Value> = journal(db)
        .entries("run.created")
        .into_iter()
        .filter(|e| e["target"] == run)
        .collect();
    assert_eq!(found.len(), 1, "one run.created for {run}: {found:#?}");
    found[0]["actor"].clone()
}

/// The actor JSON of `System(scheduler)` as the audit export writes it.
pub fn scheduler_json() -> Value {
    serde_json::to_value(scheduler()).unwrap()
}

/// Whether `v` (an audit entry, as JSON text) names `needle` anywhere.
pub fn names(v: &Value, needle: &str) -> bool {
    v.to_string().contains(needle)
}

// ------------------------------------------------------------------ the driver

struct Drive {
    run_id: String,
    cancel: CancellationToken,
    done: Arc<AtomicBool>,
}

/// This rig's `RunDriver` (see the module docs). Every request it gets is
/// recorded in [`FakeDriver::calls`]: `start:<wf>`, `queued:<wf>`,
/// `cancel_all`.
pub struct FakeDriver {
    db: PathBuf,
    plans: Mutex<HashMap<String, RunPlan>>,
    drives: Arc<Mutex<Vec<Drive>>>,
    claimed: Mutex<Vec<String>>,
    calls: Mutex<Vec<String>>,
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

impl FakeDriver {
    pub fn new(db: &Path) -> Arc<FakeDriver> {
        Arc::new(FakeDriver {
            db: db.to_path_buf(),
            plans: Mutex::new(HashMap::new()),
            drives: Arc::new(Mutex::new(Vec::new())),
            claimed: Mutex::new(Vec::new()),
            calls: Mutex::new(Vec::new()),
            threads: Mutex::new(Vec::new()),
        })
    }

    /// `plan` is the plan of its workflow.
    pub fn with(self: Arc<Self>, plan: RunPlan) -> Arc<Self> {
        self.plans
            .lock()
            .unwrap()
            .insert(plan.workflow.clone(), plan);
        self
    }

    /// The driver says it drives `run` (another task of this process).
    pub fn claim(&self, run: &str) {
        self.claimed.lock().unwrap().push(run.to_string());
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    /// Waits until every drive thread ended (after a cancel, or a drive
    /// that finishes by itself).
    pub fn settle(&self) {
        let threads: Vec<_> = self.threads.lock().unwrap().drain(..).collect();
        for t in threads {
            t.join().expect("a drive thread panicked");
        }
    }

    fn plan_of(&self, workflow: &str) -> RunPlan {
        self.plans
            .lock()
            .unwrap()
            .get(workflow)
            .cloned()
            .unwrap_or_else(|| panic!("the test gave the driver no plan for {workflow}"))
    }

    fn scheduled(
        &self,
        workflow: &str,
        origin: &'static str,
    ) -> BoxFuture<Result<RunStarted, RunDriverError>> {
        let plan = self.plan_of(workflow);
        let before: BTreeSet<String> = Reader::open(&self.db)
            .unwrap()
            .runs()
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<RunStarted, RunDriverError>>();
        let tx = Arc::new(Mutex::new(Some(tx)));
        let cancel = CancellationToken::new();
        let done = Arc::new(AtomicBool::new(false));
        let probe: CommitProbe = {
            let (tx, db, drives) = (tx.clone(), self.db.clone(), self.drives.clone());
            let (cancel, done) = (cancel.clone(), done.clone());
            Arc::new(move |_n: u64| {
                let mut slot = tx.lock().unwrap();
                if slot.is_none() {
                    return;
                }
                let reader = Reader::open(&db).unwrap();
                let Some(run) = reader
                    .runs()
                    .unwrap()
                    .into_iter()
                    .find(|r| !before.contains(&r.id))
                else {
                    return;
                };
                drives.lock().unwrap().push(Drive {
                    run_id: run.id.clone(),
                    cancel: cancel.clone(),
                    done: done.clone(),
                });
                let _ = slot
                    .take()
                    .unwrap()
                    .send(Ok(RunStarted::Started { run_id: run.id }));
            })
        };
        let db = self.db.clone();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let out = rt.block_on(async {
                let store = Store::open(&db).unwrap();
                am_engine::run::run_plan_probed(
                    &store,
                    scheduler(),
                    origin,
                    &plan,
                    cancel,
                    None,
                    probe,
                )
                .await
            });
            done.store(true, Ordering::SeqCst);
            if let Some(tx) = tx.lock().unwrap().take() {
                let _ = tx.send(match out {
                    Err(RunError::Busy { blocking_run, .. }) => {
                        Ok(RunStarted::Busy { blocking_run })
                    }
                    Err(e) => Err(RunDriverError(e.to_string())),
                    Ok(o) => Ok(RunStarted::Started { run_id: o.run_id }),
                });
            }
        });
        self.threads.lock().unwrap().push(thread);
        Box::pin(async move {
            rx.await
                .unwrap_or_else(|_| Err(RunDriverError("the drive ended without a word".into())))
        })
    }
}

impl RunDriver for FakeDriver {
    fn start(&self, request: RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>> {
        match request {
            RunStartRequest::Scheduled { workflow, .. } => {
                self.calls.lock().unwrap().push(format!("start:{workflow}"));
                self.scheduled(&workflow, "scheduled")
            }
            RunStartRequest::CatchUp { workflow, .. } => {
                self.calls.lock().unwrap().push(format!("start:{workflow}"));
                self.scheduled(&workflow, "catch-up")
            }
            RunStartRequest::Manual { workflow, .. } => {
                self.calls
                    .lock()
                    .unwrap()
                    .push(format!("manual:{workflow}"));
                Box::pin(async move {
                    Err(RunDriverError(format!(
                        "the engine rig starts no manual run of {workflow}"
                    )))
                })
            }
        }
    }

    fn start_queued(&self, workflow: String) -> BoxFuture<Result<Option<String>, RunDriverError>> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("queued:{workflow}"));
        let plan = self.plan_of(&workflow);
        let db = self.db.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let out = rt.block_on(async {
                let store = Store::open(&db).unwrap();
                am_engine::run::start_queued(&store, &plan, CancellationToken::new()).await
            });
            let _ = tx.send(
                out.map(|o| o.map(|o| o.run_id))
                    .map_err(|e| RunDriverError(e.to_string())),
            );
        });
        self.threads.lock().unwrap().push(thread);
        Box::pin(async move {
            rx.await
                .unwrap_or_else(|_| Err(RunDriverError("the queued start panicked".into())))
        })
    }

    fn driving(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .drives
            .lock()
            .unwrap()
            .iter()
            .filter(|d| !d.done.load(Ordering::SeqCst))
            .map(|d| d.run_id.clone())
            .collect();
        out.extend(self.claimed.lock().unwrap().iter().cloned());
        out
    }

    fn cancel_all(&self) {
        self.calls.lock().unwrap().push("cancel_all".into());
        for d in self.drives.lock().unwrap().iter() {
            d.cancel.cancel();
        }
    }
}

/// A one-step plan of [`WF`] on `provider` (its `send` step's model).
pub fn one_step(provider: Arc<dyn am_domain::LlmProvider>) -> RunPlan {
    plan(vec![step("work", provider)])
}

/// A model that never answers until cancelled.
pub fn hanging() -> Arc<am_testkit::FakeLlm> {
    Arc::new(am_testkit::FakeLlm::new(vec![
        am_testkit::ScriptedTurn::hang(),
    ]))
}

// ------------------------------------------------------------------ log lines

/// Every log line of this process, captured once per process (nextest runs
/// one test per process).
#[derive(Clone, Default)]
pub struct Capture {
    lines: Arc<Mutex<Vec<String>>>,
    next: Arc<AtomicU64>,
}

struct Line(String);

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0, " {}={:?}", field.name(), value);
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        let _ = write!(self.0, " {}={}", field.name(), value);
    }
}

impl Capture {
    fn push(&self, line: String) {
        self.lines.lock().unwrap().push(line);
    }
    pub fn text(&self) -> String {
        self.lines.lock().unwrap().join("\n")
    }
}

impl Subscriber for Capture {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, attrs: &Attributes<'_>) -> Id {
        let mut l = Line(format!("span {}", attrs.metadata().name()));
        attrs.record(&mut l);
        self.push(l.0);
        Id::from_u64(self.next.fetch_add(1, Ordering::Relaxed) + 1)
    }
    fn record(&self, _: &Id, values: &Record<'_>) {
        let mut l = Line("record".into());
        values.record(&mut l);
        self.push(l.0);
    }
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut l = Line(format!("event {}", event.metadata().target()));
        event.record(&mut l);
        self.push(l.0);
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

/// The process's log capture (installed on first use).
pub fn capture() -> Capture {
    static ONE: OnceLock<Capture> = OnceLock::new();
    ONE.get_or_init(|| {
        let c = Capture::default();
        let _ = tracing::subscriber::set_global_default(c.clone());
        c
    })
    .clone()
}

/// The log lines that name a skipped fire of `trigger`.
pub fn skip_lines(c: &Capture, trigger: &str) -> Vec<String> {
    c.text()
        .lines()
        .filter(|l| l.contains("skip") && l.contains(trigger))
        .map(str::to_string)
        .collect()
}
