//! The load of a Source whose pages give table rows (story 12.1; AD-39,
//! AD-10): one load run with one step and no model.
//!
//! Each page is read and mapped by its [`PageConnector`], then stored in
//! one transaction by the store, tainted and with its provenance. A page
//! robots.txt does not allow is skipped; one that fails is reported in
//! words and the next page is read. The load ends `failed`, with one
//! Failure item, when any page failed.
//!
//! Story 12.2: a load that ends at one of the Source's budgets says which
//! one, and is no failure; the next load asks first for the pages that were
//! never asked for, then for those asked for longest ago (DR-530).
//!
//! Story 12.25: a page a paid service reads is reserved before it is asked
//! for ([`PaidService`]), and a load whose next page would pass a cap ends
//! `failed` with a Budget ask.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use am_domain::{Actor, FetchRefused, LoadLimits, PageConnector, PageRead, SourceSpec};
use am_store::{LoadCommand, LoadFailure, LoadPageRow, NewLoadPage, Store, WriteCommand};
use serde_json::json;

use crate::service_spend::{Load, Reserved};
pub use crate::service_spend::{PaidService, no_paid_test};
use crate::sources::{Begun, LoadStart, NotStarted, StopMark, begin, system};

/// Where a Source's rows go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableTarget {
    pub table_id: String,
    /// The column that tells one row from another.
    pub key: String,
    /// Every column the Source maps.
    pub columns: Vec<String>,
}

/// How a load ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageOutcome {
    pub run_id: String,
    /// `succeeded` or `failed`.
    pub status: String,
    /// The ingest report, in the order the pages were read.
    pub pages: Vec<LoadPageRow>,
    /// Pages past a limit of the Source, not asked for.
    pub left: u32,
    /// The budget that left them, in words; `None` when none were left.
    pub stopped: Option<String>,
    /// The Budget ask it ended at, when that was a cap on spend.
    pub ask: Option<String>,
}

/// What a report's pages add up to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PageCounts {
    pub read: u32,
    pub skipped: u32,
    pub failed: u32,
    pub new: u32,
    pub changed: u32,
    pub unchanged: u32,
    pub duplicate: u32,
    pub rejected: u32,
}

impl PageCounts {
    pub fn of(pages: &[LoadPageRow]) -> PageCounts {
        let mut sum = PageCounts::default();
        for p in pages {
            match p.outcome.as_str() {
                "read" => sum.read += 1,
                "skipped" => sum.skipped += 1,
                _ => sum.failed += 1,
            }
            sum.new += p.new;
            sum.changed += p.changed;
            sum.unchanged += p.unchanged;
            sum.duplicate += p.duplicate;
            sum.rejected += p.rejected;
        }
        sum
    }

    /// What the load's step says it did; `left` is `None` when it is not
    /// known, as for a load that broke off, and `stopped` names the budget
    /// the load ended at.
    pub fn json(&self, left: Option<u32>, stopped: Option<&str>) -> serde_json::Value {
        json!({
            "loaded": self.read,
            "skipped": self.skipped,
            "failed": self.failed,
            "left": left,
            "stopped": stopped,
            "new": self.new,
            "changed": self.changed,
            "unchanged": self.unchanged,
            "duplicate": self.duplicate,
            "rejected": self.rejected,
        })
    }

    pub fn words(&self) -> String {
        format!(
            "{} read, {} skipped, {} failed; rows: {} new, {} changed, {} unchanged, {} duplicate, {} rejected",
            self.read,
            self.skipped,
            self.failed,
            self.new,
            self.changed,
            self.unchanged,
            self.duplicate,
            self.rejected
        )
    }
}

/// A Source's pages, read one after another within its limits.
struct Pages {
    connector: Arc<dyn PageConnector>,
    urls: std::vec::IntoIter<String>,
    limits: LoadLimits,
    items: u32,
    bytes: u64,
}

impl Pages {
    /// In the order the Source file has them.
    fn of(connector: &Arc<dyn PageConnector>, limits: &LoadLimits) -> Pages {
        Pages {
            connector: connector.clone(),
            urls: connector.pages().into_iter(),
            limits: *limits,
            items: limits.max_items,
            bytes: limits.max_bytes,
        }
    }

    /// First the pages not in `asked`, then the others by their place in it.
    fn in_turn(mut self, asked: &HashMap<String, i64>) -> Pages {
        let mut urls: Vec<String> = self.urls.collect();
        urls.sort_by_key(|url| asked.get(url).copied());
        self.urls = urls.into_iter();
        self
    }

    /// The next page to read; `None` at the end or at a limit.
    fn next(&mut self) -> Option<String> {
        if self.items == 0 || self.bytes == 0 {
            return None;
        }
        let url = self.urls.next()?;
        self.items -= 1;
        Some(url)
    }

    async fn read(&mut self, url: &str) -> PageRead {
        let page = self.connector.read(url.to_string(), self.bytes).await;
        self.bytes = self.bytes.saturating_sub(page.bytes);
        page
    }

    fn left(&self) -> u32 {
        u32::try_from(self.urls.len()).unwrap_or(u32::MAX)
    }

    /// The budget that left pages.
    fn stopped(&self) -> Option<String> {
        if self.left() == 0 {
            return None;
        }
        Some(if self.items == 0 {
            format!("Stopped at the {}-page budget", self.limits.max_items)
        } else {
            format!("Stopped at the {}-byte budget", self.limits.max_bytes)
        })
    }
}

/// Whether the page was skipped (robots.txt), and why it gave nothing.
fn why_not(refused: FetchRefused) -> (bool, String) {
    match refused {
        FetchRefused::Robots(why) => (true, why),
        FetchRefused::Blocked(why) | FetchRefused::Failed(why) | FetchRefused::Cut { why, .. } => {
            (false, why)
        }
    }
}

/// A page of a test, which stores nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestedPage {
    pub url: String,
    /// `read`, `skipped` or `failed`, as a load's report says it.
    pub outcome: String,
    pub why: Option<String>,
    /// The rows a load would take, as JSON. They are untrusted.
    pub rows: Vec<String>,
    pub rejected: Vec<String>,
}

/// A test of a Source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tested {
    pub page: TestedPage,
    /// How many pages a load asks for; the test read the first.
    pub named: usize,
}

/// Reads the Source's first page as a load does, and stores nothing (AD-39:
/// a test is one item). `None`: the Source names no page. `Err`: Stop
/// everything was pressed since `mark` (`store` says so), or the Source
/// reads through a paid service, whose test must first show its cost.
pub async fn test_page(
    store: &Store,
    spec: &SourceSpec,
    connector: &Arc<dyn PageConnector>,
    mark: StopMark,
) -> Result<Option<Tested>, String> {
    let mut pages = Pages::of(connector, &spec.limits);
    let named = pages.urls.len();
    let Some(url) = pages.next() else {
        return Ok(None);
    };
    if connector.most_units(&url).is_some() {
        return Err(no_paid_test(&spec.id));
    }
    let read = tokio::select! {
        biased;
        why = stopped(store, mark) => return Err(why),
        read = pages.read(&url) => read,
    };
    let page = match read.rows {
        Ok(page) => TestedPage {
            url,
            outcome: "read".into(),
            why: None,
            rows: page.rows.into_iter().map(|r| r.data_json).collect(),
            rejected: page.rejected,
        },
        Err(refused) => {
            let (skipped, why) = why_not(refused);
            TestedPage {
                url,
                outcome: if skipped { "skipped" } else { "failed" }.into(),
                why: Some(why),
                rows: Vec::new(),
                rejected: Vec::new(),
            }
        }
    };
    Ok(Some(Tested { page, named }))
}

/// Starts a load run of `spec` as `start` says, asked for at `mark`;
/// [`finish_load`] reads its pages.
pub fn begin_load(
    store: &Store,
    start: impl Into<LoadStart>,
    spec: &SourceSpec,
    mark: StopMark,
) -> Result<Begun, NotStarted> {
    begin(store, start.into(), spec, mark)
}

/// Ends a load that broke off, by an error or a panic: left running, it
/// would refuse every later load of its Source.
struct EndBroken<'s> {
    store: &'s Store,
    run_id: String,
    step_run_id: String,
    source: String,
    /// Why it broke off.
    broken: Option<String>,
}

impl Drop for EndBroken<'_> {
    fn drop(&mut self) {
        let why = match self.broken.take() {
            Some(why) => why,
            None if std::thread::panicking() => "The app made an error".into(),
            // One dropped by its caller is ended by `end_interrupted_loads`.
            None => return,
        };
        let finish = LoadCommand::Finish {
            run_id: self.run_id.clone(),
            step_run_id: self.step_run_id.clone(),
            output: "interrupted: the load broke off before it finished".into(),
            failure: Some(LoadFailure {
                item_id: am_store::new_id(),
                title: format!("A load of Source `{}` broke off", self.source),
                body: format!(
                    "{why}.\n\nThe pages it had stored stay. The next load goes on with the pages it had not asked for."
                ),
            }),
        };
        if let Err(e) = self
            .store
            .writer()
            .exec(system(), WriteCommand::Load(finish))
        {
            tracing::warn!("a load of Source {} could not be ended: {e}", self.source);
        }
    }
}

/// Reads and stores the pages of a load that has started, and ends it.
/// `paid`: what its paid pages are reserved with; without it, one ends the
/// load before it is asked for.
pub async fn finish_load(
    store: &Store,
    begun: Begun,
    spec: &SourceSpec,
    connector: Arc<dyn PageConnector>,
    target: &TableTarget,
    paid: Option<&PaidService>,
) -> Result<PageOutcome, String> {
    let Begun {
        run_id,
        step_run_id,
        mark,
        // Declared before `end`, so let go of after it.
        carried: _carried,
    } = begun;
    let mut end = EndBroken {
        store,
        run_id: run_id.clone(),
        step_run_id: step_run_id.clone(),
        source: spec.id.clone(),
        broken: None,
    };
    // Dropped at a page's request or reading, never inside a write.
    let outcome = tokio::select! {
        biased;
        why = stopped(store, mark) => Err(why),
        outcome = load_pages(store, (run_id, step_run_id, mark), spec, connector, target, paid) => outcome,
    };
    end.broken = outcome.as_ref().err().cloned();
    outcome
}

/// How often a load or a test looks whether Stop everything was pressed.
const STOP_LOOK: Duration = Duration::from_millis(500);

/// Ends once Stop everything was pressed since `mark`, in this process or
/// another (AD-20): at once when it was before the first request.
async fn stopped(store: &Store, mark: StopMark) -> String {
    loop {
        if let Some(why) = mark.stopped(store) {
            return why;
        }
        tokio::time::sleep(STOP_LOOK).await;
    }
}

async fn load_pages(
    store: &Store,
    (run_id, step_run_id, mark): (String, String, StopMark),
    spec: &SourceSpec,
    connector: Arc<dyn PageConnector>,
    target: &TableTarget,
    paid: Option<&PaidService>,
) -> Result<PageOutcome, String> {
    let load = Load {
        store,
        run_id: &run_id,
        step_run_id: &step_run_id,
        source: &spec.id,
    };
    let w = store.writer();
    let exec = |by: Actor, cmd: LoadCommand| w.exec(by, WriteCommand::Load(cmd));
    let report = || {
        store
            .reader()
            .and_then(|r| r.load_pages(&run_id))
            .map_err(|e| format!("the load's report cannot be read: {e}"))
    };
    // Pages whose line in the report could not be written.
    let mut unreported: Vec<(String, String)> = Vec::new();
    let asked = store
        .reader()
        .and_then(|r| r.pages_last_asked(&spec.id))
        .map_err(|e| format!("the earlier loads' reports cannot be read: {e}"))?;
    let mut pages = Pages::of(&connector, &spec.limits).in_turn(&asked);
    while let Some(url) = pages.next() {
        // Whatever ends the load below closes the reservation with it.
        let call = match connector.most_units(&url) {
            None if paid.is_some_and(|p| !p.price.local) => {
                return Err("the most a page of a paid service can cost is not known".into());
            }
            None => None,
            Some(most) => {
                let paid = paid.ok_or("a page costs money, and the load has no price for it")?;
                match load.reserve(paid, most)? {
                    Reserved::Call(id) => Some(id),
                    Reserved::OverCap(breach) => {
                        let report = report()?;
                        let left = pages.left().saturating_add(1);
                        let stopped = format!("Stopped at the {}", breach.cap_words());
                        let counts = PageCounts::of(&report);
                        let failed = (counts.failed as usize, unreported.len());
                        let output = counts.json(Some(left), Some(&stopped)).to_string();
                        let ask = load.end(breach, failed, output)?;
                        return Ok(PageOutcome {
                            run_id: run_id.clone(),
                            status: "failed".into(),
                            pages: report,
                            left,
                            stopped: Some(stopped),
                            ask: Some(ask),
                        });
                    }
                }
            }
        };
        // Before every request: the look beside the load comes later.
        if let Some(why) = mark.stopped(store) {
            return Err(why);
        }
        if let Some(id) = &call {
            load.sent(id)?;
        }
        let read = pages.read(&url).await;
        if let Some(id) = &call {
            load.settle(id, read.used.as_deref())?;
        }
        let (skipped, why) = match read.rows {
            Ok(page) => {
                let stored = exec(
                    Actor::Import {
                        source: format!("source:{}", spec.id),
                    },
                    LoadCommand::CommitPage {
                        page: Box::new(NewLoadPage {
                            run_id: run_id.clone(),
                            source_id: spec.id.clone(),
                            connector: spec.connector.clone(),
                            table_id: target.table_id.clone(),
                            key: target.key.clone(),
                            columns: target.columns.clone(),
                            url: url.clone(),
                            from_url: page.url,
                            fetched_at: am_store::ts(am_store::now()),
                            sha256: page.sha256,
                            rows: page.rows,
                            rejected: page.rejected,
                        }),
                    },
                );
                match stored {
                    Ok(()) => continue,
                    Err(e) => (false, format!("its rows could not be stored ({e})")),
                }
            }
            Err(refused) => why_not(refused),
        };
        let said = exec(
            system(),
            LoadCommand::PageNotLoaded {
                run_id: run_id.clone(),
                source_id: spec.id.clone(),
                url: url.clone(),
                skipped,
                why: why.clone(),
            },
        );
        if let Err(e) = said {
            // A commit whose answer was lost is in the report already.
            if !report()?.iter().any(|p| p.url == url) {
                unreported.push((url, format!("{why}; its report was not written: {e}")));
            }
        }
    }
    let (left, stopped) = (pages.left(), pages.stopped());
    let report = report()?;
    let mut failures: Vec<String> = report
        .iter()
        .filter(|p| p.outcome == "failed")
        .map(|p| format!("{}: {}", p.url, p.why.as_deref().unwrap_or_default()))
        .collect();
    failures.extend(unreported.iter().map(|(url, why)| format!("{url}: {why}")));
    let failure = (!failures.is_empty()).then(|| LoadFailure {
        item_id: am_store::new_id(),
        title: format!(
            "A load of Source `{}` could not read {} of its pages",
            spec.id,
            failures.len()
        ),
        body: format!(
            "{}\n\nNothing of these pages was stored. A later load asks for them again, in their turn.",
            failures.join("\n")
        ),
    });
    let status = if failure.is_some() {
        "failed"
    } else {
        "succeeded"
    };
    exec(
        system(),
        LoadCommand::Finish {
            run_id: run_id.clone(),
            step_run_id: step_run_id.clone(),
            output: PageCounts::of(&report)
                .json(Some(left), stopped.as_deref())
                .to_string(),
            failure,
        },
    )
    .map_err(|e| format!("the load could not be finished: {e}"))?;
    Ok(PageOutcome {
        run_id: run_id.clone(),
        status: status.into(),
        pages: report,
        left,
        stopped,
        ask: None,
    })
}
