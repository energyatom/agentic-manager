//! The run driver of `agentic serve` (epic 4 story 1; AD-4, AD-18, AD-19,
//! AD-20): implements [`am_domain::RunDriver`] over am-app's plan building,
//! for the scheduler loop and the server's run start. A start builds the
//! plan from the project's checked config (a refusal writes nothing),
//! chooses the run's id, drives the run in a task of its own and answers
//! once the run row committed (or the writer refused it). Every run it
//! drives holds a child of one server-wide token that
//! [`RunDriver::cancel_all`] cancels as `agentic stop`, and then replaces
//! (story 4.4: a person's run started during the hold is driven on the
//! fresh one, so a later stop reaches it). While Stop everything holds
//! (the persisted flag, story 4.4) a scheduled or queued start is refused;
//! a person's manual start runs only that run and never clears the flag
//! (owner, 2026-12-12; the writer refuses every other start in the hold).
//! A manual start's idempotency key commits with its run's row: a refused
//! start leaves no key, and no run is left without its key. A schedule's
//! start commits with its fire in the same way (story 12.36, DR-595).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_domain::{
    Actor, BoxFuture, Clock, RawStreamSink, RunDriver, RunDriverError, RunStartRequest, RunStarted,
    StartSkipped,
};
use am_engine::limits::ExecLimits;
use am_engine::run::{RunError, RunPlan, StartKey, StartWith};
use am_engine::scheduler::UnsavedStop;
use am_engine::stop::{StopAsk, StopBy};
use am_store::Store;
use tokio_util::sync::CancellationToken;

use crate::run::{Planned, ProvidersFactory, RunContext, planned_on};
use crate::runtime::Places;

const NOT_STARTED: &str = "No run was started";
const QUEUED_KEPT: &str = "The queued run was not started and stays queued";

struct Drive {
    run_id: String,
    cancel: CancellationToken,
}

#[derive(Default)]
struct Drives {
    running: Vec<Drive>,
    /// Story 4.4 (review round 1, finding 2): how many stops this driver
    /// took. A start reads it before it plans and registers only if no stop
    /// came in between, so a start in flight across a stop never escapes
    /// it on the fresh token.
    stops: u64,
}

/// The serve process's run driver.
pub struct ServeDriver {
    inner: Arc<Inner>,
}

struct Inner {
    places: Places,
    root: PathBuf,
    providers: ProvidersFactory,
    clock: Arc<dyn Clock>,
    limits: Arc<ExecLimits>,
    raw_stream: Option<Arc<dyn RawStreamSink>>,
    store: Arc<Store>,
    /// A stop that could not be saved (story 12.32).
    unsaved: UnsavedStop,
    /// The runs driven now; a drive is removed when it ends. Its lock also
    /// guards `stop`, so a stop and a drive's registration never cross.
    drives: Arc<Mutex<Drives>>,
    /// Every drive's token is a child of this one, cancelled by the stop
    /// and then replaced (story 4.4).
    stop: Mutex<CancellationToken>,
    /// One manual start at a time, so a key is looked up and claimed once.
    starting: tokio::sync::Mutex<()>,
    ask: StopAsk,
}

impl ServeDriver {
    pub fn new(ctx: RunContext, root: PathBuf, store: Arc<Store>) -> Arc<ServeDriver> {
        ServeDriver::holding(ctx, root, store, UnsavedStop::default())
    }

    /// Story 12.32: [`ServeDriver::new`], which also starts nothing of its
    /// own while `unsaved` holds.
    pub fn holding(
        ctx: RunContext,
        root: PathBuf,
        store: Arc<Store>,
        unsaved: UnsavedStop,
    ) -> Arc<ServeDriver> {
        let inner = Arc::new(Inner {
            unsaved,
            places: ctx.places,
            root,
            providers: ctx.providers,
            clock: ctx.clock,
            limits: ctx.limits,
            raw_stream: ctx.raw_stream,
            store,
            drives: Arc::new(Mutex::new(Drives::default())),
            stop: Mutex::new(CancellationToken::new()),
            starting: tokio::sync::Mutex::new(()),
            ask: StopAsk::new(),
        });
        Arc::new(ServeDriver { inner })
    }
}

impl Inner {
    async fn plan(&self, workflow: &str, not_done: &str) -> Result<RunPlan, RunDriverError> {
        planned_on(
            &self.store,
            &self.places,
            &self.root,
            &self.root,
            &self.providers,
            &self.clock,
            &self.limits,
            &self.raw_stream,
            workflow,
            not_done,
        )
        .await
        .map(|Planned { plan, notes, .. }| {
            for (seat, words) in notes {
                tracing::info!(seat = %seat, "{words}");
            }
            plan
        })
        .map_err(RunDriverError)
    }

    /// Story 4.4: refused while Stop everything holds (the persisted flag;
    /// a store that cannot be read refuses too, failing closed), or a stop
    /// that could not be saved does (story 12.32). Only a start that is not a
    /// person's asks, after it read [`Self::stops`]: a stop that is not seen
    /// here then ends it at [`Self::register`].
    fn is_stopped(&self) -> Result<(), RunDriverError> {
        if self.unsaved.holds() {
            return Err(RunDriverError::stopped_until_restart());
        }
        match self.store.reader().and_then(|r| r.global_stop()) {
            Ok(None) => Ok(()),
            Ok(Some(_)) => Err(RunDriverError::stopped()),
            Err(e) => Err(RunDriverError(format!(
                "the stop flag cannot be read ({e}). {NOT_STARTED}"
            ))),
        }
    }

    /// The stop count a start reads before it plans ([`Self::register`]).
    fn stops(&self) -> u64 {
        self.drives.lock().unwrap_or_else(|p| p.into_inner()).stops
    }

    /// Registers a drive of `run_id` and gives its token, a child of the
    /// current stop token (taken under the lock the stop takes, so a stop
    /// and a registration never cross). Refused, nothing driven, when a
    /// stop came after `seen` was read (the start was in flight across it).
    fn register(&self, run_id: &str, seen: u64) -> Result<CancellationToken, RunDriverError> {
        let mut drives = self.drives.lock().unwrap_or_else(|p| p.into_inner());
        if drives.stops != seen {
            return Err(if self.unsaved.holds() {
                RunDriverError::stopped_until_restart()
            } else {
                RunDriverError::stopped()
            });
        }
        let cancel = self
            .stop
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .child_token();
        drives.running.push(Drive {
            run_id: run_id.to_string(),
            cancel: cancel.clone(),
        });
        Ok(cancel)
    }

    /// A drive ended: it is no longer driven.
    fn ended(drives: &Mutex<Drives>, run_id: &str) {
        drives
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .running
            .retain(|d| d.run_id != run_id);
    }

    /// Drives `plan` as `run_id` in a task of its own; answers once the
    /// row committed, or with the drive's refusal.
    async fn drive(
        &self,
        by: Actor,
        origin: &'static str,
        plan: RunPlan,
        run_id: String,
        seen: u64,
        with: StartWith,
    ) -> Result<RunStarted, RunDriverError> {
        let cancel = self.register(&run_id, seen)?;
        let (store, drives) = (self.store.clone(), self.drives.clone());
        let (ask, id) = (self.ask.clone(), run_id.clone());
        let task = tokio::spawn(async move {
            let out = am_engine::stop::asked_through(
                ask,
                am_engine::run::run_plan_as(
                    &store,
                    by,
                    origin,
                    &plan,
                    cancel,
                    id.clone(),
                    Some(with),
                ),
            )
            .await;
            Inner::ended(&drives, &id);
            out
        });
        loop {
            if task.is_finished() {
                return match task.await {
                    Ok(Err(RunError::Busy { blocking_run, .. })) => {
                        Ok(RunStarted::Busy { blocking_run })
                    }
                    Ok(Err(e)) if self.row(&run_id)?.is_none() => {
                        Err(RunDriverError(format!("{e}. {NOT_STARTED}")))
                    }
                    Ok(_) => self.started(&run_id),
                    Err(e) => Err(RunDriverError(format!("the run's drive failed: {e}"))),
                };
            }
            if self.row(&run_id)?.is_some() {
                return self.started(&run_id);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn row(&self, run_id: &str) -> Result<Option<am_store::RunRow>, RunDriverError> {
        self.store
            .reader()
            .and_then(|r| r.run(run_id))
            .map_err(|e| RunDriverError(e.to_string()))
    }

    fn started(&self, run_id: &str) -> Result<RunStarted, RunDriverError> {
        let run_id = run_id.to_string();
        Ok(match self.row(&run_id)? {
            Some(r) if r.status == "queued" => RunStarted::Queued { run_id },
            _ => RunStarted::Started { run_id },
        })
    }

    async fn manual(
        &self,
        workflow: String,
        key: String,
        by: Actor,
        from_app: bool,
        seen: u64,
    ) -> Result<RunStarted, RunDriverError> {
        // Held across the lookup, the drive and the claim: one key, one run.
        let _one = self.starting.lock().await;
        am_store::valid_start_key(&key)
            .map_err(|why| RunDriverError(format!("{why}. {NOT_STARTED}")))?;
        let known = self
            .store
            .reader()
            .and_then(|r| r.run_start_key(&key))
            .map_err(|e| RunDriverError(e.to_string()))?;
        if let Some((run_id, named)) = known {
            if named != workflow {
                return Err(RunDriverError(format!(
                    "the idempotency key started a run of workflow `{named}`, not `{workflow}`; use a new key for another start. {NOT_STARTED}"
                )));
            }
            return self.started(&run_id);
        }
        // Story 4.4 (owner, 2026-12-12): a person's start runs while Stop
        // everything holds, only that run, and leaves the flag set; one in
        // flight across a stop (`seen` was read when it was asked, before
        // its turn came) is refused.
        let plan = self.plan(&workflow, NOT_STARTED).await?;
        self.drive(
            by,
            crate::run::ORIGIN_MANUAL,
            plan,
            am_store::new_id(),
            seen,
            StartWith::Key(StartKey { key, from_app }),
        )
        .await
    }

    /// What a schedule's start that ended in `e` comes to: a stop (also one
    /// that landed while planning, which the writer refuses), a run that was
    /// written all the same (story 12.36: its fire is recorded with it), or a
    /// schedule that was paused, or paused and resumed, meanwhile.
    fn not_started(
        &self,
        e: RunDriverError,
        run_id: &str,
        trigger_id: &str,
        at: &str,
    ) -> Result<RunStarted, RunDriverError> {
        if e.is_stopped() {
            return Err(e);
        }
        if e.0.contains("Stop everything holds") {
            return Err(RunDriverError::stopped());
        }
        if matches!(self.row(run_id), Ok(Some(_))) {
            tracing::warn!(run = %run_id, "a schedule's run began, and then: {e}");
            return self.started(run_id);
        }
        let due = self
            .store
            .reader()
            .and_then(|r| r.trigger_fire_is_due(trigger_id, at));
        match due {
            Ok(false) => Ok(RunStarted::Skipped {
                reason: StartSkipped::NotActive,
                why: e.0,
            }),
            _ => Err(e),
        }
    }
}

impl RunDriver for ServeDriver {
    fn start(&self, request: RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>> {
        let this = self.inner.clone();
        Box::pin(async move {
            let this = &this;
            let (workflow, origin, trigger_id, fire) = match request {
                RunStartRequest::Manual {
                    workflow,
                    key,
                    by,
                    from_app,
                } => {
                    // In a task of its own: a caller that goes away (a page
                    // reload drops the request) does not end the wait for the
                    // run's row, so its retry finds the key instead of racing
                    // it.
                    let (inner, seen) = (this.clone(), this.stops());
                    let start =
                        async move { inner.manual(workflow, key, by, from_app, seen).await };
                    return tokio::spawn(start).await.unwrap_or_else(|e| {
                        Err(RunDriverError(format!("the run's start failed: {e}")))
                    });
                }
                RunStartRequest::Scheduled {
                    workflow,
                    trigger_id,
                    fire,
                } => (workflow, am_store::ORIGIN_SCHEDULED, trigger_id, fire),
                RunStartRequest::CatchUp {
                    workflow,
                    trigger_id,
                    fire,
                } => (workflow, am_store::ORIGIN_CATCH_UP, trigger_id, fire),
            };
            let seen = this.stops();
            this.is_stopped()?;
            let plan = this.plan(&workflow, NOT_STARTED).await?;
            let scheduler = Actor::System {
                component: "scheduler".into(),
            };
            let (run_id, at) = (am_store::new_id(), fire.scheduled_for.clone());
            let with = StartWith::Fire {
                trigger_id: trigger_id.clone(),
                fire,
            };
            this.drive(scheduler, origin, plan, run_id.clone(), seen, with)
                .await
                .or_else(|e| this.not_started(e, &run_id, &trigger_id, &at))
        })
    }

    fn start_queued(&self, workflow: String) -> BoxFuture<Result<Option<String>, RunDriverError>> {
        let this = self.inner.clone();
        Box::pin(async move {
            let this = &this;
            let seen = this.stops();
            this.is_stopped()?;
            let reader = this
                .store
                .reader()
                .map_err(|e| RunDriverError(e.to_string()))?;
            let busy = reader
                .active_run(&workflow)
                .map_err(|e| RunDriverError(e.to_string()))?
                .is_some();
            let oldest = reader
                .queued_runs(&workflow)
                .map_err(|e| RunDriverError(e.to_string()))?
                .into_iter()
                .next()
                .map(|r| r.id);
            drop(reader);
            let Some(run_id) = oldest.filter(|_| !busy) else {
                return Ok(None);
            };
            let plan = this.plan(&workflow, QUEUED_KEPT).await?;
            let cancel = this.register(&run_id, seen)?;
            let (store, ask, drives) = (this.store.clone(), this.ask.clone(), this.drives.clone());
            let id = run_id.clone();
            tokio::spawn(async move {
                let out = am_engine::stop::asked_through(
                    ask,
                    am_engine::run::start_queued(&store, &plan, cancel),
                )
                .await;
                Inner::ended(&drives, &id);
                if let Err(e) = out {
                    tracing::warn!(run = %id, "a queued run did not start: {e}");
                }
            });
            Ok(Some(run_id))
        })
    }

    fn driving(&self) -> Vec<String> {
        self.inner
            .drives
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .running
            .iter()
            .map(|d| d.run_id.clone())
            .collect()
    }

    fn cancel_all(&self) {
        let (running, old) = {
            let mut drives = self.inner.drives.lock().unwrap_or_else(|p| p.into_inner());
            drives.stops += 1;
            let mut stop = self.inner.stop.lock().unwrap_or_else(|p| p.into_inner());
            // Story 4.4: the next drive (a person's start in the hold) takes
            // a fresh token, which a later stop cancels.
            let old = std::mem::replace(&mut *stop, CancellationToken::new());
            let running: Vec<CancellationToken> =
                drives.running.iter().map(|d| d.cancel.clone()).collect();
            (running, old)
        };
        self.inner.ask.ask(StopBy::AgenticStop);
        old.cancel();
        for cancel in running {
            cancel.cancel();
        }
    }
}
