//! Epic 3 story 8 at the outermost surface (AD-8, AD-9, AD-19, AD-25;
//! DR-110, DR-131): `agentic run` and `agentic status` in process through
//! `am_app::cli::{run, status}` with the tests' `fixed` providers, one per
//! Account, on a project written here: seat `alpha` on `local-lmstudio ›
//! example-local` with the fallback `local-ollama › example-small`, and
//! seat `solo` on `local-lmstudio › example-local` with none. The plan's
//! acceptance criteria 1 to 5 and 8; story 2.6's `fallback_audit.rs` (the
//! wrapper's sink) is superseded by the engine's own `model.fallback_used`
//! entry, checked here in the project's audit log.
//!
//! What these tests pin, beyond `run_cli.rs`:
//!
//! ```text
//! RunContext { .., limits: Arc<am_engine::limits::ExecLimits> }   // one registry per process
//! `agentic status`: under each attempt, each left try's run-log line
//!     ("<from> timed out at this Account's call limit of 10 minutes; used fallback <to>.", "<display> failed (HTTP 503);
//!     retried in 1 s (try 2 of 3).")
//! ```
//!
//! The scripted provider and the pinned jitters are am-engine's story 3.8
//! rig (`crates/am-engine/tests/common`). Paused tokio time, no network,
//! no real model. Written before the chain exists (tester, 2026-12-01).
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../../am-engine/tests/common/mod.rs"]
mod chain;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{RunContext, fixed, status};
use am_app::runtime::Places;
use am_config::ModelRef;
use am_domain::{InboxKind, LlmProvider, RuntimeLayout};
use am_engine::limits::ExecLimits;
use am_store::{CallRow, InboxItemRow, LedgerRow, Reader, RunRow};
use am_testkit::{FakeProjectIdentity, FakeTerminal};
use chain::{Act, Ceiling, Scripted, Zero, http, http_body, limits_with, ok};
use first_load::run;
use tokio::time::Instant;

const CLOCK: &str = "2026-12-01T09:00:00Z";
const LM_STUDIO: &str = "LM Studio › example-local";
const OLLAMA: &str = "Ollama › example-small";

struct Env {
    dir: tempfile::TempDir,
    places: Places,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env { dir, places }
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[derive(Debug)]
struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl Ran {
    fn all(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }

    /// The id and status of the `run <id> <status>` line.
    fn run_line(&self) -> (String, String) {
        let line = self
            .out
            .lines()
            .find(|l| l.starts_with("run "))
            .unwrap_or_else(|| panic!("no run line: {}", self.all()));
        let w: Vec<&str> = line.split_whitespace().collect();
        (w[1].to_string(), w[2].to_string())
    }
}

impl Env {
    /// The project: `alpha` with one fallback, `solo` with none; the
    /// workflows `hello` (on alpha) and `solo` (on solo), one step each.
    fn project(&self) -> PathBuf {
        let root = self.dir.path().join("projects").join("chain");
        for (rel, text) in [
            (
                "company.yaml",
                "schema_version: 2\nname: Chain\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n",
            ),
            (
                "seats/alpha.md",
                "---\nschema_version: 2\nname: Alpha\nrole: Writer\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\nfallback:\n  - account: local-ollama\n    model: example-small\n---\nAnswer briefly.\n",
            ),
            (
                "seats/solo.md",
                "---\nschema_version: 2\nname: Solo\nrole: Writer\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nAnswer briefly.\n",
            ),
            (
                "workflows/hello.yaml",
                "schema_version: 2\nname: Hello\nteam: core\nsteps:\n  - id: only\n    seat: alpha\n    instruction: Count from one to three.\n    limits: { wall_clock: 30m }\n",
            ),
            (
                "workflows/solo.yaml",
                "schema_version: 2\nname: Solo\nteam: core\nsteps:\n  - id: only\n    seat: solo\n    instruction: Count from one to three.\n",
            ),
        ] {
            write(&root, rel, text);
        }
        root.canonicalize().unwrap()
    }

    async fn run(
        &self,
        root: &Path,
        workflow: &str,
        lmstudio: &Arc<Scripted>,
        ollama: &Arc<Scripted>,
        limits: Arc<ExecLimits>,
    ) -> Ran {
        let (lm, ol) = (lmstudio.clone(), ollama.clone());
        let providers: am_app::cli::Providers =
            Arc::new(move |m: &ModelRef| match m.account.as_str() {
                "local-lmstudio" => Ok(lm.clone() as Arc<dyn LlmProvider>),
                "local-ollama" => Ok(ol.clone() as Arc<dyn LlmProvider>),
                other => Err(format!("no provider for {other}")),
            });
        let ctx = RunContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: fixed(providers),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits,
            raw_stream: None,
        };
        let argv = vec![
            workflow.to_string(),
            "--project".to_string(),
            root.to_string_lossy().into_owned(),
        ];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn status(&self, root: &Path) -> Ran {
        let argv = vec!["--project".to_string(), root.to_string_lossy().into_owned()];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = status(&argv, &self.places, &mut out, &mut err);
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn reader(&self, root: &Path) -> Reader {
        let id = am_config::read_company(root).unwrap().project_id.unwrap();
        let layout: RuntimeLayout = self.places.base.project(&id);
        Reader::open(&layout.state_db()).unwrap()
    }

    fn run_row(&self, root: &Path, run: &str) -> RunRow {
        self.reader(root).run(run).unwrap().unwrap()
    }

    fn calls(&self, root: &Path, run: &str) -> Vec<CallRow> {
        self.reader(root).calls_for_run(run).unwrap()
    }

    fn ledger(&self, root: &Path, run: &str) -> Vec<LedgerRow> {
        self.reader(root).ledger_for_run(run).unwrap()
    }

    fn items(&self, root: &Path, run: &str) -> Vec<InboxItemRow> {
        self.reader(root).inbox_items(run).unwrap()
    }

    fn audit(&self, root: &Path) -> String {
        let mut out = Vec::new();
        self.reader(root).export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }
}

/// AC 8: every call of the run settled once, one ledger entry each.
fn assert_settled_once(env: &Env, root: &Path, run: &str) {
    let calls = env.calls(root, run);
    let ledger = env.ledger(root, run);
    assert_eq!(ledger.len(), calls.len());
    let audit = env.audit(root);
    for c in &calls {
        assert!(c.settled, "{c:#?}");
        let target = format!("\"target\":\"{}\"", c.id);
        let n = audit
            .lines()
            .filter(|l| l.contains(&target))
            .filter(|l| {
                l.contains("\"action\":\"model_call.settled")
                    || l.contains("\"action\":\"model_call.lost\"")
            })
            .count();
        assert_eq!(n, 1, "call {} settles once", c.id);
    }
}

/// The lines of `status` from the line holding `run` to the next run line.
fn block_of(status: &str, run: &str) -> Vec<String> {
    let mut lines = status.lines().skip_while(|l| !l.starts_with(run));
    let mut out = vec![lines.next().expect("the run's line").to_string()];
    out.extend(lines.take_while(|l| l.starts_with(' ')).map(str::to_string));
    out
}

/// AC 1: link 0 times out (paused time, past its local Account's 10 minutes,
/// story 4.25): the run succeeds on link 1; `agentic status` shows "<link 0>
/// timed out at this Account's call limit of 10 minutes; used fallback
/// <link 1>." under the attempt; the project's audit log holds one
/// `model.fallback_used` entry (the engine's, on the seat, `switched`) and
/// its chain verifies; two ledger entries, one per link, each at its own
/// link's (local) price.
#[tokio::test(start_paused = true)]
async fn a_timeout_switches_to_the_fallback_and_status_shows_the_line() {
    let env = env();
    let root = env.project();
    let lm = Scripted::new("local-lmstudio", vec![Act::Hang]);
    let ol = Scripted::new("local-ollama", vec![ok("one two three")]);

    let ran = env.run(&root, "hello", &lm, &ol, limits_with(Zero)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let (run_id, status) = ran.run_line();
    assert_eq!(status, "succeeded");
    assert_eq!((lm.calls(), ol.calls()), (1, 1));
    let shown = env.status(&root);
    assert_eq!(shown.code, 0, "{}", shown.all());
    let block = block_of(&shown.out, &run_id);
    let want = format!(
        "{LM_STUDIO} timed out at this Account's call limit of 10 minutes; used fallback {OLLAMA}."
    );
    let at_attempt = block
        .iter()
        .position(|l| l.trim_start().starts_with("only  attempt 1"))
        .unwrap_or_else(|| panic!("the attempt line: {block:#?}"));
    let at_line = block
        .iter()
        .position(|l| l.trim() == want)
        .unwrap_or_else(|| panic!("{want:?} in {block:#?}"));
    assert!(at_line > at_attempt, "under the attempt: {block:#?}");
    let entries = env
        .reader(&root)
        .audit_args("model.fallback_used", "alpha")
        .unwrap();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["from_account"], "local-lmstudio");
    assert_eq!(entries[0]["to_account"], "local-ollama");
    assert_eq!(entries[0]["reason"], "timeout");
    let audit = env.audit(&root);
    let line = audit
        .lines()
        .find(|l| l.contains("\"action\":\"model.fallback_used\""))
        .unwrap();
    assert!(line.contains("\"outcome\":\"switched\"") && line.contains("\"component\":\"engine\""));
    assert_eq!(env.reader(&root).verify_audit_chain().unwrap(), None);
    let calls = env.calls(&root, &run_id);
    assert_eq!(
        calls.iter().map(|c| c.account.clone()).collect::<Vec<_>>(),
        vec![Some("local-lmstudio".into()), Some("local-ollama".into())]
    );
    let ledger = env.ledger(&root, &run_id);
    assert_eq!(ledger.len(), 2);
    assert!(ledger.iter().all(|l| l.local == Some(true)), "{ledger:#?}");
    assert_settled_once(&env, &root, &run_id);
}

/// AC 2: link 0 answers 503, 503, then OK: three tries on link 0, the waits
/// within the jitter's bounds (here at its ceiling: 1 s, then 2 s); three
/// settled entries; `agentic status` shows the two "retried" lines.
#[tokio::test(start_paused = true)]
async fn retries_twice_then_succeeds() {
    let env = env();
    let root = env.project();
    let lm = Scripted::new("local-lmstudio", vec![http(503), http(503), ok("done")]);
    let ol = Scripted::new("local-ollama", vec![ok("never")]);
    let t0 = Instant::now();

    let ran = env
        .run(&root, "hello", &lm, &ol, limits_with(Ceiling))
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let (run_id, _) = ran.run_line();
    let starts = lm.starts(t0);
    assert_eq!(starts.len(), 3);
    assert!(starts[1] - starts[0] <= Duration::from_secs(1));
    assert!(starts[2] - starts[1] <= Duration::from_secs(2));
    assert_eq!(ol.calls(), 0);
    assert_eq!(env.ledger(&root, &run_id).len(), 3);
    let block = block_of(&env.status(&root).out, &run_id).join("\n");
    assert!(
        block.contains(&format!(
            "{LM_STUDIO} failed (HTTP 503); retried in 1 s (try 2 of 3)."
        )),
        "{block}"
    );
    assert!(block.contains("retried in 2 s (try 3 of 3)."), "{block}");
    assert_settled_once(&env, &root, &run_id);
}

/// AC 3 and row 18: 503 forever with no fallback: the run fails after
/// three tries; one Failure item, open, whose words name the next action;
/// `agentic status` shows it; no provider body text anywhere.
#[tokio::test(start_paused = true)]
async fn transient_forever_without_a_fallback_fails_with_a_failure_item() {
    const CANARY: &str = "cli-provider-body-canary-6a0e";
    let env = env();
    let root = env.project();
    let lm = Scripted::new(
        "local-lmstudio",
        vec![http_body(503, &format!("{{\"error\":\"{CANARY}\"}}"))],
    );
    let ol = Scripted::new("local-ollama", vec![ok("never")]);

    let ran = env.run(&root, "solo", &lm, &ol, limits_with(Zero)).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let (run_id, status) = ran.run_line();
    assert_eq!(status, "failed");
    assert_eq!(lm.calls(), 3);
    assert_eq!(env.run_row(&root, &run_id).status, "failed");
    let items = env.items(&root, &run_id);
    let failures: Vec<&InboxItemRow> = items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{items:#?}");
    assert_eq!(failures[0].status, "open");
    assert!(
        failures[0].body.words().contains("Re-run step"),
        "{}",
        failures[0].body.words()
    );
    let shown = env.status(&root);
    let block = block_of(&shown.out, &run_id).join("\n");
    assert!(
        block.contains(&format!("Failure item {}", failures[0].id)),
        "{block}"
    );
    for text in [
        &ran.out,
        &ran.err,
        &shown.out,
        &shown.err,
        &failures[0].body.words().to_string(),
        &env.audit(&root),
    ] {
        assert!(!text.contains(CANARY), "the body leaked: {text}");
    }
    assert_settled_once(&env, &root, &run_id);
}

/// AC 4: link 0 answers 400: exactly one try on link 0 before the switch.
#[tokio::test(start_paused = true)]
async fn a_400_is_tried_once_before_the_switch() {
    let env = env();
    let root = env.project();
    let lm = Scripted::new("local-lmstudio", vec![http(400)]);
    let ol = Scripted::new("local-ollama", vec![ok("from the fallback")]);

    let ran = env
        .run(&root, "hello", &lm, &ol, limits_with(Ceiling))
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let (run_id, _) = ran.run_line();
    assert_eq!((lm.calls(), ol.calls()), (1, 1));
    let block = block_of(&env.status(&root).out, &run_id).join("\n");
    assert!(
        block.contains(&format!(
            "{LM_STUDIO} failed (HTTP 400); used fallback {OLLAMA}."
        )),
        "{block}"
    );
    assert_settled_once(&env, &root, &run_id);
}

/// AC 5: both links fail: the step fails with one Failure item naming what
/// was tried (the fallback), what was spent and the next action.
#[tokio::test(start_paused = true)]
async fn both_links_failing_name_what_was_tried_and_spent() {
    let env = env();
    let root = env.project();
    let lm = Scripted::new("local-lmstudio", vec![http(400)]);
    let ol = Scripted::new("local-ollama", vec![Act::Network]);

    let ran = env.run(&root, "hello", &lm, &ol, limits_with(Zero)).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let (run_id, status) = ran.run_line();
    assert_eq!(status, "failed");
    assert_eq!((lm.calls(), ol.calls()), (1, 3));
    let items = env.items(&root, &run_id);
    assert_eq!(items.len(), 1, "{items:#?}");
    let body = &items[0].body.words();
    assert_eq!(items[0].kind, InboxKind::Failure);
    for named in [OLLAMA, "spent"] {
        assert!(body.contains(named), "names {named}: {body}");
    }
    assert!(
        body.contains("Re-run step") || body.contains("Choose another fallback"),
        "{body}"
    );
    assert_settled_once(&env, &root, &run_id);
}

// ------------------------------------------------------- review round 2
//
// Story 3.8 review round 2 (the manager's triage, 2026-12-01): R8 with the
// tests' fixed providers. Written before the fix (tester, 2026-12-01).

/// Review round 2, R8 (owner Q4): a fallback that fails a plan-time check
/// other than "cloud before 4.18" (here an Account that is not one of this
/// Mac's) is left out with a note giving its real reason, also with the
/// tests' fixed providers: the run starts on the seat's own model; the note
/// names the Account and why, never the 4.18 wording; it is never silent.
#[tokio::test(start_paused = true)]
async fn a_fallback_on_an_unknown_account_is_left_out_with_its_reason() {
    let env = env();
    let root = env.project();
    write(
        &root,
        "seats/alpha.md",
        "---\nschema_version: 2\nname: Alpha\nrole: Writer\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\nfallback:\n  - account: nowhere-acct\n    model: example-small\n---\nAnswer briefly.\n",
    );
    let lm = Scripted::new("local-lmstudio", vec![ok("one two three")]);
    let ol = Scripted::new("local-ollama", vec![ok("never")]);

    let ran = env.run(&root, "hello", &lm, &ol, limits_with(Zero)).await;

    assert_eq!(ran.code, 0, "the run still starts: {}", ran.all());
    let (_, status) = ran.run_line();
    assert_eq!(status, "succeeded", "{}", ran.all());
    let all = ran.all();
    let note = all
        .lines()
        .find(|l| l.contains("nowhere-acct"))
        .unwrap_or_else(|| panic!("a note names the left-out fallback (never silent):\n{all}"));
    assert!(
        note.contains("not one of this Mac's Accounts"),
        "the note gives the real reason: {note}"
    );
    assert!(
        !note.contains("epic 4 story 18"),
        "never the 4.18 wording: {note}"
    );
}

/// Owner, 2026-12-07: the words of a `local-ollama` HTTP 500 (the model may
/// not fit in memory) reach `agentic run`'s output and the Failure item, and
/// the server's body reaches neither.
#[tokio::test(start_paused = true)]
async fn a_local_ollama_500_says_may_not_fit_in_run_output_and_the_failure_item() {
    const CANARY: &str = "cli-oom-body-canary-2f7b";
    const MEMORY: &str = "the model may not fit in this computer's memory; try a smaller model";
    let env = env();
    let root = env.project();
    let lm = Scripted::new("local-lmstudio", vec![http(400)]);
    let ol = Scripted::new(
        "local-ollama",
        vec![http_body(500, &format!("{{\"error\":\"{CANARY}\"}}"))],
    );

    let ran = env.run(&root, "hello", &lm, &ol, limits_with(Zero)).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let (run_id, _) = ran.run_line();
    assert!(ran.err.contains("HTTP 500"), "{}", ran.all());
    assert!(ran.err.contains(MEMORY), "{}", ran.all());
    let items = env.items(&root, &run_id);
    let failure = items
        .iter()
        .find(|i| i.kind == InboxKind::Failure)
        .expect("a Failure item");
    assert!(
        failure.body.words().contains("HTTP 500"),
        "{}",
        failure.body.words()
    );
    assert!(
        failure.body.words().contains(MEMORY),
        "{}",
        failure.body.words()
    );
    assert!(!ran.all().contains(CANARY), "{}", ran.all());
    assert!(
        !failure.body.words().contains(CANARY),
        "{}",
        failure.body.words()
    );
}

/// Owner, 2026-12-08: Ollama's own words for a stream error (its tool-call
/// parser failed) reach `agentic run`'s output and the Failure item, as
/// Ollama's; the audit log keeps the fixed words. (Their redaction where
/// they enter is am-providers' `tests/ollama_native.rs`.)
#[tokio::test(start_paused = true)]
async fn an_ollama_stream_error_shows_its_words_in_run_output_and_the_failure_item() {
    const SAID: &str = "error parsing tool call: raw='{'name':'tool-x'";
    let env = env();
    let root = env.project();
    let lm = Scripted::new("local-lmstudio", vec![http(400)]);
    let words = match am_domain::ProviderError::ollama_said(
        "error parsing tool call: raw='{'name':'tool-x'', err=unexpected end of JSON input",
    ) {
        am_domain::ProviderError::Protocol(m) => m,
        other => panic!("{other:?}"),
    };
    let ol = Scripted::new("local-ollama", vec![Act::Protocol(words)]);

    let ran = env.run(&root, "hello", &lm, &ol, limits_with(Zero)).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let (run_id, _) = ran.run_line();
    assert!(ran.err.contains("Ollama said: \""), "{}", ran.all());
    assert!(ran.err.contains(SAID), "{}", ran.all());
    let items = env.items(&root, &run_id);
    let failure = items
        .iter()
        .find(|i| i.kind == InboxKind::Failure)
        .expect("a Failure item");
    assert!(
        failure.body.words().contains(SAID),
        "{}",
        failure.body.words()
    );
    let audit = env.audit(&root);
    assert!(!audit.contains("tool-x"), "{audit}");
    assert!(!audit.contains("parsing tool call"), "{audit}");
}
