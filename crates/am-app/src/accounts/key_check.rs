//! Story 5.5a (AD-12, AD-15, AD-17): the one request that asks a provider
//! about a new key, before the key is stored.
//!
//! It is one GET of the confirmed endpoint's model list through am-net's
//! client. The client is built for this request alone: its directory
//! answers one Account at its one endpoint, with the app's own ports, and
//! its key store is this one key in memory, so no Keychain entry is made or
//! read. am-net follows no redirect to another host. The caller learns the
//! status and the model ids of a 200; an error's body is never read.
//!
//! Story 5.24: [`ask`] is that request. A keyless Account's card
//! ([`super::server_health`]) asks its server with it too.

use std::time::Duration;

use am_domain::net::AccountStamp;
use am_domain::{
    AuthRef, AuthScheme, BodyChunks, Caller, HostPattern, HttpRequest, SecretError, SecretString,
};
use am_providers::local::{ID_PUNCTUATION, Limits};
use am_server::{AccountRefusal, AccountRefusalKind as Kind};

use super::card::{Desk, KeyedEgressFactory, no};
use super::error_words::{key_not_checked, key_refused};
use super::*;

/// How long the whole answer may take.
const WITHIN: Duration = Duration::from_secs(15);

/// How the check ended.
enum Checked {
    /// The provider answered this HTTP status, with these models on a 200.
    Status(u16, Vec<String>),
    /// No answer came, it was a redirect the app does not follow, or the
    /// app's network check stopped the request.
    NoAnswer,
}

/// What a new key's check came to, once nothing stands in the way of saving
/// it.
pub(super) struct Outcome {
    /// As `account_added` records it: the status, `no_answer` or `skipped`.
    pub(super) recorded: String,
    /// What the person is told when the check proved nothing.
    pub(super) said: Option<String>,
    /// The models of a 200.
    pub(super) models: Vec<String>,
}

impl Outcome {
    pub(super) fn skipped() -> Outcome {
        Outcome {
            recorded: "skipped".to_string(),
            said: None,
            models: Vec::new(),
        }
    }
}

/// The check of a new key (none for a keyless server on this Mac), for an
/// add and for a key replacement: made when `wanted`. Refused when the
/// provider refuses the key, and when the check is skipped for an endpoint
/// that refused a key in this launch.
pub(super) async fn check_new(
    desk: &Desk,
    id: &str,
    provider: &str,
    endpoint: &AccountEndpoint,
    key: Option<&SecretString>,
    wanted: bool,
) -> Result<Outcome, AccountRefusal> {
    let who = provider_name(provider, endpoint);
    let at = endpoint.to_domain().to_string();
    if !wanted {
        // Owner, 2026-12-24: skipping is chosen before the check, never
        // after a refusal.
        if key.is_some() && desk.refused().contains(&at) {
            return Err(no(
                Kind::KeyRefused,
                format!(
                    "{who} refused a key typed here before, so a key for it is stored only once it is checked. This one was not sent"
                ),
            ));
        }
        return Ok(Outcome::skipped());
    }
    let (egress, places) = (&desk.check_egress, &desk.places);
    let answer = check(egress, places, id, provider, endpoint, key).await;
    let (recorded, why, models) = match answer {
        Checked::Status(401 | 403, _) if key.is_some() => {
            desk.refused().insert(at);
            return Err(no(Kind::KeyRefused, key_refused(&who)));
        }
        Checked::Status(status, found) => {
            desk.refused().remove(&at);
            let why = (status != 200).then(|| format!("{who} answered HTTP {status}"));
            (status.to_string(), why, found)
        }
        Checked::NoAnswer => (
            "no_answer".to_string(),
            Some(format!("no answer from {who} could be used")),
            Vec::new(),
        ),
    };
    let said = why.map(|why| match key {
        Some(_) => key_not_checked(&why),
        None => format!("Agentic Manager couldn't read its models: {why}."),
    });
    Ok(Outcome {
        recorded,
        said,
        models,
    })
}

/// The Account whose key is asked about, at the endpoint the person confirmed.
struct OneAccount {
    id: String,
    endpoint: Endpoint,
    keyed: bool,
    own_ports: Vec<u16>,
}

impl EgressDirectory for OneAccount {
    fn seat_hosts(&self, _seat: &str) -> Option<Vec<HostPattern>> {
        None
    }
    fn account_endpoint(&self, account: &str) -> Option<Endpoint> {
        (account == self.id).then(|| self.endpoint.clone())
    }
    fn mcp_endpoint(&self, _server: &str) -> Option<Endpoint> {
        None
    }
    fn account_stamp(&self, account: &str) -> Option<AccountStamp> {
        self.account_endpoint(account).map(|endpoint| AccountStamp {
            endpoint,
            version: String::new(),
            keyed: self.keyed,
        })
    }
    fn own_ports(&self) -> Vec<u16> {
        self.own_ports.clone()
    }
}

/// The new key, in memory only. It is read and never written.
struct OneKey {
    id: String,
    key: Option<SecretString>,
}

impl OneKey {
    fn read_only() -> SecretError {
        SecretError::Store("the key check stores nothing".into())
    }
}

impl SecretStore for OneKey {
    fn exists(&self, account: &str) -> Result<bool, SecretError> {
        Ok(account == self.id && self.key.is_some())
    }
    fn get(&self, account: &str) -> Result<Option<SecretString>, SecretError> {
        Ok(self
            .key
            .as_ref()
            .filter(|_| account == self.id)
            .and_then(trimmed))
    }
    fn set(&self, _account: &str, _secret: SecretString) -> Result<(), SecretError> {
        Err(OneKey::read_only())
    }
    fn delete(&self, _account: &str) -> Result<(), SecretError> {
        Err(OneKey::read_only())
    }
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        Err(OneKey::read_only())
    }
}

/// Asks `endpoint` about `key`, as [`ask`] does.
async fn check(
    egress: &KeyedEgressFactory,
    places: &Places,
    id: &str,
    provider: &str,
    endpoint: &AccountEndpoint,
    key: Option<&SecretString>,
) -> Checked {
    match ask(egress, places, id, provider, endpoint, key, WITHIN).await {
        Asked::Status(status) => Checked::Status(status, Vec::new()),
        Asked::List(body) => Checked::Status(200, models(&body, Limits::default())),
        Asked::Moved | Asked::Silent | Asked::Unusable => Checked::NoAnswer,
    }
}

/// How the one request ended.
pub(super) enum Asked {
    /// This HTTP status, not 200. The body was not read.
    Status(u16),
    /// A 200 with this body: empty when it was too long or cut short.
    List(Vec<u8>),
    /// am-net blocked it: a redirect to an address the app does not follow,
    /// or an address refused before anything was sent.
    Moved,
    /// Nothing answered, or not `within` the time given.
    Silent,
    /// An answer nothing can be read from.
    Unusable,
}

/// Asks `endpoint` for its models as the Account `id` of `provider`, with
/// `key` (none for a keyless server on this Mac), its whole answer `within`
/// that time.
pub(super) async fn ask(
    egress: &KeyedEgressFactory,
    places: &Places,
    id: &str,
    provider: &str,
    endpoint: &AccountEndpoint,
    key: Option<&SecretString>,
    within: Duration,
) -> Asked {
    let directory = OneAccount {
        id: id.to_string(),
        endpoint: endpoint.to_domain(),
        keyed: key.is_some(),
        own_ports: crate::egress::ProjectDirectory::for_accounts(places).own_ports(),
    };
    let secrets = OneKey {
        id: id.to_string(),
        key: key.and_then(trimmed),
    };
    let client = egress(
        Arc::new(directory),
        Arc::new(secrets),
        Arc::new(Blocks::default()),
    );
    // Anthropic's and Ollama's base URLs are the server's root; the others
    // hold the API's path.
    let path = match provider {
        ANTHROPIC | OLLAMA => "/v1/models",
        _ => "/models",
    };
    let scheme = if provider == ANTHROPIC {
        AuthScheme::XApiKey
    } else {
        AuthScheme::Bearer
    };
    let mut request = HttpRequest::get(format!("{}{path}", endpoint.call_base()));
    if provider == ANTHROPIC {
        let version = am_providers::anthropic::ANTHROPIC_VERSION;
        request
            .headers
            .push(("anthropic-version".into(), version.into()));
    }
    request.auth = key.map(|_| AuthRef {
        scheme,
        account_id: id.to_string(),
    });
    request.caller = Some(Caller::Account {
        account: id.to_string(),
        seat: None,
    });
    let answer = async {
        match client.send(request).await {
            Ok(response) if response.status != 200 => Asked::Status(response.status),
            Ok(response) => {
                let max = Limits::default().max_body;
                Asked::List(read(response.body.as_ref(), max).await)
            }
            Err(EgressError::Blocked(_)) => Asked::Moved,
            Err(EgressError::Network(_)) => Asked::Silent,
            Err(_) => Asked::Unusable,
        }
    };
    tokio::time::timeout(within, answer)
        .await
        .unwrap_or(Asked::Silent)
}

/// The body up to `max` bytes; empty when it is longer or cut short (the
/// status alone is what the check is for).
async fn read(body: &dyn BodyChunks, max: usize) -> Vec<u8> {
    let mut all = Vec::new();
    while let Some(chunk) = body.next().await {
        match chunk {
            Ok(chunk) if chunk.len() <= max - all.len() => all.extend_from_slice(&chunk),
            _ => return Vec::new(),
        }
    }
    all
}

/// The ids of a model list, `{"data": [{"id": …}]}`, held to discovery's
/// rules for what a server sends: at most so many, so long, and of plain
/// characters.
fn models(body: &[u8], limits: Limits) -> Vec<String> {
    let list: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let plain = |id: &&str| {
        !id.is_empty()
            && id.chars().count() <= limits.max_id
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ID_PUNCTUATION.contains(c))
    };
    list["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["id"].as_str())
        .filter(plain)
        .take(limits.max_models)
        .map(str::to_string)
        .collect()
}
