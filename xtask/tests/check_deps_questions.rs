//! Epic 3 story 10 (AD-15, AD-28, AD-31): `cargo xtask check-deps` rules
//! for the context-overflow Question, as 3.4's for the resolve:
//!
//! - the Human-only answer `answer_question` stands in shipped code only in
//!   `crates/am-store/src/lib.rs` (its definition), the API's Inbox route
//!   (`crates/am-server/src/inbox.rs`) and `agentic gate`
//!   (`crates/am-app/src/gate.rs`); it is never renamed or re-exported;
//! - `impl ContextWindows for` stands only in `crates/am-app/src/`, and the
//!   port is never renamed.
//!
//! Tests, comments and literals are not shipped code. The build's planted
//! files (the plan's "xtask planted-file tests").
#![forbid(unsafe_code)]

mod common;

use common::{repo_root, stderr, xtask};

fn deps_at(root: &std::path::Path) -> std::process::Output {
    let metadata = repo_root()
        .join("xtask/tests/fixtures/metadata/clean.json")
        .to_string_lossy()
        .into_owned();
    xtask(&[
        "check-deps",
        "--metadata",
        &metadata,
        "--root",
        &root.to_string_lossy(),
    ])
}

const STORE_LIB: &str = "impl Writer {\n    pub fn answer_question(&self, by: HumanActor, item_id: &str, choice: QuestionChoice, note: Option<String>) -> Result<(), StoreError> {\n        self.send(Actor::from(by), Command::Answer(item_id, choice, note))\n    }\n}\n";

const SERVER: &str = "pub fn answer(w: &Writer, id: &str, choice: QuestionChoice, note: Option<String>) -> Result<(), StoreError> {\n    w.answer_question(HumanActor::new(\"owner\", REVIEWER_HAT), id, choice, note)\n}\n";

const GATE: &str = "pub fn answer(w: &Writer, id: &str, choice: QuestionChoice) -> Result<(), StoreError> {\n    w.answer_question(HumanActor::new(\"owner\", REVIEWER_HAT), id, choice, None)\n}\n";

const APP_WINDOWS: &str = "use am_domain::local::{ContextWindows, WindowRead};\npub struct LocalWindows;\nimpl ContextWindows for LocalWindows {\n    fn window(&self, account: String, model: String) -> BoxFuture<WindowRead> {\n        Box::pin(async move { read(account, model).await })\n    }\n}\n";

const ENGINE_RUN: &str = "// The engine never answers a Question; a person does (answer_question).\nconst WHY: &str = \"answer_question is the person's; impl ContextWindows for is am-app's\";\npub struct RunPlan {\n    pub windows: Option<Arc<dyn ContextWindows>>,\n}\n";

const E2E_TEST: &str = "struct Small;\nimpl ContextWindows for Small {\n    fn window(&self, _a: String, _m: String) -> BoxFuture<WindowRead> { todo!() }\n}\nfn t(w: &am_store::Writer) {\n    let _ = w.answer_question(HumanActor::new(\"owner\", \"Reviewer\"), \"i\", QuestionChoice::UseFallback, None);\n}\n";

fn base() -> Vec<(&'static str, &'static str)> {
    vec![
        ("crates/am-store/src/lib.rs", STORE_LIB),
        ("crates/am-server/src/inbox.rs", SERVER),
        ("crates/am-app/src/gate.rs", GATE),
        ("crates/am-app/src/providers.rs", APP_WINDOWS),
        ("crates/am-engine/src/run.rs", ENGINE_RUN),
        ("crates/am-e2e/tests/engine/context_overflow.rs", E2E_TEST),
    ]
}

fn tree(planted: &[(&str, &str)]) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let mut all = base();
    for (file, _) in planted {
        all.retain(|(f, _)| f != file);
    }
    for (file, text) in all.iter().chain(planted.iter()) {
        common::write(tmp.path(), file, text);
    }
    tmp
}

/// `check-deps` with `file` planted fails, naming `file:<line>` and `word`.
fn refused(what: &str, file: &str, source: &str, line: usize, word: &str) {
    let tmp = tree(&[(file, source)]);
    let out = deps_at(tmp.path());
    let err = stderr(&out);
    assert!(!out.status.success(), "{what}: must fail: {err}");
    assert!(
        err.contains(&format!("{file}:{line}")),
        "{what}: names {file}:{line}: {err}"
    );
    assert!(err.contains(word), "{what}: names `{word}`: {err}");
    for (allowed, _) in base() {
        if allowed != file {
            assert!(
                !err.contains(allowed),
                "{what}: an allowed site is not a finding ({allowed}): {err}"
            );
        }
    }
}

/// The allowed sites, tests, comments and literals pass.
#[test]
fn the_allowed_question_sites_pass() {
    let out = deps_at(tree(&[]).path());
    assert!(out.status.success(), "{}", stderr(&out));
}

/// Only a person answers a Question: `answer_question` in the engine, a
/// tool or a second am-app file fails, and so does an alias or a re-export.
#[test]
fn only_the_two_handlers_answer_a_question() {
    for (what, file, source, line) in [
        (
            "the engine",
            "crates/am-engine/src/gate.rs",
            "pub fn apply(w: &Writer, id: &str) -> Result<(), StoreError> {\n    w.answer_question(HumanActor::new(\"owner\", \"Reviewer\"), id, QuestionChoice::UseFallback, None)\n}\n",
            2,
        ),
        (
            "a tool",
            "crates/am-tools/src/ask.rs",
            "pub fn pick(w: &am_store::Writer, by: HumanActor, id: &str) {\n    let _ = w\n        .answer_question(by, id, QuestionChoice::SplitInput, None);\n}\n",
            3,
        ),
        (
            "another am-app file",
            "crates/am-app/src/run.rs",
            "fn auto(w: &am_store::Writer, by: HumanActor, id: &str) {\n    let _ = w.answer_question(by, id, QuestionChoice::UseFallback, None);\n}\n",
            2,
        ),
        (
            "an alias",
            "crates/am-store/src/overflow.rs",
            "use crate::Writer;\npub(crate) use crate::Writer::answer_question as pick;\n",
            2,
        ),
    ] {
        refused(what, file, source, line, "answer_question");
    }
}

/// Only am-app answers the engine's window reads: an implementation in
/// am-providers, the engine or am-server fails, by any path; so does a
/// renamed port anywhere.
#[test]
fn only_am_app_implements_context_windows() {
    for (what, file, source, line) in [
        (
            "am-providers",
            "crates/am-providers/src/local.rs",
            "pub struct Windows;\nimpl am_domain::local::ContextWindows for Windows {\n    fn window(&self, a: String, m: String) -> BoxFuture<WindowRead> { todo!() }\n}\n",
            2,
        ),
        (
            "the engine",
            "crates/am-engine/src/windows.rs",
            "pub struct Big;\nimpl<T> ContextWindows\n    for Big {\n    fn window(&self, a: String, m: String) -> BoxFuture<WindowRead> { todo!() }\n}\n",
            2,
        ),
        (
            "a renamed port",
            "crates/am-server/src/runs.rs",
            "use am_domain::local::ContextWindows as Windows;\n",
            1,
        ),
    ] {
        refused(what, file, source, line, "ContextWindows");
    }
}
