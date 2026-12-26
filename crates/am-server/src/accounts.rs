//! Models & Costs › Accounts (epic 5 story 5, '5.5a'; AD-12, AD-15, AD-17):
//! the cards, adding and removing an Account, replacing its key (5.21),
//! changing or confirming where its calls go and moving the open project's
//! old Accounts file here (5.5b).
//!
//! - `GET /api/v1/accounts` (UI class: the masked key is for the window
//!   only): the cards.
//! - `GET /api/v1/accounts/{id}/health` (UI class; story 5.24): the card of
//!   one keyless Account once its server was asked for its models. Its own
//!   path, because `add`, `remove` and `change` are Account ids too.
//! - `POST /api/v1/accounts/add`, `/remove`, `/replace-key`, `/change` and
//!   `/migrate` (UI class; the
//!   guard refuses the CLI token, 403 `ui-class-only`). Call 1 names the Account and what
//!   to do; am-app's [`AccountsDesk`] plans it and writes nothing. The
//!   answer is 202 with the sentence to confirm, and a single-use confirm
//!   token goes to the asking session's live socket only (none: 409
//!   `websocket-required`). Call 2 repeats the request with the token: it is
//!   planned again, and the token is taken only for the same request, the
//!   same sentence and the same state read (the desk's binding); anything
//!   else is 403 `confirm-token-invalid`, nothing done, the token used up.
//! - A key is accepted only with a token. It is text only in [`add`],
//!   [`replace_key`] and [`change`], which make it a `SecretString` before
//!   anything else; no answer holds it, and a body that cannot be read is
//!   refused without the reader's own words. [`migrate`] takes none.
//! - Each also needs the Account's id typed (a migrate every id it adds, in
//!   order), and all but an add an explicit yes, checked after the token is
//!   taken and before the desk is asked. A removal a person confirmed before it was cut short,
//!   whose Account has left the file, takes the token alone. The token of an
//!   add, a replacement or a change is bound to whether the key is checked.
//! - A migrate acts on the open project; a body that names one is refused.
//!
//! No engine, Assistant, Proposal, import or CLI path reaches the desk's
//! writes: only these UI-class handlers call them, with the person.

use am_api::{
    AccountCardDto, AccountDoneDto, AccountIssuedDto, AccountsDto, AddAccountBody,
    ChangeAccountBody, ConfirmIssuedDto, MigrateAccountsBody, MigrateEntryDto, RemoveAccountBody,
    ReplaceKeyBody,
};
use am_domain::{Actor, BoxFuture, SecretString};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::guard::Authed;
use crate::redacted;
use crate::state::AppState;

/// The confirm token's item: this Mac's Accounts file as a whole.
const ITEM: &str = "accounts";

/// The Account a person asks to add. It holds no key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddAsk {
    pub id: String,
    pub provider: String,
    pub name: Option<String>,
    pub base_url: Option<String>,
    pub no_key: bool,
}

/// Which key an add asks the person for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyStep {
    /// A new key, stored once it is accepted.
    New,
    /// The Keychain holds a key under this id whose destination nobody
    /// confirmed: the same key is typed again.
    SameAsStored,
    /// The Keychain holds a key confirmed for this very destination.
    Reused,
    /// The server needs no key.
    None,
}

impl KeyStep {
    fn word(self) -> &'static str {
        match self {
            KeyStep::New => "new",
            KeyStep::SameAsStored => "same-as-stored",
            KeyStep::Reused => "reused",
            KeyStep::None => "none",
        }
    }
}

/// What an add would do, for the person to confirm. `binding` is a hash of
/// the request, the sentence and everything the plan read.
pub struct AddPlanned {
    pub sentence: String,
    pub host_words: String,
    pub key: KeyStep,
    pub binding: String,
}

/// The key that came with the confirmed add or replacement. No `Debug`.
pub struct NewKey {
    pub key: Option<SecretString>,
    /// Whether the provider is asked about the key first.
    pub check: bool,
    /// The person's yes to a key without its provider's usual beginning.
    pub looks_wrong_ok: bool,
}

/// The Account a person asks to remove, and whether its key stays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveAsk {
    pub id: String,
    pub keep_key: bool,
}

/// What a removal needs.
pub enum RemovePlanned {
    /// The person confirms `sentence`; `binding` as [`AddPlanned`]'s.
    Confirm { sentence: String, binding: String },
    /// A person confirmed this removal before it was cut short: only its
    /// record is left to write, and nothing is typed or deleted. `sentence`
    /// says so; `binding` as above.
    Finish { sentence: String, binding: String },
}

/// The Account whose key a person asks to replace. It holds no key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplaceAsk {
    pub id: String,
}

/// What a key replacement would do; `binding` as [`AddPlanned`]'s.
pub struct ReplacePlanned {
    pub sentence: String,
    pub host_words: String,
    pub binding: String,
}

/// The Account a person asks to change or confirm, and where its calls go
/// from now on (story 5.5b). With neither provider nor address it is
/// confirmed where an unfinished change, else its entry, sends them; with
/// `no_key`, which types no key, always where its entry does. It holds no
/// key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeAsk {
    pub id: String,
    pub provider: Option<String>,
    pub base_url: Option<String>,
    pub no_key: bool,
}

/// What a change does about the Account's key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKey {
    /// A new key is typed, and the stored one deleted.
    New,
    /// The stored key stays, unread.
    Kept,
    /// The server needs no key.
    None,
}

impl ChangeKey {
    fn word(self) -> &'static str {
        match self {
            ChangeKey::New => "new",
            ChangeKey::Kept => "kept",
            ChangeKey::None => "none",
        }
    }
}

/// What a change would do; `from` and `to` are the two destinations side by
/// side, `binding` as [`AddPlanned`]'s.
pub struct ChangePlanned {
    pub sentence: String,
    pub host_words: String,
    pub from: String,
    pub to: String,
    pub key: ChangeKey,
    pub binding: String,
}

/// Moving the open project's old Accounts file to this Mac (story 5.5b):
/// the new id (second) of each Account (first) whose id this Mac holds at
/// another destination; or, with `rollback`, putting the file back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrateAsk {
    pub renames: Vec<(String, String)>,
    pub rollback: bool,
}

/// What a migrate would do: each Account of the file, and what the person
/// types to confirm it, in order. `binding` as [`AddPlanned`]'s.
pub struct MigratePlanned {
    pub sentence: String,
    pub entries: Vec<MigrateEntryDto>,
    pub typed: Vec<String>,
    pub binding: String,
}

/// Why the desk refused, as the routes answer it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountRefusalKind {
    /// A seat, a workflow step or a Source names the Account.
    InUse,
    /// A known project could not be checked for uses of it.
    Unreachable,
    NotFound,
    /// The request is not one the app takes (an id, a provider, a URL).
    Invalid,
    /// What was read changed since the person was shown it.
    Changed,
    /// This Mac holds an id of the old file at another destination: a new id
    /// is asked for (`details`: each id with both destinations).
    Clash,
    /// The key cannot be a key (empty, spaces, quotes, hidden characters).
    KeyShape,
    /// The key lacks its provider's usual beginning.
    KeyLooksWrong,
    /// The typed key is not the one the Keychain holds.
    KeyMismatch,
    /// The provider refused the key.
    KeyRefused,
    /// Anything else, in words.
    Failed,
}

impl AccountRefusalKind {
    fn answer(self) -> (StatusCode, &'static str) {
        match self {
            AccountRefusalKind::InUse => (StatusCode::CONFLICT, "account-in-use"),
            AccountRefusalKind::Unreachable => (StatusCode::CONFLICT, "projects-unreachable"),
            AccountRefusalKind::NotFound => (StatusCode::NOT_FOUND, "account-not-found"),
            AccountRefusalKind::Invalid => (StatusCode::BAD_REQUEST, "account-invalid"),
            AccountRefusalKind::Changed => (StatusCode::CONFLICT, "account-changed"),
            AccountRefusalKind::Clash => (StatusCode::CONFLICT, "account-clash"),
            AccountRefusalKind::KeyShape => (StatusCode::UNPROCESSABLE_ENTITY, "key-not-usable"),
            AccountRefusalKind::KeyLooksWrong => {
                (StatusCode::UNPROCESSABLE_ENTITY, "key-looks-wrong")
            }
            AccountRefusalKind::KeyMismatch => (StatusCode::CONFLICT, "key-mismatch"),
            AccountRefusalKind::KeyRefused => (StatusCode::UNPROCESSABLE_ENTITY, "key-refused"),
            AccountRefusalKind::Failed => (StatusCode::INTERNAL_SERVER_ERROR, "account-failed"),
        }
    }
}

/// A refusal of the desk: its kind, its words, what to do, and structured
/// context (the places that name an Account). Never key text.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountRefusal {
    pub kind: AccountRefusalKind,
    pub words: String,
    pub fix: Option<String>,
    pub details: Option<serde_json::Value>,
}

/// am-app's Accounts desk (AD-15): plans write nothing; the changes
/// refuse any actor but a person, and anything whose `binding` is not what
/// the same plan gives now.
pub trait AccountsDesk: Send + Sync {
    /// The page's cards. It asks LM Studio and Ollama, and no server the
    /// person added: such a card is `checking`.
    fn cards(&self) -> BoxFuture<Result<AccountsDto, AccountRefusal>>;
    /// Story 5.24: the card of the keyless Account `id` once its server was
    /// asked for its models, with no Keychain call. An Account with a key, or
    /// at an address off this Mac, is refused, and one that is not in order
    /// keeps its card, all unasked.
    fn card_health(&self, id: String) -> BoxFuture<Result<AccountCardDto, AccountRefusal>>;
    fn plan_add(&self, ask: AddAsk) -> Result<AddPlanned, AccountRefusal>;
    fn add(
        &self,
        by: Actor,
        ask: AddAsk,
        binding: String,
        key: NewKey,
    ) -> BoxFuture<Result<AccountDoneDto, AccountRefusal>>;
    fn plan_remove(&self, ask: RemoveAsk) -> Result<RemovePlanned, AccountRefusal>;
    fn remove(
        &self,
        by: Actor,
        ask: RemoveAsk,
        binding: String,
    ) -> Result<AccountDoneDto, AccountRefusal>;
    /// Story 5.21 (AD-15 *Key replacement*): makes no Keychain call and
    /// sends nothing.
    fn plan_replace(&self, ask: ReplaceAsk) -> Result<ReplacePlanned, AccountRefusal>;
    fn replace_key(
        &self,
        by: Actor,
        ask: ReplaceAsk,
        binding: String,
        key: NewKey,
    ) -> BoxFuture<Result<AccountDoneDto, AccountRefusal>>;
    /// Story 5.5b (AD-15 *Change*): makes no Keychain call and sends nothing.
    fn plan_change(&self, ask: ChangeAsk) -> Result<ChangePlanned, AccountRefusal>;
    fn change(
        &self,
        by: Actor,
        ask: ChangeAsk,
        binding: String,
        key: NewKey,
    ) -> BoxFuture<Result<AccountDoneDto, AccountRefusal>>;
    /// Story 5.5b (AD-15 *Migrate while the project is open*): neither call
    /// touches the Keychain.
    fn plan_migrate(&self, ask: MigrateAsk) -> Result<MigratePlanned, AccountRefusal>;
    fn migrate(
        &self,
        by: Actor,
        ask: MigrateAsk,
        binding: String,
    ) -> Result<AccountDoneDto, AccountRefusal>;
}

/// The 202 of a first call that says only `sentence`.
fn issued_dto(issued: ConfirmIssuedDto, sentence: String) -> AccountIssuedDto {
    AccountIssuedDto {
        request_id: issued.request_id,
        expires_at: issued.expires_at,
        sentence,
        finish: None,
        host_words: None,
        key: None,
        from: None,
        to: None,
        entries: None,
        typed: None,
    }
}

/// The person who confirms: the owner at the app's window (AD-15).
fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn refused(r: AccountRefusal) -> Response {
    let (status, code) = r.kind.answer();
    let words = redacted::text(&r.words);
    let fix = r.fix.as_deref().map(redacted::text);
    match r.details {
        Some(d) => {
            envelope::error_with_details(status, code, &words, fix.as_deref(), redacted::value(&d))
        }
        None => envelope::error(status, code, &words, fix.as_deref()),
    }
}

fn no_desk() -> Response {
    envelope::error(
        StatusCode::SERVICE_UNAVAILABLE,
        "no-accounts-desk",
        "This server was started without this Mac's Accounts, so it shows and changes none. Nothing was written.",
        Some("Open the app with `agentic serve`."),
    )
}

fn token_invalid() -> Response {
    envelope::error(
        StatusCode::FORBIDDEN,
        "confirm-token-invalid",
        "This confirmation is not valid for this request: it was used already, it is older than two minutes, it was sent for another request, session or window, something it was shown for changed since, or its window's connection closed. It is used up now. Nothing was written.",
        Some("Start again to see how things are now."),
    )
}

fn done(result: Result<AccountDoneDto, AccountRefusal>) -> Response {
    match result {
        Ok(dto) => redacted::json(StatusCode::OK, &dto),
        Err(r) => refused(r),
    }
}

/// The session's id, for its tokens.
fn session(authed: Option<Extension<Authed>>) -> Option<String> {
    match authed.as_deref() {
        Some(Authed::Session { sid, .. }) => Some(sid.clone()),
        _ => None,
    }
}

fn burn(state: &AppState, token: &Option<String>) {
    if let Some(t) = token {
        state.confirm().burn(t);
    }
}

/// `GET /api/v1/accounts`.
pub(crate) async fn list(State(state): State<AppState>) -> Response {
    let Some(desk) = state.accounts_desk() else {
        return no_desk();
    };
    match desk.cards().await {
        Ok(dto) => {
            let Ok(mut page) = serde_json::to_value(&dto).map(|v| redacted::value(&v)) else {
                return envelope::internal();
            };
            // The masked key alone goes round the redaction layer, which
            // would take it for a piece of a key.
            for (at, card) in dto.cards.iter().enumerate() {
                page["cards"][at]["key"] = card.key.clone().into();
            }
            envelope::json(StatusCode::OK, &page)
        }
        Err(r) => refused(r),
    }
}

/// `GET /api/v1/accounts/{id}/health` (story 5.24). Its card has no key, so
/// all of it is redacted.
pub(crate) async fn health(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(desk) = state.accounts_desk() else {
        return no_desk();
    };
    match desk.card_health(id).await {
        Ok(card) => redacted::json(StatusCode::OK, &card),
        Err(r) => refused(r),
    }
}

/// `POST /api/v1/accounts/add`: the guard has checked the session, its CSRF
/// value and the Origin.
pub(crate) async fn add(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let Ok(mut body) = serde_json::from_slice::<AddAccountBody>(&body) else {
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request(
            "The body must be JSON {\"id\", \"provider\", \"noKey\"} with an optional \"name\", \"baseUrl\" and \"checkKey\"; the second call adds \"confirmToken\", \"typedId\" and \"key\".",
        );
    };
    let key = body.key.take().map(SecretString::new);
    let token = body.confirm_token;
    let Some(sid) = session(authed) else {
        burn(&state, &token);
        return envelope::session_required();
    };
    let Some(desk) = state.accounts_desk() else {
        burn(&state, &token);
        return no_desk();
    };
    if token.is_none() && key.is_some() {
        return envelope::bad_request(
            "A key is taken only with the confirmation, on the second call. It was dropped; nothing was written.",
        );
    }
    let ask = AddAsk {
        id: body.id,
        provider: body.provider,
        name: body.name,
        base_url: body.base_url,
        no_key: body.no_key,
    };
    let (planner, asked) = (desk.clone(), ask.clone());
    let planned = match tokio::task::spawn_blocking(move || planner.plan_add(asked)).await {
        Ok(Ok(p)) => p,
        Ok(Err(r)) => return refused_plan(&state, &token, r),
        Err(_) => {
            burn(&state, &token);
            return envelope::internal();
        }
    };
    let check = body.check_key.unwrap_or(true);
    let decision = format!(
        "add#{}#check={check}#{}#{}#{}",
        planned.binding,
        planned.key.word(),
        planned.host_words,
        planned.sentence
    );
    let req = crate::confirm::Request {
        sid: &sid,
        item_id: ITEM,
        decision: &decision,
        amount: 0,
    };
    let Some(token) = token else {
        let issued = state.confirm().issue(&req, state.now());
        return match issued {
            Some(i) => redacted::json(
                StatusCode::ACCEPTED,
                &AccountIssuedDto {
                    host_words: Some(planned.host_words),
                    key: Some(planned.key.word().to_string()),
                    ..issued_dto(i, planned.sentence)
                },
            ),
            None => envelope::websocket_required_for("Adding an Account"),
        };
    };
    if !state.confirm().take(&token, &req, state.now()) {
        return token_invalid();
    }
    if body.typed_id.as_deref() != Some(ask.id.as_str()) {
        return envelope::bad_request(
            "An Account is added only with its id typed exactly. The confirmation is used up and the key was dropped; nothing was added.",
        );
    }
    let new_key = NewKey {
        key,
        check,
        looks_wrong_ok: body.key_looks_wrong_ok.unwrap_or(false),
    };
    // In a task of its own: a window closed now does not cut it in two.
    let work = desk.add(owner(), ask, planned.binding, new_key);
    match tokio::spawn(work).await {
        Ok(result) => done(result),
        Err(_) => envelope::internal(),
    }
}

/// `POST /api/v1/accounts/remove`: the guard has checked the session, its
/// CSRF value and the Origin.
pub(crate) async fn remove(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let Ok(body) = serde_json::from_slice::<RemoveAccountBody>(&body) else {
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request(
            "The body must be JSON {\"id\", \"keepKey\"}; the second call adds \"confirmToken\", \"typedId\" and \"yes\".",
        );
    };
    let token = body.confirm_token;
    let Some(sid) = session(authed) else {
        burn(&state, &token);
        return envelope::session_required();
    };
    let Some(desk) = state.accounts_desk() else {
        burn(&state, &token);
        return no_desk();
    };
    let ask = RemoveAsk {
        id: body.id,
        keep_key: body.keep_key,
    };
    let (planner, asked) = (desk.clone(), ask.clone());
    let planned = match tokio::task::spawn_blocking(move || planner.plan_remove(asked)).await {
        Ok(Ok(p)) => p,
        Ok(Err(r)) => return refused_plan(&state, &token, r),
        Err(_) => {
            burn(&state, &token);
            return envelope::internal();
        }
    };
    let (finish, sentence, binding) = match planned {
        RemovePlanned::Confirm { sentence, binding } => (false, sentence, binding),
        RemovePlanned::Finish { sentence, binding } => (true, sentence, binding),
    };
    let decision = format!("remove#finish={finish}#{binding}#{sentence}");
    let req = crate::confirm::Request {
        sid: &sid,
        item_id: ITEM,
        decision: &decision,
        amount: 0,
    };
    let Some(token) = token else {
        let issued = state.confirm().issue(&req, state.now());
        return match issued {
            Some(i) => redacted::json(
                StatusCode::ACCEPTED,
                &AccountIssuedDto {
                    finish: finish.then_some(true),
                    ..issued_dto(i, sentence)
                },
            ),
            None => envelope::websocket_required_for("Removing an Account"),
        };
    };
    if !state.confirm().take(&token, &req, state.now()) {
        return token_invalid();
    }
    let typed = body.typed_id.as_deref() == Some(ask.id.as_str()) && body.yes == Some(true);
    if !finish && !typed {
        return envelope::bad_request(
            "An Account is removed only with its id typed exactly and a yes. The confirmation is used up; nothing was removed.",
        );
    }
    match tokio::task::spawn_blocking(move || desk.remove(owner(), ask, binding)).await {
        Ok(result) => done(result),
        Err(_) => envelope::internal(),
    }
}

/// `POST /api/v1/accounts/replace-key`: the guard has checked the session,
/// its CSRF value and the Origin.
pub(crate) async fn replace_key(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let Ok(mut body) = serde_json::from_slice::<ReplaceKeyBody>(&body) else {
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request(
            "The body must be JSON {\"id\"} with an optional \"checkKey\"; the second call adds \"confirmToken\", \"typedId\", \"yes\" and \"key\".",
        );
    };
    let key = body.key.take().map(SecretString::new);
    let token = body.confirm_token;
    let Some(sid) = session(authed) else {
        burn(&state, &token);
        return envelope::session_required();
    };
    let Some(desk) = state.accounts_desk() else {
        burn(&state, &token);
        return no_desk();
    };
    if token.is_none() && key.is_some() {
        return envelope::bad_request(
            "A key is taken only with the confirmation, on the second call. It was dropped; nothing was written.",
        );
    }
    let ask = ReplaceAsk { id: body.id };
    let (planner, asked) = (desk.clone(), ask.clone());
    let planned = match tokio::task::spawn_blocking(move || planner.plan_replace(asked)).await {
        Ok(Ok(p)) => p,
        Ok(Err(r)) => return refused_plan(&state, &token, r),
        Err(_) => {
            burn(&state, &token);
            return envelope::internal();
        }
    };
    let check = body.check_key.unwrap_or(true);
    let decision = format!(
        "replace-key#{}#check={check}#{}#{}",
        planned.binding, planned.host_words, planned.sentence
    );
    let req = crate::confirm::Request {
        sid: &sid,
        item_id: ITEM,
        decision: &decision,
        amount: 0,
    };
    let Some(token) = token else {
        let issued = state.confirm().issue(&req, state.now());
        return match issued {
            Some(i) => redacted::json(
                StatusCode::ACCEPTED,
                &AccountIssuedDto {
                    host_words: Some(planned.host_words),
                    ..issued_dto(i, planned.sentence)
                },
            ),
            None => envelope::websocket_required_for("Replacing a key"),
        };
    };
    if !state.confirm().take(&token, &req, state.now()) {
        return token_invalid();
    }
    if body.typed_id.as_deref() != Some(ask.id.as_str()) || body.yes != Some(true) {
        return envelope::bad_request(
            "A key is replaced only with the Account's id typed exactly and a yes. The confirmation is used up and the new key was dropped; nothing was replaced.",
        );
    }
    let new_key = NewKey {
        key,
        check,
        looks_wrong_ok: body.key_looks_wrong_ok.unwrap_or(false),
    };
    // In a task of its own: a window closed now does not cut it in two.
    let work = desk.replace_key(owner(), ask, planned.binding, new_key);
    match tokio::spawn(work).await {
        Ok(result) => done(result),
        Err(_) => envelope::internal(),
    }
}

/// `POST /api/v1/accounts/change` (story 5.5b): the guard has checked the
/// session, its CSRF value and the Origin.
pub(crate) async fn change(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let Ok(mut body) = serde_json::from_slice::<ChangeAccountBody>(&body) else {
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request(
            "The body must be JSON {\"id\", \"noKey\"} with an optional \"provider\", \"baseUrl\" and \"checkKey\"; the second call adds \"confirmToken\", \"typedId\", \"yes\" and, when one is asked for, \"key\".",
        );
    };
    let key = body.key.take().map(SecretString::new);
    let token = body.confirm_token;
    let Some(sid) = session(authed) else {
        burn(&state, &token);
        return envelope::session_required();
    };
    let Some(desk) = state.accounts_desk() else {
        burn(&state, &token);
        return no_desk();
    };
    if token.is_none() && key.is_some() {
        return envelope::bad_request(
            "A key is taken only with the confirmation, on the second call. It was dropped; nothing was written.",
        );
    }
    let ask = ChangeAsk {
        id: body.id,
        provider: body.provider,
        base_url: body.base_url,
        no_key: body.no_key,
    };
    let (planner, asked) = (desk.clone(), ask.clone());
    let planned = match tokio::task::spawn_blocking(move || planner.plan_change(asked)).await {
        Ok(Ok(p)) => p,
        Ok(Err(r)) => return refused_plan(&state, &token, r),
        Err(_) => {
            burn(&state, &token);
            return envelope::internal();
        }
    };
    let check = body.check_key.unwrap_or(true);
    let decision = format!(
        "change#{}#check={check}#{}#{}#{}#{}#{}",
        planned.binding,
        planned.key.word(),
        planned.from,
        planned.to,
        planned.host_words,
        planned.sentence
    );
    let req = crate::confirm::Request {
        sid: &sid,
        item_id: ITEM,
        decision: &decision,
        amount: 0,
    };
    let Some(token) = token else {
        let issued = state.confirm().issue(&req, state.now());
        return match issued {
            Some(i) => redacted::json(
                StatusCode::ACCEPTED,
                &AccountIssuedDto {
                    host_words: Some(planned.host_words),
                    key: Some(planned.key.word().to_string()),
                    from: Some(planned.from),
                    to: Some(planned.to),
                    ..issued_dto(i, planned.sentence)
                },
            ),
            None => envelope::websocket_required_for("Changing an Account"),
        };
    };
    if !state.confirm().take(&token, &req, state.now()) {
        return token_invalid();
    }
    if body.typed_id.as_deref() != Some(ask.id.as_str()) || body.yes != Some(true) {
        return envelope::bad_request(
            "An Account is changed only with its id typed exactly and a yes. The confirmation is used up and any key was dropped; nothing was changed.",
        );
    }
    let new_key = NewKey {
        key,
        check,
        looks_wrong_ok: body.key_looks_wrong_ok.unwrap_or(false),
    };
    // In a task of its own: a window closed now does not cut it in two.
    let work = desk.change(owner(), ask, planned.binding, new_key);
    match tokio::spawn(work).await {
        Ok(result) => done(result),
        Err(_) => envelope::internal(),
    }
}

/// `POST /api/v1/accounts/migrate` (story 5.5b): the guard has checked the
/// session, its CSRF value and the Origin. The project is the open one.
pub(crate) async fn migrate(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let Ok(body) = serde_json::from_slice::<MigrateAccountsBody>(&body) else {
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request(
            "The body must be JSON {\"renames\": [{\"old\", \"new\"}], \"rollback\"} and names no project; the second call adds \"confirmToken\", \"typedIds\" and \"yes\".",
        );
    };
    let token = body.confirm_token;
    let Some(sid) = session(authed) else {
        burn(&state, &token);
        return envelope::session_required();
    };
    let Some(desk) = state.accounts_desk() else {
        burn(&state, &token);
        return no_desk();
    };
    let ask = MigrateAsk {
        renames: body.renames.into_iter().map(|r| (r.old, r.new)).collect(),
        rollback: body.rollback,
    };
    let (planner, asked) = (desk.clone(), ask.clone());
    let planned = match tokio::task::spawn_blocking(move || planner.plan_migrate(asked)).await {
        Ok(Ok(p)) => p,
        Ok(Err(r)) => return refused_plan(&state, &token, r),
        Err(_) => {
            burn(&state, &token);
            return envelope::internal();
        }
    };
    let decision = format!(
        "migrate#rollback={}#{}#{:?}#{}",
        ask.rollback, planned.binding, planned.typed, planned.sentence
    );
    let req = crate::confirm::Request {
        sid: &sid,
        item_id: ITEM,
        decision: &decision,
        amount: 0,
    };
    let Some(token) = token else {
        let issued = state.confirm().issue(&req, state.now());
        return match issued {
            Some(i) => redacted::json(
                StatusCode::ACCEPTED,
                &AccountIssuedDto {
                    entries: Some(planned.entries),
                    typed: Some(planned.typed),
                    ..issued_dto(i, planned.sentence)
                },
            ),
            None => envelope::websocket_required_for("Moving a project's Accounts"),
        };
    };
    if !state.confirm().take(&token, &req, state.now()) {
        return token_invalid();
    }
    if body.typed_ids.as_ref() != Some(&planned.typed) || body.yes != Some(true) {
        return envelope::bad_request(
            "This is done only with everything it asks for typed exactly, in order, and a yes. The confirmation is used up; nothing was written.",
        );
    }
    // A blocking task is never cut short by a window closed meanwhile.
    let work = move || desk.migrate(owner(), ask, planned.binding);
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => done(result),
        Err(_) => envelope::internal(),
    }
}

/// A refused plan. A token confirms only what it was shown for: with the
/// request now refused, it confirms nothing.
fn refused_plan(state: &AppState, token: &Option<String>, r: AccountRefusal) -> Response {
    if token.is_some() {
        burn(state, token);
        return token_invalid();
    }
    refused(r)
}
