//! The load of a Source whose pages give table rows (story 12.1; AD-39,
//! AD-10): one load run with one step and no model.
//!
//! Each page is read and mapped by its [`PageConnector`], then stored in
//! one transaction by the store, tainted and with its provenance. A page
//! robots.txt does not allow is skipped; one that fails is reported in
//! words and the next page is read. The load ends `failed`, with one
//! Failure item, when any page failed.

use std::sync::Arc;
use std::time::Duration;

use am_domain::{Actor, FetchRefused, LoadLimits, PageConnector, PageRows, SourceSpec};
use am_store::{LoadCommand, LoadFailure, LoadPageRow, NewLoadPage, Store, WriteCommand};
use serde_json::json;

use crate::sources::{Begun, begin, system};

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
    /// known, as for a load that broke off.
    pub fn json(&self, left: Option<u32>) -> serde_json::Value {
        json!({
            "loaded": self.read,
            "skipped": self.skipped,
            "failed": self.failed,
            "left": left,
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
    items: u32,
    bytes: u64,
}

impl Pages {
    fn of(connector: &Arc<dyn PageConnector>, limits: &LoadLimits) -> Pages {
        Pages {
            connector: connector.clone(),
            urls: connector.pages().into_iter(),
            items: limits.max_items,
            bytes: limits.max_bytes,
        }
    }

    /// The next page; `None` at the end or at a limit.
    async fn next(&mut self) -> Option<(String, Result<PageRows, FetchRefused>)> {
        if self.items == 0 || self.bytes == 0 {
            return None;
        }
        let url = self.urls.next()?;
        self.items -= 1;
        let page = self.connector.read(url.clone(), self.bytes).await;
        self.bytes = self.bytes.saturating_sub(page.bytes);
        Some((url, page.rows))
    }

    fn left(&self) -> u32 {
        u32::try_from(self.urls.len()).unwrap_or(u32::MAX)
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
/// everything was pressed meanwhile (`store` says so).
pub async fn test_page(
    store: &Store,
    spec: &SourceSpec,
    connector: &Arc<dyn PageConnector>,
) -> Result<Option<Tested>, String> {
    let mark = store
        .reader()
        .and_then(|r| r.audit_mark())
        .map_err(|e| e.to_string())?;
    let mut pages = Pages::of(connector, &spec.limits);
    let named = pages.urls.len();
    let next = tokio::select! {
        next = pages.next() => next,
        why = stopped(store, mark) => return Err(why),
    };
    let Some((url, read)) = next else {
        return Ok(None);
    };
    let page = match read {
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

/// Starts a load run of `spec` by `by`; [`finish_load`] reads its pages.
pub fn begin_load(store: &Store, by: Actor, spec: &SourceSpec) -> Result<Begun, String> {
    begin(store, by, spec)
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
                    "{why}.\n\nThe pages it had stored stay. The next load asks for every page again."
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
pub async fn finish_load(
    store: &Store,
    begun: Begun,
    spec: &SourceSpec,
    connector: Arc<dyn PageConnector>,
    target: &TableTarget,
) -> Result<PageOutcome, String> {
    let mut end = EndBroken {
        store,
        run_id: begun.run_id.clone(),
        step_run_id: begun.step_run_id.clone(),
        source: spec.id.clone(),
        broken: None,
    };
    let mark = begun.audit_mark;
    // Dropped at a page's request or reading, never inside a write.
    let outcome = tokio::select! {
        outcome = load_pages(store, begun, spec, connector, target) => outcome,
        why = stopped(store, mark) => Err(why),
    };
    end.broken = outcome.as_ref().err().cloned();
    outcome
}

/// How often a load or a test looks whether Stop everything was pressed.
const STOP_LOOK: Duration = Duration::from_millis(500);

/// Ends once Stop everything is pressed, in this process or another (AD-20).
/// One that held before the load does not end it: a person started it.
async fn stopped(store: &Store, mark: i64) -> String {
    loop {
        tokio::time::sleep(STOP_LOOK).await;
        match store.reader().and_then(|r| r.stopped_since(mark)) {
            Ok(false) => {}
            Ok(true) => return "Stop everything was pressed".into(),
            Err(e) => return format!("Whether Stop everything was pressed cannot be read: {e}"),
        }
    }
}

async fn load_pages(
    store: &Store,
    begun: Begun,
    spec: &SourceSpec,
    connector: Arc<dyn PageConnector>,
    target: &TableTarget,
) -> Result<PageOutcome, String> {
    let Begun {
        run_id,
        step_run_id,
        ..
    } = begun;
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
    let mut pages = Pages::of(&connector, &spec.limits);
    while let Some((url, read)) = pages.next().await {
        let (skipped, why) = match read {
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
    let left = pages.left();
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
            "{}\n\nNothing of these pages was stored. The next load asks for them again.",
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
            step_run_id,
            output: PageCounts::of(&report).json(Some(left)).to_string(),
            failure,
        },
    )
    .map_err(|e| format!("the load could not be finished: {e}"))?;
    Ok(PageOutcome {
        run_id,
        status: status.into(),
        pages: report,
        left,
    })
}
