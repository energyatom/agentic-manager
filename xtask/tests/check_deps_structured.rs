//! Epic 4 story 24 (AD-36 amended 2026-12-07, AD-42): `cargo xtask
//! check-deps` keeps every JSON parse in am-engine's shipped code at a
//! listed `(file, fn)` site, and every reply site calls the one
//! structured-output reader, `structured::read(`, in its body:
//!
//! - in `crates/am-engine/src/` shipped code, every `from_str`,
//!   `from_slice` or `from_reader` token, and every `parse::<…>` whose type
//!   names `Value`, stands inside a listed site;
//! - reply sites (`schema.rs` `check`, `verdict.rs` `read_clear`, `run.rs`
//!   `reasons_in`) must name `structured::read(` in their body;
//! - other listed sites are not reply text (`schema.rs` `check_arguments`,
//!   `probe.rs` `judge_tool_call` and the probe-schema fn, `resume.rs`
//!   `calls_in`, `toolgate.rs` `binding` and `document_binding`,
//!   `scheduler.rs` `next_after`);
//! - `use serde_json as …` and a `serde_json::*` glob in am-engine fail.
//!
//! Each finding names the file and line. Tests, `#[cfg(test)]` modules,
//! comments, literals and other crates are not covered. Written before the
//! rule exists (tester, 2026-12-08).
#![forbid(unsafe_code)]

mod common;

use common::{repo_root, stderr, xtask};

fn metadata(name: &str) -> String {
    repo_root()
        .join("xtask/tests/fixtures/metadata")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn deps_at(root: &std::path::Path) -> std::process::Output {
    xtask(&[
        "check-deps",
        "--metadata",
        &metadata("clean.json"),
        "--root",
        &root.to_string_lossy(),
    ])
}

const STRUCTURED: &str = "crates/am-engine/src/structured.rs";
const SCHEMA: &str = "crates/am-engine/src/schema.rs";
const VERDICT: &str = "crates/am-engine/src/verdict.rs";
const RUN: &str = "crates/am-engine/src/run.rs";
const REVIEW: &str = "crates/am-engine/src/review.rs";
const RESUME: &str = "crates/am-engine/src/resume.rs";
const TOOLGATE: &str = "crates/am-engine/src/toolgate.rs";
const SCHEDULER: &str = "crates/am-engine/src/scheduler.rs";

/// The reader: pure, no parse.
const STRUCTURED_SRC: &str = "pub enum Refused { Opening, Closing, Inside, Empty }\n/// Never `serde_json::from_str` here.\npub fn read(text: &str) -> Result<String, Refused> {\n    Ok(text.to_string())\n}\n";

/// `check` reads through the reader, then parses; `check_arguments` is
/// strict.
const SCHEMA_SRC: &str = "use serde_json::Value;\nconst FOUR: [char; 4] = [' ', '\\t', '\\n', '\\r'];\npub fn check(compiled: &Compiled, message: &str) -> Result<String, Vec<Finding>> {\n    let Ok(text) = crate::structured::read(message) else {\n        return Err(vec![]);\n    };\n    let Ok(value) = serde_json::from_str::<Value>(text.trim_matches(FOUR)) else {\n        return Err(vec![]);\n    };\n    let _ = value;\n    Ok(text)\n}\npub fn check_arguments(compiled: &Compiled, args: &str) -> Result<(), Vec<Finding>> {\n    let Ok(value) = serde_json::from_str::<Value>(args.trim()) else {\n        return Err(vec![]);\n    };\n    let _ = value;\n    Ok(())\n}\n";

/// The verdict grammar's `read_clear`: the reader, then two parses.
const VERDICT_SRC: &str = "use crate::structured;\nuse serde_json::value::RawValue;\npub fn read(reply: &ReviewReply, keys: Option<&[String]>) -> Reading {\n    match read_clear(reply, keys) { Ok(v) => Reading::Clear(v), Err(u) => Reading::Unclear(u) }\n}\nfn read_clear(reply: &ReviewReply, keys: Option<&[String]>) -> Result<Verdict, Unclear> {\n    let text = structured::read(&reply.text).map_err(|_| Unclear::Shape)?;\n    let t = text.trim_matches([' ', '\\t', '\\n', '\\r']);\n    let map: std::collections::BTreeMap<String, Box<RawValue>> =\n        serde_json::from_str(t).map_err(|_| Unclear::Json)?;\n    let note = map.get(\"note\").map(|raw| serde_json::from_str::<String>(raw.get()));\n    let _ = note;\n    Err(Unclear::Keys)\n}\n";

/// The driver's `reasons_in`, through the reader.
const RUN_SRC: &str = "fn reasons_in(output: &str, field: &str) -> Result<(String, Vec<String>), String> {\n    let text = crate::structured::read(output).map_err(|_| \"its final message is not JSON\".to_string())?;\n    let value: serde_json::Value = serde_json::from_str(text.trim_matches([' ', '\\t', '\\n', '\\r']))\n        .map_err(|_| \"its final message is not JSON\".to_string())?;\n    let _ = (value, field);\n    Ok((text, vec![]))\n}\n";

/// The review driver: no parse of reply text; a timestamp parse, a
/// comment and a literal naming `from_str`, and a unit test that parses.
const REVIEW_SRC: &str = "// The verdict is read by verdict::read; never serde_json::from_str here.\nconst WHY: &str = \"no serde_json::from_str(text) here\";\npub fn due(t: &str) -> Option<jiff::Timestamp> {\n    t.parse::<jiff::Timestamp>().ok()\n}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn parses() {\n        let _: serde_json::Value = serde_json::from_str(\"{}\").unwrap();\n    }\n}\n";

/// Listed sites that are not reply text.
const RESUME_SRC: &str = "fn calls_in(json: &str) -> Option<Vec<serde_json::Value>> {\n    let list: Vec<serde_json::Value> = serde_json::from_str(json).ok()?;\n    Some(list)\n}\n";
const TOOLGATE_SRC: &str = "fn binding(arguments_json: &str) -> Option<serde_json::Value> {\n    serde_json::from_str::<serde_json::Value>(arguments_json).ok()\n}\nfn document_binding(arguments_json: &str) -> Option<serde_json::Value> {\n    serde_json::from_str::<serde_json::Value>(arguments_json).ok()\n}\n";
const SCHEDULER_SRC: &str = "use std::str::FromStr;\nfn next_after(cron: &str) -> Option<croner::Cron> {\n    croner::Cron::from_str(cron).ok()\n}\n";

fn base_files() -> Vec<(&'static str, &'static str)> {
    vec![
        (STRUCTURED, STRUCTURED_SRC),
        (SCHEMA, SCHEMA_SRC),
        (VERDICT, VERDICT_SRC),
        (RUN, RUN_SRC),
        (REVIEW, REVIEW_SRC),
        (RESUME, RESUME_SRC),
        (TOOLGATE, TOOLGATE_SRC),
        (SCHEDULER, SCHEDULER_SRC),
        // Tests and other crates are not covered.
        (
            "crates/am-engine/tests/structured_reader.rs",
            "fn t() {\n    let _: serde_json::Value = serde_json::from_str(\"{}\").unwrap();\n    let _ = \"1\".parse::<serde_json::Value>();\n}\n",
        ),
        (
            "crates/am-app/src/accounts.rs",
            "pub fn read(t: &str) -> Option<serde_json::Value> {\n    serde_json::from_str(t).ok()\n}\n",
        ),
    ]
}

/// A tree of the base files with `files` replacing or adding to them.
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

/// The lines holding one of the `|`-separated markers.
fn lines_holding(source: &str, marker: &str) -> Vec<usize> {
    source
        .lines()
        .enumerate()
        .filter(|(_, l)| marker.split('|').any(|m| l.contains(m)))
        .map(|(i, _)| i + 1)
        .collect()
}

/// `check-deps` with `(file, source)` planted fails, naming `file:<line>`
/// for a line holding `marker` and every one of `words`.
fn refused(what: &str, file: &str, source: &str, marker: &str, words: &[&str]) {
    let tmp = tree(&[(file, source)]);
    let out = deps_at(tmp.path());
    let err = stderr(&out);
    assert!(!out.status.success(), "{what}: must fail: {err}");
    let lines = lines_holding(source, marker);
    assert!(!lines.is_empty(), "{what}: the source holds {marker}");
    assert!(
        lines.iter().any(|n| err.contains(&format!("{file}:{n}"))),
        "{what}: names {file} at a line holding {marker} ({lines:?}): {err}"
    );
    for w in words {
        assert!(err.contains(w), "{what}: names `{w}`: {err}");
    }
}

/// The base tree passes: the reader, each listed site with its parse, the
/// reply sites through the reader, a timestamp parse, tests, a
/// `#[cfg(test)]` module, comments, literals and another crate.
#[test]
fn the_listed_parse_sites_pass() {
    let tmp = tree(&[]);
    let out = deps_at(tmp.path());
    assert!(out.status.success(), "{}", stderr(&out));
}

/// The shipped tree passes, and its three reply sites name the reader.
#[test]
fn the_shipped_tree_passes_and_its_reply_sites_call_the_reader() {
    let shipped = xtask(&["check-deps"]);
    assert!(
        shipped.status.success(),
        "the shipped tree passes: {}",
        stderr(&shipped)
    );
    assert!(
        repo_root().join(STRUCTURED).is_file(),
        "the one reader lives in {STRUCTURED}"
    );
    for file in [SCHEMA, VERDICT, RUN] {
        let text = std::fs::read_to_string(repo_root().join(file)).unwrap();
        assert!(
            text.contains("structured::read("),
            "{file} calls the one reader"
        );
    }
}

/// A planted second parse site in the review driver fails: by path, by
/// import, spaced, split over lines, `from_slice`, `from_reader`, and in a
/// function named like a listed site of another file.
#[test]
fn a_parse_in_the_review_driver_fails() {
    for (what, source, marker) in [
        (
            "serde_json::from_str",
            "pub fn verdict_of(text: &str) -> Option<serde_json::Value> {\n    serde_json::from_str(text).ok()\n}\n",
            "from_str",
        ),
        (
            "turbofish",
            "pub fn verdict_of(text: &str) -> Option<serde_json::Value> {\n    serde_json::from_str::<serde_json::Value>(text).ok()\n}\n",
            "from_str",
        ),
        (
            "imported",
            "use serde_json::from_str;\npub fn verdict_of(text: &str) -> Option<serde_json::Value> {\n    from_str(text).ok()\n}\n",
            "from_str",
        ),
        (
            "spaced and split",
            "pub fn verdict_of(text: &str) -> Option<serde_json::Value> {\n    serde_json ::\n        from_str (text).ok()\n}\n",
            "from_str",
        ),
        (
            "from_slice",
            "pub fn verdict_of(text: &str) -> Option<serde_json::Value> {\n    serde_json::from_slice(text.as_bytes()).ok()\n}\n",
            "from_slice",
        ),
        (
            "from_reader",
            "pub fn verdict_of(text: &str) -> Option<serde_json::Value> {\n    serde_json::from_reader(text.as_bytes()).ok()\n}\n",
            "from_reader",
        ),
        (
            "RawValue::from_string",
            "pub fn verdict_of(text: &str) -> Option<Box<serde_json::value::RawValue>> {\n    serde_json::value::RawValue::from_string(text.to_string()).ok()\n}\n",
            "from_string",
        ),
        (
            "a fn named like a listed site of another file",
            "pub fn reasons_in(text: &str) -> Option<serde_json::Value> {\n    let _ = crate::structured::read(text);\n    serde_json::from_str(text).ok()\n}\n",
            "from_str",
        ),
    ] {
        let source = format!("{REVIEW_SRC}{source}");
        refused(what, REVIEW, &source, marker, &[]);
    }
}

/// A second parse in the driver, outside `reasons_in`, fails.
#[test]
fn a_second_parse_site_in_run_rs_fails() {
    let source = format!(
        "{RUN_SRC}fn output_of(text: &str) -> serde_json::Value {{\n    serde_json::from_str(text).unwrap()\n}}\n"
    );
    refused("a second site", RUN, &source, "from_str(text)", &[]);
    // Beside the reader in the same file, inside another fn.
    let source = format!(
        "{RUN_SRC}fn output_of(text: &str) -> serde_json::Value {{\n    let t = crate::structured::read(text).unwrap();\n    serde_json::from_str(&t).unwrap()\n}}\n"
    );
    refused("beside the reader", RUN, &source, "from_str(&t)", &[]);
}

/// A reply site that does not call the reader fails, naming the reader.
#[test]
fn a_reply_site_without_the_reader_fails() {
    for (what, file, source, marker) in [
        (
            "schema.rs check",
            SCHEMA,
            "use serde_json::Value;\npub fn check(compiled: &Compiled, message: &str) -> Result<String, Vec<Finding>> {\n    let Ok(value) = serde_json::from_str::<Value>(message.trim()) else {\n        return Err(vec![]);\n    };\n    let _ = value;\n    Ok(message.to_string())\n}\npub fn check_arguments(compiled: &Compiled, args: &str) -> Result<(), Vec<Finding>> {\n    let Ok(value) = serde_json::from_str::<Value>(args.trim()) else {\n        return Err(vec![]);\n    };\n    let _ = value;\n    Ok(())\n}\n",
            "fn check(|from_str::<Value>(message",
        ),
        (
            "run.rs reasons_in",
            RUN,
            "fn reasons_in(output: &str, field: &str) -> Result<(String, Vec<String>), String> {\n    let value: serde_json::Value = serde_json::from_str(output.trim())\n        .map_err(|_| \"its final message is not JSON\".to_string())?;\n    let _ = (value, field);\n    Ok((output.to_string(), vec![]))\n}\n",
            "fn reasons_in|from_str(output",
        ),
        (
            "verdict.rs read_clear",
            VERDICT,
            "use serde_json::value::RawValue;\nfn read_clear(reply: &ReviewReply, keys: Option<&[String]>) -> Result<Verdict, Unclear> {\n    let t = reply.text.trim_matches([' ', '\\t', '\\n', '\\r']);\n    let map: std::collections::BTreeMap<String, Box<RawValue>> =\n        serde_json::from_str(t).map_err(|_| Unclear::Json)?;\n    let _ = map;\n    Err(Unclear::Keys)\n}\n",
            "fn read_clear|from_str(t)",
        ),
        (
            "a comment naming the reader is no call",
            SCHEMA,
            "use serde_json::Value;\npub fn check(compiled: &Compiled, message: &str) -> Result<String, Vec<Finding>> {\n    // structured::read(message) first\n    let Ok(value) = serde_json::from_str::<Value>(message.trim()) else {\n        return Err(vec![]);\n    };\n    let _ = value;\n    Ok(message.to_string())\n}\n",
            "fn check(|from_str::<Value>(message",
        ),
    ] {
        refused(what, file, source, marker, &["structured::read"]);
    }
}

/// `parse::<…>` of a `Value` is a JSON parse; outside a listed site it
/// fails (a timestamp parse does not).
#[test]
fn a_parse_turbofish_of_value_fails() {
    for (what, source, marker) in [
        (
            "parse::<serde_json::Value>",
            "pub fn verdict_of(text: &str) -> Option<serde_json::Value> {\n    text.parse::<serde_json::Value>().ok()\n}\n",
            "parse::<serde_json::Value>",
        ),
        (
            "parse::<Value>",
            "use serde_json::Value;\npub fn verdict_of(text: &str) -> Option<Value> {\n    text.parse::<Value>().ok()\n}\n",
            "parse::<Value>",
        ),
        (
            "spaced",
            "pub fn verdict_of(text: &str) -> Option<serde_json::Value> {\n    text.parse :: < serde_json :: Value > ().ok()\n}\n",
            "parse ::",
        ),
    ] {
        let source = format!("{REVIEW_SRC}{source}");
        refused(what, REVIEW, &source, marker, &[]);
    }
}

/// `use serde_json as …` and a `serde_json::*` glob in am-engine fail
/// (they would hide a parse from the token rule).
#[test]
fn a_serde_json_alias_or_glob_fails() {
    for (what, source, marker) in [
        (
            "alias",
            "use serde_json as sj;\npub fn verdict_of(text: &str) -> Option<sj::Value> {\n    None\n}\n",
            "serde_json as",
        ),
        (
            "alias in a group",
            "use {serde_json as sj, std::fmt};\npub fn verdict_of(text: &str) -> Option<sj::Value> {\n    None\n}\n",
            "serde_json as",
        ),
        (
            "self alias in a group",
            "use serde_json::{self as sj};\npub fn verdict_of(text: &str) -> Option<sj::Value> {\n    None\n}\n",
            "self as",
        ),
        (
            "glob",
            "use serde_json::*;\npub fn verdict_of(text: &str) -> Option<Value> {\n    None\n}\n",
            "serde_json::*",
        ),
    ] {
        let source = format!("{REVIEW_SRC}{source}");
        refused(what, REVIEW, &source, marker, &["serde_json"]);
    }
}
