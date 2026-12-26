//! Story 5.24 (DR-433; AD-12, AD-15): the card of one keyless Account the
//! person added, once its server on this Mac was asked for its models.
//!
//! The question is [`key_check::ask`]'s one GET with no credential, to the
//! address the Account is confirmed at. It is given up after discovery's
//! limit, makes no Keychain call and records nothing. What the server sent
//! is never shown: only its HTTP status, in the app's own words.

use am_api::AccountCardDto;
use am_providers::local::Limits;
use am_server::{AccountRefusal, AccountRefusalKind as Kind};

use super::card::{CHECK_AGAIN, Desk, Filed, blocking, no, sentence_case};
use super::key_check::{Asked, ask};
use super::*;

/// The card of the Account `id`. Its server is asked only when the Account
/// is confirmed, has no key and is not on one of the app's own ports. One
/// with a key, or at an address that is not this Mac's, is refused.
pub(super) async fn card_health(
    desk: Arc<Desk>,
    id: String,
) -> Result<AccountCardDto, AccountRefusal> {
    let reading = desk.clone();
    let (mut card, server) = blocking(move || listed(&reading, &id)).await?;
    let Some((provider, endpoint)) = server else {
        return Ok(card);
    };
    let asked = ask(
        &desk.check_egress,
        &desk.places,
        &card.id,
        &provider,
        &endpoint,
        None,
        Limits::default().per_request,
    )
    .await;
    let (state, words) = told(asked, &provider, &endpoint.host_shown());
    card.state = state.to_string();
    card.words = words;
    Ok(card)
}

/// The provider and address of a server that is to be asked.
type Server = (String, AccountEndpoint);

/// The card as the page's list gives it, and the server to ask for the rest
/// of it: none when the card is finished.
fn listed(desk: &Desk, id: &str) -> Result<(AccountCardDto, Option<Server>), AccountRefusal> {
    let places = &desk.places;
    let has_a_key = || {
        no(
            Kind::Invalid,
            "this Account has a key, and only a server that needs none is asked here; nothing was sent",
        )
    };
    let filed = Filed::read(places, desk.snapshot().as_ref())?;
    let Some(account) = filed.account(id).filter(|_| !reserved(id)) else {
        return Err(no(
            Kind::NotFound,
            format!(
                "this Mac's {USER_ACCOUNTS_FILE} holds no Account with that id; nothing was sent"
            ),
        ));
    };
    if am_config::key_state(account) == KeyState::Stored {
        return Err(has_a_key());
    }
    // Owner, 2026-12-26: only an address of this Mac, never a provider's or
    // another machine's.
    let elsewhere = || {
        no(
            Kind::Invalid,
            "this Account's address is not one on this Mac (http://127.0.0.1:<port>), and only a server on this Mac is asked here; nothing was sent",
        )
    };
    if !endpoint_of(&account.provider, account.base_url.as_deref(), "base_url")
        .is_ok_and(|at| at.loopback)
    {
        return Err(elsewhere());
    }
    let (mut card, confirmed) = filed.card(places, account);
    let Some(confirmed) = confirmed else {
        return Ok((card, None));
    };
    // The file is read again for the confirmation, and may have moved.
    if confirmed.key == KeyState::Stored {
        return Err(has_a_key());
    }
    if !confirmed.endpoint.loopback {
        return Err(elsewhere());
    }
    let port = confirmed.endpoint.port;
    let own_ports = crate::egress::ProjectDirectory::for_accounts(places).own_ports();
    if own_ports.contains(&port) {
        card.state = "unknown".to_string();
        card.words = Some(sentence_case(&format!(
            "{}, so nothing was sent. Move one of the two to another port, then {CHECK_AGAIN}",
            crate::egress::own_server_words(port)
        )));
        return Ok((card, None));
    }
    Ok((card, Some((confirmed.account.provider, confirmed.endpoint))))
}

/// The card's state and words for how the server `at` answered.
fn told(asked: Asked, provider: &str, at: &str) -> (&'static str, Option<String>) {
    let ollama = provider == OLLAMA;
    let (state, words) = match asked {
        Asked::List(body) => match lists_a_model(&body) {
            Some(true) => return ("ready", None),
            Some(false) if ollama => (
                "no-model",
                format!(
                    "Ollama is running at {at}, but no model is pulled. Run OLLAMA_HOST={at} ollama pull <model>"
                ),
            ),
            Some(false) => (
                "no-model",
                format!("The server at {at} is running, but it lists no model. Load one there"),
            ),
            None => ("unknown", no_list(at)),
        },
        Asked::Unusable => ("unknown", no_list(at)),
        Asked::Silent if ollama => (
            "not-running",
            format!("Ollama is not answering at {at} on this Mac. Start it there"),
        ),
        Asked::Silent => (
            "not-running",
            format!("The server at {at} is not answering on this Mac. Start it"),
        ),
        Asked::Status(status) => {
            let key = match status {
                401 | 403 => " It asks for a key, and this Account has none.",
                _ => "",
            };
            (
                "unknown",
                format!(
                    "The server at {at} answered HTTP {status} instead of its model list.{key} Check it"
                ),
            )
        }
        Asked::Moved => (
            "unknown",
            format!(
                "The server at {at} sent the request on to an address the app does not follow. Check it"
            ),
        ),
    };
    (state, Some(format!("{words}, then {CHECK_AGAIN}.")))
}

fn no_list(at: &str) -> String {
    format!("Something answers at {at}, but not with a model list. Check what runs there")
}

/// Whether a model list names a model: an entry of `data` with an `id`.
/// `None` when `body` is no model list. Ollama has sent an empty list as
/// `data: null`.
fn lists_a_model(body: &[u8]) -> Option<bool> {
    let list: serde_json::Value = serde_json::from_slice(body).ok()?;
    match list.get("data")? {
        serde_json::Value::Array(entries) if entries.is_empty() => Some(false),
        serde_json::Value::Array(entries) => entries
            .iter()
            .any(|entry| entry["id"].as_str().is_some_and(|id| !id.is_empty()))
            .then_some(true),
        serde_json::Value::Null if list["object"] == "list" => Some(false),
        _ => None,
    }
}
