//! RULE-12 trust test (story 2.5, AD-17, AD-25; matrix rows 7–16): one
//! redaction layer, always on. `am_domain::redaction` holds the known key
//! shapes and a process-wide registry of secret values (every
//! `SecretString::new` registers its value, 8 characters or more; `register`
//! serves the secrets that are not `SecretString`s), and every sink passes
//! its text through `redact` before it leaves the process or is stored:
//!
//! - the log sink (`am_app::logging`): one JSON line per event in
//!   `<runtime folder>/logs/agentic.log` (0600 in a 0700 folder, rotated at
//!   10 MiB, five files kept), warnings and errors also on stderr, every
//!   field redacted before it is encoded; with no project open, stderr only;
//! - the panic hook's line;
//! - the audit log of both chains, on `target`, `outcome` and every `args`
//!   value, before the hash (the chain still verifies; DR-025);
//! - a provider's error body, before its 2,000-byte cut;
//! - the CLI's writers and terminal (`Redacting`, `RedactingTerminal`).
//!
//! A Keychain refusal on am-net's key read is its own worded error that
//! names the Account and says nothing was sent, never a network error.
//!
//! Each test runs in its own process under nextest, so the registry, the
//! panic hook and a process-wide subscriber are this test's alone. Canaries
//! only (`support/rule_12.rs`); no network, no real model, no real
//! Keychain. Written first (tester, 2026-11-25): red because
//! `am_domain::redaction` and `am_app::logging` do not exist, the store
//! keeps the canaries, and the Keychain refusal reads "network error:
//! keychain error: …".
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/egress.rs"]
mod net;
#[path = "support/rule_12.rs"]
mod rule12;

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_app::logging::{
    self, KEPT_FILES, LOG_FILE, Logger, ROTATE_AT, Redacting, RedactingTerminal,
};
use am_domain::redaction::{MARKER, MIN_REGISTERED, holds_secret, redact, register};
use am_domain::{
    Actor, AuditEvent, AuthScheme, BoxFuture, CancelSignal, ChatRequest, EgressClient, EgressError,
    Instruction, LlmProvider, Message, Part, ProviderError, Role, RuntimeLayout, SecretString,
    Terminal,
};
use am_providers::{AnthropicProvider, OllamaNativeProvider, OpenAiCompatProvider};
use am_store::WriteCommand;
use am_testkit::{CollectEvents, FakeEgress, FakeResponse, FakeSecretStore, FakeTerminal};
use net::{Directory, endpoint, keyed, post};
use rule12::*;
use serde_json::Value;

// ------------------------------------------------------------- helpers

/// A stderr stand-in: everything written to it, shared.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Capture {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

/// A runtime folder (0700) at `dir/<name>`, as the app makes one.
fn runtime_folder(dir: &Path, name: &str) -> RuntimeLayout {
    let at = dir.join(name);
    std::fs::create_dir_all(&at).unwrap();
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o700)).unwrap();
    RuntimeLayout::at(at)
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Every line of a log file, each parsed as one JSON object.
fn json_lines(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap_or_else(|e| {
                panic!("{}: not one JSON object per line ({e})", path.display())
            })
        })
        .collect()
}

/// The log line whose message contains `words`.
fn line_with<'a>(lines: &'a [Value], words: &str) -> &'a Value {
    lines
        .iter()
        .find(|l| l["message"].as_str().is_some_and(|m| m.contains(words)))
        .unwrap_or_else(|| panic!("no log line says {words:?}: {lines:#?}"))
}

/// `at` is UTC RFC 3339 with milliseconds and `Z`.
fn assert_timestamp(at: &str) {
    let b = at.as_bytes();
    assert_eq!(b.len(), 24, "{at}");
    assert!(at.ends_with('Z') && b[10] == b'T' && b[19] == b'.', "{at}");
    assert!(at.parse::<jiff::Timestamp>().is_ok(), "{at}");
}

struct NeverCancel;

impl CancelSignal for NeverCancel {
    fn is_cancelled(&self) -> bool {
        false
    }
    fn cancelled(&self) -> BoxFuture<()> {
        Box::pin(std::future::pending())
    }
}

fn request() -> ChatRequest {
    ChatRequest {
        model: "m".into(),
        system: Vec::new(),
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Instruction(Instruction::authored("Say one line."))],
        }],
        tools: Vec::new(),
        max_output_tokens: 64,
        context_window: am_domain::CheckedWindow::no_window_checked(),
    }
}

/// The error body each adapter keeps when its server answers `status`
/// with `body` (plain text) to every call.
async fn error_bodies(status: u16, body: &str) -> Vec<(&'static str, String)> {
    let mut kept = Vec::new();
    // Story 4.20 (review round 1): `local-ollama`'s native adapter too.
    for which in ["anthropic", "openai-compatible", "ollama-native"] {
        let egress = FakeEgress::new();
        let provider: Box<dyn LlmProvider> = if which == "ollama-native" {
            egress.respond("/api/chat", FakeResponse::json(status, body));
            Box::new(OllamaNativeProvider::local(
                egress.clone() as Arc<dyn EgressClient>
            ))
        } else if which == "anthropic" {
            egress.respond("/v1/messages", FakeResponse::json(status, body));
            Box::new(AnthropicProvider::new(
                egress.clone() as Arc<dyn EgressClient>,
                "test-anthropic",
            ))
        } else {
            egress.respond("/chat/completions", FakeResponse::json(status, body));
            Box::new(OpenAiCompatProvider::new(
                egress.clone() as Arc<dyn EgressClient>,
                "test-compatible",
                "http://127.0.0.1:8080/v1",
            ))
        };
        // Story 4.20, review round 2: `local-ollama` is called only with
        // the engine's checked window.
        let mut req = request();
        if which == "ollama-native" {
            req.context_window = am_domain::CheckedWindow::engine_checked(4096);
        }
        let outcome = tokio::time::timeout(
            Duration::from_secs(10),
            provider.stream(
                req,
                Arc::new(NeverCancel),
                Arc::new(CollectEvents::default()),
            ),
        )
        .await
        .expect("the call ends within 10 s");
        match outcome {
            Err(ProviderError::Http {
                status: got, body, ..
            }) => {
                assert_eq!(got, status, "{which}");
                kept.push((which, body));
            }
            other => panic!("{which}: expected ProviderError::Http, got {other:?}"),
        }
    }
    kept
}

fn sys() -> Actor {
    Actor::System {
        component: "rule12".into(),
    }
}

/// A project store in its runtime folder under `dir`.
fn project_store(dir: &Path) -> (am_store::Store, RuntimeLayout) {
    let layout = runtime_folder(dir, "rt-store");
    let (store, _) = am_store::open_runtime(&layout, "test-mac".into()).unwrap();
    (store, layout)
}

/// The project store's audit export as JSON values (migrations left out)
/// and as text.
fn project_audit(store: &am_store::Store) -> (Vec<Value>, String) {
    let mut out = Vec::new();
    store
        .reader()
        .unwrap()
        .export_audit_jsonl(&mut out)
        .unwrap();
    let text = String::from_utf8(out).unwrap();
    let values = text
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect();
    (values, text)
}

/// The export line whose action is `action`.
fn entry<'a>(entries: &'a [Value], action: &str) -> &'a Value {
    entries
        .iter()
        .find(|e| e["action"] == action)
        .unwrap_or_else(|| panic!("no {action} entry: {entries:#?}"))
}

/// An entry's `args` as stored (a JSON object, or its text).
fn args_of(e: &Value) -> Value {
    match &e["args"] {
        Value::String(text) => serde_json::from_str(text).unwrap(),
        other => other.clone(),
    }
}

// ------------------------------------------------------------- row 11

/// Rows 11 and 13: a registered value with no known shape (`KEY_C`, and
/// `KEY_Q` with a quote and a backslash) is replaced by `[redacted]`
/// wherever text shows it: `redact`, a log message and a log field (in the
/// JSON line, so inside JSON too: each field is redacted before it is
/// encoded), the logger's stderr, an audit target, the CLI's writer (a
/// value split across two writes included: the writer is line-buffered)
/// and its terminal. Every `SecretString::new` registers its value; a
/// value under 8 characters is not registered; matches are replaced
/// longest first, so a registered `Bearer <key>` goes whole.
#[tokio::test]
async fn a_registered_secret_is_redacted_in_logs_audit_and_output() {
    assert_eq!(MARKER, "[redacted]");
    assert_eq!(REDACTED, MARKER);

    // Unregistered: left as it is (no shape).
    let plain = format!("before {KEY_C} after");
    assert_eq!(redact(&plain), plain, "not registered yet");
    assert!(!holds_secret(KEY_C));

    register(KEY_C);
    register(KEY_Q);
    assert!(holds_secret(KEY_C) && holds_secret(&format!("x{KEY_Q}y")));
    assert_eq!(redact(&plain), "before [redacted] after");
    assert_eq!(redact(&format!("{KEY_Q}|{KEY_C}")), "[redacted]|[redacted]");

    // A SecretString registers its value when it is made.
    const MADE: &str = "c25plainS-made-by-secretstring-0a1b2c3d";
    assert_eq!(redact(MADE), MADE);
    let made = SecretString::new(MADE.to_string());
    assert_eq!(redact(&format!("[{MADE}]")), "[[redacted]]");
    drop(made);
    assert_eq!(
        redact(MADE),
        "[redacted]",
        "the registry keeps the value for the process's life"
    );

    // Under 8 characters: never registered.
    register("c25shrt");
    let _short = SecretString::new("c25shr2".to_string());
    assert_eq!(redact("c25shrt and c25shr2"), "c25shrt and c25shr2");

    // Longest first: the whole header value goes.
    let header = SecretString::new(format!("Bearer {KEY_C}"));
    assert_eq!(
        redact(&format!("authorization: Bearer {KEY_C}")),
        "authorization: [redacted]"
    );
    drop(header);

    // A log message and fields, in the file and on stderr.
    let dir = tempfile::tempdir().unwrap();
    let layout = runtime_folder(dir.path(), "rt");
    let stderr = Capture::default();
    let logger = Logger::new(Box::new(stderr.clone()));
    logger.open_file(&layout).unwrap();
    {
        let _default = tracing::subscriber::set_default(logger.clone());
        tracing::warn!(
            account = ACCOUNT_C,
            key = KEY_C,
            quoted = KEY_Q,
            "the server echoed {KEY_C} and {KEY_Q}"
        );
    }
    let file = layout.logs().join(LOG_FILE);
    let bytes = std::fs::read(&file).unwrap();
    bytes_free_of("the log file", &bytes, &[KEY_C, KEY_Q]);
    let escaped = json_escaped(KEY_Q);
    assert!(
        !String::from_utf8_lossy(&bytes).contains(&escaped),
        "KEY_Q is not in the log as JSON-escaped text"
    );
    let lines = json_lines(&file);
    let line = line_with(&lines, "the server echoed");
    assert_eq!(
        line["message"], "the server echoed [redacted] and [redacted]",
        "{line}"
    );
    assert_eq!(line["fields"]["key"], "[redacted]", "{line}");
    assert_eq!(line["fields"]["quoted"], "[redacted]", "{line}");
    assert_eq!(line["fields"]["account"], ACCOUNT_C, "other fields stay");
    let err = stderr.text();
    assert!(
        err.contains("the server echoed [redacted] and [redacted]"),
        "{err}"
    );
    assert_free_of("the logger's stderr", &err, &[KEY_C, KEY_Q]);

    // An audit target.
    let (store, rt) = project_store(dir.path());
    store
        .writer()
        .exec(
            sys(),
            WriteCommand::Audit {
                action: "rule12.probe".into(),
                target: format!("account {KEY_C}"),
                outcome: "ok".into(),
                hash: None,
                args: BTreeMap::new(),
            },
        )
        .unwrap();
    let (entries, text) = project_audit(&store);
    assert_eq!(
        entry(&entries, "rule12.probe")["target"],
        "account [redacted]"
    );
    assert_free_of("the audit export", &text, &[KEY_C]);
    drop(store);
    assert_no_file_holds(rt.dir(), &[KEY_C, KEY_Q]);

    // The CLI's writer: a value split across two writes is still matched.
    let mut out = Redacting::new(Vec::new());
    let (head, tail) = KEY_C.split_at(KEY_C.len() / 2);
    out.write_all(format!("agentic: echoed {head}").as_bytes())
        .unwrap();
    out.write_all(format!("{tail} here\nnext {KEY_Q}").as_bytes())
        .unwrap();
    let printed = String::from_utf8(out.into_inner()).unwrap();
    assert_eq!(printed, "agentic: echoed [redacted] here\nnext [redacted]");

    // Dropping the writer writes its last partial line, redacted.
    let mut sink = Vec::new();
    {
        let mut w = Redacting::new(&mut sink);
        w.write_all(format!("tail {KEY_C}").as_bytes()).unwrap();
    }
    assert_eq!(String::from_utf8(sink).unwrap(), "tail [redacted]");

    // The terminal.
    let term = FakeTerminal::new();
    let mut shown = RedactingTerminal::new(Box::new(term.clone()));
    shown.show(&format!("Adding {KEY_C} on this Mac\n"));
    assert_eq!(term.shown(), "Adding [redacted] on this Mac\n");
    assert!(shown.interactive(), "the rest is the inner terminal's");
}

// ------------------------------------------------------------- row 10

/// Unregistered key shapes, test values only. Each is built from two
/// pieces so this file holds no whole key-shaped token outside the test.
fn shapes() -> Vec<(&'static str, String)> {
    vec![
        ("anthropic", ["sk-ant-", "api03-c25shapeA-0123456789abcdef"].concat()),
        ("openai project", ["sk-", "proj-c25shapeOpenAI0123456789abcd"].concat()),
        ("github classic", ["ghp", "_c25shapeGitHub0123456789"].concat()),
        ("github fine-grained", ["github_", "pat_c25shape_0123456789"].concat()),
        ("slack", ["xo", "xb-c25shape-0123456789"].concat()),
        ("hugging face", ["hf", "_c25shapeHugging0123"].concat()),
        ("aws access key", ["AK", "IAC25SHAPE01234567"].concat()),
        ("google api", ["AI", "zaC25shape-0123456789abcdefghijklmnopq"].concat()),
        (
            "pem private key",
            [
                "-----BEGIN OPENSSH ",
                "PRIVATE KEY-----\nc25shapePEMbody0123456789abcdef\nc25shapePEMbody2\n-----END OPENSSH PRIVATE KEY-----",
            ]
            .concat(),
        ),
    ]
}

/// Row 10: an unregistered key-shaped value (each known shape, and a PEM
/// private-key block) is replaced whole by `[redacted]` in `redact`, a log
/// field, an audit outcome and a provider's error body, the whole token
/// and never only its prefix (review round 1, I3: `key_spans` is am-domain's
/// own, so the whole-token check is `redact`'s). DR-012's short forms
/// (`sk-short`, `hf_`, `hf_abc`) and ordinary words are left as they are.
#[tokio::test]
async fn known_key_shapes_are_redacted_and_short_forms_are_not() {
    let dir = tempfile::tempdir().unwrap();
    let layout = runtime_folder(dir.path(), "rt");
    let logger = Logger::new(Box::new(Capture::default()));
    logger.open_file(&layout).unwrap();
    let (store, _rt) = project_store(dir.path());

    for (name, token) in shapes() {
        assert!(holds_secret(&token), "{name}: a known shape");
        let text = format!("key {token} end");
        assert_eq!(
            redact(&text),
            "key [redacted] end",
            "{name}: the whole token, never only its prefix"
        );

        {
            let _default = tracing::subscriber::set_default(logger.clone());
            tracing::info!(shape = name, value = %token, "shape probe {name}");
        }

        store
            .writer()
            .exec(
                sys(),
                WriteCommand::Audit {
                    action: "rule12.shape".into(),
                    target: name.into(),
                    outcome: format!("refused {token}"),
                    hash: None,
                    args: BTreeMap::new(),
                },
            )
            .unwrap();

        for (which, kept) in error_bodies(401, &format!("bad credential {token} given")).await {
            assert_eq!(
                kept, "bad credential [redacted] given",
                "{name}: the {which} adapter's error body"
            );
        }
    }

    let lines = json_lines(&layout.logs().join(LOG_FILE));
    for (name, token) in shapes() {
        let line = line_with(&lines, &format!("shape probe {name}"));
        assert_eq!(line["fields"]["value"], "[redacted]", "{name}: {line}");
        assert!(!line.to_string().contains(&token), "{name}");
    }
    let (entries, export) = project_audit(&store);
    let outcomes: Vec<&Value> = entries
        .iter()
        .filter(|e| e["action"] == "rule12.shape")
        .map(|e| &e["outcome"])
        .collect();
    assert_eq!(outcomes.len(), shapes().len());
    assert!(
        outcomes.iter().all(|o| *o == "refused [redacted]"),
        "{outcomes:?}"
    );
    for (name, token) in shapes() {
        assert!(!export.contains(&token), "{name}: in the audit export");
    }

    // DR-012's short forms and ordinary words stay.
    for kept in [
        "sk-short",
        "hf_",
        "hf_abc",
        "the hf_model",
        "task-ant-abcdefgh",
        "skill",
        "AKIA-not",
        "-----BEGIN CERTIFICATE-----",
    ] {
        assert_eq!(redact(kept), kept, "{kept}");
        assert!(!holds_secret(kept), "{kept}");
    }
}

// ------------------------------------------------------------- row 12

/// Row 12 (closes DR-025): a project `WriteCommand::Audit` and a user
/// store `append_audit` whose target, outcome and an `args` value hold
/// `KEY_A` (by shape) and `KEY_C` (registered) are stored `[redacted]`;
/// the other fields and the hash are as given, the export verifies (as
/// `agentic audit export` then `audit verify` would: the same reader and
/// `am_store::verify_jsonl`), and no byte of either store file holds a
/// key.
#[test]
fn the_audit_log_stores_no_secret_and_its_chain_verifies() {
    let _registered = SecretString::new(KEY_C.to_string());
    let hash = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
    let args: BTreeMap<String, String> = [
        ("account".to_string(), ACCOUNT_A.to_string()),
        ("echo".to_string(), format!("{KEY_A} / {KEY_C}")),
    ]
    .into_iter()
    .collect();
    let target = format!("{ACCOUNT_A} {KEY_A}");
    let outcome = format!("refused: {KEY_C}");

    // The project chain.
    let dir = tempfile::tempdir().unwrap();
    let (store, rt) = project_store(dir.path());
    store
        .writer()
        .exec(
            sys(),
            WriteCommand::Audit {
                action: "rule12.audit".into(),
                target: target.clone(),
                outcome: outcome.clone(),
                hash: Some(hash.into()),
                args: args.clone(),
            },
        )
        .unwrap();
    let (entries, text) = project_audit(&store);
    let e = entry(&entries, "rule12.audit");
    assert_eq!(e["target"], format!("{ACCOUNT_A} [redacted]"), "{e}");
    assert_eq!(e["outcome"], "refused: [redacted]", "{e}");
    let stored = args_of(e);
    assert_eq!(stored["account"], ACCOUNT_A, "{e}");
    assert_eq!(stored["echo"], "[redacted] / [redacted]", "{e}");
    assert_eq!(stored["sha256"], hash, "the hash is kept: {e}");
    assert_free_of("the project audit export", &text, &[KEY_A, KEY_C]);
    let ok = am_store::verify_jsonl(text.as_bytes()).expect("the export verifies");
    assert!(ok.entries >= 1);
    assert_eq!(store.reader().unwrap().verify_audit_chain().unwrap(), None);
    drop(store);
    assert_no_file_holds(rt.dir(), &[KEY_A, KEY_C]);

    // The user chain.
    let home = tempfile::tempdir().unwrap();
    let places = am_app::runtime::Places::under(
        &home.path().join("Library/Application Support"),
        home.path(),
    );
    {
        let user =
            am_store::user::UserStore::locked(&places.user, Duration::from_secs(10)).unwrap();
        user.append_audit(AuditEvent {
            actor: sys(),
            action: "rule12.audit".into(),
            target: target.clone(),
            outcome: outcome.clone(),
            hash: Some(hash.into()),
            args: args.clone(),
        })
        .unwrap();
    }
    let reader = am_store::user::UserReader::open(&places.user).unwrap();
    let mut out = Vec::new();
    reader.export_audit_jsonl(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    let entries: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let e = entry(&entries, "rule12.audit");
    assert_eq!(e["target"], format!("{ACCOUNT_A} [redacted]"), "{e}");
    assert_eq!(e["outcome"], "refused: [redacted]", "{e}");
    assert_eq!(args_of(e)["echo"], "[redacted] / [redacted]", "{e}");
    assert_free_of("the user audit export", &text, &[KEY_A, KEY_C]);
    am_store::verify_jsonl(text.as_bytes()).expect("the user export verifies");
    assert_eq!(reader.verify_audit_chain().unwrap(), None);
    drop(reader);
    assert_no_file_holds(places.user.dir(), &[KEY_A, KEY_C]);
}

// ---------------------------------------------------------- rows 7, 8

/// Rows 7 and 8: a provider's error body that echoes keys is redacted
/// before its 2,000-byte cut, in both adapters. `KEY_A` (shape) and
/// `KEY_Q` (registered) become `[redacted]` and no 16-character fragment
/// of either is kept; a body of 1,990 bytes followed by `KEY_C` (across
/// the cut) keeps no fragment of it: the redacted body is cut, so the kept
/// text is the 1,990 bytes and the marker, exactly 2,000 bytes.
#[tokio::test]
async fn a_provider_error_that_echoes_the_key_is_redacted_before_its_cut() {
    register(KEY_C);
    register(KEY_Q);

    let body = format!("{{\"error\":\"invalid x-api-key {KEY_A}\"}} also saw: {KEY_Q}");
    for (which, kept) in error_bodies(401, &body).await {
        assert_eq!(
            kept, "{\"error\":\"invalid x-api-key [redacted]\"} also saw: [redacted]",
            "{which}"
        );
        assert_free_of(which, &kept, &[KEY_A, KEY_Q, KEY_C]);
    }

    let pad = "a".repeat(1990);
    let body = format!("{pad}{KEY_C} and the rest of a long error page");
    assert!(body.len() > 2000);
    for (which, kept) in error_bodies(401, &body).await {
        assert_free_of(which, &kept, &[KEY_C]);
        assert_eq!(kept, format!("{pad}[redacted]"), "{which}");
        assert_eq!(kept.len(), 2000, "{which}");
    }
}

// --------------------------------------------------------- rows 13–15

/// Row 13: with the file sink open on a runtime folder, each event is one
/// JSON line (`at`, `level`, `target`, `message`, `fields`) in
/// `<runtime folder>/logs/agentic.log`, the folder 0700 and the file 0600;
/// info and above go to the file, debug does not; warnings and errors also
/// go to stderr, info does not. Row 14: past 10 MiB (counting what the
/// file held when it was opened) the file is rolled to `agentic.1.log`,
/// older ones move up to `agentic.4.log`, and at most five files are kept;
/// every file is redacted and owner-only. Row 15: with no project open
/// (`agentic accounts`, `validate`, `audit`), no log file is made
/// anywhere, and a warning goes to stderr only, redacted.
#[tokio::test]
async fn log_lines_are_json_owner_only_and_rotated() {
    assert_eq!(LOG_FILE, "agentic.log");
    assert_eq!(ROTATE_AT, 10 * 1024 * 1024);
    assert_eq!(KEPT_FILES, 5);
    register(KEY_C);
    register(KEY_Q);

    // Row 13.
    let dir = tempfile::tempdir().unwrap();
    let layout = runtime_folder(dir.path(), "rt");
    let stderr = Capture::default();
    let logger = Logger::new(Box::new(stderr.clone()));
    logger.open_file(&layout).unwrap();
    {
        let _default = tracing::subscriber::set_default(logger.clone());
        tracing::debug!(detail = "c25-debug-detail", "a debug line");
        tracing::info!(step = "draft", "an info line");
        tracing::warn!(key = KEY_A, quoted = KEY_Q, "a warning with {KEY_C}");
        tracing::error!(reason = "c25-error-reason", "an error line");
    }
    assert_eq!(mode(&layout.logs()), 0o700, "the logs folder is owner-only");
    let file = layout.logs().join(LOG_FILE);
    assert_eq!(mode(&file), 0o600, "the log file is owner-only");
    let lines = json_lines(&file);
    assert_eq!(
        lines.len(),
        3,
        "info, warn and error, not debug: {lines:#?}"
    );
    for line in &lines {
        let object = line.as_object().expect("an object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["at", "fields", "level", "message", "target"],
            "{line}"
        );
        assert_timestamp(line["at"].as_str().unwrap());
        assert!(
            line["target"].as_str().is_some_and(|t| !t.is_empty()),
            "{line}"
        );
        assert!(line["fields"].is_object(), "{line}");
    }
    assert_eq!(line_with(&lines, "an info line")["level"], "info");
    assert_eq!(line_with(&lines, "an info line")["fields"]["step"], "draft");
    let warned = line_with(&lines, "a warning with");
    assert_eq!(warned["level"], "warn");
    assert_eq!(warned["message"], "a warning with [redacted]");
    assert_eq!(warned["fields"]["key"], "[redacted]");
    assert_eq!(warned["fields"]["quoted"], "[redacted]");
    assert_eq!(line_with(&lines, "an error line")["level"], "error");
    bytes_free_of(
        "the log file",
        &std::fs::read(&file).unwrap(),
        &[KEY_A, KEY_C, KEY_Q],
    );
    let err = stderr.text();
    assert!(err.contains("a warning with [redacted]"), "{err}");
    assert!(err.contains("an error line"), "{err}");
    assert!(
        !err.contains("an info line"),
        "info is not on stderr: {err}"
    );
    assert!(!err.contains("a debug line"), "{err}");
    assert_free_of("stderr", &err, &[KEY_A, KEY_C, KEY_Q]);

    // Row 14: a log near the limit, and four older files.
    let full = runtime_folder(dir.path(), "rt-full");
    let logs = full.logs();
    std::fs::create_dir(&logs).unwrap();
    std::fs::set_permissions(&logs, std::fs::Permissions::from_mode(0o700)).unwrap();
    let filler_line = format!("{{\"filler\":\"{}\"}}\n", "x".repeat(1000));
    let mut filler = String::new();
    while (filler.len() as u64) < ROTATE_AT - 4096 {
        filler.push_str(&filler_line);
    }
    let write_private = |path: PathBuf, text: &str| {
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    };
    write_private(logs.join(LOG_FILE), &filler);
    for n in 1..=4 {
        write_private(
            logs.join(format!("agentic.{n}.log")),
            &format!("{{\"older\":{n}}}\n"),
        );
    }
    let rolling = Logger::new(Box::new(Capture::default()));
    rolling.open_file(&full).unwrap();
    {
        let _default = tracing::subscriber::set_default(rolling.clone());
        for n in 0..60 {
            tracing::info!(
                n,
                key = KEY_C,
                "a line past the limit {KEY_A} {}",
                "y".repeat(200)
            );
        }
    }
    let mut names: Vec<String> = std::fs::read_dir(&logs)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "agentic.1.log",
            "agentic.2.log",
            "agentic.3.log",
            "agentic.4.log",
            "agentic.log"
        ],
        "five files at most"
    );
    let rolled = std::fs::read_to_string(logs.join("agentic.1.log")).unwrap();
    assert!(
        rolled.starts_with(&filler),
        "the full file became agentic.1.log"
    );
    for (n, older) in [(2, 1), (3, 2), (4, 3)] {
        assert_eq!(
            std::fs::read_to_string(logs.join(format!("agentic.{n}.log"))).unwrap(),
            format!("{{\"older\":{older}}}\n"),
            "agentic.{older}.log moved up to agentic.{n}.log"
        );
    }
    let fresh = json_lines(&logs.join(LOG_FILE));
    assert!(!fresh.is_empty(), "the new file holds the later lines");
    assert!(
        fresh.iter().all(|l| l["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("a line past the limit [redacted] "))),
        "{fresh:#?}"
    );
    for name in &names {
        let path = logs.join(name);
        assert_eq!(mode(&path), 0o600, "{name} is owner-only");
        bytes_free_of(name, &std::fs::read(&path).unwrap(), &[KEY_A, KEY_C, KEY_Q]);
    }

    // Row 15: no project open, so no file; warnings on stderr only.
    let bare = rule12::env();
    let before = files_under(bare.dir.path());
    let stderr = Capture::default();
    let alone = Logger::new(Box::new(stderr.clone()));
    {
        let _default = tracing::subscriber::set_default(alone.clone());
        tracing::warn!(key = KEY_C, "no project is open, {KEY_Q}");
        let keychain = FakeSecretStore::new();
        let wire = wire();
        let ran = Kit::piped(&keychain).run(&bare, &wire, &["list"]).await;
        assert_free_of("accounts list", &ran.all(), &[KEY_C, KEY_Q]);
        let valid = am_testkit::fixture("projects/valid");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        am_app::cli::validate(
            &["--template".to_string(), valid.display().to_string()],
            &mut out,
            &mut err,
        );
        let missing = bare.dir.path().join("no-such-export.jsonl");
        am_app::cli::audit(
            &["verify".to_string(), missing.display().to_string()],
            &mut out,
            &mut err,
        );
    }
    let after = files_under(bare.dir.path());
    let made: Vec<&PathBuf> = after.iter().filter(|f| !before.contains(f)).collect();
    assert!(
        made.iter().all(|f| f.extension().is_none_or(|e| e != "log")
            && !f.components().any(|c| c.as_os_str() == "logs")),
        "no log file is made with no project open: {made:?}"
    );
    let err = stderr.text();
    assert!(err.contains("no project is open, [redacted]"), "{err}");
    assert_free_of("stderr with no project", &err, &[KEY_C, KEY_Q]);
}

// ------------------------------------------------------------- row 16

/// Row 16: a panic whose message holds a registered value is printed as
/// `agentic: internal error: <redacted message> at <file>:<line>`; with
/// the hook installed and a log file open, the log gets the same line as
/// an `error` event, redacted.
#[test]
fn a_panic_message_is_redacted() {
    register(KEY_C);

    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let into = seen.clone();
    std::panic::set_hook(Box::new(move |info| {
        into.lock().unwrap().push(logging::panic_line(info));
    }));
    let caught = std::panic::catch_unwind(|| panic!("the key {KEY_C} leaked into a panic"));
    let _ = std::panic::take_hook();
    assert!(caught.is_err());
    let line = seen.lock().unwrap().pop().expect("the hook ran");
    assert!(
        line.starts_with("agentic: internal error: the key [redacted] leaked into a panic at "),
        "{line}"
    );
    assert!(
        line.contains("rule_12_redaction.rs:"),
        "file and line: {line}"
    );
    assert_free_of("the panic line", &line, &[KEY_C]);

    // The installed hook also logs it, when a log file is open.
    let dir = tempfile::tempdir().unwrap();
    let layout = runtime_folder(dir.path(), "rt");
    let logger = Logger::new(Box::new(Capture::default()));
    logger.open_file(&layout).unwrap();
    {
        let _default = tracing::subscriber::set_default(logger.clone());
        logging::install_panic_hook();
        let caught = std::panic::catch_unwind(|| panic!("again {KEY_C} in a panic"));
        let _ = std::panic::take_hook();
        assert!(caught.is_err());
    }
    let file = layout.logs().join(LOG_FILE);
    bytes_free_of("the log file", &std::fs::read(&file).unwrap(), &[KEY_C]);
    let lines = json_lines(&file);
    let logged = line_with(&lines, "internal error");
    assert_eq!(logged["level"], "error", "{logged}");
    assert!(
        logged["message"]
            .as_str()
            .unwrap()
            .contains("again [redacted] in a panic"),
        "{logged}"
    );
}

// -------------------------------------------------------------- row 9

/// Row 9: the Keychain refuses am-net's key read (Deny in the macOS
/// dialog, a locked Keychain or a store failure; the store answers an
/// error): the call fails before any hop with `EgressError::Keychain`,
/// whose words say the Keychain did not give the key for the Account,
/// name it, and say nothing was sent; never "network". `agentic accounts
/// test` on the same refusal (presence by `exists`, which answers) prints
/// the same: the Keychain, nothing sent, no network words, exit 1, zero
/// hops.
#[tokio::test]
async fn a_keychain_refusal_says_nothing_was_sent_and_never_network() {
    // am-net's own read.
    let keychain = FakeSecretStore::with(ACCOUNT_A, KEY_A);
    let store = Recording::new(&keychain);
    store
        .refuse_get
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let wire = wire();
    let egress = am_net::NetEgress::with_seams(
        Arc::new(
            Directory::empty().account(ACCOUNT_A, endpoint("https", "api.anthropic.com", 443)),
        ),
        store.clone(),
        am_testkit::CollectAudit::new(),
        am_net::Seams {
            resolver: wire.resolver.clone(),
            transport: wire.transport.clone(),
            limits: net::roomy(),
        },
    );
    let result = egress
        .send(keyed(
            post(net::account(ACCOUNT_A), ANTHROPIC_MESSAGES),
            AuthScheme::XApiKey,
            ACCOUNT_A,
        ))
        .await;
    let words = match result {
        Err(e @ EgressError::Keychain(_)) => e.to_string(),
        Err(other) => panic!("expected EgressError::Keychain, got {other:?}"),
        Ok(resp) => panic!("expected a refusal, got HTTP {}", resp.status),
    };
    assert!(words.contains("Keychain"), "{words}");
    assert!(words.contains(ACCOUNT_A), "names the Account: {words}");
    assert!(words.contains("nothing was sent"), "{words}");
    assert!(!words.to_lowercase().contains("network"), "{words}");
    assert_free_of("the refusal", &words, &[KEY_A]);
    assert!(wire.transport.hops().is_empty(), "zero hops");
    assert_eq!(store.calls(), vec![format!("get:{ACCOUNT_A}")]);

    // `agentic accounts test`, as the owner meets a Deny.
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = rule12::wire().answering();
    let (_, added) = add_anthropic(&env, &keychain, &wire).await;
    assert_eq!(added.code, 0, "{}", added.all());
    let kit = Kit::piped(&keychain);
    kit.store
        .refuse_get
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let ran = kit.run(&env, &wire, &["test", ACCOUNT_A]).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("Keychain"), "{}", ran.err);
    assert!(ran.err.contains("nothing was sent"), "{}", ran.err);
    assert!(
        !ran.all().to_lowercase().contains("network"),
        "no network words: {}",
        ran.all()
    );
    assert!(wire.transport.hops().is_empty(), "zero hops");
    assert_eq!(
        kit.store.count("exists"),
        1,
        "presence: {:?}",
        kit.store.calls()
    );
    assert_eq!(
        kit.store.count("get"),
        1,
        "am-net's one read: {:?}",
        kit.store.calls()
    );
    assert_free_of("accounts test", &ran.all(), &[KEY_A]);
}

// ===================================================================
// Review round 1 (manager's triage, 2026-11-26): I1, I2 and N1–N5,
// written first (tester, 2026-11-26). I3's streaming redactor is in
// `rule_12_stream.rs`, I4 in am-app's `gate_cli.rs` and
// `main_redaction.rs`, I5 in `crates/am-testkit/tests/leak_scan.rs`.
// ===================================================================

/// A benign text of `len` bytes: words and spaces, no key shape, no
/// header, nothing registered (the twin a hostile input is timed against).
fn prose(len: usize) -> String {
    let mut text = "the cat ".repeat(len / 8 + 1);
    text.truncate(len);
    text
}

/// I1 (review S1, C7): a 1 MiB body of `s-` repeated (every `s` at a token
/// boundary, the start of a known prefix) passes through `redact` and
/// `holds_secret` in linear time, unchanged and not a secret; and through
/// each adapter's error-body path, which keeps at most 2,000 bytes of it.
/// Registered values are present, so their matching runs too. Story 3.12:
/// each is timed against 1 MiB of prose through the same code
/// (`support/bounded.rs`), not a fixed 5 s, which load broke.
#[test]
fn a_hostile_megabyte_redacts_within_a_fixed_bound() {
    register(KEY_C);
    register(KEY_Q);
    let body = "s-".repeat(512 * 1024);
    assert_eq!(body.len(), 1024 * 1024);

    let (text, twin) = (body.clone(), prose(body.len()));
    let out = bounded::linear_against(
        "redact of 1 MiB of `s-`",
        move || redact(&text),
        move || drop(redact(&twin)),
    );
    assert!(out == body, "nothing in it is a secret");
    let (text, twin) = (body.clone(), prose(body.len()));
    assert!(!bounded::linear_against(
        "holds_secret of 1 MiB of `s-`",
        move || holds_secret(&text),
        move || {
            let _ = holds_secret(&twin);
        },
    ));

    let bodies = |text: &str| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(error_bodies(500, text))
    };
    let (text, twin) = (body.clone(), prose(body.len()));
    let kept = bounded::linear_against(
        "the error-body path on 1 MiB of `s-`",
        move || bodies(&text),
        move || drop(bodies(&twin)),
    );
    for (which, kept) in kept {
        assert!(kept.len() <= 2000, "{which}: {} bytes kept", kept.len());
        assert!(body.starts_with(&kept), "{which}: the body's start is kept");
        assert!(!kept.is_empty(), "{which}");
    }
}

/// I2 (review S2, C5, C6): a canary with a `"`, a `\` and a `/`.
const KEY_S: &str = "Q25slashS-7f3a/9e1b\"2c4d\\5e6f708192a3b4c5d6e7f8";

/// Every form of `KEY_S` a sink may meet: raw, JSON-escaped (`\"`, `\\`),
/// JSON-escaped with `\/`, and as `{:?}` prints it (quotes included).
fn key_s_forms() -> Vec<(&'static str, String)> {
    let json = json_escaped(KEY_S);
    vec![
        ("raw", KEY_S.to_string()),
        ("json", json.clone()),
        ("json with \\/", json.replace('/', "\\/")),
        ("debug", format!("{KEY_S:?}")),
    ]
}

/// No form of `KEY_S`, whole or as a 16-character fragment, is in `text`.
fn free_of_key_s(what: &str, text: &str) {
    for (form, value) in key_s_forms() {
        assert_free_of(&format!("{what} ({form} form)"), text, &[value.as_str()]);
    }
}

/// I2: a registered value never survives a partial, escaped or overlapping
/// echo. `redact` replaces any run of 16 or more characters that is a piece
/// of a registered value (a prefix echo, a suffix echo, a middle piece of
/// exactly 16), each value's JSON-escaped forms (`\"`, `\\`, `\/`) and its
/// `{:?}` form, and overlapping copies (the search restarts after each
/// match). The log sink (a `?field`, a `%field` and a `{:?}` message) and
/// a provider's JSON error body hold none of them either; the words around
/// each echo stay.
#[tokio::test]
async fn a_registered_value_never_survives_a_partial_escaped_or_overlapping_echo() {
    let _registered = SecretString::new(KEY_S.to_string());
    let n = KEY_S.len();
    assert!(n >= 40);

    for (what, piece) in [
        ("a prefix echo of 20", &KEY_S[..20]),
        ("a prefix echo of 16", &KEY_S[..16]),
        ("a suffix echo of 20", &KEY_S[n - 20..]),
        ("a middle piece of 16", &KEY_S[10..26]),
    ] {
        let out = redact(&format!("echo: {piece} :end"));
        assert_free_of(what, &out, &[KEY_S]);
        assert!(
            out.starts_with("echo: ") && out.ends_with(" :end"),
            "{what}: {out}"
        );
        assert!(out.contains(MARKER), "{what}: {out}");
    }

    for (form, value) in key_s_forms() {
        let out = redact(&format!("left {value} right"));
        free_of_key_s(&format!("the {form} form"), &out);
        assert!(
            out.starts_with("left ") && out.ends_with(" right"),
            "{form}: {out}"
        );
    }

    // Overlapping copies of a registered value with a period.
    let period = "c25ov/\"\\9-";
    let doubled = period.repeat(2);
    register(&doubled);
    let out = redact(&format!("<{}>", period.repeat(3)));
    assert_eq!(
        out.replace(MARKER, ""),
        "<>",
        "no character of the overlapping copies is left: {out}"
    );

    // The log sink.
    let dir = tempfile::tempdir().unwrap();
    let layout = runtime_folder(dir.path(), "rt");
    let stderr = Capture::default();
    let logger = Logger::new(Box::new(stderr.clone()));
    logger.open_file(&layout).unwrap();
    {
        let _default = tracing::subscriber::set_default(logger.clone());
        let json = json_escaped(KEY_S);
        tracing::warn!(
            debugged = ?KEY_S,
            shown = %KEY_S,
            prefix = &KEY_S[..18],
            "echoed {KEY_S:?} and {json} and {}",
            &KEY_S[n - 18..]
        );
    }
    let bytes = std::fs::read(layout.logs().join(LOG_FILE)).unwrap();
    free_of_key_s("the log file's bytes", &String::from_utf8_lossy(&bytes));
    for line in json_lines(&layout.logs().join(LOG_FILE)) {
        free_of_key_s("a log line's message", line["message"].as_str().unwrap());
        for (name, value) in line["fields"].as_object().unwrap() {
            free_of_key_s(
                &format!("the log field {name}"),
                value.as_str().unwrap_or_default(),
            );
        }
    }
    free_of_key_s("stderr", &stderr.text());

    // A provider's JSON error body with the key JSON-escaped in it.
    let body = format!(
        "{{\"error\":{{\"message\":\"invalid key {}\"}}}}",
        json_escaped(KEY_S)
    );
    for (which, kept) in error_bodies(401, &body).await {
        free_of_key_s(which, &kept);
        assert!(kept.contains("invalid key"), "{which}: {kept}");
    }
}

/// N1 (review C8): another process's rotation moves `agentic.log` away
/// (to `agentic.1.log`) while this logger holds it open. The next line
/// lands in the live `agentic.log` (reopened at the path, 0600), not in
/// the moved file.
#[test]
fn a_log_moved_by_another_rotation_is_reopened_at_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let layout = runtime_folder(dir.path(), "rt");
    let logger = Logger::new(Box::new(Capture::default()));
    logger.open_file(&layout).unwrap();
    let logs = layout.logs();
    {
        let _default = tracing::subscriber::set_default(logger.clone());
        tracing::info!("the first line, before the move");
    }
    std::fs::rename(logs.join(LOG_FILE), logs.join("agentic.1.log")).unwrap();
    {
        let _default = tracing::subscriber::set_default(logger.clone());
        tracing::info!("the second line, after the move");
    }
    let live = logs.join(LOG_FILE);
    assert!(live.exists(), "the live file is made again at its path");
    assert_eq!(mode(&live), 0o600);
    let live_text = std::fs::read_to_string(&live).unwrap();
    assert!(
        live_text.contains("the second line, after the move"),
        "the line lands in the live file: {live_text:?}"
    );
    let moved = std::fs::read_to_string(logs.join("agentic.1.log")).unwrap();
    assert!(moved.contains("the first line, before the move"), "{moved}");
    assert!(
        !moved.contains("the second line"),
        "nothing more goes to the moved file: {moved}"
    );
}

/// N1 (review C8): a rotation that fails (here `agentic.4.log` is a folder
/// with a file in it, so the oldest log cannot be dropped) does not stop
/// the logging or shift the files on every line: the lines after it land
/// in `agentic.log`, and `agentic.1.log` to `agentic.3.log` and the folder
/// are as they were.
#[test]
fn a_failed_rotation_keeps_writing_and_shifts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let layout = runtime_folder(dir.path(), "rt");
    let logs = layout.logs();
    std::fs::create_dir(&logs).unwrap();
    std::fs::set_permissions(&logs, std::fs::Permissions::from_mode(0o700)).unwrap();
    let filler_line = format!("{{\"filler\":\"{}\"}}\n", "x".repeat(1000));
    let mut filler = String::new();
    while (filler.len() as u64) < ROTATE_AT - 1500 {
        filler.push_str(&filler_line);
    }
    let write_private = |path: PathBuf, text: &str| {
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    };
    write_private(logs.join(LOG_FILE), &filler);
    for n in 1..=3 {
        write_private(
            logs.join(format!("agentic.{n}.log")),
            &format!("{{\"older\":{n}}}\n"),
        );
    }
    let blocker = logs.join("agentic.4.log");
    std::fs::create_dir(&blocker).unwrap();
    std::fs::write(blocker.join("keep.txt"), "kept\n").unwrap();

    let logger = Logger::new(Box::new(Capture::default()));
    logger.open_file(&layout).unwrap();
    {
        let _default = tracing::subscriber::set_default(logger.clone());
        for n in 0..8 {
            tracing::info!("after the failed rotation, line {n} {}", "y".repeat(300));
        }
    }
    // The line that met the failed rotation may be lost; every later one
    // lands in the live file (the filler leaves room for at most four).
    let live = std::fs::read_to_string(logs.join(LOG_FILE)).unwrap();
    for n in 5..8 {
        assert!(
            live.contains(&format!("after the failed rotation, line {n} ")),
            "line {n} lands in agentic.log"
        );
    }
    for n in 1..=3 {
        assert_eq!(
            std::fs::read_to_string(logs.join(format!("agentic.{n}.log"))).unwrap(),
            format!("{{\"older\":{n}}}\n"),
            "agentic.{n}.log is not shifted"
        );
    }
    assert!(blocker.is_dir());
    assert_eq!(
        std::fs::read_to_string(blocker.join("keep.txt")).unwrap(),
        "kept\n"
    );
}

/// N2 (review, CWE-59): a `logs` folder that is a symlink, or an
/// `agentic.log` that is a symlink, is refused by `open_file`: nothing is
/// written through it, and its target's content and mode are as they were
/// (never followed, never chmod'ed).
#[test]
fn a_symlinked_log_folder_or_file_is_refused_and_never_followed() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();

    // `logs` is a symlink to another folder (0755).
    let layout = runtime_folder(dir.path(), "rt-folder");
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o755)).unwrap();
    symlink(&elsewhere, layout.logs()).unwrap();
    let logger = Logger::new(Box::new(Capture::default()));
    assert!(
        logger.open_file(&layout).is_err(),
        "a symlinked logs folder is refused"
    );
    {
        let _default = tracing::subscriber::set_default(logger.clone());
        tracing::info!("never written through the link");
    }
    assert!(
        std::fs::read_dir(&elsewhere).unwrap().next().is_none(),
        "nothing is made in the link's target"
    );
    assert_eq!(mode(&elsewhere), 0o755, "the target's mode is unchanged");

    // `agentic.log` is a symlink to a file (0644) elsewhere.
    let layout = runtime_folder(dir.path(), "rt-file");
    std::fs::create_dir(layout.logs()).unwrap();
    std::fs::set_permissions(layout.logs(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let target = dir.path().join("target.txt");
    std::fs::write(&target, "untouched\n").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
    symlink(&target, layout.logs().join(LOG_FILE)).unwrap();
    let logger = Logger::new(Box::new(Capture::default()));
    assert!(
        logger.open_file(&layout).is_err(),
        "a symlinked agentic.log is refused"
    );
    {
        let _default = tracing::subscriber::set_default(logger.clone());
        tracing::info!("never written through the link");
    }
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "untouched\n");
    assert_eq!(mode(&target), 0o644, "the target's mode is unchanged");
}

/// N3 (review): a warning on stderr is one line with no control character:
/// an ANSI escape, a bell and a newline in its message or a field are
/// escaped, not passed to the terminal; its words stay.
#[test]
fn a_stderr_warning_is_one_line_with_no_control_characters() {
    let stderr = Capture::default();
    let logger = Logger::new(Box::new(stderr.clone()));
    {
        let _default = tracing::subscriber::set_default(logger.clone());
        tracing::warn!(
            detail = "field\nsecond\u{7}bell",
            "evil \u{1b}[31mred\u{1b}[0m text\nforged: line"
        );
    }
    let err = stderr.text();
    assert!(err.ends_with('\n'), "{err:?}");
    assert_eq!(err.matches('\n').count(), 1, "one line: {err:?}");
    let controls: Vec<char> = err
        .trim_end_matches('\n')
        .chars()
        .filter(|c| c.is_control())
        .collect();
    assert!(controls.is_empty(), "escaped: {controls:?} in {err:?}");
    for word in [
        "evil",
        "red",
        "text",
        "forged: line",
        "field",
        "second",
        "bell",
    ] {
        assert!(err.contains(word), "keeps `{word}`: {err:?}");
    }
}

/// N4 (review, C10): a value under 16 characters is never registered
/// (`MIN_REGISTERED` is 16), so a dummy key such as `lm-studio`, made into a
/// `SecretString` or registered, stays readable in `redact`, in an audit
/// target and to `holds_secret`; a 15-character value is kept and a
/// 16-character one is redacted.
#[test]
fn a_value_under_sixteen_characters_is_never_registered() {
    assert_eq!(MIN_REGISTERED, 16);
    let _dummy = SecretString::new("lm-studio".to_string());
    register("lm-studio");
    const FIFTEEN: &str = "c25fifteen-0123";
    const SIXTEEN: &str = "c25sixteen-01234";
    assert_eq!((FIFTEEN.len(), SIXTEEN.len()), (15, 16));
    register(FIFTEEN);
    register(SIXTEEN);

    assert_eq!(redact("model on lm-studio"), "model on lm-studio");
    assert!(!holds_secret("model on lm-studio"));
    assert_eq!(redact(&format!("a {FIFTEEN} b")), format!("a {FIFTEEN} b"));
    assert_eq!(redact(&format!("a {SIXTEEN} b")), "a [redacted] b");

    let dir = tempfile::tempdir().unwrap();
    let (store, _rt) = project_store(dir.path());
    store
        .writer()
        .exec(
            sys(),
            WriteCommand::Audit {
                action: "rule12.short".into(),
                target: "account lm-studio".into(),
                outcome: "ok".into(),
                hash: None,
                args: BTreeMap::new(),
            },
        )
        .unwrap();
    let (entries, _) = project_audit(&store);
    assert_eq!(
        entry(&entries, "rule12.short")["target"],
        "account lm-studio"
    );
}

/// N5 (review): an audit `args` object key that holds a key, and an
/// `Actor::Import { source }` that holds one, are redacted too, in both
/// chains, before the hash: the export holds neither key and verifies.
#[test]
fn audit_arg_keys_and_an_import_source_are_redacted() {
    let _registered = SecretString::new(KEY_C.to_string());
    let importer = Actor::Import {
        source: format!("an import from {KEY_C}"),
    };
    let args: BTreeMap<String, String> = [
        (format!("echo {KEY_C}"), "registered".to_string()),
        (format!("shape {KEY_A}"), "key-shaped".to_string()),
        ("account".to_string(), ACCOUNT_A.to_string()),
    ]
    .into_iter()
    .collect();

    let dir = tempfile::tempdir().unwrap();
    let (store, rt) = project_store(dir.path());
    store
        .writer()
        .exec(
            importer.clone(),
            WriteCommand::Audit {
                action: "rule12.keys".into(),
                target: "t".into(),
                outcome: "ok".into(),
                hash: None,
                args: args.clone(),
            },
        )
        .unwrap();
    let (entries, text) = project_audit(&store);
    let e = entry(&entries, "rule12.keys");
    assert_free_of("the project audit export", &text, &[KEY_A, KEY_C]);
    let stored = args_of(e);
    let keys: Vec<&String> = stored.as_object().unwrap().keys().collect();
    assert!(
        keys.iter().any(|k| k.as_str() == "echo [redacted]")
            && keys.iter().any(|k| k.as_str() == "shape [redacted]"),
        "{keys:?}"
    );
    assert_eq!(stored["account"], ACCOUNT_A);
    assert!(
        e["actor"].to_string().contains("[redacted]"),
        "the importer's source: {}",
        e["actor"]
    );
    am_store::verify_jsonl(text.as_bytes()).expect("the export verifies");
    drop(store);
    assert_no_file_holds(rt.dir(), &[KEY_A, KEY_C]);

    let home = tempfile::tempdir().unwrap();
    let places = am_app::runtime::Places::under(
        &home.path().join("Library/Application Support"),
        home.path(),
    );
    {
        let user =
            am_store::user::UserStore::locked(&places.user, Duration::from_secs(10)).unwrap();
        user.append_audit(AuditEvent {
            actor: importer,
            action: "rule12.keys".into(),
            target: "t".into(),
            outcome: "ok".into(),
            hash: None,
            args,
        })
        .unwrap();
    }
    let reader = am_store::user::UserReader::open(&places.user).unwrap();
    let mut out = Vec::new();
    reader.export_audit_jsonl(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_free_of("the user audit export", &text, &[KEY_A, KEY_C]);
    am_store::verify_jsonl(text.as_bytes()).expect("the user export verifies");
    drop(reader);
    assert_no_file_holds(places.user.dir(), &[KEY_A, KEY_C]);
}

/// I1, the same bound for another hostile run (found while writing I1,
/// tester 2026-11-26, for the manager's triage): 1 MiB of `-----BEGIN `
/// repeated with no line end, each one a PEM header the matcher looks
/// past to the end of its line.
#[test]
fn a_hostile_megabyte_of_pem_headers_redacts_within_a_fixed_bound() {
    let body = "-----BEGIN ".repeat(1024 * 1024 / 11);
    let (text, twin) = (body.clone(), prose(body.len()));
    // Story 3.12: timed against prose of the same size (`support/bounded.rs`).
    let out = bounded::linear_against(
        "redact of 1 MiB of PEM headers",
        move || redact(&text),
        move || drop(redact(&twin)),
    );
    assert!(out == body, "no private-key block is in it");
}

// ===================================================================
// Review round 2 (manager's triage, 2026-11-26): R1 and R3, written
// first (tester, 2026-11-26). R1's call-site rule is in
// `xtask/tests/check_deps.rs`, R2 in `rule_12_stream.rs`, R4 in
// `crates/am-testkit/tests/leak_scan.rs`.
// ===================================================================

/// R1: a request's `Authorization` value (`Bearer <key>`) is not registered
/// on its own; the key alone is (am-net read it). Round 2 registered the
/// header value too, so `Bearer ` (7 bytes) and the key's first 9
/// characters made a 16-byte piece of a registered value, an anchor from
/// which in-process code rebuilt a key a character at a time through
/// `holds_secret`. After a real keyed request (am-net's client on the
/// scripted seams), `Bearer ` and the key's first 8 to 15 characters is no
/// secret; the key is still found and redacted wherever it appears whole
/// or as a piece of 16 bytes or more.
#[tokio::test]
async fn a_bearer_header_value_is_not_registered_apart_from_its_key() {
    let wire = wire();
    let egress = am_net::NetEgress::with_seams(
        Arc::new(Directory::empty().account(ACCOUNT_C, endpoint("https", COMPAT_HOST, 443))),
        FakeSecretStore::with(ACCOUNT_C, KEY_C),
        am_testkit::CollectAudit::new(),
        am_net::Seams {
            resolver: wire.resolver.clone(),
            transport: wire.transport.clone(),
            limits: net::roomy(),
        },
    );
    let sent = egress
        .send(keyed(
            post(net::account(ACCOUNT_C), COMPAT_COMPLETIONS),
            AuthScheme::Bearer,
            ACCOUNT_C,
        ))
        .await;
    assert!(sent.is_ok(), "the request is sent: {:?}", sent.err());
    let hops = wire.transport.hops();
    assert_eq!(hops.len(), 1);
    assert_eq!(
        hops[0].header("authorization").as_deref(),
        Some(format!("Bearer {KEY_C}").as_str()),
        "the request carried the header value"
    );

    for k in 8..=15 {
        let probe = format!("Bearer {}", &KEY_C[..k]);
        assert!(
            !holds_secret(&probe),
            "`Bearer ` and the key's first {k} characters is no secret"
        );
        assert_eq!(redact(&probe), probe, "{k}");
    }
    assert!(
        holds_secret(&KEY_C[..16]),
        "a 16-byte piece of the key is found"
    );
    assert!(holds_secret(&format!("Bearer {}", &KEY_C[..16])));
    let header = redact(&format!("authorization: Bearer {KEY_C}"));
    assert!(header.contains(MARKER), "{header}");
    assert_free_of("the header value", &header, &[KEY_C]);
    let piece = redact(&format!("Bearer {} cut", &KEY_C[..16]));
    assert!(piece.contains(MARKER), "{piece}");
    assert_free_of("a 16-byte piece", &piece, &[KEY_C]);
}

/// R3 (N5): two `args` keys that both redact to `[redacted]` are both kept,
/// as `[redacted]` and `[redacted]#2`, each with its own value; nothing is
/// dropped, and the entry verifies, in both chains.
#[test]
fn audit_arg_keys_that_collide_after_redaction_are_both_kept() {
    let _registered = SecretString::new(KEY_C.to_string());
    let args: BTreeMap<String, String> = [
        (KEY_C.to_string(), "the first value".to_string()),
        (KEY_A.to_string(), "the second value".to_string()),
        ("account".to_string(), ACCOUNT_A.to_string()),
    ]
    .into_iter()
    .collect();
    let check = |e: &Value, text: &str, chain: &str| {
        let stored = args_of(e);
        let object = stored.as_object().unwrap();
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["[redacted]", "[redacted]#2", "account"],
            "{chain}: both colliding keys are kept"
        );
        let mut values: Vec<&str> = ["[redacted]", "[redacted]#2"]
            .iter()
            .map(|k| object[*k].as_str().unwrap())
            .collect();
        values.sort_unstable();
        assert_eq!(values, ["the first value", "the second value"], "{chain}");
        assert_free_of(chain, text, &[KEY_A, KEY_C]);
        am_store::verify_jsonl(text.as_bytes()).expect("the export verifies");
    };

    let dir = tempfile::tempdir().unwrap();
    let (store, _rt) = project_store(dir.path());
    store
        .writer()
        .exec(
            sys(),
            WriteCommand::Audit {
                action: "rule12.collide".into(),
                target: "t".into(),
                outcome: "ok".into(),
                hash: None,
                args: args.clone(),
            },
        )
        .unwrap();
    let (entries, text) = project_audit(&store);
    check(
        entry(&entries, "rule12.collide"),
        &text,
        "the project chain",
    );

    let home = tempfile::tempdir().unwrap();
    let places = am_app::runtime::Places::under(
        &home.path().join("Library/Application Support"),
        home.path(),
    );
    {
        let user =
            am_store::user::UserStore::locked(&places.user, Duration::from_secs(10)).unwrap();
        user.append_audit(AuditEvent {
            actor: sys(),
            action: "rule12.collide".into(),
            target: "t".into(),
            outcome: "ok".into(),
            hash: None,
            args,
        })
        .unwrap();
    }
    let reader = am_store::user::UserReader::open(&places.user).unwrap();
    let mut out = Vec::new();
    reader.export_audit_jsonl(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    let entries: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    check(entry(&entries, "rule12.collide"), &text, "the user chain");
}
