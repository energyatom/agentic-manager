//! The golden rig (epic 3 story 13, after story 3.24; AD-23, AD-33): the
//! sample company's R1 flow (`report_flow` in sample.json), as the reference sample holds it, run to
//! its end through the shipped commands, in process, on scripted fakes.
//!
//! One pass ([`pass`]) has two stages, each on its own stream copy of the
//! sample under its own temporary HOME:
//!
//! 1. `agentic validate --template` on a copy never opened;
//! 2. `agentic run` of the real flow (the flow `fixtures/templates/
//!    sample.json` names) on one FakeLlm script per seat behind a
//!    [`Router`]: it runs until the Owner's `gate: review` step waits for a
//!    person; then a scripted `agentic gate <item>` answers that Review on a
//!    FakeTerminal, and the run goes on to its end.
//!
//! Its journal, the offered tools of each attempt, the documents, the
//! ledger per seat (each branch's own), the Inbox and the lineage of the
//! last version of the reviewed document render as tagged text lines
//! ([`render_journal`], [`render_lineage`]), normalised ([`normalise`]) and
//! compared with the hand-written `fixtures/golden/<flow>/snapshot.txt`
//! ([`compare`], [`assert_snapshot`]); the test never writes a fixture.
//! The three variants render compact lines ([`compact`]) compared with the
//! snapshot's `variant <name>` sections.
//!
//! Every sample id (the sample's folder, the flow, its steps and seats) is
//! read from `fixtures/templates/sample.json`, the loaded config and
//! `fixtures/golden/<flow>/`; this folder spells none (AD-23, [`spelled_ids`]).
//!
//! No model; no network and no keychain, structurally: the only providers
//! are the router and a tripwire on an empty `FakeEgress` ([`Factory`]),
//! and `RunContext` and `GateContext` are built field by field
//! ([`run_flow`], [`gate_flow`]), so a secret port added to either later
//! fails to compile here (register DR-173).
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use am_app::cli::{GateContext, RunContext};
use am_config::{ConfigSnapshot, LoadOptions, ModelRef, Step, Workflow};
use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EventSink, LlmProvider, ModelCapabilities,
    Part, ProviderError, Role,
};
use am_providers::OpenAiCompatProvider;
use am_testkit::{FakeClock, FakeEgress, FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::support::{self, Cli, Providers, Ran};

/// The account id of the tripwire provider.
pub const TRIPWIRE: &str = "golden-tripwire";
/// A loopback endpoint nothing listens on; the tripwire's egress has no
/// route for it anyway, so a request is recorded and refused.
pub const TRIPWIRE_URL: &str = "http://127.0.0.1:1/v1";
/// What a planted change appends.
pub const PLANTED: &str = " (planted)";
/// The name of the actual snapshot under `CARGO_TARGET_TMPDIR`.
pub const ACTUAL: &str = "golden_so_far.actual.txt";
/// The tools golden and golden-local offer the model (plan, Boundaries).
pub const OFFERABLE: [&str; 2] = ["table_write", "write_document"];

// ------------------------------------------------------------------ fixtures

/// `fixtures/golden/<flow>/`, named after the flow it runs.
pub fn home() -> PathBuf {
    am_testkit::fixture("golden").join(flow_id())
}

/// The flow the golden run runs (`report_flow.workflow` in `sample.json`);
/// its fixtures folder is named after it.
pub fn flow_id() -> String {
    let sample: serde_json::Value =
        serde_json::from_str(&read(&am_testkit::fixture("templates/sample.json"))).unwrap();
    sample["report_flow"]["workflow"]
        .as_str()
        .expect("sample.json: `report_flow.workflow`")
        .to_string()
}

/// `golden.json`: what the run is, and the FakeClock instant of every
/// command (RFC 3339).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub about: String,
    pub clock: String,
}

/// One seat's script (`scripts/<seat>.json`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    pub turns: Vec<Turn>,
}

/// One scripted turn: the step it is for (its snapshot line goes under
/// that step), its text, its usage and its tool calls.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    pub step: String,
    pub text: String,
    pub usage: [u64; 2],
    #[serde(default)]
    pub tool_calls: Vec<ScriptedCall>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptedCall {
    pub name: String,
    pub arguments: serde_json::Value,
}

/// Everything the golden run reads from `fixtures/`.
#[derive(Debug, Clone)]
pub struct Golden {
    /// The sample's folder under `templates/samples/`.
    pub sample: String,
    /// The real flow's id (`report_flow.workflow` in `sample.json`).
    pub workflow: String,
    pub settings: Settings,
    /// By seat id (the file stem).
    pub scripts: BTreeMap<String, Script>,
    /// The expected snapshot.
    pub expected: String,
}

pub fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

/// The golden fixtures, each refusing a key it does not know.
pub fn golden() -> Golden {
    let sample: serde_json::Value =
        serde_json::from_str(&read(&am_testkit::fixture("templates/sample.json"))).unwrap();
    let name = sample["sample"].as_str().expect("sample.json: `sample`");
    let workflow = sample["report_flow"]["workflow"]
        .as_str()
        .expect("sample.json: `report_flow.workflow`");
    let settings: Settings = serde_json::from_str(&read(&home().join("golden.json")))
        .unwrap_or_else(|e| panic!("fixtures/golden/<flow>/golden.json: {e}"));
    let mut scripts = BTreeMap::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(home().join("scripts"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let seat = path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("a script named after its seat")
            .to_string();
        assert_eq!(
            path.extension().and_then(|e| e.to_str()),
            Some("json"),
            "{} is not a seat's JSON script",
            path.display()
        );
        let script: Script = serde_json::from_str(&read(&path))
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        scripts.insert(seat, script);
    }
    Golden {
        sample: name.to_string(),
        workflow: workflow.to_string(),
        settings,
        scripts,
        expected: read(&home().join("snapshot.txt")),
    }
}

impl Golden {
    /// The sample's template folder (read only: every open is of a copy).
    pub fn sample_dir(&self) -> PathBuf {
        am_testkit::repo_root()
            .join("templates/samples")
            .join(&self.sample)
    }

    /// The flow's file, relative to a project.
    pub fn flow_file(&self) -> String {
        format!("workflows/{}.yaml", self.workflow)
    }

    pub fn clock(&self) -> &str {
        &self.settings.clock
    }
}

// ------------------------------------------------------------------ the sample's files

/// Every file under `dir`, by its path relative to `dir`, with the sha256
/// of its bytes.
pub fn hashes(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let rel = path
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                let bytes = std::fs::read(&path).unwrap();
                out.insert(rel, hex::encode(Sha256::digest(&bytes)));
            }
        }
    }
    out
}

// ------------------------------------------------------------------ config

/// The snapshot of a temporary copy of the sample, loaded through
/// am-config in template mode.
pub fn load(g: &Golden) -> ConfigSnapshot {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join(&g.sample);
    support::copy_files(&g.sample_dir(), &root);
    let loaded = am_config::load_in(&root, LoadOptions::template(&root)).unwrap();
    loaded
        .snapshot
        .unwrap_or_else(|| panic!("the sample does not load: {:#?}", loaded.findings))
}

/// The flow `g.workflow` of `snapshot`.
pub fn flow_of(g: &Golden, snapshot: &ConfigSnapshot) -> Workflow {
    snapshot
        .workflows()
        .get(&g.workflow)
        .cloned()
        .unwrap_or_else(|| panic!("the sample has no flow `{}`", g.workflow))
}

/// The flow's seats (each step's `seat:` and a fan-out's `seats:`).
pub fn flow_seats(flow: &Workflow) -> BTreeSet<String> {
    let mut seats = BTreeSet::new();
    for step in &flow.steps {
        seats.extend(step.seat.clone());
        seats.extend(step.seats.iter().cloned());
    }
    seats
}

/// The flow's seats that have a model, and their primary models.
pub fn seats_with_models(
    snapshot: &ConfigSnapshot,
    flow: &Workflow,
) -> BTreeMap<String, (String, String)> {
    flow_seats(flow)
        .into_iter()
        .filter_map(|id| {
            let model = snapshot.seats().get(&id)?.model.clone()?;
            Some((id, (model.account, model.model)))
        })
        .collect()
}

/// The flow's one person's gate step (`gate: review`).
pub fn gate_step(flow: &Workflow) -> Step {
    let gates: Vec<&Step> = flow.steps.iter().filter(|s| s.gate.is_some()).collect();
    assert_eq!(gates.len(), 1, "the flow has one gate step: {gates:#?}");
    gates[0].clone()
}

/// The step whose hand-off carries a `review:`, and that review's step key
/// (`<step>.review`, run on the reviewer's seat).
pub fn reviewed_step(flow: &Workflow) -> (Step, String) {
    let reviewed: Vec<&Step> = flow
        .steps
        .iter()
        .filter(|s| s.handoff.as_ref().is_some_and(|h| h.review.is_some()))
        .collect();
    assert_eq!(reviewed.len(), 1, "one reviewed hand-off: {reviewed:#?}");
    (reviewed[0].clone(), format!("{}.review", reviewed[0].id))
}

/// The flow's fan-out step (`seats:`).
pub fn fan_out_step(flow: &Workflow) -> Step {
    flow.steps
        .iter()
        .find(|s| !s.seats.is_empty())
        .cloned()
        .expect("the flow fans out")
}

/// The documents the flow's steps declare, in flow order.
pub fn flow_documents(flow: &Workflow) -> Vec<String> {
    let mut out = Vec::new();
    for step in &flow.steps {
        if let Some(d) = &step.document
            && !out.contains(d)
        {
            out.push(d.clone());
        }
    }
    out
}

// ------------------------------------------------------------------ providers

/// One served turn, as the router recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    pub seat: String,
    /// 1-based.
    pub turn: usize,
    /// The turn's `step` tag in its script.
    pub step: String,
    /// The names of the tools the request offered.
    pub offered: Vec<String>,
    /// One line per part of the request the model was sent
    /// ([`request_lines`]), so a wrong or empty hand-on shows.
    pub request: Vec<String>,
}

struct SeatScript {
    seat: String,
    instructions: String,
    turns: Vec<Turn>,
    llm: FakeLlm,
    next: Mutex<usize>,
}

/// The seat router: it serves each request from the script of the one seat
/// whose instructions are a system part of it, and refuses in words naming
/// the seats when none or several match, or when the seat's script is
/// exhausted (the failed-branch variant empties one branch seat's script).
pub struct Router {
    seats: Vec<SeatScript>,
    served: Mutex<Vec<Served>>,
    /// The `EmptyHandOn` plant: record every hand-on's text as empty, as if
    /// the engine had handed the step nothing.
    blank_hand_ons: bool,
}

impl Router {
    pub fn new(snapshot: &ConfigSnapshot, scripts: &BTreeMap<String, Script>) -> Arc<Router> {
        Router::recording(snapshot, scripts, false)
    }

    /// [`Router::new`], recording every hand-on as empty when
    /// `blank_hand_ons` (a plant: the requests themselves are unchanged).
    pub fn recording(
        snapshot: &ConfigSnapshot,
        scripts: &BTreeMap<String, Script>,
        blank_hand_ons: bool,
    ) -> Arc<Router> {
        let seats = scripts
            .iter()
            .map(|(seat, script)| {
                let instructions = snapshot
                    .seats()
                    .get(seat)
                    .unwrap_or_else(|| {
                        panic!("a script names the seat `{seat}`, which the sample does not have")
                    })
                    .instructions
                    .clone();
                let turns: Vec<ScriptedTurn> = script.turns.iter().map(scripted).collect();
                SeatScript {
                    seat: seat.clone(),
                    instructions,
                    turns: script.turns.clone(),
                    llm: FakeLlm::new(turns),
                    next: Mutex::new(0),
                }
            })
            .collect();
        Arc::new(Router {
            seats,
            served: Mutex::new(Vec::new()),
            blank_hand_ons,
        })
    }

    pub fn served(&self) -> Vec<Served> {
        self.served.lock().unwrap().clone()
    }

    /// Per seat: (turns served, turns scripted).
    pub fn counts(&self) -> BTreeMap<String, (usize, usize)> {
        self.seats
            .iter()
            .map(|s| (s.seat.clone(), (*s.next.lock().unwrap(), s.turns.len())))
            .collect()
    }
}

/// One line per part of `request`: each system part, then each message's
/// parts, with the part's kind, its label, its length and its fingerprint
/// ([`fingerprint`] of its text with ids and times normalised). Every kind
/// of part is matched by name, so a new kind fails to compile here until
/// it is shown.
pub fn request_lines(request: &ChatRequest, blank_hand_ons: bool) -> Vec<String> {
    let line = |at: String, kind: &str, label: Option<&str>, text: &str| {
        let label = label.map(|l| format!(" `{l}`")).unwrap_or_default();
        format!(
            "{at} {kind}{label} bytes {} sha256 {}",
            text.len(),
            fingerprint(&normalise(text, &[]))
        )
    };
    let mut out: Vec<String> = request
        .system
        .iter()
        .enumerate()
        .map(|(i, part)| {
            line(
                format!("system {}", i + 1),
                "instruction",
                None,
                part.text(),
            )
        })
        .collect();
    for (m, message) in request.messages.iter().enumerate() {
        let role = match message.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        for (p, part) in message.parts.iter().enumerate() {
            let at = format!("{role} {}.{}", m + 1, p + 1);
            out.push(match part {
                Part::Instruction(i) => line(at, "instruction", None, i.text()),
                Part::Trusted(t) => {
                    let text = if blank_hand_ons { "" } else { t.text() };
                    line(at, "trusted", Some(t.label()), text)
                }
                // A produced input fenced because its producer was tainted,
                // or a document hand-off (AD-10), is a hand-on too.
                Part::Untrusted(d)
                    if blank_hand_ons
                        && ["step:", "branch:", "handoff:"]
                            .iter()
                            .any(|p| d.label().starts_with(p)) =>
                {
                    line(at, "untrusted", Some(d.label()), "")
                }
                Part::Untrusted(d) => line(at, "untrusted", Some(d.label()), &untrusted_text(d)),
                Part::AssistantText(text) => line(at, "assistant", None, text),
                Part::ToolCall(c) => line(at, "tool_call", Some(&c.name), &c.arguments_json),
                Part::ToolResult { call_id, content } => {
                    line(at, "tool_result", Some(call_id), &untrusted_text(content))
                }
                Part::EngineResult { call_id, result } => {
                    line(at, "engine_result", Some(call_id), result.text())
                }
            });
        }
    }
    out
}

/// An untrusted part's text, or a file part's name.
fn untrusted_text(data: &am_domain::UntrustedData) -> String {
    match data.content() {
        am_domain::UntrustedContent::Text(t) => t.clone(),
        am_domain::UntrustedContent::File(f) => f.name.clone(),
    }
}

fn scripted(turn: &Turn) -> ScriptedTurn {
    let mut out = ScriptedTurn::text(turn.text.clone()).usage(turn.usage[0], turn.usage[1]);
    for call in &turn.tool_calls {
        out = out.tool_call(&call.name, &call.arguments.to_string());
    }
    out
}

fn refuse(words: String) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
    Box::pin(async move { Err(ProviderError::Protocol(words)) })
}

impl LlmProvider for Router {
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        false
    }
    fn account_id(&self) -> String {
        "golden-router".into()
    }
    fn capabilities(&self, _model: &str) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    fn check_file_parts(&self, _request: &ChatRequest) -> Result<(), ProviderError> {
        Ok(())
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let matching: Vec<&SeatScript> = self
            .seats
            .iter()
            .filter(|s| request.system.iter().any(|i| i.text() == s.instructions))
            .collect();
        let seat = match matching.as_slice() {
            [one] => *one,
            [] => {
                return refuse(
                    "the golden router has no scripted seat whose instructions are a system part of this request".into(),
                );
            }
            many => {
                let names: Vec<&str> = many.iter().map(|s| s.seat.as_str()).collect();
                return refuse(format!(
                    "the golden router matched the seats {} to one request; a request is served from one seat's script",
                    names.join(", ")
                ));
            }
        };
        let n = {
            let mut next = seat.next.lock().unwrap();
            if *next >= seat.turns.len() {
                return refuse(format!(
                    "the script of the seat `{}` is exhausted after {} turns",
                    seat.seat,
                    seat.turns.len()
                ));
            }
            *next += 1;
            *next
        };
        self.served.lock().unwrap().push(Served {
            seat: seat.seat.clone(),
            turn: n,
            step: seat.turns[n - 1].step.clone(),
            offered: request.tools.iter().map(|t| t.name.clone()).collect(),
            request: request_lines(&request, self.blank_hand_ons),
        });
        seat.llm.stream(request, cancel, sink)
    }
}

/// The golden provider factory: the flow's seats' primary models get the
/// router; any other model the tripwire, an OpenAI-compatible provider
/// with no `AuthRef` on an empty `FakeEgress`, which records any request
/// it is asked to send.
pub struct Factory {
    pub router: Arc<Router>,
    pub egress: Arc<FakeEgress>,
    pub primaries: BTreeSet<(String, String)>,
    asked: Mutex<Vec<(String, String)>>,
}

impl Factory {
    pub fn new(router: Arc<Router>, primaries: BTreeSet<(String, String)>) -> Arc<Factory> {
        Arc::new(Factory {
            router,
            egress: FakeEgress::new(),
            primaries,
            asked: Mutex::new(Vec::new()),
        })
    }

    /// Every model the factory was asked for, in order.
    pub fn asked(&self) -> Vec<(String, String)> {
        self.asked.lock().unwrap().clone()
    }

    /// The tripwire (also used by the test that proves it records).
    pub fn tripwire(&self) -> Arc<dyn LlmProvider> {
        Arc::new(OpenAiCompatProvider::new(
            self.egress.clone(),
            TRIPWIRE,
            TRIPWIRE_URL,
        ))
    }

    /// The factory as `RunContext.providers`.
    pub fn providers(self: &Arc<Self>) -> Providers {
        let factory = self.clone();
        Arc::new(move |model: &ModelRef| {
            let key = (model.account.clone(), model.model.clone());
            factory.asked.lock().unwrap().push(key.clone());
            if factory.primaries.contains(&key) {
                Ok(factory.router.clone() as Arc<dyn LlmProvider>)
            } else {
                Ok(factory.tripwire())
            }
        })
    }
}

// ------------------------------------------------------------------ the commands

fn ran(code: i32, out: Vec<u8>, err: Vec<u8>) -> Ran {
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

/// `agentic validate <args…>`.
pub fn validate(args: &[String]) -> Ran {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::validate(args, &mut out, &mut err);
    ran(code, out, err)
}

fn project_args(root: &Path) -> Vec<String> {
    vec!["--project".to_string(), root.to_string_lossy().into_owned()]
}

/// `agentic run <workflow> --project <root>` on an interactive terminal,
/// with `providers` and a FakeClock at `clock`. The context is built field
/// by field with no `..`: a port added to `RunContext` (a secret store,
/// register DR-173) fails to compile here until the golden run fakes it.
pub async fn run_flow(
    cli: &Cli,
    root: &Path,
    workflow: &str,
    providers: Providers,
    clock: &str,
) -> Ran {
    // Story 4.18a: a copy never opened on this Mac is confirmed by the
    // owner first (a first load is held until a person confirms it).
    if cli.layout(root).is_none() && am_config::load(root).is_ok_and(|l| l.snapshot.is_some()) {
        cli.open_confirmed(root);
    }
    let mut argv = vec![workflow.to_string()];
    argv.extend(project_args(root));
    let ctx = RunContext {
        places: cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(providers),
        clock: FakeClock::at(clock),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::run(&argv, ctx, &mut out, &mut err).await;
    ran(code, out, err)
}

/// `agentic gate <item> --project <root>` on an interactive FakeTerminal on
/// which the owner types `lines`, with `providers` for the run it frees;
/// built field by field, as [`run_flow`]'s context.
pub async fn gate_flow(
    cli: &Cli,
    root: &Path,
    item: &str,
    lines: &[String],
    providers: Providers,
    clock: &str,
) -> (Ran, FakeTerminal) {
    let mut argv = vec![item.to_string()];
    argv.extend(project_args(root));
    let term = FakeTerminal::new();
    for line in lines {
        term.line(line);
    }
    let ctx = GateContext {
        places: cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term.clone()),
        providers: am_app::cli::fixed(providers),
        clock: FakeClock::at(clock),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::gate(&argv, ctx, &mut out, &mut err).await;
    (ran(code, out, err), term)
}

/// `agentic lineage <id> --project <root> --format json`.
pub fn lineage_json(cli: &Cli, root: &Path, id: &str) -> Ran {
    let mut argv = vec![id.to_string()];
    argv.extend(project_args(root));
    argv.extend(["--format".to_string(), "json".to_string()]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::lineage(&argv, &cli.places, &mut out, &mut err);
    ran(code, out, err)
}

/// The open Review item that waits at the flow's gate step, in `db`.
pub fn open_review(db: &Path, gate_key: &str) -> Option<am_store::InboxItemRow> {
    let j = support::journal(db);
    j.items.into_iter().find(|i| {
        i.status == "open"
            && i.kind.as_str() == "review"
            && j.steps
                .iter()
                .any(|s| Some(s.id.as_str()) == i.step_run_id.as_deref() && s.step_key == gate_key)
    })
}

/// The Owner answers the gate's Review: `agentic gate <item>`, typing `a`
/// and, for a tainted Review, the item's id back (owner condition 2).
/// `None` when no Review waits at the gate step.
pub async fn answer_gate(
    cli: &Cli,
    root: &Path,
    gate_key: &str,
    providers: Providers,
    clock: &str,
) -> Option<(Ran, FakeTerminal, am_store::InboxItemRow)> {
    let db = cli.layout(root)?.state_db();
    if !db.exists() {
        return None;
    }
    let item = open_review(&db, gate_key)?;
    let lines = vec!["a".to_string(), item.id.clone()];
    let (gated, term) = gate_flow(cli, root, &item.id, &lines, providers, clock).await;
    Some((gated, term, item))
}

// ------------------------------------------------------------------ the journal's extras

/// The tools ToolGate offered the attempt `step_run_id`, as journaled.
pub fn offered_tools(db: &Path, step_run_id: &str) -> Vec<String> {
    am_store::Reader::open(db)
        .unwrap()
        .offered_tools(step_run_id)
        .unwrap()
}

// ------------------------------------------------------------------ a pass

/// A change planted for one pass, in memory or in a temporary copy only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plant {
    None,
    /// The first turn of the seat of the flow's first step gets other text.
    ScriptText,
    /// The installed copy's first step gets a suffix on its instruction.
    FirstStep,
    /// The router records every hand-on as empty, as if the engine had
    /// handed the next step nothing.
    EmptyHandOn,
}

/// One pass: its normalised snapshot and what the tests check besides.
pub struct Pass {
    pub snapshot: String,
    /// `agentic run`'s exit code.
    pub code: i32,
    /// `agentic gate`'s, `None` when no Review waited at the gate.
    pub gate_code: Option<i32>,
    pub gate_term: Option<FakeTerminal>,
    /// Every model the factory was asked for.
    pub asked: Vec<(String, String)>,
    /// The flow's seats' primary models.
    pub primaries: BTreeSet<(String, String)>,
    /// The requests the tripwire's egress recorded.
    pub requests: usize,
    /// Per seat: (turns served, turns scripted).
    pub counts: BTreeMap<String, (usize, usize)>,
    /// What the router served, in order.
    pub served: Vec<Served>,
    /// The flow's first step.
    pub first_step: String,
    /// The run's project and HOME (kept for the structural tests).
    pub cli: Cli,
    pub root: PathBuf,
    /// The lineage command's JSON (`None` when it failed).
    pub lineage: Option<serde_json::Value>,
}

impl Pass {
    pub fn db(&self) -> PathBuf {
        self.cli.db(&self.root)
    }

    pub fn journal(&self) -> support::Journal {
        support::journal(&self.db())
    }
}

/// `text` with `suffix` appended to the first step's `instruction:` line.
pub fn suffixed_first_instruction(text: &str, suffix: &str) -> String {
    let mut out = String::new();
    let mut in_steps = false;
    let mut done = false;
    for line in text.split_inclusive('\n') {
        if line.starts_with("steps:") {
            in_steps = true;
        }
        if in_steps && !done && line.trim_start().starts_with("instruction:") {
            out.push_str(line.trim_end_matches('\n'));
            out.push_str(suffix);
            out.push('\n');
            done = true;
        } else {
            out.push_str(line);
        }
    }
    assert!(done, "the flow's first step has an instruction line");
    out
}

/// The version id of the last version of `document` in `db`.
pub fn last_version(db: &Path, document: &str) -> Option<String> {
    let reader = am_store::Reader::open(db).unwrap();
    reader
        .document_versions(document)
        .unwrap()
        .into_iter()
        .last()
        .map(|v| v.id)
}

/// One full pass with `plant`: validate, then the real flow to its end.
pub async fn pass(g: &Golden, plant: Plant) -> Pass {
    let snapshot = load(g);
    let real = flow_of(g, &snapshot);
    let seats = seats_with_models(&snapshot, &real);
    let primaries: BTreeSet<(String, String)> = seats.values().cloned().collect();
    let gate_key = gate_step(&real).id;
    let (reviewed, _) = reviewed_step(&real);
    let first_step = real.steps[0].id.clone();

    // Stage 1: validate a copy never opened.
    let cli0 = support::cli();
    let root0 = cli0.copy_from(&g.sample_dir());
    let validated = validate(&[
        "--template".to_string(),
        root0.to_string_lossy().into_owned(),
    ]);

    // Stage 2: the real flow, from a copy of the sample.
    let cli = support::cli();
    let root = cli.copy_from(&g.sample_dir());
    if plant == Plant::FirstStep {
        let file = root.join(g.flow_file());
        std::fs::write(&file, suffixed_first_instruction(&read(&file), PLANTED)).unwrap();
    }
    let mut scripts = g.scripts.clone();
    if plant == Plant::ScriptText {
        let seat = real.steps[0]
            .seat
            .clone()
            .expect("the flow's first step has a seat");
        let script = scripts
            .get_mut(&seat)
            .unwrap_or_else(|| panic!("no script for the seat `{seat}`"));
        script.turns[0].text.push_str(PLANTED);
    }
    let router = Router::recording(&snapshot, &scripts, plant == Plant::EmptyHandOn);
    let factory = Factory::new(router.clone(), primaries.clone());
    let started = run_flow(&cli, &root, &g.workflow, factory.providers(), g.clock()).await;
    let gated = answer_gate(&cli, &root, &gate_key, factory.providers(), g.clock()).await;

    let db = cli.layout(&root).map(|l| l.state_db());
    let mut lines = Vec::new();
    lines.extend(render_validate(&validated));
    lines.extend(render_run(&started, &factory.asked()));
    lines.extend(render_gate(gated.as_ref().map(|(r, _, _)| r)));
    let mut lineage = None;
    if let Some(db) = db.as_ref().filter(|db| db.exists()) {
        let journal = support::journal(db);
        let tables: Vec<String> = snapshot.tables().keys().cloned().collect();
        lines.extend(render_journal(
            &journal,
            db,
            &tables,
            &flow_documents(&real),
            &router,
        ));
        if let Some(document) = &reviewed.document
            && let Some(version) = last_version(db, document)
        {
            let shown = lineage_json(&cli, &root, &version);
            lines.extend(render_lineage(&shown));
            lineage = serde_json::from_str(&shown.out).ok();
        }
    }
    let raw = lines.join("\n") + "\n";
    Pass {
        snapshot: normalise(&raw, &[root0, root.clone()]),
        code: started.code,
        gate_code: gated.as_ref().map(|(r, _, _)| r.code),
        gate_term: gated.map(|(_, t, _)| t),
        asked: factory.asked(),
        primaries,
        requests: factory.egress.requests().len(),
        counts: router.counts(),
        served: router.served(),
        first_step,
        cli,
        root,
        lineage,
    }
}

// ------------------------------------------------------------------ rendering

pub fn taint(t: am_domain::Taint) -> u8 {
    u8::from(t.is_tainted())
}

/// The first 12 hex digits of the sha256 of a journaled part's text, so a
/// change that keeps its length still shows (`printf '%s' "<text>" |
/// shasum -a 256 | cut -c1-12`).
pub fn fingerprint(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))[..12].to_string()
}

fn one_line(text: &str) -> String {
    text.replace('\n', "\\n")
}

fn opt<T: ToString>(value: &Option<T>) -> String {
    value
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_else(|| "-".into())
}

/// Whether a stdout line is the open's (it names the database version and
/// a new project id): left out of the snapshot.
fn open_line(line: &str) -> bool {
    line.starts_with("agentic: project ")
}

pub fn render_validate(ran: &Ran) -> Vec<String> {
    let mut out = vec![format!("validate: exit {}", ran.code)];
    out.extend(ran.out.lines().map(|l| format!("validate: {l}")));
    out.extend(ran.err.lines().map(|l| format!("validate: err {l}")));
    out
}

/// `agentic run`'s exit code, the models the factory was asked for (with
/// counts) and what it printed.
pub fn render_run(ran: &Ran, asked: &[(String, String)]) -> Vec<String> {
    let mut out = vec![format!("run: exit {}", ran.code)];
    let mut counted: BTreeMap<&(String, String), usize> = BTreeMap::new();
    for model in asked {
        *counted.entry(model).or_default() += 1;
    }
    for ((account, model), n) in counted {
        out.push(format!("run: asked {account} {model} {n}"));
    }
    out.extend(
        ran.out
            .lines()
            .filter(|l| !open_line(l))
            .map(|l| format!("run: out {l}")),
    );
    out.extend(ran.err.lines().map(|l| format!("run: err {l}")));
    out
}

/// `agentic gate`'s exit code and what it printed.
pub fn render_gate(ran: Option<&Ran>) -> Vec<String> {
    let Some(ran) = ran else {
        return vec!["gate: no Review waits at the gate step".into()];
    };
    let mut out = vec![format!("gate: exit {}", ran.code)];
    out.extend(
        ran.out
            .lines()
            .filter(|l| !open_line(l))
            .map(|l| format!("gate: out {l}")),
    );
    out.extend(ran.err.lines().map(|l| format!("gate: err {l}")));
    out
}

/// The lineage of the last version of the reviewed document, one line per
/// node: its step, attempt, branch, seat, status, taint, models, tokens and
/// cost (so every seat of the chain is named with its model and cost).
pub fn render_lineage(ran: &Ran) -> Vec<String> {
    let mut out = vec![format!("lineage: exit {}", ran.code)];
    out.extend(ran.err.lines().map(|l| format!("lineage: err {l}")));
    let Ok(l) = serde_json::from_str::<serde_json::Value>(&ran.out) else {
        out.push(format!("lineage: not JSON: {}", one_line(&ran.out)));
        return out;
    };
    let s = |v: &serde_json::Value| -> String {
        match v {
            serde_json::Value::Null => "-".into(),
            serde_json::Value::String(t) => one_line(t),
            other => other.to_string(),
        }
    };
    out.push(format!(
        "lineage: target {} {}",
        s(&l["target"]["kind"]),
        s(&l["target"]["id"])
    ));
    for (n, node) in l["nodes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        let models: Vec<String> = node["models"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|m| {
                format!(
                    "{} {}{}{}",
                    s(&m["account"]),
                    s(&m["model"]),
                    if m["local"] == serde_json::Value::Bool(true) {
                        " local"
                    } else {
                        ""
                    },
                    if m["fallback"] == serde_json::Value::Bool(true) {
                        " fallback"
                    } else {
                        ""
                    }
                )
            })
            .collect();
        let tag = format!("lineage {}", n + 1);
        out.push(format!(
            "{tag}: step {} attempt {} branch {} seat {} department {} status {} taint {}",
            s(&node["stepKey"]),
            s(&node["attempt"]),
            s(&node["branch"]),
            s(&node["seat"]),
            s(&node["department"]),
            s(&node["status"]),
            s(&node["taint"]),
        ));
        out.push(format!(
            "{tag}: models [{}] tokens {}/{} cost USD {} company {} repairs {} review of {}",
            models.join(", "),
            s(&node["inputTokens"]),
            s(&node["outputTokens"]),
            s(&node["costMicroUsd"]),
            s(&node["costMicroCompany"]),
            s(&node["repairs"]),
            s(&node["reviewOf"]),
        ));
        if !node["version"].is_null() {
            let v = &node["version"];
            out.push(format!(
                "{tag}: version {} {} v{} review {} taint {} bytes {}",
                s(&v["id"]),
                s(&v["documentId"]),
                s(&v["version"]),
                s(&v["review"]),
                s(&v["taint"]),
                s(&v["bytes"]),
            ));
        }
        for i in node["inputs"].as_array().cloned().unwrap_or_default() {
            out.push(format!(
                "{tag}: input {} `{}` taint {} from {} delivery {}",
                s(&i["kind"]),
                s(&i["label"]),
                s(&i["taint"]),
                s(&i["from"]),
                s(&i["delivery"]),
            ));
        }
        for v in node["verdicts"].as_array().cloned().unwrap_or_default() {
            out.push(format!(
                "{tag}: verdict {} return {} by {} taint {} note {}",
                s(&v["verdict"]),
                s(&v["returnNo"]),
                s(&v["actor"]),
                s(&v["taint"]),
                s(&v["note"]),
            ));
        }
    }
    out
}

/// The run's journal, in journal order (runs as created, steps by `seq`
/// and attempt, calls by `call_seq`, parts by `call_seq` and `ord`), never
/// by time; then the tables' rows, the documents' versions, the ledger per
/// seat (each branch its own), the Inbox and the scripts' counts.
pub fn render_journal(
    j: &support::Journal,
    db: &Path,
    tables: &[String],
    documents: &[String],
    router: &Router,
) -> Vec<String> {
    let mut out = Vec::new();
    let served = router.served();
    let reader = am_store::Reader::open(db).unwrap();
    for run in j.runs.iter().rev() {
        out.push(format!(
            "run {}: workflow {}, status {}, config {}",
            run.id,
            run.workflow,
            run.status,
            opt(&run.config_hash)
        ));
        for r in reader.resumes(&run.id).unwrap() {
            out.push(format!(
                "resume of run {}: Resumed after restart, lost {} call(s), {} {} USD {}",
                run.id,
                r.lost.len(),
                r.currency,
                r.lost_company,
                r.lost_usd
            ));
        }
        for v in reader.verdicts_of_run(&run.id).unwrap() {
            out.push(format!(
                "verdict of run {}: {} return {} taint {} note {}",
                run.id,
                v.verdict,
                v.return_no,
                taint(v.taint),
                v.note
                    .as_deref()
                    .map(one_line)
                    .unwrap_or_else(|| "-".into())
            ));
        }
        for d in reader.deliveries_of_run(&run.id).unwrap() {
            out.push(format!(
                "delivery of run {}: from step {} `{}` taint {} to {}",
                run.id,
                d.from_step,
                d.label,
                taint(d.taint),
                d.to_step.as_deref().unwrap_or("-")
            ));
        }
    }
    let mut history = Vec::new();
    let mut rows = Vec::new();
    for table in tables {
        let table_rows = support::rows_of(db, table);
        for row in &table_rows {
            history.extend(support::history_of(db, table, &row.row_id));
        }
        rows.push((table.clone(), table_rows));
    }
    let keys: BTreeMap<&str, &str> = j
        .steps
        .iter()
        .map(|s| (s.id.as_str(), s.step_key.as_str()))
        .collect();
    let mut steps = j.steps.clone();
    steps.sort_by_key(|s| (s.seq, s.attempt));
    let mut rendered_keys = BTreeSet::new();
    for s in &steps {
        let tag = format!("step {}", s.step_key);
        let mut put = |fact: String| out.push(format!("{tag}: {fact}"));
        put(format!(
            "attempt {} {} {}, taint {}, branch {}",
            s.attempt,
            s.id,
            s.status,
            taint(s.taint),
            opt(&s.branch_key)
        ));
        // Story 3.13: what ToolGate offered this attempt, as journaled.
        put(format!(
            "offered tools [{}]",
            offered_tools(db, &s.id).join(", ")
        ));
        let inputs = j.inputs_of(&s.id);
        if inputs.is_empty() {
            put("input (none)".into());
        }
        for i in inputs {
            let from = i
                .from_step_run
                .clone()
                .or_else(|| i.from_item.clone())
                .unwrap_or_else(|| "-".into());
            put(format!(
                "input {} from {from} `{}` taint {}",
                i.kind,
                i.label,
                taint(i.taint)
            ));
        }
        for p in j.parts_of(&s.id) {
            put(format!(
                "prompt call {} part {} {} {} `{}` taint {} bytes {} sha256 {}",
                p.call_seq,
                p.ord,
                p.slot.as_str(),
                p.kind.as_str(),
                p.label,
                taint(p.taint),
                p.bytes,
                p.text
                    .as_deref()
                    .map(fingerprint)
                    .unwrap_or_else(|| "-".into())
            ));
        }
        let mut calls = j.calls_of(&s.id);
        calls.sort_by_key(|c| c.call_seq);
        if calls.is_empty() {
            put("model call (none)".into());
        }
        for c in &calls {
            put(format!(
                "model call {} {} {} {}, tokens {}/{}",
                c.call_seq,
                c.id,
                c.purpose.as_str(),
                c.status,
                opt(&c.input_tokens),
                opt(&c.output_tokens)
            ));
            for l in j.ledger.iter().filter(|l| l.model_call_id == c.id) {
                let currency = l.currency.as_deref().unwrap_or("-");
                let snapshot: String = l.rate_snapshot.chars().take(12).collect();
                let local = match l.local {
                    Some(true) => "local",
                    Some(false) => "priced",
                    None => "-",
                };
                put(format!(
                    "ledger call {} {local} reserved {currency} {} USD {} settled {currency} {} USD {} {}, rate snapshot {snapshot}",
                    c.call_seq,
                    opt(&l.reserved_micro_company),
                    l.reserved_micro_usd,
                    opt(&l.settled_micro_company),
                    opt(&l.settled_micro_usd),
                    l.state
                ));
            }
        }
        let tools = j.tool_calls_of(&s.id);
        if tools.is_empty() {
            put("tool call (none)".into());
        }
        for t in tools {
            put(format!(
                "tool call {} {} {} {} {}",
                t.call_seq,
                t.tool,
                t.status,
                opt(&t.result_kind),
                opt(&t.result_label)
            ));
        }
        put(match &s.output {
            Some(text) => format!("output {}", one_line(text)),
            None => "output (none)".into(),
        });
        let items: Vec<_> = j
            .items
            .iter()
            .filter(|i| i.step_run_id.as_deref() == Some(s.id.as_str()))
            .collect();
        if items.is_empty() {
            put("item (none)".into());
        }
        for i in items {
            put(format!(
                "item {} {} {} taint {}: {}",
                i.kind.as_str(),
                i.id,
                i.status,
                taint(i.taint),
                one_line(&i.title)
            ));
        }
        let written: Vec<_> = history
            .iter()
            .filter(|h| h.step_run_id.as_deref() == Some(s.id.as_str()))
            .collect();
        if written.is_empty() {
            put("row (none)".into());
        }
        for h in written {
            put(format!(
                "row {} {} v{} {} taint {} by seat {}",
                h.table_id,
                h.row_id,
                h.version,
                h.op,
                taint(h.taint),
                opt(&h.seat)
            ));
        }
        if rendered_keys.insert(s.step_key.clone()) {
            for t in served.iter().filter(|t| t.step == s.step_key) {
                put(format!(
                    "script {} turn {} served, offered [{}]",
                    t.seat,
                    t.turn,
                    t.offered.join(", ")
                ));
                for line in &t.request {
                    put(format!("request {} turn {} {line}", t.seat, t.turn));
                }
            }
        }
    }
    for (table, table_rows) in rows {
        if table_rows.is_empty() {
            out.push(format!("rows {table}: (none)"));
        }
        for r in table_rows {
            out.push(format!(
                "rows {table}: {} v{} taint {} {}",
                r.row_id,
                r.version,
                taint(r.taint),
                one_line(&r.data)
            ));
        }
    }
    // Story 3.13: every version of every document the flow declares.
    for document in documents {
        let versions = reader.document_versions(document).unwrap();
        if versions.is_empty() {
            out.push(format!("document {document}: (none)"));
        }
        for v in versions {
            let text = reader.document_version_text(&v.id).unwrap();
            out.push(format!(
                "document {document}: v{} {} review {} taint {} step {} attempt {} bytes {} sha256 {}",
                v.version,
                v.id,
                v.review,
                taint(v.taint),
                keys.get(v.step_run_id.as_str()).unwrap_or(&"-"),
                v.attempt,
                v.bytes,
                text.as_deref()
                    .map(fingerprint)
                    .unwrap_or_else(|| "-".into())
            ));
        }
    }
    // Story 3.13: the ledger per seat of each step (each branch its own).
    let mut per_seat: BTreeMap<(String, String), SeatLedger> = BTreeMap::new();
    for l in &j.ledger {
        let key = (
            keys.get(l.step_run_id.as_str()).unwrap_or(&"-").to_string(),
            l.seat.clone().unwrap_or_else(|| "-".into()),
        );
        let e = per_seat.entry(key).or_insert_with(|| SeatLedger {
            currency: l.currency.clone().unwrap_or_else(|| "-".into()),
            ..SeatLedger::default()
        });
        e.calls += 1;
        e.reserved_company += l.reserved_micro_company.unwrap_or(0);
        e.reserved_usd += l.reserved_micro_usd;
        e.settled_company += l.settled_micro_company.unwrap_or(0);
        e.settled_usd += l.settled_micro_usd.unwrap_or(0);
    }
    for ((step, seat), e) in per_seat {
        out.push(format!(
            "ledger step {step} seat {seat}: calls {}, reserved {cur} {} USD {}, settled {cur} {} USD {}",
            e.calls,
            e.reserved_company,
            e.reserved_usd,
            e.settled_company,
            e.settled_usd,
            cur = e.currency
        ));
    }
    if j.items.is_empty() {
        out.push("inbox: (none)".into());
    }
    for i in &j.items {
        out.push(format!(
            "inbox: {} {} {} step {} taint {}: {}",
            i.kind.as_str(),
            i.id,
            i.status,
            keys.get(i.step_run_id.as_deref().unwrap_or("-"))
                .unwrap_or(&"-"),
            taint(i.taint),
            one_line(&i.title)
        ));
    }
    for t in served.iter().filter(|t| !rendered_keys.contains(&t.step)) {
        out.push(format!(
            "script {}: turn {} served for `{}`, which is no step of the run",
            t.seat, t.turn, t.step
        ));
    }
    for (seat, (served, scripted)) in router.counts() {
        out.push(format!("script {seat}: served {served} of {scripted}"));
    }
    out
}

/// One seat's ledger totals on one step (its calls, micro-units reserved
/// and settled in the company currency and USD).
#[derive(Debug, Default)]
struct SeatLedger {
    calls: usize,
    reserved_company: i64,
    reserved_usd: i64,
    settled_company: i64,
    settled_usd: i64,
    currency: String,
}

/// A variant's compact lines, tagged `variant <name>`: the exit codes it
/// was given, then for each run of `workflow` its status, each attempt's
/// key, attempt, branch, status and taint, each delivery's taint and each
/// Inbox item's kind, status and taint; no ids.
pub fn compact(name: &str, codes: &[(&str, i32)], db: &Path, workflow: &str) -> Vec<String> {
    let tag = format!("variant {name}");
    let mut out: Vec<String> = codes
        .iter()
        .map(|(what, code)| format!("{tag}: {what} exit {code}"))
        .collect();
    let reader = am_store::Reader::open(db).unwrap();
    let j = support::journal(db);
    let keys: BTreeMap<&str, &str> = j
        .steps
        .iter()
        .map(|s| (s.id.as_str(), s.step_key.as_str()))
        .collect();
    for run in j.runs.iter().rev().filter(|r| r.workflow == workflow) {
        out.push(format!("{tag}: run status {}", run.status));
        for r in reader.resumes(&run.id).unwrap() {
            out.push(format!("{tag}: resumed, lost {} call(s)", r.lost.len()));
        }
        let mut steps = reader.steps(&run.id).unwrap();
        steps.sort_by_key(|s| (s.seq, s.attempt, s.branch_key.clone()));
        // Which branch's call a kill loses depends on which branch starts
        // first, so the lost calls are counted per step, not per branch.
        let mut lost: BTreeMap<String, usize> = BTreeMap::new();
        for s in &steps {
            let n = j
                .calls_of(&s.id)
                .iter()
                .filter(|c| c.status == "lost")
                .count();
            if n > 0 {
                *lost.entry(s.step_key.clone()).or_default() += n;
            }
            out.push(format!(
                "{tag}: step {} attempt {} branch {} {} taint {}",
                s.step_key,
                s.attempt,
                opt(&s.branch_key),
                s.status,
                taint(s.taint)
            ));
        }
        for (key, n) in lost {
            out.push(format!("{tag}: lost calls of step {key}: {n}"));
        }
        for d in reader.deliveries_of_run(&run.id).unwrap() {
            out.push(format!(
                "{tag}: delivery from step {} taint {}",
                d.from_step,
                taint(d.taint)
            ));
        }
        for i in reader.inbox_items(&run.id).unwrap() {
            out.push(format!(
                "{tag}: item {} {} step {} taint {}",
                i.kind.as_str(),
                i.status,
                keys.get(i.step_run_id.as_deref().unwrap_or("-"))
                    .unwrap_or(&"-"),
                taint(i.taint)
            ));
        }
    }
    out
}

/// The expected lines of the snapshot section `variant <name>`.
pub fn expected_variant(g: &Golden, name: &str) -> String {
    let tag = format!("variant {name}");
    let lines: Vec<String> = tagged(&g.expected)
        .into_iter()
        .filter(|(t, _)| *t == tag)
        .map(|(_, l)| l)
        .collect();
    assert!(
        !lines.is_empty(),
        "fixtures/golden/<flow>/snapshot.txt has no `{tag}` section"
    );
    lines.join("\n") + "\n"
}

// ------------------------------------------------------------------ AD-23

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// The sample ids (the flow, its steps, the scripted seats, the sample's
/// folder) that the golden sources spell as a whole token, ignoring case.
/// The denylist (`cargo xtask denylist`) checks every other term over all
/// of `crates/`.
pub fn spelled_ids(g: &Golden, real: &Workflow) -> Vec<String> {
    let mut ids: BTreeSet<String> = real.steps.iter().map(|s| s.id.to_lowercase()).collect();
    ids.extend(g.scripts.keys().map(|s| s.to_lowercase()));
    ids.insert(g.workflow.to_lowercase());
    ids.insert(g.sample.to_lowercase());
    let mut files = Vec::new();
    files_under(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden"),
        &mut files,
    );
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    let mut found = Vec::new();
    for path in files
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "rs"))
    {
        for (n, line) in read(path).lines().enumerate() {
            let lower = line.to_lowercase();
            for id in &ids {
                let hit = lower.match_indices(id.as_str()).any(|(at, _)| {
                    !word(lower[..at].chars().next_back())
                        && !word(lower[at + id.len()..].chars().next())
                });
                if hit {
                    found.push(format!("{}:{}: `{id}`", path.display(), n + 1));
                }
            }
        }
    }
    found
}

// ------------------------------------------------------------------ normalising

fn is_hex(b: u8) -> bool {
    b.is_ascii_hexdigit()
}

fn boundary(bytes: &[u8], at: usize) -> bool {
    bytes.get(at).is_none_or(|b| !b.is_ascii_alphanumeric())
}

/// Whether a UUID (8-4-4-4-12 hex) starts at `i`.
fn uuid_at(bytes: &[u8], i: usize) -> bool {
    let groups = [8, 4, 4, 4, 12];
    let mut at = i;
    for (n, len) in groups.iter().enumerate() {
        if !(at..at + len).all(|k| bytes.get(k).copied().is_some_and(is_hex)) {
            return false;
        }
        at += len;
        if n < groups.len() - 1 {
            if bytes.get(at) != Some(&b'-') {
                return false;
            }
            at += 1;
        }
    }
    boundary(bytes, at)
}

fn digits(bytes: &[u8], at: usize, n: usize) -> bool {
    (at..at + n).all(|k| bytes.get(k).is_some_and(u8::is_ascii_digit))
}

/// The length of an RFC 3339 instant starting at `i`, if one does.
fn instant_at(bytes: &[u8], i: usize) -> Option<usize> {
    let fixed = digits(bytes, i, 4)
        && bytes.get(i + 4) == Some(&b'-')
        && digits(bytes, i + 5, 2)
        && bytes.get(i + 7) == Some(&b'-')
        && digits(bytes, i + 8, 2)
        && bytes.get(i + 10) == Some(&b'T')
        && digits(bytes, i + 11, 2)
        && bytes.get(i + 13) == Some(&b':')
        && digits(bytes, i + 14, 2)
        && bytes.get(i + 16) == Some(&b':')
        && digits(bytes, i + 17, 2);
    if !fixed {
        return None;
    }
    let mut at = i + 19;
    if bytes.get(at) == Some(&b'.') {
        at += 1;
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
    }
    match bytes.get(at) {
        Some(b'Z') => Some(at + 1 - i),
        Some(b'+' | b'-')
            if digits(bytes, at + 1, 2)
                && bytes.get(at + 3) == Some(&b':')
                && digits(bytes, at + 4, 2) =>
        {
            Some(at + 6 - i)
        }
        _ => None,
    }
}

/// The snapshot's normal form: the temporary copies' roots become
/// `<sample>`; UUIDs `<id-N>`, numbered by first appearance; RFC 3339
/// instants `<time>`; a 64-hex config hash and validate's 12-hex snapshot
/// prefix `<config>`.
pub fn normalise(text: &str, roots: &[PathBuf]) -> String {
    let mut text = text.to_string();
    let mut forms: Vec<String> = Vec::new();
    for root in roots {
        forms.push(root.to_string_lossy().into_owned());
        if let Ok(canonical) = root.canonicalize() {
            forms.push(canonical.to_string_lossy().into_owned());
        }
    }
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    for form in forms {
        text = text.replace(&form, "<sample>");
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if start && uuid_at(bytes, i) {
            let id = text[i..i + 36].to_ascii_lowercase();
            let n = ids.len() + 1;
            let n = *ids.entry(id).or_insert(n);
            out.push_str(&format!("<id-{n}>"));
            i += 36;
            continue;
        }
        if start && let Some(len) = instant_at(bytes, i) {
            out.push_str("<time>");
            i += len;
            continue;
        }
        if start {
            let run = bytes[i..].iter().take_while(|b| is_hex(**b)).count();
            let snapshot_prefix = run == 12 && text[..i].ends_with("(snapshot ");
            if (run == 64 || snapshot_prefix) && boundary(bytes, i + run) {
                out.push_str("<config>");
                i += run;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// `text` normalised with every `<id-N>` written `<id>`, for comparing two
/// runs whose ids are minted in another order.
pub fn without_id_numbers(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("<id-") {
        out.push_str(&rest[..i]);
        let end = rest[i..].find('>').map(|e| i + e + 1).unwrap_or(rest.len());
        out.push_str("<id>");
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

// ------------------------------------------------------------------ comparing

/// A snapshot that differs: the differing tags (`step <key>`, `run`, …)
/// and the diff, in words.
#[derive(Debug, Clone)]
pub struct Mismatch {
    pub tags: Vec<String>,
    pub text: String,
}

/// Each compared line with its tag (the text before its first `: `);
/// comments (`#`) and blank lines are not compared.
pub fn tagged(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let tag = l.split_once(": ").map(|(t, _)| t).unwrap_or(l);
            (tag.to_string(), l.to_string())
        })
        .collect()
}

/// The lines only in `a` (`-`) and only in `b` (`+`), by their longest
/// common subsequence, in order.
fn line_diff(a: &[&str], b: &[&str]) -> Vec<String> {
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for k in (0..m).rev() {
            lcs[i][k] = if a[i] == b[k] {
                lcs[i + 1][k + 1] + 1
            } else {
                lcs[i + 1][k].max(lcs[i][k + 1])
            };
        }
    }
    let (mut i, mut k) = (0, 0);
    let mut out = Vec::new();
    while i < n || k < m {
        if i < n && k < m && a[i] == b[k] {
            i += 1;
            k += 1;
        } else if k < m && (i == n || lcs[i][k + 1] >= lcs[i + 1][k]) {
            out.push(format!("  + {}", b[k]));
            k += 1;
        } else {
            out.push(format!("  - {}", a[i]));
            i += 1;
        }
    }
    out
}

/// Compares an expected snapshot with an actual one, tag by tag, in the
/// order the tags first appear. When `actual` holds no `variant ` line (a
/// pass's snapshot), the expected snapshot's variant sections are left out
/// (each variant test compares its own section, [`expected_variant`]).
pub fn compare(expected: &str, actual: &str) -> Result<(), Mismatch> {
    let variants = tagged(actual)
        .iter()
        .any(|(t, _)| t.starts_with("variant "));
    let main = |text: &str| -> Vec<(String, String)> {
        tagged(text)
            .into_iter()
            .filter(|(t, _)| variants || !t.starts_with("variant "))
            .collect()
    };
    let want = main(expected);
    let got = main(actual);
    if want == got {
        return Ok(());
    }
    let mut order: Vec<String> = Vec::new();
    for (tag, _) in want.iter().chain(got.iter()) {
        if !order.contains(tag) {
            order.push(tag.clone());
        }
    }
    let mut tags = Vec::new();
    let mut text = String::new();
    for tag in order {
        let a: Vec<&str> = want
            .iter()
            .filter(|(t, _)| *t == tag)
            .map(|(_, l)| l.as_str())
            .collect();
        let b: Vec<&str> = got
            .iter()
            .filter(|(t, _)| *t == tag)
            .map(|(_, l)| l.as_str())
            .collect();
        if a == b {
            continue;
        }
        let shown = match tag.strip_prefix("step ") {
            Some(key) => format!("step `{key}`"),
            None => tag.clone(),
        };
        text.push_str(&format!("{shown}:\n"));
        for line in line_diff(&a, &b) {
            text.push_str(&line);
            text.push('\n');
        }
        tags.push(tag);
    }
    if tags.is_empty() {
        let seq = |lines: &[(String, String)]| {
            let mut s: Vec<String> = Vec::new();
            for (t, _) in lines {
                if s.last() != Some(t) {
                    s.push(t.clone());
                }
            }
            s
        };
        tags.push("order".into());
        text.push_str(&format!(
            "order: the same lines under each tag, in another order of tags:\n  - {:?}\n  + {:?}\n",
            seq(&want),
            seq(&got)
        ));
    }
    Err(Mismatch { tags, text })
}

/// Fails, with the diff naming each differing tag, when `actual` differs
/// from the expected snapshot. The actual snapshot is written under
/// `CARGO_TARGET_TMPDIR` as `name`; the fixture is never written.
pub fn assert_snapshot_as(name: &str, expected: &str, actual: &str) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, actual).unwrap();
    if let Err(m) = compare(expected, actual) {
        panic!(
            "the golden snapshot differs at {}:\n{}\nthe actual snapshot is {}; fixtures/golden/<flow>/snapshot.txt is edited by hand, never by the test",
            m.tags.join(", "),
            m.text,
            path.display()
        );
    }
}

/// [`assert_snapshot_as`] for the main snapshot.
pub fn assert_snapshot(expected: &str, actual: &str) {
    assert_snapshot_as(ACTUAL, expected, actual);
}
