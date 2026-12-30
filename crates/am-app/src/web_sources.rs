//! The Sources whose pages give table rows, wired (story 12.1; AD-39,
//! AD-12, AD-13): what a Source file asks for, checked before the first
//! request, and the connector over the owner seat's egress client, the
//! audited fetcher and the sandboxed parser. [`ProjectSources`] is `agentic
//! serve`'s desk: the list, a person's test, and a person's or a schedule's
//! load, which goes on after its run id was answered.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use am_api::{LastLoadDto, LoadRowsDto, SourceDto, SourceTestDto, SourceTestPageDto};
use am_config::{ConfigSnapshot, Severity, Source, SourceOutput};
use am_connectors::mapping::Mapping;
use am_connectors::{Hosts, HttpFetcher, HttpReader, HttpSource};
use am_domain::capability::AccountKind;
use am_domain::money::ServicePrice;
use am_domain::rows::{ColumnKind, ColumnSpec};
use am_domain::{
    BoxFuture, HostPattern, PageConnector, RunDriverError, RunStarted, SourceSpec, StartSkipped,
};
use am_engine::sources::{LoadStart, NotStarted, NotStartedCause, StopMark};
use am_engine::web_load::{self, PageCounts, PaidService, TableTarget, Tested};
use am_server::SourceRefusal;
use am_store::{LoadPageRow, Reader, Store, Writer};
use tokio::task::JoinSet;

use crate::accounts::one_line;
use crate::egress::{ProjectDirectory, SourceFetchSink, StoreAuditSink};
use crate::extract::IsolatedCommand;
use crate::providers::{NoKeyInRuns, RunEgress};
use crate::runtime::Places;

/// The rows of a page a test shows, and how much of each.
const SHOWN_ROWS: usize = 20;
const SHOWN_CHARS: usize = 2_000;
/// How long a test asked for over the API may take.
const TEST_MAX: Duration = Duration::from_secs(60);

/// A Source file read for a load.
pub(crate) struct WebPlan {
    pub(crate) spec: SourceSpec,
    pub(crate) target: TableTarget,
    source: HttpSource,
}

/// What a load of `source` pays with (story 12.25; AD-9): `None` when it
/// reads through no Account. The price is the `services` entry with the
/// Account's id in the project's price file; a service on this Mac costs
/// nothing and needs none. `Err`: it cannot be reserved, so nothing may be
/// asked for.
pub fn paid_service(
    places: &Places,
    snapshot: &ConfigSnapshot,
    source: &Source,
) -> Result<Option<PaidService>, String> {
    let Some(account) = &source.account else {
        return Ok(None);
    };
    let id = &source.id;
    let (loaded, _) = crate::prices::this_macs_accounts(places);
    if let Some(first) = loaded
        .findings
        .iter()
        .find(|f| f.severity == Severity::Error)
    {
        return Err(format!(
            "Source {id} reads through the Account `{account}`, and this Mac's Accounts file has an error ({}:{}: {}), so whether its pages cost money cannot be decided (AD-9); fix the file (`agentic accounts list` shows its problems)",
            first.file, first.line, first.message
        ));
    }
    let listed = loaded.accounts.get(account).ok_or_else(|| {
        format!(
            "Source {id} reads through the Account `{account}`, which is not one of this Mac's Accounts, so what its pages cost cannot be known (AD-9); add the Account on the Account card in Models & Costs, or change `account` in sources/{id}.yaml"
        )
    })?;
    if listed.kind != AccountKind::CrawlService {
        return Err(format!(
            "Source {id} reads through the Account `{account}`, which is no crawl service; change `account` in sources/{id}.yaml"
        ));
    }
    let local = listed
        .base_url
        .as_deref()
        .is_some_and(am_config::service_is_on_this_mac);
    let priced = snapshot.prices().services.iter().find(|s| &s.id == account);
    let (unit, micro_usd_per_unit) = match priced {
        Some(p) => (p.unit.clone(), if local { 0 } else { p.micros_per_unit }),
        None if local => ("unit".to_string(), 0),
        None => {
            return Err(format!(
                "Source {id} reads through the paid service `{account}`, and models/prices.yaml has no `services` entry for it, so its pages cannot be reserved (AD-9); add one (`id: {account}`, `unit` and `usd_per_unit`, from the service's price page)"
            ));
        }
    };
    let money = crate::prices::run_money(snapshot, None, "Nothing was asked for")?;
    let currency = &money.rate.currency;
    if !local && money.rate.company_micro_per_usd.is_none() {
        return Err(format!(
            "the company's currency is {currency}, and models/prices.yaml has no `rates` entry for it, so what Source {id} costs through `{account}` cannot be reserved in {currency} (AD-9); add `rates:` with `- currency: {currency}` and `per_usd:` (how many {currency} one USD buys)"
        ));
    }
    let seat = snapshot.seats().get(&source.owner_seat).ok_or_else(|| {
        format!(
            "Source {id} names the owner seat `{}`, which the project does not have",
            source.owner_seat
        )
    })?;
    Ok(Some(PaidService {
        service_id: account.clone(),
        unit,
        price: ServicePrice {
            micro_usd_per_unit,
            local,
        },
        seat: seat.id.clone(),
        team: seat.team.clone(),
        money,
    }))
}

/// Refuses a test of a Source whose pages cost money, or may (AD-39).
pub(crate) fn test_is_free(
    places: &Places,
    snapshot: &ConfigSnapshot,
    source: &Source,
) -> Result<(), String> {
    match paid_service(places, snapshot, source) {
        Ok(None) => Ok(()),
        Ok(Some(paid)) if paid.price.local => Ok(()),
        _ => Err(web_load::no_paid_test(&source.id)),
    }
}

/// What `source` asks for, or why this version cannot do it. A field that
/// would narrow or change the load is refused, never passed over.
pub(crate) fn plan(snapshot: &ConfigSnapshot, source: &Source) -> Result<WebPlan, String> {
    let id = &source.id;
    let later = |what: &str| Err(format!("Source {id} {what}, which this version cannot do"));
    if source.render {
        return later("asks for rendered pages (`render`)");
    }
    if source.account.is_some() {
        return later("reads through a crawl service (`account`)");
    }
    if !source.scope.include.is_empty() || !source.scope.exclude.is_empty() {
        return later("narrows its pages by path (`scope.include` or `scope.exclude`)");
    }
    let SourceOutput::Table {
        table,
        key,
        mapping,
    } = &source.output
    else {
        return later("keeps its pages as records or knowledge");
    };
    let columns = snapshot
        .tables()
        .get(table)
        .ok_or_else(|| {
            format!("Source {id} writes the table `{table}`, which the project does not have")
        })?
        .columns
        .iter()
        .map(|c| {
            let kind = ColumnKind::parse(&c.column_type).ok_or_else(|| {
                format!(
                    "the table `{table}` declares the column `{}` of type `{}`, which this version cannot write",
                    c.id, c.column_type
                )
            })?;
            Ok(ColumnSpec {
                id: c.id.clone(),
                kind,
                required: c.required,
                values: c.values.clone(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let pairs = mapping
        .iter()
        .map(|(column, field)| (column.clone(), field.clone()))
        .collect();
    let mapping =
        Mapping::new(columns, pairs, key.clone()).map_err(|e| format!("Source {id}: {e}"))?;
    let pages: Vec<String> = source
        .scope
        .url
        .iter()
        .chain(&source.scope.seeds)
        .cloned()
        .collect();
    if pages.is_empty() {
        return Err(format!(
            "Source {id} names no page (`scope.url` or `scope.seeds`)"
        ));
    }
    let hosts = source
        .scope
        .allowed_hosts
        .iter()
        .map(|h| {
            HostPattern::parse(h).map_err(|e| format!("Source {id}: `scope.allowed_hosts`: {e}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(WebPlan {
        spec: crate::sources::spec_of(source),
        target: TableTarget {
            table_id: table.clone(),
            key: key.clone(),
            columns: mapping.columns(),
        },
        source: HttpSource {
            id: id.clone(),
            owner_seat: source.owner_seat.clone(),
            pages,
            hosts,
            min_interval_ms: source.limits.rate_per_host_ms.unwrap_or(0),
            mapping,
        },
    })
}

/// The hosts a process asks, one second apart with every other process of
/// this Mac's app (AD-39).
pub(crate) fn hosts(places: &Places) -> Arc<Hosts> {
    let files = crate::host_pace::HostFiles::new(&places.app_data);
    Arc::new(Hosts::paced(Arc::new(files)))
}

/// What the requests of a load go through.
pub(crate) struct Net<'a> {
    pub(crate) places: &'a Places,
    pub(crate) egress: &'a RunEgress,
    /// When each host was last asked, for the whole process.
    pub(crate) hosts: Arc<Hosts>,
    pub(crate) extract: &'a Result<IsolatedCommand, String>,
}

/// The connector of `plan` over the project at `root`. It holds no key. An
/// error when the parser cannot be isolated: then no page is asked for.
pub(crate) fn connector(
    plan: &WebPlan,
    root: &Path,
    writer: Writer,
    net: Net,
) -> Result<Arc<dyn PageConnector>, String> {
    let extract = crate::extract::page_extract(net.extract.as_ref().map_err(Clone::clone)?, root)?;
    let client = (net.egress)(
        Arc::new(ProjectDirectory::open(root, net.places)?),
        Arc::new(NoKeyInRuns),
        Arc::new(StoreAuditSink::new(writer.clone())),
    );
    let fetcher = HttpFetcher::new(client, Arc::new(SourceFetchSink::new(writer)), net.hosts);
    Ok(Arc::new(HttpReader::new(
        plan.source.clone(),
        Arc::new(fetcher),
        extract,
    )))
}

/// The report's lines for the person who ran the load.
pub(crate) fn report_lines(pages: &[LoadPageRow]) -> Vec<String> {
    let mut lines = Vec::new();
    for p in pages {
        if let Some(why) = &p.why {
            lines.push(format!("{}: {}: {}", p.url, p.outcome, one_line(why)));
            continue;
        }
        lines.push(format!(
            "{}: read: {} new, {} changed, {} unchanged, {} duplicate, {} rejected",
            p.url, p.new, p.changed, p.unchanged, p.duplicate, p.rejected
        ));
        rejected_lines(&mut lines, &p.reasons, p.rejected as usize);
    }
    lines
}

fn rejected_lines(lines: &mut Vec<String>, reasons: &[String], rejected: usize) {
    lines.extend(reasons.iter().map(|r| format!("  left out: {r}")));
    let more = rejected.saturating_sub(reasons.len());
    if more > 0 {
        lines.push(format!("  and {more} more rows left out"));
    }
}

/// A test's lines. The rows are the website's words: hidden characters are
/// written out, so none reaches the terminal as a control character.
pub(crate) fn test_lines(tested: &Tested) -> Vec<String> {
    let mut lines = Vec::new();
    if tested.named > 1 {
        lines.push(format!(
            "the first of {} pages; a load asks for them all",
            tested.named
        ));
    }
    let p = &tested.page;
    if let Some(why) = &p.why {
        lines.push(format!("{}: {}: {}", p.url, p.outcome, one_line(why)));
        return lines;
    }
    let n = p.rows.len();
    lines.push(format!(
        "{}: {n} row{}, {} left out",
        p.url,
        if n == 1 { "" } else { "s" },
        p.rejected.len()
    ));
    lines.extend(
        p.rows
            .iter()
            .take(SHOWN_ROWS)
            .map(|r| format!("  {}", one_line(&shown(r)))),
    );
    if n > SHOWN_ROWS {
        lines.push(format!("  and {} more rows", n - SHOWN_ROWS));
    }
    let reasons: Vec<String> = p.rejected.iter().take(SHOWN_ROWS).cloned().collect();
    rejected_lines(&mut lines, &reasons, p.rejected.len());
    lines
}

fn shown(row: &str) -> String {
    if row.chars().count() <= SHOWN_CHARS {
        return row.to_string();
    }
    let mut cut: String = row.chars().take(SHOWN_CHARS).collect();
    cut.push('…');
    cut
}

fn test_dto(tested: Tested) -> SourceTestDto {
    let p = tested.page;
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    SourceTestDto {
        named: count(tested.named),
        page: SourceTestPageDto {
            url: p.url,
            outcome: p.outcome,
            why: p.why,
            total: count(p.rows.len()),
            rows: p.rows.iter().take(SHOWN_ROWS).map(|r| shown(r)).collect(),
            rejected: p.rejected.into_iter().take(SHOWN_ROWS).collect(),
        },
    }
}

/// The last load of Source `id`, as its run recorded it.
pub(crate) fn last_load(reader: &Reader, id: &str) -> Result<Option<LastLoadDto>, String> {
    let Some(run) = reader.load_runs(id).map_err(|e| e.to_string())?.pop() else {
        return Ok(None);
    };
    let steps = reader.steps(&run.id).unwrap_or_default();
    let counts = steps
        .iter()
        .find(|s| s.step_key == am_store::LOAD_STEP)
        .and_then(|s| s.output.as_deref())
        .and_then(|o| serde_json::from_str::<serde_json::Value>(o).ok());
    // A load that did not reach its end has its pages' lines alone.
    let counts = match counts {
        Some(counts) => counts,
        None => match reader.load_pages(&run.id).map_err(|e| e.to_string())? {
            pages if pages.is_empty() => serde_json::Value::Null,
            pages => PageCounts::of(&pages).json(None, None),
        },
    };
    let n = |k: &str| {
        counts
            .get(k)
            .and_then(serde_json::Value::as_u64)
            .map_or(0, |v| u32::try_from(v).unwrap_or(u32::MAX))
    };
    Ok(Some(LastLoadDto {
        status: run.status,
        started_at: run.created_at,
        finished_at: run.finished_at,
        loaded: n("loaded"),
        skipped: n("skipped"),
        failed: n("failed"),
        left: counts["left"].is_u64().then(|| n("left")),
        stopped: counts["stopped"].as_str().map(String::from),
        rows: counts.get("new").is_some().then(|| LoadRowsDto {
            new: n("new"),
            changed: n("changed"),
            unchanged: n("unchanged"),
            duplicate: n("duplicate"),
            rejected: n("rejected"),
        }),
        run_id: run.id,
    }))
}

/// Every Source of `snapshot`, with its last load when there is a store.
pub(crate) fn listed(
    snapshot: &ConfigSnapshot,
    reader: Option<&Reader>,
) -> Result<Vec<SourceDto>, String> {
    snapshot
        .sources()
        .values()
        .map(|s| {
            Ok(SourceDto {
                id: s.id.clone(),
                connector: s.source_type.clone(),
                owner_seat: s.owner_seat.clone(),
                table: match &s.output {
                    SourceOutput::Table { table, .. } => Some(table.clone()),
                    _ => None,
                },
                terms_checked: s.terms_checked.clone(),
                last_load: match reader {
                    Some(reader) => last_load(reader, &s.id)?,
                    None => None,
                },
            })
        })
        .collect()
}

/// The open project's Sources, for the API.
#[derive(Clone)]
pub struct ProjectSources {
    places: Places,
    root: PathBuf,
    store: Arc<Store>,
    egress: RunEgress,
    hosts: Arc<Hosts>,
    /// The loads running now; `None` once the project closes.
    loads: Arc<Mutex<Option<Loads>>>,
    /// Tests only: what the self-test answers, in place of running it.
    #[cfg(feature = "test-support")]
    pub parser: Option<Result<IsolatedCommand, String>>,
}

/// The loads this process runs.
#[derive(Default)]
struct Loads {
    pages: JoinSet<()>,
    /// Of drop folders: waited for when the project closes, as the watch's
    /// are. One broken off twice within a file would fail that file for good.
    files: JoinSet<()>,
}

impl Loads {
    /// Forgets the loads that have ended.
    fn swept(&mut self) -> &mut Loads {
        while self.pages.try_join_next().is_some() {}
        while self.files.try_join_next().is_some() {}
        self
    }
}

/// A Source whose pages are ready to be read.
struct Ready {
    plan: WebPlan,
    connector: Arc<dyn PageConnector>,
    paid: Option<PaidService>,
}

/// What a Source is made ready for.
#[derive(Clone, Copy, PartialEq)]
enum For {
    Load,
    Test,
}

impl For {
    /// What a refusal says did not happen.
    fn not_done(self) -> &'static str {
        match self {
            For::Load => "Nothing was loaded",
            For::Test => "Nothing was read",
        }
    }
}

impl ProjectSources {
    pub fn new(places: Places, root: PathBuf, store: Arc<Store>, egress: RunEgress) -> Self {
        ProjectSources {
            hosts: hosts(&places),
            places,
            root,
            store,
            egress,
            loads: Arc::new(Mutex::new(Some(Loads::default()))),
            #[cfg(feature = "test-support")]
            parser: None,
        }
    }

    async fn parser(&self) -> Result<IsolatedCommand, String> {
        #[cfg(feature = "test-support")]
        if let Some(parser) = &self.parser {
            return parser.clone();
        }
        isolated(&self.places).await
    }

    /// Ends the loads of pages still running, waits for those of drop
    /// folders, and starts no more. Each run it ends is ended as
    /// interrupted; the pages it had stored stay.
    pub async fn close(&self) {
        let running = self
            .loads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(mut running) = running {
            running.pages.shutdown().await;
            while running.files.join_next().await.is_some() {}
        }
        if let Err(e) = am_engine::sources::end_interrupted_loads(&self.store) {
            tracing::warn!("the loads this server was running could not be ended: {e}");
        }
    }

    /// The parser, and the project's config unless something holds it.
    async fn checked(
        &self,
        not_done: &str,
    ) -> Result<(Result<IsolatedCommand, String>, ConfigSnapshot), String> {
        // Its self-test takes a while: the files are read after it, so that
        // the plan is made from what was checked. (The seat's allowed hosts
        // are read once more, by the network's own directory.)
        let extract = self.parser().await;
        let (this, not_done) = (self.clone(), not_done.to_string());
        let snapshot = tokio::task::spawn_blocking(move || {
            crate::run::held_snapshot_of(
                &this.places,
                &this.root,
                &this.root,
                &this.store,
                &not_done,
            )
        })
        .await
        .map_err(|e| e.to_string())??;
        Ok((extract, snapshot))
    }

    /// Checks everything a person's load or test needs before a request is
    /// made, in a load's own order. `None`: no such Source.
    async fn ready(&self, id: &str, what: For) -> Result<Option<Ready>, SourceRefusal> {
        let not_done = what.not_done();
        let (extract, snapshot) = self
            .checked(not_done)
            .await
            .map_err(SourceRefusal::Refused)?;
        let Some(source) = snapshot.sources().get(id) else {
            return Ok(None);
        };
        if source.source_type == am_connectors::LocalRepository::KIND {
            return Err(SourceRefusal::Terminal(format!(
                "a drop folder is loaded by you, on an interactive terminal, or by its own watch: run `agentic sources load {id}` there. {not_done}"
            )));
        }
        self.pages_ready(&snapshot, source, &extract, what)
            .map(Some)
            .map_err(SourceRefusal::Refused)
    }

    /// The checks of a Source whose pages are read.
    fn pages_ready(
        &self,
        snapshot: &ConfigSnapshot,
        source: &Source,
        extract: &Result<IsolatedCommand, String>,
        what: For,
    ) -> Result<Ready, String> {
        let not_done = what.not_done();
        if source.source_type != HttpReader::KIND {
            return Err(format!(
                "Source {} is a {} Source, which this version cannot load. {not_done}",
                source.id, source.source_type
            ));
        }
        let say = |e: String| format!("{e}. {not_done}");
        if what == For::Test {
            test_is_free(&self.places, snapshot, source).map_err(say)?;
        }
        let paid = paid_service(&self.places, snapshot, source).map_err(say)?;
        let plan = plan(snapshot, source).map_err(say)?;
        let connector = connector(
            &plan,
            &self.root,
            self.store.writer(),
            Net {
                places: &self.places,
                egress: &self.egress,
                hosts: self.hosts.clone(),
                extract,
            },
        )
        .map_err(say)?;
        Ok(Ready {
            plan,
            connector,
            paid,
        })
    }

    /// When a person asked, before the checks: they take a while, and Stop
    /// everything pressed meanwhile ends what was asked for (DR-538).
    fn mark(&self) -> Result<StopMark, SourceRefusal> {
        StopMark::now(&self.store).map_err(SourceRefusal::Refused)
    }

    async fn start(self, id: String) -> Result<Option<String>, SourceRefusal> {
        let mark = self.mark()?;
        let Some(ready) = self.ready(&id, For::Load).await? else {
            return Ok(None);
        };
        self.load_pages(ready, crate::runtime::owner().into(), mark)
            .map(Some)
            .map_err(|not| SourceRefusal::Refused(not.words))
    }

    /// Starts the load of `ready`, which goes on after this answers its run.
    fn load_pages(
        &self,
        ready: Ready,
        start: LoadStart,
        mark: StopMark,
    ) -> Result<String, NotStarted> {
        let Ready {
            plan,
            connector,
            paid,
        } = ready;
        let mut loads = self.loads.lock().unwrap_or_else(PoisonError::into_inner);
        let loads = loads.as_mut().ok_or_else(closing)?.swept();
        let begun = web_load::begin_load(&self.store, start, &plan.spec, mark)?;
        let run_id = begun.run_id.clone();
        let store = self.store.clone();
        loads.pages.spawn(async move {
            let (spec, target) = (&plan.spec, &plan.target);
            let load = web_load::finish_load(&store, begun, spec, connector, target, paid.as_ref());
            if let Err(e) = load.await {
                tracing::warn!("a load of Source {}: {e}", plan.spec.id);
            }
        });
        Ok(run_id)
    }

    /// The same for the files in a drop folder.
    fn load_files(
        &self,
        source: &Source,
        extract: &Result<IsolatedCommand, String>,
        start: LoadStart,
        mark: StopMark,
    ) -> Result<String, NotStarted> {
        let layout = crate::runtime::find_runtime(&self.places, &self.root)
            .map_err(|e| NotStarted::from(e.to_string()))?;
        let deps = crate::sources::deps_of(&layout, &source.id, extract)?;
        let spec = crate::sources::spec_of(source);
        let mut loads = self.loads.lock().unwrap_or_else(PoisonError::into_inner);
        let loads = loads.as_mut().ok_or_else(closing)?.swept();
        let begun = am_engine::sources::begin_files(&self.store, start, &spec, &deps, mark)?;
        let run_id = begun.run_id.clone();
        let store = self.store.clone();
        loads.files.spawn(async move {
            let load = am_engine::sources::finish_files(&store, begun, &spec, &deps);
            if let Err(e) = load.await {
                tracing::warn!("a load of Source {}: {e}", spec.id);
            }
        });
        Ok(run_id)
    }

    /// Story 12.26 (AD-18, AD-39): a fire of Source `id`'s schedule, on time
    /// or a missed one, starts one load under a load's own checks and
    /// limits. It resolves once the load's run is written, or was refused.
    pub(crate) async fn scheduled(
        self,
        id: String,
        catch_up: bool,
    ) -> Result<RunStarted, RunDriverError> {
        // Before the checks: a stop pressed during them ends the load.
        let mark = StopMark::now(&self.store).map_err(RunDriverError)?;
        let held = self.store.reader().and_then(|r| r.global_stop());
        if held.map_err(|e| RunDriverError(e.to_string()))?.is_some() {
            return Err(RunDriverError::stopped());
        }
        let not_done = For::Load.not_done();
        let (extract, snapshot) = self.checked(not_done).await.map_err(RunDriverError)?;
        let source = snapshot
            .sources()
            .get(&id)
            .ok_or_else(|| RunDriverError(format!("the project has no Source {id}. {not_done}")))?;
        let start = LoadStart::by_schedule(catch_up);
        let started = if source.source_type == am_connectors::LocalRepository::KIND {
            self.load_files(source, &extract, start, mark)
        } else {
            self.pages_ready(&snapshot, source, &extract, For::Load)
                .map_err(NotStarted::from)
                .and_then(|ready| self.load_pages(ready, start, mark))
        };
        let NotStarted { cause, words } = match started {
            Ok(run_id) => return Ok(RunStarted::Started { run_id }),
            Err(not) => not,
        };
        let reason = match cause {
            NotStartedCause::Stopped => return Err(RunDriverError::stopped()),
            NotStartedCause::Other => return Err(RunDriverError(words)),
            NotStartedCause::Busy { run_id } => {
                return Ok(RunStarted::Busy {
                    blocking_run: run_id,
                });
            }
            NotStartedCause::DailyLimit => StartSkipped::DailyLimit,
            NotStartedCause::NotActive => StartSkipped::NotActive,
        };
        Ok(RunStarted::Skipped { reason, why: words })
    }
}

fn closing() -> NotStarted {
    "the project is closing. Nothing was loaded"
        .to_string()
        .into()
}

impl am_server::SourceDesk for ProjectSources {
    fn list(&self) -> Result<Vec<SourceDto>, String> {
        let snapshot = crate::run::snapshot_of(&self.places, &self.root, &self.root, "")?;
        let reader = self.store.reader().map_err(|e| e.to_string())?;
        listed(&snapshot, Some(&reader))
    }

    fn test(&self, id: String) -> BoxFuture<Result<Option<SourceTestDto>, SourceRefusal>> {
        let this = self.clone();
        Box::pin(async move {
            let mark = this.mark()?;
            let Some(Ready {
                plan, connector, ..
            }) = this.ready(&id, For::Test).await?
            else {
                return Ok(None);
            };
            // A request of the app's own is held meanwhile, and a closing
            // server waits for it.
            let test = web_load::test_page(&this.store, &plan.spec, &connector, mark);
            match tokio::time::timeout(TEST_MAX, test).await {
                Ok(Ok(Some(tested))) => Ok(Some(test_dto(tested))),
                Ok(Err(e)) => Err(SourceRefusal::Refused(format!("{e}. Nothing was stored"))),
                Ok(Ok(None)) => Err(SourceRefusal::Refused(format!(
                    "Source {id} names no page. Nothing was read"
                ))),
                Err(_) => Err(SourceRefusal::Refused(format!(
                    "the page did not come within {} s. Nothing was stored",
                    TEST_MAX.as_secs()
                ))),
            }
        })
    }

    fn load(&self, id: String) -> BoxFuture<Result<Option<String>, SourceRefusal>> {
        Box::pin(self.clone().start(id))
    }
}

/// The parser's command after its sandbox self-test, or the Doctor's words.
pub async fn isolated(places: &Places) -> Result<IsolatedCommand, String> {
    match std::env::current_exe() {
        Ok(exe) => crate::extract::isolated_command(&exe, &places.app_data).await,
        Err(e) => Err(format!(
            "{} (cannot find the running agentic binary: {e})",
            crate::extract::PAUSED
        )),
    }
}
