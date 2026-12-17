//! Story 4.25 at the outermost surface (AD-19 *Per-call limit*, AD-31 *Call
//! time limits*): `agentic run` takes each Account's call limit from the
//! user Accounts file it pinned, `agentic status` shows the words, and the
//! binary's own factory gives am-net the same limits.
//!
//! The project, the providers and paused tokio time are
//! `run_fallback_cli.rs`'s shape. No network, no real model. Written before
//! the limits exist.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../../am-engine/tests/common/mod.rs"]
mod chain;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{RunContext, RunEgress, fixed, status, wired_providers};
use am_app::runtime::Places;
use am_config::ModelRef;
use am_domain::{EgressDirectory, LlmProvider};
use am_testkit::{FakeProjectIdentity, FakeTerminal};
use chain::{Act, Scripted, Zero, limits_with, ok};
use first_load::run;
use tokio::time::Instant;

const CLOCK: &str = "2026-12-08T09:00:00Z";
const LM_STUDIO: &str = "LM Studio › example-local";
const OLLAMA: &str = "Ollama › example-small";

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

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

fn write(path: &Path, text: &str) {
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
}

impl Env {
    /// The user Accounts file: a keyless loopback Account, and `map` as
    /// `call_timeouts`.
    fn accounts(&self, map: &str) {
        let map = match map {
            "" => String::new(),
            entries => format!("call_timeouts:\n{entries}"),
        };
        write(
            &self.places.user.accounts_file(),
            &format!(
                "schema_version: 2\naccounts:\n  - id: desk-server\n    provider: openai-compatible\n    base_url: http://127.0.0.1:8080/v1\n{map}"
            ),
        );
    }

    /// `hello`: seat `alpha` (LM Studio, then Ollama). `desk`: seat `desk`
    /// on the listed keyless Account. Both steps allow 30 minutes.
    fn project(&self) -> PathBuf {
        let root = self.dir.path().join("projects").join("limits");
        let step = |name: &str, seat: &str| {
            format!(
                "schema_version: 2\nname: {name}\nteam: core\nsteps:\n  - id: only\n    seat: {seat}\n    instruction: Count from one to three.\n    limits: {{ wall_clock: 30m }}\n"
            )
        };
        for (rel, text) in [
            (
                "company.yaml",
                "schema_version: 2\nname: Limits\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n".to_string(),
            ),
            (
                "seats/alpha.md",
                "---\nschema_version: 2\nname: Alpha\nrole: Writer\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\nfallback:\n  - account: local-ollama\n    model: example-small\n---\nAnswer briefly.\n".to_string(),
            ),
            (
                "seats/desk.md",
                "---\nschema_version: 2\nname: Desk\nrole: Writer\nteam: core\nmodel:\n  account: desk-server\n  model: example-desk\n---\nAnswer briefly.\n".to_string(),
            ),
            (
                "seats/solo.md",
                "---\nschema_version: 2\nname: Solo\nrole: Writer\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nAnswer briefly.\n".to_string(),
            ),
            ("workflows/hello.yaml", step("Hello", "alpha")),
            ("workflows/desk.yaml", step("Desk", "desk")),
            ("workflows/solo.yaml", step("Solo", "solo")),
        ] {
            write(&root.join(rel), &text);
        }
        root.canonicalize().unwrap()
    }

    fn context(&self, providers: am_app::cli::ProvidersFactory) -> RunContext {
        RunContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers,
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: limits_with(Zero),
            raw_stream: None,
        }
    }

    async fn drive(&self, root: &Path, workflow: &str, ctx: RunContext) -> Ran {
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

    /// A run on the scripted providers, one per Account.
    async fn run(&self, root: &Path, workflow: &str, accounts: &[&Arc<Scripted>; 2]) -> Ran {
        let (first, second) = (accounts[0].clone(), accounts[1].clone());
        let providers: am_app::cli::Providers =
            Arc::new(move |m: &ModelRef| match m.account.as_str() {
                "local-lmstudio" | "desk-server" => Ok(first.clone() as Arc<dyn LlmProvider>),
                "local-ollama" => Ok(second.clone() as Arc<dyn LlmProvider>),
                other => Err(format!("no provider for {other}")),
            });
        self.drive(root, workflow, self.context(fixed(providers)))
            .await
    }

    fn status(&self, root: &Path) -> String {
        let argv = vec!["--project".to_string(), root.to_string_lossy().into_owned()];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = status(&argv, &self.places, &mut out, &mut err);
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
        String::from_utf8(out).unwrap()
    }
}

/// `hello` with LM Studio hanging: when the switch happened, and `status`.
async fn switched(env: &Env, root: &Path) -> (Duration, String) {
    let lm = Scripted::new("local-lmstudio", vec![Act::Hang]);
    let ol = Scripted::new("local-ollama", vec![ok("one two three")]);
    let t0 = Instant::now();
    let ran = env.run(root, "hello", &[&lm, &ol]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    (ol.starts(t0)[0], env.status(root))
}

fn line(words: &str) -> String {
    format!(
        "{LM_STUDIO} timed out at this Account's call limit of {words}; used fallback {OLLAMA}."
    )
}

/// Paused time advances to the limit; the store's threads add nothing.
fn at(took: Duration, want: u64) {
    assert!(
        took >= secs(want) && took < secs(want + 2),
        "{took:?}, wanted {want} s"
    );
}

#[tokio::test(start_paused = true)]
async fn a_local_account_gets_ten_minutes_with_no_accounts_file() {
    let env = env();
    let root = env.project();

    let (took, shown) = switched(&env, &root).await;

    at(took, 600);
    assert!(shown.contains(&line("10 minutes")), "{shown}");
}

#[tokio::test(start_paused = true)]
async fn call_timeouts_sets_the_limit_and_status_names_it() {
    let env = env();
    env.accounts("  local-lmstudio: 20m\n");
    let root = env.project();

    let (took, shown) = switched(&env, &root).await;

    at(took, 1200);
    assert!(shown.contains(&line("20 minutes")), "{shown}");
}

#[tokio::test(start_paused = true)]
async fn a_listed_keyless_loopback_account_is_local() {
    for (map, limit, words) in [
        ("", 600, "10 minutes"),
        ("  desk-server: 90s\n", 90, "90 seconds"),
    ] {
        let env = env();
        env.accounts(map);
        let root = env.project();
        let desk = Scripted::new("desk-server", vec![Act::Hang]);
        let t0 = Instant::now();

        let ran = env.run(&root, "desk", &[&desk, &desk]).await;

        assert_eq!(ran.code, 1, "{}", ran.all());
        at(t0.elapsed(), limit);
        let shown = env.status(&root);
        assert!(
            shown.contains(&format!(
                "timed out at this Account's call limit of {words}"
            )),
            "{shown}"
        );
    }
}

/// The run pinned its Accounts file: an edit during the run changes the next
/// run, not this one.
#[tokio::test(start_paused = true)]
async fn an_edit_during_a_run_applies_from_the_next() {
    let env = env();
    env.accounts("  local-lmstudio: 20m\n");
    let root = env.project();
    let lm = Scripted::new("local-lmstudio", vec![Act::Hang]);
    let ol = Scripted::new("local-ollama", vec![ok("done")]);
    let file = env.places.user.accounts_file();
    let edited = std::fs::read_to_string(&file)
        .unwrap()
        .replace("20m", "30s");
    lm.probe(move || std::fs::write(&file, &edited).unwrap());
    let t0 = Instant::now();

    let ran = env.run(&root, "hello", &[&lm, &ol]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    at(ol.starts(t0)[0], 1200);
    let (took, shown) = switched(&env, &root).await;
    at(took, 30);
    assert!(shown.contains(&line("30 seconds")), "{shown}");
}

/// The binary's factory hands am-net a directory that holds the same limits,
/// for local Accounts only.
#[tokio::test]
async fn the_binarys_factory_gives_am_net_the_local_limits() {
    let env = env();
    env.accounts("  local-lmstudio: 20m\n");
    let root = env.project();
    let fake = am_testkit::FakeEgress::new();
    fake.replay(
        "http://127.0.0.1:1234/v1/chat/completions",
        "openai_compat/reasoning.sse",
    );
    let seen: Arc<Mutex<Vec<Arc<dyn EgressDirectory>>>> = Arc::default();
    let keep = seen.clone();
    let maker: RunEgress = Arc::new(
        move |directory: Arc<dyn EgressDirectory>,
              _secrets: Arc<dyn am_domain::SecretStore>,
              _audit: Arc<dyn am_domain::AuditSink>| {
            keep.lock().unwrap().push(directory);
            am_testkit::Discovering::lm_studio_loaded(fake.clone(), "example-local", 32_768)
                as Arc<dyn am_domain::EgressClient>
        },
    );

    let ran = env
        .drive(&root, "solo", env.context(wired_providers(maker)))
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let directory = seen.lock().unwrap().first().cloned().expect("a directory");
    assert_eq!(
        directory.account_idle_limit("local-lmstudio"),
        Some(secs(1200))
    );
    for local in ["local-ollama", "desk-server"] {
        assert_eq!(
            directory.account_idle_limit(local),
            Some(secs(600)),
            "{local}"
        );
    }
    assert_eq!(directory.account_idle_limit("nobody"), None);
}

/// Review round 1: a value the file holds for a local Account that is
/// refused is said at run start, with what applies instead.
#[tokio::test]
async fn a_refused_call_timeout_is_said_at_run_start() {
    let env = env();
    env.accounts("  local-lmstudio: 2h\n");
    let root = env.project();
    let lm = Scripted::new("local-lmstudio", vec![ok("done")]);
    let ol = Scripted::new("local-ollama", vec![ok("never")]);

    let ran = env.run(&root, "hello", &[&lm, &ol]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let all = ran.all();
    assert!(
        all.contains("call_timeouts value of 'local-lmstudio'")
            && all.contains("30 seconds to 60 minutes")
            && all.contains("the default of 10 minutes applies"),
        "{all}"
    );
}
