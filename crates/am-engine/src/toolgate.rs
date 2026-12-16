//! ToolGate (AD-11): the single choke point for every tool call. It checks
//! a call against its tool's manifest (`max_uses_per_step`, overridable per
//! seat) and refuses unknown tools; every refusal is written to the audit
//! sink. Taint, egress, budget and the other caps land in later stories.
//!
//! Story 3.3 (owner condition 2; review P2, P8): ToolGate is also the only
//! caller of a [`ToolRunner`]. A gate built [`ToolGate::over`] a runner
//! admits a call ([`ToolGate::admit`], which counts uses per step run) and
//! hands back a [`Permit`] only it can make; only [`ToolGate::run`] runs a
//! permitted call, so no other code reaches the runner.
//!
//! Review round 2 (R7, R9): a [`Permit`] carries the id of the gate that
//! admitted it, and [`ToolGate::run`] refuses another gate's permit; a
//! runner that declares one id twice gets that id refused (which manifest
//! decides is not left to chance; [`ToolGate::duplicates`] names them). The
//! gate labels every name it words or audits itself ([`ToolGate::label`]):
//! a name a manifest holds, or a built-in tool's id, stays as it is; any
//! other (the model's choice) is only `unknown:<sha256 of the name>`.
//!
//! Story 3.6, the ToolGate slice (AD-10 and AD-21 as amended 2026-11-24,
//! AD-11, AD-46; owner Q1 and Q4): every run has a gate, the shipped one
//! ([`ToolGate::shipped`]) included, and every tool request goes through
//! it. A gate knows the built-in tools' manifests (AD-11's table) besides
//! its runner's, and admits a call in this order, the first refusal
//! winning: a Seat actor; no duplicated id; a known tool; a tool the seat
//! is granted ([`StepTools::grants`], which only capabilities fill); its
//! class (a read tool its runner runs; of the local-write class only
//! `table_write`; no external effect); for `table_write`, the step declares
//! a table of the seat's own team and the call's `table`, when it is text,
//! names it (a call with no `table` or arguments that are no JSON object
//! go to the row tool, which words them for the model); the per-step use
//! limit. A runner never takes a built-in tool's id (review round 1, R5). A refusal is audited `toolgate.refused` with the call's taint
//! and worded from config ids, never the model's text.
//!
//! `table_write` runs here: the row tool (am-tools', handed in by the
//! caller) checks the call's arguments into a prepared row, the gate mints
//! an insert's row id and writes through the row-writer port, the one
//! caller of [`RowWriter::write_row`] (`cargo xtask check-deps`). A
//! committed write comes back as an [`EngineResult`], which only this file
//! builds ([`EngineResult::row_written`], from the row id, the version and
//! the status: engine values only; it does not taint); a refusal the model
//! may act on is [`GateError::Tool`], words the engine sends as untrusted
//! data; a store failure is [`GateError::Store`] and stops the step.
//! [`engine_result_of`] rebuilds a write's result from the store's
//! data-free receipt (a resume, a drill-down), never from journal text.
//!
//! Story 3.20 (AD-10, AD-11, AD-29, AD-46 as amended 2026-12-01):
//! `write_document` runs here too, on a gate given a document writer and
//! tool ([`ToolGate::with_documents`]). It is offered and admitted only for
//! a step that declares `document:` and whose seat's grants hold it (the
//! Write documents capability's one tool); a call whose `document` is text
//! naming another id is refused at admission. The document tool checks the
//! call's Markdown; the gate writes it through the document-writer port,
//! the one caller of [`DocumentWriter::record_document`], and builds the
//! success result itself with [`EngineResult::document_written`] from the
//! declared id and the call sequence only, never the Markdown. Every error
//! stays words for the model, untrusted.
//!
//! Story 4.8 (AD-8, AD-10, AD-11, AD-15; RULE-10, DR-139): the class comes
//! from the tool's manifest. An external-effect tool its runner runs is
//! admitted after every other check, but its [`Permit`] needs a person's
//! approval: [`ToolGate::run`] refuses it, so the drive holds the call
//! (an Approval item with the exact payload) instead of running it. Only
//! after a person's Approve once does [`ToolGate::run_approved`] run the
//! stored call, on a gate built [`ToolGate::approving`] over the runner,
//! and only for an external-effect tool that gate holds.
//!
//! Story 4.9 (AD-10, AD-11's tainted-read rule as amended 2026-11-18,
//! AD-12): a read-class network call (a manifest of class Read whose
//! network need is not `None`) made by a tainted attempt runs only when its
//! arguments are exactly one `url`, byte-identical to a URL recorded for the
//! step run ([`StepNet::trusted_urls`], or returned to it by a
//! `SearchProvider` tool) on a host one of the seat's patterns admits, or,
//! for a search, exactly one `query` whose every word is a word of the
//! attempt's instructions ([`StepNet::instruction_words`]). Any other such
//! call is admitted as a hold ([`HoldKind::TaintedRead`]) and never run. A
//! call [`ToolGate::run`] runs goes to [`ToolRunner::run_at`] with the seat
//! and, for a tainted attempt, the step run's recorded URL set, which the
//! tool hands the egress client (`Caller::TaintedSeat`).
//!
//! Story 4.10, part 1 (AD-10, AD-11, AD-24, AD-28): `propose_change`, the
//! third local-write tool, runs on a gate given a Proposal writer and the
//! run's config snapshot hash ([`ToolGate::with_proposals`]); without one
//! it is refused in words. A granted call goes to the writer with the
//! model's arguments as they came (the store parses and checks them, and
//! sets the Proposal's class from the attempt's committed taint); its
//! receipt is untrusted engine words naming the Proposal id. Nothing here
//! applies or resolves a Proposal.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use am_domain::documents::{
    DocumentTool, DocumentWrite, DocumentWriteError, DocumentWriter, DocumentWritten,
};
use am_domain::rows::{
    DeclaredTable, PreparedRow, RowOp, RowStatus, RowTool, RowWrite, RowWriteError, RowWriter,
    RowWritten,
};
use am_domain::tool_manifest::{NetworkNeed, ToolPlace};
use am_domain::{
    Actor, AuditEvent, AuditSink, BoxFuture, CancelSignal, EngineResult, Instruction, Message,
    Part, Taint, ToolCall, ToolRunner, ToolSpec, UntrustedData,
};
use am_store::{Reader, StoreError};

use crate::proposal_writer::{ProposalPlace, ProposalWriteError, ProposalWriter};

/// The built-in row tool's id: a local-write tool this version runs.
pub const TABLE_WRITE: &str = "table_write";

/// The built-in document tool's id (story 3.20): the other local-write
/// tool this version runs.
pub const WRITE_DOCUMENT: &str = "write_document";

/// The built-in Proposal tool's id (story 4.10): a seat proposes a config
/// change for a person to decide.
pub const PROPOSE_CHANGE: &str = "propose_change";

/// The argument schema `propose_change` is offered with.
const PROPOSE_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"required":["patches","summary"],"properties":{"patches":{"type":"array","minItems":1,"maxItems":20,"items":{"type":"object","additionalProperties":false,"required":["file","ops"],"properties":{"file":{"type":"string","maxLength":256,"description":"A project-relative path with forward slashes; no segment starts with a dot."},"ops":{"type":"array","minItems":1,"maxItems":50,"items":{"type":"object","additionalProperties":false,"required":["op","path"],"properties":{"op":{"type":"string","enum":["set","remove"]},"path":{"type":"array","minItems":1,"maxItems":32,"items":{"type":"string","minLength":1,"maxLength":256}},"value":{}}}}}}},"summary":{"type":"string","minLength":1,"maxLength":2000},"sources":{"type":"array","maxItems":50,"items":{"type":"object","additionalProperties":false,"required":["kind","id"],"properties":{"kind":{"type":"string","enum":["row","run","document"]},"id":{"type":"string"}}}},"estimate_micro":{"type":"integer","minimum":0}}}"#;

/// True for the tools whose success result is an [`EngineResult`] the gate
/// builds from a committed write: `table_write` and `write_document`.
pub fn is_engine_written(tool: &str) -> bool {
    tool == TABLE_WRITE || tool == WRITE_DOCUMENT
}

/// Story 4.33a (DR-367): true for the tools whose successful call the
/// store finishes in its own write's transaction: the engine-written ones
/// and `propose_change` (its Proposal and the call's finish commit
/// together). Such a call is never raced against the deadline, and a
/// resume keeps one that is still issued, to run it once at its place.
pub fn is_store_finished(tool: &str) -> bool {
    is_engine_written(tool) || tool == PROPOSE_CHANGE
}

/// The action class a tool's manifest declares (AD-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionClass {
    Read,
    LocalWrite,
    ExternalEffect,
}

impl ActionClass {
    fn words(self) -> &'static str {
        match self {
            ActionClass::Read => "read",
            ActionClass::LocalWrite => "local-write",
            ActionClass::ExternalEffect => "external-effect",
        }
    }

    fn of(declared: am_domain::tool_manifest::ActionClass) -> ActionClass {
        use am_domain::tool_manifest::ActionClass as Declared;
        match declared {
            Declared::Read => ActionClass::Read,
            Declared::LocalWrite => ActionClass::LocalWrite,
            Declared::ExternalEffect => ActionClass::ExternalEffect,
        }
    }
}

/// What a tool declares about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolManifest {
    pub name: String,
    pub class: ActionClass,
    /// How many times one step may call this tool; 0 means never.
    pub max_uses_per_step: u32,
    /// Story 4.9: what the tool needs from the network (AD-12).
    pub network: NetworkNeed,
}

impl ToolManifest {
    fn of(m: am_domain::tool_manifest::ToolManifest) -> ToolManifest {
        ToolManifest {
            name: m.id,
            class: ActionClass::of(m.class),
            max_uses_per_step: m.max_uses_per_step,
            network: m.network,
        }
    }
}

/// ToolGate's answer for one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateDecision {
    Allow,
    /// Refused, with the reason in plain words.
    Refuse(String),
}

/// What the gate needs to know of the step a call is made in (story 3.6):
/// the seat's grants (its capabilities' expansion, AD-46: nothing else
/// grants a tool), the seat's team, the one table the step declares and
/// (story 3.20) the one document it declares; (story 4.9) what its attempt
/// recorded for the tainted-read rule.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StepTools {
    pub grants: BTreeSet<String>,
    pub seat_team: String,
    pub table: Option<DeclaredTable>,
    pub document: Option<String>,
    pub net: StepNet,
}

/// Story 4.9 (AD-11's tainted-read rule): what an attempt's trusted parts
/// give its read-class network calls. `trusted_urls`: every URL in the text
/// of its `Part::Trusted` parts; `instruction_runs`: the words of each of
/// its Instruction parts on AD-11's list (role instructions, goal,
/// backstory, attached skills, CEO goals, unexpired guidance notes and the
/// step instruction; round 2), one run per part, in order. An untrusted
/// part, a tool result, the model's own text and any other Instruction part
/// (a memory note, reference file names, saved links, the Today, author or
/// fence line) add nothing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StepNet {
    pub trusted_urls: BTreeSet<String>,
    pub instruction_runs: Vec<Vec<String>>,
}

impl StepNet {
    /// The attempt's recorded URLs and instruction runs: `instructions` are
    /// its Instruction parts on AD-11's list
    /// ([`crate::prompt::Assembled::ad11`]); `messages` give only the URLs
    /// of their trusted parts.
    pub fn of(instructions: &[Instruction], messages: &[Message]) -> StepNet {
        let mut net = StepNet::default();
        for instruction in instructions {
            let run: Vec<String> = words_of(instruction.text()).collect();
            if !run.is_empty() {
                net.instruction_runs.push(run);
            }
        }
        for part in messages.iter().flat_map(|m| m.parts.iter()) {
            if let Part::Trusted(input) = part {
                net.trusted_urls.extend(urls_in(input.text()));
            }
        }
        net
    }
}

/// Story 4.9: the words of an Instruction part as the search rule reads
/// them: split on whitespace, each with leading and trailing ASCII
/// punctuation trimmed; a word that becomes empty is dropped.
fn words_of(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split_whitespace()
        .map(|w| w.trim_matches(|c: char| c.is_ascii_punctuation()))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
}

/// Story 4.9: the URLs in `text`: tokens split on whitespace and
/// `<>"'()[]{}` and the backtick that start `http://` or `https://`, each
/// as found and also with trailing `.,;:!?` trimmed.
fn urls_in(text: &str) -> Vec<String> {
    let mut urls = Vec::new();
    for token in text.split(|c: char| c.is_whitespace() || "<>\"'()[]{}`".contains(c)) {
        if !(token.starts_with("http://") || token.starts_with("https://")) {
            continue;
        }
        urls.push(token.to_string());
        let trimmed = token.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if trimmed != token {
            urls.push(trimmed.to_string());
        }
    }
    urls
}

/// Story 4.9: the scheme, host and port of `url` as the gate reads it:
/// `http://` or `https://`, then the authority up to the first `/`, `?` or
/// `#`. `None` for any other scheme, a URL holding whitespace, a control
/// character or `\`, an authority holding `@` or `[`, an empty host or a
/// port that is not a number from 1 to 65535.
fn url_parts(url: &str) -> Option<(&'static str, &str, u16)> {
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return None;
    }
    let (scheme, rest, default) = if let Some(rest) = url.strip_prefix("https://") {
        ("https", rest, 443)
    } else {
        ("http", url.strip_prefix("http://")?, 80)
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains(['@', '[', ']']) {
        return None;
    }
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => {
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            match port.parse::<u16>() {
                Ok(p) if p > 0 => (host, p),
                _ => return None,
            }
        }
        None => (authority, default),
    };
    if host.is_empty() {
        return None;
    }
    Some((scheme, host, port))
}

/// Story 4.9: the one argument the tainted-read rule reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolArgument {
    /// A fetch's `url`.
    Url,
    /// A search's `query`.
    Query,
}

/// Story 4.9 (round 2, LOW 4): the one string of a tool call's arguments
/// (never the model's reply text) when they are a JSON object of exactly
/// one key, `argument`'s, written once, whose value is a string; otherwise
/// `None`. Returns only that string, never a parsed value.
fn single_argument(arguments_json: &str, argument: ToolArgument) -> Option<String> {
    let key = match argument {
        ToolArgument::Url => "url",
        ToolArgument::Query => "query",
    };
    let serde_json::Value::Object(object) = serde_json::from_str(arguments_json).ok()? else {
        return None;
    };
    // Round 2, LOW 3: a key written twice is kept once by the parser, so
    // the object's keys are counted in the text too.
    if object.len() != 1 || top_level_keys(arguments_json) != 1 {
        return None;
    }
    object.get(key)?.as_str().map(str::to_string)
}

/// The number of keys written in the top-level object of `json` (valid
/// JSON): its `:` outside strings at depth one.
fn top_level_keys(json: &str) -> usize {
    let (mut depth, mut in_string, mut escaped, mut keys) = (0usize, false, false, 0usize);
    for b in json.bytes() {
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.saturating_sub(1),
            b':' if depth == 1 => keys += 1,
            _ => {}
        }
    }
    keys
}

/// Story 4.9: the host a held read's arguments name, when they are one
/// `url` the gate's parser reads; otherwise `None`.
pub fn read_host(arguments_json: &str) -> Option<String> {
    let url = single_argument(arguments_json, ToolArgument::Url)?;
    url_parts(&url).map(|(_, host, _)| host.to_string())
}

/// Story 4.9 (round 2): a tainted search's arguments are exactly one
/// `query`, byte-identical to a contiguous run of one Instruction part's
/// words joined by single ASCII spaces (case kept): no added punctuation,
/// other whitespace, reordering, repetition or words from two parts.
fn query_passes(step: &StepTools, arguments_json: &str) -> bool {
    let Some(query) = single_argument(arguments_json, ToolArgument::Query) else {
        return false;
    };
    let words: Vec<&str> = query.split(' ').collect();
    step.net.instruction_runs.iter().any(|run| {
        run.windows(words.len())
            .any(|w| w.iter().zip(&words).all(|(a, b)| a == b))
    })
}

/// Why a call that ToolGate admitted is held instead of run (story 4.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldKind {
    /// Story 4.8: an external-effect call, run only after a person's
    /// Approve once.
    External,
    /// Story 4.9: a tainted attempt's read-class network call that is not
    /// a recorded URL on an allowed host (or a search of the step's
    /// instruction words); never run.
    TaintedRead,
}

/// Where a call stands in the journal (story 3.6): its attempt's step run,
/// its call sequence and its `tool_calls` row id (AD-8: a row write's key),
/// and the taint the attempt carries when it is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallPlace {
    pub step_run_id: String,
    pub call_seq: i64,
    pub tool_call_id: String,
    pub taint: Taint,
}

/// What a call the gate ran gives the model (story 3.6, AD-10 as amended):
/// the engine's own result of a row write, or a runner's untrusted result.
#[derive(Debug)]
pub enum GateOutput {
    Engine(EngineResult),
    Untrusted(UntrustedData),
}

/// Why a call the gate admitted gave no result.
#[derive(Debug)]
pub enum GateError {
    /// Words the model is shown as the call's result, untrusted: a runner
    /// tool's failure, a row the row tool refused, a write the row's state
    /// refused (a stale version). The step goes on.
    Tool(String),
    /// The store, or the gate itself, failed: the step stops.
    Store(String),
}

/// A call ToolGate admitted, which only [`ToolGate::run`] of the same gate
/// runs. Only [`ToolGate::admit`] makes one.
#[derive(Debug)]
pub struct Permit {
    /// The id of the gate that admitted it.
    gate: u64,
    call: ToolCall,
    /// The seat inside the step that made the call.
    actor: Actor,
    place: CallPlace,
    /// The table the call writes (`table_write` only).
    table: Option<DeclaredTable>,
    /// The document the call writes (`write_document` only).
    document: Option<String>,
    /// Story 4.8: an external-effect call, which runs only after a
    /// person's Approve once (never through [`ToolGate::run`]); story 4.9:
    /// or a tainted read that breaks the tainted-read rule, never run.
    hold: Option<HoldKind>,
    /// Story 4.9: the step run's recorded URL set, for a tainted attempt.
    recorded_urls: Option<Vec<String>>,
}

impl Permit {
    /// Story 4.8: whether the admitted call is held for a person instead of
    /// run (an external-effect call, or story 4.9's held tainted read).
    pub fn needs_approval(&self) -> bool {
        self.hold.is_some()
    }

    /// Story 4.9: why the admitted call is held, if it is.
    pub fn hold(&self) -> Option<HoldKind> {
        self.hold
    }
}

/// The ids of the gates made so far, so each gate has its own.
static NEXT_GATE: AtomicU64 = AtomicU64::new(1);

/// How a tool name is worded, journaled and audited (review P15, R9): a
/// name in `known` (a manifest's id, or a built-in tool's) as itself; any
/// other only as `unknown:<sha256 hex of the name's UTF-8 bytes>`, so no
/// control character, no length and no word of a model-chosen name reaches
/// a row, the audit log or a terminal.
pub fn label_of(name: &str, known: &[String]) -> String {
    if known.iter().any(|k| k == name) {
        name.to_string()
    } else {
        format!("unknown:{}", am_store::audit::sha256_hex(name))
    }
}

/// The built-in tools' ids (AD-11's table): names that are never the
/// model's own words.
pub fn builtin_names() -> Vec<String> {
    am_domain::tool_manifest::builtin_tool_ids()
}

pub struct ToolGate {
    /// Every tool the gate knows, by name: the built-in tools' manifests
    /// (a gate made [`ToolGate::shipped`] or [`ToolGate::over`] a runner)
    /// and the runner's own; a runner manifest with a built-in's id never
    /// replaces the built-in's (review round 1, R5: it is listed in
    /// `shadowing` instead).
    manifests: HashMap<String, ToolManifest>,
    /// The tools other than `table_write` this gate runs: its runner's.
    runs: BTreeSet<String>,
    /// (seat, tool) -> limit that replaces the manifest's for that seat.
    seat_overrides: HashMap<(String, String), u32>,
    /// Allowed calls so far, per (run, step, tool), or per (run, step run,
    /// tool) for an admitted call. A new step, or a new attempt of one,
    /// starts at zero.
    counts: Mutex<HashMap<StepTool, u32>>,
    audit: Arc<dyn AuditSink>,
    /// The runner of the admitted calls; none for a gate that only checks.
    runner: Option<Arc<dyn ToolRunner>>,
    /// The row-writer port `table_write` writes through (story 3.6).
    row_writer: Option<Arc<dyn RowWriter>>,
    /// The row tool that prepares a `table_write` call (am-tools').
    row_tool: Option<Arc<dyn RowTool>>,
    /// The document-writer port `write_document` writes through (story
    /// 3.20).
    document_writer: Option<Arc<dyn DocumentWriter>>,
    /// The document tool that prepares a `write_document` call (am-tools').
    document_tool: Option<Arc<dyn DocumentTool>>,
    /// Story 4.10: the Proposal writer `propose_change` raises through, and
    /// the run's config snapshot hash its Proposals pin.
    proposals: Option<(Arc<dyn ProposalWriter>, String)>,
    /// This gate's id, carried by its permits.
    id: u64,
    /// Ids the runner declared more than once: always refused.
    duplicates: Vec<String>,
    /// Built-in ids the runner declared too: the built-in's manifest stands.
    shadowing: Vec<String>,
    /// Story 4.9: the URLs a `SearchProvider` tool returned, per step run
    /// id, in this process.
    recorded: Arc<Mutex<HashMap<String, BTreeSet<String>>>>,
}

impl ToolGate {
    /// A gate that checks calls against `manifests` (each one a tool it
    /// admits) and runs none.
    pub fn new(manifests: Vec<ToolManifest>, audit: Arc<dyn AuditSink>) -> Self {
        ToolGate {
            runs: manifests.iter().map(|m| m.name.clone()).collect(),
            manifests: manifests.into_iter().map(|m| (m.name.clone(), m)).collect(),
            seat_overrides: HashMap::new(),
            counts: Mutex::new(HashMap::new()),
            audit,
            runner: None,
            row_writer: None,
            row_tool: None,
            document_writer: None,
            document_tool: None,
            proposals: None,
            id: NEXT_GATE.fetch_add(1, Ordering::Relaxed),
            duplicates: Vec::new(),
            shadowing: Vec::new(),
            recorded: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// The shipped gate (story 3.6, AD-11): every built-in tool's manifest,
    /// no runner, and `table_write` through `row_writer` with `row_tool`
    /// (none: the run writes no row). Every run has one.
    pub fn shipped(
        row_writer: Arc<dyn RowWriter>,
        row_tool: Option<Arc<dyn RowTool>>,
        audit: Arc<dyn AuditSink>,
    ) -> Self {
        let builtins = am_domain::tool_manifest::builtin_tools()
            .into_iter()
            .map(ToolManifest::of)
            .map(|m| (m.name.clone(), m))
            .collect();
        ToolGate {
            manifests: builtins,
            runs: BTreeSet::new(),
            row_writer: Some(row_writer),
            row_tool,
            ..ToolGate::new(Vec::new(), audit)
        }
    }

    /// A gate over `runner`'s tools (story 3.3): the shipped gate, plus the
    /// runner's manifests and the runner that only this gate calls, for the
    /// calls it admits.
    pub fn over(
        runner: Arc<dyn ToolRunner>,
        row_writer: Arc<dyn RowWriter>,
        row_tool: Option<Arc<dyn RowTool>>,
        audit: Arc<dyn AuditSink>,
    ) -> Self {
        let builtins = builtin_names();
        // Review round 1, R5: a runner never takes a built-in's id over (its
        // class, its use limit or its path); such a tool is refused.
        let (shadowing, declared): (Vec<_>, Vec<_>) = runner
            .manifests()
            .into_iter()
            .partition(|m| builtins.contains(&m.id));
        let mut seen = BTreeSet::new();
        let duplicates: BTreeSet<String> = declared
            .iter()
            .filter(|m| !seen.insert(m.id.clone()))
            .map(|m| m.id.clone())
            .collect();
        let mut gate = ToolGate::shipped(row_writer, row_tool, audit);
        for manifest in declared
            .into_iter()
            .filter(|m| !duplicates.contains(&m.id))
            .map(ToolManifest::of)
        {
            gate.runs.insert(manifest.name.clone());
            gate.manifests.insert(manifest.name.clone(), manifest);
        }
        let shadowing: BTreeSet<String> = shadowing.into_iter().map(|m| m.id).collect();
        ToolGate {
            runner: Some(runner),
            duplicates: duplicates.into_iter().collect(),
            shadowing: shadowing.into_iter().collect(),
            ..gate
        }
    }

    /// Story 4.8: a gate over `runner` that runs only the approved
    /// external-effect calls a person let go ([`ToolGate::run_approved`]):
    /// no built-in tool, no row or document writer; a runner id that is a
    /// built-in's, or declared twice, is never run.
    pub fn approving(runner: Arc<dyn ToolRunner>, audit: Arc<dyn AuditSink>) -> Self {
        let builtins = builtin_names();
        let mut seen = BTreeSet::new();
        let declared = runner.manifests();
        let duplicates: BTreeSet<String> = declared
            .iter()
            .filter(|m| !seen.insert(m.id.clone()))
            .map(|m| m.id.clone())
            .collect();
        let manifests: Vec<ToolManifest> = declared
            .into_iter()
            .filter(|m| !duplicates.contains(&m.id) && !builtins.contains(&m.id))
            .map(ToolManifest::of)
            .collect();
        ToolGate {
            runner: Some(runner),
            duplicates: duplicates.into_iter().collect(),
            ..ToolGate::new(manifests, audit)
        }
    }

    /// Story 4.8 (UX "Approval payload"): the host an external-effect call
    /// of `tool` reaches, as its runner names it.
    pub fn host(&self, tool: &str) -> Option<String> {
        if !self.runs.contains(tool) {
            return None;
        }
        self.runner.as_ref().and_then(|r| r.host(tool))
    }

    /// Story 4.8 (AD-8, AD-15): runs a call a person approved once, exactly
    /// as it was held: only an external-effect tool this gate's runner
    /// runs; anything else is refused before the runner is reached.
    pub fn run_approved(
        &self,
        call: ToolCall,
        cancel: Arc<dyn CancelSignal>,
    ) -> BoxFuture<Result<GateOutput, GateError>> {
        let known = self
            .manifests
            .get(&call.name)
            .is_some_and(|m| m.class == ActionClass::ExternalEffect)
            && self.runs.contains(&call.name)
            && !self.duplicates.contains(&call.name);
        match (&self.runner, known) {
            (Some(runner), true) => {
                let running = runner.run(call, cancel);
                Box::pin(async move {
                    running
                        .await
                        .map(GateOutput::Untrusted)
                        .map_err(GateError::Tool)
                })
            }
            _ => Box::pin(async {
                Err(GateError::Store(
                    "this app has no external-effect tool by that name, so the approved call was not run"
                        .to_string(),
                ))
            }),
        }
    }

    /// This gate, writing `write_document` through `writer` with `tool`
    /// (story 3.20, D7). A gate without them refuses `write_document`.
    pub fn with_documents(
        self,
        writer: Arc<dyn DocumentWriter>,
        tool: Arc<dyn DocumentTool>,
    ) -> ToolGate {
        ToolGate {
            document_writer: Some(writer),
            document_tool: Some(tool),
            ..self
        }
    }

    /// This gate, raising `propose_change`'s Proposals through `writer`,
    /// pinned to the run's config `snapshot_hash` (story 4.10). A gate
    /// without one refuses `propose_change`.
    pub fn with_proposals(
        self,
        writer: Arc<dyn ProposalWriter>,
        snapshot_hash: String,
    ) -> ToolGate {
        ToolGate {
            proposals: Some((writer, snapshot_hash)),
            ..self
        }
    }

    /// The ids the runner declared that are built-in tools' (review round
    /// 1, R5): never run on the runner; a caller may refuse the runner as a
    /// whole.
    pub fn shadowing(&self) -> Vec<String> {
        self.shadowing.clone()
    }

    /// The ids the runner declared more than once (refused whenever asked
    /// for; a caller may refuse the runner as a whole).
    pub fn duplicates(&self) -> Vec<String> {
        self.duplicates.clone()
    }

    /// How this gate words, journals and audits the tool name `name` (see
    /// [`label_of`]): its manifests' ids, the duplicated ones and the
    /// built-in ids stay as they are.
    pub fn label(&self, name: &str) -> String {
        let mut known: Vec<String> = self.manifests.keys().cloned().collect();
        known.extend(self.duplicates.iter().cloned());
        known.extend(builtin_names());
        label_of(name, &known)
    }

    /// Every manifest the gate holds, by tool name.
    pub fn manifests(&self) -> Vec<ToolManifest> {
        let mut all: Vec<ToolManifest> = self.manifests.values().cloned().collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    }

    /// The tools a step is offered (story 3.6, AD-46): those the gate would
    /// admit for it by grant and class. A granted read tool of the runner,
    /// in name order; then, for a step that declares a table of the seat's
    /// team and whose seat is granted `table_write`, the row tool's spec
    /// for that table; then, for a step that declares a document and whose
    /// seat is granted `write_document`, the document tool's spec for that
    /// one id (story 3.20). A capability that is off means its tool is
    /// absent.
    pub fn offered(&self, step: &StepTools) -> Vec<ToolSpec> {
        let mut specs: Vec<ToolSpec> = self
            .manifests()
            .into_iter()
            .filter(|m| {
                // Story 4.8: an external-effect tool is offered too; its
                // call is held for a person, never run by the drive.
                matches!(m.class, ActionClass::Read | ActionClass::ExternalEffect)
                    && self.runs.contains(&m.name)
                    && step.grants.contains(&m.name)
            })
            .map(|m| ToolSpec {
                description: format!("The tool `{}`.", m.name),
                name: m.name,
                input_schema_json: "{\"type\":\"object\"}".into(),
            })
            .collect();
        if let (Some(tool), Some(_), Some(table), true) = (
            &self.row_tool,
            &self.row_writer,
            &step.table,
            step.grants.contains(TABLE_WRITE),
        ) && table.team == step.seat_team
        {
            specs.push(tool.spec(table));
        }
        if let (Some(tool), Some(_), Some(document), true) = (
            &self.document_tool,
            &self.document_writer,
            &step.document,
            step.grants.contains(WRITE_DOCUMENT),
        ) {
            specs.push(tool.spec(document));
        }
        // Story 4.10: `propose_change`, for a seat granted it, on a gate
        // that has a Proposal writer.
        if self.proposals.is_some() && step.grants.contains(PROPOSE_CHANGE) {
            specs.push(ToolSpec {
                name: PROPOSE_CHANGE.to_string(),
                description: "Propose a change to the project's config for a person to decide: typed patches (set or remove a value at a path in a project file), a short summary of its effect, and optionally the rows, runs or documents it rests on and an estimate in micro-units. Nothing is applied: the Proposal waits for a person. One Proposal per step.".to_string(),
                input_schema_json: PROPOSE_SCHEMA.to_string(),
            });
        }
        specs
    }

    /// Replace the manifest's `max_uses_per_step` for one seat and tool.
    pub fn set_seat_override(&mut self, seat: String, tool: String, max_uses_per_step: u32) {
        self.seat_overrides.insert((seat, tool), max_uses_per_step);
    }

    /// The manifest ToolGate holds for a tool, if any.
    pub fn manifest(&self, tool: &str) -> Option<ToolManifest> {
        self.manifests.get(tool).cloned()
    }

    /// Decide one tool call made by `actor` (a seat inside a step) whose
    /// step is `step`.
    ///
    /// A call within the tool's per-step limit is allowed and counted; a call
    /// past it, a call to a tool with no manifest, one the seat is not
    /// granted, one of a class this version does not run, or a call from an
    /// actor that is not a seat in a step is refused, audited and not
    /// counted.
    pub fn check(&self, actor: &Actor, step: &StepTools, call: &ToolCall) -> GateDecision {
        let scope = match actor {
            Actor::Seat { step, .. } => step.clone(),
            _ => String::new(),
        };
        let call = ToolCall {
            name: self.label(&call.name),
            ..call.clone()
        };
        self.decide(actor, &scope, step, None, &call)
    }

    /// Story 3.9 (AD-11): counts `tools` (each a use the journal holds for
    /// the step run `step_run_id` of the run `run`) into this gate's
    /// per-step limits, so a resumed attempt's earlier calls still count.
    pub fn count_uses(&self, run: &str, step_run_id: &str, tools: &[String]) {
        let mut counts = self.counts.lock().unwrap_or_else(|p| p.into_inner());
        for tool in tools {
            *counts
                .entry(StepTool {
                    run: run.to_string(),
                    step: step_run_id.to_string(),
                    tool: tool.clone(),
                })
                .or_insert(0) += 1;
        }
    }

    /// Admits one call made by `actor` (a seat inside the step run of
    /// `place`, whose step is `step`), as [`ToolGate::check`] decides it,
    /// except that uses count per step run: a new attempt of a step starts
    /// at zero (review P8). An admitted call comes back as a [`Permit`] for
    /// [`ToolGate::run`]; a refusal in words, audited with `place`'s taint.
    pub fn admit(
        &self,
        actor: &Actor,
        step: &StepTools,
        place: &CallPlace,
        call: &ToolCall,
    ) -> Result<Permit, String> {
        let call = ToolCall {
            name: self.label(&call.name),
            ..call.clone()
        };
        match self.decide(actor, &place.step_run_id, step, Some(place.taint), &call) {
            GateDecision::Allow => Ok(Permit {
                gate: self.id,
                hold: self.hold_of(actor, step, place, &call),
                recorded_urls: place
                    .taint
                    .is_tainted()
                    .then(|| self.recorded_set(step, &place.step_run_id)),
                table: (call.name == TABLE_WRITE)
                    .then(|| step.table.clone())
                    .flatten(),
                document: (call.name == WRITE_DOCUMENT)
                    .then(|| step.document.clone())
                    .flatten(),
                call,
                actor: actor.clone(),
                place: place.clone(),
            }),
            GateDecision::Refuse(why) => Err(why),
        }
    }

    /// Story 4.9: the URLs recorded for the step run `step_run_id`: its
    /// attempt's trusted URLs and those a search returned to it.
    fn recorded_set(&self, step: &StepTools, step_run_id: &str) -> Vec<String> {
        let mut set = step.net.trusted_urls.clone();
        let recorded = self.recorded.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(returned) = recorded.get(step_run_id) {
            set.extend(returned.iter().cloned());
        }
        set.into_iter().collect()
    }

    /// Story 4.8 and 4.9: why an allowed call is held, if it is: an
    /// external-effect call always; a tainted attempt's read-class network
    /// call that breaks the tainted-read rule.
    fn hold_of(
        &self,
        actor: &Actor,
        step: &StepTools,
        place: &CallPlace,
        call: &ToolCall,
    ) -> Option<HoldKind> {
        let manifest = self.manifests.get(&call.name)?;
        if manifest.class == ActionClass::ExternalEffect {
            return Some(HoldKind::External);
        }
        if !place.taint.is_tainted() {
            return None;
        }
        // Round 2, MEDIUM 3: a runner's tool is the runner's word for what
        // it reaches, so in a tainted attempt one that declares no network
        // is checked as a fetch; a runner's local write is held.
        let runner_tool = self.runs.contains(&call.name);
        if runner_tool && manifest.class != ActionClass::Read {
            return Some(HoldKind::TaintedRead);
        }
        let network = match manifest.network {
            NetworkNeed::None if runner_tool => NetworkNeed::AllowListedHosts,
            network => network,
        };
        if manifest.class != ActionClass::Read || network == NetworkNeed::None {
            return None;
        }
        let passes = match network {
            NetworkNeed::None => true,
            NetworkNeed::AllowListedHosts => {
                self.url_passes(actor, step, &place.step_run_id, &call.arguments_json)
            }
            NetworkNeed::SearchProvider => query_passes(step, &call.arguments_json),
        };
        (!passes).then_some(HoldKind::TaintedRead)
    }

    /// Story 4.9: a tainted fetch's arguments are exactly one `url`,
    /// recorded for the step run byte for byte, whose scheme, host and port
    /// one of the seat's patterns admits.
    fn url_passes(
        &self,
        actor: &Actor,
        step: &StepTools,
        step_run_id: &str,
        arguments_json: &str,
    ) -> bool {
        let Some(url) = single_argument(arguments_json, ToolArgument::Url) else {
            return false;
        };
        let recorded = step.net.trusted_urls.contains(&url)
            || self
                .recorded
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(step_run_id)
                .is_some_and(|set| set.contains(&url));
        if !recorded {
            return false;
        }
        let Some((scheme, host, port)) = url_parts(&url) else {
            return false;
        };
        let Actor::Seat { seat, .. } = actor else {
            return false;
        };
        let Some(patterns) = self.runner.as_ref().and_then(|r| r.seat_hosts(seat)) else {
            return false;
        };
        patterns.iter().any(|p| p.admits(scheme, host, port))
    }

    /// Runs an admitted call: `table_write` through the row tool and the
    /// row-writer port, any other on the gate's runner, the only place a
    /// `ToolRunner` is called (AD-11).
    pub fn run(
        &self,
        permit: Permit,
        cancel: Arc<dyn CancelSignal>,
    ) -> BoxFuture<Result<GateOutput, GateError>> {
        if permit.gate != self.id {
            return Box::pin(async {
                Err(GateError::Store(
                    "the permit was admitted by another ToolGate, so this one runs nothing"
                        .to_string(),
                ))
            });
        }
        // Story 4.8 (AD-15): an external-effect call never runs before a
        // person's Approve once; story 4.9: a held tainted read never runs.
        match permit.hold {
            Some(HoldKind::External) => {
                return Box::pin(async {
                    Err(GateError::Store(
                        "an external-effect call runs only after a person's Approve once, so it was not run"
                            .to_string(),
                    ))
                });
            }
            Some(HoldKind::TaintedRead) => {
                return Box::pin(async {
                    Err(GateError::Store(
                        "the read was held because its step read untrusted content, so it was not run"
                            .to_string(),
                    ))
                });
            }
            None => {}
        }
        if permit.call.name == TABLE_WRITE {
            let written = self.write(permit);
            return Box::pin(async move { written });
        }
        if permit.call.name == WRITE_DOCUMENT {
            let written = self.write_document_call(permit);
            return Box::pin(async move { written });
        }
        if permit.call.name == PROPOSE_CHANGE {
            let proposed = self.propose_call(permit);
            return Box::pin(async move { proposed });
        }
        match &self.runner {
            Some(runner) => {
                let at = ToolPlace {
                    seat: match &permit.actor {
                        Actor::Seat { seat, .. } => seat.clone(),
                        _ => String::new(),
                    },
                    recorded_urls: permit.recorded_urls,
                };
                // Story 4.9: the URLs a search provider's tool returned are
                // recorded for the step run that made the call.
                let records = self
                    .manifests
                    .get(&permit.call.name)
                    .is_some_and(|m| m.network == NetworkNeed::SearchProvider)
                    .then(|| permit.place.step_run_id.clone());
                let running = runner.run_at(permit.call, at, cancel);
                let recorded = self.recorded.clone();
                Box::pin(async move {
                    let ran = running.await.map_err(GateError::Tool)?;
                    if let Some(step_run_id) = records
                        && !ran.returned_urls.is_empty()
                    {
                        recorded
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .entry(step_run_id)
                            .or_default()
                            .extend(ran.returned_urls);
                    }
                    Ok(GateOutput::Untrusted(ran.data))
                })
            }
            None => {
                Box::pin(async { Err(GateError::Store("this ToolGate runs no tool".to_string())) })
            }
        }
    }

    /// A permitted `table_write`: prepared by the row tool against the
    /// declared table, written through the port as the seat, at the call's
    /// place and with the attempt's taint; an insert's row id is minted
    /// here (a UUIDv7, never the model's text).
    fn write(&self, permit: Permit) -> Result<GateOutput, GateError> {
        let (Some(tool), Some(rows), Some(table)) =
            (&self.row_tool, &self.row_writer, &permit.table)
        else {
            return Err(GateError::Store(
                "this ToolGate has no row tool or table for table_write, so it writes no row"
                    .to_string(),
            ));
        };
        let op = match tool
            .prepare(&permit.call.arguments_json, table)
            .map_err(GateError::Tool)?
        {
            PreparedRow::Insert { data_json } => RowOp::Insert {
                row_id: uuid::Uuid::now_v7(),
                data_json,
            },
            PreparedRow::Update {
                row_id,
                expected_version,
                patch_json,
            } => RowOp::Update {
                row_id,
                expected_version,
                patch_json,
            },
        };
        let place = permit.place;
        let write = RowWrite {
            tool_call_id: place.tool_call_id,
            step_run_id: place.step_run_id,
            call_seq: place.call_seq,
            table_id: table.id.clone(),
            op,
            taint: place.taint,
        };
        match rows.write_row(permit.actor, write) {
            Ok(written) => Ok(GateOutput::Engine(EngineResult::row_written(&written))),
            Err(RowWriteError::Refused(words)) => Err(GateError::Tool(words)),
            Err(RowWriteError::Failed(words)) => Err(GateError::Store(words)),
        }
    }

    /// A permitted `write_document` (story 3.20): prepared by the document
    /// tool against the declared document, written through the port as the
    /// seat, at the call's place and with the attempt's taint. The success
    /// result is built here from the declared id and the call sequence the
    /// store answered with: engine values only, never the Markdown.
    fn write_document_call(&self, permit: Permit) -> Result<GateOutput, GateError> {
        let (Some(tool), Some(docs), Some(document)) =
            (&self.document_tool, &self.document_writer, &permit.document)
        else {
            return Err(GateError::Store(
                "this ToolGate has no document tool or document for write_document, so it writes no document"
                    .to_string(),
            ));
        };
        let prepared = tool
            .prepare(&permit.call.arguments_json, document)
            .map_err(GateError::Tool)?;
        let place = permit.place;
        let call_seq = place.call_seq;
        let write = DocumentWrite {
            tool_call_id: place.tool_call_id,
            step_run_id: place.step_run_id,
            call_seq: place.call_seq,
            document_id: document.clone(),
            markdown: prepared.markdown,
            taint: place.taint,
        };
        match docs.record_document(permit.actor, write) {
            // The port's answer only confirms the commit; the result's values
            // are the gate's own: the declared id and the call's sequence.
            Ok(_) => Ok(GateOutput::Engine(EngineResult::document_written(
                &DocumentWritten {
                    document_id: document.clone(),
                    call_seq,
                },
            ))),
            Err(DocumentWriteError::Refused(words)) => Err(GateError::Tool(words)),
            Err(DocumentWriteError::Failed(words)) => Err(GateError::Store(words)),
        }
    }

    /// A permitted `propose_change` (story 4.10): raised through the
    /// Proposal writer as the seat, at the call's place, with the model's
    /// arguments as they came. The receipt is the gate's own words naming
    /// the Proposal id, handed to the model as untrusted data (AD-10's
    /// engine results are a row's and a document's only).
    fn propose_call(&self, permit: Permit) -> Result<GateOutput, GateError> {
        let Some((writer, snapshot_hash)) = &self.proposals else {
            return Err(GateError::Store(
                "this ToolGate has no Proposal writer, so it raises no Proposal".to_string(),
            ));
        };
        let place = ProposalPlace {
            step_run_id: permit.place.step_run_id.clone(),
            call_seq: permit.place.call_seq,
            tool_call_id: permit.place.tool_call_id.clone(),
        };
        match writer.raise(
            permit.actor,
            place,
            &permit.call.arguments_json,
            snapshot_hash,
        ) {
            // Story 4.33a (DR-367): the store finished the call with this
            // same receipt in the Proposal's transaction.
            Ok(raised) => Ok(GateOutput::Untrusted(UntrustedData::text(
                format!("tool:{PROPOSE_CHANGE}"),
                raised.receipt,
            ))),
            Err(ProposalWriteError::Refused(words)) => Err(GateError::Tool(words)),
            Err(ProposalWriteError::Failed(words)) => Err(GateError::Store(words)),
        }
    }

    /// The decision for `call` (its name already labelled), uses counted
    /// per (run, `scope`, tool); a refusal is audited with `taint`.
    fn decide(
        &self,
        actor: &Actor,
        scope: &str,
        step: &StepTools,
        taint: Option<Taint>,
        call: &ToolCall,
    ) -> GateDecision {
        let tool = call.name.as_str();
        let refuse = |reason: String| self.refuse(actor, tool, taint, reason);
        let Actor::Seat {
            seat,
            run,
            step: step_key,
        } = actor
        else {
            return refuse(format!(
                "Tool \"{tool}\" was refused: only a seat inside a step may call tools ({}).",
                actor.describe()
            ));
        };
        if self.duplicates.iter().any(|d| d == tool) {
            return refuse(format!(
                "Tool \"{tool}\" was refused: its runner declares it more than once, so which manifest decides is not known."
            ));
        }
        let Some(manifest) = self.manifests.get(tool) else {
            return refuse(format!(
                "Tool \"{tool}\" was refused: it is an unknown tool (no manifest)."
            ));
        };
        // AD-46: only the seat's capabilities grant a tool.
        if !step.grants.contains(tool) {
            let why = match am_domain::capability::capability_of_tool(tool) {
                Some(capability) => format!("its {} capability is off", capability.id()),
                None => "it is not in the seat's grants".to_string(),
            };
            return refuse(format!(
                "Tool \"{tool}\" was refused: it is not available to seat {seat}, which is not granted it ({why})."
            ));
        }
        // Of the local-write class only `table_write` and `write_document`
        // run, until the other tools' stories (review P2); story 4.8: an
        // external-effect call is admitted, to be held for a person.
        let runs = match manifest.class {
            ActionClass::Read | ActionClass::ExternalEffect => true,
            ActionClass::LocalWrite => is_engine_written(tool) || tool == PROPOSE_CHANGE,
        };
        if !runs {
            return refuse(format!(
                "Tool \"{tool}\" was refused: it is a {} tool, and this version runs read tools, table_write, write_document and propose_change, and holds external-effect calls for your approval.",
                manifest.class.words()
            ));
        }
        if tool == TABLE_WRITE {
            if self.row_tool.is_none() || self.row_writer.is_none() {
                return refuse(format!(
                    "Tool \"{tool}\" was refused: this run has no row tool, so it writes no row."
                ));
            }
            if let Err(why) = binding(step, step_key, seat, &call.arguments_json) {
                return refuse(format!("Tool \"{tool}\" was refused: {why}"));
            }
        } else if tool == WRITE_DOCUMENT {
            if self.document_tool.is_none() || self.document_writer.is_none() {
                return refuse(format!(
                    "Tool \"{tool}\" was refused: this run has no document writer, so it writes no document."
                ));
            }
            if let Err(why) = document_binding(step, step_key, &call.arguments_json) {
                return refuse(format!("Tool \"{tool}\" was refused: {why}"));
            }
        } else if tool == PROPOSE_CHANGE {
            if self.proposals.is_none() {
                return refuse(format!(
                    "Tool \"{tool}\" was refused: it is a local-write tool, and this run has no Proposal writer, so it raises no Proposal."
                ));
            }
        } else if !self.runs.contains(tool) {
            return refuse(format!(
                "Tool \"{tool}\" was refused: this version has no runner for it, so it does not run yet."
            ));
        }
        let limit = self
            .seat_overrides
            .get(&(seat.clone(), tool.to_string()))
            .copied()
            .unwrap_or(manifest.max_uses_per_step);

        let key = StepTool {
            run: run.to_string(),
            step: scope.to_string(),
            tool: tool.to_string(),
        };
        let mut counts = self.counts.lock().unwrap_or_else(|p| p.into_inner());
        let used = counts.entry(key).or_insert(0);
        if *used >= limit {
            drop(counts);
            let reason = if limit == 0 {
                format!(
                    "Tool \"{tool}\" was refused: its limit is 0 uses per step, so this step may not call it."
                )
            } else {
                format!(
                    "Tool \"{tool}\" was refused: this step already used it {limit} times, its limit of {limit} uses per step."
                )
            };
            return refuse(reason);
        }
        *used += 1;
        GateDecision::Allow
    }

    fn refuse(
        &self,
        actor: &Actor,
        tool: &str,
        taint: Option<Taint>,
        reason: String,
    ) -> GateDecision {
        let step = match actor {
            Actor::Seat { run, step, .. } => format!(" run:{run} step:{step}"),
            _ => String::new(),
        };
        let mut args = std::collections::BTreeMap::new();
        if let Some(taint) = taint {
            args.insert(
                "taint".to_string(),
                if taint.is_tainted() { "1" } else { "0" }.to_string(),
            );
        }
        self.audit.record(AuditEvent {
            actor: actor.clone(),
            action: "toolgate.refused".to_string(),
            target: format!("tool:{tool}{step}"),
            outcome: reason.clone(),
            hash: None,
            args,
        });
        GateDecision::Refuse(reason)
    }
}

/// `table_write`'s binding (AD-21, AD-10 (b), RULE-8): the step declares a
/// table, the call names it, and it is a table of the seat's team. The
/// call's `table` is read and compared, and kept nowhere: the words name
/// config ids only.
fn binding(
    step: &StepTools,
    step_key: &str,
    seat: &str,
    arguments_json: &str,
) -> Result<(), String> {
    let Some(table) = &step.table else {
        return Err(format!(
            "step {step_key} declares no table, so it writes none."
        ));
    };
    // Review round 1, R6: only a `table` that is a string naming another
    // table is refused here. A call with no `table`, or arguments that are
    // not a JSON object, is admitted: the row tool words it for the model
    // as an untrusted error result, and the step goes on.
    let named = serde_json::from_str::<serde_json::Value>(arguments_json)
        .ok()
        .and_then(|args| {
            args.get("table")
                .and_then(|t| t.as_str().map(|t| t == table.id))
        });
    if named == Some(false) {
        return Err(format!(
            "step {step_key} writes only table {}, and this call names another table.",
            table.id
        ));
    }
    if table.team != step.seat_team {
        return Err(format!(
            "table {} belongs to team {}, and seat {seat} is in team {}; a seat writes only its own team's tables.",
            table.id, table.team, step.seat_team
        ));
    }
    Ok(())
}

/// `write_document`'s binding (AD-29, AD-10 (b)): the step declares a
/// document, and the call's `document`, when it is text, names it. The
/// call's `document` is read and compared, and kept nowhere: the words name
/// config ids only.
fn document_binding(step: &StepTools, step_key: &str, arguments_json: &str) -> Result<(), String> {
    let Some(document) = &step.document else {
        return Err(format!(
            "step {step_key} declares no document, so it writes none."
        ));
    };
    // As `table_write` (D5): only a `document` that is a string naming
    // another document is refused here; the document tool words the rest.
    let named = serde_json::from_str::<serde_json::Value>(arguments_json)
        .ok()
        .and_then(|args| {
            args.get("document")
                .and_then(|d| d.as_str().map(|d| d == document))
        });
    if named == Some(false) {
        return Err(format!(
            "step {step_key} writes only document {document}, and this call names another document."
        ));
    }
    Ok(())
}

/// The engine result of the `table_write` or `write_document` call at
/// (`step_run_id`, `call_seq`), dispatched on the journaled tool and
/// rebuilt from the store's data-free receipt of its committed write (AD-8;
/// AD-10 as amended 2026-11-24 and 2026-12-01): exactly the result the
/// model received for it, whatever the row's state now. `None` for a call
/// that wrote nothing (refused, failed, never journaled), another tool's
/// call and an unknown step run. Nothing is parsed from journal text or
/// tool output, and no Markdown is read.
pub fn engine_result_of(
    reader: &Reader,
    step_run_id: &str,
    call_seq: i64,
) -> Result<Option<EngineResult>, StoreError> {
    let tool = reader
        .tool_calls(step_run_id)?
        .into_iter()
        .find(|t| t.call_seq == call_seq)
        .map(|t| t.tool);
    match tool.as_deref() {
        Some(TABLE_WRITE) => row_result_of(reader, step_run_id, call_seq),
        Some(WRITE_DOCUMENT) => document_result_of(reader, step_run_id, call_seq),
        _ => Ok(None),
    }
}

/// A `write_document` call's engine result, from the store's data-free
/// receipt (story 3.20).
fn document_result_of(
    reader: &Reader,
    step_run_id: &str,
    call_seq: i64,
) -> Result<Option<EngineResult>, StoreError> {
    Ok(reader
        .document_write_receipt(step_run_id, call_seq)?
        .map(|receipt| {
            EngineResult::document_written(&DocumentWritten {
                document_id: receipt.document_id,
                call_seq: receipt.call_seq,
            })
        }))
}

/// A `table_write` call's engine result, from the store's data-free
/// receipt.
fn row_result_of(
    reader: &Reader,
    step_run_id: &str,
    call_seq: i64,
) -> Result<Option<EngineResult>, StoreError> {
    let Some(receipt) = reader.row_receipt(step_run_id, call_seq)? else {
        return Ok(None);
    };
    let row_id = uuid::Uuid::parse_str(&receipt.row_id).map_err(|e| {
        StoreError::Invalid(format!(
            "the receipt of call {call_seq} of step run {step_run_id} names a row id that is not a UUID: {e}"
        ))
    })?;
    let status = match receipt.op.as_str() {
        "insert" => RowStatus::Inserted,
        "update" => RowStatus::Updated,
        other => {
            return Err(StoreError::Invalid(format!(
                "the receipt of call {call_seq} of step run {step_run_id} records the op `{other}`, which no row write makes"
            )));
        }
    };
    Ok(Some(EngineResult::row_written(&RowWritten {
        row_id,
        version: receipt.version,
        status,
    })))
}

/// The counting key: one tool inside one step (or one step run) of one run.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct StepTool {
    run: String,
    step: String,
    tool: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_testkit::CollectAudit;
    use uuid::Uuid;

    fn seat(seat: &str, run: Uuid, step: &str) -> Actor {
        Actor::Seat {
            seat: seat.to_string(),
            run,
            step: step.to_string(),
        }
    }

    fn call(name: &str) -> ToolCall {
        ToolCall {
            id: "call-1".to_string(),
            name: name.to_string(),
            arguments_json: "{}".to_string(),
        }
    }

    fn manifest(name: &str, max: u32) -> ToolManifest {
        ToolManifest {
            name: name.to_string(),
            class: ActionClass::Read,
            max_uses_per_step: max,
            network: NetworkNeed::None,
        }
    }

    /// Story 3.6: the step's seat is granted `lookup`.
    fn granted() -> StepTools {
        StepTools {
            grants: ["lookup".to_string()].into_iter().collect(),
            seat_team: "core".to_string(),
            table: None,
            document: None,
            net: StepNet::default(),
        }
    }

    fn refused(d: &GateDecision) -> bool {
        matches!(d, GateDecision::Refuse(_))
    }

    #[test]
    fn third_call_past_limit_of_two_is_refused_with_reason_and_audited() {
        let audit = CollectAudit::new();
        let gate = ToolGate::new(vec![manifest("lookup", 2)], audit.clone());
        let a = seat("seat-x", Uuid::now_v7(), "s1");

        assert_eq!(
            gate.check(&a, &granted(), &call("lookup")),
            GateDecision::Allow
        );
        assert_eq!(
            gate.check(&a, &granted(), &call("lookup")),
            GateDecision::Allow
        );
        let third = gate.check(&a, &granted(), &call("lookup"));
        match &third {
            GateDecision::Refuse(reason) => {
                assert!(reason.contains("lookup"), "reason names the tool: {reason}");
                assert!(reason.contains('2'), "reason names the limit: {reason}");
            }
            GateDecision::Allow => panic!("third call must be refused"),
        }

        let events = audit.events();
        let refusals: Vec<_> = events
            .iter()
            .filter(|e| e.action == "toolgate.refused")
            .collect();
        assert_eq!(refusals.len(), 1);
        assert_eq!(refusals[0].actor, a);
        assert!(refusals[0].target.contains("lookup"));
    }

    #[test]
    fn seat_override_replaces_manifest_limit() {
        let audit = CollectAudit::new();
        let mut gate = ToolGate::new(vec![manifest("lookup", 2)], audit.clone());
        gate.set_seat_override("seat-x".to_string(), "lookup".to_string(), 5);
        let a = seat("seat-x", Uuid::now_v7(), "s1");

        for i in 1..=5 {
            assert_eq!(
                gate.check(&a, &granted(), &call("lookup")),
                GateDecision::Allow,
                "call {i}"
            );
        }
        assert!(refused(&gate.check(&a, &granted(), &call("lookup"))));

        // Another seat keeps the manifest's limit.
        let b = seat("seat-y", Uuid::now_v7(), "s1");
        assert_eq!(
            gate.check(&b, &granted(), &call("lookup")),
            GateDecision::Allow
        );
        assert_eq!(
            gate.check(&b, &granted(), &call("lookup")),
            GateDecision::Allow
        );
        assert!(refused(&gate.check(&b, &granted(), &call("lookup"))));
    }

    #[test]
    fn counts_are_per_step() {
        let audit = CollectAudit::new();
        let gate = ToolGate::new(vec![manifest("lookup", 1)], audit.clone());
        let run = Uuid::now_v7();
        let s1 = seat("seat-x", run, "s1");
        let s2 = seat("seat-x", run, "s2");

        assert_eq!(
            gate.check(&s1, &granted(), &call("lookup")),
            GateDecision::Allow
        );
        assert!(refused(&gate.check(&s1, &granted(), &call("lookup"))));
        assert_eq!(
            gate.check(&s2, &granted(), &call("lookup")),
            GateDecision::Allow
        );

        // Same step name in another run is another step.
        let other_run = seat("seat-x", Uuid::now_v7(), "s1");
        assert_eq!(
            gate.check(&other_run, &granted(), &call("lookup")),
            GateDecision::Allow
        );
    }

    #[test]
    fn limit_zero_refuses_first_call() {
        let audit = CollectAudit::new();
        let gate = ToolGate::new(vec![manifest("lookup", 0)], audit.clone());
        let a = seat("seat-x", Uuid::now_v7(), "s1");

        assert!(refused(&gate.check(&a, &granted(), &call("lookup"))));
        assert_eq!(audit.events().len(), 1);
        assert_eq!(audit.events()[0].action, "toolgate.refused");
    }

    #[test]
    fn unknown_tool_is_refused_and_audited() {
        let audit = CollectAudit::new();
        let gate = ToolGate::new(vec![manifest("lookup", 2)], audit.clone());
        let a = seat("seat-x", Uuid::now_v7(), "s1");

        // Review R9: the model's name is never worded or audited raw.
        let label = format!("unknown:{}", am_store::audit::sha256_hex("no_such_tool"));
        match gate.check(&a, &granted(), &call("no_such_tool")) {
            GateDecision::Refuse(reason) => {
                assert!(reason.contains("unknown"), "{reason}");
                assert!(reason.contains(&label), "{reason}");
                assert!(!reason.contains("no_such_tool"), "{reason}");
            }
            GateDecision::Allow => panic!("unknown tool must be refused"),
        }
        let events = audit.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action, "toolgate.refused");
        assert!(events[0].target.contains(&label));
    }

    #[test]
    fn refusals_do_not_consume_a_use_and_stay_refused() {
        let audit = CollectAudit::new();
        let gate = ToolGate::new(vec![manifest("lookup", 2)], audit.clone());
        let a = seat("seat-x", Uuid::now_v7(), "s1");

        assert_eq!(
            gate.check(&a, &granted(), &call("lookup")),
            GateDecision::Allow
        );
        assert_eq!(
            gate.check(&a, &granted(), &call("lookup")),
            GateDecision::Allow
        );
        for _ in 0..3 {
            assert!(refused(&gate.check(&a, &granted(), &call("lookup"))));
        }
        // An unknown-tool refusal in the same step does not touch the count of
        // another tool in a fresh step.
        let b = seat("seat-x", Uuid::now_v7(), "s1");
        assert!(refused(&gate.check(&b, &granted(), &call("nope"))));
        assert_eq!(
            gate.check(&b, &granted(), &call("lookup")),
            GateDecision::Allow
        );
        assert_eq!(
            gate.check(&b, &granted(), &call("lookup")),
            GateDecision::Allow
        );
        assert!(refused(&gate.check(&b, &granted(), &call("lookup"))));

        assert_eq!(
            audit
                .events()
                .iter()
                .filter(|e| e.action == "toolgate.refused")
                .count(),
            5
        );
    }

    #[test]
    fn a_non_seat_actor_cannot_call_tools() {
        let audit = CollectAudit::new();
        let gate = ToolGate::new(vec![manifest("lookup", 2)], audit.clone());
        let sys = Actor::System {
            component: "scheduler".to_string(),
        };
        assert!(refused(&gate.check(&sys, &granted(), &call("lookup"))));
        assert_eq!(audit.events().len(), 1);
    }
}
