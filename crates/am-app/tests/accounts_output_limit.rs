//! Ticket 11 ("OpenAI calls send the output limit the model expects"):
//! `agentic accounts test` on an `openai` Account builds its adapter with
//! the shipped output-limit facts, so a marked model's request carries
//! `max_completion_tokens` (with story 6's 64-token limit, never
//! `max_tokens`), an unmarked model's carries `max_tokens`, a refused first
//! request is retried once and the normal answered line is printed, and an
//! `openai-compatible` Account is never retried. Driven as `accounts_cli.rs`
//! drives it: in process through `am_app::cli::accounts`, FakeEgress,
//! FakeSecretStore with a canary key, FakeTerminal. No network, no Keychain.
//!
//! A run on an `openai` Account never reaches this adapter yet (story 2.6's
//! `NoKeyInRuns`), so the run path is covered by the adapter's own tests
//! (`crates/am-providers/tests/output_limit.rs`).
//!
//! The API pinned here (tester, 2026-12-01):
//! `am_app::providers::output_limit_policy(provider: &str, project:
//! &am_config::Capabilities) -> OutputLimitPolicy` with `policy.retry:
//! bool` (true for provider `openai` only) and `policy.field_for(model:
//! &str) -> am_domain::OutputLimitField`: the shipped facts overlaid with
//! the project's `models/capabilities.yaml`, field by field, the project's
//! entry winning for its provider and model.
//!
//! Written before the helper exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::sync::Arc;

#[path = "support/account_desk.rs"]
mod account_desk;
use account_desk::accounts;
use am_app::cli::AccountsContext;
use am_app::providers::output_limit_policy;
use am_app::runtime::Places;
use am_config::{parse_capabilities, shipped_capabilities};
use am_domain::{AuditSink, EgressClient, EgressDirectory, OutputLimitField, SecretStore};
use am_testkit::{
    FakeEgress, FakeProjectIdentity, FakeResponse, FakeSecretStore, FakeTerminal, recorded,
};

const KEY: &str = "sk-proj-canary-9f8e7d6c5b4a-OAOA";
/// The models the shipped file marks; the prices file names the first.
const ALL_MARKED: [&str; 2] = [MARKED, "gpt-6-luna"];
const MARKED: &str = "gpt-6.1-terra";
const UNMARKED: &str = "gpt-4o";
const REMOTE_URL: &str = "https://openrouter.example/api/v1";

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

type Factory = Arc<
    dyn Fn(Arc<dyn EgressDirectory>, Arc<dyn AuditSink>) -> Arc<dyn EgressClient> + Send + Sync,
>;

struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl Ran {
    fn all(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }
}

async fn run(
    env: &Env,
    term: FakeTerminal,
    secrets: Arc<FakeSecretStore>,
    egress: &Arc<FakeEgress>,
    args: &[&str],
) -> Ran {
    let egress = egress.clone();
    let factory: Factory = Arc::new(move |_d, _a| egress.clone() as Arc<dyn EgressClient>);
    let ctx = AccountsContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term),
        secrets: secrets as Arc<dyn SecretStore>,
        egress: factory,
    };
    let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = accounts(&argv, ctx, &mut out, &mut err).await;
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

/// `agentic accounts add <id> --provider <provider>` as the owner does.
async fn add(env: &Env, id: &str, provider: &str, base_url: Option<&str>) {
    let mut args = vec!["add", id, "--provider", provider];
    if let Some(url) = base_url {
        args.extend(["--base-url", url]);
    }
    let term = FakeTerminal::new();
    term.line(id);
    term.line(KEY);
    let ran = run(env, term, FakeSecretStore::new(), &FakeEgress::new(), &args).await;
    assert_eq!(ran.code, 0, "add {id}: {}", ran.out);
}

/// `agentic accounts test <id> --model <model>` on `egress`.
async fn test(env: &Env, id: &str, model: &str, egress: &Arc<FakeEgress>) -> Ran {
    run(
        env,
        FakeTerminal::piped(),
        FakeSecretStore::with(id, KEY),
        egress,
        &["test", id, "--model", model],
    )
    .await
}

/// The request body text, which names its limit key as `"<key>":64`.
fn body(egress: &FakeEgress, n: usize) -> String {
    String::from_utf8(egress.requests()[n].body.clone()).unwrap()
}

/// The body carries exactly `key` with 64, and not the other key.
fn assert_limit(b: &str, key: &str) {
    let other = if key == "max_tokens" {
        "max_completion_tokens"
    } else {
        "max_tokens"
    };
    assert!(b.contains(&format!("\"{key}\":64")), "{b}");
    assert!(!b.contains(&format!("\"{other}\"")), "{b}");
}

fn answering(egress: &FakeEgress) {
    egress.replay("api.openai.com", "openai_compat/c4_notes_txt.sse");
}

fn refusal(fixture: &str) -> FakeResponse {
    FakeResponse::json(400, &String::from_utf8(recorded(fixture)).unwrap())
}

fn answered_line(ran: &Ran, model: &str) {
    assert!(
        ran.out.contains(&format!(
            "answered from https://api.openai.com/v1 (model {model}"
        )),
        "the normal answered line: {}",
        ran.out
    );
}

/// Row "`accounts test`", marked model: `max_completion_tokens` with story
/// 6's 64-token cloud limit, no `max_tokens`; the result line is unchanged;
/// the key is never printed. Story 4.50: every marked model, one call each.
#[tokio::test]
async fn test_of_a_marked_model_sends_max_completion_tokens() {
    let env = env();
    add(&env, "oa", "openai", None).await;
    for model in ALL_MARKED {
        let egress = FakeEgress::new();
        answering(&egress);

        let ran = test(&env, "oa", model, &egress).await;

        assert_eq!(ran.code, 0, "{model}: {}", ran.all());
        assert_eq!(egress.requests().len(), 1, "{model}");
        let b = body(&egress, 0);
        assert!(b.contains(&format!("\"model\":\"{model}\"")), "{b}");
        assert_limit(&b, "max_completion_tokens");
        answered_line(&ran, model);
        assert!(!ran.all().contains(KEY));
    }
}

/// An unmarked model keeps `max_tokens` (64), and nothing else changes.
#[tokio::test]
async fn test_of_an_unmarked_model_sends_max_tokens() {
    let env = env();
    add(&env, "oa", "openai", None).await;
    let egress = FakeEgress::new();
    answering(&egress);

    let ran = test(&env, "oa", UNMARKED, &egress).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(egress.requests().len(), 1);
    let b = body(&egress, 0);
    assert_limit(&b, "max_tokens");
    answered_line(&ran, UNMARKED);
}

/// The retry path through `accounts test`: an unmarked model the server
/// refuses on `max_tokens` is sent again with `max_completion_tokens` and
/// the normal answered line is printed (exit 0, two requests).
#[tokio::test]
async fn test_retries_a_refusal_and_prints_the_normal_answered_line() {
    let env = env();
    add(&env, "oa", "openai", None).await;
    let egress = FakeEgress::new();
    egress.respond_if(
        "api.openai.com",
        "\"max_tokens\"",
        refusal("openai_compat/openai_refusal_max_tokens.json"),
    );
    answering(&egress);

    let ran = test(&env, "oa", UNMARKED, &egress).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(egress.requests().len(), 2);
    assert_limit(&body(&egress, 0), "max_tokens");
    assert_limit(&body(&egress, 1), "max_completion_tokens");
    answered_line(&ran, UNMARKED);
    assert!(!ran.all().contains(KEY));
}

/// A compatible Account's test keeps `max_tokens` for a model the shipped
/// file marks for `openai`, and a refusal is not retried (the command fails
/// after one request).
#[tokio::test]
async fn test_of_a_compatible_account_never_retries() {
    let env = env();
    add(&env, "router", "openai-compatible", Some(REMOTE_URL)).await;
    let egress = FakeEgress::new();
    egress.respond(
        "openrouter.example",
        refusal("openai_compat/openai_refusal_max_tokens.json"),
    );

    let ran = test(&env, "router", MARKED, &egress).await;

    assert_ne!(ran.code, 0, "{}", ran.all());
    assert_eq!(egress.requests().len(), 1);
    let b = body(&egress, 0);
    assert_limit(&b, "max_tokens");
}

// ------------------------------------------------- the one helper

fn project_caps(text: &str) -> am_config::Capabilities {
    let (caps, found) = parse_capabilities(text);
    assert!(found.is_empty(), "{found:#?}");
    caps
}

/// The shipped facts reach the policy of an `openai` Account, with the retry
/// on; every other provider's policy has it off and sends `max_tokens`
/// unless a project entry says otherwise.
#[test]
fn the_policy_follows_the_providers_and_the_shipped_facts() {
    let none = am_config::Capabilities::default();
    assert!(!shipped_capabilities().models.is_empty());

    let openai = output_limit_policy("openai", &none);
    assert!(openai.retry);
    assert_eq!(
        openai.field_for(MARKED),
        OutputLimitField::MaxCompletionTokens
    );
    assert_eq!(openai.field_for(UNMARKED), OutputLimitField::MaxTokens);

    for provider in [
        "openai-compatible",
        "local-lmstudio",
        "local-ollama",
        "anthropic",
    ] {
        let p = output_limit_policy(provider, &none);
        assert!(!p.retry, "{provider}");
        assert_eq!(
            p.field_for(MARKED),
            OutputLimitField::MaxTokens,
            "{provider}"
        );
    }
}

/// Row "Compatible, marked" and the override rule: a project entry for its
/// provider and model wins over the shipped one, field by field; entries of
/// other providers do not leak across.
#[test]
fn the_project_entry_overrides_the_shipped_one() {
    let project = project_caps(
        "schema_version: 2\nmodels:\n  - provider: openai\n    model: gpt-6.1-terra\n    output_limit_field: max_tokens\n  - provider: openai\n    model: example-chat\n    output_limit_field: max_completion_tokens\n  - provider: openai-compatible\n    model: example-compat\n    output_limit_field: max_completion_tokens\n",
    );

    let openai = output_limit_policy("openai", &project);
    assert_eq!(openai.field_for(MARKED), OutputLimitField::MaxTokens);
    assert_eq!(
        openai.field_for("example-chat"),
        OutputLimitField::MaxCompletionTokens
    );
    assert!(openai.retry, "a marked or overridden model keeps the retry");

    let compatible = output_limit_policy("openai-compatible", &project);
    assert_eq!(
        compatible.field_for("example-compat"),
        OutputLimitField::MaxCompletionTokens
    );
    assert_eq!(
        compatible.field_for("example-chat"),
        OutputLimitField::MaxTokens,
        "another provider's entry does not apply"
    );
    assert!(!compatible.retry);
}

/// A project entry with no `output_limit_field` leaves the shipped one (the
/// merge is field by field).
#[test]
fn a_project_entry_without_the_field_keeps_the_shipped_one() {
    let project = project_caps(
        "schema_version: 2\nmodels:\n  - provider: openai\n    model: gpt-6.1-terra\n    context_window: 400000\n",
    );
    assert_eq!(
        output_limit_policy("openai", &project).field_for(MARKED),
        OutputLimitField::MaxCompletionTokens
    );
}
