//! Epic org-seats-ui story 7 (R12; AD-9, AD-14): the open project's
//! workflows as its current config declares them, each with what a run may
//! cost now, for `GET /api/v1/workflows`. The config is read each time, like
//! the budgets route, so a seat's or model's change shows on the next ask.
//!
//! Each workflow is planned as a start would plan it (the Accounts the
//! project may call included), with a provider that can call nothing, and
//! `am_engine::estimate` reads the plan: no key is read, no request made
//! and nothing written.

use std::path::PathBuf;
use std::sync::Arc;

use am_api::{ActiveRunDto, CapWarningDto, EstimateDto, LastRunDto, WorkflowDto};
use am_config::{ConfigSnapshot, ModelRef, Workflow};
use am_domain::capability::BUILTIN_PROVIDER;
use am_domain::{BoxFuture, Clock, LlmProvider};
use am_engine::estimate::{cap_warning, estimate};
use am_engine::limits::ExecLimits;
use am_store::{BudgetLine, Budgets, Reader, RunEstimate, Store};

use crate::providers::RunProviders;
use crate::run::{NoModelAtGate, PinnedAccounts, Planned, plan_of, snapshot_of};
use crate::runtime::Places;

/// What follows the reason a workflow cannot be planned.
const NOT_DONE: &str = "It cannot start until this is fixed";

/// The workflows of the project at `root`, at `clock`.
#[derive(Clone)]
pub struct ProjectWorkflows {
    places: Places,
    root: PathBuf,
    store: Arc<Store>,
    clock: Arc<dyn Clock>,
}

/// The caps now, and what is spent against them.
struct Caps {
    budgets: Budgets,
    lines: Vec<BudgetLine>,
    /// The company's.
    currency: String,
}

impl ProjectWorkflows {
    pub fn new(
        places: Places,
        root: PathBuf,
        store: Arc<Store>,
        clock: Arc<dyn Clock>,
    ) -> ProjectWorkflows {
        ProjectWorkflows {
            places,
            root,
            store,
            clock,
        }
    }

    async fn all(self) -> Result<Vec<WorkflowDto>, String> {
        let snapshot = snapshot_of(&self.places, &self.root, &self.root, "Nothing was changed")?;
        let accounts = PinnedAccounts::read(&self.places, &self.store);
        let reader = self.store.reader().map_err(|e| e.to_string())?;
        let (budgets, currency, week, month) =
            crate::budgets::budgets_of(&snapshot, self.clock.now())?;
        let lines = reader
            .budget_lines(&budgets, &currency, &week, &month)
            .map_err(|e| e.to_string())?;
        // `Reader` is not shared across an await: each plan first, then read.
        drop(reader);
        let caps = Caps {
            budgets,
            lines,
            currency,
        };
        let mut rows = Vec::new();
        for workflow in snapshot.workflows().values() {
            let planned = self.planned(&snapshot, &accounts, &workflow.id).await;
            let reader = self.store.reader().map_err(|e| e.to_string())?;
            let only = uses_a_paid_tool(&snapshot, workflow);
            rows.push(row(workflow, planned, &caps, &reader, only).map_err(|e| e.to_string())?);
        }
        Ok(rows)
    }

    async fn planned(
        &self,
        snapshot: &ConfigSnapshot,
        accounts: &PinnedAccounts,
        workflow: &str,
    ) -> Result<Planned, String> {
        let nobody = Arc::new(|_: &ModelRef| Ok(Arc::new(NoModelAtGate) as Arc<dyn LlmProvider>));
        plan_of(
            snapshot,
            accounts,
            &self.places,
            workflow,
            &RunProviders::Planned(nobody),
            self.clock.clone(),
            ExecLimits::new(),
            None,
            NOT_DONE,
        )
        .await
    }
}

impl am_server::WorkflowSource for ProjectWorkflows {
    fn workflows(&self) -> BoxFuture<Result<Vec<WorkflowDto>, String>> {
        Box::pin(self.clone().all())
    }
}

/// Whether a seat of `workflow` has a tool on that an Account provides
/// (story 12.25), whose cost no estimate counts until story 12.6.
pub fn uses_a_paid_tool(snapshot: &ConfigSnapshot, workflow: &Workflow) -> bool {
    workflow
        .steps
        .iter()
        .flat_map(crate::prices::step_seats)
        .filter_map(|seat| snapshot.seats().get(seat))
        .flat_map(|seat| seat.capabilities.values())
        .any(|c| c.on && c.provider != BUILTIN_PROVIDER)
}

/// `only`: its estimates count model calls alone.
fn row(
    workflow: &Workflow,
    planned: Result<Planned, String>,
    caps: &Caps,
    reader: &Reader,
    only: bool,
) -> Result<WorkflowDto, am_store::StoreError> {
    let id = workflow.id.as_str();
    let (found, problem) = match planned {
        // An estimate that cannot be worked out stops no run, so it is no
        // problem of the workflow's.
        Ok(p) => match estimate(&p.plan, reader) {
            Ok(found) => (Some(found), None),
            Err(why) => {
                tracing::warn!(workflow = %id, "no estimate: {why}");
                (None, None)
            }
        },
        Err(why) => (None, Some(why)),
    };
    let warning = found
        .as_ref()
        .and_then(|e| cap_warning(e, id, &caps.budgets, &caps.lines));
    let active = match reader.active_run(id)? {
        Some(run) => Some(run),
        None => reader.queued_runs(id)?.into_iter().next(),
    };
    Ok(WorkflowDto {
        id: workflow.id.clone(),
        name: workflow.name.clone(),
        team: workflow.team.clone(),
        estimate: found.map(|e| estimate_dto(e.into(), only)),
        problem,
        cap_warning: warning.map(|w| CapWarningDto {
            scope: w.scope.as_str().to_string(),
            key: w.key,
            cap_micro: w.cap_micro,
            left_micro: w.left_micro,
        }),
        last_run: reader.last_run(id)?.map(|l| LastRunDto {
            id: l.run_id,
            status: l.status,
            finished_at: l.finished_at,
            estimate: l.estimate.map(|e| estimate_dto(e, only)),
            // Nothing spent is nothing in the company's currency.
            currency: l
                .currency
                .or_else(|| l.actual_micro.map(|_| caps.currency.clone())),
            actual_micro: l.actual_micro,
        }),
        active: active.map(|r| ActiveRunDto {
            id: r.id,
            status: r.status,
        }),
    })
}

fn estimate_dto(e: RunEstimate, model_calls_only: bool) -> EstimateDto {
    EstimateDto {
        low_micro: e.low_micro,
        high_micro: e.high_micro,
        currency: e.currency,
        based_on_runs: e.based_on_runs,
        model_calls_only,
    }
}
