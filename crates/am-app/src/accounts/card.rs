//! The Account card's desk (story 5.5a; AD-12, AD-15, AD-17, AD-25): the
//! `am_server::AccountsDesk` behind Models & Costs › Accounts.
//!
//! - The cards: the two local servers first, asked only when the page asks
//!   (opening it, or Check again), then this Mac's Accounts from the user
//!   file and its records. A key is read only to show its last four
//!   characters, and no provider is called: that a key was refused is read
//!   from the open project's journal. A keyless server the person added is
//!   asked only for its own card ([`super::server_health`], story 5.24).
//! - [`super::add`], [`super::remove`], [`super::replace_key`] (story 5.21),
//!   [`super::change_card`] and [`super::migrate`] (story 5.5b) plan and
//!   commit the changes. A commit takes only a person's Actor.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use am_api::{AccountCardDto, AccountDoneDto, AccountUseDto, AccountsDto};
use am_config::{Account, ConfigSnapshot};
use am_domain::redaction::shown_model;
use am_domain::{Actor, BoxFuture, RuntimeLayout};
use am_server::{
    AccountRefusal, AccountRefusalKind as Kind, AccountsDesk, AddAsk, AddPlanned, ChangeAsk,
    ChangePlanned, MigrateAsk, MigratePlanned, NewKey, RemoveAsk, RemovePlanned, ReplaceAsk,
    ReplacePlanned,
};

use super::*;
use crate::key_use::Confirmed;

/// Builds the key check's client over a directory, a key store and a sink
/// for its blocks: for one request with one key, never the Keychain.
pub type KeyedEgressFactory = Arc<
    dyn Fn(
            Arc<dyn EgressDirectory>,
            Arc<dyn SecretStore>,
            Arc<dyn AuditSink>,
        ) -> Arc<dyn EgressClient>
        + Send
        + Sync,
>;

/// The open project, as the cards read it and *Migrate…* moves its old
/// Accounts file (story 5.5b): `store` is serve's own, never a second one,
/// `writer` ([`project_writer`]) is made once, when the desk is, and
/// `after_migrate` has the project take in what a move wrote.
pub struct ProjectReads {
    pub root: PathBuf,
    pub layout: RuntimeLayout,
    pub project_id: am_domain::ProjectId,
    pub store: am_store::Store,
    pub writer: Result<Arc<am_config::ConfigWriter>, String>,
    pub after_migrate: Arc<dyn Fn() + Send + Sync>,
}

/// The config writer a migrate and a rollback of the project at `root` use,
/// over serve's own `store`. Only for a process that starts: opening one
/// removes the temp files of any write under way.
pub fn project_writer(
    root: &Path,
    store: &am_store::Store,
) -> Result<Arc<am_config::ConfigWriter>, String> {
    let history = am_store::StoreConfigHistory::new(store).map_err(|e| e.to_string())?;
    am_config::ConfigWriter::open(root, Arc::new(history))
        .map(Arc::new)
        .map_err(|e| write_words(&e))
}

/// What the desk works with.
pub struct CardParts {
    pub places: Places,
    pub identity: Arc<dyn ProjectIdentity>,
    pub secrets: Arc<dyn SecretStore>,
    /// The client that asks this Mac's local servers.
    pub egress: EgressFactory,
    /// The client of the new-key check and of a keyless server's question.
    pub check_egress: KeyedEgressFactory,
    /// `None` when `agentic serve` has no project open.
    pub project: Option<ProjectReads>,
}

/// The desk over `parts`. Building it asks nobody anything.
pub fn desk(parts: CardParts) -> Arc<dyn AccountsDesk> {
    Arc::new(CardDesk(Arc::new(Desk {
        places: parts.places,
        identity: parts.identity,
        secrets: parts.secrets,
        egress: parts.egress,
        check_egress: parts.check_egress,
        project: parts.project,
        refused: Mutex::default(),
    })))
}

pub(super) struct Desk {
    pub(super) places: Places,
    pub(super) identity: Arc<dyn ProjectIdentity>,
    pub(super) secrets: Arc<dyn SecretStore>,
    egress: EgressFactory,
    pub(super) check_egress: KeyedEgressFactory,
    project: Option<ProjectReads>,
    refused: Mutex<HashSet<String>>,
}

impl Desk {
    /// The endpoints that refused a key in this launch: no key is added
    /// there unchecked until one is checked and not refused.
    pub(super) fn refused(&self) -> MutexGuard<'_, HashSet<String>> {
        self.refused.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The open project's config as it is now; `None` when there is none.
    pub(super) fn snapshot(&self) -> Option<ConfigSnapshot> {
        let project = self.project.as_ref()?;
        am_config::load(&project.root).ok()?.snapshot
    }

    /// What *Migrate…* works with: no key store.
    fn migrate_site(&self) -> migrate::Site<'_> {
        migrate::Site {
            places: &self.places,
            identity: self.identity.as_ref(),
            project: self.project.as_ref(),
        }
    }
}

struct CardDesk(Arc<Desk>);

impl AccountsDesk for CardDesk {
    fn cards(&self) -> BoxFuture<Result<AccountsDto, AccountRefusal>> {
        let desk = self.0.clone();
        Box::pin(async move {
            let mut cards = local_cards(&desk).await;
            blocking(move || {
                for card in &mut cards {
                    card.used_by = used_by(&crate::user::scan(&desk.places, &card.id));
                }
                let rest = read_page(&desk);
                cards.extend(rest.cards);
                Ok(AccountsDto { cards, ..rest })
            })
            .await
        })
    }

    fn card_health(&self, id: String) -> BoxFuture<Result<AccountCardDto, AccountRefusal>> {
        Box::pin(server_health::card_health(self.0.clone(), id))
    }

    fn plan_add(&self, ask: AddAsk) -> Result<AddPlanned, AccountRefusal> {
        let plan = add::plan(&self.0, &ask)?;
        Ok(AddPlanned {
            sentence: plan.sentence,
            host_words: plan.host_words,
            key: plan.key,
            binding: plan.binding,
        })
    }

    fn add(
        &self,
        by: Actor,
        ask: AddAsk,
        binding: String,
        key: NewKey,
    ) -> BoxFuture<Result<AccountDoneDto, AccountRefusal>> {
        Box::pin(add::add(self.0.clone(), by, ask, binding, key))
    }

    fn plan_remove(&self, ask: RemoveAsk) -> Result<RemovePlanned, AccountRefusal> {
        remove::plan(&self.0, &ask)
    }

    fn remove(
        &self,
        by: Actor,
        ask: RemoveAsk,
        binding: String,
    ) -> Result<AccountDoneDto, AccountRefusal> {
        telling(|told| remove::remove(&self.0, &by, &ask, &binding, told))
    }

    fn plan_replace(&self, ask: ReplaceAsk) -> Result<ReplacePlanned, AccountRefusal> {
        let plan = replace_key::plan(&self.0, &ask)?;
        Ok(ReplacePlanned {
            sentence: plan.sentence,
            host_words: plan.host_words,
            binding: plan.binding,
        })
    }

    fn replace_key(
        &self,
        by: Actor,
        ask: ReplaceAsk,
        binding: String,
        key: NewKey,
    ) -> BoxFuture<Result<AccountDoneDto, AccountRefusal>> {
        Box::pin(replace_key::replace(self.0.clone(), by, ask, binding, key))
    }

    fn plan_change(&self, ask: ChangeAsk) -> Result<ChangePlanned, AccountRefusal> {
        let plan = change_card::plan(&self.0, &ask)?;
        Ok(ChangePlanned {
            sentence: plan.sentence,
            host_words: plan.host_words,
            from: plan.from,
            to: plan.to,
            key: plan.key,
            binding: plan.binding,
        })
    }

    fn change(
        &self,
        by: Actor,
        ask: ChangeAsk,
        binding: String,
        key: NewKey,
    ) -> BoxFuture<Result<AccountDoneDto, AccountRefusal>> {
        Box::pin(change_card::change(self.0.clone(), by, ask, binding, key))
    }

    fn plan_migrate(&self, ask: MigrateAsk) -> Result<MigratePlanned, AccountRefusal> {
        migrate::plan(&self.0.migrate_site(), &ask)
    }

    fn migrate(
        &self,
        by: Actor,
        ask: MigrateAsk,
        binding: String,
    ) -> Result<AccountDoneDto, AccountRefusal> {
        migrate::migrate(&self.0.migrate_site(), &by, &ask, &binding)
    }
}

// ------------------------------------------------------- shared by the edits

/// `work` off the async runtime; a panic in it goes on.
pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AccountRefusal> + Send + 'static,
) -> Result<T, AccountRefusal> {
    match tokio::task::spawn_blocking(work).await {
        Ok(done) => done,
        Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
        Err(_) => Err(no(Kind::Failed, "the app is closing; nothing was done")),
    }
}

/// A refusal in the card's words: the shared checks speak to a person at a
/// terminal, and here there is no command to run again.
pub(super) fn no(kind: Kind, words: impl Into<String>) -> AccountRefusal {
    AccountRefusal {
        kind,
        words: sentence_case(&words.into()),
        fix: None,
        details: None,
    }
}

/// `words` as a sentence of the page: a capital first, a full stop last.
pub(super) fn sentence_case(words: &str) -> String {
    let words = words
        .replace("run the command again", "try again")
        .replace("run this command again", "try again")
        .replace(
            "while this command waited at its prompt",
            "since you were shown this",
        )
        .replace("while this command waited", "since you were shown this")
        .replace(
            "after this command last checked it",
            "after it was last checked",
        );
    let first = words.split(' ').next().unwrap_or_default();
    let mut out = if first.chars().all(|c| c.is_ascii_lowercase()) {
        let (head, rest) = words.split_at(first.len().min(1));
        format!("{}{rest}", head.to_ascii_uppercase())
    } else {
        words
    };
    if !out.ends_with(['.', '…']) {
        out.push('.');
    }
    out
}

/// A shared check's refusal, as one of `kind`.
pub(super) fn stopped(kind: Kind) -> impl Fn(Stop) -> AccountRefusal {
    move |Stop(_, words)| no(kind, words)
}

/// Only a person changes this Mac's Accounts (AD-15).
pub(super) fn person_only(by: &Actor) -> Result<(), AccountRefusal> {
    match by {
        Actor::Human { .. } => Ok(()),
        _ => Err(no(
            Kind::Failed,
            "only a person changes this Mac's Accounts; nothing was read or changed",
        )),
    }
}

/// Where the calls go, in a few words for the head of a dialog.
pub(super) fn host_words(endpoint: &AccountEndpoint) -> String {
    if endpoint.loopback {
        format!("On this Mac · {}", endpoint.host_shown())
    } else {
        format!("Calls will go to {}", endpoint.host)
    }
}

/// A SHA-256 over `parts`, each with its length, so no two lists of parts
/// read the same.
pub(super) fn digest(parts: &[&str]) -> String {
    let mut all = String::new();
    for part in parts {
        all.push_str(&format!("{}:{part}", part.len()));
    }
    am_config::sha256_hex(all.as_bytes())
}

/// `work`, whose refusals say what [`lock`] put in the words it is given:
/// a confirmation finished by the lock is told even when the rest is refused.
pub(super) fn telling<T>(
    work: impl FnOnce(&mut String) -> Result<T, AccountRefusal>,
) -> Result<T, AccountRefusal> {
    let mut told = String::new();
    work(&mut told).map_err(|mut refusal| {
        refusal.words.push_str(&told);
        refusal
    })
}

/// `user.lock`, with the writes a crash interrupted settled; `told` is
/// [`telling`]'s.
pub(super) fn lock(
    places: &Places,
    did_not: &str,
    told: &mut String,
) -> Result<Locked, AccountRefusal> {
    let locked =
        Locked::take(places).map_err(|why| no(Kind::Failed, format!("{why}. {did_not}")))?;
    *told = locked.finished_words();
    Ok(locked)
}

/// What taking the lock settled, to say after a finished change; empty when
/// nothing was.
pub(super) fn settled(locked: &Locked) -> String {
    let mut words = locked.finished_words();
    if !locked.lines.is_empty() {
        words.push_str(&format!(" It also {}.", locked.lines.join(", and ")));
    }
    words
}

/// Every place that names the Account, with what to do there first. A seat
/// is one place, by its name, however often it names it.
pub(super) fn used_by(scan: &Scan) -> Vec<AccountUseDto> {
    let mut names: BTreeMap<&Path, BTreeMap<String, String>> = BTreeMap::new();
    let mut found: Vec<AccountUseDto> = Vec::new();
    for (root, used) in &scan.uses {
        let seats = names.entry(root).or_insert_with(|| seat_names(root));
        let seat = used
            .file
            .strip_prefix("seats/")
            .and_then(|f| f.strip_suffix(".md"))
            .map(|id| seats.get(id).cloned().unwrap_or_else(|| id.to_string()));
        let project = root.file_name().map_or_else(
            || root.display().to_string(),
            |n| n.to_string_lossy().into(),
        );
        let (place, fix) = match seat {
            Some(name) if used.what.starts_with("a seat's") => (
                format!("{name} ({project})"),
                format!("Change {name}'s model, then remove"),
            ),
            Some(name) => (
                format!("{name}, {} ({project})", used.what),
                format!("Change {name}'s {}, then remove", used.what),
            ),
            None => (
                format!("{} in {} ({project})", used.what, used.file),
                format!("Change {} in {}, then remove", used.what, used.file),
            ),
        };
        let place = AccountUseDto {
            place: crate::user::shown(&place),
            fix: crate::user::shown(&fix),
        };
        if !found.contains(&place) {
            found.push(place);
        }
    }
    found
}

/// Each seat's name in the project at `root`, by its id.
fn seat_names(root: &Path) -> BTreeMap<String, String> {
    let snapshot = am_config::load(root).ok().and_then(|l| l.snapshot);
    snapshot
        .iter()
        .flat_map(|s| s.seats())
        .map(|(id, seat)| (id.clone(), seat.name.clone()))
        .collect()
}

// ----------------------------------------------------------------- the cards

pub(super) const CHECK_AGAIN: &str = "Check again";
/// Story 5.24: a keyless server that was not asked yet.
const CHECKING: &str = "checking";
/// Story 5.21: the button of every Account with a key to replace.
pub(super) const REPLACE: &str = "Replace key…";

/// LM Studio's and Ollama's cards, both asked at once ([`local::discover`]).
async fn local_cards(desk: &Desk) -> Vec<AccountCardDto> {
    let directory = crate::egress::LocalAccountsOnly::for_this_mac(&desk.places);
    let egress = (desk.egress)(Arc::new(directory), Arc::new(Blocks::default()));
    let limits = local::Limits::default();
    let (lm_studio, ollama) = tokio::join!(
        local::discover(egress.clone(), LOCAL_LMSTUDIO, limits),
        local::discover(egress, LOCAL_OLLAMA, limits),
    );
    [(LOCAL_LMSTUDIO, lm_studio), (LOCAL_OLLAMA, ollama)]
        .into_iter()
        .filter_map(|(id, health)| Some(local_card(id, &reserved_local_account(id)?, &health)))
        .collect()
}

fn local_card(id: &str, endpoint: &Endpoint, health: &LocalHealth) -> AccountCardDto {
    let server = local_server(id, endpoint);
    let name = server.name;
    let at = format!("{}:{}", endpoint.host, endpoint.port);
    let (state, words, models) = match health {
        LocalHealth::Unhealthy { why } if why.starts_with(local::NOT_ANSWERING) => (
            "not-running",
            Some(format!(
                "{name} is not answering on this Mac. Start {}, then {CHECK_AGAIN}.",
                server.start
            )),
            Vec::new(),
        ),
        LocalHealth::Unhealthy { why } => {
            ("unknown", Some(sentence_case(&one_line(why))), Vec::new())
        }
        LocalHealth::Healthy { models, more, .. } => {
            let chat: Vec<&LocalModel> = models
                .iter()
                .filter(|m| m.kind == LocalModelKind::Chat)
                .collect();
            // Ollama loads a pulled model on its first call; LM Studio
            // needs one loaded.
            let none = if id == LOCAL_LMSTUDIO {
                !chat.iter().any(|m| m.is_loaded())
            } else {
                chat.is_empty()
            };
            let ids = chat.iter().map(|m| one_line(&m.id)).collect();
            if !none || *more > 0 {
                ("ready", None, ids)
            } else if id == LOCAL_OLLAMA {
                let words = "Ollama is running, but no model is pulled. Run ollama pull <model>, then Check again.";
                ("no-model", Some(words.to_string()), Vec::new())
            } else {
                let chat = if models.iter().any(LocalModel::is_loaded) {
                    "chat model"
                } else {
                    "model"
                };
                let words = format!(
                    "LM Studio is running, but no {chat} is loaded. Load one in LM Studio, then Check again."
                );
                ("no-model", Some(words), Vec::new())
            }
        }
    };
    AccountCardDto {
        id: id.to_string(),
        provider: name.to_string(),
        name: name.to_string(),
        on_this_mac: true,
        host: at,
        key: None,
        state: state.to_string(),
        words,
        models,
        used_by: Vec::new(),
        action: Some(CHECK_AGAIN.to_string()),
        base_url: None,
        can_change: false,
        built_in: true,
    }
}

/// All of the page but the local servers' cards, which need no Account and
/// stay when this Mac's Accounts cannot be read (RULE-20).
fn read_page(desk: &Desk) -> AccountsDto {
    let snapshot = desk.snapshot();
    let (cards, problem) = match account_cards(desk, snapshot.as_ref()) {
        Ok(cards) => (cards, None),
        Err(refused) => (Vec::new(), Some(refused.words)),
    };
    let default = snapshot
        .as_ref()
        .and_then(|s| s.company().default_model.as_ref());
    AccountsDto {
        default_model: default.map(|model| {
            let id = &model.account;
            let name = match reserved_local_account(id) {
                Some(endpoint) => local_server(id, &endpoint).name.to_string(),
                None => cards
                    .iter()
                    .find(|c| c.id == *id)
                    .map_or_else(|| id.clone(), |c| c.name.clone()),
            };
            crate::user::shown(&format!("{name} › {}", shown_model(&model.model)))
        }),
        prices_updated: snapshot.as_ref().and_then(|s| s.prices().updated.clone()),
        cards,
        problem,
        migrate: desk
            .project
            .as_ref()
            .and_then(|p| migrate::offer(&desk.places, p)),
    }
}

fn failed(why: String) -> AccountRefusal {
    no(Kind::Failed, why)
}

/// What the cards of the user file's Accounts are built from.
pub(super) struct Filed {
    standing: Standing,
    unfinished: Vec<String>,
    models: BTreeMap<String, BTreeSet<String>>,
    outside: bool,
}

impl Filed {
    pub(super) fn read(
        places: &Places,
        snapshot: Option<&ConfigSnapshot>,
    ) -> Result<Filed, AccountRefusal> {
        let standing = Standing::read(places).map_err(failed)?;
        if let Some(problem) = &standing.file.problem {
            return Err(failed(format!(
                "{USER_ACCOUNTS_FILE} ({}) cannot be read as Accounts because {problem}",
                places.user.accounts_file().display()
            )));
        }
        Ok(Filed {
            unfinished: key_use::unfinished_removals(places).map_err(failed)?,
            models: project_models(snapshot),
            outside: standing.outside_change(),
            standing,
        })
    }

    pub(super) fn account(&self, id: &str) -> Option<&Account> {
        self.standing.file.accounts.iter().find(|a| a.id == id)
    }

    /// The card of `account` as far as its setup tells, with no Keychain
    /// call and nothing sent. The confirmation comes with it when the
    /// Account is in order: its key is still to be shown, or its server (a
    /// `checking` card's) to be asked.
    pub(super) fn card(
        &self,
        places: &Places,
        account: &Account,
    ) -> (AccountCardDto, Option<Confirmed>) {
        let id = &account.id;
        let (card, confirmed) = if self.unfinished.contains(id) {
            (unfinished_card(id, Some(account)), None)
        } else {
            setup_card(places, account, self.outside)
        };
        let models = self.models.get(id).into_iter().flatten();
        let card = AccountCardDto {
            used_by: used_by(&crate::user::scan(places, id)),
            models: models.cloned().collect(),
            ..card
        };
        (card, confirmed)
    }
}

/// The user file's Accounts in file order, then those that have left it: a
/// removal that did not finish, and one whose record is still live (AD-15
/// *Retirement*).
fn account_cards(
    desk: &Desk,
    snapshot: Option<&ConfigSnapshot>,
) -> Result<Vec<AccountCardDto>, AccountRefusal> {
    let places = &desk.places;
    let filed = Filed::read(places, snapshot)?;
    let mut cards: Vec<AccountCardDto> = filed
        .standing
        .file
        .accounts
        .iter()
        .map(|account| match filed.card(places, account) {
            (card, Some(at)) if at.key == KeyState::Stored => key_card(desk, account, &at, card),
            (card, _) => card,
        })
        .collect();
    let Filed {
        standing,
        unfinished,
        outside,
        ..
    } = filed;
    cards.extend(
        unfinished
            .iter()
            .filter(|id| !standing.file.has(id))
            .map(|id| unfinished_card(id, None)),
    );
    for (id, live) in key_use::live_records(places).map_err(failed)? {
        if !standing.file.has(&id) && !unfinished.contains(&id) {
            let used_by = used_by(&crate::user::scan(places, &id));
            cards.push(AccountCardDto {
                used_by,
                ..left_file_card(&id, &live, outside)
            });
        }
    }
    Ok(cards)
}

/// The models the open project's seats and company default name on each
/// Account.
fn project_models(snapshot: Option<&ConfigSnapshot>) -> BTreeMap<String, BTreeSet<String>> {
    let mut models: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let seats = snapshot.iter().flat_map(|s| s.seats().values());
    let named = seats.flat_map(|seat| seat.model.iter().chain(&seat.fallback));
    let default = snapshot.and_then(|s| s.company().default_model.as_ref());
    for named in named.chain(default) {
        models
            .entry(named.account.clone())
            .or_default()
            .insert(shown_model(&named.model));
    }
    models
}

fn blank_card(id: &str, account: Option<&Account>) -> AccountCardDto {
    let endpoint =
        account.and_then(|a| endpoint_of(&a.provider, a.base_url.as_deref(), "base_url").ok());
    AccountCardDto {
        id: id.to_string(),
        provider: account.map(|a| a.provider.clone()).unwrap_or_default(),
        name: account
            .and_then(|a| a.name.as_deref().map(crate::user::shown))
            .unwrap_or_else(|| id.to_string()),
        on_this_mac: endpoint.as_ref().is_some_and(|e| e.loopback),
        host: account.map(host_of).unwrap_or_default(),
        key: None,
        state: "unknown".to_string(),
        words: None,
        models: Vec::new(),
        used_by: Vec::new(),
        action: None,
        // An address the secret check flags is never shown.
        base_url: endpoint
            .and_then(|e| e.written().map(str::to_string))
            .filter(|url| !change::holds_a_key(url)),
        can_change: false,
        built_in: false,
    }
}

/// A removal that was cut short: no key is used or shown for it. A keyless
/// Account on this Mac can be confirmed again instead (story 5.5b).
fn unfinished_card(id: &str, account: Option<&Account>) -> AccountCardDto {
    AccountCardDto {
        can_change: account.is_some_and(|a| {
            am_config::key_state(a) == KeyState::None && key_use::confirm_instead(a).is_some()
        }),
        state: "unfinished".to_string(),
        words: Some(
            "Removal unfinished. It was interrupted, and no key is used for this Account until it is finished."
                .to_string(),
        ),
        action: Some("Finish removing".to_string()),
        ..blank_card(id, account)
    }
}

/// What a card says while a hand edit of the file waits.
const CHANGED_OUTSIDE: &str = "The file changed outside the app: choose Reload at the top of the page to accept that change, or put the file back as it was.";

/// An Account the file lost with no removal of it confirmed (a hand edit):
/// where its record says its calls went. The page's Remove is the whole flow,
/// which refuses while the edit is `outside`, not taken in yet (DR-435).
fn left_file_card(id: &str, live: &key_use::Destination, outside: bool) -> AccountCardDto {
    let next = if outside {
        CHANGED_OUTSIDE
    } else {
        "Remove it to end its record; a key it left in this Mac's Keychain goes too, unless you keep it."
    };
    // An endpoint is http only when it is on this Mac (`compatible_endpoint`).
    let on_this_mac = live.scheme == "http";
    let host = if on_this_mac {
        format!("{}:{}", live.host, live.port)
    } else {
        live.host.clone()
    };
    AccountCardDto {
        provider: live.provider.clone(),
        on_this_mac,
        host,
        state: "not-in-file".to_string(),
        words: Some(format!(
            "It is no longer in {USER_ACCOUNTS_FILE}, so nothing can call it. {next}"
        )),
        ..blank_card(id, None)
    }
}

/// Whether the file holds `account` as one with a key a person can replace,
/// whatever state it is in.
fn has_replaceable_key(account: &Account) -> bool {
    matches!(
        account.provider.as_str(),
        ANTHROPIC | OPENAI | OPENAI_COMPATIBLE
    ) && am_config::key_state(account) == KeyState::Stored
}

/// Whether the live record of `account` names the provider, endpoint and key
/// state the file holds for it.
fn confirmed_as_filed(places: &Places, account: &Account) -> bool {
    let Ok((Some((live, _)), _)) = key_use::record_state(places, &account.id) else {
        return false;
    };
    endpoint_of(&account.provider, account.base_url.as_deref(), "base_url")
        .is_ok_and(|at| live.names(&account.provider, &at))
        && live.key_state() == am_config::key_state(account)
}

/// The card of an Account the file holds, as its setup alone tells it
/// ([`Filed::card`]); `outside` while a hand edit of the file waits for a
/// Reload.
fn setup_card(
    places: &Places,
    account: &Account,
    outside: bool,
) -> (AccountCardDto, Option<Confirmed>) {
    let id = &account.id;
    let mut card = AccountCardDto {
        action: has_replaceable_key(account).then(|| REPLACE.to_string()),
        ..blank_card(id, Some(account))
    };
    match key_use::check(places, id) {
        Ok(confirmed) => {
            // Story 5.5b: a server Ollama runs elsewhere has no Change….
            card.can_change = account.provider != OLLAMA_PROVIDER;
            if confirmed.key == KeyState::None {
                // Story 5.24: Ready only once its server was asked.
                card.state = CHECKING.to_string();
                card.action = Some(CHECK_AGAIN.to_string());
            }
            return (card, Some(confirmed));
        }
        // Finished from the card's own button, or with the command.
        Err(Refused::KeyNotReplaced) => {
            let why = match replace_key::begun_in_terminal(places, account) {
                Some(begun) => format!("{begun} No"),
                None => "A replacement of its key did not finish, so no".to_string(),
            };
            card.words = Some(format!(
                "{why} key is used for this Account until you finish it: {REPLACE}, or {}, typing the new key again.",
                key_use::confirm_with(places, id)
            ));
        }
        // Its confirmation stands, and the hand edit is settled first:
        // nothing on the card would be accepted before that.
        Err(Refused::NotConfirmed(_))
            if outside
                && key_use::record_state(places, id).is_ok_and(|(live, _)| live.is_some()) =>
        {
            card.words = Some(format!(
                "No key is used for this Account now. {CHANGED_OUTSIDE}"
            ));
        }
        // Story 5.5b: the cut write was another Account's. This one stands
        // confirmed as the file holds it, so its Confirm… would be refused;
        // its Change… settles the write.
        Err(refused @ Refused::Interrupted)
            if account.provider != OLLAMA_PROVIDER && confirmed_as_filed(places, account) =>
        {
            card.words = Some(sentence_case(&refused.words(id)));
            card.can_change = true;
        }
        // Story 5.5b: what the card's Confirm… confirms.
        Err(
            refused @ (Refused::Unconfirmed
            | Refused::NotConfirmed(_)
            | Refused::Interrupted
            | Refused::KeyedWithoutLine
            | Refused::KeylessWithLine),
        ) if account.provider != OLLAMA_PROVIDER => {
            card.state = "not-confirmed".to_string();
            card.words = Some(sentence_case(&refused.words(id)));
            card.action = Some(key_use::CONFIRM.to_string());
        }
        Err(refused) => card.words = Some(sentence_case(&refused.words(id))),
    }
    (card, None)
}

/// `card` of an Account `confirmed` with a key, once its key was looked at.
fn key_card(
    desk: &Desk,
    account: &Account,
    confirmed: &Confirmed,
    mut card: AccountCardDto,
) -> AccountCardDto {
    let id = &account.id;
    match desk.secrets.get(id) {
        Ok(Some(key)) => card.key = Some(masked_key(&key)),
        Ok(None) => {
            card.state = "key-missing".to_string();
            card.words = Some(format!("Its key is not in this Mac's Keychain. {REPLACE}"));
            return card;
        }
        Err(e) => {
            card.words = Some(format!("The Keychain cannot be read: {e}."));
            return card;
        }
    }
    if key_was_refused(desk, id) {
        card.state = "key-refused".to_string();
        card.words = Some(format!(
            "{} refused this key. Seats using it are on their fallback. {REPLACE}",
            provider_name(&account.provider, &confirmed.endpoint)
        ));
    } else {
        card.state = "ready".to_string();
    }
    card
}

/// Whether the last call of `id` in the open project was answered 401 with
/// the key it has now. Read from the journal; what cannot be read is no.
fn key_was_refused(desk: &Desk, id: &str) -> bool {
    let last = || {
        let db = desk.project.as_ref()?.layout.state_db();
        am_store::Reader::open(&db).ok()?.last_call_of(id).ok()?
    };
    let Some(call) = last() else {
        return false;
    };
    // The engine's words for an HTTP error (am-engine's `Failed`).
    call.left_words
        .as_ref()
        .is_some_and(|w| am_store::person_words(w).contains(" failed (HTTP 401)"))
        && key_use::confirmed_at(&desk.places, id)
            .ok()
            .flatten()
            .is_some_and(|at| call.settled_at > at)
}
