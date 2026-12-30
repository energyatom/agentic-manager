//! Story 12.26 (AD-18, AD-39): what a fire starts. The scheduler loop starts
//! everything through one [`RunDriver`]; a Source's fire starts a load of the
//! project's Sources, and everything else goes to the workflows' own driver.

use std::sync::Arc;

use am_domain::{
    BoxFuture, RunDriver, RunDriverError, RunStartRequest, RunStarted, source_of_workflow,
};

use crate::web_sources::ProjectSources;

pub struct ScheduleDriver {
    runs: Arc<dyn RunDriver>,
    sources: ProjectSources,
}

impl ScheduleDriver {
    pub fn new(runs: Arc<dyn RunDriver>, sources: ProjectSources) -> ScheduleDriver {
        ScheduleDriver { runs, sources }
    }
}

impl RunDriver for ScheduleDriver {
    fn start(&self, request: RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>> {
        let (workflow, catch_up) = match &request {
            RunStartRequest::Scheduled { workflow, .. } => (workflow, false),
            RunStartRequest::CatchUp { workflow, .. } => (workflow, true),
            RunStartRequest::Manual { .. } => return self.runs.start(request),
        };
        match source_of_workflow(workflow) {
            Some(id) => Box::pin(self.sources.clone().scheduled(id.to_string(), catch_up)),
            None => self.runs.start(request),
        }
    }

    fn start_queued(&self, workflow: String) -> BoxFuture<Result<Option<String>, RunDriverError>> {
        self.runs.start_queued(workflow)
    }

    fn driving(&self) -> Vec<String> {
        self.runs.driving()
    }

    /// The loads see the stop for themselves.
    fn cancel_all(&self) {
        self.runs.cancel_all();
    }
}
