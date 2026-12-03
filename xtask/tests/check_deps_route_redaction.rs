//! Epic 3 story 27 (AD-17; plan R3): `cargo xtask check-deps` binds every
//! am-server route file that returns stored text to the redaction layer. A
//! shipped file under `crates/am-server/src/` that reads the project store
//! (its code names `Reader`, or calls the routes' reader `read(` as a free
//! function) must be listed in `REDACTION_CHECK_SITES` (`xtask/src/deps.rs`)
//! and may not answer with `envelope::json`: it answers through
//! `redacted::json`. A method `.read(`, a path `Route::read(`, a definition
//! `fn read(`, comments, literals and test modules are not store reads.
//! Each finding names the file and line. Written before the rule exists.
#![forbid(unsafe_code)]

mod common;

use common::{repo_root, stderr, xtask};

fn deps_at(root: &std::path::Path) -> std::process::Output {
    let metadata = repo_root().join("xtask/tests/fixtures/metadata/clean.json");
    xtask(&[
        "check-deps",
        "--metadata",
        &metadata.to_string_lossy(),
        "--root",
        &root.to_string_lossy(),
    ])
}

const HELPER: &str = "crates/am-server/src/redacted.rs";
const RUNS: &str = "crates/am-server/src/runs.rs";
const ROUTES: &str = "crates/am-server/src/routes.rs";
const STATE: &str = "crates/am-server/src/state.rs";
const NOTES: &str = "crates/am-server/src/notes.rs";

const HELPER_SRC: &str = "pub(crate) fn json<T: serde::Serialize>(status: StatusCode, value: &T) -> Response {\n    let v = serde_json::to_value(value).unwrap_or_default();\n    crate::envelope::json(status, &value_of(&v))\n}\nfn value_of(v: &serde_json::Value) -> serde_json::Value {\n    match v {\n        serde_json::Value::String(t) => serde_json::Value::String(am_domain::redaction::redact(t)),\n        other => other.clone(),\n    }\n}\n";

/// A listed route file: it reads the store and answers through the helper.
const RUNS_SRC: &str = "use am_store::{Reader, RunRow};\nuse crate::redacted;\npub(crate) async fn read<T, F>(state: &AppState, read: F) -> Result<T, ()>\nwhere F: FnOnce(&Reader) -> Result<T, ()> {\n    let reader = Reader::open(&state.db())?;\n    read(&reader)\n}\npub(crate) async fn list(state: AppState) -> Response {\n    match read(&state, |r| r.runs()).await {\n        Ok(rows) => redacted::json(StatusCode::OK, &rows),\n        Err(_) => crate::envelope::internal(),\n    }\n}\n";

/// Not a store reader: `Route::read(` and an answer with fixed words.
const ROUTES_SRC: &str = "fn shipped() -> Vec<Route> {\n    vec![Route::read(\"/api/v1/health\", CliClass, health), Route::read(\"/api/v1/runs\", CliClass, runs::list)]\n}\nasync fn health() -> Response {\n    envelope::json(StatusCode::OK, &serde_json::json!({ \"ok\": true }))\n}\n";

/// Not a store reader: `Reader` in a comment and a literal, a `.read(`.
const STATE_SRC: &str = "/// The open project's `state.db`, read only through `am_store::Reader`.\npub fn db(&self) -> Option<PathBuf> {\n    let _why = \"am_store::Reader and read(&state, ..) are the routes'\";\n    self.inner.read().unwrap().db.clone()\n}\n";

fn base_files() -> Vec<(&'static str, &'static str)> {
    vec![
        (HELPER, HELPER_SRC),
        (RUNS, RUNS_SRC),
        (ROUTES, ROUTES_SRC),
        (STATE, STATE_SRC),
    ]
}

fn tree(files: &[(&str, &str)]) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let mut all = base_files();
    for (file, _) in files {
        all.retain(|(f, _)| f != file);
    }
    for (file, text) in all.iter().chain(files.iter()) {
        common::write(tmp.path(), file, text);
    }
    tmp
}

/// `check-deps` with `(file, source)` planted fails, naming `file:<line>` for
/// the line holding `marker` and every one of `words`.
fn refused(what: &str, file: &str, source: &str, marker: &str, words: &[&str]) {
    let tmp = tree(&[(file, source)]);
    let out = deps_at(tmp.path());
    let err = stderr(&out);
    assert!(!out.status.success(), "{what}: must fail: {err}");
    let line = source
        .lines()
        .position(|l| l.contains(marker))
        .map(|i| i + 1)
        .expect("the source holds the marker");
    assert!(
        err.contains(&format!("{file}:{line}")),
        "{what}: names {file}:{line}: {err}"
    );
    for w in words {
        assert!(err.contains(w), "{what}: names `{w}`: {err}");
    }
}

/// The shipped tree passes: every am-server file that reads the store is
/// listed and answers through the helper.
#[test]
fn the_shipped_tree_passes() {
    let out = xtask(&["check-deps"]);
    assert!(out.status.success(), "{}", stderr(&out));
}

/// The listed routes file, the helper, `Route::read(`, `.read(`, comments
/// and literals pass.
#[test]
fn the_base_tree_passes() {
    let tmp = tree(&[]);
    let out = deps_at(tmp.path());
    assert!(out.status.success(), "{}", stderr(&out));
}

/// A planted unlisted route file that names `Reader` fails.
#[test]
fn an_unlisted_file_naming_reader_fails() {
    refused(
        "names Reader",
        NOTES,
        "use crate::envelope;\npub(crate) fn notes(db: &Path) -> Response {\n    let r = am_store::Reader::open(db).unwrap();\n    crate::redacted::json(StatusCode::OK, &r.notes().unwrap())\n}\n",
        "Reader::open",
        &["REDACTION_CHECK_SITES", "stored text", "AD-17"],
    );
}

/// A planted unlisted route file that reads through the routes' `read(`
/// fails, at the call.
#[test]
fn an_unlisted_file_calling_the_routes_reader_fails() {
    refused(
        "calls read(",
        NOTES,
        "use crate::runs::read;\npub(crate) async fn notes(state: AppState) -> Response {\n    match read(&state, |r| r.notes()).await {\n        Ok(n) => crate::redacted::json(StatusCode::OK, &n),\n        Err(_) => crate::envelope::internal(),\n    }\n}\n",
        "match read(",
        &["REDACTION_CHECK_SITES", "stored text"],
    );
}

/// A listed route file that answers stored text with `envelope::json`
/// fails, at the answer.
#[test]
fn a_listed_file_answering_with_envelope_json_fails() {
    refused(
        "envelope::json",
        RUNS,
        &RUNS_SRC.replace("redacted::json", "crate::envelope::json"),
        "envelope::json",
        &["envelope::json", "redacted::json"],
    );
}

/// `Reader` and `read(` only in comments, literals and a test module pass.
#[test]
fn comments_literals_and_tests_are_not_store_reads() {
    let tmp = tree(&[(
        NOTES,
        "// am_store::Reader is read(&state, ..)'s\nconst WHY: &str = \"Reader read(\";\nfn read_off(x: u8) -> u8 { x }\nfn f() -> u8 { read_off(1) }\n#[cfg(test)]\nmod tests {\n    fn t(db: &Path) {\n        let _ = am_store::Reader::open(db);\n        let _ = crate::envelope::json(StatusCode::OK, &1);\n    }\n}\n",
    )]);
    let out = deps_at(tmp.path());
    assert!(out.status.success(), "{}", stderr(&out));
}

// ------------------------------------------- review fixes (final round)

/// Review 1: a qualified call of the routes' reader is a store read.
#[test]
fn an_unlisted_file_calling_a_qualified_reader_fails() {
    for (what, call) in [
        ("runs::read(", "runs::read(&state, |r| r.notes())"),
        (
            "crate::runs::read(",
            "crate::runs::read(&state, |r| r.notes())",
        ),
    ] {
        refused(
            what,
            NOTES,
            &format!(
                "pub(crate) async fn notes(state: AppState) -> Response {{\n    match {call}.await {{\n        Ok(n) => crate::redacted::json(StatusCode::OK, &n),\n        Err(_) => crate::envelope::internal(),\n    }}\n}}\n"
            ),
            "match ",
            &["REDACTION_CHECK_SITES", "stored text"],
        );
    }
}

/// Review 1: an import of the routes' reader or of `Reader`, under any
/// alias, is a store read, at the import.
#[test]
fn an_unlisted_file_importing_a_reader_under_an_alias_fails() {
    for (what, import) in [
        ("read as load", "use crate::runs::read as load;"),
        (
            "{read as load}",
            "use crate::runs::{read as load, run_dto};",
        ),
        ("Reader as R", "use am_store::Reader as R;"),
    ] {
        refused(
            what,
            NOTES,
            &format!(
                "{import}\npub(crate) async fn notes(state: AppState) -> Response {{\n    crate::envelope::internal()\n}}\n"
            ),
            "use ",
            &["REDACTION_CHECK_SITES", "stored text"],
        );
    }
}

/// Review 2: a listed route file answers only through `redacted::json`: an
/// imported `envelope::json` called bare, `axum::Json(` and
/// `Response::builder()` fail, at the line.
#[test]
fn a_listed_file_answering_another_way_fails() {
    for (what, src, marker) in [
        (
            "use envelope::json",
            RUNS_SRC
                .replace("use crate::redacted;", "use crate::envelope::json;")
                .replace("redacted::json(", "json("),
            "use crate::envelope::json",
        ),
        (
            "axum::Json(",
            RUNS_SRC.replace(
                "redacted::json(StatusCode::OK, &rows)",
                "axum::Json(rows).into_response()",
            ),
            "axum::Json(",
        ),
        (
            "Response::builder()",
            RUNS_SRC.replace(
                "redacted::json(StatusCode::OK, &rows)",
                "Response::builder().body(Body::from(serde_json::to_vec(&rows).unwrap())).unwrap()",
            ),
            "Response::builder()",
        ),
    ] {
        refused(what, RUNS, &src, marker, &["redacted::json"]);
    }
}

/// Review 3: in am-server only `redacted.rs` calls the redaction layer; a
/// listed route file calling `am_domain::redaction::redact` itself fails.
#[test]
fn only_the_helper_calls_redact_in_am_server() {
    refused(
        "redact in runs.rs",
        RUNS,
        &RUNS_SRC.replace(
            "redacted::json(StatusCode::OK, &rows)",
            "crate::envelope::internal_with(am_domain::redaction::redact(&rows))",
        ),
        "am_domain::redaction::redact",
        &["redacted.rs", "AD-17"],
    );
}
