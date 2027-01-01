//! Epic 4 story 13, the golden chain (AD-9, AD-10, AD-18, AD-23, AD-33,
//! AD-44): the sample company's scheduled update fires on a FakeClock at its
//! weekly time, its completion starts the follow-up workflow, and that one's
//! completion starts the golden flow, which runs under its caps to the
//! Owner's gate and, once the Owner answers it, to its end. The loop variant
//! adds the event trigger of `fixtures/overlays/sample-loop` (which
//! `agentic validate` refuses for its cycle) to the loop's config directly,
//! so the runtime protection is what stops the chain.
//!
//! The scheduler loop, its config source, the run driver and the gate are the
//! product's own; only the models (the golden router), the clock, the
//! terminal and the HOME are fakes.
//!
//! **TEST STAND-IN, to be replaced when epic 12 ships table loads.** A Source
//! that writes to a table does not load yet: `agentic sources load` refuses
//! it. The shipped drop files are placed by the product
//! (`sample_seed::seed_drop_files`), [`the refusal`](refused_load) is
//! asserted on them, and then [`stand_in_load`] parses the placed CSV files
//! and writes their rows through the store's import command, as an Import,
//! tainted at rest. When the refusal goes, this target fails: delete the
//! stand-in and let the Source load the files.
//!
//! The expected lines are `fixtures/golden/<flow>/chain/snapshot.txt`, edited
//! by hand and never by the test. Each run's cap is the one the product
//! applies to it (`Reader::budget_lines`, read during its model calls). Every
//! sample id is read from `fixtures/` (AD-23).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/schedule.rs"]
mod schedule;

#[path = "../engine/support/trigger.rs"]
mod trigger;

#[path = "support/mod.rs"]
mod rig;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_app::cli::RunContext;
use am_app::serve_driver::ServeDriver;
use am_config::ModelRef;
use am_domain::money::units;
use am_domain::{
    Actor, BoxFuture, CancelSignal, ChatOutcome, ChatRequest, Clock, EventSink, LlmProvider,
    ModelCapabilities, ProviderError, RunDriver,
};
use am_engine::scheduler::{ConfigSource, EventSpec, LoopParts, ScheduleConfig, ScheduleLoop};
use am_store::{CapScope, Reader, RowImport, Store};
use am_testkit::{FakeClock, FakeProjectIdentity, FakeTerminal};
use rig::*;
use serde_json::{Map, Value, json};
use support::{Cli, Providers, Ran};
use trigger::{chain_ids, chain_of, origin_of, sample_json};

/// The Sunday before the fire, and the Monday 09:00 of the company's zone.
const SUNDAY: &str = "2026-12-13T12:00:00Z";
const FIRE: &str = "2026-12-14T03:30:00Z";
const FIRE_STORED: &str = "2026-12-14T03:30:00.000Z";

fn chain_home() -> PathBuf {
    home().join("chain")
}

/// The golden fixtures with the chain's expected snapshot.
fn chain_golden() -> Golden {
    Golden {
        expected: read(&chain_home().join("snapshot.txt")),
        ..golden()
    }
}

// ------------------------------------------------------------------ the drop folder

/// `agentic sources load <source>`: refused, since the Source writes a table.
async fn refused_load(cli: &Cli, root: &Path, source: &str) {
    let argv = vec![
        "load".to_string(),
        source.to_string(),
        "--project".to_string(),
        root.to_string_lossy().into_owned(),
    ];
    let ctx = am_app::sources::SourcesContext {
        places: cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        extract: Err("this test has no extract helper".into()),
        egress: Arc::new(|_, _, _| panic!("a drop folder's load makes no request")),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::sources(&argv, ctx, &mut out, &mut err).await;
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    assert_eq!(
        code, 1,
        "table loads ship now: delete the stand-in and load the Source: {said}"
    );
    assert!(
        said.contains(&format!(
            "Source {source} writes to a table, and table loads come later (epic 12); nothing was loaded"
        )),
        "{said}"
    );
}

/// TEST STAND-IN for epic 12's table load (see the module docs): every row
/// of the CSV files in `dir` imported into `table`, one row id per `key`.
fn stand_in_load(
    db: &Path,
    dir: &Path,
    table: &str,
    key: &str,
    source: &str,
) -> BTreeMap<String, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    let store = Store::open(db).unwrap();
    let actor = Actor::Import {
        source: format!("test-stand-in:{source}"),
    };
    let mut ids = BTreeMap::new();
    for file in files {
        let text = read(&file);
        assert!(!text.contains('"'), "the stand-in reads no quoted CSV");
        let mut lines = text.lines();
        let header: Vec<&str> = lines.next().expect("a header").split(',').collect();
        for line in lines {
            let cells: Vec<&str> = line.split(',').collect();
            assert_eq!(cells.len(), header.len(), "{line}");
            let data: Map<String, Value> = header
                .iter()
                .zip(&cells)
                .map(|(h, c)| (h.to_string(), json!(c)))
                .collect();
            let item = data[key].as_str().unwrap().to_string();
            let row_id = am_store::new_id();
            store
                .writer()
                .apply_row_import(
                    actor.clone(),
                    RowImport {
                        table_id: table.to_string(),
                        row_id: row_id.parse().unwrap(),
                        data_json: Value::Object(data).to_string(),
                    },
                )
                .unwrap();
            assert!(ids.insert(item, row_id).is_none(), "one row per {key}");
        }
    }
    ids
}

/// The golden scripts with the chain's own turns (`chain/scripts/`) before
/// them; a tool call there names a row by its key, replaced by its row id.
fn chain_scripts(g: &Golden, rows: &BTreeMap<String, String>) -> BTreeMap<String, Script> {
    let mut out = g.scripts.clone();
    let dir = chain_home().join("scripts");
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let seat = path.file_stem().unwrap().to_string_lossy().into_owned();
        let mut script: Script = serde_json::from_str(&read(&path))
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for call in script.turns.iter_mut().flat_map(|t| &mut t.tool_calls) {
            let item = call.arguments["row_id"].as_str().expect("a row's key");
            call.arguments["row_id"] = json!(rows[item]);
        }
        let seat = out.entry(seat).or_insert(Script { turns: vec![] });
        seat.turns.splice(0..0, script.turns);
    }
    out
}

// ------------------------------------------------------------------ the caps

/// The run caps the product applied, by run id: every cap seen, micro-units.
type Caps = Arc<Mutex<BTreeMap<String, BTreeSet<i64>>>>;

/// Passes each call on, after reading the caps of the runs in flight as
/// `agentic status` and the budgets route read them.
struct CapProbe {
    inner: Arc<dyn LlmProvider>,
    root: PathBuf,
    db: PathBuf,
    clock: Arc<FakeClock>,
    caps: Caps,
}

impl LlmProvider for CapProbe {
    fn reports_off_this_mac(&self, model: &str) -> bool {
        self.inner.reports_off_this_mac(model)
    }
    fn account_id(&self) -> String {
        self.inner.account_id()
    }
    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.inner.capabilities(model)
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        self.inner.check_file_parts(request)
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let (budgets, currency, week, month) =
            am_app::budgets::project_budgets(&self.root, self.clock.now()).unwrap();
        let lines = Reader::open(&self.db)
            .unwrap()
            .budget_lines(&budgets, &currency, &week, &month)
            .unwrap();
        for line in lines.into_iter().filter(|l| l.scope == CapScope::Run) {
            let mut caps = self.caps.lock().unwrap();
            caps.entry(line.key).or_default().insert(line.cap_micro);
        }
        self.inner.stream(request, cancel, sink)
    }
}

// ------------------------------------------------------------------ the chain

struct Chain {
    cli: Cli,
    root: PathBuf,
    db: PathBuf,
    caps: Caps,
    gated: Ran,
    /// What the Owner was asked at the gate.
    reads: usize,
    /// Per seat: (turns served, turns scripted).
    counts: BTreeMap<String, (usize, usize)>,
    requests: usize,
}

/// Ticks until `done`, at most ten seconds.
async fn tick_until(l: &mut ScheduleLoop, db: &Path, what: &str, done: impl Fn() -> bool) {
    for _ in 0..1000 {
        schedule::tick(l).await;
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let j = support::journal(db);
    panic!(
        "{what} never came: {:#?}\n{:#?}\n{:#?}",
        j.runs, j.steps, j.items
    );
}

/// The whole chain on a copy of the sample, from the dropped files to the
/// golden flow's end; `extra` event triggers are added to the loop's config.
async fn run_chain(g: &Golden, extra: Vec<EventSpec>) -> Chain {
    let (update, _, last) = chain_ids();
    let sample = sample_json();
    let named = |k: &str| trigger::s(&sample["drop_source"][k]);
    let (source, table, key) = (named("id"), named("table"), named("key"));
    let cli = support::cli();
    let root = cli.copy_from(&g.sample_dir());
    cli.open_confirmed(&root);
    let db = cli.db(&root);
    let layout = cli.layout(&root).unwrap();

    let placed =
        am_app::sample_seed::seed_drop_files(&g.sample_dir(), &layout, &support::owner()).unwrap();
    assert_eq!(placed.copied.len(), 2, "{placed:?}");
    refused_load(&cli, &root, &source).await;
    assert!(support::rows_of(&db, &table).is_empty(), "nothing loaded");
    let rows = stand_in_load(&db, &layout.drop(&source), &table, &key, &source);

    let snapshot = load(g);
    let primaries: BTreeSet<(String, String)> = snapshot
        .workflows()
        .values()
        .flat_map(|w| seats_with_models(&snapshot, w).into_values())
        .collect();
    let factory = Factory::new(Router::new(&snapshot, &chain_scripts(g, &rows)), primaries);
    let clock = FakeClock::at(SUNDAY);
    let caps: Caps = Arc::default();
    let providers: Providers = {
        let (inner, root, db) = (factory.providers(), root.clone(), db.clone());
        let (clock, caps) = (clock.clone(), caps.clone());
        Arc::new(move |model: &ModelRef| {
            Ok(Arc::new(CapProbe {
                inner: inner(model)?,
                root: root.clone(),
                db: db.clone(),
                clock: clock.clone(),
                caps: caps.clone(),
            }) as Arc<dyn LlmProvider>)
        })
    };
    let store = Arc::new(Store::open(&db).unwrap());
    let driver = ServeDriver::holding(
        RunContext {
            places: cli.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: am_app::cli::fixed(providers.clone()),
            clock: clock.clone(),
            limits: am_engine::limits::ExecLimits::new(),
            raw_stream: None,
        },
        root.clone(),
        store.clone(),
        store.unsaved_stop(),
    );
    let mut l = ScheduleLoop::new(LoopParts {
        clock: clock.clone() as Arc<dyn Clock>,
        store: store.clone(),
        driver: driver.clone(),
        config: config_with(&root, extra),
        stop: None,
        project: root.clone(),
    });

    // The new triggers are paused until the person resumes them.
    schedule::tick(&mut l).await;
    let e = schedule::entry(&db, &update, 0);
    assert_eq!(e.state, "paused:owner", "{e:#?}");
    assert_eq!(e.next_fire.as_deref(), Some(FIRE_STORED), "{e:#?}");
    schedule::resume_trigger(&store, &e.id, SUNDAY);
    trigger::resume_all(&store, &db);
    schedule::tick(&mut l).await;
    assert!(support::journal(&db).runs.is_empty(), "not due on Sunday");

    clock.set(FIRE);
    let gate_key = gate_step(&flow_of(g, &snapshot)).id;
    tick_until(&mut l, &db, "the Owner's gate", || {
        open_review(&db, &gate_key).is_some() && driver.driving().is_empty()
    })
    .await;
    let fired = schedule::entry(&db, &update, 0).last_fired;
    assert_eq!(fired.as_deref(), Some(FIRE_STORED));

    let (gated, term, _) = answer_gate(&cli, &root, &gate_key, providers, FIRE)
        .await
        .expect("a Review waits at the gate step");
    tick_until(&mut l, &db, "the golden flow's end", || {
        schedule::runs_of(&db, &last)
            .iter()
            .all(|r| r.status == "succeeded")
    })
    .await;
    // Whatever the last completion starts would start in these.
    for _ in 0..5 {
        schedule::tick(&mut l).await;
    }
    assert!(driver.driving().is_empty());
    Chain {
        cli,
        root,
        db,
        caps,
        gated,
        reads: term.reads(),
        counts: factory.router.counts(),
        requests: factory.egress.requests().len(),
    }
}

/// The product's config source of `root`, with `extra` event triggers.
fn config_with(root: &Path, extra: Vec<EventSpec>) -> ConfigSource {
    let own = am_app::schedules::config_source(root.to_path_buf());
    if extra.is_empty() {
        return own;
    }
    Arc::new(move || match own() {
        ScheduleConfig::Triggers {
            schedules,
            mut events,
            max_chain_depth,
        } => {
            events.extend(extra.clone());
            ScheduleConfig::Triggers {
                schedules,
                events,
                max_chain_depth,
            }
        }
        other => panic!("the sample has event triggers: {other:?}"),
    })
}

// ------------------------------------------------------------------ rendering

/// The chain's runs, oldest first, and the table, as snapshot lines (no ids).
fn render(c: &Chain, table: &str) -> String {
    let j = support::journal(&c.db);
    let reader = Reader::open(&c.db).unwrap();
    let history: Vec<_> = support::rows_of(&c.db, table)
        .iter()
        .flat_map(|r| support::history_of(&c.db, table, &r.row_id))
        .collect();
    let mut out = Vec::new();
    for (n, run) in j.runs.iter().rev().enumerate() {
        let tag = format!("run {}", n + 1);
        let chain = chain_of(&c.db, &run.id);
        out.push(format!(
            "{tag}: workflow {}, origin {}, status {}",
            run.workflow,
            origin_of(&c.db, &run.id),
            run.status
        ));
        out.push(format!(
            "{tag}: chain depth {} limit {} taint {} of {}",
            chain.depth,
            chain.max_depth.map_or("-".into(), |m| m.to_string()),
            taint(chain.taint),
            chain.workflows.join(" > ")
        ));
        let caps = c.caps.lock().unwrap();
        let caps: Vec<String> = caps[&run.id].iter().map(|m| units(*m)).collect();
        let ledger = reader.ledger_for_run(&run.id).unwrap();
        let currencies: BTreeSet<_> = ledger.iter().filter_map(|l| l.currency.clone()).collect();
        let spent: i64 = ledger.iter().filter_map(|l| l.settled_micro_company).sum();
        out.push(format!(
            "{tag}: cap {} {}, spent {} in {} calls, breaches {}",
            Vec::from_iter(currencies).join(" "),
            caps.join(" "),
            units(spent),
            ledger.len(),
            reader.budget_breaches(&run.id).unwrap().len()
        ));
        let mut steps = reader.steps(&run.id).unwrap();
        steps.sort_by_key(|s| (s.seq, s.attempt, s.branch_key.clone()));
        for s in &steps {
            let used: Vec<String> = j
                .tool_calls_of(&s.id)
                .iter()
                .map(|t| format!("{} {}", t.tool, t.status))
                .collect();
            let written: Vec<_> = history
                .iter()
                .filter(|h| h.step_run_id.as_deref() == Some(s.id.as_str()))
                .collect();
            out.push(format!(
                "{tag}: step {} attempt {} branch {} {} taint {}, offered [{}], used [{}], rows {} tainted {}",
                s.step_key,
                s.attempt,
                s.branch_key.as_deref().unwrap_or("-"),
                s.status,
                taint(s.taint),
                offered_tools(&c.db, &s.id).join(", "),
                used.join(", "),
                written.len(),
                written.iter().filter(|h| h.taint.is_tainted()).count()
            ));
        }
        let items = reader.inbox_items(&run.id).unwrap();
        if items.is_empty() {
            out.push(format!("{tag}: item (none)"));
        }
        for i in items {
            let step = steps.iter().find(|s| Some(&s.id) == i.step_run_id.as_ref());
            out.push(format!(
                "{tag}: item {} {} step {} taint {}",
                i.kind.as_str(),
                i.status,
                step.map_or("-", |s| s.step_key.as_str()),
                taint(i.taint)
            ));
        }
    }
    let rows = support::rows_of(&c.db, table);
    let mut by_status: BTreeMap<String, usize> = BTreeMap::new();
    for r in &rows {
        let data: Value = serde_json::from_str(&r.data).unwrap();
        *by_status.entry(trigger::s(&data["status"])).or_default() += 1;
    }
    let by_status: Vec<String> = by_status.iter().map(|(s, n)| format!("{s} {n}")).collect();
    out.push(format!(
        "table {table}: rows {}, tainted {}, {}",
        rows.len(),
        rows.iter().filter(|r| r.taint.is_tainted()).count(),
        by_status.join(", ")
    ));
    out.join("\n") + "\n"
}

fn table_id() -> String {
    trigger::s(&sample_json()["drop_source"]["table"])
}

// ------------------------------------------------------------------ the tests

/// Ticket verify, first clause: the scheduled fire, the drop-folder input
/// (through the stand-in), the trigger chain with its depths and one chain
/// id, each run's cap and the Owner's answered gate, as the hand-written
/// snapshot holds them; no request left the fakes, every scripted turn was
/// served, and no run beside the three exists.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn golden_chain() {
    let g = chain_golden();

    let c = run_chain(&g, vec![]).await;

    assert_snapshot_as(
        "golden_chain.actual.txt",
        &g.expected,
        &render(&c, &table_id()),
    );
    assert_eq!(c.gated.code, 0, "{}", c.gated.all());
    assert_eq!(c.reads, 2, "the decision and the tainted item's id");
    assert_eq!(c.requests, 0, "no request reached the tripwire");
    for (seat, (served, total)) in &c.counts {
        assert_eq!(served, total, "every scripted turn of `{seat}` is served");
    }
    let j = support::journal(&c.db);
    let chains: Vec<_> = j
        .runs
        .iter()
        .rev()
        .map(|r| chain_of(&c.db, &r.id))
        .collect();
    assert_eq!(chains.len(), 3, "{:#?}", j.runs);
    assert!(chains.iter().all(|x| x.chain_id == chains[0].chain_id));
    for pair in chains.windows(2) {
        assert_eq!(pair[1].parent_run.as_ref(), Some(&pair[0].run_id));
    }
    assert_eq!(
        schedule::created_by(&c.db, &chains[0].run_id),
        schedule::scheduler_json()
    );
    assert!(j.entries("trigger.refused").is_empty());
}

/// The overlay's one event trigger that the sample does not have: its
/// workflow, its index in the `triggers:` list and its `on`.
fn overlay_event(root: &Path) -> EventSpec {
    let dir = am_testkit::fixture("overlays/sample-loop/workflows");
    let files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1, "one changed workflow: {files:?}");
    let workflow = files[0].file_stem().unwrap().to_string_lossy().into_owned();
    let text = read(&files[0]);
    let triggers: Vec<&str> = text
        .lines()
        .skip_while(|l| *l != "triggers:")
        .skip(1)
        .take_while(|l| l.starts_with(' '))
        .collect();
    let at = triggers
        .iter()
        .filter(|l| l.starts_with("  - "))
        .position(|l| l.trim() == "- event:")
        .expect("an event trigger");
    let on = triggers
        .iter()
        .find_map(|l| l.trim().strip_prefix("on: "))
        .expect("its `on`");
    let own = read(&root.join(format!("workflows/{workflow}.yaml")));
    assert!(!own.contains(on), "the sample itself has no such trigger");
    EventSpec {
        index: u32::try_from(at).unwrap(),
        ..trigger::event(&workflow, on)
    }
}

/// Ticket verify, second clause: `agentic validate` refuses the overlay for
/// its cycle; with validation passed by, the golden flow's completion is
/// refused in the writer, with one Failure item naming the chain, one audit
/// entry and no fourth run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_loop_variant_ends_with_one_failure_and_no_extra_run() {
    let g = chain_golden();
    let (update, follow, last) = chain_ids();
    let closing = overlay_event(&g.sample_dir());
    assert_eq!(closing.workflow, update);
    assert_eq!(closing.on, trigger::completed(&last));

    let cli = support::cli();
    let looped = cli.copy_from(&g.sample_dir());
    support::copy_files(&am_testkit::fixture("overlays/sample-loop"), &looped);
    let refused = validate(&[
        "--template".to_string(),
        looped.to_string_lossy().into_owned(),
    ]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(refused.all().contains("cycle"), "{}", refused.all());

    let c = run_chain(&g, vec![closing]).await;

    assert_eq!(c.gated.code, 0, "{}", c.gated.all());
    let j = support::journal(&c.db);
    let mut lines: Vec<String> = j
        .runs
        .iter()
        .rev()
        .map(|r| format!("run of {} {}", r.workflow, r.status))
        .collect();
    let failures: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == am_domain::InboxKind::Failure)
        .collect();
    for i in &failures {
        let run = j.runs.iter().find(|r| r.id == i.run_id).unwrap();
        lines.push(format!(
            "item failure {} on the run of {} taint {}: {}",
            i.status,
            run.workflow,
            taint(i.taint),
            i.title
        ));
    }
    let entries = j.entries("trigger.refused");
    for e in &entries {
        lines.push(format!("refused {}", trigger::s(&e["args"]["reason"])));
    }
    let actual: String = lines
        .iter()
        .map(|l| format!("variant loop: {l}\n"))
        .collect();
    assert_snapshot_as(
        "golden_chain_loop.actual.txt",
        &expected_variant(&g, "loop"),
        &actual,
    );
    let words = failures[0].body.words();
    let hops = [&update, &follow, &last, &update].map(|w| format!("`{w}`"));
    assert!(words.contains(&hops.join(" → ")), "{words}");
    let trigger = schedule::schedule_entries(&c.db)
        .into_iter()
        .find(|e| e.workflow == update && e.event.is_some())
        .unwrap();
    assert_eq!(entries[0]["target"], trigger.id.as_str());
    // The project itself was never changed: it still validates.
    let own = validate(&[c.root.to_string_lossy().into_owned()]);
    assert_eq!(own.code, 0, "{}", own.all());
    drop(c.cli);
}
