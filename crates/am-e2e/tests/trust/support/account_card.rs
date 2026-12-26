//! Story 5.5a: the real Accounts desk (`am_app::accounts::card`) behind the
//! real server, for the Account card's trust tests. The Keychain is the
//! recording double of `support/rule_12.rs` (`crate::rule12`), the wire its
//! scripted resolver and transport under the real `NetEgress`
//! (`crate::net`), the HTTP and socket client `support/server.rs`
//! (`crate::server`). No network beyond 127.0.0.1.
#![allow(dead_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_app::accounts::card::{CardParts, KeyedEgressFactory, ProjectReads, desk};
use am_app::runtime::Opened;
use am_domain::net::EgressDirectory;
use am_domain::{AuditSink, Clock, EgressClient, SecretStore};
use am_server::{AppState, bind, router, serve_router};
use am_testkit::{FakeClock, FakeProjectIdentity, FakeSecretStore};
use serde_json::{Value, json};

use crate::net::roomy;
use crate::rule12::{Env, Recording, Wire};
use crate::server::{Resp, SESSION, Session, T0, Ws, raw, req, upgrade, ws_headers};

pub const LIST: &str = "/api/v1/accounts";
pub const ADD: &str = "/api/v1/accounts/add";
pub const REMOVE: &str = "/api/v1/accounts/remove";
/// Story 5.21: replace an Account's key from its card.
pub const REPLACE: &str = "/api/v1/accounts/replace-key";
/// Story 5.5b: change or confirm an Account, and move the open project's old
/// file, from the card.
pub const CHANGE: &str = "/api/v1/accounts/change";
pub const MIGRATE: &str = "/api/v1/accounts/migrate";
/// The button that confirms an Account, as the card names it.
pub const CONFIRM_ACTION: &str = "Confirm…";
/// The button that opens the replacement, as the card names it.
pub const REPLACE_ACTION: &str = "Replace key…";
/// The one request of an Anthropic key check, without its query.
pub const ANTHROPIC_MODELS: &str = "https://api.anthropic.com/v1/models";

/// The key check's client: the real `NetEgress` on `wire`, over the
/// directory and the one-key store the desk hands it.
pub fn check_on(wire: &Wire) -> KeyedEgressFactory {
    let (resolver, transport) = (wire.resolver.clone(), wire.transport.clone());
    Arc::new(
        move |directory: Arc<dyn EgressDirectory>,
              secrets: Arc<dyn SecretStore>,
              audit: Arc<dyn AuditSink>| {
            Arc::new(am_net::NetEgress::with_seams(
                directory,
                secrets,
                audit,
                am_net::Seams {
                    resolver: resolver.clone(),
                    transport: transport.clone(),
                    limits: roomy(),
                },
            )) as Arc<dyn EgressClient>
        },
    )
}

/// `env`'s project, open as `opened`, as `agentic serve` hands it to the
/// desk: serve's own store (story 5.5b).
pub fn reads(env: &Env, opened: &Opened) -> ProjectReads {
    ProjectReads {
        root: env.root.clone(),
        layout: opened.layout.clone(),
        project_id: opened.project_id,
        store: opened.store.handle(),
        writer: am_app::accounts::card::project_writer(&env.root, &opened.store),
        after_migrate: Arc::new(|| {}),
    }
}

/// The served app with the desk on `env`'s HOME.
pub struct Card {
    pub port: u16,
    pub state: AppState,
    pub clock: Arc<FakeClock>,
    pub store: Arc<Recording>,
    /// Every answer's head and body, and every frame, as received.
    pub seen: Mutex<Vec<String>>,
}

pub async fn serve(
    env: &Env,
    keychain: &Arc<FakeSecretStore>,
    wire: &Wire,
    project: Option<ProjectReads>,
) -> Card {
    let store = Recording::new(keychain);
    let desk = desk(CardParts {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        secrets: store.clone(),
        egress: wire.factory(store.clone()),
        check_egress: check_on(wire),
        project,
    });
    let clock = FakeClock::at(T0);
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port)
        .clock(clock.clone() as Arc<dyn Clock>)
        .accounts_desk(desk)
        .build();
    let app = router(state.clone());
    tokio::spawn(async move {
        let _ = serve_router(listener, app, std::future::pending()).await;
    });
    Card {
        port,
        state,
        clock,
        store,
        seen: Mutex::new(Vec::new()),
    }
}

/// A signed-in browser with its socket open.
pub struct Browser {
    pub session: Session,
    ws: Ws,
}

impl Card {
    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    /// Everything any client was sent so far.
    pub fn all_seen(&self) -> String {
        self.seen.lock().unwrap().join("\n")
    }

    async fn send(&self, method: &str, path: &str, headers: &[(&str, String)], body: &str) -> Resp {
        let mut all = vec![("Host", self.host())];
        all.extend(headers.iter().cloned());
        let r = raw(self.port, req(method, path, &all, body)).await;
        self.seen.lock().unwrap().push(r.text());
        r
    }

    /// A signed-in session with no socket open.
    pub async fn sign_in(&self) -> Session {
        let code = self.state.issue_launch_code();
        let origin = [("Origin", self.origin())];
        let body = json!({ "code": code }).to_string();
        let r = self.send("POST", SESSION, &origin, &body).await;
        assert_eq!(r.status, 200, "{}", r.text());
        let cookie = r.header("set-cookie")[0]
            .split(';')
            .next()
            .unwrap()
            .to_string();
        let csrf: Value = serde_json::from_str(&r.body).unwrap();
        Session {
            sid: cookie.split_once('=').unwrap().1.to_string(),
            cookie,
            csrf: csrf["csrf"].as_str().unwrap().to_string(),
        }
    }

    pub async fn browser(&self) -> Browser {
        let session = self.sign_in().await;
        let headers = ws_headers(
            &self.host(),
            Some(&self.origin()),
            Some(&session.cookie),
            Some(&session.protocol()),
        );
        let ws = upgrade(self.port, "/api/v1/events", &headers)
            .await
            .unwrap_or_else(|r| panic!("upgrade refused:\n{}", r.text()));
        Browser { session, ws }
    }

    pub async fn get(&self, by: &Browser, path: &str) -> Resp {
        let mut headers = by.session.auth();
        headers.push(("Origin", self.origin()));
        self.send("GET", path, &headers, "").await
    }

    pub async fn post(&self, by: &Browser, path: &str, body: &Value) -> Resp {
        self.post_as(&by.session, path, body).await
    }

    pub async fn post_as(&self, by: &Session, path: &str, body: &Value) -> Resp {
        let mut headers = by.auth();
        headers.push(("Origin", self.origin()));
        self.send("POST", path, &headers, &body.to_string()).await
    }

    /// The page's card of the Account `id`.
    pub async fn card_of(&self, by: &Browser, id: &str) -> Value {
        let r = self.get(by, LIST).await;
        assert_eq!(r.status, 200, "{}", r.text());
        let page: Value = serde_json::from_str(&r.body).unwrap();
        let cards = page["cards"].as_array().expect("the cards");
        cards
            .iter()
            .find(|c| c["id"] == id)
            .unwrap_or_else(|| panic!("no card of {id}: {}", r.body))
            .clone()
    }

    /// The same request with the CLI token and no session.
    pub async fn cli(&self, path: &str, body: &Value) -> Resp {
        let token = self.state.cli_token().expose().to_string();
        self.send(
            "POST",
            path,
            &[("X-AM-CLI-Token", token)],
            &body.to_string(),
        )
        .await
    }

    /// The next `confirm.token` on `by`'s socket within `wait`.
    pub async fn token(&self, by: &mut Browser, wait: Duration) -> Option<String> {
        while let Some((_, payload)) = by.ws.next_frame(wait).await {
            let text = String::from_utf8_lossy(&payload).to_string();
            self.seen.lock().unwrap().push(text.clone());
            let frame: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            if frame["kind"] == "confirm.token" {
                return frame["data"]["token"].as_str().map(str::to_string);
            }
        }
        None
    }

    /// Call 1 and its token.
    pub async fn ask(&self, by: &mut Browser, path: &str, body: &Value) -> (Resp, String) {
        let r = self.post(by, path, body).await;
        assert_eq!(r.status, 202, "{}", r.text());
        let token = self
            .token(by, Duration::from_secs(5))
            .await
            .expect("a confirm.token frame");
        (r, token)
    }

    /// Both calls: `more` goes with the second, but for the choice about the
    /// check, which the token is bound to. An add is sent with its id typed.
    pub async fn confirm(&self, by: &mut Browser, path: &str, body: &Value, more: Value) -> Resp {
        let mut first = body.clone();
        if let Some(check) = more.get("checkKey") {
            first["checkKey"] = check.clone();
        }
        let (_, token) = self.ask(by, path, &first).await;
        let mut second = with(first, json!({ "confirmToken": token }));
        if path == ADD {
            second["typedId"] = body["id"].clone();
        }
        self.post(by, path, &with(second, more)).await
    }
}

/// `body` with the fields of `more` set.
pub fn with(mut body: Value, more: Value) -> Value {
    for (k, v) in more.as_object().unwrap() {
        body[k] = v.clone();
    }
    body
}

pub fn anthropic(id: &str) -> Value {
    json!({ "id": id, "provider": "anthropic", "noKey": false })
}

pub fn compatible(id: &str, url: &str) -> Value {
    json!({ "id": id, "provider": "openai-compatible", "baseUrl": url, "noKey": false })
}

pub fn removal(id: &str) -> Value {
    json!({ "id": id, "keepKey": false })
}

/// Story 5.21: the first call of a key replacement; the key is checked.
pub fn replacement(id: &str) -> Value {
    json!({ "id": id, "checkKey": true })
}

/// Story 5.5b: the first call of a move to another provider or address.
pub fn change_to(id: &str, provider: &str, url: Option<&str>) -> Value {
    let mut body = json!({ "id": id, "provider": provider, "noKey": false });
    if let Some(url) = url {
        body["baseUrl"] = json!(url);
    }
    body
}

/// The first call that moves the open project's old file, with these ids
/// named anew, or puts it back.
pub fn migration(renames: &[(&str, &str)], rollback: bool) -> Value {
    let renames: Vec<Value> = renames
        .iter()
        .map(|(old, new)| json!({ "old": old, "new": new }))
        .collect();
    json!({ "renames": renames, "rollback": rollback })
}

/// What a person sends with the token to migrate: every id, and a yes.
pub fn typed_ids(ids: &[&str]) -> Value {
    json!({ "typedIds": ids, "yes": true })
}

/// What a person sends with the token to replace the key of `id`.
pub fn new_key(id: &str, key: &str) -> Value {
    with(typed(id), json!({ "key": key }))
}

/// What a person sends with the token to remove `id`.
pub fn typed(id: &str) -> Value {
    json!({ "typedId": id, "yes": true })
}
