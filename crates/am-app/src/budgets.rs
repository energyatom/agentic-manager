//! Story 4.2 (AD-9, AD-14; RULE-11): the project's caps as its current
//! config declares them, for `agentic status` and `GET /api/v1/budgets`.
//! Both read the meters with `Reader::budget_lines`, the same sums the
//! writer checks a reservation with.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_domain::Clock;
use am_domain::money::units;
use am_store::{BudgetLine, Budgets};

/// `(caps, currency, week, month)` of the project at `root` at `now`: the
/// caps its config declares, the company currency and the budget week and
/// month `now` falls in (company time), or why the config cannot be read.
pub fn project_budgets(
    root: &Path,
    now: jiff::Timestamp,
) -> Result<(Budgets, String, String, String), String> {
    let loaded = am_config::load(root).map_err(|e| e.to_string())?;
    let Some(snapshot) = loaded.snapshot else {
        let problems: Vec<String> = loaded
            .findings
            .iter()
            .filter(|f| f.severity == am_config::Severity::Error)
            .map(|f| format!("{}: {}", f.file, f.message))
            .collect();
        return Err(if problems.is_empty() {
            "it does not load".into()
        } else {
            problems.join("; ")
        });
    };
    budgets_of(&snapshot, now)
}

/// [`project_budgets`] of a config already loaded.
pub(crate) fn budgets_of(
    snapshot: &am_config::ConfigSnapshot,
    now: jiff::Timestamp,
) -> Result<(Budgets, String, String, String), String> {
    let company = snapshot.company();
    let tz = jiff::tz::TimeZone::get(&company.timezone).map_err(|e| {
        format!(
            "the company's timezone `{}` cannot be used: {e}",
            company.timezone
        )
    })?;
    let week_start = crate::prices::weekday(&company.week_start).ok_or_else(|| {
        format!(
            "the company's `week_start` `{}` is not a day of the week",
            company.week_start
        )
    })?;
    Ok((
        // For the meters, which do not read what a seat's cap pauses.
        crate::prices::budgets(snapshot, None),
        company.currency.clone(),
        am_domain::week::budget_week(now, &tz, week_start).key(),
        am_domain::week::budget_month(now, &tz),
    ))
}

/// The budgets route's source: the project folder's current config, at
/// the server's clock.
pub struct ProjectBudgets {
    root: PathBuf,
    clock: Arc<dyn Clock>,
}

impl ProjectBudgets {
    pub fn new(root: PathBuf, clock: Arc<dyn Clock>) -> ProjectBudgets {
        ProjectBudgets { root, clock }
    }
}

impl am_server::BudgetSource for ProjectBudgets {
    fn budgets(&self) -> Result<(Budgets, String, String, String), String> {
        project_budgets(&self.root, self.clock.now())
    }
}

/// `<scope words>[ <key>] <period>`.
fn scope_words(scope: am_store::CapScope, key: &str, period: &str) -> String {
    if key.is_empty() {
        format!("{} {period}", scope.words())
    } else {
        format!("{} {key} {period}", scope.words())
    }
}

/// One cap's status line.
pub fn cap_line(l: &BudgetLine) -> String {
    let mut line = format!(
        "agentic: cap {}: {} {} of {} (settled {} + reserved {})",
        scope_words(l.scope, &l.key, &l.period),
        l.currency,
        units(l.settled_micro.saturating_add(l.reserved_micro)),
        units(l.cap_micro),
        units(l.settled_micro),
        units(l.reserved_micro)
    );
    if l.unchecked > 0 {
        line.push_str(&format!(
            "; cannot be checked: {} ledger row(s) in another currency or with no company amount",
            l.unchecked
        ));
    }
    line
}

/// `agentic status`'s cap section for the project at `root` with the
/// store at `db`: `Ok` lines, or the one line saying the config cannot be
/// read.
pub(crate) fn status_lines(root: &Path, db: &Path) -> Result<Vec<String>, String> {
    let (budgets, currency, week, month) = project_budgets(root, jiff::Timestamp::now())
        .map_err(|why| format!("agentic: caps: cannot read the project's config: {why}"))?;
    let read = || -> Result<Vec<String>, am_store::StoreError> {
        let reader = am_store::Reader::open(db)?;
        // Story 4.3: an 80% alert reaches a person as its notice (status
        // lists the open notices), not as a line of its own.
        Ok(reader
            .budget_lines(&budgets, &currency, &week, &month)?
            .iter()
            .map(cap_line)
            .collect())
    };
    read().map_err(|e| format!("agentic: caps: cannot read the project's store: {e}"))
}
