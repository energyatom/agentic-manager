//! Trust test (story 5.5a, AD-15): adding an Account widens what the app
//! may reach, so on the Account card it takes two calls and a single-use
//! token sent on the session's own socket, bound to the request, the
//! sentence and what was read. Through the real routes and the real desk:
//! without that token, with another session's, an expired, used or
//! mismatched one, or after the state changed, nothing is added, removed
//! or read from the Keychain. The Account's id is typed beside the token,
//! and the token is bound to whether the key is checked. The CLI token never
//! adds or removes. Each change is recorded as before. Written first.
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
use std::time::Duration;

use am_testkit::FakeSecretStore;
use card::*;
use rule12::{ACCOUNT_A, ACCOUNT_C, COMPAT_URL, COMPAT_URL_2, Env, KEY_A, KEY_C, stored, wire};
use serde_json::{Value, json};
use server::secs;

/// The Accounts file and the user audit: what a refused call must leave.
fn state(env: &Env) -> (Option<String>, String) {
    let audit = am_store::user::UserReader::open(&env.places.user)
        .map(|_| env.user_audit())
        .unwrap_or_default();
    (env.user_text(), audit)
}

fn key_a() -> Value {
    json!({ "key": KEY_A, "checkKey": false })
}

/// `anthropic-canary` added on the card.
async fn added(app: &Card, me: &mut Browser) {
    let r = app.confirm(me, ADD, &anthropic(ACCOUNT_A), key_a()).await;
    assert_eq!(r.status, 200, "{}", r.body);
}

/// The audit lines whose `kind` is `kind`.
fn notes(env: &Env, kind: &str) -> Vec<String> {
    env.user_audit()
        .lines()
        .filter(|l| l.contains(&format!("\"kind\":\"{kind}\"")))
        .map(str::to_string)
        .collect()
}

/// The two changes and their records.
#[tokio::test]
async fn an_add_is_recorded_as_widened_and_a_remove_as_narrowed() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let app = serve(&env, &keychain, &wire(), None).await;
    let mut me = app.browser().await;

    let (first, _) = app.ask(&mut me, ADD, &anthropic(ACCOUNT_A)).await;
    assert!(first.body.contains("api.anthropic.com"), "{}", first.body);
    assert!(!state(&env).0.unwrap_or_default().contains(ACCOUNT_A));
    added(&app, &mut me).await;
    let widened = notes(&env, "account_added");
    assert_eq!(widened.len(), 1, "{widened:?}");
    assert!(widened[0].contains("config.widened"), "{}", widened[0]);
    assert!(widened[0].contains(r#""confirmation":"typed_id""#));

    let (first, _) = app.ask(&mut me, REMOVE, &removal(ACCOUNT_A)).await;
    assert!(
        first
            .body
            .contains("The key will be deleted from this Mac's Keychain"),
        "{}",
        first.body
    );
    let r = app
        .confirm(&mut me, REMOVE, &removal(ACCOUNT_A), typed(ACCOUNT_A))
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let narrowed = notes(&env, "account_removed");
    let finished: Vec<&String> = narrowed
        .iter()
        .filter(|l| l.contains(r#""reason":"removed""#))
        .collect();
    assert_eq!(finished.len(), 1, "{narrowed:?}");
    assert!(finished[0].contains("config.narrowed"), "{}", finished[0]);
    assert!(stored(&keychain, ACCOUNT_A).is_none());
}

/// Every wrong token: nothing is written, no key stored.
#[tokio::test]
async fn no_add_without_its_own_fresh_token() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let app = serve(&env, &keychain, &wire(), None).await;
    let mut me = app.browser().await;
    let mut other = app.browser().await;
    let before = state(&env);
    let ask = with(anthropic(ACCOUNT_A), json!({ "checkKey": false }));
    let send = |token: &str| {
        with(
            with(ask.clone(), key_a()),
            json!({ "confirmToken": token, "typedId": ACCOUNT_A }),
        )
    };

    // Never issued; another session's; expired; for another request.
    let r = app.post(&me, ADD, &send("made-up")).await;
    assert_eq!(r.status, 403, "{}", r.body);
    let (_, token) = app.ask(&mut other, ADD, &ask).await;
    let r = app.post(&me, ADD, &send(&token)).await;
    assert_eq!(r.status, 403, "another session's: {}", r.body);
    let (_, token) = app.ask(&mut me, ADD, &ask).await;
    app.clock.advance(secs(121));
    let r = app.post(&me, ADD, &send(&token)).await;
    assert_eq!(r.status, 403, "expired: {}", r.body);
    let unchecked = |url: &str| with(compatible(ACCOUNT_C, url), json!({ "checkKey": false }));
    let (_, token) = app.ask(&mut me, ADD, &unchecked(COMPAT_URL)).await;
    let elsewhere = with(
        unchecked(COMPAT_URL_2),
        json!({ "key": KEY_C, "typedId": ACCOUNT_C, "confirmToken": token }),
    );
    let r = app.post(&me, ADD, &elsewhere).await;
    assert_eq!(r.status, 403, "another endpoint: {}", r.body);

    // For a checked key, sent with the check skipped; and without the id.
    let (_, token) = app.ask(&mut me, ADD, &anthropic(ACCOUNT_A)).await;
    let r = app.post(&me, ADD, &send(&token)).await;
    assert_eq!(r.status, 403, "the check skipped after: {}", r.body);
    for typed in [json!(null), json!("anthropic")] {
        let (_, token) = app.ask(&mut me, ADD, &ask).await;
        let r = app
            .post(&me, ADD, &with(send(&token), json!({ "typedId": typed })))
            .await;
        assert_eq!(r.status, 400, "{typed}: {}", r.body);
    }

    assert_eq!(state(&env), before);
    assert_eq!(app.store.count("set") + app.store.count("get"), 0);

    // Its own, once.
    let (_, token) = app.ask(&mut me, ADD, &ask).await;
    assert_eq!(app.post(&me, ADD, &send(&token)).await.status, 200);
    let after = state(&env);
    assert_eq!(app.post(&me, ADD, &send(&token)).await.status, 403);
    assert_eq!(state(&env), after);
}

/// A removal without the id, the yes or the token touches no Keychain
/// entry, nor does one whose choice about the key was changed after.
#[tokio::test]
async fn no_removal_without_the_id_the_yes_and_the_token() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let app = serve(&env, &keychain, &wire(), None).await;
    let mut me = app.browser().await;
    added(&app, &mut me).await;
    let before = state(&env);
    app.store.clear();

    for more in [
        json!({}),
        json!({ "typedId": ACCOUNT_A }),
        json!({ "yes": true }),
        json!({ "typedId": "anthropic", "yes": true }),
        json!({ "typedId": ACCOUNT_A, "yes": false }),
        json!({ "typedId": ACCOUNT_A, "yes": true, "keepKey": true }),
    ] {
        let r = app
            .confirm(&mut me, REMOVE, &removal(ACCOUNT_A), more.clone())
            .await;
        assert!([400, 403].contains(&r.status), "{more}: {}", r.body);
    }
    let r = app
        .post(&me, REMOVE, &with(removal(ACCOUNT_A), typed(ACCOUNT_A)))
        .await;
    assert_ne!(r.status, 200, "no token: {}", r.body);

    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
    assert_eq!(state(&env), before);
    assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A));
}

/// The Accounts file changed between the calls (another window added one):
/// what the person confirmed is not what is there, so nothing is done.
#[tokio::test]
async fn a_change_between_the_calls_stops_both() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let app = serve(&env, &keychain, &wire(), None).await;
    let mut me = app.browser().await;
    let mut other = app.browser().await;

    let ask = with(
        compatible(ACCOUNT_C, COMPAT_URL),
        json!({ "checkKey": false }),
    );
    let (_, token) = app.ask(&mut me, ADD, &ask).await;
    added(&app, &mut other).await;
    let before = state(&env);
    let late = with(
        ask,
        json!({ "key": KEY_C, "typedId": ACCOUNT_C, "confirmToken": token }),
    );
    let r = app.post(&me, ADD, &late).await;
    assert!([403, 409].contains(&r.status), "{}", r.body);
    assert_eq!(state(&env), before);
    assert!(stored(&keychain, ACCOUNT_C).is_none());
    assert_eq!(app.post(&me, ADD, &late).await.status, 403, "used up");

    let (_, token) = app.ask(&mut me, REMOVE, &removal(ACCOUNT_A)).await;
    let r = app
        .confirm(
            &mut other,
            ADD,
            &compatible(ACCOUNT_C, COMPAT_URL),
            json!({ "key": KEY_C, "checkKey": false }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let before = state(&env);
    app.store.clear();
    let late = with(
        with(removal(ACCOUNT_A), typed(ACCOUNT_A)),
        json!({ "confirmToken": token }),
    );
    let r = app.post(&me, REMOVE, &late).await;
    assert!([403, 409].contains(&r.status), "{}", r.body);
    assert_eq!(state(&env), before);
    assert_eq!(app.store.count("delete"), 0);
    assert_eq!(stored(&keychain, ACCOUNT_A).as_deref(), Some(KEY_A));
}

/// Story 5.5b: a change of destination widens, so it takes its own fresh
/// token too: another session's, an expired, a used one or one for another
/// address changes nothing, and neither does a change without the id and a
/// yes. Done, it is recorded as widened.
#[tokio::test]
async fn no_change_without_its_own_fresh_token() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let app = serve(&env, &keychain, &wire(), None).await;
    let mut me = app.browser().await;
    let mut other = app.browser().await;
    let key = json!({ "key": KEY_C, "checkKey": false });
    let r = app
        .confirm(&mut me, ADD, &compatible(ACCOUNT_C, COMPAT_URL), key)
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let before = state(&env);
    app.store.clear();
    let to = |url: &str| json!({ "id": ACCOUNT_C, "baseUrl": url, "noKey": false });
    let send = |url: &str, token: &str| {
        with(
            with(to(url), typed(ACCOUNT_C)),
            json!({ "confirmToken": token }),
        )
    };

    let r = app.post(&me, CHANGE, &send(COMPAT_URL_2, "made-up")).await;
    assert_eq!(r.status, 403, "{}", r.body);
    let (_, token) = app.ask(&mut other, CHANGE, &to(COMPAT_URL_2)).await;
    let r = app.post(&me, CHANGE, &send(COMPAT_URL_2, &token)).await;
    assert_eq!(r.status, 403, "another session's: {}", r.body);
    let (_, token) = app.ask(&mut me, CHANGE, &to(COMPAT_URL_2)).await;
    app.clock.advance(secs(121));
    let r = app.post(&me, CHANGE, &send(COMPAT_URL_2, &token)).await;
    assert_eq!(r.status, 403, "expired: {}", r.body);
    let (_, token) = app.ask(&mut me, CHANGE, &to(COMPAT_URL_2)).await;
    let elsewhere = send("https://models3.example/v1", &token);
    let r = app.post(&me, CHANGE, &elsewhere).await;
    assert_eq!(r.status, 403, "another address: {}", r.body);
    for typed in [json!({ "typedId": "compat" }), json!({ "yes": false })] {
        let (_, token) = app.ask(&mut me, CHANGE, &to(COMPAT_URL_2)).await;
        let r = app
            .post(&me, CHANGE, &with(send(COMPAT_URL_2, &token), typed))
            .await;
        assert_eq!(r.status, 400, "{}", r.body);
    }
    assert_eq!(state(&env), before);

    let (_, token) = app.ask(&mut me, CHANGE, &to(COMPAT_URL_2)).await;
    let r = app.post(&me, CHANGE, &send(COMPAT_URL_2, &token)).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let changed = notes(&env, "account_changed");
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert!(changed[0].contains("config.widened"), "{}", changed[0]);
    let after = state(&env);
    let r = app.post(&me, CHANGE, &send(COMPAT_URL_2, &token)).await;
    assert_eq!(r.status, 403, "used: {}", r.body);
    assert_eq!(state(&env), after);
    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
}

/// CLI_TOKEN: refused on both writes, before anything is planned, and no
/// token reaches a browser for it.
#[tokio::test]
async fn the_cli_token_never_adds_or_removes() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let app = serve(&env, &keychain, &wire(), None).await;
    let mut me = app.browser().await;
    added(&app, &mut me).await;
    let before = state(&env);
    app.store.clear();
    for (path, body) in [
        (ADD, compatible(ACCOUNT_C, COMPAT_URL)),
        (
            ADD,
            with(
                compatible(ACCOUNT_C, COMPAT_URL),
                json!({ "key": KEY_C, "confirmToken": "t" }),
            ),
        ),
        (REMOVE, removal(ACCOUNT_A)),
        (REMOVE, with(removal(ACCOUNT_A), typed(ACCOUNT_A))),
    ] {
        let r = app.cli(path, &body).await;
        assert_eq!(r.status, 403, "{path}: {}", r.body);
        assert!(r.body.contains("ui-class-only"), "{path}: {}", r.body);
    }
    assert!(
        app.token(&mut me, Duration::from_millis(300))
            .await
            .is_none()
    );
    assert_eq!(state(&env), before);
    assert!(app.store.calls().is_empty(), "{:?}", app.store.calls());
    assert!(Arc::ptr_eq(&app.store.inner, &keychain));
}
