//! `agentic accounts probe <account> <model> [--project <folder>]` and
//! `agentic accounts chips [--project <folder>]` (story 2.7; R4, AD-31,
//! AD-35; EXPERIENCE.md "Capability chip", "Test this model").
//!
//! `probe` calls a model on an Account on this Mac twice through
//! `am_engine::probe` (one tool call, one JSON reply judged against a fixed
//! schema) and stores the result in the project's database as the owner,
//! with its `capability.probed` audit entry. The calls go only through the
//! paths `test` uses: a reserved Account's adapter (LM Studio compatible,
//! `local-ollama` native with the window am-engine checks), or a keyless
//! loopback Account through Key use, the own-port refusal and the
//! compatible adapter. Story 4.18d: a cloud (or keyed) Account is probed
//! only as a run may call it (the project not held, its record holding the
//! Account's destination now), with a price and a rate, each call reserved
//! in `probe_spend` before it is sent and settled after; no file fixture
//! goes to it (DR-288). A call that got no answer to judge stores nothing;
//! no model text is printed or kept.
//!
//! Story 2.9: after the two calls, one more per file chip the model's
//! merged facts claim (PDF, images, office files, in that order), each
//! carrying the app's own synthetic fixture (`probe_files`) and passing only
//! when the reply names the fixture's word. A fixture the adapter refuses
//! fails in the adapter's words with nothing sent. A claimed audio chip is
//! not probed (no audio fixture ships yet, DR-281). The file results are
//! stored with the probe, one row per chip.
//!
//! `chips` reads the project's config and, when this Mac has its runtime
//! folder, its stored probes; it sends nothing, reads no key and creates no
//! runtime folder.

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use am_config::user_accounts::LoadedAccounts;
use am_domain::chips::{FileChip, FileProbeFact, ProbeFact, chips as chips_of, file_chips};
use am_domain::local::ContextWindows;
use am_domain::net::{LOCAL_LMSTUDIO, LOCAL_OLLAMA, reserved_local_account};
use am_domain::redaction::shown_model;
use am_domain::routing::ModelChoice;
use am_domain::shell;
use am_domain::{AuditEvent, AuditSink, EgressDirectory, LlmProvider, ProviderError};
use am_engine::probe::{Part, ProbeOutcome};
use am_engine::scheduler::UnsavedStop;
use am_providers::{OllamaNativeProvider, OpenAiCompatProvider};

use super::{
    Blocks, LOCAL_TEST_TOKENS, Stop, checked, key_as_model, local_not_answering, local_server,
    network_error, one_line, probe_prompts, refuse,
};
use crate::runtime::{OpenRequest, owner};

/// The store version that holds `capability_probes`.
const PROBES_VERSION: i64 = 25;

/// The store version that holds `capability_file_probes` (story 2.9).
const FILE_PROBES_VERSION: i64 = 26;

/// No audio fixture ships yet, so a claimed Reads audio chip is not probed.
const AUDIO_NOT_PROBED: &str =
    "Reads audio not probed: no audio fixture ships yet (register DR-281); its chip stays known";

/// Where an Account's calls go, as a probe row records it: `<provider>
/// <base URL>`. A probe counts for the chips only while it still matches.
pub(crate) fn destination(id: &str, accounts: &LoadedAccounts) -> Option<String> {
    if let Some(endpoint) = reserved_local_account(id) {
        let (provider, api) = if id == LOCAL_LMSTUDIO {
            ("lmstudio", "/v1")
        } else {
            ("ollama", "/api")
        };
        return Some(format!("{provider} {endpoint}{api}"));
    }
    let account = accounts.accounts.get(id)?;
    let endpoint =
        super::endpoint_of(&account.provider, account.base_url.as_deref(), "base_url").ok()?;
    Some(format!("{} {}", account.provider, endpoint.base_url))
}

/// The two parts in the words `probe` prints and stores.
fn part_lines(outcome: &ProbeOutcome) -> Vec<String> {
    [
        ("Tool call", &outcome.tool_call),
        ("Schema output", &outcome.schema_output),
    ]
    .into_iter()
    .map(|(what, part)| part_line(what, part))
    .collect()
}

const NOT_DONE: &str = "Nothing was sent and nothing was stored";

/// [`NOT_DONE`] for a cloud Account, refused before its key is read.
const CLOUD_NOT_DONE: &str = "No key was read, nothing was sent and nothing was stored";

/// What a probe calls, once [`target`]'s checks passed.
struct Target {
    id: String,
    model: String,
    loaded: LoadedAccounts,
    reserved: Option<am_domain::Endpoint>,
    confirmed: Option<crate::key_use::Confirmed>,
    /// A cloud (or keyed) Account: probed only as a run may call it.
    cloud: bool,
}

/// What a probe runs over: an open project's store, and this Mac's adapters.
pub(crate) struct Over<'a> {
    pub(crate) places: &'a crate::runtime::Places,
    pub(crate) secrets: &'a Arc<dyn am_domain::SecretStore>,
    pub(crate) egress: &'a super::EgressFactory,
    pub(crate) store: &'a am_store::Store,
    pub(crate) root: &'a Path,
    pub(crate) snapshot: &'a am_config::ConfigSnapshot,
    /// This process's hold after a stop that could not be saved.
    pub(crate) unsaved: &'a UnsavedStop,
}

/// A judged probe, stored. No text of the model's is in it.
pub(crate) struct Found {
    /// `Tool call …` and `Schema output …`, then one a file chip probed.
    pub(crate) lines: Vec<String>,
    /// What was not probed, and why.
    pub(crate) not_probed: Vec<String>,
    /// The chips that read tested now, and those that stay as they were.
    pub(crate) tested: Vec<&'static str>,
    pub(crate) known: Vec<&'static str>,
    /// Both calls passed.
    pub(crate) passed: bool,
    /// The network check's blocks, in words (empty: none).
    pub(crate) blocks: String,
}

/// How a probe ended: what is said whatever came of it (a capped window, a
/// call not settled), and what it found or why nothing was judged.
struct Ran {
    said: Vec<String>,
    found: Result<Found, Stop>,
}

impl From<Stop> for Ran {
    fn from(stop: Stop) -> Ran {
        Ran {
            said: Vec::new(),
            found: Err(stop),
        }
    }
}

/// Story 5.4: "Test this model" on a project the app has open: `accounts
/// probe`'s checks and probe, in its words, with nothing printed.
pub(crate) async fn probe_open(
    over: &Over<'_>,
    id: &str,
    model: &str,
) -> (Vec<String>, Result<Found, String>) {
    let ran = match target(over.places, id, model, over.root) {
        Ok(target) => run(over, target).await,
        Err(stop) => stop.into(),
    };
    let found = ran
        .found
        .map_err(|stop| stop.without_key_as_model(Some(model)).1);
    (ran.said, found)
}

/// `agentic accounts probe`: the checks, the project opened, the probe, and
/// its result printed.
pub(super) async fn probe(
    ctx: &super::AccountsContext,
    id: &str,
    model: &str,
    project: &Path,
    out: &mut dyn Write,
) -> Result<(), Stop> {
    let places = &ctx.places;
    let target = target(places, id, model, project)?;
    // A project waiting for a config migration, or with invalid config, is
    // refused before it is opened too (review C7).
    let root = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    let snapshot = crate::run::snapshot_of(places, &root, project, NOT_DONE)
        .map_err(|e| Stop(crate::cli::EXIT_ERRORS, e))?;
    // Story 12.40: only the server that has the project open knows of its
    // stop that could not be saved. One that does not answer still holds the
    // project, so it is not opened below and nothing is sent.
    if target.cloud
        && let Ok(Some(layout)) =
            crate::runtime::recorded_runtime(places, ctx.identity.as_ref(), &root)
        && crate::stop_hold::unsaved_hold(places, &layout).is_ok_and(|u| u.holds)
    {
        return refuse(format!(
            "the Account '{id}' is not probed: {}. {CLOUD_NOT_DONE}",
            crate::stop_hold::UNSAVED_HOLDS
        ));
    }
    // The project's database holds the result (AD-35): opened as `agentic
    // stop` opens it, before anything is sent.
    let req = OpenRequest {
        root: project.to_path_buf(),
        confirm_move: false,
        take_over: false,
    };
    let opened = crate::runtime::open_project(
        places,
        ctx.identity.as_ref(),
        &req,
        &mut crate::run::NoQuestion,
    )
    .map_err(|e| {
        Stop(
            crate::cli::EXIT_ERRORS,
            format!(
                "cannot open the project {}: {e}. {NOT_DONE}",
                project.display()
            ),
        )
    })?;
    let over = Over {
        places,
        secrets: &ctx.secrets,
        egress: &ctx.egress,
        store: &opened.store,
        root: &root,
        snapshot: &snapshot,
        // No server has the project open, so none holds.
        unsaved: &UnsavedStop::default(),
    };
    let ran = run(&over, target).await;
    for said in &ran.said {
        let _ = writeln!(out, "agentic: {said}");
    }
    let found = ran.found?;
    for line in found.lines.iter().chain(&found.not_probed) {
        let _ = writeln!(out, "{line}");
    }
    let shown = one_line(model);
    if found.known.is_empty() {
        let _ = writeln!(
            out,
            "agentic: {id} › {shown} passed the probe; its {} read tested{}",
            chip_names(&found.tested),
            found.blocks
        );
        Ok(())
    } else {
        let also = if found.tested.is_empty() {
            String::new()
        } else {
            format!("; its {} read tested", chip_names(&found.tested))
        };
        Err(Stop(
            crate::cli::EXIT_ERRORS,
            format!(
                "{id} › {shown} did not pass the probe; its {} {} known (or not known), as before{also}{}",
                chip_names(&found.known),
                if found.known.len() == 1 {
                    "stays"
                } else {
                    "stay"
                },
                found.blocks
            ),
        ))
    }
}

/// Every check of a probe of `model` on the Account `id` made before the
/// project at `project` is opened; each refuses with nothing sent.
fn target(
    places: &crate::runtime::Places,
    id: &str,
    model: &str,
    project: &Path,
) -> Result<Target, Stop> {
    if let Some(words) = key_as_model(model) {
        return refuse(words);
    }
    let (loaded, _) = crate::prices::this_macs_accounts(places);
    let reserved = reserved_local_account(id);
    // Story 4.18d (PR 219 question 1 (a); DR-276, DR-285): a cloud or keyed
    // Account is probed only where a run may call it (the project not held,
    // its record holding the Account's destination now), with a price and
    // a rate, each call reserved in the ledger before it is sent.
    let cloud = reserved.is_none()
        && loaded
            .accounts
            .get(id)
            .is_some_and(|account| !crate::routing::keyless_loopback(account));
    let not_done = NOT_DONE;
    // Story 4.43 (DR-274): a listed Ollama Account is not probed in this
    // version (its window and native API are wired for `test` and runs
    // only); refused before the project is opened or anything is sent.
    if reserved.is_none()
        && loaded
            .accounts
            .get(id)
            .is_some_and(|a| a.provider == crate::accounts::OLLAMA_PROVIDER)
    {
        // The id is a listed Account's, so a config id; the model is any text.
        let instead = match shell::shell_value(model) {
            Some(model) => {
                format!("`agentic accounts test {id} --model {model}` calls it once")
            }
            None => format!(
                "a test call is possible, but {}; check the name {}",
                shell::NO_MODEL_COMMAND,
                shell::shown(model)
            ),
        };
        return refuse(format!(
            "the Account '{id}' is an Ollama Account added on this Mac, and such an Account is not probed in this version; {instead}. {not_done}"
        ));
    }
    // AD-15 Key use for a listed Account (the app's own ports are refused
    // below, for every Account).
    let confirmed = match &reserved {
        Some(_) => None,
        None => Some(checked(places, id)?),
    };
    if !cloud
        && let Some(confirmed) = &confirmed
        && confirmed.key != am_config::KeyState::None
    {
        return refuse(format!(
            "the Account '{id}' is not probed: it has a key, and a keyed Account is probed only as a cloud one. {not_done}"
        ));
    }
    // The app's own ports, refused before the project is opened, so a
    // refused probe creates nothing (review C7).
    let port = match (&reserved, &confirmed) {
        (Some(endpoint), _) => endpoint.port,
        (None, Some(confirmed)) => confirmed.endpoint.port,
        (None, None) => return refuse(format!("the Account '{id}' cannot be probed. {not_done}")),
    };
    let own_ports = match &reserved {
        Some(_) => crate::egress::LocalAccountsOnly::for_this_mac(places).own_ports(),
        None => crate::egress::ProjectDirectory::for_accounts(places).own_ports(),
    };
    if own_ports.contains(&port) {
        return refuse(format!(
            "the Account '{id}' is not called: {}, and an Account never reaches the app itself. {not_done}",
            crate::egress::own_server_words(port)
        ));
    }
    // Story 4.18d: a cloud Account's destination is approved only in the
    // project's runtime folder on this Mac; a project with none has no
    // record, so it is refused before anything is opened (review C7).
    if cloud {
        let has_record = am_config::read_company(project)
            .ok()
            .and_then(|c| c.project_id)
            .is_some_and(|pid| places.base.project(&pid).state_db().exists());
        if !has_record {
            return refuse(format!(
                "the Account '{id}' is not probed: a person has not approved where it sends this project's calls on this Mac (the project has no record here yet). Open the project in the app and review it (Reload), which records where its Accounts send their calls. No key was read, nothing was sent and nothing was stored"
            ));
        }
    }
    Ok(Target {
        id: id.to_string(),
        model: model.to_string(),
        loaded,
        reserved,
        confirmed,
        cloud,
    })
}

/// The adapter a probe's calls go through.
struct Wired {
    provider: Box<dyn LlmProvider>,
    windows: Option<crate::providers::LocalWindows>,
    destination: String,
    /// What a cloud probe's calls are reserved in.
    ledger: Option<Arc<ProbeLedger>>,
}

/// [`Wired`] for `target`; a cloud one only after [`cloud_ledger`]'s checks.
fn wired(over: &Over<'_>, target: &Target, sink: Arc<dyn AuditSink>) -> Result<Wired, Stop> {
    let Over {
        places, snapshot, ..
    } = over;
    let Target {
        id,
        model,
        loaded,
        cloud,
        ..
    } = target;
    let mut probe_ledger: Option<Arc<ProbeLedger>> = None;
    let (provider, windows, destination): (
        Box<dyn LlmProvider>,
        Option<crate::providers::LocalWindows>,
        String,
    ) = match (&target.reserved, &target.confirmed) {
        (Some(_), _) => {
            let directory = crate::egress::LocalAccountsOnly::for_this_mac(places);
            let egress = (over.egress)(Arc::new(directory), sink);
            let destination = destination(id, loaded).unwrap_or_default();
            if id == LOCAL_OLLAMA {
                let windows =
                    crate::providers::LocalWindows::new(egress.clone(), snapshot.capabilities())
                        .with_local_windows(&loaded.accounts);
                let files = crate::providers::file_inputs_policy("ollama", snapshot.capabilities());
                (
                    Box::new(files.apply_ollama(OllamaNativeProvider::local(egress))),
                    Some(windows),
                    destination,
                )
            } else {
                let files =
                    crate::providers::file_inputs_policy("lmstudio", snapshot.capabilities());
                (
                    Box::new(files.apply_compat(OpenAiCompatProvider::lm_studio(egress))),
                    None,
                    destination,
                )
            }
        }
        (None, Some(confirmed)) if *cloud => {
            let ledger = Arc::new(cloud_ledger(over, confirmed, model)?);
            probe_ledger = Some(ledger.clone());
            let directory = crate::egress::ProjectDirectory::for_accounts(places);
            let egress = (over.egress)(Arc::new(directory), sink);
            let account = &confirmed.account;
            let files =
                crate::providers::file_inputs_policy(&account.provider, snapshot.capabilities());
            let adapter: Arc<dyn LlmProvider> = if account.provider
                == crate::accounts::ANTHROPIC_PROVIDER
            {
                Arc::new(files.apply_anthropic(am_providers::AnthropicProvider::new(egress, id)))
            } else {
                let compat = OpenAiCompatProvider::new(egress, id, confirmed.endpoint.call_base());
                let compat = if confirmed.key != am_config::KeyState::None {
                    compat.with_auth(am_domain::AuthRef {
                        scheme: am_domain::AuthScheme::Bearer,
                        account_id: id.to_string(),
                    })
                } else {
                    compat
                };
                Arc::new(
                    crate::providers::output_limit_policy(
                        &account.provider,
                        snapshot.capabilities(),
                    )
                    .apply(files.apply_compat(compat)),
                )
            };
            (
                Box::new(ledger.over(adapter)),
                None,
                format!("{} {}", account.provider, confirmed.endpoint.base_url),
            )
        }
        (None, Some(confirmed)) => {
            let directory = crate::egress::ProjectDirectory::for_accounts(places);
            let egress = (over.egress)(Arc::new(directory), sink);
            let policy = crate::providers::output_limit_policy(
                &confirmed.account.provider,
                snapshot.capabilities(),
            );
            let files = crate::providers::file_inputs_policy(
                &confirmed.account.provider,
                snapshot.capabilities(),
            );
            (
                Box::new(policy.apply(files.apply_compat(OpenAiCompatProvider::new(
                    egress,
                    id,
                    confirmed.endpoint.call_base(),
                )))),
                None,
                format!(
                    "{} {}",
                    confirmed.account.provider, confirmed.endpoint.base_url
                ),
            )
        }
        (None, None) => return refuse(format!("the Account '{id}' cannot be probed. {NOT_DONE}")),
    };
    Ok(Wired {
        provider,
        windows,
        destination,
        ledger: probe_ledger,
    })
}

/// The probe of `target`: its two calls, one more per file chip the model's
/// facts claim, and the result stored.
async fn run(over: &Over<'_>, target: Target) -> Ran {
    // Blocks are kept for the words and written to the project's audit log.
    let blocks = Arc::new(Blocks::default());
    let sink: Arc<dyn AuditSink> = Arc::new(Both(
        blocks.clone(),
        crate::egress::StoreAuditSink::new(over.store.writer()),
    ));
    match wired(over, &target, sink) {
        Ok(wired) => {
            let mut said = Vec::new();
            let found = judge(over, &target, wired, &blocks, &mut said).await;
            Ran { said, found }
        }
        Err(stop) => stop.into(),
    }
}

/// [`run`]'s calls through `wired`; `said` takes what is said whatever comes
/// of them.
async fn judge(
    over: &Over<'_>,
    target: &Target,
    wired: Wired,
    blocks: &Blocks,
    said: &mut Vec<String>,
) -> Result<Found, Stop> {
    let snapshot = over.snapshot;
    let (id, model) = (target.id.as_str(), target.model.as_str());
    let Target {
        loaded,
        reserved,
        cloud,
        ..
    } = target;
    let Wired {
        provider,
        windows,
        destination,
        ledger: probe_ledger,
    } = wired;
    let outcome = am_engine::probe::probe(
        provider.as_ref(),
        model,
        LOCAL_TEST_TOKENS,
        &probe_prompts(),
        windows.as_ref().map(|w| w as &dyn ContextWindows),
    )
    .await;
    // A capped window or a lowered reply budget is said, as `test` says it,
    // also when a later call got no answer (review round 2).
    let warnings = match &outcome {
        Ok(outcome) => &outcome.warnings,
        Err(e) => &e.warnings,
    };
    said.extend(warnings.iter().map(|w| one_line(w)));
    // Story 2.9: the file chips the model's merged facts claim.
    let claimed = crate::routing::provider_of(id, loaded)
        .and_then(|p| am_config::merged_file_inputs(p, model, snapshot.capabilities()))
        .map(|m| m.file_facts())
        .unwrap_or_default();
    let claims = |chip: FileChip| claimed.of(chip).is_some_and(|f| f.value);
    let mut files: Vec<(FileChip, Part)> = Vec::new();
    let mut not_probed: Vec<String> = Vec::new();
    for fixture in &super::probe_files::PROBE_FILES {
        if !claims(fixture.chip) {
            continue;
        }
        // Story 4.18d (DR-288): no file part goes to a model off this Mac
        // until the two-step folder confirmation, the app's own fixture
        // included; the chip stays as it was.
        if *cloud {
            not_probed.push(format!(
                "{} not probed: the app sends no file to a model off this Mac until the two-step folder confirmation (DR-288); its chip stays as it was.",
                fixture.chip.label()
            ));
            continue;
        }
        let part = am_engine::probe::file_probe(
            provider.as_ref(),
            model,
            LOCAL_TEST_TOKENS,
            &super::file_prompt(),
            fixture.data(),
            fixture.word,
            probe_prompts().unchecked,
            windows.as_ref().map(|w| w as &dyn ContextWindows),
        )
        .await;
        match part {
            Ok(part) => files.push((fixture.chip, part)),
            // Nothing judged on any call: nothing is stored (2.7).
            Err(e) => return refuse(not_judged(id, model, reserved, &e, blocks)),
        }
    }
    for e in probe_ledger
        .as_ref()
        .map(|l| l.settle_errors())
        .unwrap_or_default()
    {
        said.push(format!(
            "a probe call was not settled ({}); it counts at its full reservation toward the company week.",
            one_line(&e)
        ));
    }
    // Story 4.49: a wrong key, no such model or no credit says nothing about
    // the model's chips, so nothing is stored.
    if let Some(words) = probe_ledger.as_ref().and_then(|l| l.refused.get()) {
        return refuse(format!("{words}; nothing was stored"));
    }
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(e) => return refuse(not_judged(id, model, reserved, &e.error, blocks)),
    };
    let mut lines = part_lines(&outcome);
    let why = (!outcome.passed()).then(|| {
        lines
            .iter()
            .filter(|l| l.contains(" failed: "))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    });
    let file_lines: Vec<String> = files
        .iter()
        .map(|(chip, part)| part_line(chip.label(), part))
        .collect();
    let file_rows = files
        .iter()
        .zip(&file_lines)
        .map(|((chip, part), line)| am_store::FileProbe {
            chip: chip.as_str().to_string(),
            passed: *part == Part::Passed,
            why: (*part != Part::Passed).then(|| line.clone()),
        })
        .collect();
    over.store
        .writer()
        .exec(
            owner(),
            am_store::WriteCommand::RecordProbe {
                account_id: id.to_string(),
                model: model.to_string(),
                destination,
                tool_call_passed: outcome.tool_call == Part::Passed,
                schema_output_passed: outcome.schema_output == Part::Passed,
                why,
                files: file_rows,
            },
        )
        .map_err(|e| {
            Stop(
                crate::cli::EXIT_ERRORS,
                format!("the probe's result could not be stored: {e}"),
            )
        })?;
    lines.extend(file_lines);
    if claims(FileChip::Audio) {
        not_probed.push(format!("{AUDIO_NOT_PROBED}."));
    }
    let mut tested: Vec<&'static str> = Vec::new();
    let mut known: Vec<&'static str> = Vec::new();
    for name in ["Tools", "Structured output"] {
        if outcome.passed() {
            tested.push(name);
        } else {
            known.push(name);
        }
    }
    for (chip, part) in &files {
        if *part == Part::Passed {
            tested.push(chip.label());
        } else {
            known.push(chip.label());
        }
    }
    Ok(Found {
        lines,
        not_probed,
        tested,
        known,
        passed: outcome.passed(),
        blocks: block_words(blocks),
    })
}

/// Story 4.18d: the terms each call of a cloud probe is reserved at.
struct ProbeLedger {
    writer: am_store::Writer,
    account: String,
    model: String,
    price: am_domain::money::CallPrice,
    rate: am_domain::money::Rate,
    timezone: jiff::tz::TimeZone,
    week_start: jiff::civil::Weekday,
    company_week: Option<i64>,
    /// Review round 1 (low 1): each settle the store refused, said after
    /// the probe without dropping the call's outcome.
    settle_errors: std::sync::Mutex<Vec<String>>,
    provider: String,
    /// Story 4.49: the plain sentence of a call the provider refused for
    /// the key, the model or the credit.
    refused: std::sync::OnceLock<String>,
    /// Story 12.40: asked before each call is reserved and again before it is
    /// sent; the writer knows of a saved stop only.
    unsaved: UnsavedStop,
}

impl ProbeLedger {
    fn over(self: &Arc<Self>, inner: Arc<dyn LlmProvider>) -> Ledgered {
        Ledgered {
            inner,
            ledger: self.clone(),
        }
    }

    fn settle_errors(&self) -> Vec<String> {
        self.settle_errors
            .lock()
            .map(|e| e.clone())
            .unwrap_or_default()
    }
}

/// Story 4.18d (PR 219 question 1 (a); DR-276, DR-285; AD-9, AD-15 *Key
/// use*, AD-17): the checks a probe of a cloud Account passes after the
/// project is opened, each refusing with no Keychain read and nothing
/// sent: the project is not held; its record holds the Account's
/// destination as it is now; (provider, model) has a price; the company
/// currency has a rate; a keyed Account's key is in the Keychain (its
/// presence only, as `test` reads it).
fn cloud_ledger(
    over: &Over<'_>,
    confirmed: &crate::key_use::Confirmed,
    model: &str,
) -> Result<ProbeLedger, Stop> {
    let Over {
        places,
        store,
        root,
        snapshot,
        ..
    } = over;
    let id = confirmed.account.id.as_str();
    let not_done = CLOUD_NOT_DONE;
    let stop = |words: String| Stop(crate::cli::EXIT_ERRORS, words);
    // Review round 1 (low 3; AD-20): no paid probe while Stop everything
    // holds (the writer refuses its reservation too). Story 12.40: nor while
    // a stop that could not be saved does.
    let stopped = store.reader().and_then(|r| r.global_stop()).map_err(|e| {
        stop(format!(
            "the Stop everything flag cannot be read ({e}). {not_done}"
        ))
    })?;
    let release = "Stop everything holds; release it with `agentic stop --release`";
    let held = match (stopped.is_some(), over.unsaved.holds()) {
        (false, false) => None,
        (true, false) => Some(release.to_string()),
        (false, true) => Some(crate::stop_hold::UNSAVED_HOLDS.to_string()),
        (true, true) => Some(format!("{release}; {}", crate::stop_hold::UNSAVED_TOO)),
    };
    if let Some(held) = held {
        return Err(stop(format!(
            "the Account '{id}' is not probed: {held}. {not_done}"
        )));
    }
    crate::grant_hold::check_all(store, places, root, snapshot, not_done)
        .map_err(|held| stop(format!("the Account '{id}' is not probed: {held}")))?;
    let pinned = crate::run::PinnedAccounts::read(places, store);
    let wanted = am_config::ModelRef {
        account: id.to_string(),
        model: model.to_string(),
    };
    let place = crate::prices::locality(&pinned.loaded, "", &wanted, not_done).map_err(stop)?;
    if let Err(why) = crate::providers::callable(&place, &pinned.approved) {
        return Err(stop(crate::providers::not_callable_words(
            "the probe",
            &wanted,
            &why,
            not_done,
        )));
    }
    // Review round 1 (low 5): the adapter is built on `confirmed`'s
    // endpoint, read apart from the record check's; it must be the one the
    // check passed.
    match &place {
        crate::prices::Place::Listed { endpoint, .. } => {
            same_destination(id, endpoint, &confirmed.endpoint).map_err(stop)?;
        }
        crate::prices::Place::Reserved => {
            return Err(stop(format!(
                "the Account '{id}' cannot be probed as a cloud one. {not_done}"
            )));
        }
    }
    let provider = confirmed.account.provider.as_str();
    let (price, money) = terms(snapshot, provider, model, not_done).map_err(|why| match why {
        NoTerms::Price { why, fix } => stop(format!(
            "the probe of the model `{}` on the cloud Account '{id}' (provider `{provider}`) cannot be reserved (AD-9): {why}; {fix}. {not_done}",
            one_line(model)
        )),
        NoTerms::Money(words) => stop(words),
        NoTerms::Rate { currency, fix } => stop(format!(
            "the probe on the cloud Account '{id}' cannot be priced in {currency} (AD-9): {fix}. {not_done}"
        )),
    })?;
    if confirmed.key != am_config::KeyState::None {
        match over.secrets.exists(id) {
            Ok(true) => {}
            Ok(false) => {
                return Err(stop(format!(
                    "the Account '{id}' has no key in Keychain on this Mac, so nothing was sent and nothing was stored"
                )));
            }
            Err(e) => {
                return Err(stop(format!(
                    "the Keychain cannot be read ({e}); nothing was sent and nothing was stored"
                )));
            }
        }
    }
    Ok(ProbeLedger {
        writer: store.writer(),
        account: id.to_string(),
        model: model.to_string(),
        price,
        rate: money.rate,
        timezone: money.timezone,
        week_start: money.week_start,
        company_week: money.budgets.company_week,
        settle_errors: std::sync::Mutex::new(Vec::new()),
        provider: provider.to_string(),
        refused: std::sync::OnceLock::new(),
        unsaved: over.unsaved.clone(),
    })
}

/// Why a cloud probe's calls cannot be reserved.
enum NoTerms {
    Price {
        why: String,
        fix: String,
    },
    /// The company's timezone or week cannot be used.
    Money(String),
    Rate {
        currency: String,
        fix: String,
    },
}

/// The price and the money each call of a cloud probe is reserved at.
fn terms(
    snapshot: &am_config::ConfigSnapshot,
    provider: &str,
    model: &str,
    not_done: &str,
) -> Result<(am_domain::money::CallPrice, am_engine::run::RunMoney), NoTerms> {
    let price = snapshot
        .prices()
        .models
        .iter()
        .find(|p| p.provider == provider && p.model == model)
        .map(|p| am_domain::money::CallPrice {
            input_micro_usd_per_mtok: p.input_micros_per_mtok,
            output_micro_usd_per_mtok: p.output_micros_per_mtok,
            local: false,
        })
        .ok_or_else(|| {
            let (why, fix) = crate::prices::no_price(snapshot, provider, &one_line(model));
            NoTerms::Price { why, fix }
        })?;
    // A probe has no seat, so no seat's Sources are looked at.
    let money = crate::prices::run_money(snapshot, None, None, not_done).map_err(NoTerms::Money)?;
    if money.rate.company_micro_per_usd.is_none() {
        let currency = money.rate.currency;
        return Err(NoTerms::Rate {
            fix: format!(
                "models/prices.yaml has no `rates` entry for it; add `rates:` with `- currency: {currency}` and `per_usd:`"
            ),
            currency,
        });
    }
    Ok((price, money))
}

/// Story 5.4: what "Test this model" costs at most on a cloud Account of
/// `provider`, in words: both calls at what [`Ledgered`] reserves for them,
/// rounded up to 0.01 (a bound, never an estimate); or why it cannot be
/// tested.
pub(crate) fn most_words(
    snapshot: &am_config::ConfigSnapshot,
    provider: &str,
    model: &str,
) -> Result<String, String> {
    let (price, money) = terms(snapshot, provider, model, "").map_err(|why| {
        let words = match why {
            NoTerms::Price { why, fix } => format!("{why}; {fix}"),
            NoTerms::Money(words) => words,
            NoTerms::Rate { currency, fix } => format!("it has no price in {currency}: {fix}"),
        };
        format!(
            "This model cannot be tested: {}.",
            words.trim_end_matches(['.', ' '])
        )
    })?;
    let mut micro: i64 = 0;
    for input in am_engine::probe::counted_input_tokens(model, LOCAL_TEST_TOKENS, &probe_prompts())
    {
        let call = am_domain::money::cost(&price, &money.rate, input, u64::from(LOCAL_TEST_TOKENS))
            .map_err(|e| format!("This model cannot be tested: {e}."))?;
        micro = micro.saturating_add(call.company_micro);
    }
    let cents = micro.div_euclid(10_000) + i64::from(micro.rem_euclid(10_000) != 0);
    Ok(format!(
        "Up to {}.{:02} {}",
        cents / 100,
        cents % 100,
        money.rate.currency
    ))
}

/// Review round 1 (low 5): `adapter` (where the probe's calls would go) is
/// `checked` (the endpoint the record check passed), or the probe is
/// refused with nothing sent.
fn same_destination(
    id: &str,
    checked: &crate::accounts::AccountEndpoint,
    adapter: &crate::accounts::AccountEndpoint,
) -> Result<(), String> {
    if checked == adapter {
        return Ok(());
    }
    Err(format!(
        "the Account '{id}' is not probed: this Mac's Accounts file changed while the probe started (checked {}, now {}); run the probe again. No key was read, nothing was sent and nothing was stored",
        checked.base_url, adapter.base_url
    ))
}

/// Story 4.18d: a cloud probe's provider. Each call is reserved in
/// `probe_spend` by the owner before it is sent (refused over the company
/// week, with nothing sent) and settled after from the reply's usage, or
/// at the reservation when there is none (a failed call counts in full; one
/// that a stop kept from being sent counts nothing).
/// It reports every model off this Mac.
struct Ledgered {
    inner: Arc<dyn LlmProvider>,
    ledger: Arc<ProbeLedger>,
}

impl LlmProvider for Ledgered {
    fn account_id(&self) -> String {
        self.inner.account_id()
    }
    fn capabilities(&self, model: &str) -> am_domain::ModelCapabilities {
        self.inner.capabilities(model)
    }
    fn check_file_parts(&self, request: &am_domain::ChatRequest) -> Result<(), ProviderError> {
        self.inner.check_file_parts(request)
    }
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        true
    }
    fn stream(
        &self,
        request: am_domain::ChatRequest,
        cancel: Arc<dyn am_domain::CancelSignal>,
        sink: Arc<dyn am_domain::EventSink>,
    ) -> am_domain::BoxFuture<Result<am_domain::ChatOutcome, ProviderError>> {
        let inner = self.inner.clone();
        let ledger = self.ledger.clone();
        Box::pin(async move {
            if ledger.unsaved.holds() {
                return Err(ProviderError::Egress(format!(
                    "the probe's call was not reserved, so nothing was sent: {}",
                    crate::stop_hold::UNSAVED_HOLDS
                )));
            }
            let call_id = am_store::new_id();
            let at = jiff::Timestamp::now();
            let week = am_domain::week::budget_week(at, &ledger.timezone, ledger.week_start).key();
            let month = am_domain::week::budget_month(at, &ledger.timezone);
            ledger
                .writer
                .exec(
                    owner(),
                    am_store::WriteCommand::ReserveProbeCall {
                        call_id: call_id.clone(),
                        account_id: ledger.account.clone(),
                        model: ledger.model.clone(),
                        price: ledger.price.clone(),
                        rate: ledger.rate.clone(),
                        counted_input_tokens: am_engine::count::prompt_tokens(&request),
                        max_output_tokens: request.max_output_tokens,
                        week,
                        month,
                        company_week: ledger.company_week,
                    },
                )
                .map_err(|e| {
                    ProviderError::Egress(format!(
                        "the probe's call was not reserved, so nothing was sent: {e}"
                    ))
                })?;
            // The reservation may have waited behind a stop whose write
            // failed, so the hold is asked again before the call is sent.
            let unsent = ledger.unsaved.holds();
            let outcome = if unsent {
                Err(ProviderError::Egress(format!(
                    "the probe's call was not sent: {}",
                    crate::stop_hold::UNSAVED_HOLDS
                )))
            } else {
                inner.stream(request, cancel, sink).await
            };
            if let Err(e) = &outcome
                && let Some(words) = super::error_words::known_words(
                    &ledger.provider,
                    &ledger.account,
                    &ledger.model,
                    e,
                )
            {
                // The first is kept; a later call says the same.
                let _ = ledger.refused.set(words);
            }
            // A call that was not sent cost nothing.
            let usage = if unsent {
                Some(am_domain::Usage {
                    input_tokens: 0,
                    output_tokens: 0,
                })
            } else {
                outcome.as_ref().ok().and_then(|o| o.usage)
            };
            // Review round 1 (low 1): a settle the store refuses leaves the
            // reservation counted in full; it is said, and the call's
            // outcome is kept.
            if let Err(e) = ledger.writer.exec(
                owner(),
                am_store::WriteCommand::SettleProbeCall { call_id, usage },
            ) && let Ok(mut errors) = ledger.settle_errors.lock()
            {
                errors.push(e.to_string());
            }
            outcome
        })
    }
}

/// One part in the words `probe` prints and stores: `<what> passed` or
/// `<what> failed: <why>.`.
fn part_line(what: &str, part: &Part) -> String {
    match part {
        Part::Passed => format!("{what} passed"),
        Part::Failed(why) => format!("{what} failed: {}.", why.trim_end_matches('.')),
    }
}

/// `Tools and Structured output chips`, `Reads images chip`.
pub(crate) fn chip_names(names: &[&str]) -> String {
    let joined = match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    if names.len() == 1 {
        format!("{joined} chip")
    } else {
        format!("{joined} chips")
    }
}

/// Why nothing was judged (and nothing stored), in `test`'s words.
fn not_judged(
    id: &str,
    model: &str,
    reserved: &Option<am_domain::Endpoint>,
    e: &ProviderError,
    blocks: &Blocks,
) -> String {
    if let ProviderError::Network(cause) = e
        && cause.starts_with(&network_error())
    {
        let cause = one_line(
            cause
                .strip_prefix(network_error().as_str())
                .unwrap_or(cause),
        );
        let how = format!(
            ": it refused the connection, timed out or sent nothing ({cause}); nothing was stored{}",
            block_words(blocks)
        );
        return match reserved {
            Some(endpoint) => local_not_answering(id, endpoint, &local_server(id, endpoint), &how),
            None => format!("the local model server of the Account '{id}' is not answering{how}"),
        };
    }
    let memory = e.memory_words(id).map(|w| format!(" ({w})"));
    format!(
        "the probe of the Account '{id}' (model {}) got no answer to judge{}: {}; nothing was stored{}",
        one_line(model),
        memory.unwrap_or_default(),
        one_line(&super::error_words::readable(e)),
        block_words(blocks)
    )
}

/// The egress client's events go to both sinks: kept for the words, and
/// written to the project's audit log.
struct Both(Arc<Blocks>, crate::egress::StoreAuditSink);

impl AuditSink for Both {
    fn record(&self, event: AuditEvent) {
        self.0.record(event.clone());
        self.1.record(event);
    }
}

/// Each block's destination and reason; it is in the project's audit log.
fn block_words(blocks: &Blocks) -> String {
    let mut words = String::new();
    for event in &blocks.blocked() {
        let arg = |k: &str| event.args.get(k).map(String::as_str).unwrap_or("?");
        words.push_str(&one_line(&format!(
            ". The app's network check blocked {}://{}:{} ({}); the block is in the project's audit log",
            arg("scheme"),
            arg("host"),
            arg("port"),
            arg("reason"),
        )));
    }
    words
}

/// `chips`: every configured Account › model pair of the project, then its
/// four chips, one per line.
pub(super) fn chips(
    ctx: &super::AccountsContext,
    project: &Path,
    out: &mut dyn Write,
) -> Result<(), Stop> {
    let places = &ctx.places;
    let not_done = "No chip was shown";
    let root = project.canonicalize().map_err(|e| {
        Stop(
            crate::cli::EXIT_ERRORS,
            format!(
                "the project folder {} cannot be read: {e}",
                project.display()
            ),
        )
    })?;
    let snapshot = crate::run::snapshot_of(places, &root, project, not_done)
        .map_err(|e| Stop(crate::cli::EXIT_ERRORS, e))?;
    let (loaded, _) = crate::prices::this_macs_accounts(places);
    let facts = crate::routing::facts(&snapshot, &loaded, None);
    // Stored probes, only when this Mac already has the runtime folder.
    let layout = crate::runtime::recorded_runtime(places, ctx.identity.as_ref(), &root)
        .map_err(|e| Stop(crate::cli::EXIT_ERRORS, format!("{e}. {not_done}")))?;
    let mut probes = Vec::new();
    let mut file_probes = Vec::new();
    if let Some(layout) = layout
        && layout.state_db().is_file()
    {
        let reader = am_store::Reader::open(&layout.state_db()).map_err(|e| {
            Stop(
                crate::cli::EXIT_ERRORS,
                format!("cannot read the project's database: {e}"),
            )
        })?;
        if reader.schema_version().unwrap_or(0) >= PROBES_VERSION {
            probes = reader.latest_probes().map_err(|e| {
                Stop(
                    crate::cli::EXIT_ERRORS,
                    format!("cannot read the project's probes: {e}"),
                )
            })?;
        }
        if reader.schema_version().unwrap_or(0) >= FILE_PROBES_VERSION {
            file_probes = reader.latest_file_probes().map_err(|e| {
                Stop(
                    crate::cli::EXIT_ERRORS,
                    format!("cannot read the project's file probes: {e}"),
                )
            })?;
        }
    }
    let mut pairs: Vec<ModelChoice> = Vec::new();
    for seat in snapshot.seats().values() {
        for m in seat.model.iter().chain(seat.fallback.iter()) {
            pairs.push(ModelChoice::new(&m.account, &m.model));
        }
    }
    if let Some(m) = &snapshot.company().default_model {
        pairs.push(ModelChoice::new(&m.account, &m.model));
    }
    let mut seen = std::collections::BTreeSet::new();
    pairs.retain(|c| seen.insert((c.account.clone(), c.model.clone())));
    let zone = display_zone();
    for pair in &pairs {
        let model_facts = crate::routing::provider_of(&pair.account, &loaded)
            .and_then(|p| am_config::merged_capability(p, &pair.model, snapshot.capabilities()))
            .map(|m| m.facts())
            .unwrap_or_default();
        let destination = destination(&pair.account, &loaded).unwrap_or_default();
        let probe = probes
            .iter()
            .find(|p| p.account_id == pair.account && p.model == pair.model)
            .map(|p| ProbeFact {
                passed: p.passed,
                date: local_date(&p.probed_at, &zone),
                destination: p.destination.clone(),
            });
        let cost = am_domain::routing::cost_of(pair, &facts);
        let _ = writeln!(
            out,
            "{} › {}",
            one_line(&pair.account),
            one_line(&shown_model(&pair.model))
        );
        for chip in chips_of(&model_facts, &cost, probe.as_ref(), &destination) {
            let _ = writeln!(out, "  {}", chip.words());
        }
        // Story 2.9: the four file chips.
        let file_facts = crate::routing::provider_of(&pair.account, &loaded)
            .and_then(|p| am_config::merged_file_inputs(p, &pair.model, snapshot.capabilities()))
            .map(|m| m.file_facts())
            .unwrap_or_default();
        let file_probe_facts: Vec<FileProbeFact> = file_probes
            .iter()
            .filter(|p| p.account_id == pair.account && p.model == pair.model)
            .filter_map(|p| {
                Some(FileProbeFact {
                    chip: FileChip::parse(&p.chip)?,
                    passed: p.passed,
                    date: local_date(&p.probed_at, &zone),
                    destination: p.destination.clone(),
                })
            })
            .collect();
        for chip in file_chips(&file_facts, &file_probe_facts, &destination) {
            let _ = writeln!(out, "  {}", chip.words());
        }
    }
    Ok(())
}

/// The zone dates are shown in: this Mac's system zone, as the owner reads
/// the day (a test may fix it).
pub(crate) fn display_zone() -> jiff::tz::TimeZone {
    #[cfg(feature = "test-support")]
    if let Some(zone) = crate::runtime::testing::display_zone_override() {
        return zone;
    }
    jiff::tz::TimeZone::system()
}

/// A stored UTC time's date in `zone`; the stored text's date if it does
/// not parse.
pub(crate) fn local_date(at: &str, zone: &jiff::tz::TimeZone) -> String {
    at.parse::<jiff::Timestamp>()
        .map(|t| t.to_zoned_datetime(zone.clone()).date().to_string())
        .unwrap_or_else(|_| at.chars().take(10).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::AccountEndpoint;

    fn at(host: &str, base_url: &str) -> AccountEndpoint {
        AccountEndpoint {
            scheme: "https",
            host: host.to_string(),
            port: 443,
            base_url: base_url.to_string(),
            loopback: false,
            own: true,
        }
    }

    /// Review round 1 (low 5): the adapter is built only on the endpoint
    /// the record check passed; another one is refused, naming both.
    #[test]
    fn an_adapter_endpoint_other_than_the_checked_one_is_refused() {
        let checked = at("api.example.com", "https://api.example.com/v1");
        assert!(same_destination("cloud", &checked, &checked.clone()).is_ok());
        let words = same_destination(
            "cloud",
            &checked,
            &at("other.example.com", "https://other.example.com/v1"),
        )
        .expect_err("another endpoint");
        for word in [
            "cloud",
            "api.example.com",
            "other.example.com",
            "nothing was sent",
        ] {
            assert!(words.contains(word), "{word}: {words}");
        }
        let path = same_destination(
            "cloud",
            &checked,
            &at("api.example.com", "https://api.example.com/v2"),
        );
        assert!(path.is_err(), "another path");
        // Verify-only review (test gap 3): a trailing slash or another
        // letter case is another endpoint, refused, never normalised here.
        let slash = same_destination(
            "cloud",
            &checked,
            &at("api.example.com", "https://api.example.com/v1/"),
        );
        assert!(slash.is_err(), "a trailing slash");
        let case = same_destination(
            "cloud",
            &checked,
            &at("API.example.com", "https://API.example.com/v1"),
        );
        assert!(case.is_err(), "another letter case");
    }
}
