//! RULE-12 trust test (story 5.5a, AD-12, AD-15, AD-17): a key typed on the
//! Account card. It goes through the real routes, the real desk and the
//! real `NetEgress` on a scripted wire. The check is one GET to the
//! confirmed endpoint and no other host ever receives it; the canary is in
//! no answer, frame, log line, journal, user store, History or file,
//! whether the provider takes the key, refuses it, echoes it, redirects or
//! says nothing. Canary keys, no network, no real Keychain. Written first.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/account_card.rs"]
mod card;
#[path = "support/egress.rs"]
mod net;
#[path = "support/rule_12.rs"]
mod rule12;
#[path = "support/server.rs"]
mod server;

use std::sync::Arc;

use am_app::logging::{LOG_FILE, Logger};
use am_domain::{HttpMethod, SecretStore, SecretString};
use am_testkit::FakeSecretStore;
use am_testkit::leak_scan::{Needle, Scanner};
use card::*;
use net::{Reply, SeenHop};
use rule12::{
    ACCOUNT_A, ACCOUNT_C, COMPAT_URL, COMPAT_URL_2, KEY_A, KEY_C, Wire, assert_free_of,
    assert_no_file_holds, error, files_under, stored, wire,
};
use serde_json::{Value, json};

const KEYS: [&str; 2] = [KEY_A, KEY_C];
const COMPAT_MODELS: &str = "https://models.example/v1/models";

/// A stderr stand-in for the logger.
struct Sink;

impl std::io::Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `reply` for the Anthropic model list, whatever page size it is asked
/// with (the scripted transport matches whole URLs).
fn on_models(wire: &Wire, reply: Reply) {
    for query in ["", "?limit=1", "?limit=100", "?limit=1000"] {
        wire.transport
            .on(&format!("{ANTHROPIC_MODELS}{query}"), reply.clone());
    }
}

/// The hops to a provider (discovery's go to this Mac).
fn away(wire: &Wire) -> Vec<SeenHop> {
    wire.transport
        .hops()
        .into_iter()
        .filter(|h| !h.addr.ip().is_loopback())
        .collect()
}

/// ADD_KEY and the scan: two Accounts added with checked keys, one refused
/// with its key echoed, the page read, one removed, the project open with a
/// log file. No canary in anything sent to a client or written anywhere.
#[tokio::test]
async fn a_key_typed_on_the_card_is_in_nothing_but_the_keychain() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    let opened = env.open();
    let logger = Logger::new(Box::new(Sink));
    logger.open_file(&opened.layout).unwrap();
    let _default = tracing::subscriber::set_default(logger.clone());
    tracing::info!("the log is open");
    let app = serve(&env, &keychain, &wire, Some(reads(&env, &opened))).await;
    let mut me = app.browser().await;

    // Refused, with the key echoed in the body.
    on_models(
        &wire,
        error(401, &format!("invalid x-api-key {KEY_A}; also {KEY_C}")),
    );
    let key = json!({ "key": KEY_A, "checkKey": true });
    let r = app
        .confirm(&mut me, ADD, &anthropic(ACCOUNT_A), key.clone())
        .await;
    assert!((400..500).contains(&r.status), "{}", r.status);
    assert!(
        r.body
            .contains("That key was refused by Anthropic. Check it and try again."),
        "the plain words"
    );
    assert!(stored(&keychain, ACCOUNT_A).is_none());
    assert_eq!(env.user_text().unwrap_or_default().find(ACCOUNT_A), None);

    // Taken.
    on_models(&wire, Reply::ok(r#"{"data":[]}"#));
    wire.transport
        .on(COMPAT_MODELS, Reply::ok(r#"{"data":[{"id":"model-a"}]}"#));
    let r = app.confirm(&mut me, ADD, &anthropic(ACCOUNT_A), key).await;
    assert_eq!(r.status, 200, "adding the first");
    let r = app
        .confirm(
            &mut me,
            ADD,
            &compatible(ACCOUNT_C, COMPAT_URL),
            json!({ "key": KEY_C, "checkKey": true }),
        )
        .await;
    assert_eq!(r.status, 200, "adding the second");
    assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A));
    assert_eq!(stored(&keychain, ACCOUNT_C).as_deref(), Some(KEY_C));

    // Bodies that are refused as they are read.
    for bad in [
        with(anthropic("x"), json!({ "key": KEY_A })),
        with(anthropic("x"), json!({ "key": [KEY_A] })),
        with(anthropic("x"), json!({ "apiKey": KEY_A })),
        with(anthropic(KEY_A), json!({})),
        with(
            anthropic("x"),
            json!({ "key": KEY_A, "confirmToken": "made-up" }),
        ),
    ] {
        let r = app.post(&me, ADD, &bad).await;
        assert!((400..500).contains(&r.status), "{}", r.status);
    }

    // Read, and removed without reading the key.
    assert_eq!(app.get(&me, LIST).await.status, 200);
    app.store.clear();
    let r = app
        .confirm(&mut me, REMOVE, &removal(ACCOUNT_C), typed(ACCOUNT_C))
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(app.store.count("get"), 0, "a removal reads no key");
    assert!(stored(&keychain, ACCOUNT_C).is_none());
    assert_eq!(app.get(&me, LIST).await.status, 200);

    assert_free_of("what the browser was sent", &app.all_seen(), &KEYS);
    assert_free_of("the user store", &env.user_audit(), &KEYS);
    for root in env.scan_roots() {
        assert_no_file_holds(&root, &KEYS);
    }
    let report = Scanner::new(vec![Needle::new(KEY_A), Needle::new(KEY_C)])
        .scan_paths(&env.scan_roots())
        .expect("the scan reads every file");
    assert!(report.findings.is_empty(), "{:#?}", report.findings);
    for name in [LOG_FILE, "state.db", "user.db", "accounts.yaml"] {
        assert!(
            report
                .files
                .iter()
                .any(|f| f.file_name().is_some_and(|n| n == name)),
            "{name} was read by the scan"
        );
    }
    assert!(!files_under(&env.home).is_empty());
}

/// Story 5.5b, CHANGE and MIGRATE and the scan: a key kept through an address
/// change, a new one typed for another provider (refused with both keys
/// echoed, then taken), the open project's old file moved and put back. The
/// new key goes to the new host alone, the old one nowhere; no canary is in
/// anything sent to a client or written anywhere.
#[tokio::test]
async fn a_change_and_a_migrate_put_no_key_anywhere_but_the_keychain() {
    const NEW_KEY: &str = "c55bplainN-1a2b3c4d5e6f70819203a4b5c6d7e8f9";
    const KEYS: [&str; 3] = [KEY_A, KEY_C, NEW_KEY];
    const MODELS_2: &str = "https://models2.example/v1/models";
    const OLD_FILE: &str = "models/accounts.yaml";
    const OLD: &str = "schema_version: 2\naccounts:\n  - id: cloud\n    provider: anthropic\n    secret_ref: cloud\n";
    let env = rule12::env();
    std::fs::create_dir_all(env.root.join("models")).unwrap();
    std::fs::write(env.root.join(OLD_FILE), OLD).unwrap();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    let opened = env.open();
    let logger = Logger::new(Box::new(Sink));
    logger.open_file(&opened.layout).unwrap();
    let _default = tracing::subscriber::set_default(logger.clone());
    tracing::info!("the log is open");
    let app = serve(&env, &keychain, &wire, Some(reads(&env, &opened))).await;
    let mut me = app.browser().await;
    for (ask, key) in [
        (anthropic(ACCOUNT_A), KEY_A),
        (compatible(ACCOUNT_C, COMPAT_URL), KEY_C),
    ] {
        let key = json!({ "key": key, "checkKey": false });
        assert_eq!(app.confirm(&mut me, ADD, &ask, key).await.status, 200);
    }
    app.store.clear();

    // Another address: the key stays, unread, and nobody is called.
    let moved = json!({ "id": ACCOUNT_C, "baseUrl": COMPAT_URL_2, "noKey": false });
    let r = app.confirm(&mut me, CHANGE, &moved, typed(ACCOUNT_C)).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
    assert!(away(&wire).is_empty(), "no request");
    assert_eq!(stored(&keychain, ACCOUNT_C).as_deref(), Some(KEY_C));

    // Another provider: refused first, with both keys echoed.
    let to = change_to(ACCOUNT_A, "openai-compatible", Some(COMPAT_URL_2));
    let new_key = || {
        with(
            typed(ACCOUNT_A),
            json!({ "key": NEW_KEY, "checkKey": true }),
        )
    };
    let before = env.user_text();
    wire.transport.on(
        MODELS_2,
        error(401, &format!("invalid key {NEW_KEY}; also {KEY_A}")),
    );
    let r = app.confirm(&mut me, CHANGE, &to, new_key()).await;
    assert_eq!(r.status, 422, "{}", r.body);
    assert_eq!(env.user_text(), before, "nothing is written");
    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
    assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A));

    wire.transport.on(MODELS_2, Reply::ok(r#"{"data":[]}"#));
    let r = app.confirm(&mut me, CHANGE, &to, new_key()).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(NEW_KEY));
    assert_eq!(app.store.count("get"), 0, "{:?}", app.store.calls());
    assert_eq!(app.store.count("delete"), 1);
    assert_eq!(app.store.count("set"), 1);
    let hops = away(&wire);
    assert_eq!(hops.len(), 2, "one request each time");
    for hop in &hops {
        assert_eq!(hop.method, HttpMethod::Get);
        assert_eq!(hop.url.split('?').next(), Some(MODELS_2));
        let sent: Vec<String> = hop.headers.iter().map(|(_, v)| v.clone()).collect();
        assert!(sent.iter().any(|v| v.contains(NEW_KEY)));
        assert_free_of("the headers", &sent.join("\n"), &[KEY_A, KEY_C]);
        assert_free_of("the URL", &hop.url, &KEYS);
        assert!(hop.body.is_empty());
    }

    // Bodies that are refused as they are read, and the CLI token.
    for (path, bad) in [
        (CHANGE, with(to.clone(), json!({ "key": NEW_KEY }))),
        (CHANGE, with(to.clone(), json!({ "key": [NEW_KEY] }))),
        (CHANGE, with(to.clone(), json!({ "apiKey": NEW_KEY }))),
        (CHANGE, with(to.clone(), json!({ "id": NEW_KEY }))),
        (MIGRATE, json!({ "renames": NEW_KEY, "rollback": false })),
        (
            MIGRATE,
            with(migration(&[], false), json!({ "key": NEW_KEY })),
        ),
        (MIGRATE, migration(&[("cloud", NEW_KEY)], false)),
    ] {
        let r = app.post(&me, path, &bad).await;
        assert!((400..500).contains(&r.status), "{path}: {}", r.status);
    }
    app.store.clear();
    for (path, body) in [(CHANGE, to), (MIGRATE, migration(&[], false))] {
        let r = app.cli(path, &body).await;
        assert_eq!(r.status, 403, "{path}: {}", r.body);
        assert!(r.body.contains("ui-class-only"), "{}", r.body);
    }

    // The old file, moved and put back.
    for (rollback, ids) in [(false, ["cloud"]), (true, ["rollback"])] {
        let ask = migration(&[], rollback);
        let r = app.confirm(&mut me, MIGRATE, &ask, typed_ids(&ids)).await;
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(env.root.join(OLD_FILE).exists(), rollback);
    }
    assert_eq!(
        std::fs::read_to_string(env.root.join(OLD_FILE)).unwrap(),
        OLD
    );
    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
    assert_eq!(away(&wire).len(), 2, "and nobody was called");
    assert_eq!(app.get(&me, LIST).await.status, 200);

    assert_free_of("what the browser was sent", &app.all_seen(), &KEYS);
    assert_free_of("the user store", &env.user_audit(), &KEYS);
    for root in env.scan_roots() {
        assert_no_file_holds(&root, &KEYS);
    }
    let report = Scanner::new(KEYS.iter().map(|k| Needle::new(k)).collect())
        .scan_paths(&env.scan_roots())
        .expect("the scan reads every file");
    assert!(report.findings.is_empty(), "{:#?}", report.findings);
    assert!(
        report
            .files
            .iter()
            .any(|f| f.file_name().is_some_and(|n| n == LOG_FILE)),
        "the log was read by the scan"
    );
}

/// The check is one GET, to the confirmed endpoint, with the key in its
/// header and nowhere in the URL or a body; a skipped one sends nothing.
#[tokio::test]
async fn the_check_is_one_get_to_the_confirmed_endpoint() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    on_models(&wire, Reply::ok(r#"{"data":[]}"#));
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;

    let (_, token) = app.ask(&mut me, ADD, &anthropic(ACCOUNT_A)).await;
    assert!(away(&wire).is_empty(), "nothing before the confirmation");
    let second = with(
        anthropic(ACCOUNT_A),
        json!({ "confirmToken": token, "typedId": ACCOUNT_A, "key": KEY_A, "checkKey": true }),
    );
    let r = app.post(&me, ADD, &second).await;
    assert_eq!(r.status, 200, "{}", r.body);

    let hops = away(&wire);
    assert_eq!(hops.len(), 1, "one request");
    let hop = &hops[0];
    assert_eq!(hop.method, HttpMethod::Get);
    assert_eq!(hop.url.split('?').next(), Some(ANTHROPIC_MODELS));
    assert_eq!(hop.header("x-api-key").as_deref(), Some(KEY_A));
    assert!(hop.body.is_empty());
    assert_free_of("the URL", &hop.url, &KEYS);
    assert!(env.user_audit().contains(r#""key_check":"200""#));

    let r = app
        .confirm(
            &mut me,
            ADD,
            &compatible(ACCOUNT_C, COMPAT_URL),
            json!({ "key": KEY_C, "checkKey": false }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(away(&wire).len(), 1, "a skipped check sends nothing");
    assert!(env.user_audit().contains(r#""key_check":"skipped""#));
}

/// CHECK_UNPROVEN: a redirect to another host, port or scheme is not
/// followed: that host receives nothing and is not even looked up. The
/// Account is added and the words are "couldn't check this key".
#[tokio::test]
async fn a_redirect_takes_the_key_to_no_other_host() {
    for (n, location) in [
        "https://docs.example.org/v1/models",
        "https://other.example.net/",
        "https://api.anthropic.com:8443/v1/models",
        "http://api.anthropic.com/v1/models",
        "http://127.0.0.1:9999/",
    ]
    .into_iter()
    .enumerate()
    {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire();
        on_models(&wire, Reply::redirect(307, location));
        let app = serve(&env, &keychain, &wire, None).await;
        let mut me = app.browser().await;

        let r = app
            .confirm(
                &mut me,
                ADD,
                &anthropic(ACCOUNT_A),
                json!({ "key": KEY_A, "checkKey": true }),
            )
            .await;

        assert_eq!(r.status, 200, "{location}: {}", r.body);
        assert!(r.body.contains("couldn't check this key"), "{}", r.body);
        // It did answer, with a redirect the app does not follow.
        assert!(!r.body.contains("did not answer"), "{}", r.body);
        assert_free_of("the answer", &r.body, &KEYS);
        assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A));
        let hops = wire.transport.hops();
        assert_eq!(hops.len(), 1, "#{n}: {location} received nothing");
        assert_eq!(hops[0].url.split('?').next(), Some(ANTHROPIC_MODELS));
        for host in ["docs.example.org", "other.example.net"] {
            assert_eq!(wire.resolver.lookups(host), 0, "{host}");
        }
    }
}

/// An endpoint whose name answers a private address: am-net refuses it, so
/// the key goes nowhere, and that proves nothing about the key.
#[tokio::test]
async fn a_name_that_answers_a_private_address_gets_no_key() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let r = app
        .confirm(
            &mut me,
            ADD,
            &compatible(ACCOUNT_C, "https://internal.example.org/v1"),
            json!({ "key": KEY_C, "checkKey": true }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("couldn't check this key"), "{}", r.body);
    assert!(wire.transport.hops().is_empty(), "nothing was sent");
    assert!(env.user_audit().contains(r#""key_check":"no_answer""#));
}

// ------------------------------------ a keyless server is asked (story 5.24)

/// The confirmed address of the keyless Account `bench`, and the one URL it
/// is asked at.
const BENCH: &str = "http://127.0.0.1:8080/v1";
const BENCH_MODELS: &str = "http://127.0.0.1:8080/v1/models";
const BENCH_HEALTH: &str = "/api/v1/accounts/bench/health";
/// What a server may answer to be repeated. Nobody's key.
const ECHOED: &str = "c524-echoed-5b1d7e90a4";

/// `bench` as an Account of each provider that needs no key. Ollama's address
/// is the server's root, and both are asked at `BENCH_MODELS`.
fn keyless_benches() -> [Value; 2] {
    let root = json!({ "provider": "ollama", "baseUrl": "http://127.0.0.1:8080" });
    let bench = with(compatible("bench", BENCH), json!({ "noKey": true }));
    [bench.clone(), with(bench, root)]
}

/// The served app with `bench` added unchecked and a key under its id in the
/// Keychain, which nothing may read. No Keychain call is counted yet.
async fn with_bench(
    env: &rule12::Env,
    keychain: &Arc<FakeSecretStore>,
    wire: &Wire,
) -> (Card, Browser) {
    let [bench, _] = keyless_benches();
    with_this_bench(env, keychain, wire, &bench).await
}

async fn with_this_bench(
    env: &rule12::Env,
    keychain: &Arc<FakeSecretStore>,
    wire: &Wire,
    bench: &Value,
) -> (Card, Browser) {
    let app = serve(env, keychain, wire, None).await;
    let mut me = app.browser().await;
    let r = app
        .confirm(&mut me, ADD, bench, json!({ "checkKey": false }))
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    keychain
        .set("bench", SecretString::new(KEY_C.to_string()))
        .unwrap();
    app.store.clear();
    assert!(to_bench(wire).is_empty(), "an unchecked add asks nobody");
    (app, me)
}

/// Every hop to `bench`'s port.
fn to_bench(wire: &Wire) -> Vec<SeenHop> {
    let mut hops = wire.transport.hops();
    hops.retain(|h| h.addr.port() == 8080);
    hops
}

/// The card `bench` has once its server was asked.
async fn asked(app: &Card, me: &Browser) -> Value {
    let r = app.get(me, BENCH_HEALTH).await;
    assert_eq!(r.status, 200, "{}", r.text());
    serde_json::from_str(&r.body).unwrap()
}

/// LIST and READY: reading the page sends the server nothing; asking for its
/// card is one GET to the confirmed address with no credential and no
/// Keychain call, and nothing is recorded.
#[tokio::test]
async fn a_keyless_server_is_asked_once_with_no_credential() {
    for bench in keyless_benches() {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire();
        wire.transport
            .on(BENCH_MODELS, Reply::ok(r#"{"data":[{"id":"model-a"}]}"#));
        let (app, me) = with_this_bench(&env, &keychain, &wire, &bench).await;
        let before = env.user_audit();

        let listed = app.card_of(&me, "bench").await;
        assert_eq!(listed["state"], "checking");
        assert_eq!(listed["provider"], bench["provider"]);
        assert!(to_bench(&wire).is_empty(), "the list asks nobody");
        let card = asked(&app, &me).await;

        assert_eq!(card["state"], "ready", "{card}");
        assert!(card["words"].is_null(), "{card}");
        let hops = to_bench(&wire);
        assert_eq!(hops.len(), 1, "one request");
        assert_eq!(hops[0].method, HttpMethod::Get);
        assert_eq!(hops[0].url, BENCH_MODELS);
        assert!(hops[0].addr.ip().is_loopback());
        assert!(!hops[0].carries_a_credential(), "{:?}", hops[0].headers);
        assert!(hops[0].body.is_empty());
        assert!(away(&wire).is_empty(), "nothing leaves this Mac");
        assert_eq!(app.store.calls(), Vec::<String>::new(), "no Keychain call");
        assert_eq!(env.user_audit(), before, "nothing recorded");
        assert_free_of("every answer", &app.all_seen(), &KEYS);
    }
}

/// REDIRECT: to another host, port or scheme it is not followed. That
/// address gets nothing, its name is not looked up, and it is not shown.
#[tokio::test]
async fn a_keyless_servers_redirect_is_not_followed_or_repeated() {
    let locations = [
        format!("https://docs.example.org/{ECHOED}/models"),
        format!("http://127.0.0.1:9999/{ECHOED}"),
        format!("https://127.0.0.1:8080/{ECHOED}"),
    ];
    let cases = keyless_benches()
        .into_iter()
        .flat_map(|bench| locations.iter().map(move |to| (bench.clone(), to)));
    for (bench, location) in cases {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire();
        wire.transport
            .on(BENCH_MODELS, Reply::redirect(307, location));
        let (app, me) = with_this_bench(&env, &keychain, &wire, &bench).await;

        let card = asked(&app, &me).await;

        assert_eq!(card["state"], "unknown", "{location}: {card}");
        let words = card["words"].as_str().unwrap_or_default();
        assert!(words.contains("does not follow"), "{location}: {words}");
        let hops = wire.transport.hops();
        assert_eq!(hops.len(), 1, "{location} received nothing: {hops:?}");
        assert_eq!(hops[0].url, BENCH_MODELS);
        assert_eq!(wire.resolver.lookups("docs.example.org"), 0);
        assert!(!app.all_seen().contains(ECHOED), "{location}");
        assert!(!env.user_audit().contains(ECHOED), "{location}");
        assert_eq!(app.store.calls(), Vec::<String>::new());
    }
}

/// STATUS: the number is said, and what the body echoes is nowhere.
#[tokio::test]
async fn a_keyless_servers_error_body_is_nowhere() {
    for status in [500, 401] {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire();
        wire.transport
            .on(BENCH_MODELS, error(status, &format!("no: {ECHOED}")));
        let (app, me) = with_bench(&env, &keychain, &wire).await;

        let card = asked(&app, &me).await;

        assert_eq!(card["state"], "unknown", "{card}");
        let words = card["words"].as_str().unwrap_or_default();
        assert!(words.contains(&format!("HTTP {status}")), "{words}");
        assert!(!app.all_seen().contains(ECHOED), "{status}");
        for file in files_under(&env.home) {
            let bytes = std::fs::read(&file).unwrap_or_default();
            let held = bytes.windows(ECHOED.len()).any(|w| w == ECHOED.as_bytes());
            assert!(!held, "{}", file.display());
        }
        assert_eq!(to_bench(&wire).len(), 1);
        assert_eq!(app.store.calls(), Vec::<String>::new());
    }
}

/// SILENT: a server that takes the request and says nothing, or stops in its
/// body. The page's list comes meanwhile; its own card is not running after
/// 3 s (some more here, for a slow machine).
#[tokio::test]
async fn a_silent_keyless_server_holds_up_no_other_card() {
    let never = std::time::Duration::from_secs(3_600);
    for silence in [Reply::late(never), Reply::stalling(&[b"{\"data\":["])] {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire();
        wire.transport.on(BENCH_MODELS, silence);
        let (app, me) = with_bench(&env, &keychain, &wire).await;
        let started = std::time::Instant::now();

        let own = async {
            let card = asked(&app, &me).await;
            (card, started.elapsed())
        };
        let list = async {
            let card = app.card_of(&me, "bench").await;
            (card, started.elapsed())
        };
        let ((own, after), (listed, first)) = tokio::join!(own, list);

        assert_eq!(listed["state"], "checking", "{listed}");
        assert!(first < after, "the list waited: {first:?}, {after:?}");
        assert_eq!(own["state"], "not-running", "{own}");
        assert!(after.as_millis() < 4_500, "{after:?}");
        assert_eq!(app.store.calls(), Vec::<String>::new());
    }
}

/// OWN_PORT: the Account's port has become the app's own since it was added.
/// The app does not ask itself.
#[tokio::test]
async fn a_keyless_account_on_the_apps_own_port_is_not_asked() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    let (app, me) = with_bench(&env, &keychain, &wire).await;
    am_app::runtime::record_serving(&env.places.app_data, 8080).unwrap();

    let card = asked(&app, &me).await;

    am_app::runtime::clear_serving(&env.places.app_data);
    assert_eq!(card["state"], "unknown", "{card}");
    let words = card["words"].as_str().unwrap_or_default();
    assert!(words.contains("port 8080"), "{words}");
    assert!(to_bench(&wire).is_empty(), "nothing was sent");
}

/// KEYED: a keyed Account's health sends nothing and reads no key.
#[tokio::test]
async fn a_keyed_accounts_health_sends_nothing() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let key = json!({ "key": KEY_C, "checkKey": false });
    let r = app
        .confirm(&mut me, ADD, &compatible(ACCOUNT_C, COMPAT_URL), key)
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    app.store.clear();

    let path = format!("{LIST}/{ACCOUNT_C}/health");
    let r = app.get(&me, &path).await;

    server::envelope(&r, 400, "account-invalid");
    assert!(wire.transport.hops().is_empty(), "nothing was sent");
    assert_eq!(app.store.calls(), Vec::<String>::new(), "no Keychain call");
}

/// The key is typed for one endpoint: another Account's key is never what
/// goes, though the Keychain holds one.
#[tokio::test]
async fn the_check_sends_only_the_typed_key() {
    let env = rule12::env();
    let keychain = FakeSecretStore::with(ACCOUNT_A, KEY_A);
    let wire = wire();
    wire.transport.on(COMPAT_MODELS, Reply::ok("{}"));
    let app: Card = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let r = app
        .confirm(
            &mut me,
            ADD,
            &compatible(ACCOUNT_C, COMPAT_URL),
            json!({ "key": KEY_C, "checkKey": true }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let hops = away(&wire);
    assert_eq!(hops.len(), 1);
    let sent: Vec<String> = hops[0].headers.iter().map(|(_, v)| v.clone()).collect();
    assert!(sent.iter().any(|v| v.contains(KEY_C)));
    assert_free_of("the headers", &sent.join("\n"), &[KEY_A]);
    assert_eq!(app.store.count("get"), 0, "{:?}", app.store.calls());
    assert!(Arc::strong_count(&app.store) > 0);
}
