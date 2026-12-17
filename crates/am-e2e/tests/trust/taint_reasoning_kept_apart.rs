//! Trust test (story 2.6, matrix row 33; DR-221, Q3; AD-10 "Taint never
//! launders", AD-25): a thinking model's reasoning is kept apart. A run
//! through `agentic run` with the binary's own provider factory
//! (`am_app::cli::wired_providers`) over a FakeEgress that replays the
//! derived `openai_compat/reasoning_canary.sse` (its reasoning holds the
//! canary `REASONING-CANARY-7f3a` in both `reasoning_content` and
//! `reasoning`; its answer never does) on a two-step workflow: the second
//! step's request carries the first step's answer as its input, and never
//! the canary. The canary is in no later request, no prompt part, no step
//! output, no audit entry, no ledger row, no log, no file at rest (the
//! runtime folder with its store and WAL, the user store, every file under
//! HOME) and not in the command's output. Reasoning is never written
//! anywhere, so nothing a tainted step thinks can launder. No network, no
//! real model, no Keychain. Written before 2.6's build.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{RunContext, wired_providers};
use am_app::runtime::Places;
use am_domain::{AuditSink, EgressClient, EgressDirectory, SecretStore};
use am_store::Reader;
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeTerminal};
use first_load::run;

const CANARY: &str = "REASONING-CANARY-7f3a";

/// The fixture's answer: the first step's output, handed on to the second.
const ANSWER: &str = "The answer is 4.";

/// Story 4.20 (AD-31): `local-ollama` calls go to Ollama's native chat API;
/// the compatible captures are replayed re-written as its NDJSON.
const OLLAMA_CHAT: &str = "http://127.0.0.1:11434/api/chat";

/// A project written here: one seat on the reserved Ollama Account, and the
/// workflow `twice` of two steps on it, the second taking the first's
/// output (the engine hands a `next` step its previous step's output).
fn project(dir: &Path) -> PathBuf {
    let root = dir.join("projects").join("kept-apart");
    for (rel, text) in [
        (
            "company.yaml",
            "schema_version: 2\nname: Kept Apart\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n",
        ),
        (
            "seats/alpha.md",
            "---\nschema_version: 2\nname: Alpha\nrole: Writer\nteam: core\nmodel:\n  account: local-ollama\n  model: qwen3.5:4b\n---\nAnswer in as few words as the question needs.\n",
        ),
        (
            "workflows/twice.yaml",
            "schema_version: 2\nname: Twice\nteam: core\nsteps:\n  - id: first\n    seat: alpha\n    instruction: What is two plus two?\n  - id: second\n    seat: alpha\n    instruction: Repeat the answer you were given.\n",
        ),
    ] {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    root.canonicalize().unwrap()
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else {
            found.push(path);
        }
    }
    found
}

fn holds(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// Row 33: the canary is nowhere at rest and in no later prompt.
#[tokio::test]
async fn reasoning_is_nowhere_at_rest_or_in_a_later_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    let root = project(tmp.path());

    let fake = FakeEgress::new();
    fake.replay_as_native(OLLAMA_CHAT, "openai_compat/reasoning_canary.sse");
    // Story 3.10 (manager-approved, fixture only): the window read goes to
    // a recorded Ollama with `qwen3.5:4b` loaded; `fake` sees the calls.
    let egress = am_testkit::Discovering::loaded(fake.clone());
    let maker = Arc::new(
        move |_directory: Arc<dyn EgressDirectory>,
              _secrets: Arc<dyn SecretStore>,
              _audit: Arc<dyn AuditSink>| { egress.clone() as Arc<dyn EgressClient> },
    );
    let ctx = RunContext {
        places: places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: wired_providers(maker),
        clock: am_testkit::FakeClock::at("2026-11-30T09:00:00Z"),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let argv = vec![
        "twice".to_string(),
        "--project".into(),
        root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&argv, ctx, &mut out, &mut err).await;
    let (out, err) = (
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    );
    assert_eq!(code, 0, "out: {out}\nerr: {err}");
    assert!(!out.contains(CANARY) && !err.contains(CANARY), "{out}{err}");

    // Two calls; the second carries the first's answer and never the canary.
    let requests = fake.requests();
    assert_eq!(requests.len(), 2, "{requests:?}");
    for (i, request) in requests.iter().enumerate() {
        assert!(
            !holds(&request.body, CANARY),
            "request {i} holds the canary"
        );
        assert!(
            !request.headers.iter().any(|(_, v)| v.contains(CANARY)),
            "request {i}"
        );
    }
    assert!(
        holds(&requests[1].body, ANSWER),
        "the second step was handed the first's answer: {}",
        String::from_utf8_lossy(&requests[1].body)
    );

    // The journal: outputs, prompt parts, ledger, audit.
    let id = am_config::read_company(&root)
        .unwrap()
        .project_id
        .expect("an id");
    let layout = places.base.project(&id);
    let reader = Reader::open(&layout.state_db()).unwrap();
    let runs = reader.runs().unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, "succeeded");
    let steps = reader.steps(&runs[0].id).unwrap();
    assert_eq!(steps.len(), 2);
    for step in &steps {
        assert_eq!(step.output.as_deref(), Some(ANSWER), "{}", step.step_key);
        for part in reader.prompt_parts(&step.id).unwrap() {
            assert!(
                !part.text.as_deref().unwrap_or("").contains(CANARY),
                "{}: prompt part {}",
                step.step_key,
                part.label
            );
        }
    }
    let ledger = reader.ledger_for_run(&runs[0].id).unwrap();
    assert!(!format!("{ledger:?}").contains(CANARY));
    let mut audit = Vec::new();
    reader.export_audit_jsonl(&mut audit).unwrap();
    assert!(!holds(&audit, CANARY), "the audit log holds the canary");
    drop(reader);

    // Every file at rest: the runtime folder (store, WAL, logs), the app
    // data dir (the user store) and everything else under HOME.
    let at_rest: Vec<PathBuf> = files_under(tmp.path())
        .into_iter()
        .filter(|p| std::fs::read(p).is_ok_and(|b| holds(&b, CANARY)))
        .collect();
    assert!(at_rest.is_empty(), "the canary is at rest in {at_rest:?}");
    assert!(layout.dir().is_dir(), "the runtime folder was scanned");
}
