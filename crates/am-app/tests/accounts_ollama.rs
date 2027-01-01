//! Story 4.43 (DR-274; owner, 2026-12-04: must-close before v0.1; AD-12,
//! AD-15, AD-17, AD-31 as amended 2026-12-04, AD-48; RULE-20): a
//! user-added Ollama Account is a full Ollama Account.
//!
//! - `agentic accounts add <id> --provider ollama --base-url
//!   http://127.0.0.1:<port>` adds a keyless Account on this Mac with only
//!   the id typed: no key prompt, no Keychain call of any kind, no
//!   `secret_ref`, an `account_added` record with `key: none`.
//! - Its endpoint is `http://127.0.0.1:<port>` and nothing else: an https or
//!   LAN endpoint, a path, a reserved local Account's port and a host name
//!   are refused before any prompt, with nothing written.
//! - `accounts test` on it reads its window from its own server (as
//!   `local-ollama`'s is read) and calls Ollama's native `/api/chat` there,
//!   sending that window as `num_ctx` and no credential; with no window,
//!   nothing is sent.
//! - `accounts change` into or out of `ollama`, and `accounts probe` of a
//!   listed Ollama Account, are refused in words (this story's
//!   conservative scope; questions in the PR).
//!
//! The commands run in process through `am_app::cli::accounts`, on a real
//! `am_net::NetEgress` with am-e2e's scripted local transport (no socket, no
//! network, no real server). Canary values only, never a key.
//!
//! Written before the change.
#![forbid(unsafe_code)]
#![cfg(unix)]

use am_domain::SecretStore;
use am_testkit::FakeSecretStore;

#[path = "../../am-e2e/tests/trust/support/local_servers.rs"]
mod local_servers;
use local_servers::account_desk;

use local_servers::*;

#[path = "support/pasted.rs"]
mod pasted;

use pasted::{CONTROL_NAMES, ODD, ODD_NAMES, assert_suggests_value};

/// The user-added Ollama server's port on this Mac.
const BASE: &str = "http://127.0.0.1:11500";
const TAGS: &str = "http://127.0.0.1:11500/api/tags";
const PS: &str = "http://127.0.0.1:11500/api/ps";
const CHAT: &str = "http://127.0.0.1:11500/api/chat";
/// What a Keychain entry under the new id would hold (never read).
const LEFTOVER: &str = "canary-ollama-account-leftover-7d3e-OLAX";

/// `accounts add olla --provider ollama --base-url <url>` with only the id
/// typed. Returns (exit code, every word printed).
async fn add_ollama(
    home: &Home,
    keychain: &std::sync::Arc<FakeSecretStore>,
    url: &str,
) -> (i32, String) {
    typed(
        home,
        keychain,
        &["olla"],
        &["add", "olla", "--provider", "ollama", "--base-url", url],
    )
    .await
}

/// The user store's audit lines of `kind` for the Account `id`.
fn records_of(audit: &str, kind: &str, id: &str) -> Vec<String> {
    audit
        .lines()
        .filter(|l| l.contains(&format!("\"kind\":\"{kind}\"")))
        .filter(|l| l.contains(&format!("\"account\":\"{id}\"")))
        .map(str::to_string)
        .collect()
}

/// Ollama on 11500 with `qwen3.5:4b` loaded at 32,768, its chat answered.
fn ollama_on_11500() -> std::sync::Arc<LocalWire> {
    let wire = LocalWire::new();
    wire.on(TAGS, Answer::fixture(OLL_TAGS_FIXTURE));
    wire.on(PS, Answer::fixture(OLL_PS_LOADED));
    wire.on(CHAT, Answer::native("openai_compat/c1_count_stream.sse"));
    wire
}

/// The add: keyless, only the id typed, no Keychain call of any kind, no
/// `secret_ref`; one `account_added` record with `key: none` and the
/// Account's provider, scheme, host and port.
#[tokio::test]
async fn an_ollama_account_is_added_keyless_on_this_mac_with_only_the_id_typed() {
    let home = home();
    let keychain = FakeSecretStore::with("olla", LEFTOVER);
    let store = Recording::new(&keychain);
    let term = am_testkit::FakeTerminal::new();
    term.line("olla");
    let factory: am_app::accounts::EgressFactory = std::sync::Arc::new(
        |_d: std::sync::Arc<dyn am_domain::net::EgressDirectory>,
         _a: std::sync::Arc<dyn am_domain::AuditSink>| {
            am_testkit::FakeEgress::new() as std::sync::Arc<dyn am_domain::EgressClient>
        },
    );
    let ctx = am_app::cli::AccountsContext {
        places: home.places.clone(),
        identity: std::sync::Arc::new(am_testkit::FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term.clone()),
        secrets: store.clone(),
        egress: factory,
    };
    let argv: Vec<String> = ["add", "olla", "--provider", "ollama", "--base-url", BASE]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = account_desk::accounts(&argv, ctx, &mut out, &mut err).await;
    let (out, err, shown) = (
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
        term.shown(),
    );

    assert_eq!(code, 0, "{out}\n{err}\n{shown}");
    assert!(
        store.calls().is_empty(),
        "no Keychain call: {:?}",
        store.calls()
    );
    assert_eq!(term.echo_reads(), vec![true], "only the id; no key prompt");
    for part in [
        "olla",
        "ollama",
        BASE,
        "stay on this Mac, on port 11500",
        "no credential",
    ] {
        assert!(shown.contains(part), "the sentence says {part}: {shown}");
    }
    assert!(out.contains("keyless"), "{out}");
    assert_eq!(
        keychain
            .get("olla")
            .unwrap()
            .map(|k| k.expose_secret().to_string())
            .as_deref(),
        Some(LEFTOVER),
        "untouched"
    );

    let file = am_config::accounts_file(home.places.user.dir());
    let entry = file
        .accounts
        .iter()
        .find(|a| a.id == "olla")
        .unwrap_or_else(|| panic!("olla is in the file: {:?}", home.user_text()));
    assert_eq!(entry.provider, "ollama");
    assert_eq!(entry.base_url.as_deref(), Some(BASE));
    assert_eq!(entry.secret_ref, None, "{:?}", home.user_text());

    let (_, audit) = home.user_store();
    let added = records_of(&audit, "account_added", "olla");
    assert_eq!(added.len(), 1, "{audit}");
    for (key, value) in [
        ("provider", "ollama"),
        ("scheme", "http"),
        ("host", "127.0.0.1"),
        ("port", "11500"),
        ("key", "none"),
        ("confirmation", "typed_id"),
    ] {
        assert!(
            added[0].contains(&format!("\"{key}\":\"{value}\"")),
            "{key}={value}: {}",
            added[0]
        );
    }
    let all = format!(
        "{out}\n{err}\n{shown}\n{audit}\n{}",
        home.user_text().unwrap_or_default()
    );
    assert!(!all.contains(LEFTOVER), "no key anywhere: {all}");
}

/// An Ollama Account is on this Mac only, at `http://127.0.0.1:<port>`
/// with no path: anything else is refused before any prompt, and nothing
/// is shown, read or written.
#[tokio::test]
async fn an_ollama_account_elsewhere_than_a_port_on_this_mac_is_refused_before_any_prompt() {
    for (url, words) in [
        ("https://ollama.example", "on this Mac"),
        ("http://192.168.1.20:11434", "on this Mac"),
        ("http://localhost:11500", "on this Mac"),
        ("http://127.0.0.1:11500/v1", "no path"),
        (
            "http://127.0.0.1:11434",
            "reserved local Account local-ollama",
        ),
        (
            "http://127.0.0.1:1234",
            "reserved local Account local-lmstudio",
        ),
    ] {
        let home = home();
        let keychain = FakeSecretStore::new();
        let before = home.tree();
        let (code, all) = add_ollama(&home, &keychain, url).await;
        assert_eq!(code, 1, "{url}: {all}");
        assert!(all.contains(words), "{url}: says {words}: {all}");
        assert!(!all.contains("To confirm"), "{url}: no prompt: {all}");
        assert!(all.contains("No Account was added"), "{url}: {all}");
        assert_eq!(home.tree(), before, "{url}: nothing written");
    }
}

/// Verify round (2026-12-21): `add` and the Accounts file loader agree on
/// trailing slashes. Nothing or one `/` after the port is accepted by both
/// (and the added Account loads with no error); `//` or `///` is refused by
/// both, before any prompt, with nothing written.
#[tokio::test]
async fn add_and_the_loader_agree_on_trailing_slashes() {
    for (url, accepted) in [
        ("http://127.0.0.1:11500", true),
        ("http://127.0.0.1:11500/", true),
        ("http://127.0.0.1:11500//", false),
        ("http://127.0.0.1:11500///", false),
    ] {
        let home = home();
        let keychain = FakeSecretStore::new();
        let before = home.tree();
        let (code, all) = add_ollama(&home, &keychain, url).await;
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("loader-check.yaml");
        std::fs::write(
            &path,
            format!(
                "schema_version: 2\naccounts:\n  - id: olla\n    provider: ollama\n    base_url: {url}\n"
            ),
        )
        .unwrap();
        let loaded = am_config::user_accounts::load(&path);
        let loader_errors: Vec<_> = loaded
            .findings
            .iter()
            .filter(|f| f.severity == am_config::Severity::Error)
            .collect();
        assert_eq!(
            loader_errors.is_empty(),
            accepted,
            "{url}: {loader_errors:#?}"
        );
        if accepted {
            assert_eq!(code, 0, "{url}: {all}");
            let written = am_config::user_accounts::load(
                &home.places.user.dir().join(am_config::USER_ACCOUNTS_FILE),
            );
            assert!(
                written
                    .findings
                    .iter()
                    .all(|f| f.severity != am_config::Severity::Error),
                "{url}: the added Account loads clean: {:#?}",
                written.findings
            );
        } else {
            assert_eq!(code, 1, "{url}: {all}");
            assert!(all.contains("no path"), "{url}: {all}");
            assert!(!all.contains("To confirm"), "{url}: no prompt: {all}");
            assert_eq!(home.tree(), before, "{url}: nothing written");
        }
    }
}

/// `--no-key` changes nothing for an Ollama Account, which never has one.
#[tokio::test]
async fn no_key_is_accepted_and_changes_nothing_for_an_ollama_account() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let (code, all) = typed(
        &home,
        &keychain,
        &["olla"],
        &[
            "add",
            "olla",
            "--provider",
            "ollama",
            "--base-url",
            BASE,
            "--no-key",
        ],
    )
    .await;
    assert_eq!(code, 0, "{all}");
    let file = am_config::accounts_file(home.places.user.dir());
    let entry = file.accounts.iter().find(|a| a.id == "olla").unwrap();
    assert_eq!(entry.secret_ref, None);
}

/// `list` shows it as a keyless Account at its port on this Mac.
#[tokio::test]
async fn list_shows_an_ollama_account_keyless_at_its_port() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let (code, all) = add_ollama(&home, &keychain, BASE).await;
    assert_eq!(code, 0, "setup: {all}");
    let ran = on_wire(&home, &keychain, &LocalWire::new(), &["list"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let row = ran.row("olla");
    assert!(row[0].contains("ollama"), "{row:?}");
    assert!(row[0].contains("127.0.0.1:11500"), "{row:?}");
    assert!(row[0].contains("keyless"), "{row:?}");
}

/// `test` reads the window from the Account's own server and sends it as
/// `num_ctx` in one native `/api/chat` there, with no credential; nothing
/// goes to `local-ollama`'s port or anywhere else, and no Keychain call is
/// made.
#[tokio::test]
async fn test_of_an_ollama_account_calls_its_own_native_api_with_the_checked_window() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let (code, all) = add_ollama(&home, &keychain, BASE).await;
    assert_eq!(code, 0, "setup: {all}");
    let wire = ollama_on_11500();
    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &["test", "olla", "--model", "qwen3.5:4b"],
    )
    .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let chats: Vec<&SeenHop> = ran.hops.iter().filter(|h| h.url == CHAT).collect();
    assert_eq!(chats.len(), 1, "one call: {:?}", ran.urls());
    let body = String::from_utf8_lossy(&chats[0].body).into_owned();
    assert!(body.contains("\"num_ctx\":32768"), "{body}");
    for hop in &ran.hops {
        assert!(
            hop.url.starts_with("http://127.0.0.1:11500/"),
            "only the Account's endpoint: {}",
            hop.line()
        );
        assert_eq!(hop.addr.port(), 11500, "{}", hop.line());
        assert!(!hop.carries_a_credential(), "{}", hop.line());
    }
    assert!(ran.calls.is_empty(), "no Keychain call: {:?}", ran.calls);
    assert!(
        ran.lookups.is_empty(),
        "no name looked up: {:?}",
        ran.lookups
    );
    assert!(ran.out.contains("answered"), "{}", ran.all());
    assert!(ran.out.contains("no credential"), "{}", ran.all());
}

/// With no window (Ollama answers its list of models, not which are
/// loaded), `test` is refused in words and no `/api/chat` is sent.
#[tokio::test]
async fn test_of_an_ollama_account_sends_nothing_without_a_window() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let (code, all) = add_ollama(&home, &keychain, BASE).await;
    assert_eq!(code, 0, "setup: {all}");
    let wire = LocalWire::new();
    wire.on(TAGS, Answer::fixture(OLL_TAGS_FIXTURE));
    wire.on(PS, Answer::json(500, "{}"));
    wire.on(CHAT, Answer::native("openai_compat/c1_count_stream.sse"));
    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &["test", "olla", "--model", "qwen3.5:4b"],
    )
    .await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(!ran.urls().contains(&CHAT.to_string()), "{:?}", ran.urls());
    assert!(ran.err.contains("was not sent"), "{}", ran.err);
    assert!(ran.err.contains("context window"), "{}", ran.err);
}

/// Review round 1 (L2): an Ollama Account with a hand-written `secret_ref`
/// is not called: `test` is refused in words before any Keychain read or
/// request.
#[tokio::test]
async fn test_of_an_ollama_account_with_a_key_is_refused_before_any_read() {
    let home = home();
    let keychain = FakeSecretStore::with("olla", LEFTOVER);
    let (code, all) = add_ollama(&home, &keychain, BASE).await;
    assert_eq!(code, 0, "setup: {all}");
    let path = home.places.user.dir().join(am_config::USER_ACCOUNTS_FILE);
    let text = std::fs::read_to_string(&path).unwrap();
    let keyed = text.replace(
        &format!("base_url: {BASE}\n"),
        &format!("base_url: {BASE}\n    secret_ref: olla\n"),
    );
    assert_ne!(keyed, text, "the entry gains a secret_ref: {text}");
    std::fs::write(&path, keyed).unwrap();

    let wire = ollama_on_11500();
    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &["test", "olla", "--model", "qwen3.5:4b"],
    )
    .await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    // The hand edit is caught first by AD-15's confirmation check; the
    // Ollama-specific refusal ("sends no credential") stands behind it for
    // a keyed entry that is somehow confirmed. Either way: refused, nothing
    // read, nothing sent.
    assert!(
        ran.err.contains("not confirmed") || ran.err.contains("sends no credential"),
        "{}",
        ran.all()
    );
    assert!(ran.err.contains("No key was read"), "{}", ran.all());
    assert!(ran.hops.is_empty(), "nothing sent: {:?}", ran.urls());
    assert!(ran.calls.is_empty(), "no Keychain call: {:?}", ran.calls);
    assert!(!ran.all().contains(LEFTOVER), "{}", ran.all());
}

/// `change` into or out of `ollama` is refused in words, and nothing is
/// written.
#[tokio::test]
async fn change_into_or_out_of_ollama_is_refused() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let (code, all) = add_ollama(&home, &keychain, BASE).await;
    assert_eq!(code, 0, "setup: {all}");
    add_keyless(&home, &keychain, "llama", "http://127.0.0.1:8080/v1").await;
    let before = home.user_text();

    let (code, all) = typed(
        &home,
        &keychain,
        &["olla", "yes"],
        &["change", "olla", "--base-url", "http://127.0.0.1:11501"],
    )
    .await;
    assert_eq!(code, 1, "{all}");
    assert!(all.contains("Ollama Account"), "{all}");
    assert!(all.contains("remove"), "{all}");

    let (code, all) = typed(
        &home,
        &keychain,
        &["llama", "yes"],
        &[
            "change",
            "llama",
            "--provider",
            "ollama",
            "--base-url",
            "http://127.0.0.1:11501",
        ],
    )
    .await;
    assert_eq!(code, 1, "{all}");
    assert!(all.contains("ollama"), "{all}");
    assert!(!all.contains("To confirm"), "no prompt: {all}");
    assert_eq!(home.user_text(), before, "nothing written");
}

/// `probe` of a listed Ollama Account is refused in words before anything
/// is opened or sent.
#[tokio::test]
async fn probe_of_a_listed_ollama_account_is_refused() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let (code, all) = add_ollama(&home, &keychain, BASE).await;
    assert_eq!(code, 0, "setup: {all}");
    let wire = ollama_on_11500();
    let project = home.dir.path().join("no-project");
    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &[
            "probe",
            "olla",
            "qwen3.5:4b",
            "--project",
            &project.to_string_lossy(),
        ],
    )
    .await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("not probed"), "{}", ran.err);
    assert!(ran.hops.is_empty(), "nothing sent: {:?}", ran.urls());
    assert!(!project.exists(), "nothing created");
}

/// Story 12.45 (DR-627): the command that refusal suggests takes the model's
/// name as one plain argument, or is not given.
#[tokio::test]
async fn the_command_for_an_ollama_account_takes_the_models_name_as_one_argument() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let (code, all) = add_ollama(&home, &keychain, BASE).await;
    assert_eq!(code, 0, "setup: {all}");
    let wire = ollama_on_11500();
    // A name with a leading dash is no model to the command line.
    let names = ODD_NAMES.into_iter().filter(|n| !n.starts_with('-'));
    for name in names
        .chain([ODD.trim_start_matches('-')])
        .chain(CONTROL_NAMES)
    {
        let ran = on_wire(&home, &keychain, &wire, &["probe", "olla", name]).await;
        assert_eq!(ran.code, 1, "{}", ran.all());
        let before = ["agentic", "accounts", "test", "olla", "--model"];
        assert_suggests_value(ran.err.trim_end_matches('\n'), &before, name);
    }

    // A name that may be a key stays hidden, also when a command would quote
    // it or the words would escape it. Story 12.48: one that the narrower
    // rule takes for a key gets the refusal of a key instead.
    for (typed, says) in [
        ("QzwPlainCanaryNoDigits", "<model>"),
        ("QzwPlainCanaryNoDigits'x y", "<model>"),
        ("QzwPlainCanaryNoDigits\nx", "<model>"),
        ("QzwPlainCanaryNoDigits'\u{1b}x", "<model>"),
        ("sk-Q7zcanary", "looks like a key"),
        ("sk-Q7zcanary'x y", "looks like a key"),
        ("sk-Q7zcanary\nx", "looks like a key"),
        ("sk-Q7zcanary'\u{1b}x", "looks like a key"),
    ] {
        let args = ["probe", "olla", typed];
        let ran = on_wire(&home, &keychain, &wire, &args).await;
        assert_eq!(ran.code, 1, "{}", ran.all());
        assert!(ran.err.contains(says), "{}", ran.err);
        assert!(!ran.all().contains("Q7zcanary"), "{}", ran.all());
        assert!(!ran.all().contains("QzwPlain"), "{}", ran.all());
    }
}
