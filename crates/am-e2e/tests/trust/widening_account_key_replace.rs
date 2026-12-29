//! Trust test (story 5.21, AD-15 *Key replacement*): replacing a key from the
//! Account card takes two calls and a single-use token sent on the session's
//! own socket, bound to the request, the sentence, what was read and whether
//! the key is checked, and with it the Account's id typed exactly and a yes.
//! Through the real routes and the real desk: without all of them, or after
//! the file or the record changed, nothing is written, sent or asked of the
//! Keychain. The CLI token never replaces a key. A replacement never confirms
//! a moved destination or an Account with no confirmation on this Mac, and
//! one cut short is finished from the same button, which every keyed Account
//! of the file has. Written first.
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
use std::sync::atomic::Ordering;
use std::time::Duration;

use am_config::{AccountsFile, ConfigEdit, FailPoint, KeyState, WriteError};
use am_domain::widening::WideningConsent;
use am_domain::{Actor, AuditNote};
use am_store::user::UserStore;
use am_testkit::FakeSecretStore;
use card::*;
use net::{Reply, SeenHop};
use rule12::{
    ACCOUNT_A, ACCOUNT_C, COMPAT_URL, COMPAT_URL_2, Env, KEY_A, KEY_C, Kit, Wire, add_anthropic,
    add_compat, assert_free_of, stored, wire,
};
use serde_json::{Value, json};
use server::secs;

/// The key that replaces `KEY_A`.
const KEY_A2: &str = "sk-ant-api03-c25canaryR-fedcba9876543210FEDCBA";
/// The key the command line sets in between.
const KEY_A3: &str = "sk-ant-api03-c25canaryS-0f1e2d3c4b5a69788796A5";
const KEYS: [&str; 4] = [KEY_A, KEY_A2, KEY_A3, KEY_C];

/// What finishes a replacement in a terminal.
const FINISH: &str = "agentic accounts change anthropic-canary --new-key";

/// The Accounts file and the user audit: what a refused call must leave.
fn state(env: &Env) -> (Option<String>, String) {
    (env.user_text(), env.user_audit())
}

/// The requests to a provider (discovery's go to this Mac).
fn away(wire: &Wire) -> Vec<SeenHop> {
    wire.transport
        .hops()
        .into_iter()
        .filter(|h| !h.addr.ip().is_loopback())
        .collect()
}

fn json_of(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or_else(|e| panic!("{e}: {body}"))
}

/// The first call for `id` with the check skipped.
fn unchecked(id: &str) -> Value {
    json!({ "id": id, "checkKey": false })
}

/// The whole second call for `ask` with `token`.
fn second(ask: &Value, token: &str) -> Value {
    let id = ask["id"].as_str().unwrap();
    with(
        with(ask.clone(), new_key(id, KEY_A2)),
        json!({ "confirmToken": token }),
    )
}

/// `agentic accounts <args>`, with `lines` typed.
async fn cli(
    env: &Env,
    keychain: &Arc<FakeSecretStore>,
    wire: &Wire,
    args: &[&str],
    lines: &[&str],
) {
    let ran = Kit::typing(keychain, lines).run(env, wire, args).await;
    assert_eq!(ran.code, 0, "{args:?}: {}", ran.all());
}

/// Another window (here the command line) replaces the key of
/// `anthropic-canary` with `KEY_A3`.
async fn replaced_elsewhere(env: &Env, keychain: &Arc<FakeSecretStore>, wire: &Wire) {
    let args = ["change", ACCOUNT_A, "--new-key"];
    cli(env, keychain, wire, &args, &[ACCOUNT_A, "yes", KEY_A3]).await;
}

/// ASK: the first call says what would be done and does none of it. A key
/// sent with it is dropped; with no socket there is no token to send.
#[tokio::test]
async fn the_first_call_says_everything_and_does_nothing() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    add_anthropic(&env, &keychain, &wire).await;
    std::fs::write(
        env.root.join("seats/alpha.md"),
        "---\nschema_version: 2\nname: Alpha\nrole: Analyst\nteam: core\nmodel:\n  account: anthropic-canary\n  model: example-large\n---\nDo the work.\n",
    )
    .unwrap();
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let before = state(&env);

    let (first, _) = app.ask(&mut me, REPLACE, &replacement(ACCOUNT_A)).await;

    let asked = json_of(&first.body);
    let sentence = asked["sentence"].as_str().unwrap();
    for part in [
        ACCOUNT_A,
        "anthropic",
        "api.anthropic.com",
        "seats/alpha.md",
        // It may hold no key: that is never read, so it is not said.
        "Any key stored under 'anthropic-canary' is deleted from this Mac's Keychain",
        "old key still works",
        "revoke",
    ] {
        assert!(sentence.contains(part), "{part}: {sentence}");
    }
    assert_eq!(asked["hostWords"], "Calls will go to api.anthropic.com");
    assert!(!first.body.contains("confirmToken"), "{}", first.body);

    let r = app
        .post(
            &me,
            REPLACE,
            &with(replacement(ACCOUNT_A), json!({ "key": KEY_A2 })),
        )
        .await;
    assert_eq!(r.status, 400, "a key with no token: {}", r.body);
    assert_free_of("the refusal", &r.body, &KEYS);

    let windowless = app.sign_in().await;
    let r = app
        .post_as(&windowless, REPLACE, &replacement(ACCOUNT_A))
        .await;
    assert_eq!(r.status, 409, "{}", r.body);
    assert_eq!(json_of(&r.body)["code"], "websocket-required");

    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
    assert!(wire.transport.hops().is_empty(), "nothing was sent");
    assert_eq!(state(&env), before, "nothing was written");
}

/// NOT_CONFIRMED: every wrong token, a flipped check, a wrong id and no yes.
#[tokio::test]
async fn no_replacement_without_its_token_the_id_and_the_yes() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    add_anthropic(&env, &keychain, &wire).await;
    add_compat(&env, &keychain, &wire).await;
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let mut other = app.browser().await;
    let before = state(&env);
    let ask = unchecked(ACCOUNT_A);

    // None; never issued; another session's; expired.
    let none = with(ask.clone(), new_key(ACCOUNT_A, KEY_A2));
    let r = app.post(&me, REPLACE, &none).await;
    assert!([400, 403].contains(&r.status), "no token: {}", r.body);
    let r = app.post(&me, REPLACE, &second(&ask, "made-up")).await;
    assert_eq!(r.status, 403, "{}", r.body);
    let (_, token) = app.ask(&mut other, REPLACE, &ask).await;
    let r = app.post(&me, REPLACE, &second(&ask, &token)).await;
    assert_eq!(r.status, 403, "another session's: {}", r.body);
    let (_, token) = app.ask(&mut me, REPLACE, &ask).await;
    app.clock.advance(secs(121));
    let r = app.post(&me, REPLACE, &second(&ask, &token)).await;
    assert_eq!(r.status, 403, "expired: {}", r.body);

    // For another Account, for a removal, and for the other choice about the
    // check, both ways.
    let checked = replacement(ACCOUNT_A);
    for (what, path, first, then) in [
        ("another Account", REPLACE, unchecked(ACCOUNT_C), &ask),
        ("a removal", REMOVE, removal(ACCOUNT_A), &ask),
        ("skipped after", REPLACE, checked.clone(), &ask),
        ("checked after", REPLACE, ask.clone(), &checked),
    ] {
        let (_, token) = app.ask(&mut me, path, &first).await;
        let r = app.post(&me, REPLACE, &second(then, &token)).await;
        assert_eq!(r.status, 403, "{what}: {}", r.body);
        assert_eq!(json_of(&r.body)["code"], "confirm-token-invalid", "{what}");
    }

    // The id and the yes; the token is used up all the same.
    for wrong in [
        json!({ "typedId": null }),
        json!({ "typedId": "anthropic" }),
        json!({ "typedId": "Anthropic-Canary" }),
        json!({ "yes": null }),
        json!({ "yes": false }),
    ] {
        let (_, token) = app.ask(&mut me, REPLACE, &ask).await;
        let whole = second(&ask, &token);
        let r = app
            .post(&me, REPLACE, &with(whole.clone(), wrong.clone()))
            .await;
        assert_eq!(r.status, 400, "{wrong}: {}", r.body);
        assert_free_of("the refusal", &r.body, &KEYS);
        let r = app.post(&me, REPLACE, &whole).await;
        assert_eq!(r.status, 403, "{wrong}, then all of it: {}", r.body);
    }

    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
    assert!(wire.transport.hops().is_empty(), "nothing was sent");
    assert_eq!(state(&env), before, "nothing was written");
    assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A));

    // Its own, once.
    let (_, token) = app.ask(&mut me, REPLACE, &ask).await;
    let whole = second(&ask, &token);
    let r = app.post(&me, REPLACE, &whole).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let did = json_of(&r.body);
    let words = did["words"].as_str().unwrap();
    let kept = "the new key is in this Mac's Keychain, and no older one is left there";
    assert!(words.contains(kept), "{words}");
    assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A2));
    let after = state(&env);
    assert_eq!(app.post(&me, REPLACE, &whole).await.status, 403, "used");
    assert_eq!(state(&env), after);
}

/// CLI_TOKEN: refused before anything is planned, and no token reaches a
/// browser for it.
#[tokio::test]
async fn the_cli_token_never_replaces_a_key() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    add_anthropic(&env, &keychain, &wire).await;
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let before = state(&env);
    let ask = replacement(ACCOUNT_A);
    for body in [ask.clone(), second(&ask, "t")] {
        let r = app.cli(REPLACE, &body).await;
        assert_eq!(r.status, 403, "{}", r.body);
        assert_eq!(json_of(&r.body)["code"], "ui-class-only");
    }
    let sent = app.token(&mut me, Duration::from_millis(300)).await;
    assert!(sent.is_none());
    assert_eq!(state(&env), before);
    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
    assert!(wire.transport.hops().is_empty(), "nothing was sent");
}

/// CHANGED: the file (another Account was added) or the record (the key was
/// replaced elsewhere) is not what the person was shown.
#[tokio::test]
async fn a_change_between_the_calls_stops_it() {
    for the_file in [true, false] {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire();
        add_anthropic(&env, &keychain, &wire).await;
        let app = serve(&env, &keychain, &wire, None).await;
        let mut me = app.browser().await;
        let ask = replacement(ACCOUNT_A);
        let (_, token) = app.ask(&mut me, REPLACE, &ask).await;
        let holds = if the_file {
            add_compat(&env, &keychain, &wire).await;
            KEY_A
        } else {
            replaced_elsewhere(&env, &keychain, &wire).await;
            KEY_A3
        };
        let before = state(&env);

        let r = app.post(&me, REPLACE, &second(&ask, &token)).await;

        assert!([403, 409].contains(&r.status), "{the_file}: {}", r.body);
        assert_eq!(state(&env), before, "{the_file}: nothing written");
        assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
        assert!(wire.transport.hops().is_empty(), "{the_file}: not sent");
        assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(holds));
    }
}

/// CHANGED, while the provider is asked: no lock is held meanwhile, so the
/// other change goes through, and what was read is read again under the lock.
#[tokio::test]
async fn a_change_while_the_key_is_checked_stops_it() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    add_anthropic(&env, &keychain, &wire).await;
    wire.transport
        .on(ANTHROPIC_MODELS, Reply::ok(r#"{"data":[]}"#));
    let answer = wire.transport.hold(ANTHROPIC_MODELS);
    let asked = wire.transport.arrival(ANTHROPIC_MODELS);
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let ask = replacement(ACCOUNT_A);
    let (_, token) = app.ask(&mut me, REPLACE, &ask).await;
    let whole = second(&ask, &token);

    let meanwhile = async {
        // Story 5.45 (DR-537, same wait as its sibling below): the request
        // is the event; 120 s is only the last resort.
        tokio::time::timeout(Duration::from_secs(120), asked.notified())
            .await
            .expect("the provider is asked about the key");
        assert!(!away(&wire).is_empty(), "the request is on the wire");
        replaced_elsewhere(&env, &keychain, &wire).await;
        let changed = state(&env);
        answer.notify_one();
        changed
    };
    let (r, before) = tokio::join!(app.post(&me, REPLACE, &whole), meanwhile);

    assert!([403, 409].contains(&r.status), "{}", r.body);
    assert_free_of("the refusal", &r.body, &KEYS);
    assert_eq!(state(&env), before, "nothing written after it");
    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
    assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A3));
}

/// CUT_SHORT: the Keychain refuses the delete, or the set. No key is used
/// until it is finished, from the same button; the words name the card and
/// the command.
#[tokio::test]
async fn a_replacement_cut_short_is_finished_from_the_same_button() {
    for delete in [true, false] {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire().answering();
        add_anthropic(&env, &keychain, &wire).await;
        let file = env.user_text();
        let app = serve(&env, &keychain, &wire, None).await;
        let mut me = app.browser().await;
        let refuse = if delete {
            &app.store.refuse_delete
        } else {
            &app.store.refuse_set
        };
        refuse.store(true, Ordering::SeqCst);
        let ask = unchecked(ACCOUNT_A);

        let r = app
            .confirm(&mut me, REPLACE, &ask, new_key(ACCOUNT_A, KEY_A2))
            .await;

        assert_eq!(r.status, 500, "{delete}: {}", r.body);
        assert_free_of("the refusal", &r.body, &KEYS);
        let failed = json_of(&r.body);
        assert_eq!(failed["code"], "account-failed");
        let words = failed["message"].as_str().unwrap();
        for part in ["Keychain", "Account card", FINISH] {
            assert!(words.contains(part), "{delete}: {part}: {words}");
        }
        refuse.store(false, Ordering::SeqCst);

        // No key is read or sent for it.
        let kit = Kit::piped(&keychain);
        let ran = kit.run(&env, &wire, &["test", ACCOUNT_A]).await;
        assert_eq!(ran.code, 1, "{delete}: {}", ran.all());
        assert_eq!(kit.store.count("get"), 0, "{delete}: no key is read");
        assert!(away(&wire).is_empty(), "{delete}: nothing is sent");

        let card = app.card_of(&me, ACCOUNT_A).await;
        assert_eq!(card["action"], REPLACE_ACTION, "{delete}: {card}");
        assert_ne!(card["state"], "ready", "{delete}: {card}");
        assert_eq!(card["key"], Value::Null, "{delete}: {card}");
        let words = card["words"].as_str().unwrap_or_default();
        assert!(words.contains(FINISH), "{delete}: {card}");

        let r = app
            .confirm(&mut me, REPLACE, &ask, new_key(ACCOUNT_A, KEY_A3))
            .await;
        assert_eq!(r.status, 200, "{delete}: {}", r.body);
        assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A3));
        assert_eq!(env.user_text(), file, "{delete}: the file is as it was");
        let card = app.card_of(&me, ACCOUNT_A).await;
        assert_eq!(card["state"], "ready", "{delete}: {card}");
        assert_eq!(card["action"], REPLACE_ACTION, "{delete}: {card}");
    }
}

/// Writes `edit` of the Account `id` to the Accounts file as the app does,
/// but with no record of the Account's destination.
fn write_unrecorded(env: &Env, id: &str, edit: impl FnOnce(&AccountsFile) -> ConfigEdit) {
    write(env, id, Vec::new(), None, edit).unwrap();
}

/// Writes `edit` with `notes` about `id`, stopped at `point` as by a crash.
fn write(
    env: &Env,
    id: &str,
    notes: Vec<AuditNote>,
    point: Option<FailPoint>,
    edit: impl FnOnce(&AccountsFile) -> ConfigEdit,
) -> Result<(), WriteError> {
    let store = UserStore::locked(&env.places.user, Duration::from_secs(10)).unwrap();
    let writer =
        am_config::ConfigWriter::for_user_accounts(env.places.user.dir(), Arc::new(store)).unwrap();
    let now = am_config::accounts_file(env.places.user.dir());
    let owner = Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    };
    writer.fail_at(point);
    writer
        .apply_with_audit_confirmed(
            owner,
            edit(&now),
            now.sha256.as_deref().unwrap(),
            notes,
            &WideningConsent::typed_account_ids([id.to_string()]),
        )
        .map(|_| ())
}

fn keyed_a(now: &AccountsFile) -> ConfigEdit {
    am_config::add_account_edit(now, ACCOUNT_A, "anthropic", None, None, KeyState::Stored)
}

/// `ACCOUNT_A` put in the file as `accounts migrate` lists an Account it
/// could not confirm, stopped at `point`.
fn listed(env: &Env, point: Option<FailPoint>) -> Result<(), WriteError> {
    let args = [
        ("kind", "account_listed"),
        ("file", "accounts.yaml"),
        ("account", ACCOUNT_A),
        ("provider", "anthropic"),
        ("scheme", "https"),
        ("host", "api.anthropic.com"),
        ("port", "443"),
        ("references", ""),
        ("confirmation", "none"),
    ];
    let note = AuditNote {
        action: "config.widened".into(),
        target: ACCOUNT_A.into(),
        args: args.map(|(k, v)| (k.into(), v.into())).into(),
    };
    write(env, ACCOUNT_A, vec![note], point, keyed_a)
}

/// `ACCOUNT_A` leaves the file, its confirmation still standing (a hand edit
/// taken in), and `accounts migrate` lists it again and crashes before that
/// is recorded. The file has the bytes it had.
fn left_and_listed_by_a_crash(env: &Env) {
    let file = env.user_text();
    write_unrecorded(env, ACCOUNT_A, |now| {
        am_config::remove_account_edit(now, ACCOUNT_A).unwrap()
    });
    assert_ne!(env.user_text(), file);
    listed(env, Some(FailPoint::AfterRename)).unwrap_err();
    assert_eq!(env.user_text(), file);
}

/// A first confirmation of `ACCOUNT_A` in a terminal, the Keychain refusing
/// the new key: what it had is ended, at the destination of the file.
async fn change_cut_short(env: &Env, keychain: &Arc<FakeSecretStore>, wire: &Wire, args: &[&str]) {
    let kit = Kit::typing(keychain, &[ACCOUNT_A, "yes", KEY_A3]);
    kit.store.refuse_set.store(true, Ordering::SeqCst);
    let args = [&["change", ACCOUNT_A], args].concat();
    let ran = kit.run(env, wire, &args).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.all().contains("could not be stored"), "{}", ran.all());
}

/// UNCONFIRMED, each way an Account of the file comes to have no live
/// confirmation here: refused at the first call, with no token and no effect.
#[tokio::test]
async fn no_account_without_a_live_confirmation_gets_a_new_key() {
    for case in [
        "listed unconfirmed",
        "a change cut short",
        "a write cut short",
    ] {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire();
        add_compat(&env, &keychain, &wire).await;
        let says = match case {
            "listed unconfirmed" => {
                listed(&env, None).unwrap();
                "has no confirmation on this Mac"
            }
            "a change cut short" => {
                write_unrecorded(&env, ACCOUNT_A, keyed_a);
                change_cut_short(&env, &keychain, &wire, &[]).await;
                "has no confirmation on this Mac"
            }
            _ => {
                add_anthropic(&env, &keychain, &wire).await;
                left_and_listed_by_a_crash(&env);
                "was interrupted"
            }
        };
        let app = serve(&env, &keychain, &wire, None).await;
        let mut me = app.browser().await;
        let (before, held) = (state(&env), stored(&keychain, ACCOUNT_A));

        let r = app.post(&me, REPLACE, &replacement(ACCOUNT_A)).await;

        assert_eq!(r.status, 400, "{case}: {}", r.body);
        let refused = json_of(&r.body);
        assert_eq!(refused["code"], "account-invalid", "{case}");
        let words = refused["message"].as_str().unwrap();
        assert!(words.contains(says), "{case}: {words}");
        assert!(words.contains(CONFIRM_ACTION), "{case}: {words}");
        let sent = app.token(&mut me, Duration::from_millis(300)).await;
        assert!(sent.is_none(), "{case}: no token for it");
        assert_eq!(state(&env), before, "{case}: nothing written");
        assert!(app.store.calls().is_empty(), "{case}: no Keychain call");
        assert!(wire.transport.hops().is_empty(), "{case}: nothing sent");
        assert_eq!(stored(&keychain, ACCOUNT_A), held, "{case}");
        // Last: the page reads the masked key of the other, confirmed Account.
        let card = app.card_of(&me, ACCOUNT_A).await;
        if case == "a write cut short" {
            // Until the write is settled its record is live, so Confirm…
            // would be refused and is not offered (story 5.5b, round 1).
            let confirm = json!({ "id": ACCOUNT_A, "noKey": false });
            let r = app.post(&me, CHANGE, &confirm).await;
            assert_eq!(r.status, 400, "{case}: {}", r.body);
            assert!(r.body.contains("already confirmed"), "{case}: {}", r.body);
            assert_eq!(card["state"], "unknown", "{case}: {card}");
            assert_eq!(card["action"], REPLACE_ACTION, "{case}: {card}");
            assert_eq!(card["canChange"], true, "{case}: {card}");
            continue;
        }
        assert_eq!(card["state"], "not-confirmed", "{case}: {card}");
        assert_eq!(card["action"], CONFIRM_ACTION, "{case}: {card}");
    }
}

/// CUT_SHORT, of a first confirmation begun in a terminal with `--new-key`
/// (owner, 2026-12-26): the card and the sentence say plainly that it is
/// finished here, and for where, also when the card's own try was cut short
/// too. Nothing finishes it but the confirmed second call.
#[tokio::test]
async fn a_confirmation_begun_in_the_terminal_is_finished_only_in_plain_words() {
    let says = "Finish the confirmation you started in the terminal for anthropic-canary → https://api.anthropic.com.";
    for case in ["never confirmed", "listed unconfirmed", "tried twice"] {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire();
        add_compat(&env, &keychain, &wire).await;
        if case == "listed unconfirmed" {
            listed(&env, None).unwrap();
        } else {
            write_unrecorded(&env, ACCOUNT_A, keyed_a);
        }
        change_cut_short(&env, &keychain, &wire, &["--new-key"]).await;
        let app = serve(&env, &keychain, &wire, None).await;
        let mut me = app.browser().await;
        let ask = unchecked(ACCOUNT_A);
        if case == "tried twice" {
            app.store.refuse_set.store(true, Ordering::SeqCst);
            let r = app
                .confirm(&mut me, REPLACE, &ask, new_key(ACCOUNT_A, KEY_A2))
                .await;
            assert_eq!(r.status, 500, "{case}: {}", r.body);
            app.store.refuse_set.store(false, Ordering::SeqCst);
        }
        let before = state(&env);
        app.store.clear();

        let card = app.card_of(&me, ACCOUNT_A).await;
        let words = card["words"].as_str().unwrap_or_default();
        assert!(words.starts_with(says), "{case}: {card}");
        assert_eq!(card["action"], REPLACE_ACTION, "{case}: {card}");
        let (first, token) = app.ask(&mut me, REPLACE, &ask).await;
        let asked = json_of(&first.body);
        let sentence = asked["sentence"].as_str().unwrap();
        assert!(sentence.starts_with(says), "{case}: {sentence}");
        let no_yes = with(second(&ask, &token), json!({ "yes": null }));
        let r = app.post(&me, REPLACE, &no_yes).await;
        assert_eq!(r.status, 400, "{case}: {}", r.body);
        assert_eq!(state(&env), before, "{case}: nothing finished yet");
        assert!(away(&wire).is_empty(), "{case}: no request");
        // The list reads the other Account's key for its own card.
        let calls = app.store.calls();
        assert!(!calls.iter().any(|c| c.ends_with(ACCOUNT_A)), "{calls:?}");

        let r = app
            .confirm(&mut me, REPLACE, &ask, new_key(ACCOUNT_A, KEY_A2))
            .await;
        assert_eq!(r.status, 200, "{case}: {}", r.body);
        let card = app.card_of(&me, ACCOUNT_A).await;
        assert_eq!(card["state"], "ready", "{case}: {card}");
    }
}

/// CUT_SHORT, in its last step: the record of the new key is not settled. It
/// is finished from the same button, whose first call still writes nothing;
/// another Account's button waits until it is settled.
#[tokio::test]
async fn a_replacement_cut_short_in_its_last_step_is_finished_from_its_button() {
    for point in [FailPoint::BeforeRename, FailPoint::AfterRename] {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire();
        add_compat(&env, &keychain, &wire).await;
        add_anthropic(&env, &keychain, &wire).await;
        let app = serve(&env, &keychain, &wire, None).await;
        let mut me = app.browser().await;
        let ask = unchecked(ACCOUNT_A);
        let dir = env.places.user.dir();
        am_app::runtime::testing::fail_writer_at(dir, Some(point));
        let r = app
            .confirm(&mut me, REPLACE, &ask, new_key(ACCOUNT_A, KEY_A2))
            .await;
        am_app::runtime::testing::fail_writer_at(dir, None);
        assert_eq!(r.status, 500, "{point:?}: {}", r.body);
        let card = app.card_of(&me, ACCOUNT_A).await;
        assert_eq!(card["action"], REPLACE_ACTION, "{point:?}: {card}");
        let words = card["words"].as_str().unwrap_or_default();
        assert!(words.contains("did not finish"), "{point:?}: {card}");
        // It had its confirmation: none was begun in a terminal.
        assert!(!words.contains("you started"), "{point:?}: {card}");
        let before = state(&env);
        app.store.clear();

        let r = app.post(&me, REPLACE, &replacement(ACCOUNT_C)).await;
        assert_eq!(r.status, 400, "{point:?}: {}", r.body);
        assert!(r.body.contains("was interrupted"), "{point:?}: {}", r.body);

        let (first, token) = app.ask(&mut me, REPLACE, &ask).await;
        let sentence = json_of(&first.body)["sentence"].to_string();
        let says = "An earlier replacement of it did not finish; this finishes it.";
        assert!(sentence.contains(says), "{point:?}: {sentence}");
        assert_eq!(state(&env), before, "{point:?}: nothing written yet");
        assert!(app.store.calls().is_empty(), "{point:?}: no Keychain call");

        let whole = with(second(&ask, &token), json!({ "key": KEY_A3 }));
        let r = app.post(&me, REPLACE, &whole).await;
        assert_eq!(r.status, 200, "{point:?}: {}", r.body);
        assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A3));
        let card = app.card_of(&me, ACCOUNT_A).await;
        assert_eq!(card["state"], "ready", "{point:?}: {card}");
        app.ask(&mut me, REPLACE, &replacement(ACCOUNT_C)).await;
    }
}

/// UNCONFIRMED, after the token was sent: the second call does nothing.
#[tokio::test]
async fn a_confirmation_lost_after_the_token_stops_the_replacement() {
    for case in ["a change cut short", "a write cut short"] {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire();
        add_compat(&env, &keychain, &wire).await;
        add_anthropic(&env, &keychain, &wire).await;
        let app = serve(&env, &keychain, &wire, None).await;
        let mut me = app.browser().await;
        let ask = replacement(ACCOUNT_A);
        let (_, token) = app.ask(&mut me, REPLACE, &ask).await;
        if case == "a change cut short" {
            let args = [
                "--provider",
                "openai-compatible",
                "--base-url",
                COMPAT_URL_2,
            ];
            change_cut_short(&env, &keychain, &wire, &args).await;
        } else {
            left_and_listed_by_a_crash(&env);
        }
        let (before, held) = (state(&env), stored(&keychain, ACCOUNT_A));

        let r = app.post(&me, REPLACE, &second(&ask, &token)).await;

        assert!([403, 409].contains(&r.status), "{case}: {}", r.body);
        assert_free_of("the refusal", &r.body, &KEYS);
        assert_eq!(state(&env), before, "{case}: nothing written");
        assert!(app.store.calls().is_empty(), "{case}: no Keychain call");
        assert!(wire.transport.hops().is_empty(), "{case}: nothing sent");
        assert_eq!(stored(&keychain, ACCOUNT_A), held, "{case}");
    }
}

/// UNCONFIRMED, while the provider is asked: the confirmation (or the
/// replacement cut short that this one finishes) is gone once the lock has
/// settled the interrupted write, so the key is not stored and the Account
/// not confirmed. Only that write's own record is added.
#[tokio::test]
async fn a_confirmation_lost_while_the_key_is_checked_stops_the_replacement() {
    for finishing in [true, false] {
        let env = rule12::env();
        let keychain = FakeSecretStore::new();
        let wire = wire();
        add_compat(&env, &keychain, &wire).await;
        add_anthropic(&env, &keychain, &wire).await;
        if finishing {
            change_cut_short(&env, &keychain, &wire, &["--new-key"]).await;
        }
        wire.transport
            .on(ANTHROPIC_MODELS, Reply::ok(r#"{"data":[]}"#));
        let answer = wire.transport.hold(ANTHROPIC_MODELS);
        let asked = wire.transport.arrival(ANTHROPIC_MODELS);
        let app = serve(&env, &keychain, &wire, None).await;
        let mut me = app.browser().await;
        let ask = replacement(ACCOUNT_A);
        let (_, token) = app.ask(&mut me, REPLACE, &ask).await;
        let whole = second(&ask, &token);
        let held = stored(&keychain, ACCOUNT_A);
        let records = |kind: &str| env.user_audit().matches(kind).count();
        let kinds = ["account_added", "account_removed", "account_key_set"];
        let before = kinds.map(records);

        let meanwhile = async {
            // Story 5.45 (DR-537): the request itself is the event waited
            // for, however long a busy machine takes to send it; the bound
            // is only the last resort of a request that never comes.
            tokio::time::timeout(Duration::from_secs(120), asked.notified())
                .await
                .expect("the provider is asked about the key");
            assert!(!away(&wire).is_empty(), "the request is on the wire");
            left_and_listed_by_a_crash(&env);
            answer.notify_one();
        };
        let (r, ()) = tokio::join!(app.post(&me, REPLACE, &whole), meanwhile);

        assert_eq!(r.status, 409, "{finishing}: {}", r.body);
        assert_free_of("the refusal", &r.body, &KEYS);
        let words = json_of(&r.body)["message"].to_string();
        let says = "has no confirmation on this Mac";
        assert!(words.contains(says), "{finishing}: {words}");
        assert_eq!(kinds.map(records), before, "{finishing}: no record");
        assert_eq!(records("account_listed"), 1, "{finishing}: settled");
        assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
        assert_eq!(stored(&keychain, ACCOUNT_A), held, "{finishing}");
    }
}

/// UNCONFIRMED (owner, 2026-12-25): a keyed Account of the file that was
/// never confirmed on this Mac. Replacing its key never confirms it: it is
/// refused before a token is sent.
#[tokio::test]
async fn an_account_never_confirmed_here_is_not_confirmed_by_a_new_key() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    add_compat(&env, &keychain, &wire).await;
    write_unrecorded(&env, ACCOUNT_A, keyed_a);
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let card = app.card_of(&me, ACCOUNT_A).await;
    assert_eq!(card["state"], "not-confirmed", "{card}");
    assert_eq!(card["action"], CONFIRM_ACTION, "{card}");
    let before = state(&env);
    app.store.clear();

    for ask in [replacement(ACCOUNT_A), unchecked(ACCOUNT_A)] {
        let r = app.post(&me, REPLACE, &ask).await;
        assert_eq!(r.status, 400, "{}", r.body);
        let refused = json_of(&r.body);
        assert_eq!(refused["code"], "account-invalid");
        let words = refused["message"].as_str().unwrap();
        for part in [
            "has no confirmation on this Mac",
            "never confirms an Account",
            CONFIRM_ACTION,
            "The Account was not changed and no key was read or stored",
        ] {
            assert!(words.contains(part), "{part}: {words}");
        }
        let r = app.post(&me, REPLACE, &second(&ask, "made-up")).await;
        assert_eq!(r.status, 403, "{}", r.body);
        assert_free_of("the refusal", &r.body, &KEYS);
    }
    let sent = app.token(&mut me, Duration::from_millis(300)).await;
    assert!(sent.is_none(), "no token for it");

    assert_eq!(state(&env), before, "nothing was written");
    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
    assert!(away(&wire).is_empty(), "nothing was sent");
    assert_eq!(stored(&keychain, ACCOUNT_A), None);
    let card = app.card_of(&me, ACCOUNT_A).await;
    assert_ne!(card["state"], "ready", "{card}");
}

/// MOVED: the file sends the Account elsewhere than its record says. A new
/// key never confirms that: it is refused before a token is sent.
#[tokio::test]
async fn a_moved_destination_is_never_confirmed_by_a_new_key() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    add_compat(&env, &keychain, &wire).await;
    write_unrecorded(&env, ACCOUNT_C, |now| {
        let (provider, url) = ("openai-compatible", Some(COMPAT_URL_2));
        am_config::change_account_edit(now, ACCOUNT_C, provider, url, KeyState::Stored).unwrap()
    });
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let before = state(&env);

    let r = app.post(&me, REPLACE, &replacement(ACCOUNT_C)).await;

    assert_eq!(r.status, 400, "{}", r.body);
    let refused = json_of(&r.body);
    assert_eq!(refused["code"], "account-invalid");
    let words = refused["message"].as_str().unwrap();
    for part in ["models.example", "models2.example", CONFIRM_ACTION] {
        assert!(words.contains(part), "{part}: {words}");
    }
    let sent = app.token(&mut me, Duration::from_millis(300)).await;
    assert!(sent.is_none(), "no token for it");
    assert_eq!(state(&env), before);
    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
    assert_eq!(stored(&keychain, ACCOUNT_C).as_deref(), Some(KEY_C));
}

/// The Accounts of the button tests: one keyed Account of each provider that
/// has a key, a keyed and a keyless server on this Mac, and an Ollama one.
async fn every_kind(env: &Env, keychain: &Arc<FakeSecretStore>, wire: &Wire) {
    add_anthropic(env, keychain, wire).await;
    add_compat(env, keychain, wire).await;
    let openai = "sk-c25canaryO-0123456789abcdef0123";
    let args = ["add", "cloud-two", "--provider", "openai"];
    cli(env, keychain, wire, &args, &["cloud-two", openai]).await;
    let here = "http://127.0.0.1:8080/v1";
    let args = [
        "add",
        "llama",
        "--provider",
        "openai-compatible",
        "--base-url",
        here,
    ];
    cli(env, keychain, wire, &args, &["llama", KEY_C]).await;
    let args = [
        "add",
        "bare",
        "--provider",
        "openai-compatible",
        "--base-url",
        "http://127.0.0.1:8081/v1",
        "--no-key",
    ];
    cli(env, keychain, wire, &args, &["bare"]).await;
    let args = [
        "add",
        "olla",
        "--provider",
        "ollama",
        "--base-url",
        "http://127.0.0.1:11999",
    ];
    cli(env, keychain, wire, &args, &["olla"]).await;
}

/// NO_KEY: refused in the first call, with no token, for an Account that has
/// no key to replace and for an id this Mac does not know, not repeated.
#[tokio::test]
async fn an_account_with_no_key_has_none_to_replace() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    every_kind(&env, &keychain, &wire).await;
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;
    let before = state(&env);
    for (id, status, code) in [
        ("local-lmstudio", 400, "account-invalid"),
        ("local-ollama", 400, "account-invalid"),
        ("bare", 400, "account-invalid"),
        ("olla", 400, "account-invalid"),
        ("nobody", 404, "account-not-found"),
        (KEY_A2, 404, "account-not-found"),
    ] {
        let r = app.post(&me, REPLACE, &replacement(id)).await;
        assert_free_of("the refusal", &r.body, &KEYS);
        assert_eq!(r.status, status, "{code}: {}", r.body);
        assert_eq!(json_of(&r.body)["code"], code, "{}", r.body);
    }
    let sent = app.token(&mut me, Duration::from_millis(300)).await;
    assert!(sent.is_none(), "no token for any of them");
    assert_eq!(state(&env), before);
    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
}

/// Which cards carry the button: every keyed Account in the file, whatever
/// its state, and no other card.
#[tokio::test]
async fn every_keyed_account_in_the_file_has_the_button_and_no_other_card() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire();
    every_kind(&env, &keychain, &wire).await;
    let app = serve(&env, &keychain, &wire, None).await;
    let mut me = app.browser().await;

    for id in [ACCOUNT_A, ACCOUNT_C, "cloud-two", "llama"] {
        let card = app.card_of(&me, id).await;
        assert_eq!(card["state"], "ready", "{card}");
        assert_eq!(card["action"], REPLACE_ACTION, "{card}");
    }
    for id in ["bare", "olla", "local-lmstudio", "local-ollama"] {
        let card = app.card_of(&me, id).await;
        assert_ne!(card["action"], REPLACE_ACTION, "{card}");
    }

    // The Keychain cannot be read; its key is missing.
    app.store.refuse_get.store(true, Ordering::SeqCst);
    let card = app.card_of(&me, ACCOUNT_A).await;
    assert_eq!(card["action"], REPLACE_ACTION, "unreadable: {card}");
    app.store.refuse_get.store(false, Ordering::SeqCst);
    am_domain::SecretStore::delete(keychain.as_ref(), "cloud-two").unwrap();
    let card = app.card_of(&me, "cloud-two").await;
    assert_eq!(card["state"], "key-missing", "{card}");
    assert_eq!(card["action"], REPLACE_ACTION, "{card}");

    // A removal that was cut short is finished, not replaced.
    app.store.refuse_delete.store(true, Ordering::SeqCst);
    let r = app
        .confirm(&mut me, REMOVE, &removal("llama"), typed("llama"))
        .await;
    assert_eq!(r.status, 500, "{}", r.body);
    app.store.refuse_delete.store(false, Ordering::SeqCst);
    let card = app.card_of(&me, "llama").await;
    assert_eq!(card["state"], "unfinished", "{card}");
    assert_eq!(card["action"], "Finish removing", "{card}");

    // The file edited by hand: what is left in it keeps the button though no
    // key is used for it; what is not in it has none.
    let only_one =
        am_config::new_accounts_file(ACCOUNT_A, "anthropic", None, None, KeyState::Stored).unwrap();
    std::fs::write(env.places.user.accounts_file(), only_one).unwrap();
    let card = app.card_of(&me, ACCOUNT_A).await;
    assert_ne!(card["state"], "ready", "{card}");
    assert_eq!(card["action"], REPLACE_ACTION, "{card}");
    let card = app.card_of(&me, ACCOUNT_C).await;
    assert_eq!(card["state"], "not-in-file", "{card}");
    assert_eq!(card["action"], Value::Null, "{card}");
    assert!(COMPAT_URL.contains(card["host"].as_str().unwrap()));
}
