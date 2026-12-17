//! The providers of `agentic run` and `agentic gate`'s continuation (story
//! 2.6, R3; AD-9, AD-12, AD-15 *Key use*, AD-16; owner Q1, Q2; DR-092,
//! DR-107, DR-185).
//!
//! - [`wired_providers`] is the binary's factory. It builds one egress
//!   client per run over the project's [`ProjectDirectory`], the store's
//!   [`StoreAuditSink`] and [`NoKeyInRuns`], a `SecretStore` that refuses
//!   every call: no run reads a key before epic 4 story 18 (Q2(a)). Each
//!   step's provider is the existing OpenAI-compatible adapter on that
//!   client, built once at plan time on the endpoint the step was priced on
//!   (DR-185), its requests naming the seat (AD-12).
//! - Only a reserved local Account (`local-lmstudio`, `local-ollama`) or a
//!   keyless `openai-compatible` Account at `http://127.0.0.1:<port>` is
//!   called. Every other Account, a keyed loopback one included, is refused
//!   in words naming 4.18 before any run row, provider, Keychain read or
//!   request ([`cloud_refusal`]).
//! - A keyless Account passes AD-15's Key-use check at plan time, against
//!   the Accounts file bytes the run pinned.
//! - Since story 3.8 a run calls the seat's own model (or the company
//!   default) and then its fallbacks, each link wired here and journaled as
//!   a destination; a cloud fallback is left out until 4.18 (Q4).
//! - [`fixed`] is the tests' seam: fakes by Account › Model, planned with no
//!   refusal, pin or destination.
//! - Story 3.10 (AD-27, AD-31; plan D12): a wired run reads each reserved
//!   local link's context window before each try ([`LocalWindows`], over
//!   `am_providers::local::context_window` on the run's egress client, with
//!   the pinned snapshot's `models/capabilities.yaml` `context_window` as
//!   its declared fallback); [`fixed_with_discovery`] is the tests' seam for
//!   it (fake calls, a fake egress for the window read). [`fixed`] checks
//!   no window.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use am_config::{Capabilities, KeyState, ModelRef};
use am_domain::local::{ContextWindows, WindowRead};
use am_domain::net::{EgressDirectory, LOCAL_LMSTUDIO, LOCAL_OLLAMA, reserved_local_account};
use am_domain::{
    AuditSink, BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EgressClient, EgressError,
    EventSink, LlmProvider, ModelCapabilities, OutputLimitField, ProviderError, RawStreamSink,
    SecretError, SecretStore, SecretString,
};
use am_providers::{AnthropicProvider, OllamaNativeProvider, OpenAiCompatProvider};
use am_store::RunDestination;

use crate::egress::{ProjectDirectory, StoreAuditSink};
use crate::prices::Place;
use crate::runtime::Places;

/// A seat's model to the provider that serves it, or a refusal in words
/// (the tests' fakes, through [`fixed`]).
pub type Providers = Arc<dyn Fn(&ModelRef) -> Result<Arc<dyn LlmProvider>, String> + Send + Sync>;

/// How the binary's factory makes a run's egress client from the run's
/// directory, the store it is handed ([`NoKeyInRuns`]) and the project's
/// audit sink. The binary passes `am_net::NetEgress::new`; tests pass a
/// fake.
pub type RunEgress = Arc<
    dyn Fn(
            Arc<dyn EgressDirectory>,
            Arc<dyn SecretStore>,
            Arc<dyn AuditSink>,
        ) -> Arc<dyn EgressClient>
        + Send
        + Sync,
>;

/// What a run's providers are built from, once the project is open.
pub struct RunWiring {
    pub(crate) places: Places,
    /// The project folder (canonical).
    pub(crate) root: std::path::PathBuf,
    /// The project store's writer: the egress client's audit sink.
    pub(crate) writer: am_store::Writer,
    /// Story 3.26: the raw-stream sink for this run (smoke project only),
    /// already scoped to the project's journal.
    pub(crate) raw_stream: Option<Arc<dyn RawStreamSink>>,
    /// Story 4.25 (AD-19): the local Accounts' call limits from the
    /// Accounts file the run pinned, for the egress client's idle limit.
    pub(crate) call_limits: BTreeMap<String, Duration>,
}

/// One run's providers.
pub enum RunProviders {
    /// The tests' fakes by Account › Model.
    Fixed(Providers),
    /// Story 3.10: the tests' fakes, with the reserved local links' windows
    /// read on this egress client (a fake replaying the recorded servers).
    FixedChecked(Providers, Arc<dyn EgressClient>),
    /// The binary's: the adapters on this egress client, and the raw-stream
    /// sink a reserved local Account's adapter may be given (story 3.26).
    Wired(Arc<dyn EgressClient>, Option<Arc<dyn RawStreamSink>>),
}

/// Builds a run's providers once the project is open.
pub type ProvidersFactory = Arc<dyn Fn(&RunWiring) -> Result<RunProviders, String> + Send + Sync>;

/// The tests' providers, by Account › Model, whatever the seat and
/// endpoint. A run on them is planned as before story 2.6: no cloud
/// refusal, no pin and no destination. Only [`wired_providers`] is the
/// production path.
pub fn fixed(providers: Providers) -> ProvidersFactory {
    Arc::new(move |_wiring: &RunWiring| Ok(RunProviders::Fixed(providers.clone())))
}

/// Story 3.10: [`fixed`], with each reserved local link's context window
/// read on `egress` before each try, as a wired run reads it (the tests'
/// seam: the calls go to the fakes, the window reads to `egress`).
pub fn fixed_with_discovery(
    providers: Providers,
    egress: Arc<dyn EgressClient>,
) -> ProvidersFactory {
    Arc::new(move |_wiring: &RunWiring| {
        Ok(RunProviders::FixedChecked(
            providers.clone(),
            egress.clone(),
        ))
    })
}

impl RunProviders {
    /// Story 3.10: the window reader of a run on these providers and the
    /// pinned snapshot's capabilities, with this Mac's `local_windows`
    /// (story 4.20); `None` for [`fixed`]'s.
    pub(crate) fn windows(
        &self,
        capabilities: &Capabilities,
        accounts: &am_config::UserAccounts,
    ) -> Option<Arc<dyn ContextWindows>> {
        let egress = match self {
            RunProviders::Fixed(_) => return None,
            RunProviders::FixedChecked(_, egress) | RunProviders::Wired(egress, _) => egress,
        };
        Some(Arc::new(
            LocalWindows::new(egress.clone(), capabilities).with_local_windows(accounts),
        ))
    }
}

/// Story 3.10 (AD-31; plan D12 to D16): the engine's context-window port
/// for a run: `am_providers::local::context_window` on the run's egress
/// client for the two reserved local Accounts (every other Account is
/// `NotChecked`, nothing requested), with the pinned snapshot's
/// `models/capabilities.yaml` `context_window` of the model as the declared
/// window the chain caps at 4,096.
pub struct LocalWindows {
    egress: Arc<dyn EgressClient>,
    declared: BTreeMap<(String, String), u32>,
    /// Story 4.20: the Accounts file's `local_windows`, by built-in id.
    local: BTreeMap<String, u32>,
}

impl LocalWindows {
    pub fn new(egress: Arc<dyn EgressClient>, capabilities: &Capabilities) -> LocalWindows {
        let mut declared = BTreeMap::new();
        for (account, provider) in [(LOCAL_LMSTUDIO, "lmstudio"), (LOCAL_OLLAMA, "ollama")] {
            for m in capabilities
                .models
                .iter()
                .filter(|m| m.provider == provider)
            {
                if let Some(w) = m.context_window.and_then(|w| u32::try_from(w).ok()) {
                    declared.insert((account.to_string(), m.model.clone()), w);
                }
            }
        }
        LocalWindows {
            egress,
            declared,
            local: BTreeMap::new(),
        }
    }

    /// Story 4.20 (AD-31): the window a model that is not loaded is loaded
    /// at, per built-in local Account, from this Mac's Accounts file.
    pub fn with_local_windows(mut self, accounts: &am_config::UserAccounts) -> LocalWindows {
        // Review round 2 (owner, 2026-12-04): only `local-ollama` has one.
        if let Some(w) = accounts.local_window(LOCAL_OLLAMA) {
            self.local.insert(LOCAL_OLLAMA.to_string(), w);
        }
        self
    }
}

impl ContextWindows for LocalWindows {
    fn window(&self, account: String, model: String) -> BoxFuture<WindowRead> {
        let egress = self.egress.clone();
        let declared = self
            .declared
            .get(&(account.clone(), model.clone()))
            .copied();
        let local = self.local.get(&account).copied();
        Box::pin(async move {
            am_providers::local::context_window_at(
                egress,
                &account,
                &model,
                declared,
                local,
                am_providers::local::Limits::default(),
            )
            .await
        })
    }
}

/// The binary's factory (story 2.6; replaces 3.1's unwired factory,
/// DR-107): one egress client per run, made by `egress` over the project's
/// directory, [`NoKeyInRuns`] and the project's audit sink.
pub fn wired_providers(egress: RunEgress) -> ProvidersFactory {
    Arc::new(move |wiring: &RunWiring| {
        let directory = ProjectDirectory::open(&wiring.root, &wiring.places)?
            .with_call_limits(wiring.call_limits.clone());
        let client = egress(
            Arc::new(directory),
            Arc::new(NoKeyInRuns),
            Arc::new(StoreAuditSink::new(wiring.writer.clone())),
        );
        Ok(RunProviders::Wired(client, wiring.raw_stream.clone()))
    })
}

/// The `SecretStore` a run's egress client holds (owner Q2(a)): every call
/// refuses, so no run path can reach the Keychain before epic 4 story 18,
/// which replaces it with the Keychain when it lifts the cloud refusal.
pub struct NoKeyInRuns;

fn no_key() -> SecretError {
    SecretError::Store(
        "a run reads no key before epic 4 story 18 (\"Outside edits and startup that widen wait for the two-step confirmation\"); nothing was read".into(),
    )
}

impl SecretStore for NoKeyInRuns {
    fn exists(&self, _account: &str) -> Result<bool, SecretError> {
        Err(no_key())
    }
    fn get(&self, _account: &str) -> Result<Option<SecretString>, SecretError> {
        Err(no_key())
    }
    fn set(&self, _account: &str, _secret: SecretString) -> Result<(), SecretError> {
        Err(no_key())
    }
    fn delete(&self, _account: &str) -> Result<(), SecretError> {
        Err(no_key())
    }
}

/// Owner Q2 (2026-11-30: the words name epic 4 story 18): a step on any
/// Account but a reserved local one or a keyless loopback one.
pub(crate) fn cloud_refusal(step: &str, model: &ModelRef, not_done: &str) -> String {
    format!(
        "step `{step}` runs on the cloud Account `{}` (model {}): `agentic run` does not call cloud Accounts until epic 4 story 18 (\"Outside edits and startup that widen wait for the two-step confirmation\") ships, so no key was read and nothing was sent. Choose a local model for the seat (local-lmstudio, local-ollama or a keyless Account on this Mac) to run it now. {not_done}",
        model.account, model.model
    )
}

/// Whether a run may call `place` before 4.18: a reserved local Account, or
/// a keyless `openai-compatible` Account at `http://127.0.0.1:<port>`.
pub(crate) fn callable_before_4_18(place: &Place) -> bool {
    match place {
        Place::Reserved => true,
        Place::Listed { account, endpoint } => {
            account.provider == crate::accounts::OPENAI_COMPATIBLE_PROVIDER
                && endpoint.loopback
                && am_config::key_state(account) == KeyState::None
        }
    }
}

/// How an Account's OpenAI-chat adapter names the output limit (ticket 11):
/// the key per model, from the shipped facts under the project's
/// `models/capabilities.yaml`, and whether a refused key is retried once.
#[derive(Debug, Clone, Default)]
pub struct OutputLimitPolicy {
    /// Retry once with the other key: an `openai` Account only.
    pub retry: bool,
    fields: BTreeMap<String, OutputLimitField>,
}

impl OutputLimitPolicy {
    /// The key a call to `model` sends; `max_tokens` unless marked.
    pub fn field_for(&self, model: &str) -> OutputLimitField {
        self.fields.get(model).copied().unwrap_or_default()
    }

    /// The facts as the adapter takes them.
    pub fn fields(&self) -> BTreeMap<String, OutputLimitField> {
        self.fields.clone()
    }

    /// Set on an adapter.
    pub fn apply(&self, adapter: OpenAiCompatProvider) -> OpenAiCompatProvider {
        adapter.with_output_limit(self.fields(), self.retry)
    }
}

/// The output-limit policy of an Account of `provider`: the shipped
/// capabilities, then `project`'s entries over them field by field (a
/// project entry without the field leaves the shipped one).
pub fn output_limit_policy(provider: &str, project: &Capabilities) -> OutputLimitPolicy {
    let mut fields = BTreeMap::new();
    for caps in [&am_config::shipped_capabilities(), project] {
        for m in caps.models.iter().filter(|m| m.provider == provider) {
            if let Some(f) = m.output_limit_field {
                fields.insert(m.model.clone(), f);
            }
        }
    }
    OutputLimitPolicy {
        retry: provider == "openai",
        fields,
    }
}

/// Which files an Account's adapter sends (story 2.9, AD-31): each model's
/// merged file facts (the shipped capabilities under the project's
/// `models/capabilities.yaml`), and whether a request with a non-text file
/// part goes through OpenAI's Responses API (an `openai` Account only).
#[derive(Debug, Clone, Default)]
pub struct FilePolicy {
    pub inputs: BTreeMap<String, am_domain::FileInputs>,
    pub responses: bool,
}

impl FilePolicy {
    /// Set on an OpenAI-chat adapter.
    pub fn apply_compat(&self, adapter: OpenAiCompatProvider) -> OpenAiCompatProvider {
        adapter
            .with_file_inputs(self.inputs.clone())
            .with_responses_api(self.responses)
    }

    /// Set on an Anthropic adapter.
    pub fn apply_anthropic(&self, adapter: AnthropicProvider) -> AnthropicProvider {
        adapter.with_file_inputs(self.inputs.clone())
    }

    /// Set on Ollama's native adapter.
    pub fn apply_ollama(&self, adapter: OllamaNativeProvider) -> OllamaNativeProvider {
        adapter.with_file_inputs(self.inputs.clone())
    }
}

/// The file policy of an Account of `provider` (story 2.9): `lmstudio` and
/// `ollama` for the reserved Accounts, else the listed Account's provider.
pub fn file_inputs_policy(provider: &str, project: &Capabilities) -> FilePolicy {
    FilePolicy {
        inputs: am_config::file_inputs(provider, project),
        responses: provider == "openai",
    }
}

/// One step's provider on the run's client, and the destination the run
/// journals for it. A keyless Account passes Key use now, on the Accounts
/// file the run pinned (`pinned`), or the step is refused in words.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn wired_step(
    client: &Arc<dyn EgressClient>,
    places: &Places,
    seat: &str,
    model: &ModelRef,
    place: &Place,
    pinned: Option<&str>,
    project_caps: &Capabilities,
    raw_stream: &Option<Arc<dyn RawStreamSink>>,
    not_done: &str,
) -> Result<(Arc<dyn LlmProvider>, RunDestination), String> {
    let id = model.account.as_str();
    let (provider, destination) = match place {
        Place::Reserved => {
            let Some(endpoint) = reserved_local_account(id) else {
                return Err(format!(
                    "'{id}' is not a reserved local Account. {not_done}"
                ));
            };
            // Story 3.26: a reserved local Account only (never a listed one)
            // gets the raw-stream sink. Story 4.20 (AD-31, DR-244):
            // `local-ollama` goes through Ollama's native chat API, sending
            // the engine's checked window as `num_ctx`; LM Studio keeps the
            // compatible adapter, unchanged.
            let (adapter, server): (Arc<dyn LlmProvider>, &str) = match id {
                LOCAL_LMSTUDIO => {
                    let adapter = OpenAiCompatProvider::lm_studio(client.clone());
                    let adapter = match raw_stream {
                        Some(sink) => adapter.with_raw_stream(sink.clone()),
                        None => adapter,
                    };
                    // Story 2.9: the facts of LM Studio's models.
                    let adapter =
                        file_inputs_policy("lmstudio", project_caps).apply_compat(adapter);
                    (
                        Arc::new(
                            output_limit_policy(id, project_caps).apply(adapter.with_seat(seat)),
                        ),
                        "lmstudio",
                    )
                }
                LOCAL_OLLAMA => {
                    // DR-359 (4): where Ollama itself reports the model runs,
                    // read once per planned model from `/api/show`, so a
                    // renamed cloud model is not taken for one on this Mac.
                    let place = am_providers::local::ollama_place(
                        client.clone(),
                        &model.model,
                        am_providers::local::Limits::default(),
                    )
                    .await;
                    let adapter = file_inputs_policy("ollama", project_caps).apply_ollama(
                        OllamaNativeProvider::local(client.clone())
                            .with_seat(seat)
                            .with_place(&model.model, place),
                    );
                    let adapter = match raw_stream {
                        Some(sink) => adapter.with_raw_stream(sink.clone()),
                        None => adapter,
                    };
                    (Arc::new(adapter), "ollama")
                }
                other => {
                    return Err(format!(
                        "'{other}' is not a reserved local Account. {not_done}"
                    ));
                }
            };
            (
                adapter,
                RunDestination {
                    account_id: id.to_string(),
                    provider: server.to_string(),
                    scheme: endpoint.scheme,
                    host: endpoint.host,
                    port: endpoint.port,
                    key_state: KeyState::None.recorded().to_string(),
                },
            )
        }
        Place::Listed { account, endpoint } => {
            // AD-15 *Key use*: confirmed for what the pinned file holds.
            // Review round 1, W4: the check reads the user store and may wait
            // for its lock, so it runs on the blocking pool, never on the
            // async worker.
            let (asked_places, asked_id) = (places.clone(), id.to_string());
            let checked = tokio::task::spawn_blocking(move || {
                crate::key_use::check(&asked_places, &asked_id)
            })
            .await
            .map_err(|e| format!("the Key-use check of '{id}' stopped: {e}. {not_done}"))?;
            let confirmed = checked.map_err(|refused| {
                format!(
                    "the seat `{seat}` runs on the Account `{id}`, which cannot be called: {}. {not_done}",
                    refused.words(id)
                )
            })?;
            if Some(confirmed.stamp.file()) != pinned {
                return Err(format!(
                    "this Mac's Accounts file changed while the run was planned; run it again. {not_done}"
                ));
            }
            (
                Arc::new(
                    output_limit_policy(&account.provider, project_caps).apply(
                        file_inputs_policy(&account.provider, project_caps).apply_compat(
                            OpenAiCompatProvider::new(client.clone(), id, endpoint.call_base())
                                .with_seat(seat),
                        ),
                    ),
                ) as Arc<dyn LlmProvider>,
                RunDestination {
                    account_id: id.to_string(),
                    provider: account.provider.clone(),
                    scheme: endpoint.scheme.to_string(),
                    host: endpoint.host.clone(),
                    port: endpoint.port,
                    key_state: KeyState::None.recorded().to_string(),
                },
            )
        }
    };
    let words = LocalWords {
        inner: provider,
        account: id.to_string(),
        host: destination.host.clone(),
        port: destination.port,
    };
    Ok((Arc::new(words), destination))
}

/// A local Account's provider whose network failures are named as a local
/// server that is not answering (story 2.10's owner Q1 words), never as a
/// key or a cloud problem.
struct LocalWords {
    inner: Arc<dyn LlmProvider>,
    account: String,
    host: String,
    port: u16,
}

impl LlmProvider for LocalWords {
    fn account_id(&self) -> String {
        self.inner.account_id()
    }
    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.inner.capabilities(model)
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        self.inner.check_file_parts(request)
    }
    fn reports_off_this_mac(&self, model: &str) -> bool {
        self.inner.reports_off_this_mac(model)
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let call = self.inner.stream(request, cancel, sink);
        let (account, host, port) = (self.account.clone(), self.host.clone(), self.port);
        Box::pin(async move {
            let prefix = EgressError::Network(String::new()).to_string();
            match call.await {
                // Story 3.8: still a network failure (transient), in words.
                Err(ProviderError::Network(e)) if e.starts_with(&prefix) => {
                    let cause = e.strip_prefix(prefix.as_str()).unwrap_or(&e);
                    let cause: String = cause
                        .chars()
                        .map(|c| if c.is_control() { ' ' } else { c })
                        .take(300)
                        .collect();
                    Err(ProviderError::Network(format!(
                        "the local model server of the Account '{account}' at {host}:{port} is not answering: it refused the connection, timed out or sent nothing ({cause}). Start the server on this Mac, or check its port, then run the workflow again"
                    )))
                }
                other => other,
            }
        })
    }
}

/// The sink the adapter calls with no run or step in hand (story 3.26): it
/// asks the project's journal, read-only, which run and step are running
/// now, then hands `inner` those ids.
struct ScopedRawStream {
    inner: Arc<dyn RawStreamSink>,
    state_db: std::path::PathBuf,
}

/// `inner`, told the running run and step of the project whose journal is
/// at `state_db` (`unknown` when the journal says none).
pub(crate) fn scoped_raw_stream(
    inner: Arc<dyn RawStreamSink>,
    state_db: std::path::PathBuf,
) -> Arc<dyn RawStreamSink> {
    Arc::new(ScopedRawStream { inner, state_db })
}

impl RawStreamSink for ScopedRawStream {
    fn odd(&self, account: &str, _run_id: &str, _step_id: &str, bytes: &[u8]) {
        let found = am_store::Reader::open(&self.state_db).ok().and_then(|r| {
            let run = r.runs().ok()?.into_iter().find(|r| r.status == "running")?;
            let step = r
                .steps(&run.id)
                .ok()?
                .into_iter()
                .rev()
                .find(|s| s.status == "running")?;
            Some((run.id, step.step_key))
        });
        let (run, step) = found.unwrap_or_else(|| ("unknown".into(), "unknown".into()));
        self.inner.odd(account, &run, &step, bytes);
    }
}

/// The sink a run of the project `id` may hand its reserved local Accounts'
/// adapters (story 3.26): `sink`, scoped to the project's journal: a sink
/// bound to a project (story 3.13, golden-local's scratch project) only for
/// that project, an unbound one only for the smoke project.
pub(crate) fn raw_stream_for(
    sink: &Option<Arc<dyn RawStreamSink>>,
    id: &am_domain::ProjectId,
    layout: &am_domain::RuntimeLayout,
) -> Option<Arc<dyn RawStreamSink>> {
    sink.clone()
        .filter(|sink| {
            // Decided by the sink's own binding alone (story 3.13, Opus
            // review round 1): a sink made for a project serves only that
            // project; an unbound one only the smoke project.
            let id = id.to_string();
            match sink.project() {
                Some(own) => own == id,
                None => id == crate::smoke::SMOKE_PROJECT_ID,
            }
        })
        .map(|sink| scoped_raw_stream(sink, layout.state_db()))
}
