//! RULE-12 trust test (story 2.5, AD-17; matrix rows 19–21): the canary
//! leak scan. After the Account commands (`add`, `list`, `test`, a forced
//! error, `change`, `remove`) and an engine run whose step calls the real
//! Anthropic adapter on the real egress client, am-testkit's scanner reads
//! every file of the temporary app data dir, runtime folder and project
//! folder and finds no canary, in any form it knows (raw, base64 standard
//! and URL-safe at three alignments, hex in both cases, percent-encoded,
//! JSON-escaped, any 16-character fragment), and no key-shaped value. The
//! scan must have read at least one log file, the journal (`state.db` and
//! its `-wal`), the user store (`user.db`, its audit and History) and the
//! config files (project files and the user Accounts file; arch Open
//! Questions (7)). The scanner's positive control plants a canary in every
//! form and requires each one found, named by path, offset and form, never
//! by its value, so an empty scan is never taken for a pass.
//!
//! The same scanner runs over the owner's real folders as `just leak-scan`
//! (crates/am-testkit/tests/leak_scan.rs drives that command). Canaries
//! only; no network, no real model, no real Keychain. Written first
//! (tester, 2026-11-25): red because `am_testkit::leak_scan` and the log
//! sink do not exist, and today the journaled step output of a refused call
//! holds the key the server echoed.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod engine_rig;
#[path = "support/egress.rs"]
mod net;
#[path = "support/rule_12.rs"]
mod rule12;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_app::logging::{LOG_FILE, Logger};
use am_domain::{EgressClient, LlmProvider, SecretStore as _, SecretString};
use am_providers::AnthropicProvider;
use am_testkit::FakeSecretStore;
use am_testkit::leak_scan::{FRAGMENT, Finding, Form, Needle, Report, Scanner};
use net::{Directory, endpoint};
use rule12::*;
use tokio_util::sync::CancellationToken;

/// A stderr stand-in for the logger (its text is not checked here).
#[derive(Clone, Default)]
struct Sink;

impl std::io::Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The scanner for the three canaries and every known key shape.
fn canary_scanner() -> Scanner {
    Scanner::new(vec![
        Needle::new(KEY_A),
        Needle::new(KEY_C),
        Needle::new(KEY_Q),
    ])
}

/// An Anthropic adapter for `ACCOUNT_A` on the real egress client, its key
/// (`KEY_A`) in a fake Keychain, its hops on `wire`'s scripted transport.
fn anthropic_on(wire: &Wire) -> Arc<dyn LlmProvider> {
    anthropic_with(wire, KEY_A)
}

/// [`anthropic_on`] with `key` in the fake Keychain.
fn anthropic_with(wire: &Wire, key: &str) -> Arc<dyn LlmProvider> {
    let egress = am_net::NetEgress::with_seams(
        Arc::new(
            Directory::empty().account(ACCOUNT_A, endpoint("https", "api.anthropic.com", 443)),
        ),
        FakeSecretStore::with(ACCOUNT_A, key),
        am_testkit::CollectAudit::new(),
        am_net::Seams {
            resolver: wire.resolver.clone(),
            transport: wire.transport.clone(),
            limits: net::roomy(),
        },
    );
    Arc::new(AnthropicProvider::new(
        Arc::new(egress) as Arc<dyn EgressClient>,
        ACCOUNT_A,
    ))
}

/// One run of one step on `provider`, in `store`, under `logger`; the run
/// is logged as `agentic serve` or `run` would log it (its reason, when it
/// failed). Returns the run's reason, if any.
async fn run_one(
    store: &am_store::Store,
    provider: Arc<dyn LlmProvider>,
    logger: &Logger,
) -> String {
    let _default = tracing::subscriber::set_default(logger.clone());
    let plan = engine_rig::plan(vec![engine_rig::step("draft", provider)]);
    tracing::info!(account = ACCOUNT_A, workflow = %plan.workflow, "a run starts");
    let done = am_engine::run::run_plan(
        store,
        engine_rig::owner(),
        "manual",
        &plan,
        CancellationToken::new(),
    )
    .await;
    let reason = match &done {
        Ok(outcome) => outcome.reason.clone().unwrap_or_default(),
        Err(e) => e.to_string(),
    };
    if !reason.is_empty() {
        tracing::warn!(reason = %reason, "the run failed: {reason}");
    }
    reason
}

/// Every text a journal holds: run, step, call and Inbox rows, the prompt
/// parts, the step inputs and the audit export, as one string.
fn journal_text(db: &Path) -> String {
    format!("{:?}", engine_rig::journal(db))
}

/// Whether the report read a file whose name is `name`, or that sits in
/// a folder named `folder` (when given).
fn read_one(report: &Report, name: &str, folder: Option<&str>) -> bool {
    report.files.iter().any(|f| {
        f.file_name().is_some_and(|n| n == name)
            && folder.is_none_or(|d| {
                f.parent()
                    .and_then(|p| p.file_name())
                    .is_some_and(|p| p == d)
            })
    })
}

/// Rows 19 and 20: the whole canary flow leaves no key in any file.
///
/// Two Accounts are added (`anthropic-canary` with `KEY_A`, `compat-canary`
/// with `KEY_C`), listed and tested; a test answered 401 with `KEY_A` and
/// `KEY_Q` in the body is refused; `compat-canary` is moved to a new
/// address and tested there, then removed. The project is opened, a log
/// file is open on its runtime folder, and an engine run calls the real
/// Anthropic adapter on the real egress client (a recorded reply), then a
/// second run is refused with 401 and `KEY_A` in the body. With the
/// project still open (so the journal's `-wal` is there), the scan of the
/// app data dir, the runtime base and the project folder finds nothing for
/// any canary in any form, and no key shape, and it read a log file,
/// `state.db`, `state.db-wal`, `user.db`, `accounts.yaml` and
/// `company.yaml`.
#[tokio::test]
async fn a_canary_account_leaves_no_key_in_logs_journal_audit_or_config() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire().answering();
    let _other_key = SecretString::new(KEY_Q.to_string());
    let mut printed = Vec::new();

    let (_, ran) = add_anthropic(&env, &keychain, &wire).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    printed.push(ran.all());
    let (_, ran) = add_compat(&env, &keychain, &wire).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    printed.push(ran.all());
    for args in [
        vec!["list"],
        vec!["test", ACCOUNT_A],
        vec!["test", ACCOUNT_C, "--model", "example-model"],
    ] {
        let ran = Kit::piped(&keychain).run(&env, &wire, &args).await;
        assert_eq!(ran.code, 0, "{args:?}: {}", ran.all());
        printed.push(ran.all());
    }

    // A forced error that echoes keys.
    wire.transport.on(
        ANTHROPIC_MESSAGES,
        error(401, &format!("invalid x-api-key {KEY_A}; also {KEY_Q}")),
    );
    let ran = Kit::piped(&keychain)
        .run(&env, &wire, &["test", ACCOUNT_A])
        .await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    printed.push(ran.all());
    wire.transport
        .on(ANTHROPIC_MESSAGES, sse("anthropic/c1_count_stream.sse"));

    // Change, test there, remove.
    let ran = Kit::typing(&keychain, &[ACCOUNT_C, "yes"])
        .run(
            &env,
            &wire,
            &["change", ACCOUNT_C, "--base-url", COMPAT_URL_2],
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    printed.push(ran.all());
    let ran = Kit::piped(&keychain)
        .run(
            &env,
            &wire,
            &["test", ACCOUNT_C, "--model", "example-model"],
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    printed.push(ran.all());
    // Story 4.52: the removal deletes the key and never reads it.
    let kit = Kit::typing(&keychain, &[ACCOUNT_C, "yes"]);
    let ran = kit.run(&env, &wire, &["remove", ACCOUNT_C]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        kit.store.calls(),
        vec![format!("exists:{ACCOUNT_C}"), format!("delete:{ACCOUNT_C}")]
    );
    assert!(stored(&keychain, ACCOUNT_C).is_none(), "the entry is gone");
    printed.push(ran.all());

    // An engine run on the real adapter, then a refused one.
    let opened = env.open();
    let logger = Logger::new(Box::new(Sink));
    logger.open_file(&opened.layout).unwrap();
    // A recorded reply that ends its turn (`end_turn`): c1_count_stream.sse
    // is cut before its stop, which the engine fails as an unfinished turn
    // (manager-approved test fix, 2026-11-26).
    wire.transport
        .on(ANTHROPIC_MESSAGES, sse("anthropic/c4_notes_txt.sse"));
    let ok = run_one(&opened.store, anthropic_on(&wire), &logger).await;
    assert!(ok.is_empty(), "the first run succeeds: {ok}");
    wire.transport.on(
        ANTHROPIC_MESSAGES,
        error(401, &format!("{{\"error\":\"invalid x-api-key {KEY_A}\"}}")),
    );
    let failed = run_one(&opened.store, anthropic_on(&wire), &logger).await;
    assert!(
        failed.contains("401"),
        "the second run is refused: {failed}"
    );
    assert_free_of("the run's reason", &failed, &[KEY_A, KEY_C, KEY_Q]);
    assert_free_of(
        "the journal",
        &journal_text(&opened.layout.state_db()),
        &[KEY_A, KEY_C, KEY_Q],
    );

    // The scan, with the project open.
    let report = canary_scanner()
        .scan_paths(&env.scan_roots())
        .expect("the scan reads every file");
    assert!(
        report.findings.is_empty(),
        "no canary and no key shape in any file: {:#?}",
        report.findings
    );
    for (name, folder) in [
        (LOG_FILE, Some("logs")),
        ("state.db", None),
        ("state.db-wal", None),
        ("user.db", None),
        ("accounts.yaml", None),
        ("company.yaml", None),
    ] {
        assert!(
            read_one(&report, name, folder),
            "the scan read {name}: {:#?}",
            report.files
        );
    }
    assert!(report.bytes > 0);
    drop(opened);

    // And the commands' output.
    let scanner = canary_scanner();
    for text in &printed {
        let found = scanner.scan_bytes(text.as_bytes());
        assert!(found.is_empty(), "a command's output: {found:?}");
    }
}

/// The key `anthropic-canary` gets when its key is replaced (story 4.48).
const KEY_ROTATED: &str = "sk-ant-api03-c25canaryR-fedcba9876543210FEDCBA";

/// Story 4.48 (AD-15 *Key replacement*, AD-17, AD-25): `change
/// anthropic-canary --new-key` after a run on the old key and before one
/// on the new, each answered once with a refusal that echoes its key; also
/// a replacement refused for its shape. With the project still open, the
/// scan with the old and then the new key as needle finds neither in the
/// logs, the journal, History, the audit log or the config files, and
/// neither is in the output.
#[tokio::test]
async fn a_replaced_key_and_its_replacement_are_nowhere_after_the_rotation() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire().answering();
    let mut printed = Vec::new();
    let (_, ran) = add_anthropic(&env, &keychain, &wire).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    printed.push(ran.all());

    let opened = env.open();
    let logger = Logger::new(Box::new(Sink));
    logger.open_file(&opened.layout).unwrap();
    let run_refused = async |key: &str| {
        wire.transport.on(
            ANTHROPIC_MESSAGES,
            error(401, &format!("invalid x-api-key {key}")),
        );
        let reason = run_one(&opened.store, anthropic_with(&wire, key), &logger).await;
        assert!(reason.contains("401"), "the run is refused: {reason}");
        reason
    };
    printed.push(run_refused(KEY_A).await);

    let args = ["change", ACCOUNT_A, "--new-key"];
    let pasted = format!("{KEY_ROTATED} \"{KEY_A}\"");
    let kit = Kit::typing(&keychain, &[ACCOUNT_A, "yes", &pasted]);
    let ran = kit.run(&env, &wire, &args).await;
    assert_eq!(ran.code, 1, "refused for its shape");
    printed.push(ran.all());

    let kit = Kit::typing(&keychain, &[ACCOUNT_A, "yes", KEY_ROTATED]);
    let ran = kit.run(&env, &wire, &args).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    printed.push(ran.all());
    assert_eq!(
        kit.store.calls(),
        vec![format!("delete:{ACCOUNT_A}"), format!("set:{ACCOUNT_A}")],
        "the old key is never read"
    );
    assert!(stored(&keychain, ACCOUNT_A).as_deref() == Some(KEY_ROTATED));

    printed.push(run_refused(KEY_ROTATED).await);
    for args in [vec!["test", ACCOUNT_A], vec!["list"]] {
        let ran = Kit::piped(&keychain).run(&env, &wire, &args).await;
        printed.push(ran.all());
    }

    for (which, key) in [("old", KEY_A), ("new", KEY_ROTATED)] {
        let scanner = Scanner::new(vec![Needle::new(key)]);
        let report = scanner
            .scan_paths(&env.scan_roots())
            .expect("the scan reads every file");
        assert!(
            report.findings.is_empty(),
            "the {which} key is in a file: {:#?}",
            report.findings
        );
        for name in [LOG_FILE, "state.db", "user.db", "accounts.yaml"] {
            assert!(read_one(&report, name, None), "the scan read {name}");
        }
        for text in &printed {
            let found = scanner.scan_bytes(text.as_bytes());
            assert!(found.is_empty(), "the {which} key is printed: {found:?}");
        }
        assert_free_of(
            "the journal",
            &journal_text(&opened.layout.state_db()),
            &[key],
        );
        assert_free_of("the user audit log", &env.user_audit(), &[key]);
    }
    drop(opened);
}

/// Story 4.52 (AD-15 *Remove*, AD-17, AD-25): an Account removed after a run
/// that was refused with its key echoed, and removed again with `--keep-key`
/// after the key was added once more. With the project still open, the scan
/// with that key as needle finds it in no log, journal, History, audit or
/// config file, and it is in no output; the removal never read it.
#[tokio::test]
async fn a_removed_accounts_key_is_nowhere_after_the_removal() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire().answering();
    let mut printed = Vec::new();
    let opened = env.open();
    let logger = Logger::new(Box::new(Sink));
    logger.open_file(&opened.layout).unwrap();

    for keep in [false, true] {
        let (_, ran) = add_anthropic(&env, &keychain, &wire).await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        printed.push(ran.all());
        wire.transport.on(
            ANTHROPIC_MESSAGES,
            error(401, &format!("invalid x-api-key {KEY_A}")),
        );
        let reason = run_one(&opened.store, anthropic_on(&wire), &logger).await;
        assert!(reason.contains("401"), "the run is refused: {reason}");
        printed.push(reason);

        // The key typed where the id is asked is refused and not repeated.
        let mut args = vec!["remove", ACCOUNT_A];
        let mut calls = vec![format!("exists:{ACCOUNT_A}"), format!("delete:{ACCOUNT_A}")];
        if keep {
            args.push("--keep-key");
            calls.clear();
        }
        for (typed, code) in [([KEY_A, "yes"], 1), ([ACCOUNT_A, "yes"], 0)] {
            let kit = Kit::typing(&keychain, &typed);
            let ran = kit.run(&env, &wire, &args).await;
            assert_eq!(ran.code, code, "{keep}");
            printed.push(ran.all());
            let expected = if code == 0 { calls.clone() } else { Vec::new() };
            assert_eq!(kit.store.calls(), expected, "{keep}");
        }
        assert_eq!(stored(&keychain, ACCOUNT_A).is_some(), keep);
    }

    // Story 4.53: `list` flags the kept key by its entry's name, and an
    // entry whose name is itself that key without repeating it.
    keychain
        .set(KEY_A, SecretString::new(KEY_A.to_string()))
        .unwrap();
    let kit = Kit::piped(&keychain);
    let ran = kit.run(&env, &wire, &["list"]).await;
    assert_eq!(ran.code, 0);
    assert!(ran.out.contains(&format!("  '{ACCOUNT_A}'\n")));
    assert_eq!(ran.out.matches("\n  '").count(), 2, "both are flagged");
    assert_eq!(kit.store.calls(), Vec::<String>::new(), "no entry is read");
    printed.push(ran.all());

    let scanner = Scanner::new(vec![Needle::new(KEY_A)]);
    let report = scanner
        .scan_paths(&env.scan_roots())
        .expect("the scan reads every file");
    assert!(report.findings.is_empty(), "{:#?}", report.findings);
    for name in [LOG_FILE, "state.db", "user.db", "accounts.yaml"] {
        assert!(read_one(&report, name, None), "the scan read {name}");
    }
    for text in &printed {
        let found = scanner.scan_bytes(text.as_bytes());
        assert!(found.is_empty(), "the key is printed: {found:?}");
    }
    let journal = journal_text(&opened.layout.state_db());
    assert_free_of("the journal", &journal, &[KEY_A]);
    assert_free_of("the user audit log", &env.user_audit(), &[KEY_A]);
    drop(opened);
}

/// The spike's journaled run executor (`am_engine::journal`, AD-8): one
/// step, `draft`, priced free in USD.
fn one_step_journaled() -> am_engine::journal::LinearWorkflow {
    am_engine::journal::LinearWorkflow {
        workflow: "wf".into(),
        steps: vec!["draft".into()],
        model: "example-model".into(),
        max_output_tokens: 64,
        price: am_domain::money::CallPrice {
            input_micro_usd_per_mtok: 0,
            output_micro_usd_per_mtok: 0,
            local: false,
        },
        money: am_engine::run::RunMoney {
            rate: am_domain::money::Rate {
                currency: "USD".into(),
                company_micro_per_usd: Some(1_000_000),
                snapshot: "test".into(),
                prices_updated: None,
            },
            timezone: jiff::tz::TimeZone::UTC,
            week_start: jiff::civil::Weekday::Monday,
            budgets: Default::default(),
        },
        system: am_domain::Instruction::authored("You are a step in a test workflow."),
        step_prompt: |step_key, workflow| {
            am_domain::Instruction::authored(format!(
                "Step {step_key} of workflow {workflow}. Reply with one short line."
            ))
        },
    }
}

/// Row 19, the refusal: a run whose step's call is answered 401 with
/// `KEY_A` in the body fails, on both of am-engine's executors.
///
/// - The journaled run executor (`am_engine::journal::drive_run`, which
///   journals a failed call's error as the step's output; plan Problem,
///   `journal.rs` L258-L276): the failed step's output names the refusal
///   (HTTP 401) and shows `[redacted]`.
/// - The workflow driver (`am_engine::run::run_plan`, which keeps no failed
///   output and returns the run's reason): the reason names HTTP 401 in the
///   engine's own words and carries no provider text at all (story 3.8,
///   DR-131), and the log line that carries it holds no key.
///
/// No journal table, log line or file holds the key, whole or as a
/// fragment.
#[tokio::test]
async fn a_failed_run_journals_the_refusal_without_the_key() {
    let env = rule12::env();
    let wire = wire();
    wire.transport.on(
        ANTHROPIC_MESSAGES,
        error(
            401,
            &format!(
                "{{\"type\":\"error\",\"error\":{{\"message\":\"invalid x-api-key {KEY_A}\"}}}}"
            ),
        ),
    );
    let opened = env.open();
    let db = opened.layout.state_db();
    let logger = Logger::new(Box::new(Sink));
    logger.open_file(&opened.layout).unwrap();

    // The journaled run executor.
    let wf = one_step_journaled();
    let writer = opened.store.writer();
    let run = am_engine::journal::create_run(&writer, engine_rig::owner(), &wf, "manual").unwrap();
    let done = am_engine::journal::drive_run(
        &db,
        &writer,
        anthropic_on(&wire),
        &wf,
        &run,
        CancellationToken::new(),
    )
    .await;
    let words = match &done {
        Ok(status) => status.clone(),
        Err(e) => e.to_string(),
    };
    assert!(done.is_err(), "the run fails: {words}");
    assert_free_of("the run's error", &words, &[KEY_A]);
    assert_eq!(wire.transport.hops().len(), 1, "one call was made");
    let j = engine_rig::journal(&db);
    let step = j
        .steps
        .iter()
        .find(|s| s.step_key == "draft")
        .expect("the step's row")
        .clone();
    assert_eq!(step.status, "failed", "{step:?}");
    let output = step.output.clone().unwrap_or_default();
    assert!(
        output.contains("401"),
        "the output names the refusal: {output}"
    );
    assert!(output.contains(REDACTED), "and shows [redacted]: {output}");
    assert_free_of("the step output", &output, &[KEY_A]);

    // The workflow driver.
    let reason = run_one(&opened.store, anthropic_on(&wire), &logger).await;
    assert!(reason.contains("HTTP 401"), "{reason}");
    assert!(
        !reason.contains("invalid x-api-key") && !reason.contains("\"error\""),
        "DR-131, no provider body in the reason: {reason}"
    );
    assert_free_of("the run's reason", &reason, &[KEY_A]);

    assert_free_of("the journal", &journal_text(&db), &[KEY_A]);
    let log = std::fs::read(opened.layout.logs().join(LOG_FILE)).unwrap();
    bytes_free_of("the log", &log, &[KEY_A]);
    let logged = String::from_utf8_lossy(&log);
    assert!(
        logged.contains("HTTP 401") && !logged.contains("invalid x-api-key"),
        "the logged reason names the refusal in the engine's words"
    );
    drop(writer);
    drop(opened);
    let report = canary_scanner()
        .scan_paths(&env.scan_roots())
        .expect("the scan reads every file");
    assert!(report.findings.is_empty(), "{:#?}", report.findings);
}

/// Row 21: the scanner's positive control. `KEY_C` planted raw, in a
/// SQLite row, as base64 (standard with padding and URL-safe without, at
/// each of three alignments), as hex in lower and upper case, and as a
/// lone 16-character fragment; `KEY_Q` (which encoding changes) planted
/// percent-encoded and JSON-escaped; `KEY_A` planted where only the
/// key-shape pass can find it (with no needle). Each is found in its file
/// with its form; a raw plant's offset is exact; a clean file has no
/// finding; and no finding, no report and no Debug text holds a value.
#[test]
fn the_scanner_finds_a_planted_canary_in_every_form() {
    assert_eq!(FRAGMENT, 16);
    for (form, name) in [
        (Form::Raw, "raw"),
        (Form::Base64, "base64"),
        (Form::Hex, "hex"),
        (Form::Percent, "percent"),
        (Form::Json, "json"),
        (Form::Fragment, "fragment"),
        (Form::KeyShape, "key-shape"),
    ] {
        assert_eq!(form.name(), name);
        assert_eq!(form.to_string(), name);
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let plant = |name: &str, bytes: Vec<u8>| -> PathBuf {
        let path = root.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let c = KEY_C.as_bytes();
    let mut planted: Vec<(PathBuf, Form)> = vec![
        (
            plant("raw.txt", format!("pad:{KEY_C}:end").into_bytes()),
            Form::Raw,
        ),
        (plant("hex-lower.txt", hex_lower(c).into_bytes()), Form::Hex),
        (plant("hex-upper.txt", hex_upper(c).into_bytes()), Form::Hex),
        (
            plant(
                "fragment.txt",
                format!("x {} y", &KEY_C[12..12 + FRAGMENT]).into_bytes(),
            ),
            Form::Fragment,
        ),
        (
            plant("percent.txt", percent(KEY_Q).into_bytes()),
            Form::Percent,
        ),
        (
            plant(
                "json.json",
                format!("{{\"v\":\"{}\"}}", json_escaped(KEY_Q)).into_bytes(),
            ),
            Form::Json,
        ),
    ];
    for (n, prefix) in [b"".as_slice(), b"x", b"xy"].into_iter().enumerate() {
        let mut bytes = prefix.to_vec();
        bytes.extend_from_slice(c);
        planted.push((
            plant(
                &format!("base64-std-{n}.txt"),
                base64_std(&bytes).into_bytes(),
            ),
            Form::Base64,
        ));
        planted.push((
            plant(
                &format!("base64-url-{n}.txt"),
                base64_url(&bytes).into_bytes(),
            ),
            Form::Base64,
        ));
    }
    let db = root.join("rows.db");
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute("CREATE TABLE t (v TEXT)", []).unwrap();
        conn.execute("INSERT INTO t (v) VALUES (?1)", [format!("row {KEY_C}")])
            .unwrap();
    }
    planted.push((db, Form::Raw));
    let clean = plant(
        "clean.txt",
        b"nothing secret here, c25 plain words".to_vec(),
    );

    let report = Scanner::new(vec![Needle::new(KEY_C), Needle::new(KEY_Q)])
        .scan_paths(&[root.to_path_buf()])
        .unwrap();
    let in_file = |path: &Path| -> Vec<&Finding> {
        report.findings.iter().filter(|f| f.path == path).collect()
    };
    for (path, form) in &planted {
        let found = in_file(path);
        assert!(
            found.iter().any(|f| f.form == *form),
            "{}: {form} not found: {found:?}",
            path.display()
        );
        let size = std::fs::metadata(path).unwrap().len();
        assert!(found.iter().all(|f| f.offset < size), "{found:?}");
    }
    let raw = &planted[0].0;
    assert!(
        in_file(raw)
            .iter()
            .any(|f| f.form == Form::Raw && f.offset == 4),
        "the raw plant is at offset 4: {:?}",
        in_file(raw)
    );
    assert!(in_file(&clean).is_empty(), "{:?}", in_file(&clean));
    assert!(report.files.contains(&clean), "every file is read");
    assert_eq!(
        report.files.len(),
        planted.len() + 1,
        "each file once: {:#?}",
        report.files
    );
    let shown = format!("{report:?} {:?}", report.findings);
    assert_free_of("the report", &shown, &[KEY_C, KEY_Q]);
    for f in &report.findings {
        assert_free_of("a finding", &f.to_string(), &[KEY_C, KEY_Q]);
        assert!(f.to_string().contains(f.form.name()), "{f}");
    }

    // The key-shape pass, with no needle at all.
    let shaped = plant(
        "shaped.log",
        format!("{{\"echo\":\"{KEY_A}\"}}").into_bytes(),
    );
    let report = Scanner::patterns_only()
        .scan_paths(&[root.to_path_buf()])
        .unwrap();
    let found: Vec<&Finding> = report
        .findings
        .iter()
        .filter(|f| f.path == shaped)
        .collect();
    assert!(
        found
            .iter()
            .any(|f| f.form == Form::KeyShape && f.offset == 9),
        "{found:?}"
    );
    assert_free_of("the patterns-only report", &format!("{report:?}"), &[KEY_A]);
    // KEY_C has no known shape: the patterns-only pass does not see it.
    assert!(
        report.findings.iter().all(|f| f.path != *raw),
        "{:?}",
        report.findings
    );

    // In memory too (a command's output).
    let scanner = Scanner::new(vec![Needle::new(KEY_C)]);
    assert_eq!(
        scanner.scan_bytes(format!("ab{KEY_C}").as_bytes()),
        vec![(2, Form::Raw)]
    );
    assert!(scanner.scan_bytes(b"clean text").is_empty());
}
