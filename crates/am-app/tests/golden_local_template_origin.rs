//! Story 4.18a, review round 1 of PR 213, finding 3 (MEDIUM; AD-15, AD-16;
//! owner question 2): `agentic golden-local` records its scratch copy's
//! files as version 1 of the approved grant set (reason `create`) with no
//! confirmation, so it may do so only for a template the repository ships:
//! one whose canonical path (symbolic links and `..` resolved) lies under
//! the repository's `templates/` or `fixtures/`. Any other folder is
//! refused in words, before anything is approved or run.
//!
//! Pinned (tester, review round 1; the conservative fix): a template folder
//! outside the repository's `templates/` and `fixtures/` (after
//! canonicalisation) is refused, exit not 0, the words naming `templates/`;
//! no scratch project made holds an approved grant set or a run; no model
//! is called. The repository's own sample still runs (covered by
//! `golden_local.rs`, e.g.
//! `golden_local_copies_the_sample_runs_it_and_leaves_the_sample_unchanged`).
//!
//! `agentic smoke-local` needs no such test: its fixture is the compiled-in
//! `fixtures/projects/smoke-local` of the repository (`smoke.rs`'s
//! `FIXTURE`), never a folder the caller names.
//!
//! No network, no real model, no Keychain. Written before the fix.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use am_app::cli::{GoldenContext, fixed, golden_local};
use am_app::runtime::Places;
use am_config::ModelRef;
use am_domain::{EgressClient, LlmProvider};
use am_store::Reader;
use am_testkit::{FakeEgress, FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};

const CLOCK: &str = "2026-12-17T09:00:00Z";

/// The reference sample's folder, named by `fixtures/templates/sample.json`
/// (AD-23: its id never spelled in `crates/`).
fn sample() -> PathBuf {
    let text = std::fs::read_to_string(am_testkit::fixture("templates/sample.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    am_testkit::repo_root()
        .join("templates/samples")
        .join(v["sample"].as_str().unwrap())
}

fn flow() -> String {
    let text = std::fs::read_to_string(am_testkit::fixture("templates/sample.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["report_flow"]["workflow"].as_str().unwrap().to_string()
}

struct Env {
    dir: tempfile::TempDir,
    places: Places,
    scratch: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let scratch = dir.path().join("scratch");
    std::fs::create_dir(&scratch).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env {
        dir,
        places,
        scratch,
    }
}

/// Ollama answering with its usual tags (the default model loaded).
fn ollama_up() -> Arc<FakeEgress> {
    let egress = FakeEgress::new();
    egress.replay("/api/tags", "ollama/tags.json");
    egress.replay("/api/ps", "ollama/ps_empty.json");
    egress
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.map(|e| e.unwrap()) {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else {
            found.push(path);
        }
    }
    found
}

impl Env {
    /// `agentic golden-local <template> <flow>` on fakes: the exit code, what
    /// it printed and the model.
    async fn golden(&self, template: &Path) -> (i32, String, Arc<FakeLlm>) {
        let llm = Arc::new(FakeLlm::new(
            (0..40)
                .map(|_| ScriptedTurn::text("Done: the section is written."))
                .collect(),
        ));
        let model = llm.clone();
        let providers: am_app::cli::Providers =
            Arc::new(move |_m: &ModelRef| Ok(model.clone() as Arc<dyn LlmProvider>));
        let ctx = GoldenContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: fixed(providers),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: am_engine::limits::ExecLimits::new(),
            egress: ollama_up() as Arc<dyn EgressClient>,
            var: Arc::new(|_: &str| None),
            scratch_base: Some(self.scratch.clone()),
            source: Arc::new(|| Err("this test asks for no record".into())),
        };
        let args = vec![template.to_string_lossy().into_owned(), flow()];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = golden_local(&args, ctx, &mut out, &mut err).await;
        let said = format!(
            "{}\n{}",
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap()
        );
        (code, said, llm)
    }

    /// Every scratch project made: none holds an approved grant set or a
    /// run.
    fn nothing_approved_or_run(&self, said: &str) {
        let roots: Vec<PathBuf> = files_under(&self.scratch)
            .into_iter()
            .filter(|p| p.file_name().is_some_and(|n| n == "company.yaml"))
            .filter_map(|p| p.parent().map(Path::to_path_buf))
            .collect();
        for root in roots {
            let Some(id) = am_config::read_company(&root)
                .ok()
                .and_then(|c| c.project_id)
            else {
                continue;
            };
            let db = self.places.base.project(&id).state_db();
            let Ok(reader) = Reader::open(&db) else {
                continue;
            };
            assert!(
                reader.approved_grant_set().unwrap().is_none(),
                "a template outside the repository's templates/ and fixtures/ was approved as made: {said}"
            );
            assert!(reader.runs().unwrap().is_empty(), "no run: {said}");
        }
    }

    /// The refusal: not 0, the words naming `templates/`, nothing approved
    /// or run, no model called.
    fn assert_refused(&self, code: i32, said: &str, llm: &FakeLlm) {
        self.nothing_approved_or_run(said);
        assert_eq!(llm.calls(), 0, "no model call: {said}");
        assert_ne!(code, 0, "{said}");
        assert!(
            said.contains("templates/"),
            "the words name templates/: {said}"
        );
    }
}

/// The sample copied to a folder outside the repository: refused.
#[tokio::test]
async fn a_template_outside_the_repository_is_refused() {
    let env = env();
    let outside = env.dir.path().join("elsewhere").join("my-template");
    am_testkit::copy_tree(&sample(), &outside);
    let (code, said, llm) = env.golden(&outside).await;
    env.assert_refused(code, &said, &llm);
}

/// A path that reads as `<some folder>/templates/...` but is a link to a
/// copy outside the repository: refused (the canonical path decides, not
/// the spelling).
#[tokio::test]
async fn a_linked_templates_folder_outside_the_repository_is_refused() {
    let env = env();
    let outside = env.dir.path().join("outside");
    am_testkit::copy_tree(&sample(), &outside.join("samples").join("copied"));
    let fake = env.dir.path().join("checkout");
    std::fs::create_dir(&fake).unwrap();
    std::os::unix::fs::symlink(&outside, fake.join("templates")).unwrap();
    let linked = fake.join("templates/samples/copied");
    assert!(linked.join("company.yaml").is_file());
    let (code, said, llm) = env.golden(&linked).await;
    env.assert_refused(code, &said, &llm);
}

/// A path spelled from the repository's own `templates/` that climbs out
/// of it with `..` to a copy elsewhere: refused.
#[tokio::test]
async fn a_path_climbing_out_of_the_repositorys_templates_is_refused() {
    let env = env();
    let outside = env.dir.path().join("climbed").join("copied");
    am_testkit::copy_tree(&sample(), &outside);
    let outside = outside.canonicalize().unwrap();
    let templates = am_testkit::repo_root().join("templates");
    let mut spelled = templates.clone();
    for _ in templates
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
    {
        spelled.push("..");
    }
    for c in outside.components() {
        if let Component::Normal(part) = c {
            spelled.push(part);
        }
    }
    assert!(spelled.starts_with(&templates), "{}", spelled.display());
    assert!(
        spelled.join("company.yaml").is_file(),
        "{}",
        spelled.display()
    );
    let (code, said, llm) = env.golden(&spelled).await;
    env.assert_refused(code, &said, &llm);
}
