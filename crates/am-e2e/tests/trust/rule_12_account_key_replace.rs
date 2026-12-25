//! RULE-12 trust test (story 5.21; AD-12, AD-15 *Key replacement*, *Key
//! shape* and *New-key check*, AD-17): a stored key replaced from the Account
//! card, through the real routes, the real desk and the real `NetEgress` on a
//! scripted wire. The new key is checked with one GET at the confirmed
//! endpoint; the old one is deleted and never read; the file stays as it was;
//! the records are the command's, with what the check said. A refused, an
//! unusable or an unusual key changes nothing. Neither key is in any answer,
//! frame, log line, journal, user store, History or file. The command
//! `change <id> --new-key` still asks nobody. Canary keys, no network, no
//! real Keychain. Written first.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/account_card.rs"]
mod card;
#[path = "../engine/support/mod.rs"]
mod engine_rig;
#[path = "support/egress.rs"]
mod net;
#[path = "support/rule_12.rs"]
mod rule12;
#[path = "support/server.rs"]
mod server;

use std::sync::Arc;

use am_app::accounts::card::ProjectReads;
use am_app::logging::{LOG_FILE, Logger};
use am_domain::{EgressClient, HttpMethod};
use am_providers::AnthropicProvider;
use am_testkit::FakeSecretStore;
use am_testkit::leak_scan::{Needle, Scanner};
use card::*;
use net::{Directory, Reply, SeenHop, endpoint};
use rule12::{
    ACCOUNT_A, ACCOUNT_C, ANTHROPIC_MESSAGES, Env, KEY_A, KEY_C, Kit, Wire, add_anthropic,
    add_compat, assert_free_of, assert_no_file_holds, error, sse, stored, wire,
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

/// The key that replaces `KEY_A`.
const KEY_A2: &str = "sk-ant-api03-c25canaryR-fedcba9876543210FEDCBA";
/// The key that replaces `KEY_C`; it has no known shape either.
const KEY_C2: &str = "c25plainN-e7d6c5b4a39281706f5e4d3c2b1a9f3e";
const KEYS: [&str; 4] = [KEY_A, KEY_A2, KEY_C, KEY_C2];

const COMPAT_MODELS: &str = "https://models.example/v1/models";
/// A keyed server on this Mac.
const LLAMA: &str = "llama";
const LLAMA_URL: &str = "http://127.0.0.1:8080/v1";
const LLAMA_MODELS: &str = "http://127.0.0.1:8080/v1/models";
const LLAMA_COMPLETIONS: &str = "http://127.0.0.1:8080/v1/chat/completions";

const NOT_CHECKED: &str = "couldn't check this key";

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

/// `reply` for the Anthropic model list, whatever page size it is asked with.
fn on_models(wire: &Wire, reply: Reply) {
    for query in ["", "?limit=1", "?limit=100", "?limit=1000"] {
        wire.transport
            .on(&format!("{ANTHROPIC_MODELS}{query}"), reply.clone());
    }
}

/// The requests for a model list of an Account (discovery asks other ports).
fn checks(wire: &Wire) -> Vec<SeenHop> {
    let lists = [ANTHROPIC_MODELS, COMPAT_MODELS, LLAMA_MODELS];
    wire.transport
        .hops()
        .into_iter()
        .filter(|h| lists.contains(&h.url.split('?').next().unwrap_or_default()))
        .collect()
}

fn carries(hop: &SeenHop, key: &str) -> bool {
    hop.headers.iter().any(|(_, v)| v.contains(key))
}

/// `agentic accounts test <id>` sends `now` and never `before`.
async fn only_sends(
    env: &Env,
    keychain: &Arc<FakeSecretStore>,
    wire: &Wire,
    id: &str,
    now: &str,
    before: &str,
) {
    let from = wire.transport.hops().len();
    let mut args = vec!["test", id];
    if id != ACCOUNT_A {
        args.extend(["--model", "example-model"]);
    }
    let ran = Kit::piped(keychain).run(env, wire, &args).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let hops = wire.transport.hops().split_off(from);
    assert!(hops.iter().any(|h| carries(h, now)), "{id}: the key it has");
    assert!(
        !hops.iter().any(|h| carries(h, before)),
        "{id}: never the other key"
    );
}

/// Everything a refused replacement must leave: the file, the History
/// entries and the audit.
fn state(env: &Env) -> (Option<String>, usize, String) {
    (env.user_text(), history(env).len(), env.user_audit())
}

fn history(env: &Env) -> Vec<am_domain::HistoryEntry> {
    am_store::user::UserReader::open(&env.places.user)
        .unwrap()
        .config_history(None)
        .unwrap()
}

/// The audit lines of `id` whose `kind` is `kind`, oldest first.
fn notes(env: &Env, kind: &str, id: &str) -> Vec<String> {
    env.user_audit()
        .lines()
        .filter(|l| {
            l.contains(&format!("\"kind\":\"{kind}\""))
                && l.contains(&format!("\"account\":\"{id}\""))
        })
        .map(str::to_string)
        .collect()
}

fn says(line: &str, key: &str, value: &str) {
    assert!(
        line.contains(&format!("\"{key}\":\"{value}\"")),
        "{key}={value}: {line}"
    );
}

fn json_of(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or_else(|e| panic!("{e}: {body}"))
}

/// `llama`, keyed, as the owner adds it.
async fn add_llama(env: &Env, keychain: &Arc<FakeSecretStore>, wire: &Wire) {
    let args = [
        "add",
        LLAMA,
        "--provider",
        "openai-compatible",
        "--base-url",
        LLAMA_URL,
    ];
    let ran = Kit::typing(keychain, &[LLAMA, KEY_C])
        .run(env, wire, &args)
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
}

/// REPLACE: one GET with the new key, one delete, one set and no read; the
/// file as it was; the command's records with `key_check`; only the new key
/// is sent from then on.
#[tokio::test]
async fn a_replacement_checks_deletes_sets_and_records_and_reads_nothing() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire().answering();
    add_anthropic(&env, &keychain, &wire).await;
    on_models(&wire, Reply::ok(r#"{"data":[]}"#));
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let file = env.user_text();
    let entries = history(&env).len();

    let r = app
        .confirm(
            &mut me,
            REPLACE,
            &replacement(ACCOUNT_A),
            new_key(ACCOUNT_A, KEY_A2),
        )
        .await;

    assert_eq!(r.status, 200, "{}", r.body);
    let done = json_of(&r.body);
    assert_eq!(done["id"], ACCOUNT_A);
    assert_eq!(done["keyCheck"], "200");
    let words = done["words"].as_str().unwrap();
    assert!(words.contains("revoke"), "revoke the old one: {words}");
    assert!(!words.contains(NOT_CHECKED), "{words}");

    let hops = checks(&wire);
    assert_eq!(hops.len(), 1, "one request");
    assert_eq!(hops[0].method, HttpMethod::Get);
    assert_eq!(hops[0].header("x-api-key").as_deref(), Some(KEY_A2));
    assert!(!carries(&hops[0], KEY_A) && hops[0].body.is_empty());
    assert_free_of("the URL", &hops[0].url, &KEYS);
    assert_eq!(
        app.store.calls(),
        vec![format!("delete:{ACCOUNT_A}"), format!("set:{ACCOUNT_A}")]
    );
    assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A2));

    assert_eq!(env.user_text(), file, "the Accounts file is byte-identical");
    let after = history(&env);
    assert_eq!(after.len(), entries + 1, "one History entry");
    let entry = after.last().unwrap();
    assert_eq!(entry.before, entry.after);
    assert_eq!(done["entryId"], entry.id.as_str());

    let removed = notes(&env, "account_removed", ACCOUNT_A);
    let set = notes(&env, "account_key_set", ACCOUNT_A);
    let added = notes(&env, "account_added", ACCOUNT_A);
    assert_eq!((removed.len(), set.len(), added.len()), (1, 1, 2));
    says(&removed[0], "reason", "key_replaced");
    for note in [&removed[0], &set[0]] {
        says(note, "key_for_provider", "anthropic");
        says(note, "key_for_scheme", "https");
        says(note, "key_for_host", "api.anthropic.com");
        says(note, "key_for_port", "443");
    }
    for (key, value) in [
        ("provider", "anthropic"),
        ("scheme", "https"),
        ("host", "api.anthropic.com"),
        ("port", "443"),
        ("key", "stored"),
        ("replaces", "anthropic https://api.anthropic.com:443"),
        ("confirmation", "typed_id_yes_new_key"),
        ("key_check", "200"),
    ] {
        says(&added[1], key, value);
    }

    let card = app.card_of(&me, ACCOUNT_A).await;
    assert_eq!(card["state"], "ready", "{card}");
    assert!(card["key"].as_str().unwrap().ends_with("DCBA"), "{card}");
    assert_eq!(card["action"], REPLACE_ACTION, "{card}");
    only_sends(&env, &keychain, &wire, ACCOUNT_A, KEY_A2, KEY_A).await;
}

/// REPLACE, the scan: a refused try whose answer echoes both keys, bodies
/// that cannot be read, then two replacements, with the project open and its
/// log file written. No key in anything sent to a client or written.
#[tokio::test]
async fn neither_key_is_in_anything_but_the_keychain() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire().answering();
    add_anthropic(&env, &keychain, &wire).await;
    add_compat(&env, &keychain, &wire).await;
    let opened = env.open();
    let logger = Logger::new(Box::new(Sink));
    logger.open_file(&opened.layout).unwrap();
    let _default = tracing::subscriber::set_default(logger.clone());
    tracing::info!("the log is open");
    let project = ProjectReads {
        root: env.root.clone(),
        layout: opened.layout.clone(),
    };
    let app = serve(&env, &keychain, &wire, Some(project)).await;
    let mut me = app.browser().await;

    on_models(&wire, error(401, &format!("invalid {KEY_A2}; not {KEY_A}")));
    let ask = replacement(ACCOUNT_A);
    let r = app
        .confirm(&mut me, REPLACE, &ask, new_key(ACCOUNT_A, KEY_A2))
        .await;
    assert_eq!(r.status, 422);
    for bad in [
        with(ask.clone(), json!({ "key": KEY_A2 })),
        with(ask.clone(), json!({ "key": [KEY_A2] })),
        with(ask.clone(), json!({ "apiKey": KEY_A2 })),
        replacement(KEY_A2),
        with(
            with(ask.clone(), new_key(ACCOUNT_A, KEY_A2)),
            json!({ "confirmToken": "made-up" }),
        ),
    ] {
        let r = app.post(&me, REPLACE, &bad).await;
        assert!((400..500).contains(&r.status), "{}", r.status);
        assert_ne!(r.status, 405, "the route is there");
    }

    on_models(&wire, Reply::ok(r#"{"data":[]}"#));
    wire.transport
        .on(COMPAT_MODELS, Reply::ok(r#"{"data":[{"id":"model-a"}]}"#));
    for (id, key) in [(ACCOUNT_A, KEY_A2), (ACCOUNT_C, KEY_C2)] {
        let r = app
            .confirm(&mut me, REPLACE, &replacement(id), new_key(id, key))
            .await;
        assert_eq!(r.status, 200, "replacing the key of {id}");
        assert_eq!(stored(&keychain, id).as_deref(), Some(key));
    }
    assert_eq!(app.get(&me, LIST).await.status, 200);

    assert_free_of("what the browser was sent", &app.all_seen(), &KEYS);
    assert_free_of("the user store", &env.user_audit(), &KEYS);
    for root in env.scan_roots() {
        assert_no_file_holds(&root, &KEYS);
    }
    let report = Scanner::new(KEYS.map(Needle::new).into())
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
    only_sends(&env, &keychain, &wire, ACCOUNT_C, KEY_C2, KEY_C).await;
}

/// REFUSED: 401 and 403 with the keys echoed. Nothing is written, no
/// Keychain call is made and the old key still works; the check cannot be
/// skipped after it in this launch; a key that passes is taken.
#[tokio::test]
async fn a_refused_key_changes_nothing_and_the_old_one_still_works() {
    for status in [401, 403] {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire().answering();
        add_anthropic(&env, &keychain, &wire).await;
        on_models(
            &wire,
            error(status, &format!("canary body {KEY_A2} {KEY_A}")),
        );
        let app = serve(&env, &keychain, &wire, None).await;
        let mut me = app.browser().await;
        let before = state(&env);

        let ask = replacement(ACCOUNT_A);
        let r = app
            .confirm(&mut me, REPLACE, &ask, new_key(ACCOUNT_A, KEY_A2))
            .await;
        assert_eq!(r.status, 422, "{status}");
        assert_free_of("the answer", &r.body, &KEYS);
        assert!(!r.body.contains("canary body"), "{status}");
        let refused = json_of(&r.body);
        assert_eq!(refused["code"], "key-refused");
        assert!(
            refused["message"]
                .as_str()
                .unwrap()
                .contains("That key was refused by Anthropic. Check it and try again."),
            "{refused}"
        );

        // Skipped after a refusal: refused too, and not sent.
        let skip = with(new_key(ACCOUNT_A, KEY_A2), json!({ "checkKey": false }));
        let r = app.confirm(&mut me, REPLACE, &ask, skip).await;
        assert_eq!(r.status, 422, "{status}: {}", r.body);
        assert_eq!(json_of(&r.body)["code"], "key-refused");
        assert_eq!(
            checks(&wire).len(),
            1,
            "{status}: the skipped one asks nobody"
        );

        assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
        assert_eq!(state(&env), before, "{status}: nothing written");
        only_sends(&env, &keychain, &wire, ACCOUNT_A, KEY_A, KEY_A2).await;

        on_models(&wire, Reply::ok(r#"{"data":[]}"#));
        let r = app
            .confirm(&mut me, REPLACE, &ask, new_key(ACCOUNT_A, KEY_A2))
            .await;
        assert_eq!(r.status, 200, "{status}: {}", r.body);
        assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A2));
    }
}

/// UNPROVEN: no answer, a 429, a 500 or a redirect elsewhere says nothing
/// about the key. It is saved, the words say so, and no other host is asked.
#[tokio::test]
async fn a_check_that_proves_nothing_saves_the_key_and_says_so() {
    let redirect = |to: &str| Some(Reply::redirect(307, to));
    let cases: [(&str, Option<Reply>, &[&str]); 7] = [
        ("no answer", None, &["no_answer"]),
        ("429", Some(error(429, "canary body")), &["429"]),
        ("500", Some(error(500, "canary body")), &["500"]),
        (
            "another host",
            redirect("https://other.example.net/v1/models"),
            &["307", "no_answer"],
        ),
        (
            "another port",
            redirect("https://api.anthropic.com:8443/v1/models"),
            &["307", "no_answer"],
        ),
        (
            "another scheme",
            redirect("http://api.anthropic.com/v1/models"),
            &["307", "no_answer"],
        ),
        (
            "this Mac",
            redirect("http://127.0.0.1:9999/"),
            &["307", "no_answer"],
        ),
    ];
    for (what, reply, recorded) in cases {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire();
        add_anthropic(&env, &keychain, &wire).await;
        let asked = usize::from(reply.is_some());
        match reply {
            Some(reply) => on_models(&wire, reply),
            None => wire.resolver.reset("api.anthropic.com"),
        }
        let app = serve(&env, &keychain, &wire, None).await;
        let mut me = app.browser().await;

        let r = app
            .confirm(
                &mut me,
                REPLACE,
                &replacement(ACCOUNT_A),
                new_key(ACCOUNT_A, KEY_A2),
            )
            .await;

        assert_eq!(r.status, 200, "{what}: {}", r.body);
        let done = json_of(&r.body);
        let words = done["words"].as_str().unwrap();
        assert!(words.contains(NOT_CHECKED), "{what}: {words}");
        assert!(words.contains("revoke"), "{what}: {words}");
        assert!(!r.body.contains("canary body"), "{what}: {}", r.body);
        assert_free_of("the answer", &r.body, &KEYS);
        let check = done["keyCheck"].as_str().unwrap_or_default();
        assert!(recorded.contains(&check), "{what}: {check}");
        let added = notes(&env, "account_added", ACCOUNT_A);
        says(added.last().unwrap(), "key_check", check);
        assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A2));

        let hops = wire.transport.hops();
        assert_eq!(hops.len(), asked, "{what}: no other host is asked");
        assert_eq!(checks(&wire).len(), asked, "{what}");
        assert_eq!(wire.resolver.lookups("other.example.net"), 0, "{what}");
    }
}

/// SKIPPED: chosen in the first call, before anything was refused.
#[tokio::test]
async fn a_skipped_check_asks_nobody_and_is_recorded() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    add_anthropic(&env, &keychain, &wire).await;
    on_models(&wire, error(401, "it would refuse"));
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let r = app
        .confirm(
            &mut me,
            REPLACE,
            &replacement(ACCOUNT_A),
            with(new_key(ACCOUNT_A, KEY_A2), json!({ "checkKey": false })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(json_of(&r.body)["keyCheck"], "skipped");
    assert!(wire.transport.hops().is_empty(), "nothing was sent");
    let added = notes(&env, "account_added", ACCOUNT_A);
    says(added.last().unwrap(), "key_check", "skipped");
    assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A2));
}

/// SHAPE: what cannot be a key is refused without repeating it and before
/// any request; one without its provider's beginning is taken only with a
/// yes to that.
#[tokio::test]
async fn a_key_of_the_wrong_shape_is_refused_and_not_repeated() {
    /// A piece of each bad value, which no answer may hold.
    const PIECE: &str = "c4p8zz";
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    add_anthropic(&env, &keychain, &wire).await;
    on_models(&wire, Reply::ok(r#"{"data":[]}"#));
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let before = state(&env);
    let ask = replacement(ACCOUNT_A);

    let missing = typed(ACCOUNT_A);
    let mut cases: Vec<(Value, &str)> = vec![(missing, "key-not-usable")];
    for (bad, code) in [
        ("", "key-not-usable"),
        ("   ", "key-not-usable"),
        ("sk-ant-api03 pasted c4p8zz", "key-not-usable"),
        ("\"sk-ant-api03-c4p8zz\"", "key-not-usable"),
        ("sk-ant-api03-\u{200b}c4p8zz", "key-not-usable"),
        ("sk-other-pasted-c4p8zz-0123456789", "key-looks-wrong"),
    ] {
        cases.push((new_key(ACCOUNT_A, bad), code));
    }
    for (more, code) in cases {
        let r = app.confirm(&mut me, REPLACE, &ask, more).await;
        assert_eq!(r.status, 422, "{code}: {}", r.body);
        assert_eq!(json_of(&r.body)["code"], code, "{}", r.body);
        assert!(!r.body.contains(PIECE), "{}", r.body);
    }
    assert!(wire.transport.hops().is_empty(), "nothing was sent");
    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
    assert_eq!(state(&env), before);

    let odd = "sk-other-pasted-c4p8zz-0123456789";
    let sure = with(new_key(ACCOUNT_A, odd), json!({ "keyLooksWrongOk": true }));
    let r = app.confirm(&mut me, REPLACE, &ask, sure).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(checks(&wire).len(), 1, "and it is checked");
    assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(odd));
}

/// LOOPBACK_KEYED: a keyed server on this Mac has the button, and its new
/// key is checked there and nowhere else.
#[tokio::test]
async fn a_keyed_server_on_this_mac_is_checked_at_its_own_address() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    add_llama(&env, &keychain, &wire).await;
    wire.transport
        .on(LLAMA_MODELS, Reply::ok(r#"{"data":[{"id":"model-a"}]}"#));
    wire.transport
        .on(LLAMA_COMPLETIONS, sse("openai_compat/reasoning.sse"));
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let card = app.card_of(&me, LLAMA).await;
    assert_eq!(card["action"], REPLACE_ACTION, "{card}");
    let from = wire.transport.hops().len();

    let (first, token) = app.ask(&mut me, REPLACE, &replacement(LLAMA)).await;
    let first = json_of(&first.body);
    assert_eq!(first["hostWords"], "On this Mac · 127.0.0.1:8080");
    let second = with(
        with(replacement(LLAMA), new_key(LLAMA, KEY_C2)),
        json!({ "confirmToken": token }),
    );
    let r = app.post(&me, REPLACE, &second).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(json_of(&r.body)["keyCheck"], "200");

    let hops = wire.transport.hops().split_off(from);
    assert_eq!(hops.len(), 1, "one request");
    assert_eq!(hops[0].url.split('?').next(), Some(LLAMA_MODELS));
    assert!(carries(&hops[0], KEY_C2) && !carries(&hops[0], KEY_C));
    only_sends(&env, &keychain, &wire, LLAMA, KEY_C2, KEY_C).await;
}

/// REVOKED: the last call in the project's journal was answered 401, so the
/// card says the key was refused; replacing it makes the card Ready.
#[tokio::test]
async fn replacing_a_revoked_key_makes_the_card_ready() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire().answering();
    add_anthropic(&env, &keychain, &wire).await;
    let opened = env.open();
    wire.transport.on(ANTHROPIC_MESSAGES, error(401, "revoked"));
    let egress = am_net::NetEgress::with_seams(
        Arc::new(
            Directory::empty().account(ACCOUNT_A, endpoint("https", "api.anthropic.com", 443)),
        ),
        keychain.clone(),
        am_testkit::CollectAudit::new(),
        am_net::Seams {
            resolver: wire.resolver.clone(),
            transport: wire.transport.clone(),
            limits: net::roomy(),
        },
    );
    let provider = Arc::new(AnthropicProvider::new(
        Arc::new(egress) as Arc<dyn EgressClient>,
        ACCOUNT_A,
    ));
    let plan = engine_rig::plan(vec![engine_rig::step("draft", provider)]);
    let run = am_engine::run::run_plan(
        &opened.store,
        engine_rig::owner(),
        "manual",
        &plan,
        CancellationToken::new(),
    )
    .await;
    let reason = run.map(|o| o.reason.unwrap_or_default()).unwrap();
    assert!(reason.contains("401"), "the run is refused: {reason}");

    on_models(&wire, Reply::ok(r#"{"data":[]}"#));
    let project = ProjectReads {
        root: env.root.clone(),
        layout: opened.layout.clone(),
    };
    let app = serve(&env, &keychain, &wire, Some(project)).await;
    let mut me = app.browser().await;
    let card = app.card_of(&me, ACCOUNT_A).await;
    assert_eq!(card["state"], "key-refused", "{card}");
    assert_eq!(card["action"], REPLACE_ACTION, "{card}");

    let r = app
        .confirm(
            &mut me,
            REPLACE,
            &replacement(ACCOUNT_A),
            new_key(ACCOUNT_A, KEY_A2),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let card = app.card_of(&me, ACCOUNT_A).await;
    assert_eq!(card["state"], "ready", "{card}");
    assert_eq!(card["action"], REPLACE_ACTION, "{card}");
}

/// CLI_UNCHECKED: the command asks nobody about the new key, as before, and
/// records no check. (It holds before this story, and must go on holding.)
#[tokio::test]
async fn the_command_still_asks_nobody_about_the_key() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    add_anthropic(&env, &keychain, &wire).await;
    on_models(&wire, error(401, "it would refuse"));
    let kit = Kit::typing(&keychain, &[ACCOUNT_A, "yes", KEY_A2]);
    let ran = kit
        .run(&env, &wire, &["change", ACCOUNT_A, "--new-key"])
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(wire.transport.hops().is_empty(), "no request");
    assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A2));
    let added = notes(&env, "account_added", ACCOUNT_A);
    let last = added.last().unwrap();
    says(last, "confirmation", "typed_id_yes_new_key");
    assert!(!last.contains("key_check"), "{last}");
}
