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
//! - Story 4.18b (AD-15, AD-16, AD-17; DR-093, DR-100): a reserved local
//!   Account (`local-lmstudio`, `local-ollama`), a keyless
//!   `openai-compatible` Account at `http://127.0.0.1:<port>`, or a listed
//!   Account whose destination (provider, scheme, host, port) the project's
//!   approved grant set records as it is now is called ([`callable`]).
//!   Every other Account is refused in words naming its destination and
//!   Reload before any run row, provider, Keychain read or request
//!   ([`not_callable_words`]). [`wired_providers_with_keys`] (the binary's
//!   factory since 4.18b) hands the run's egress client a store that reads
//!   the Keychain only for the keyed Accounts the record lets the run call
//!   ([`ApprovedKeys`]); [`wired_providers`] keeps [`NoKeyInRuns`] (tests
//!   and the smoke discovery).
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

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use am_config::{Capabilities, KeyState, ModelRef};
use am_domain::local::{ContextWindows, WindowRead};
use am_domain::net::{EgressDirectory, LOCAL_LMSTUDIO, LOCAL_OLLAMA, reserved_local_account};
use am_domain::redaction::shown_model;
use am_domain::{
    AuditSink, BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EgressClient, EgressError,
    EventSink, LlmProvider, ModelCapabilities, OutputLimitField, ProviderError, RawStreamSink,
    SecretError, SecretStore, SecretString,
};
use am_providers::{AnthropicProvider, OllamaNativeProvider, OpenAiCompatProvider};
use am_store::{ApprovedDestination, RunDestination};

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
    /// Story 4.18b: the keyed Accounts whose destination the project's
    /// approved grant set records as the Accounts file the run pinned gives
    /// it; the only keys [`wired_providers_with_keys`]'s store reads.
    pub(crate) keyed: BTreeSet<String>,
}

/// One run's providers.
pub enum RunProviders {
    /// The tests' fakes by Account › Model.
    Fixed(Providers),
    /// Story 3.10: the tests' fakes, with the reserved local links' windows
    /// read on this egress client (a fake replaying the recorded servers).
    FixedChecked(Providers, Arc<dyn EgressClient>),
    /// Epic org-seats-ui story 7: a plan that is only read, never run: the
    /// binary's Account check, with providers that call nothing.
    Planned(Providers),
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
            RunProviders::Fixed(_) | RunProviders::Planned(_) => return None,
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
    /// Story 4.43 (DR-274): each keyless listed Ollama Account on this Mac
    /// of the Accounts file read, with its endpoint; its window is read
    /// there, as that Account.
    listed: BTreeMap<String, am_domain::Endpoint>,
    /// Story 4.43: the project's declared `ollama` windows, by model, for a
    /// listed Ollama Account.
    declared_ollama: BTreeMap<String, u32>,
}

impl LocalWindows {
    pub fn new(egress: Arc<dyn EgressClient>, capabilities: &Capabilities) -> LocalWindows {
        let mut declared = BTreeMap::new();
        let mut declared_ollama = BTreeMap::new();
        for (account, provider) in [(LOCAL_LMSTUDIO, "lmstudio"), (LOCAL_OLLAMA, "ollama")] {
            for m in capabilities
                .models
                .iter()
                .filter(|m| m.provider == provider)
            {
                if let Some(w) = m.context_window.and_then(|w| u32::try_from(w).ok()) {
                    declared.insert((account.to_string(), m.model.clone()), w);
                    if provider == "ollama" {
                        declared_ollama.insert(m.model.clone(), w);
                    }
                }
            }
        }
        LocalWindows {
            egress,
            declared,
            local: BTreeMap::new(),
            listed: BTreeMap::new(),
            declared_ollama,
        }
    }

    /// Story 4.20 (AD-31): the window a model that is not loaded is loaded
    /// at, per built-in local Account, from this Mac's Accounts file. Story
    /// 4.43: and the keyless listed Ollama Accounts on this Mac of that
    /// file, whose windows are read at their own endpoints (`local_windows`
    /// keeps its one `local-ollama` key, so they load at the default).
    pub fn with_local_windows(mut self, accounts: &am_config::UserAccounts) -> LocalWindows {
        // Review round 2 (owner, 2026-12-04): only `local-ollama` has one.
        if let Some(w) = accounts.local_window(LOCAL_OLLAMA) {
            self.local.insert(LOCAL_OLLAMA.to_string(), w);
        }
        for account in accounts.accounts() {
            if let Some(endpoint) = listed_ollama(account) {
                self.listed.insert(account.id.clone(), endpoint.to_domain());
            }
        }
        self
    }
}

/// Story 4.43 (DR-274): the endpoint of a keyless `ollama` Account on this
/// Mac (`http://127.0.0.1:<port>`, as `endpoint_of` accepts it); none for
/// any other Account.
pub(crate) fn listed_ollama(
    account: &am_config::Account,
) -> Option<crate::accounts::AccountEndpoint> {
    if account.provider != crate::accounts::OLLAMA_PROVIDER
        || am_config::key_state(account) != KeyState::None
    {
        return None;
    }
    crate::accounts::endpoint_of(&account.provider, account.base_url.as_deref(), "base_url")
        .ok()
        .filter(|e| e.loopback)
}

impl ContextWindows for LocalWindows {
    fn window(&self, account: String, model: String) -> BoxFuture<WindowRead> {
        let egress = self.egress.clone();
        let declared = self
            .declared
            .get(&(account.clone(), model.clone()))
            .copied();
        let local = self.local.get(&account).copied();
        // Story 4.43: a listed Ollama Account's window, at its own endpoint.
        if let Some(endpoint) = self.listed.get(&account).cloned() {
            let declared = self.declared_ollama.get(&model).copied();
            return Box::pin(async move {
                am_providers::local::ollama_window_on(
                    egress,
                    &account,
                    endpoint,
                    &model,
                    declared,
                    None,
                    am_providers::local::Limits::default(),
                )
                .await
            });
        }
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

/// Story 4.18b (AD-15 *Key use*, AD-17; DR-205): the binary's factory. As
/// [`wired_providers`], but the run's egress client holds [`ApprovedKeys`]
/// over `keychain`: it reads the key of an Account only when the project's
/// approved grant set records that Account's destination as it is now.
pub fn wired_providers_with_keys(
    egress: RunEgress,
    keychain: Arc<dyn SecretStore>,
) -> ProvidersFactory {
    Arc::new(move |wiring: &RunWiring| {
        let directory = ProjectDirectory::open(&wiring.root, &wiring.places)?
            .with_call_limits(wiring.call_limits.clone());
        let client = egress(
            Arc::new(directory),
            Arc::new(ApprovedKeys {
                inner: keychain.clone(),
                allowed: wiring.keyed.clone(),
            }),
            Arc::new(StoreAuditSink::new(wiring.writer.clone())),
        );
        Ok(RunProviders::Wired(client, wiring.raw_stream.clone()))
    })
}

/// Story 4.18b: the `SecretStore` a run's egress client holds in the
/// binary: a read of an Account in `allowed` goes to the Keychain; any
/// other read, and every write or delete, is refused with nothing read.
pub struct ApprovedKeys {
    inner: Arc<dyn SecretStore>,
    allowed: BTreeSet<String>,
}

impl ApprovedKeys {
    fn refused(account: &str) -> SecretError {
        SecretError::Store(format!(
            "the Account `{account}` is not one this run may call (no person approved where it sends its calls for this project), so its key was not read"
        ))
    }
}

impl SecretStore for ApprovedKeys {
    fn exists(&self, account: &str) -> Result<bool, SecretError> {
        if !self.allowed.contains(account) {
            return Err(Self::refused(account));
        }
        self.inner.exists(account)
    }
    fn get(&self, account: &str) -> Result<Option<SecretString>, SecretError> {
        if !self.allowed.contains(account) {
            return Err(Self::refused(account));
        }
        self.inner.get(account)
    }
    fn set(&self, _account: &str, _secret: SecretString) -> Result<(), SecretError> {
        Err(SecretError::Store(
            "a run never stores a key; nothing was written".into(),
        ))
    }
    fn delete(&self, _account: &str) -> Result<(), SecretError> {
        Err(SecretError::Store(
            "a run never deletes a key; nothing was deleted".into(),
        ))
    }
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        Err(SecretError::Store(
            "a run never lists the Keychain's entries; nothing was read".into(),
        ))
    }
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
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        Err(no_key())
    }
}

/// Story 4.18b: the destinations the project's approved grant set
/// records, by Account id, or why that record cannot be trusted.
pub(crate) type Approved = Result<BTreeMap<String, ApprovedDestination>, String>;

/// The destination of a listed Account at `place` (provider, scheme, host,
/// port and base path, from `endpoint_of`); none for a reserved one.
pub(crate) fn destination_of(place: &Place) -> Option<ApprovedDestination> {
    match place {
        Place::Reserved => None,
        Place::Listed { account, endpoint } => Some(ApprovedDestination {
            account_id: account.id.clone(),
            provider: account.provider.clone(),
            scheme: endpoint.scheme.to_string(),
            host: endpoint.host.clone(),
            port: endpoint.port,
            path: endpoint.path(),
        }),
    }
}

/// A destination as words: `<provider> at <scheme>://<host>:<port><path>`.
pub(crate) fn shown_destination(d: &ApprovedDestination) -> String {
    format!(
        "{} at {}://{}:{}{}",
        d.provider, d.scheme, d.host, d.port, d.path
    )
}

/// Why a run may not call an Account (story 4.18b).
pub(crate) enum NotCallable {
    /// No person approved where it sends calls for this project.
    Unrecorded(Box<ApprovedDestination>),
    /// A person approved another destination than the one it has now.
    Moved {
        was: Box<ApprovedDestination>,
        now: Box<ApprovedDestination>,
    },
    /// The record cannot be trusted.
    Untrusted(String),
}

/// Story 4.18b (replaces `callable_before_4_18`): whether a run may call
/// `place`: a reserved local Account; a keyless `openai-compatible` Account
/// at `http://127.0.0.1:<port>` (as before, recorded or not unless its
/// record says another place); or a listed Account whose recorded
/// destination is its destination now.
pub(crate) fn callable(place: &Place, approved: &Approved) -> Result<(), NotCallable> {
    let Some(now) = destination_of(place) else {
        return Ok(());
    };
    let recorded = match approved {
        Ok(map) => map.get(&now.account_id),
        Err(e) => return Err(NotCallable::Untrusted(e.clone())),
    };
    match recorded {
        Some(was) if *was == now => Ok(()),
        Some(was) => Err(NotCallable::Moved {
            was: Box::new(was.clone()),
            now: Box::new(now),
        }),
        None if keyless_loopback(place) => Ok(()),
        None => Err(NotCallable::Unrecorded(Box::new(now))),
    }
}

/// A keyless `openai-compatible` Account at `http://127.0.0.1:<port>`.
pub(crate) fn keyless_loopback(place: &Place) -> bool {
    match place {
        Place::Reserved => true,
        Place::Listed { account, endpoint } => {
            account.provider == crate::accounts::OPENAI_COMPATIBLE_PROVIDER
                && endpoint.loopback
                && am_config::key_state(account) == KeyState::None
        }
    }
}

/// The words of a refused Account (`what`: the step or link that runs on
/// it), ending with `not_done` when given.
pub(crate) fn not_callable_words(
    what: &str,
    model: &ModelRef,
    why: &NotCallable,
    not_done: &str,
) -> String {
    let account = &model.account;
    let model = shown_model(&model.model);
    let body = match why {
        NotCallable::Unrecorded(now) => format!(
            "{what} runs on the Account `{account}` (model {model}), whose calls go to {}; a person has not approved that destination for this project, so no key was read and nothing was sent. Review it in the app (Reload), which records where this project's Accounts send their calls",
            shown_destination(now)
        ),
        NotCallable::Moved { was, now } => format!(
            "{what} runs on the Account `{account}` (model {model}), whose calls now go to {}, not to {} where a person approved them for this project, so no key was read and nothing was sent. Review it in the app (Reload) before anything runs",
            shown_destination(now),
            shown_destination(was)
        ),
        NotCallable::Untrusted(e) => format!(
            "{what} runs on the Account `{account}` (model {model}), and the record of where this project's Accounts send their calls cannot be trusted ({e}), so no key was read and nothing was sent. Review it in the app (Reload) before anything runs"
        ),
    };
    if not_done.is_empty() {
        body
    } else {
        format!("{body}. {not_done}")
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
                    path: String::new(),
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
            // Story 4.18b: the adapter by provider, as `agentic accounts
            // test` builds it; a keyed Account's requests name its Keychain
            // entry (read by am-net through the run's store, which gives
            // only the keys the approved record allows).
            let state = am_config::key_state(account);
            let keyed = state != KeyState::None;
            let files = file_inputs_policy(&account.provider, project_caps);
            // Story 4.43 (DR-274): an Ollama Account sends no credential, so
            // one with a key is refused before anything is read or sent.
            if account.provider == crate::accounts::OLLAMA_PROVIDER && keyed {
                return Err(format!(
                    "{}. {not_done}",
                    crate::accounts::ollama_keyed_words(id)
                ));
            }
            let adapter: Arc<dyn LlmProvider> =
                if account.provider == crate::accounts::OLLAMA_PROVIDER {
                    // Story 4.43 (DR-274; AD-31, AD-48): Ollama's native chat
                    // API at the Account's own endpoint, sending the window
                    // am-engine checked as `num_ctx` (read by
                    // [`LocalWindows`] there). No place (`/api/show`) is
                    // read and none is set on the adapter: run.rs's
                    // `Unchecked` wrapper, put on every listed Account,
                    // reports every model off this Mac, so a cloud model
                    // behind the server is never taken for a local one.
                    Arc::new(
                        files.apply_ollama(
                            OllamaNativeProvider::listed(client.clone(), id, endpoint.call_base())
                                .with_seat(seat),
                        ),
                    )
                } else if account.provider == crate::accounts::ANTHROPIC_PROVIDER {
                    Arc::new(files.apply_anthropic(
                        AnthropicProvider::new(client.clone(), id).with_seat(seat),
                    ))
                } else {
                    let compat =
                        OpenAiCompatProvider::new(client.clone(), id, endpoint.call_base())
                            .with_seat(seat);
                    let compat = if keyed {
                        compat.with_auth(am_domain::AuthRef {
                            scheme: am_domain::AuthScheme::Bearer,
                            account_id: id.to_string(),
                        })
                    } else {
                        compat
                    };
                    Arc::new(
                        output_limit_policy(&account.provider, project_caps)
                            .apply(files.apply_compat(compat)),
                    )
                };
            (
                adapter,
                RunDestination {
                    account_id: id.to_string(),
                    provider: account.provider.clone(),
                    scheme: endpoint.scheme.to_string(),
                    host: endpoint.host.clone(),
                    port: endpoint.port,
                    path: endpoint.path(),
                    key_state: state.recorded().to_string(),
                },
            )
        }
    };
    // A network failure is a local server that is not answering only on
    // this Mac; a cloud Account's errors keep their own words.
    if !place.local() {
        return Ok((provider, destination));
    }
    let words = LocalWords {
        inner: provider,
        account: id.to_string(),
        host: destination.host.clone(),
        port: destination.port,
    };
    Ok((Arc::new(words), destination))
}

/// Review round 1 of PR 217: the untrusted inputs the test-support seam
/// hands `step` (none in the binary).
pub(crate) fn extra_inputs(step: &str) -> Vec<am_domain::UntrustedData> {
    #[cfg(feature = "test-support")]
    {
        testing::inputs_for(step)
    }
    #[cfg(not(feature = "test-support"))]
    {
        let _ = step;
        Vec::new()
    }
}

/// Review round 1 of PR 217 (DR-288; test-support only, never in the
/// binary): a seam that hands a step untrusted inputs (a file part, say)
/// for the run inside one future. It only adds untrusted input.
#[cfg(feature = "test-support")]
pub mod testing {
    use am_domain::UntrustedData;

    tokio::task_local! {
        static INPUTS: Vec<(String, UntrustedData)>;
    }

    /// Runs `fut` with `inputs` (a step key and the data it is handed)
    /// added to the plans `agentic run` builds inside it.
    pub async fn with_inputs<F: std::future::Future>(
        inputs: Vec<(String, UntrustedData)>,
        fut: F,
    ) -> F::Output {
        INPUTS.scope(inputs, fut).await
    }

    pub(crate) fn inputs_for(step: &str) -> Vec<UntrustedData> {
        INPUTS
            .try_with(|inputs| {
                inputs
                    .iter()
                    .filter(|(key, _)| key == step)
                    .map(|(_, data)| data.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Story 4.18b (DR-288; until epic 12's folder two-step): `inner`, a listed
/// Account's provider whose calls leave this Mac, refusing every request
/// that carries a file part before anything is sent, in words naming the
/// file. It reports its calls off this Mac.
pub fn off_this_mac(inner: Arc<dyn LlmProvider>) -> Arc<dyn LlmProvider> {
    Arc::new(OffThisMac { inner })
}

struct OffThisMac {
    inner: Arc<dyn LlmProvider>,
}

impl OffThisMac {
    fn refuse_files(request: &ChatRequest) -> Result<(), ProviderError> {
        let parts = request.file_parts();
        let Some((_, media_type)) = parts.first() else {
            return Ok(());
        };
        let named: Vec<String> = parts
            .iter()
            .map(|(name, _)| crate::user::shown(name))
            .collect();
        Err(ProviderError::Unsupported {
            media_type: media_type.clone(),
            model: request.model.clone(),
            message: format!(
                "{} is not sent to the model {} off this Mac: a file goes to a cloud model only after the two-step folder-link confirmation, which arrives with epic 12; nothing was sent",
                named.join(", "),
                shown_model(&request.model)
            ),
        })
    }
}

impl LlmProvider for OffThisMac {
    fn account_id(&self) -> String {
        self.inner.account_id()
    }
    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.inner.capabilities(model)
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        Self::refuse_files(request)?;
        self.inner.check_file_parts(request)
    }
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        true
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        if let Err(e) = Self::refuse_files(&request) {
            return Box::pin(async move { Err(e) });
        }
        self.inner.stream(request, cancel, sink)
    }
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
