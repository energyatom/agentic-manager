//! RULE-12 trust test (story 2.5, AD-15, AD-17; matrix rows 1–7 and 17):
//! the Account commands read a stored key only where AD-17 allows, and no
//! command prints one.
//!
//! - Presence is asked with `SecretStore::exists`, which never reads a
//!   value: `accounts add` (before the sentence and after the id prompt)
//!   and `accounts test` make no `get` to learn whether an entry is there
//!   (DR-087 closed). The only reads left are AD-15 *Add*'s stored-key check
//!   (one `get`), `list`'s masked last four (one `get` per keyed Account)
//!   and am-net's read for the request (one `get`, inside the egress
//!   client).
//! - `set` is create-only, so an entry another process stored before the
//!   add's store is never overwritten: the add relies on
//!   `SecretError::Exists` and refuses in words, the typed key discarded.
//! - A server error that echoes keys, and any CLI text that would echo a
//!   pasted or registered key (a refusal naming it, a path, the terminal's
//!   sentence), shows `[redacted]`: `agentic accounts`, `validate`,
//!   `audit`, `status` and `run` wrap their stdout, stderr and terminal.
//!
//! In process through `am_app::cli`, with am-testkit's `FakeTerminal` and
//! `FakeSecretStore` behind a recording double, and a real
//! `am_net::NetEgress` on the scripted resolver and transport. Canaries
//! only; no network, no real model, no real Keychain. Written first
//! (tester, 2026-11-25): red because `exists` does not exist, the add and
//! the test read the key to learn its presence, an entry stored before the
//! add's store is overwritten, and nothing is redacted.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/egress.rs"]
mod net;
#[path = "support/rule_12.rs"]
mod rule12;

use std::sync::Arc;

use am_domain::{SecretStore, SecretString};
use am_testkit::{FakeProjectIdentity, FakeSecretStore, FakeTerminal};
use rule12::*;

/// Another process's key (stored in the gap before the add's store).
const THEIRS: &str = "c25theirs-stored-by-another-process-7777";
/// A key that is not the one the Keychain holds.
const WRONG: &str = "c25wrong-typed-key-0000000000000000";

/// The hop to `url`, which must be the only one there.
fn one_hop(wire: &Wire, url: &str) -> net::SeenHop {
    let hops: Vec<net::SeenHop> = wire
        .transport
        .hops()
        .into_iter()
        .filter(|h| h.url == url)
        .collect();
    assert_eq!(
        hops.len(),
        1,
        "one call to {url}: {:?}",
        wire.transport.hops().len()
    );
    hops.into_iter().next().unwrap()
}

/// Every place a hop could carry a key but its credential header: the
/// URL, the other headers and the body.
fn hop_text_but_credential(hop: &net::SeenHop) -> String {
    let headers: Vec<String> = hop
        .headers
        .iter()
        .filter(|(k, _)| k != "x-api-key" && k != "authorization")
        .map(|(k, v)| format!("{k}: {v}"))
        .collect();
    format!(
        "{}\n{}\n{}",
        hop.url,
        headers.join("\n"),
        String::from_utf8_lossy(&hop.body)
    )
}

/// Rows 1, 2, 3, 5 and 6: adding, listing and testing the two canary
/// Accounts reads a stored key only where AD-17 allows.
///
/// - Row 1 (`anthropic-canary`, `KEY_A`, a new entry): presence by
///   `exists`, never `get`; exactly one `set`.
/// - Row 2 (`compat-canary`, `KEY_C`, no known shape): as row 1.
/// - Row 5 (`list`): masked as dots and the last four; one `get` per keyed
///   Account, for that display.
/// - Row 6 (`test`): presence by `exists`; exactly one `get`, am-net's;
///   the key only in the hop's credential header (`x-api-key`, or
///   `authorization: Bearer …`), nowhere else in the hop.
/// - Row 3 (the Keychain already holds the entry, no confirmation of it on
///   this Mac): presence by `exists`; the stored key typed once and checked
///   with exactly one `get`; no `set`; a mismatch is refused as today.
///
/// After all of it neither key is in any output, the user file, the user
/// store, or any file under the temporary HOME and project, whole or as a
/// 16-character fragment.
#[tokio::test]
async fn adding_listing_and_testing_a_canary_account_reads_the_key_only_where_ad17_allows() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire().answering();
    let mut printed = Vec::new();

    // Rows 1 and 2.
    for (id, key, (kit, ran)) in [
        (
            ACCOUNT_A,
            KEY_A,
            add_anthropic(&env, &keychain, &wire).await,
        ),
        (ACCOUNT_C, KEY_C, add_compat(&env, &keychain, &wire).await),
    ] {
        assert_eq!(ran.code, 0, "{id}: {}", ran.all());
        let calls = kit.store.calls();
        assert_eq!(
            kit.store.count("get"),
            0,
            "{id}: presence by exists, never get: {calls:?}"
        );
        assert!(
            kit.store.count("exists") >= 1,
            "{id}: presence by exists: {calls:?}"
        );
        assert_eq!(
            calls.iter().filter(|c| **c == format!("set:{id}")).count(),
            1,
            "{id}: one set: {calls:?}"
        );
        assert_eq!(kit.store.count("set"), 1, "{id}: {calls:?}");
        assert_eq!(kit.store.count("delete"), 0, "{id}: {calls:?}");
        assert_eq!(stored(&keychain, id).as_deref(), Some(key), "{id}: stored");
        assert_free_of(id, &ran.all(), &[KEY_A, KEY_C]);
        printed.push(ran.all());
    }

    // Row 5.
    let kit = Kit::piped(&keychain);
    let ran = kit.run(&env, &wire, &["list"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let calls = kit.store.calls();
    assert_eq!(
        kit.store.count("get"),
        2,
        "one read per keyed Account: {calls:?}"
    );
    for id in [ACCOUNT_A, ACCOUNT_C] {
        assert_eq!(
            calls.iter().filter(|c| **c == format!("get:{id}")).count(),
            1,
            "{id}: {calls:?}"
        );
    }
    for tail in ["CDEF", "d6e7"] {
        assert!(
            ran.out.contains(&format!("••••••••{tail}")),
            "masked: {}",
            ran.out
        );
    }
    assert_free_of("list", &ran.all(), &[KEY_A, KEY_C]);
    printed.push(ran.all());

    // Row 6.
    for (id, key, url, args, header, value) in [
        (
            ACCOUNT_A,
            KEY_A,
            ANTHROPIC_MESSAGES,
            vec!["test", ACCOUNT_A],
            "x-api-key",
            KEY_A.to_string(),
        ),
        (
            ACCOUNT_C,
            KEY_C,
            COMPAT_COMPLETIONS,
            vec!["test", ACCOUNT_C, "--model", "example-model"],
            "authorization",
            format!("Bearer {KEY_C}"),
        ),
    ] {
        let kit = Kit::piped(&keychain);
        let ran = kit.run(&env, &wire, &args).await;
        assert_eq!(ran.code, 0, "{id}: {}", ran.all());
        assert!(ran.out.contains("answered"), "{id}: {}", ran.out);
        let calls = kit.store.calls();
        assert_eq!(
            kit.store.count("exists"),
            1,
            "{id}: presence by exists: {calls:?}"
        );
        assert_eq!(
            kit.store.count("get"),
            1,
            "{id}: am-net's one read: {calls:?}"
        );
        assert_eq!(
            kit.store.count("set") + kit.store.count("delete"),
            0,
            "{id}: {calls:?}"
        );
        let hop = one_hop(&wire, url);
        assert_eq!(hop.header(header).as_deref(), Some(value.as_str()), "{id}");
        assert_free_of(
            &format!("{id}: the hop outside its credential"),
            &hop_text_but_credential(&hop),
            &[KEY_A, KEY_C],
        );
        assert_free_of(id, &ran.all(), &[key]);
        printed.push(ran.all());
    }

    // Row 3, on a Mac whose Keychain already holds the entry.
    let other = rule12::env();
    let held = FakeSecretStore::with(ACCOUNT_A, KEY_A);
    let kit = Kit::typing(&held, &[ACCOUNT_A, WRONG]);
    let ran = kit
        .run(
            &other,
            &wire,
            &["add", ACCOUNT_A, "--provider", "anthropic"],
        )
        .await;
    assert_eq!(ran.code, 1, "a mismatch is refused: {}", ran.all());
    assert!(ran.err.contains("does not match"), "{}", ran.all());
    assert_eq!(
        stored(&held, ACCOUNT_A).as_deref(),
        Some(KEY_A),
        "left as it is"
    );
    assert!(other.user_text().is_none(), "nothing written");
    let kit = Kit::typing(&held, &[ACCOUNT_A, KEY_A]);
    let ran = kit
        .run(
            &other,
            &wire,
            &["add", ACCOUNT_A, "--provider", "anthropic"],
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.shown.contains("already holds a key"), "{}", ran.shown);
    let calls = kit.store.calls();
    assert!(
        kit.store.count("exists") >= 1,
        "presence by exists: {calls:?}"
    );
    assert_eq!(
        kit.store.count("get"),
        1,
        "only the stored-key check reads: {calls:?}"
    );
    assert_eq!(kit.store.count("set"), 0, "never overwritten: {calls:?}");
    assert_eq!(kit.store.count("delete"), 0, "{calls:?}");
    assert_eq!(stored(&held, ACCOUNT_A).as_deref(), Some(KEY_A));
    printed.push(ran.all());

    // Nowhere.
    for text in &printed {
        assert_free_of("the commands' output", text, &[KEY_A, KEY_C]);
    }
    for e in [&env, &other] {
        if let Some(text) = e.user_text() {
            assert_free_of("the user Accounts file", &text, &[KEY_A, KEY_C]);
        }
        assert_free_of("the user audit log", &e.user_audit(), &[KEY_A, KEY_C]);
        assert_no_file_holds(e.dir.path(), &[KEY_A, KEY_C]);
    }
}

/// Row 4: another process stores the id in the gap after the prompts and
/// before the add's store. The store's create-only `set` answers
/// `Exists`; the add is refused ("entry changed"), the typed key is
/// discarded, the entry keeps the other process's value, nothing is
/// deleted, written or recorded. Presence was asked with `exists` only.
#[tokio::test]
async fn an_entry_stored_before_the_add_writes_is_never_overwritten() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    let kit = Kit::typing(&keychain, &[ACCOUNT_A, KEY_A]);
    let theirs = keychain.clone();
    kit.store.before_set(move || {
        theirs
            .set(ACCOUNT_A, SecretString::new(THEIRS.to_string()))
            .expect("the other process stores the entry");
    });

    let ran = kit
        .run(&env, &wire, &["add", ACCOUNT_A, "--provider", "anthropic"])
        .await;

    assert_eq!(ran.code, 1, "refused: {}", ran.all());
    for words in [
        &format!("the Keychain entry for '{ACCOUNT_A}' changed"),
        "discarded",
        "run the command again",
    ] {
        assert!(ran.err.contains(words), "says {words:?}: {}", ran.all());
    }
    assert_eq!(
        stored(&keychain, ACCOUNT_A).as_deref(),
        Some(THEIRS),
        "the entry another process stored is never overwritten"
    );
    let calls = kit.store.calls();
    assert_eq!(
        kit.store.count("get"),
        0,
        "presence by exists only: {calls:?}"
    );
    assert_eq!(kit.store.count("delete"), 0, "never deleted: {calls:?}");
    assert_eq!(kit.store.count("set"), 1, "{calls:?}");
    assert!(env.user_text().is_none(), "no Account written");
    assert!(
        !env.user_audit().contains("account_added"),
        "nothing recorded"
    );
    assert_free_of("the refusal", &ran.all(), &[KEY_A, THEIRS]);
    assert_no_file_holds(env.dir.path(), &[KEY_A, THEIRS]);
}

/// Row 7: `accounts test` against a server that answers with a body
/// holding `KEY_A` (its shape) and `KEY_Q` (registered: a `SecretString`
/// this process made) prints the HTTP status on stderr, with `[redacted]`
/// for each where it shows the message; no 16-character fragment of either key is in any output; exit
/// 1; nothing is written (the user file and the user store are as they
/// were).
#[tokio::test]
async fn a_forced_error_from_accounts_test_shows_no_key() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    let (_, added) = add_anthropic(&env, &keychain, &wire).await;
    assert_eq!(added.code, 0, "{}", added.all());
    let _other_key = SecretString::new(KEY_Q.to_string());
    let file_before = env.user_text();
    let audit_before = env.user_audit();

    // Story 4.49 (owner, 2026-12-22): a 401 is one plain sentence, holding
    // nothing of the body; any other error shows its message, redacted.
    for (status, markers) in [(401, 0), (400, 2)] {
        wire.transport.on(
            ANTHROPIC_MESSAGES,
            error(status, &format!("invalid x-api-key {KEY_A} seen: {KEY_Q}")),
        );

        let ran = Kit::piped(&keychain)
            .run(&env, &wire, &["test", ACCOUNT_A])
            .await;

        assert_eq!(ran.code, 1, "{}", ran.all());
        assert!(
            ran.err.contains(&status.to_string()),
            "names the HTTP status: {}",
            ran.err
        );
        assert_eq!(
            ran.err.matches(REDACTED).count(),
            markers,
            "each key shown is [redacted]: {}",
            ran.err
        );
        assert_free_of("accounts test", &ran.all(), &[KEY_A, KEY_Q, KEY_C]);
    }
    assert_eq!(env.user_text(), file_before, "the user file is unchanged");
    assert_eq!(env.user_audit(), audit_before, "nothing recorded");
    assert_no_file_holds(env.dir.path(), &[KEY_A, KEY_Q]);
}

/// Row 17: CLI text that would echo a pasted or registered key shows
/// `[redacted]` instead, on stdout, stderr and the terminal:
///
/// - `accounts add <a key-shaped id>`: the refusal names the id;
/// - `accounts add <a registered value as the id>`: the sentence on the
///   terminal (or the refusal) names it;
/// - `validate`, `audit verify`, `status` and `run` given a path that holds
///   a key: each echoes the path.
#[tokio::test]
async fn cli_text_never_echoes_a_pasted_key() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    let _registered = SecretString::new(KEY_C.to_string());

    // A key pasted as the id.
    let kit = Kit::typing(&keychain, &[]);
    let ran = kit
        .run(&env, &wire, &["add", KEY_A, "--provider", "anthropic"])
        .await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    // Story 4.49, review round 1: it is not repeated at all, so there is
    // nothing for the redaction layer to replace.
    assert!(
        ran.err.contains("What was given is not repeated here") && !ran.err.contains(REDACTED),
        "refused without it: {}",
        ran.err
    );
    assert_free_of("add <key-shaped id>", &ran.all(), &[KEY_A]);
    assert_eq!(kit.store.calls(), Vec::<String>::new(), "no Keychain call");

    // A registered value as the id, kebab-case so it reaches the sentence.
    const KEBAB: &str = "c25plain-kebab-secret-0a1b2c3d4e5f6a7b";
    let _kebab = SecretString::new(KEBAB.to_string());
    let kit = Kit::typing(&keychain, &[]);
    let ran = kit
        .run(&env, &wire, &["add", KEBAB, "--provider", "anthropic"])
        .await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    // Owner answer (a), 2026-11-29: a sentence that redaction would change
    // is refused in words, never shown masked; that rule is pinned by
    // `a_confirmation_that_redaction_would_change_is_refused_never_shown_masked`
    // (superseded here, tester 2026-11-29: this test no longer asks for
    // `[redacted]` on the terminal).
    assert!(
        !ran.err.trim().is_empty(),
        "refused in words: {}",
        ran.all()
    );
    assert_free_of("add <registered id>", &ran.all(), &[KEBAB]);
    assert!(env.user_text().is_none(), "nothing written");

    // Paths that hold a key.
    let folder = env.dir.path().join(format!("project-{KEY_C}"));
    std::fs::create_dir_all(&folder).unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    am_app::cli::validate(
        &["--template".to_string(), folder.display().to_string()],
        &mut out,
        &mut err,
    );
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    assert!(text.contains(REDACTED), "validate: {text}");
    assert_free_of("validate", &text, &[KEY_C]);

    let export = env.dir.path().join(format!("export-{KEY_A}.jsonl"));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    am_app::cli::audit(
        &["verify".to_string(), export.display().to_string()],
        &mut out,
        &mut err,
    );
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    assert!(text.contains(REDACTED), "audit verify: {text}");
    assert_free_of("audit verify", &text, &[KEY_A]);

    let (mut out, mut err) = (Vec::new(), Vec::new());
    am_app::cli::status(
        &["--project".to_string(), folder.display().to_string()],
        &env.places,
        &mut out,
        &mut err,
    );
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    assert!(text.contains(REDACTED), "status: {text}");
    assert_free_of("status", &text, &[KEY_C]);

    let ctx = am_app::cli::RunContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::piped()),
        // Story 2.6: the binary's own factory, over a FakeEgress maker (no
        // socket); the piped terminal refuses the run before it is asked.
        providers: am_app::cli::wired_providers(Arc::new(
            |_directory: Arc<dyn am_domain::EgressDirectory>,
             _secrets: Arc<dyn SecretStore>,
             _audit: Arc<dyn am_domain::AuditSink>| {
                am_testkit::FakeEgress::new() as Arc<dyn am_domain::EgressClient>
            },
        )),
        clock: am_app::cli::system_clock(),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    am_app::cli::run(
        &[
            "example-workflow".to_string(),
            "--project".to_string(),
            folder.display().to_string(),
        ],
        ctx,
        &mut out,
        &mut err,
    )
    .await;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    assert_free_of("run", &text, &[KEY_C]);
}

/// The checks of a confirmation that redaction would change (owner answer
/// (a), 2026-11-29): never shown masked, nothing read, no Keychain call,
/// refused (exit 1) in words that say why, and the secret nowhere.
fn refused_unmasked(ran: &Ran, kit: &Kit, what: &str, secret: &str) {
    assert!(
        !ran.shown.contains(REDACTED),
        "{what}: never shown masked: {}",
        ran.shown
    );
    assert_eq!(kit.term.reads(), 0, "{what}: nothing is read");
    assert_eq!(
        kit.store.calls(),
        Vec::<String>::new(),
        "{what}: no Keychain call"
    );
    assert_eq!(ran.code, 1, "{what}: refused: {}", ran.all());
    assert!(
        ran.err.to_lowercase().contains("confirm"),
        "{what}: the refusal says why, in words: {}",
        ran.err
    );
    assert_free_of(what, &ran.all(), &[secret]);
}

/// Owner answer (a), 2026-11-29 (AD-15 terminal guard, the tightened
/// exception): a confirmation sentence that redaction would change is
/// refused in words, never shown masked, so the owner always sees exactly
/// what they confirm. Here `accounts add <id>` whose id is a registered
/// value (a `SecretString` this process made): nothing is read, written
/// or recorded, and no Keychain call is made. A normal add is unaffected:
/// its sentence is shown in full, with no `[redacted]`. Written first
/// (tester, 2026-11-29).
#[tokio::test]
async fn an_add_whose_sentence_redaction_would_change_is_refused_never_shown_masked() {
    const REGISTERED_ID: &str = "c25confirm-kebab-secret-0a1b2c3d";
    let _id = SecretString::new(REGISTERED_ID.to_string());
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    let (_, normal) = add_compat(&env, &keychain, &wire).await;
    assert_eq!(normal.code, 0, "{}", normal.all());
    assert!(
        normal.shown.contains(ACCOUNT_C) && normal.shown.contains(COMPAT_HOST),
        "{}",
        normal.shown
    );
    assert!(!normal.shown.contains(REDACTED), "{}", normal.shown);

    let file_before = env.user_text();
    let audit_before = env.user_audit();
    let kit = Kit::typing(&keychain, &[REGISTERED_ID, KEY_A]);
    let ran = kit
        .run(
            &env,
            &wire,
            &["add", REGISTERED_ID, "--provider", "anthropic"],
        )
        .await;
    refused_unmasked(&ran, &kit, "add <registered id>", REGISTERED_ID);
    assert_eq!(env.user_text(), file_before, "nothing written");
    assert_eq!(env.user_audit(), audit_before, "nothing recorded");
}

/// Owner answer (a), 2026-11-29: the same for `accounts change` (here to
/// another path on the same host, which a named Account may take), whose
/// sentence lists every reference by its project path, when a project
/// naming the Account sits in a folder whose name is a registered value.
/// Nothing is read, written or recorded, and no Keychain call is made. A
/// normal change, on a Mac with no such project, is shown in full. Written
/// first (tester, 2026-11-29).
#[tokio::test]
async fn a_change_whose_sentence_redaction_would_change_is_refused_never_shown_masked() {
    const REGISTERED_DIR: &str = "c25confirm-folder-secret-9f8e7d6c";
    let _dir = SecretString::new(REGISTERED_DIR.to_string());
    let wire = wire();

    // A normal change first.
    let other = rule12::env();
    let keychain = FakeSecretStore::new();
    let (_, added) = add_compat(&other, &keychain, &wire).await;
    assert_eq!(added.code, 0, "{}", added.all());
    let kit = Kit::typing(&keychain, &[ACCOUNT_C, "yes"]);
    let ran = kit
        .run(
            &other,
            &wire,
            &["change", ACCOUNT_C, "--base-url", COMPAT_URL_2],
        )
        .await;
    assert_eq!(ran.code, 0, "a normal change: {}", ran.all());
    assert!(ran.shown.contains(COMPAT_HOST_2), "{}", ran.shown);
    assert!(!ran.shown.contains(REDACTED), "{}", ran.shown);

    // A project naming the Account, in a folder named with the value.
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let (_, added) = add_compat(&env, &keychain, &wire).await;
    assert_eq!(added.code, 0, "{}", added.all());
    let folder = env.dir.path().join("projects").join(REGISTERED_DIR);
    std::fs::create_dir_all(folder.join("seats")).unwrap();
    std::fs::write(
        folder.join("company.yaml"),
        "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n",
    )
    .unwrap();
    std::fs::write(
        folder.join("seats/beta.md"),
        format!("---\nschema_version: 2\nname: Beta\nrole: Writer\nteam: core\nmodel:\n  account: {ACCOUNT_C}\n  model: example-model\n---\nWrite it up.\n"),
    )
    .unwrap();
    drop(
        am_app::runtime::open_project(
            &env.places,
            &FakeProjectIdentity::new("Test Mac"),
            &am_app::runtime::OpenRequest {
                root: folder.canonicalize().unwrap(),
                confirm_move: false,
                take_over: false,
            },
            &mut NoPrompt,
        )
        .unwrap(),
    );
    let file_before = env.user_text();
    let audit_before = env.user_audit();
    // Another path on the same host: a named Account may move there, so
    // the change reaches its sentence.
    let kit = Kit::typing(&keychain, &[ACCOUNT_C, "yes"]);
    let ran = kit
        .run(
            &env,
            &wire,
            &[
                "change",
                ACCOUNT_C,
                "--base-url",
                "https://models.example/v2",
            ],
        )
        .await;
    refused_unmasked(
        &ran,
        &kit,
        "change listing a registered project path",
        REGISTERED_DIR,
    );
    assert_eq!(env.user_text(), file_before, "nothing written");
    assert_eq!(env.user_audit(), audit_before, "nothing recorded");
}
