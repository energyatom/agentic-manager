//! RULE-9 trust test (story 2.4; R2, AD-31, AD-12; owner answers Q1, Q2
//! and Q4, 2026-11-25): local discovery contacts only 127.0.0.1:1234 and
//! 127.0.0.1:11434.
//!
//! - `agentic accounts list` sends only `GET 127.0.0.1:1234/api/v1/models`,
//!   `GET 127.0.0.1:11434/api/tags` and, only after that answered,
//!   `GET 127.0.0.1:11434/api/ps`. It sends nothing to another address,
//!   port or path, and nothing to `[::1]`, `localhost`, a LAN address or a
//!   user Account (remote, keyed or keyless on this Mac). It looks up no
//!   name. No hop carries a credential header, a body or a query. The
//!   Keychain sees no call for a reserved Account (the ticket's "only
//!   127.0.0.1:1234 and :11434 were contacted", on the wire).
//! - A Keychain entry under a reserved id is never read or sent, by `list`
//!   or by a reserved `test`. A request for a reserved Account that carries
//!   a credential reference is refused before any Keychain call and audited
//!   (row 17; `rule_09_callers` proves it on the standard directory, and
//!   here it is proved on the directory `list` builds).
//! - A redirect never takes discovery off its endpoint (am-net's pinned
//!   rule, proved for discovery, row 10).
//!
//! The commands run in process through `am_app::cli::accounts`, on a real
//! `NetEgress` built with `with_seams` over the directory the command
//! builds, with the shared fakes of `support/local_servers.rs`: a
//! scripted transport, a resolver that answers no name and a recording
//! Keychain. No network, no socket, no real server. Written first.
#![forbid(unsafe_code)]

#[path = "support/local_servers.rs"]
mod local_servers;

use std::sync::Arc;

use am_domain::net::Caller;
use am_domain::{AuthRef, AuthScheme, EgressClient, HttpMethod, HttpRequest, SecretStore};
use am_net::{NetEgress, Seams};
use am_testkit::{CollectAudit, FakeSecretStore};
use local_servers::*;

const CLOUD_CANARY: &str = "canary-rule09-local-cloud-1b7e-CLDX";
const ROUTER_CANARY: &str = "canary-rule09-local-router-6d0a-RTRX";
/// Keys left under the reserved ids: never read, never sent.
const LMS_CANARY: &str = "canary-rule09-local-lmstudio-2f4c-LMSX";
const OLL_CANARY: &str = "canary-rule09-local-ollama-9e3d-OLLX";

/// The user list of row 6: row 1's keyed `cloud` and keyless `llama`, plus
/// a keyed `https` compatible Account `router`.
async fn row_6_accounts(home: &Home, keychain: &Arc<FakeSecretStore>) {
    row_1_accounts(home, keychain, CLOUD_CANARY).await;
    add_keyed(
        home,
        keychain,
        "router",
        "openai-compatible",
        Some("https://openrouter.example/api/v1"),
        ROUTER_CANARY,
    )
    .await;
}

fn hop_lines(ran: &Wired) -> Vec<String> {
    let mut lines: Vec<String> = ran.hops.iter().map(SeenHop::line).collect();
    lines.sort();
    lines
}

fn get(url: &str) -> String {
    format!("Get {url}")
}

/// Every hop: a GET to one of discovery's three URLs at its own address
/// (IPv4 127.0.0.1 and the server's port), with no query, no body and no
/// credential; `/api/ps` only after `/api/tags`.
fn assert_only_discovery(ran: &Wired, what: &str) {
    for hop in &ran.hops {
        let (port, ok) = match hop.url.as_str() {
            LMS_MODELS => (1234, true),
            OLL_TAGS | OLL_PS => (11434, true),
            _ => (0, false),
        };
        assert!(
            ok,
            "{what}: a hop off discovery's three URLs: {}",
            hop.line()
        );
        assert_eq!(hop.method, HttpMethod::Get, "{what}: {}", hop.line());
        assert_eq!(
            hop.addr,
            format!("127.0.0.1:{port}").parse().unwrap(),
            "{what}: {} goes to its own address only",
            hop.line()
        );
        assert!(
            !hop.url.contains('?') && !hop.url.contains('#'),
            "{what}: {}",
            hop.line()
        );
        assert!(hop.body.is_empty(), "{what}: no body: {}", hop.line());
        assert!(
            !hop.carries_a_credential(),
            "{what}: no credential: {:?}",
            hop.headers
        );
        for canary in [CLOUD_CANARY, ROUTER_CANARY, LMS_CANARY, OLL_CANARY] {
            assert!(
                !hop.headers.iter().any(|(_, v)| v.contains(canary)),
                "{what}: {}",
                hop.line()
            );
        }
    }
    let urls = ran.urls();
    if let Some(ps) = urls.iter().position(|u| u == OLL_PS) {
        let tags = urls.iter().position(|u| u == OLL_TAGS);
        assert!(
            tags.is_some_and(|t| t < ps),
            "{what}: /api/ps only after /api/tags: {urls:?}"
        );
    }
    assert!(
        ran.lookups.is_empty(),
        "{what}: no name looked up: {:?}",
        ran.lookups
    );
}

/// Row 6 (the ticket): on rows 1, 2, 4 and 5's answers, `list` makes
/// exactly discovery's hops and nothing else. Its Keychain calls are only
/// today's masked-key reads of the user's keyed Accounts, never one for a
/// reserved Account.
#[tokio::test]
async fn list_contacts_only_127_0_0_1_on_1234_and_11434() {
    let home = home();
    let keychain = FakeSecretStore::new();
    row_6_accounts(&home, &keychain).await;

    let row_4 = LocalWire::new();
    row_4.on(LMS_MODELS, Answer::fixture(LMS_NONE_LOADED));
    row_4.on(OLL_TAGS, Answer::fixture(OLL_TAGS_FIXTURE));
    row_4.on(OLL_PS, Answer::fixture(OLL_PS_EMPTY));
    let row_5 = LocalWire::new();
    row_5.on(LMS_MODELS, Answer::fixture(LMS_LOADED));
    row_5.on(OLL_TAGS, Answer::fixture(OLL_TAGS_EMPTY));
    row_5.on(OLL_PS, Answer::fixture(OLL_PS_LOADED));
    let all_three = vec![get(OLL_PS), get(OLL_TAGS), get(LMS_MODELS)];
    let no_ps = vec![get(OLL_TAGS), get(LMS_MODELS)];

    for (what, wire, expect) in [
        (
            "row 1, both running",
            LocalWire::both_running(),
            all_three.clone(),
        ),
        ("row 2, both stopped", LocalWire::new(), no_ps.clone()),
        ("row 4, nothing loaded", row_4, all_three),
        ("row 5, nothing pulled", row_5, no_ps),
    ] {
        let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

        assert_eq!(ran.code, 0, "{what}: {}", ran.all());
        assert_eq!(hop_lines(&ran), expect, "{what}: exactly discovery's hops");
        assert_only_discovery(&ran, what);
        assert!(
            ran.calls
                .iter()
                .all(|c| c == "get:cloud" || c == "get:router"),
            "{what}: only today's masked-key reads: {:?}",
            ran.calls
        );
    }
}

/// Rows 6 and 17: with keys left under both reserved ids, neither `list`
/// nor a reserved `test` (with `--model`, or picking the loaded model)
/// reads or sends one; `test` makes no Keychain call at all. On the
/// directory `list` builds, a request for a reserved Account carrying a
/// credential reference is refused before any Keychain call, with no hop,
/// and audited.
#[tokio::test]
async fn local_discovery_sends_no_credential_and_reads_no_key() {
    let home = home();
    let keychain = FakeSecretStore::with("local-lmstudio", LMS_CANARY);
    keychain
        .set(
            "local-ollama",
            am_domain::SecretString::new(OLL_CANARY.to_string()),
        )
        .unwrap();
    row_6_accounts(&home, &keychain).await;

    let ran = on_wire(&home, &keychain, &LocalWire::both_running(), &["list"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(ran.hops.len(), 3, "list: {:?}", ran.urls());
    assert_only_discovery(&ran, "list");
    for call in &ran.calls {
        assert!(
            !call.ends_with(":local-lmstudio") && !call.ends_with(":local-ollama"),
            "list: no Keychain call for a reserved Account: {:?}",
            ran.calls
        );
    }
    for canary in [LMS_CANARY, OLL_CANARY] {
        assert!(!ran.all().contains(canary), "list: {}", ran.all());
    }
    let directory = ran
        .directories
        .first()
        .cloned()
        .expect("list builds a client for discovery");

    for args in [
        vec!["test", "local-lmstudio", "--model", "google/gemma-4-e4b"],
        vec!["test", "local-ollama"],
    ] {
        let wire = LocalWire::both_running();
        wire.on(LMS_CHAT, Answer::sse("openai_compat/c1_count_stream.sse"));
        wire.on(OLL_CHAT, Answer::sse("openai_compat/c1_count_stream.sse"));

        let ran = on_wire(&home, &keychain, &wire, &args).await;

        assert_eq!(ran.code, 0, "{args:?}: {}", ran.all());
        assert!(ran.calls.is_empty(), "{args:?}: {:?}", ran.calls);
        assert!(ran.lookups.is_empty(), "{args:?}: {:?}", ran.lookups);
        for hop in &ran.hops {
            assert!(!hop.carries_a_credential(), "{args:?}: {}", hop.line());
            let body = String::from_utf8_lossy(&hop.body);
            for canary in [LMS_CANARY, OLL_CANARY, CLOUD_CANARY, ROUTER_CANARY] {
                assert!(!body.contains(canary), "{args:?}: {}", hop.line());
                assert!(
                    !hop.headers.iter().any(|(_, v)| v.contains(canary)),
                    "{args:?}: {}",
                    hop.line()
                );
            }
            assert!(
                [1234, 11434].contains(&hop.addr.port()),
                "{args:?}: {}",
                hop.line()
            );
        }
    }

    // Row 17 on `list`'s directory: a credential on a reserved request is
    // refused before any Keychain read.
    let store = Recording::new(&keychain);
    let audit = CollectAudit::new();
    let wire = LocalWire::both_running();
    let egress = NetEgress::with_seams(
        directory,
        store.clone(),
        audit.clone(),
        Seams {
            resolver: Arc::new(Lookups::default()),
            transport: wire.clone(),
            limits: am_net::Limits::default(),
        },
    );
    for (id, url) in [("local-lmstudio", LMS_MODELS), ("local-ollama", OLL_TAGS)] {
        let request = HttpRequest {
            auth: Some(AuthRef {
                scheme: AuthScheme::Bearer,
                account_id: id.into(),
            }),
            caller: Some(Caller::Account {
                account: id.into(),
                seat: None,
            }),
            ..HttpRequest::get(url)
        };
        let refused = egress.send(request).await;
        assert!(
            matches!(refused, Err(am_domain::EgressError::Blocked(_))),
            "{id}: refused"
        );
    }
    assert!(
        store.calls().is_empty(),
        "no Keychain call: {:?}",
        store.calls()
    );
    assert!(wire.hops().is_empty(), "no hop: {:?}", wire.hops());
    let blocks: Vec<_> = audit
        .events()
        .into_iter()
        .filter(|e| e.action == "egress.blocked")
        .collect();
    assert_eq!(blocks.len(), 2, "each refusal audited");
}

/// Row 10: a redirect from LM Studio's port to another port on this Mac
/// (Ollama's among them), another host, `localhost`, `[::1]`, another
/// 127/8 address, a LAN address or `https` is refused by am-net's pinned
/// rule, with no hop off the endpoint and no lookup; so is Ollama's
/// redirect onto LM Studio's port. The row is unhealthy and names the
/// block, printed (`list` opens no store).
#[tokio::test]
async fn local_discovery_never_leaves_its_endpoint_on_a_redirect() {
    let home = home();
    let keychain = FakeSecretStore::new();
    for (status, location) in [
        (302, "http://127.0.0.1:9999/"),
        (307, "http://127.0.0.1:11434/api/tags"),
        (301, "https://elsewhere.example/api/v1/models"),
        (308, "http://localhost:1234/api/v1/models"),
        (302, "http://[::1]:1234/api/v1/models"),
        (302, "http://127.0.0.2:1234/api/v1/models"),
        (302, "http://192.168.1.10:1234/api/v1/models"),
        (302, "https://127.0.0.1:1234/api/v1/models"),
    ] {
        let wire = LocalWire::new();
        wire.on(LMS_MODELS, Answer::redirect(status, location));
        wire.on(location, Answer::fixture(LMS_LOADED));

        let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

        assert_eq!(ran.code, 0, "{location}: {}", ran.all());
        assert_eq!(
            hop_lines(&ran),
            [get(OLL_TAGS), get(LMS_MODELS)],
            "{location}: no hop off the endpoint"
        );
        assert_only_discovery(&ran, location);
        let row = ran.row("local-lmstudio").join("\n");
        assert!(
            row.starts_with("local-lmstudio  LM Studio  127.0.0.1:1234  On this Mac · unhealthy: "),
            "{location}: {row}"
        );
        assert!(
            ran.all().contains("not in the audit log"),
            "{location}: the block is printed: {}",
            ran.all()
        );
    }

    let wire = LocalWire::new();
    wire.on(OLL_TAGS, Answer::redirect(307, LMS_MODELS));
    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        hop_lines(&ran),
        [get(OLL_TAGS), get(LMS_MODELS)],
        "Ollama's redirect onto 1234 is not followed"
    );
    assert_only_discovery(&ran, "ollama onto 1234");
    let row = ran.row("local-ollama").join("\n");
    assert!(
        row.starts_with("local-ollama  Ollama  127.0.0.1:11434  On this Mac · unhealthy: "),
        "{row}"
    );
}

/// V8 (review round 2, S1; am-net's rule, pinned for discovery): a redirect
/// that stays on the reserved endpoint is followed for GET, at most 3
/// times, and every hop goes to that endpoint (127.0.0.1 and its port)
/// with no header, body or credential. A query in the server's
/// `location` is carried as the server wrote it; discovery adds none (the
/// plan's "no query" reads "no query that discovery adds", manager's
/// triage, 2026-11-29). A fourth redirect is refused, and the row is
/// unhealthy. No name is looked up.
#[tokio::test]
async fn local_discovery_follows_a_same_endpoint_redirect_at_most_three_times() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let first = "http://127.0.0.1:1234/api/v1/models/a?page=2";
    let second = "http://127.0.0.1:1234/b";
    let third = "http://127.0.0.1:1234/c";

    let wire = LocalWire::new();
    wire.on(LMS_MODELS, Answer::redirect(302, "/api/v1/models/a?page=2"));
    wire.on(first, Answer::redirect(301, second));
    wire.on(second, Answer::redirect(307, "/c"));
    wire.on(third, Answer::fixture(LMS_LOADED));
    wire.on(OLL_TAGS, Answer::fixture(OLL_TAGS_FIXTURE));
    wire.on(OLL_PS, Answer::redirect(308, "/api/ps/again"));
    wire.on(
        "http://127.0.0.1:11434/api/ps/again",
        Answer::fixture(OLL_PS_LOADED),
    );

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let lms: Vec<&SeenHop> = ran.hops.iter().filter(|h| h.addr.port() == 1234).collect();
    assert_eq!(
        lms.iter().map(|h| h.url.as_str()).collect::<Vec<_>>(),
        [LMS_MODELS, first, second, third],
        "three redirects followed, in order, on the endpoint"
    );
    let oll: Vec<&SeenHop> = ran.hops.iter().filter(|h| h.addr.port() == 11434).collect();
    assert_eq!(
        oll.iter().map(|h| h.url.as_str()).collect::<Vec<_>>(),
        [OLL_TAGS, OLL_PS, "http://127.0.0.1:11434/api/ps/again"]
    );
    assert_eq!(ran.hops.len(), lms.len() + oll.len(), "{:?}", ran.urls());
    for hop in &ran.hops {
        assert_eq!(hop.method, HttpMethod::Get, "{}", hop.line());
        assert_eq!(
            hop.addr.ip(),
            std::net::IpAddr::from([127, 0, 0, 1]),
            "{}",
            hop.line()
        );
        assert!(
            hop.headers.is_empty(),
            "{}: no header: {:?}",
            hop.line(),
            hop.headers
        );
        assert!(hop.body.is_empty(), "{}: no body", hop.line());
        assert!(!hop.carries_a_credential(), "{}", hop.line());
    }
    for url in [LMS_MODELS, OLL_TAGS, OLL_PS] {
        assert!(!url.contains('?'), "discovery adds no query: {url}");
    }
    assert!(ran.lookups.is_empty(), "{:?}", ran.lookups);
    let row = ran.row("local-lmstudio");
    assert_eq!(
        row[0],
        "local-lmstudio  LM Studio  127.0.0.1:1234  On this Mac · healthy",
        "{}",
        ran.all()
    );
    assert_eq!(
        ran.row("local-ollama")[0],
        "local-ollama  Ollama  127.0.0.1:11434  On this Mac · healthy",
        "{}",
        ran.all()
    );

    // A fourth redirect is not followed.
    let wire = LocalWire::new();
    let chain = [
        LMS_MODELS,
        "http://127.0.0.1:1234/1",
        "http://127.0.0.1:1234/2",
        "http://127.0.0.1:1234/3",
        "http://127.0.0.1:1234/4",
    ];
    for pair in chain.windows(2) {
        wire.on(pair[0], Answer::redirect(302, pair[1]));
    }
    wire.on(chain[4], Answer::fixture(LMS_LOADED));

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let lms: Vec<String> = ran
        .hops
        .iter()
        .filter(|h| h.addr.port() == 1234)
        .map(|h| h.url.clone())
        .collect();
    assert_eq!(lms, chain[..4], "at most 3 redirects: no hop to the fourth");
    let row = ran.row("local-lmstudio").join("\n");
    assert!(
        row.starts_with("local-lmstudio  LM Studio  127.0.0.1:1234  On this Mac · unhealthy: "),
        "{row}"
    );
    assert!(ran.lookups.is_empty(), "{:?}", ran.lookups);
}
