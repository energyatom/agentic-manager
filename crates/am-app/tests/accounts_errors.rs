//! Story 4.49 (DR-424, DR-421): what `agentic accounts test` says when a
//! provider refuses. For an Anthropic and an OpenAI Account, a wrong key, a
//! model that does not exist (any more) and an Account with no credit each
//! have one plain sentence, holding nothing of the answer; every other
//! error is its status and the provider's own message, redacted, never raw
//! JSON. The bodies are shaped as each provider's published error page
//! gives them (read 2026-12-22). In process, on FakeEgress with canary
//! keys; no network, no Keychain. Written first.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::sync::Arc;

#[path = "support/account_desk.rs"]
mod account_desk;
use account_desk::accounts;
#[path = "support/key_names.rs"]
mod key_names;
use am_app::cli::AccountsContext;
use am_app::runtime::Places;
use am_domain::{AuditSink, EgressClient, EgressDirectory, SecretStore};
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeResponse, FakeSecretStore, FakeTerminal};
use key_names::{CANARIES, refuses_a_key};

const KEY_AN: &str = "sk-ant-api03-Q7zcanary-0123456789-w9Kx";
const KEY_OA: &str = "sk-proj-Q7zcanary-0123456789abcd-w9Kx";
const MODEL: &str = "example-model";

struct Env {
    _dir: tempfile::TempDir,
    places: Places,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env { _dir: dir, places }
}

async fn run(
    env: &Env,
    term: FakeTerminal,
    secrets: Arc<FakeSecretStore>,
    egress: Arc<FakeEgress>,
    args: &[&str],
) -> (i32, String) {
    let ctx = AccountsContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term),
        secrets: secrets as Arc<dyn SecretStore>,
        egress: Arc::new(move |_: Arc<dyn EgressDirectory>, _: Arc<dyn AuditSink>| {
            egress.clone() as Arc<dyn EgressClient>
        }),
    };
    let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = accounts(&argv, ctx, &mut out, &mut err).await;
    out.extend(err);
    (code, String::from_utf8(out).unwrap())
}

/// `accounts test <id>` for a new Account of `provider`, answered `answer`:
/// the one line it prints, after `agentic: `.
async fn said(provider: &str, answer: FakeResponse) -> String {
    let env = env();
    let (id, key, base) = match provider {
        "anthropic" => ("an", KEY_AN, None),
        "openai" => ("oa", KEY_OA, None),
        _ => ("co", KEY_OA, Some("https://models.example/v1")),
    };
    let mut args = vec!["add", id, "--provider", provider];
    if let Some(url) = base {
        args.extend(["--base-url", url]);
    }
    let term = FakeTerminal::new();
    term.line(id);
    term.line(key);
    let (code, text) = run(&env, term, FakeSecretStore::new(), FakeEgress::new(), &args).await;
    assert_eq!(code, 0, "{text}");
    let egress = FakeEgress::new();
    egress.respond("https://", answer);
    let (code, text) = run(
        &env,
        FakeTerminal::piped(),
        FakeSecretStore::with(id, key),
        egress,
        &["test", id, "--model", MODEL],
    )
    .await;
    assert_eq!(code, 1, "{text}");
    assert!(!text.contains("Q7z") && !text.contains("w9Kx"), "{text}");
    let line = text.strip_prefix("agentic: ").expect(&text);
    let line = line.strip_suffix('\n').expect(&text).to_string();
    assert!(!line.contains('\n'), "one line: {text}");
    line
}

fn anthropic(status: u16, kind: &str, message: &str) -> FakeResponse {
    FakeResponse::json(
        status,
        &format!(
            r#"{{"type":"error","error":{{"type":"{kind}","message":"{message}"}},"request_id":"req_011CSHoEeqs5C35K2UUqR7Fy"}}"#
        ),
    )
}

/// As OpenAI writes it: over several lines, `code` null or a word.
fn openai(status: u16, kind: &str, code: &str, message: &str) -> FakeResponse {
    let code = match code {
        "" => "null".to_string(),
        word => format!("\"{word}\""),
    };
    FakeResponse::json(
        status,
        &format!(
            "{{\n    \"error\": {{\n        \"message\": \"{message}\",\n        \"type\": \"{kind}\",\n        \"param\": null,\n        \"code\": {code}\n    }}\n}}\n"
        ),
    )
}

fn plain(line: &str) {
    assert!(!line.contains(['{', '}']), "no raw JSON: {line}");
    assert!(!line.contains("\\u{") && !line.contains("\\n"), "{line}");
}

#[tokio::test]
async fn a_wrong_key_has_one_plain_sentence() {
    let sentence = |provider: &str, id: &str| {
        format!(
            "{provider} refused the key of the Account '{id}' (HTTP 401): it is wrong, revoked or expired. Replace it with `agentic accounts change {id} --new-key`"
        )
    };
    let line = said(
        "anthropic",
        anthropic(
            401,
            "authentication_error",
            "invalid x-api-key sk-ant-api03-Q7z...w9Kx",
        ),
    )
    .await;
    assert_eq!(line, sentence("Anthropic", "an"));
    for mask in ["********************", "…", "\\u2026"] {
        let line = said(
            "openai",
            openai(
                401,
                "invalid_request_error",
                "invalid_api_key",
                &format!(
                    "Incorrect API key provided: sk-proj-Q7z{mask}w9Kx. You can find your API key at https://platform.openai.com/account/api-keys."
                ),
            ),
        )
        .await;
        assert_eq!(line, sentence("OpenAI", "oa"));
    }
}

#[tokio::test]
async fn a_model_that_does_not_exist_has_one_plain_sentence() {
    let sentence = |provider: &str, id: &str| {
        format!(
            "{provider} has no model '{MODEL}' for the Account '{id}' (HTTP 404): it does not exist any more, or this Account has no access to it. Name another model"
        )
    };
    let line = said(
        "anthropic",
        anthropic(404, "not_found_error", "model: example-model"),
    )
    .await;
    assert_eq!(line, sentence("Anthropic", "an"));
    let line = said(
        "openai",
        openai(
            404,
            "invalid_request_error",
            "model_not_found",
            "The model `example-model` does not exist or you do not have access to it.",
        ),
    )
    .await;
    assert_eq!(line, sentence("OpenAI", "oa"));
}

#[tokio::test]
async fn an_account_with_no_credit_has_one_plain_sentence() {
    let line = said(
        "anthropic",
        anthropic(
            402,
            "billing_error",
            "There is an issue with your billing or payment information.",
        ),
    )
    .await;
    assert_eq!(
        line,
        "the Account 'an' has no credit at Anthropic, or its billing needs attention (HTTP 402). Check the billing page at Anthropic, then run this again"
    );
    for code in ["insufficient_quota", "credit_balance_exhausted", ""] {
        let line = said(
            "openai",
            openai(
                429,
                "insufficient_quota",
                code,
                "You exceeded your current quota, please check your plan and billing details.",
            ),
        )
        .await;
        assert_eq!(
            line,
            "the Account 'oa' has no credit at OpenAI, or its billing needs attention (HTTP 429). Check the billing page at OpenAI, then run this again",
            "{code}"
        );
    }
}

/// An ordinary rate limit and a spend limit never say "no credit": they
/// say what the provider said.
#[tokio::test]
async fn an_ordinary_429_does_not_say_no_credit() {
    for (provider, answer) in [
        (
            "anthropic",
            anthropic(429, "rate_limit_error", "Slow down, please."),
        ),
        (
            "openai",
            openai(429, "requests", "rate_limit_exceeded", "Slow down, please."),
        ),
        (
            "openai",
            openai(
                429,
                "insufficient_quota",
                "project_spend_limit_exceeded",
                "Slow down, please.",
            ),
        ),
    ] {
        let line = said(provider, answer).await;
        plain(&line);
        assert!(line.contains("HTTP 429: Slow down, please."), "{line}");
        assert!(!line.contains("credit"), "{line}");
    }
}

/// Every other error: its status and the message, for any provider; a 404
/// that is not about the model, too. A compatible server's 401 is no
/// Anthropic or OpenAI sentence.
#[tokio::test]
async fn any_other_error_is_its_status_and_a_readable_message() {
    for (provider, answer, words) in [
        (
            "anthropic",
            anthropic(529, "overloaded_error", "Overloaded"),
            "HTTP 529: Overloaded",
        ),
        (
            "anthropic",
            anthropic(404, "not_found_error", "Not found"),
            "HTTP 404: Not found",
        ),
        (
            "openai",
            openai(404, "invalid_request_error", "", "Invalid URL"),
            "HTTP 404: Invalid URL",
        ),
        (
            "openai",
            openai(
                400,
                "invalid_request_error",
                "",
                "Bad key sk-proj-Q7z***w9Kx",
            ),
            "HTTP 400: Bad key [redacted]",
        ),
        (
            "openai-compatible",
            openai(401, "x", "invalid_api_key", "Wrong key sk-Q7z...w9Kx here"),
            "HTTP 401: Wrong key [redacted] here",
        ),
        // Escapes that hide the mask, and a whole key, from a reading of the
        // raw body: the message is redacted once it is read.
        (
            "openai-compatible",
            openai(
                400,
                "x",
                "",
                "Keys sk-Q7z\\u002a\\u002a\\u002aw9Kx, sk\\u002dant-Q7z0123456789-w9Kx",
            ),
            "HTTP 400: Keys [redacted], [redacted]",
        ),
        (
            "openai-compatible",
            FakeResponse::json(422, r#"{"detail":"No such field"}"#),
            "HTTP 422: No such field",
        ),
        (
            "openai-compatible",
            FakeResponse::json(500, r#"{"error":"It broke"}"#),
            "HTTP 500: It broke",
        ),
        (
            "openai-compatible",
            FakeResponse::json(500, r#"[{"error":{"message":"It broke"}}]"#),
            "HTTP 500: It broke",
        ),
        (
            "openai-compatible",
            FakeResponse::json(502, "upstream is away"),
            "HTTP 502: upstream is away",
        ),
        (
            "openai-compatible",
            FakeResponse::json(503, "<html><body>Down</body></html>"),
            "HTTP 503, with no readable message",
        ),
        (
            "openai-compatible",
            FakeResponse::json(503, r#"{"weird":{"shape":[1,2]}}"#),
            "HTTP 503, with no readable message",
        ),
        (
            "openai-compatible",
            FakeResponse::json(503, ""),
            "HTTP 503, with no readable message",
        ),
    ] {
        let line = said(provider, answer).await;
        plain(&line);
        assert!(line.ends_with(words), "{provider}: {line}");
        assert!(line.contains("(model example-model) failed"), "{line}");
    }
}

/// Review round 1 (owner question 1): a key pasted where an Account's id,
/// `--model` or `--base-url` belongs has no known shape and is registered
/// nowhere, so nothing would hide it: no refusal repeats it. An id is
/// repeated only when it is an existing Account's.
#[tokio::test]
async fn a_key_in_the_place_of_an_id_a_model_or_a_url_is_never_repeated() {
    const KEBAB: &str = "q7zplain-canary-w9kx";
    const MIXED: &str = "Q7zplain_Canary_w9Kx";
    let env = env();
    let add = ["add", "co", "--provider"];
    let term = FakeTerminal::new();
    term.line("co");
    term.line(KEY_OA);
    let url = ["openai-compatible", "--base-url", "https://models.example"];
    let args = [&add[..], &url[..]].concat();
    let (code, text) = run(&env, term, FakeSecretStore::new(), FakeEgress::new(), &args).await;
    assert_eq!(code, 0, "{text}");
    let folder = env.places.base.dir().to_string_lossy().into_owned();
    for (args, says) in [
        (
            vec!["add", MIXED, "--provider", "openai"],
            "is not an Account id",
        ),
        // The id typed at the prompt is another.
        (vec!["add", KEBAB, "--provider", "openai"], "what was typed"),
        (
            vec![
                "add",
                "c2",
                "--provider",
                "openai-compatible",
                "--base-url",
                KEBAB,
            ],
            "is not accepted",
        ),
        (
            vec!["add", "c2", "--provider", "ollama", "--base-url", KEBAB],
            "is not accepted",
        ),
        (vec!["change", "co", "--base-url", KEBAB], "is not accepted"),
        (
            vec!["change", KEBAB],
            "there is no Account with the id given",
        ),
        (
            vec!["change", MIXED, "--provider", "openai"],
            "there is no Account with the id given",
        ),
        (
            vec!["remove", KEBAB],
            "there is no Account with the id given",
        ),
        (
            vec!["remove", MIXED, "--keep-key"],
            "there is no Account with the id given",
        ),
        (vec!["test", KEBAB], "there is no Account with the id given"),
        (
            vec!["test", MIXED, "--model", "m"],
            "there is no Account with the id given",
        ),
        (
            vec!["probe", KEBAB, "m", "--project", &folder],
            "there is no Account with the id given",
        ),
        (
            vec!["probe", "co", KEY_RUN, "--project", &folder],
            "looks like a key",
        ),
        // Only the wider rule takes this one for a key.
        (
            vec!["probe", "co", "canaryofonlyletters", "--project", &folder],
            "the Account 'co' is not probed",
        ),
    ] {
        let term = FakeTerminal::new();
        term.line("another-id");
        let (code, text) = run(&env, term, FakeSecretStore::new(), FakeEgress::new(), &args).await;
        assert_eq!(code, 1, "{args:?}: {text}");
        assert!(text.contains(says), "{args:?}: {text}");
        for piece in ["q7z", "canary", "w9kx"] {
            assert!(!text.to_lowercase().contains(piece), "{args:?}: {text}");
        }
    }
}

/// A key with no known prefix: one run of letters and digits.
const KEY_RUN: &str = "Q7z4plainCanary8Kd02w9Kx";

/// One run of letters with no digit: hidden in a refusal, yet no key by the
/// rule of story 12.48, so it is sent.
const LETTERS: &str = "QzwPlainCanaryNoDigits";

/// Owner, 2026-12-22: a model's name is no secret and makes a refusal
/// useful, so the typed one is shown, in the provider's own message too,
/// however long; one shaped as a key (a known prefix, or a run the
/// redaction layer takes for one) is `<model>`.
#[tokio::test]
async fn a_typed_model_is_shown_unless_it_is_shaped_as_a_key() {
    let env = env();
    let term = FakeTerminal::new();
    term.line("co");
    term.line(KEY_OA);
    let args = [
        "add",
        "co",
        "--provider",
        "openai-compatible",
        "--base-url",
        "https://models.example",
    ];
    let (code, text) = run(&env, term, FakeSecretStore::new(), FakeEgress::new(), &args).await;
    assert_eq!(code, 0, "{text}");
    for (typed, shown) in [
        ("gpt-6-luna", true),
        ("claude-haiku-5-5", true),
        ("qwen2.5:7b-instruct", true),
        ("mistralai/Mistral-7B-Instruct-v0.3", true),
        (LETTERS, false),
        ("QzwPlainCanaryNoDigits/other", false),
    ] {
        let named = if shown { typed } else { "<model>" };
        for (status, body, words) in [
            (
                404,
                format!(r#"{{"error":{{"message":"no such model: {typed}, sorry"}}}}"#),
                format!("HTTP 404: no such model: {named}, sorry"),
            ),
            (
                500,
                "It broke".to_string(),
                "HTTP 500: It broke".to_string(),
            ),
        ] {
            let egress = FakeEgress::new();
            egress.respond("https://", FakeResponse::json(status, &body));
            let (code, text) = run(
                &env,
                FakeTerminal::piped(),
                FakeSecretStore::with("co", KEY_OA),
                egress,
                &["test", "co", "--model", typed],
            )
            .await;
            assert_eq!(code, 1, "{text}");
            assert!(
                text.contains(&format!("the Account 'co' (model {named}) failed")),
                "{typed}: {text}"
            );
            assert!(text.contains(&words), "{typed}: {text}");
            assert_eq!(text.contains(typed), shown, "{typed}: {text}");
            assert!(!text.contains("Qzw"), "{typed}: {text}");
        }
    }
}

/// Story 12.48 (DR-634): a name that the narrower rule takes for a key is
/// not sent at all, so no answer can repeat it. No Keychain read either.
#[tokio::test]
async fn a_key_typed_as_the_model_of_a_test_is_refused_before_it_is_sent() {
    let env = env();
    let term = FakeTerminal::new();
    term.line("co");
    term.line(KEY_OA);
    let url = ["openai-compatible", "--base-url", "https://models.example"];
    let args = [&["add", "co", "--provider"][..], &url[..]].concat();
    let (code, text) = run(&env, term, FakeSecretStore::new(), FakeEgress::new(), &args).await;
    assert_eq!(code, 0, "{text}");
    for typed in CANARIES.into_iter().chain([
        "sk-Q7zcanary",
        "sk-proj-Q7zcanary-0123456789abcd-w9Kx",
        "sk-Q7z****w9Kx",
        "sk-Q7zcanary\nx",
        "sk-Q7zcanary\u{1b}x",
        "sk-Q7zcanary\tx",
        "sk-Q7zcanary\u{202E}x",
        KEY_RUN,
        "Q7z4plainCanary8Kd02/w9Kx",
    ]) {
        for id in ["co", "local-lmstudio", "local-ollama"] {
            let egress = FakeEgress::new();
            egress.respond("http", FakeResponse::json(404, "{}"));
            // No key is stored: a Keychain read would be the refusal.
            let (code, text) = run(
                &env,
                FakeTerminal::piped(),
                FakeSecretStore::new(),
                egress.clone(),
                &["test", id, "--model", typed],
            )
            .await;
            assert_eq!(code, 1, "{id} {typed:?}: {text}");
            assert!(egress.requests().is_empty(), "{id}: {typed:?} was sent");
            refuses_a_key(&text, typed);
        }
    }
}

/// Story 12.45, review: a refusal that writes a control character of the
/// typed model as `\u{000A}` hides a key there too.
#[tokio::test]
async fn a_key_typed_as_the_model_is_hidden_with_a_control_character_in_it() {
    let env = env();
    let term = FakeTerminal::new();
    term.line("oa");
    term.line(KEY_OA);
    let args = ["add", "oa", "--provider", "openai"];
    let (code, text) = run(&env, term, FakeSecretStore::new(), FakeEgress::new(), &args).await;
    assert_eq!(code, 0, "{text}");
    for typed in [
        "QzwPlainCanaryNoDigits\nx",
        "QzwPlainCanaryNoDigits\u{1b}x",
        "QzwPlainCanaryNoDigits\tx",
        "QzwPlainCanaryNoDigits\u{202E}x",
    ] {
        let egress = FakeEgress::new();
        let gone = openai(404, "invalid_request_error", "model_not_found", "Gone.");
        egress.respond("https://", gone);
        let (code, text) = run(
            &env,
            FakeTerminal::piped(),
            FakeSecretStore::with("oa", KEY_OA),
            egress,
            &["test", "oa", "--model", typed],
        )
        .await;
        assert_eq!(code, 1, "{typed:?}: {text}");
        assert!(text.contains("has no model '<model>'"), "{typed:?}: {text}");
        assert!(!text.contains("Qzw"), "{typed:?}: {text}");
    }
}

/// A body longer than what is kept is cut inside its JSON: the message is
/// still text, not JSON.
#[tokio::test]
async fn a_body_cut_inside_its_json_still_gives_a_message() {
    let long = "word ".repeat(900);
    let line = said("openai", openai(500, "server_error", "", &long)).await;
    plain(&line);
    assert!(line.contains("HTTP 500: word word"), "{line}");
}
