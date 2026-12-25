//! Story 2.1 guard (AD-15, owner 2026-11-22): the interim CLI Account edit
//! reads the typed id and the key only from a real terminal. A fake
//! terminal exists only in am-testkit (a dev-dependency) or under
//! `cfg(test)`, so am-testkit must never reach a non-dev dependency of the
//! `agentic` binary, through any feature. The guard reads the workspace's
//! live `cargo metadata --no-deps` (offline) and walks am-app's declared
//! normal, build and optional edges through the workspace crates (only a
//! workspace crate can depend on am-testkit); a self-check on a synthetic
//! graph shows the walk finds such an edge and ignores a dev edge.
#![forbid(unsafe_code)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use common::repo_root;
use serde_json::{Value, json};

fn live_metadata() -> Value {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    // `--no-deps`: the workspace's own packages with every declared
    // dependency (kind, optional), offline. Only a workspace crate can
    // depend on am-testkit, so walking them is enough.
    let out = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .current_dir(repo_root())
        .output()
        .expect("cargo metadata runs");
    assert!(
        out.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("cargo metadata prints JSON")
}

fn package<'m>(meta: &'m Value, name: &str) -> &'m Value {
    meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("no package {name}"))
}

/// The workspace packages `from` reaches through declared dependencies
/// whose kind passes `follow` (`None` normal, `Some("build")`,
/// `Some("dev")`). An optional dependency counts as reached: some feature
/// can turn it on.
fn reached(meta: &Value, from: &str, follow: &dyn Fn(Option<&str>) -> bool) -> BTreeSet<String> {
    let deps: BTreeMap<String, Vec<(String, Option<String>)>> = meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let list = p["dependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|d| {
                    (
                        d["name"].as_str().unwrap().to_string(),
                        d["kind"].as_str().map(str::to_string),
                    )
                })
                .collect();
            (p["name"].as_str().unwrap().to_string(), list)
        })
        .collect();
    let mut seen = BTreeSet::new();
    let mut todo = vec![from.to_string()];
    while let Some(name) = todo.pop() {
        for (dep, kind) in deps.get(&name).into_iter().flatten() {
            if follow(kind.as_deref()) && seen.insert(dep.clone()) {
                todo.push(dep.clone());
            }
        }
    }
    seen
}

fn non_dev(kind: Option<&str>) -> bool {
    kind != Some("dev")
}

/// The crates of test doubles and test servers: never in `agentic`. Story
/// 5.5a added am-e2e, which holds the browser tests' server.
const TEST_CRATES: [&str; 2] = ["am-testkit", "am-e2e"];

/// The test crates the `agentic` binary would link (am-app's normal and
/// build edges, optional ones included).
fn release_offenders(meta: &Value) -> Vec<String> {
    reached(meta, "am-app", &non_dev)
        .into_iter()
        .filter(|n| TEST_CRATES.contains(&n.as_str()))
        .collect()
}

/// The features, of am-app and every crate it links, that turn a test crate
/// on, as `<crate>/<feature> enables <what>`.
fn feature_offenders(meta: &Value) -> Vec<String> {
    let linked = reached(meta, "am-app", &non_dev);
    let mut found = Vec::new();
    for p in meta["packages"].as_array().unwrap() {
        let name = p["name"].as_str().unwrap();
        if name != "am-app" && !linked.contains(name) {
            continue;
        }
        for (feature, enables) in p["features"].as_object().into_iter().flatten() {
            for e in enables.as_array().unwrap() {
                let e = e.as_str().unwrap();
                if TEST_CRATES.iter().any(|t| e.contains(t)) {
                    found.push(format!("{name}/{feature} enables {e}"));
                }
            }
        }
    }
    found
}

#[test]
fn am_testkit_is_never_a_non_dev_dependency_of_the_agentic_binary() {
    let meta = live_metadata();
    let app = package(&meta, "am-app");
    assert!(
        app["targets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "agentic" && t["kind"] == json!(["bin"])),
        "am-app builds the agentic binary"
    );
    assert_eq!(
        release_offenders(&meta),
        Vec::<String>::new(),
        "a test crate (am-testkit's FakeTerminal, am-e2e's server) reaches the agentic binary"
    );
    // The walk looks at the right graph: with dev edges, am-app reaches it.
    assert!(
        reached(&meta, "am-app", &|_| true).contains("am-testkit"),
        "am-testkit is am-app's dev-dependency"
    );
    // No feature of any crate the binary links turns a test crate on.
    assert_eq!(feature_offenders(&meta), Vec::<String>::new());
}

/// Story 5.5a: no way of linking a test crate that is off by default gets
/// past the guard. On made-up metadata, for am-testkit and for am-e2e: an
/// optional dependency of am-app with no feature naming it, one renamed, one
/// for a single platform, one behind a crate am-app links, one behind an
/// optional crate, and a feature that turns one on. A dev-dependency, and a
/// test crate's own link to am-app, are fine.
#[test]
fn an_optional_link_to_a_test_crate_is_refused() {
    let dep = |name: &str, kind: Value, optional: bool| json!({ "name": name, "kind": kind, "optional": optional, "rename": null, "target": null });
    let graph = |app: Value, app_features: Value, config: Value, config_features: Value| {
        json!({ "packages": [
            { "name": "am-app", "dependencies": app, "features": app_features },
            { "name": "am-config", "dependencies": config, "features": config_features },
            { "name": "am-testkit", "dependencies": [], "features": {} },
            { "name": "am-e2e", "dependencies": [dep("am-app", Value::Null, true)],
              "features": { "e2e-server": ["dep:am-app"] } }
        ]})
    };
    for test in TEST_CRATES {
        let optional = dep(test, Value::Null, true);
        let mut renamed = optional.clone();
        renamed["rename"] = json!("helpers");
        let mut one_platform = optional.clone();
        one_platform["target"] = json!("cfg(target_os = \"macos\")");
        for (what, link) in [
            ("optional", optional.clone()),
            ("renamed", renamed),
            ("for one platform", one_platform),
            ("a build dependency", dep(test, json!("build"), true)),
        ] {
            let found = |meta: &Value| release_offenders(meta).contains(&test.to_string());
            let direct = graph(json!([link]), json!({}), json!([]), json!({}));
            assert!(found(&direct), "{test}: {what}");
            for through_optional in [false, true] {
                let config = json!([dep("am-config", Value::Null, through_optional)]);
                let behind = graph(config, json!({}), json!([link]), json!({}));
                assert!(found(&behind), "{test}: {what}, one crate on");
            }
        }

        let on = json!({ "server": [format!("dep:{test}")] });
        let by_app = graph(json!([]), on.clone(), json!([]), json!({}));
        assert_eq!(
            feature_offenders(&by_app),
            [format!("am-app/server enables dep:{test}")]
        );
        let config = json!([dep("am-config", Value::Null, false)]);
        let by_config = graph(config, json!({}), json!([]), on);
        assert_eq!(
            feature_offenders(&by_config),
            [format!("am-config/server enables dep:{test}")]
        );

        let dev = json!([dep(test, json!("dev"), false)]);
        let fine = graph(dev, json!({ "server": [] }), json!([]), json!({}));
        assert!(release_offenders(&fine).is_empty(), "a dev-dependency");
        assert!(feature_offenders(&fine).is_empty(), "am-e2e's own feature");
    }
}

/// The source of the binary never names the test kit.
#[test]
fn am_app_sources_never_name_the_test_kit() {
    fn walk(dir: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let text = std::fs::read_to_string(&p).unwrap();
                if text.contains("am_testkit") {
                    out.push(p.display().to_string());
                }
            }
        }
    }
    let mut found = Vec::new();
    walk(&repo_root().join("crates/am-app/src"), &mut found);
    assert!(found.is_empty(), "am-app/src names am_testkit: {found:?}");
}

/// Self-check of the walk on a synthetic graph: a normal, build or
/// optional edge from am-app (directly or through another workspace crate)
/// to am-testkit is found; a dev edge is not.
#[test]
fn the_guard_finds_a_normal_edge_to_the_test_kit() {
    let graph = |kind: Value, optional: bool, via: bool| {
        let to_kit = json!([{ "name": "am-testkit", "kind": kind, "optional": optional }]);
        let (app, mid) = if via {
            (
                json!([{ "name": "am-config", "kind": null, "optional": false }]),
                to_kit,
            )
        } else {
            (to_kit, json!([]))
        };
        json!({ "packages": [
            { "name": "am-app", "dependencies": app },
            { "name": "am-config", "dependencies": mid },
            { "name": "am-testkit", "dependencies": [] }
        ]})
    };
    let kit = vec!["am-testkit".to_string()];
    assert_eq!(release_offenders(&graph(Value::Null, false, false)), kit);
    assert_eq!(release_offenders(&graph(Value::Null, false, true)), kit);
    assert_eq!(release_offenders(&graph(Value::Null, true, false)), kit);
    assert_eq!(release_offenders(&graph(json!("build"), false, false)), kit);
    assert!(release_offenders(&graph(json!("dev"), false, false)).is_empty());
    assert!(release_offenders(&graph(json!("dev"), false, true)).is_empty());
}

// ------------------------------------------------ the terminal itself

/// One `impl … Terminal for <type>` found in a crate's sources.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TerminalImpl {
    /// Path from the repo root, forward slashes.
    file: String,
    /// The implementing type.
    ty: String,
}

/// The type of an `impl [<…>] [path::]Terminal for <type>` line, if `line`
/// is one (the trait's last path segment is exactly `Terminal`).
fn terminal_impl_type(line: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix("impl")?;
    if !rest.starts_with([' ', '<']) {
        return None;
    }
    let (head, tail) = rest.split_once(" for ")?;
    let trait_path = head.rsplit([' ', '>']).next()?;
    if trait_path.rsplit("::").next()? != "Terminal" {
        return None;
    }
    let ty: String = tail
        .trim_start()
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
        .collect();
    (!ty.is_empty()).then_some(ty)
}

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for e in read.flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Every `Terminal` implementation under `crates/*/src` of the repo at
/// `root`, am-testkit left out (the one crate that may hold a fake).
fn terminal_impls(root: &Path) -> Vec<TerminalImpl> {
    let mut found = Vec::new();
    let Ok(crates) = std::fs::read_dir(root.join("crates")) else {
        return found;
    };
    for krate in crates.flatten() {
        if krate.file_name() == "am-testkit" {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&krate.path().join("src"), &mut files);
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            let rel = file
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            for line in text.lines() {
                if let Some(ty) = terminal_impl_type(line) {
                    found.push(TerminalImpl {
                        file: rel.clone(),
                        ty,
                    });
                }
            }
        }
    }
    found.sort_by(|a, b| (&a.file, &a.ty).cmp(&(&b.file, &b.ty)));
    found
}

const REAL_TERMINAL_FILE: &str = "crates/am-app/src/terminal.rs";
const REAL_TERMINAL_TYPE: &str = "OwnerTerminal";
const MAIN_FILE: &str = "crates/am-app/src/main.rs";
/// The one construction of the real terminal.
const REAL_CONSTRUCTION: &str = "OwnerTerminal::new()";
/// How `main.rs` binds it: the only value a `terminal` may be given there.
const REAL_BOXED: &str = "Box::new(am_app::terminal::OwnerTerminal::new())";

/// Story 2.5, owner answer (a), 2026-11-29 (the tightened exception): the
/// one other `Terminal` implementation outside am-testkit is
/// `RedactingTerminal`, in `crates/am-app/src/logging.rs`, and only while
/// its one field is `inner: Box<dyn Terminal>` and each input method's body
/// is the matching `self.inner.<same>(..)` call (only `show` may redact
/// before it delegates), so it adds no input source.
const WRAPPER_FILE: &str = "crates/am-app/src/logging.rs";
const WRAPPER_TYPE: &str = "RedactingTerminal";
/// The wrapper's one field, whitespace removed.
const WRAPPER_FIELD: &str = "inner:Box<dynTerminal>";
/// The `Terminal` methods that read the owner's input or state: each must
/// only delegate.
const INPUT_METHODS: [&str; 5] = [
    "interactive",
    "read_line",
    "read_secret",
    "discard_typed_ahead",
    "interrupted",
];

/// The code of a Rust file as one string: whole-line comments dropped
/// (they may name the rule), all whitespace removed.
fn code_of(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("//"))
        .flat_map(str::split_whitespace)
        .collect()
}

fn ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Why the terminal a command of the `agentic` binary gets could be other
/// than the owner's real one, read from am-app's sources (review of story
/// 3.1: the terminal is built once in `main.rs` and handed to each
/// command's context, by field shorthand too, so a `terminal:` field count
/// would not see it):
///
/// - outside `terminal.rs`, am-app's code names `OwnerTerminal` only as the
///   one `OwnerTerminal::new()`, which appears exactly once, in `main.rs`
///   (no second construction, no `OwnerTerminal::default()`, no literal);
/// - `main.rs` names no other type ending in `Terminal`, nor the `Terminal`
///   trait (`Box<dyn Terminal>`): it can hold a terminal only by building
///   the real one;
/// - every `terminal:` field and every `terminal =` binding in `main.rs`
///   is given exactly `Box::new(am_app::terminal::OwnerTerminal::new())`,
///   so a shorthand `terminal` cannot come from another constructor.
fn construction_offences(root: &Path) -> Vec<String> {
    let mut why = Vec::new();
    let mut files = Vec::new();
    rust_files(&root.join("crates/am-app/src"), &mut files);
    files.sort();
    // (file, constructions, other mentions) outside the real terminal's file.
    let mut built: Vec<(String, usize)> = Vec::new();
    for file in &files {
        let rel = file
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel == REAL_TERMINAL_FILE {
            continue;
        }
        let code = code_of(&std::fs::read_to_string(file).unwrap_or_default());
        let constructions = code.matches(REAL_CONSTRUCTION).count();
        let mentions = code.matches(REAL_TERMINAL_TYPE).count();
        if constructions > 0 {
            built.push((rel.clone(), constructions));
        }
        if mentions > constructions {
            why.push(format!(
                "{rel} names {REAL_TERMINAL_TYPE} other than as `{REAL_CONSTRUCTION}`: outside {REAL_TERMINAL_FILE} the real terminal is only built, once, in {MAIN_FILE}"
            ));
        }
    }
    if built != [(MAIN_FILE.to_string(), 1)] {
        let found: Vec<String> = built.iter().map(|(f, n)| format!("{n} in {f}")).collect();
        why.push(format!(
            "`{REAL_CONSTRUCTION}` must appear exactly once in crates/am-app/src, in {MAIN_FILE}: the binary builds one terminal and every command takes it (found {})",
            if found.is_empty() {
                "none".to_string()
            } else {
                found.join(", ")
            }
        ));
    }
    let main = code_of(&std::fs::read_to_string(root.join(MAIN_FILE)).unwrap_or_default());
    // A type whose name ends in `Terminal` (or the trait itself): only the
    // real one, in its one construction.
    for (at, word) in main.match_indices("Terminal") {
        let after = &main[at + word.len()..];
        if after.starts_with(ident_char) {
            // A longer name (`TerminalPrompt`), not a `Terminal` type.
            continue;
        }
        let before = &main[..at];
        let real = before.ends_with("::Owner") && after.starts_with("::new()");
        if !real {
            let name: String = before
                .chars()
                .rev()
                .take_while(|c| ident_char(*c))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            why.push(format!(
                "{MAIN_FILE} names `{name}Terminal`: it may name no `Terminal` type or trait but the one `{REAL_BOXED}`"
            ));
        }
    }
    // A `terminal` field or binding: given only the real terminal.
    for (at, word) in main.match_indices("terminal") {
        let after = &main[at + word.len()..];
        let given = if let Some(rest) = after.strip_prefix(':') {
            // `terminal::` is a path, not a field.
            (!rest.starts_with(':')).then_some(rest)
        } else if let Some(rest) = after.strip_prefix('=') {
            // `==` compares and `=>` is a match arm; neither binds.
            (!rest.starts_with('=') && !rest.starts_with('>')).then_some(rest)
        } else {
            None
        };
        if given.is_some_and(|rest| !rest.starts_with(REAL_BOXED)) {
            why.push(format!(
                "{MAIN_FILE} gives a `terminal` something other than `{REAL_BOXED}`: every command's terminal is the one real terminal"
            ));
        }
    }
    why
}

/// `text` with every `//` comment removed (to the line's end), whitespace
/// kept.
fn without_comments(text: &str) -> String {
    text.lines()
        .map(|l| l.split_once("//").map_or(l, |(code, _)| code))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The text between the bracket at `open` (`{` or `(`) and its match.
fn bracketed(code: &str, open: usize) -> Option<&str> {
    let (o, c) = match code[open..].chars().next()? {
        '{' => ('{', '}'),
        '(' => ('(', ')'),
        _ => return None,
    };
    let mut depth = 0usize;
    for (i, ch) in code[open..].char_indices() {
        if ch == o {
            depth += 1;
        } else if ch == c {
            depth -= 1;
            if depth == 0 {
                return Some(&code[open + 1..open + i]);
            }
        }
    }
    None
}

/// `text` with all whitespace removed.
fn squeezed(text: &str) -> String {
    text.split_whitespace().collect()
}

/// The parts of `list` split at the commas outside every bracket.
fn top_level_parts(list: &str) -> Vec<String> {
    let (mut parts, mut part, mut depth) = (Vec::new(), String::new(), 0i32);
    for ch in list.chars() {
        match ch {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut part));
                continue;
            }
            _ => {}
        }
        part.push(ch);
    }
    parts.push(part);
    parts
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// Why `logging.rs`'s `RedactingTerminal` is not the tightened exception
/// (owner answer (a), 2026-11-29); empty when it is: its one field is
/// `inner: Box<dyn Terminal>`, and each of [`INPUT_METHODS`] has a body
/// that is exactly `self.inner.<same>(<its own arguments>)`.
fn wrapper_offences(text: &str) -> Vec<String> {
    let code = without_comments(text);
    let mut why = Vec::new();
    let field_words =
        format!("{WRAPPER_FILE}: {WRAPPER_TYPE}'s only field must be `inner: Box<dyn Terminal>`");
    match code.find(&format!("struct {WRAPPER_TYPE}")) {
        None => why.push(format!("{WRAPPER_FILE} defines no {WRAPPER_TYPE}")),
        Some(at) => {
            let after = at + "struct ".len() + WRAPPER_TYPE.len();
            let open = code[after..]
                .find(|c: char| !c.is_whitespace())
                .map(|n| after + n);
            match open.filter(|o| code[*o..].starts_with('{')) {
                Some(open) => {
                    let fields: Vec<String> = bracketed(&code, open)
                        .map(top_level_parts)
                        .unwrap_or_default()
                        .iter()
                        .map(|f| squeezed(f))
                        .collect();
                    if fields != [WRAPPER_FIELD] {
                        why.push(format!("{field_words} (found {fields:?})"));
                    }
                }
                None => why.push(format!(
                    "{field_words} (it is not a struct with named fields)"
                )),
            }
        }
    }
    let header = code
        .find(&format!("Terminal for {WRAPPER_TYPE}"))
        .and_then(|at| code[at..].find('{').map(|n| at + n));
    let Some(body) = header.and_then(|open| bracketed(&code, open)) else {
        why.push(format!(
            "{WRAPPER_FILE} has no `impl Terminal for {WRAPPER_TYPE}` block"
        ));
        return why;
    };
    for method in INPUT_METHODS {
        let sign = format!("fn {method}(");
        let Some(at) = body.find(&sign) else {
            why.push(format!(
                "{WRAPPER_FILE}: {WRAPPER_TYPE}::{method} is missing; each input method only calls `self.inner.{method}(..)`"
            ));
            continue;
        };
        let params_open = at + sign.len() - 1;
        let params = bracketed(body, params_open).unwrap_or_default();
        let args: Vec<String> = top_level_parts(params)
            .into_iter()
            .filter(|p| !p.contains("self"))
            .map(|p| p.split(':').next().unwrap_or_default().trim().to_string())
            .collect();
        let after_params = params_open + params.len() + 2;
        let fn_body = body[after_params..]
            .find('{')
            .map(|n| after_params + n)
            .and_then(|open| bracketed(body, open))
            .map(squeezed)
            .unwrap_or_default();
        let call = format!("self.inner.{method}({})", args.join(","));
        if fn_body != call && fn_body != format!("{call};") {
            why.push(format!(
                "{WRAPPER_FILE}: {WRAPPER_TYPE}::{method}'s body must be exactly `{call}` (found `{fn_body}`): the wrapper adds no input source"
            ));
        }
    }
    why
}

/// Why the repo at `root` could hand the `agentic` binary a terminal that
/// is not the owner's real one; empty when it cannot:
///
/// - a `Terminal` implementation outside am-testkit that is not
///   `OwnerTerminal`'s in `crates/am-app/src/terminal.rs`;
/// - that file, or the line declaring its module, under a `cfg(feature`
///   attribute (a feature could then swap the terminal);
/// - the real terminal built anywhere but once, as `OwnerTerminal::new()`
///   in `crates/am-app/src/main.rs`, or `main.rs` naming another `Terminal`
///   type or binding a `terminal` from anything else (see
///   [`construction_offences`]).
fn terminal_offences(root: &Path) -> Vec<String> {
    let mut why = Vec::new();
    let impls = terminal_impls(root);
    if !impls
        .iter()
        .any(|i| i.file == REAL_TERMINAL_FILE && i.ty == REAL_TERMINAL_TYPE)
    {
        why.push(format!(
            "{REAL_TERMINAL_FILE} does not implement Terminal for {REAL_TERMINAL_TYPE}"
        ));
    }
    for i in &impls {
        let real = i.file == REAL_TERMINAL_FILE && i.ty == REAL_TERMINAL_TYPE;
        let wrapper = i.file == WRAPPER_FILE && i.ty == WRAPPER_TYPE;
        if !real && !wrapper {
            why.push(format!(
                "{} implements Terminal for {}: the only ones outside am-testkit are {REAL_TERMINAL_TYPE} in {REAL_TERMINAL_FILE} and its redacting wrapper {WRAPPER_TYPE} in {WRAPPER_FILE}",
                i.file, i.ty
            ));
        }
    }
    if impls
        .iter()
        .any(|i| i.file == WRAPPER_FILE && i.ty == WRAPPER_TYPE)
    {
        let text = std::fs::read_to_string(root.join(WRAPPER_FILE)).unwrap_or_default();
        why.extend(wrapper_offences(&text));
    }
    let feature_gate = |text: &str| text.contains("cfg(feature") || text.contains("feature =");
    let real = std::fs::read_to_string(root.join(REAL_TERMINAL_FILE)).unwrap_or_default();
    if feature_gate(&real) {
        why.push(format!(
            "{REAL_TERMINAL_FILE} names a cargo feature: no feature may choose the terminal"
        ));
    }
    // No environment variable may choose or loosen the terminal (owner,
    // 2026-11-22): the real terminal's code reads none. Comments may name
    // the rule.
    let reads_env = real
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("//"))
        .any(|l| l.contains("env::") || l.contains("env!("));
    if reads_env {
        why.push(format!(
            "{REAL_TERMINAL_FILE} reads the environment: no env var may choose the terminal"
        ));
    }
    let lib = std::fs::read_to_string(root.join("crates/am-app/src/lib.rs")).unwrap_or_default();
    let lines: Vec<&str> = lib.lines().map(str::trim).collect();
    match lines.iter().position(|l| *l == "pub mod terminal;") {
        None => why.push("crates/am-app/src/lib.rs does not declare `pub mod terminal;`".into()),
        Some(at) => {
            // The attributes right above the declaration.
            let gated = lines[..at]
                .iter()
                .rev()
                .take_while(|l| l.starts_with("#["))
                .any(|l| l.starts_with("#[cfg"));
            if gated {
                why.push(
                    "crates/am-app/src/lib.rs declares `mod terminal` under a cfg attribute".into(),
                );
            }
        }
    }
    why.extend(construction_offences(root));
    why
}

/// Story 2.1 (review): the guard above knows only the name `am-testkit`.
/// This one reads the sources: outside am-testkit the only `Terminal`
/// implementations are `OwnerTerminal`'s, in am-app's `terminal.rs`, under
/// no cargo feature, and am-app builds it exactly once, in `main.rs`, as
/// the only terminal any command is given (review of story 3.1).
///
/// Story 2.5, owner answer (a), 2026-11-29: the one other implementation is
/// the redacting wrapper `RedactingTerminal` in `logging.rs`, the
/// tightened exception ([`wrapper_offences`]).
#[test]
fn the_only_terminal_outside_the_test_kit_is_the_owners_real_one() {
    let root = repo_root();
    assert_eq!(terminal_offences(&root), Vec::<String>::new());
    // `terminal.rs` implements the real terminal once per platform.
    let mut impls = terminal_impls(&root);
    impls.dedup();
    assert_eq!(
        impls,
        vec![
            TerminalImpl {
                file: WRAPPER_FILE.into(),
                ty: WRAPPER_TYPE.into(),
            },
            TerminalImpl {
                file: REAL_TERMINAL_FILE.into(),
                ty: REAL_TERMINAL_TYPE.into(),
            },
        ],
        "the real terminal and its one redacting wrapper, nothing else"
    );
    // The scan sees the fake where it may live: it is not blind to it.
    let kit = std::fs::read_to_string(root.join("crates/am-testkit/src/lib.rs")).unwrap();
    assert!(
        kit.lines()
            .any(|l| terminal_impl_type(l).as_deref() == Some("FakeTerminal")),
        "am-testkit holds the fake terminal"
    );
}

/// Self-check on a synthetic tree: a clean tree passes; a second
/// implementation (in am-app or another crate), a feature-gated real one, a
/// gated module and a `main.rs` built with another terminal are each
/// found; an implementation inside am-testkit is not. One construction
/// shared by field shorthand is clean; a second construction of the real
/// terminal, a shorthand `terminal` bound from another constructor and
/// another `Terminal` type or the trait named in `main.rs` are each found.
#[test]
fn the_terminal_guard_finds_a_fake_a_feature_gate_and_another_main() {
    const REAL: &str = "pub struct OwnerTerminal;\nimpl Terminal for OwnerTerminal {\n}\n";
    const LIB: &str = "pub mod accounts;\npub mod terminal;\n";
    const MAIN: &str = "fn main() {\n    let ctx = AccountsContext {\n        terminal: Box::new(am_app::terminal::OwnerTerminal::new()),\n    };\n}\n";
    let tree = |files: &[(&str, &str)]| {
        let dir = tempfile::tempdir().unwrap();
        for (rel, text) in [
            (REAL_TERMINAL_FILE, REAL),
            ("crates/am-app/src/lib.rs", LIB),
            ("crates/am-app/src/main.rs", MAIN),
            (
                "crates/am-testkit/src/lib.rs",
                "impl Terminal for FakeTerminal {}\n",
            ),
        ]
        .iter()
        .chain(files)
        {
            common::write(dir.path(), rel, text);
        }
        dir
    };
    let offences = |files: &[(&str, &str)]| terminal_offences(tree(files).path());

    assert_eq!(offences(&[]), Vec::<String>::new(), "a clean tree");

    let fake = "impl am_domain::Terminal for ScriptedTerminal {\n}\n";
    for rel in ["crates/am-app/src/scripted.rs", "crates/am-net/src/lib.rs"] {
        let why = offences(&[(rel, fake)]);
        assert_eq!(why.len(), 1, "{why:?}");
        assert!(why[0].contains("ScriptedTerminal") && why[0].contains(rel));
    }
    let generic = "impl<T: Send> Terminal for Wrapped<T> {\n}\n";
    assert_eq!(
        offences(&[("crates/am-app/src/wrapped.rs", generic)]).len(),
        1
    );
    // Another type in the real file is a second terminal too.
    let second = format!("{REAL}impl Terminal for EnvTerminal {{}}\n");
    assert_eq!(offences(&[(REAL_TERMINAL_FILE, &second)]).len(), 1);

    let gated = format!("#[cfg(feature = \"scripted\")]\nmod scripted {{}}\n{REAL}");
    let why = offences(&[(REAL_TERMINAL_FILE, &gated)]);
    assert!(why.iter().any(|w| w.contains("feature")), "{why:?}");

    let by_env = format!(
        "{REAL}pub fn interactive() -> bool {{ std::env::var(\"AGENTIC_TTY\").is_ok() }}\n"
    );
    let why = offences(&[(REAL_TERMINAL_FILE, &by_env)]);
    assert!(why.iter().any(|w| w.contains("environment")), "{why:?}");

    let gated_mod = "pub mod accounts;\n#[cfg(feature = \"real-terminal\")]\npub mod terminal;\n";
    let why = offences(&[("crates/am-app/src/lib.rs", gated_mod)]);
    assert!(why.iter().any(|w| w.contains("cfg attribute")), "{why:?}");

    let other_main = MAIN.replace("OwnerTerminal::new()", "terminal_from_env()");
    let why = offences(&[("crates/am-app/src/main.rs", &other_main)]);
    assert!(why.iter().any(|w| w.contains("main.rs")), "{why:?}");
    let two = format!("{MAIN}fn other() {{ let c = C {{ terminal: Box::new(Scripted) }}; }}\n");
    let why = offences(&[("crates/am-app/src/main.rs", &two)]);
    assert!(why.iter().any(|w| w.contains("main.rs")), "{why:?}");

    // Review of story 3.1: the terminal is built once and shared. A main
    // that builds the owner's side once and hands its terminal to two
    // contexts by field shorthand is clean.
    const SHARED: &str = "fn owner_side() -> OwnerSide {\n    OwnerSide {\n        terminal: Box::new(am_app::terminal::OwnerTerminal::new()),\n    }\n}\nfn accounts() {\n    let OwnerSide { terminal } = owner_side();\n    let ctx = AccountsContext { terminal };\n}\nfn run() {\n    let OwnerSide { terminal } = owner_side();\n    let ctx = RunContext { terminal };\n    open(&mut TerminalPrompt);\n}\n";
    assert_eq!(
        offences(&[("crates/am-app/src/main.rs", SHARED)]),
        Vec::<String>::new(),
        "one construction, shared by shorthand"
    );
    // A second construction of the real terminal, in main or elsewhere in
    // am-app, is found although no `terminal:` field names it.
    let twice = format!("{MAIN}fn other() {{ let t = am_app::terminal::OwnerTerminal::new(); }}\n");
    let why = offences(&[("crates/am-app/src/main.rs", &twice)]);
    assert!(why.iter().any(|w| w.contains("exactly once")), "{why:?}");
    let elsewhere = "pub fn context() { let t = crate::terminal::OwnerTerminal::new(); }\n";
    let why = offences(&[("crates/am-app/src/run.rs", elsewhere)]);
    assert!(
        why.iter()
            .any(|w| w.contains("exactly once") && w.contains("crates/am-app/src/run.rs")),
        "{why:?}"
    );
    let by_default = "pub fn context() { let t = crate::terminal::OwnerTerminal::default(); }\n";
    let why = offences(&[("crates/am-app/src/run.rs", by_default)]);
    assert!(
        why.iter().any(|w| w.contains("crates/am-app/src/run.rs")),
        "{why:?}"
    );
    // A context whose shorthand `terminal` comes from another constructor.
    let shorthand = format!(
        "{MAIN}fn other() {{\n    let terminal = Box::new(scripted::Scripted::new());\n    let ctx = RunContext {{ terminal }};\n}}\n"
    );
    let why = offences(&[("crates/am-app/src/main.rs", &shorthand)]);
    assert!(
        why.iter()
            .any(|w| w.contains("main.rs") && w.contains("`terminal`")),
        "{why:?}"
    );
    // Another `Terminal` type, or the trait itself, named in main.
    for other in [
        "fn other() { let t = FakeTerminal::new(); }\n",
        "fn other(t: Box<dyn Terminal>) {}\n",
        "fn other(t: Box<dyn am_domain::Terminal>) {}\n",
    ] {
        let named = format!("{MAIN}{other}");
        let why = offences(&[("crates/am-app/src/main.rs", &named)]);
        assert!(
            why.iter()
                .any(|w| w.contains("main.rs") && w.contains("Terminal")),
            "{other}: {why:?}"
        );
    }
    // Comments may name the rule and the type.
    let commented = format!(
        "{MAIN}// The owner's terminal: OwnerTerminal::new() is built once; no Box<dyn Terminal> here.\n"
    );
    assert_eq!(
        offences(&[("crates/am-app/src/main.rs", &commented)]),
        Vec::<String>::new()
    );

    // Not a Terminal implementation: other traits, and the trait itself.
    for line in [
        "impl Display for OwnerTerminal {",
        "impl TerminalPrompt for X {",
        "pub trait Terminal: Send {",
        "impl Drop for Restore {",
    ] {
        assert_eq!(terminal_impl_type(line), None, "{line}");
    }
    assert_eq!(
        terminal_impl_type("    impl Terminal for OwnerTerminal {").as_deref(),
        Some("OwnerTerminal")
    );
}

/// The shipped wrapper's shape (story 2.5): one field, each input method
/// delegating, `show` redacting before it delegates.
const WRAPPER: &str = "pub struct RedactingTerminal {\n    inner: Box<dyn Terminal>,\n}\n\nimpl RedactingTerminal {\n    pub fn new(inner: Box<dyn Terminal>) -> RedactingTerminal {\n        RedactingTerminal { inner }\n    }\n}\n\nimpl Terminal for RedactingTerminal {\n    fn interactive(&self) -> bool {\n        self.inner.interactive()\n    }\n    fn show(&mut self, text: &str) {\n        self.inner.show(&redact(text));\n    }\n    fn read_line(&mut self, timeout: Option<Duration>) -> Result<String, TerminalError> {\n        self.inner.read_line(timeout)\n    }\n    fn discard_typed_ahead(&mut self) {\n        self.inner.discard_typed_ahead();\n    }\n    fn read_secret(&mut self) -> Result<SecretString, TerminalError> {\n        self.inner.read_secret()\n    }\n    fn interrupted(&mut self) -> bool {\n        self.inner.interrupted()\n    }\n}\n";

/// Story 2.5, owner answer (a), 2026-11-29: the tightened exception, on
/// synthetic trees. The wrapper as shipped passes (its `new` stays `pub`:
/// an am-e2e trust test builds one directly, so its shipped callers are
/// limited by check-deps' `WRITER_SITES` instead). Each of these is found:
/// a second field; a field other than `inner: Box<dyn Terminal>`; an input
/// method whose body does anything but call the same method on
/// `self.inner` with its own arguments; another `impl Terminal` in
/// `logging.rs`; a `RedactingTerminal` in another file. Written first
/// (tester, 2026-11-29).
#[test]
fn the_redacting_terminal_is_the_one_wrapper_and_only_delegates() {
    const REAL: &str = "pub struct OwnerTerminal;\nimpl Terminal for OwnerTerminal {\n}\n";
    const LIB: &str = "pub mod accounts;\npub mod logging;\npub mod terminal;\n";
    const MAIN: &str = "fn main() {\n    let ctx = AccountsContext {\n        terminal: Box::new(am_app::terminal::OwnerTerminal::new()),\n    };\n}\n";
    let offences = |files: &[(&str, &str)]| {
        let dir = tempfile::tempdir().unwrap();
        for (rel, text) in [
            (REAL_TERMINAL_FILE, REAL),
            ("crates/am-app/src/lib.rs", LIB),
            ("crates/am-app/src/main.rs", MAIN),
            (
                "crates/am-testkit/src/lib.rs",
                "impl Terminal for FakeTerminal {}\n",
            ),
        ]
        .iter()
        .chain(files)
        {
            common::write(dir.path(), rel, text);
        }
        terminal_offences(dir.path())
    };

    assert_eq!(
        offences(&[(WRAPPER_FILE, WRAPPER)]),
        Vec::<String>::new(),
        "the wrapper as shipped is the exception"
    );
    let commented = WRAPPER.replace(
        "        self.inner.read_line(timeout)\n",
        "        // Delegates only.\n        self.inner.read_line(timeout)\n",
    );
    assert_eq!(
        offences(&[(WRAPPER_FILE, &commented)]),
        Vec::<String>::new(),
        "a comment in a body is not code"
    );

    let variants: Vec<(&str, String, &str)> = vec![
        (
            "a second field",
            WRAPPER.replace(
                "    inner: Box<dyn Terminal>,\n",
                "    inner: Box<dyn Terminal>,\n    script: Vec<String>,\n",
            ),
            "only field",
        ),
        (
            "another field name",
            WRAPPER.replace(
                "    inner: Box<dyn Terminal>,\n",
                "    term: Box<dyn Terminal>,\n",
            ),
            "only field",
        ),
        (
            "another field type",
            WRAPPER.replace(
                "    inner: Box<dyn Terminal>,\n",
                "    inner: Box<dyn Terminal + Sync>,\n",
            ),
            "only field",
        ),
        (
            "a tuple struct",
            WRAPPER.replace(
                "pub struct RedactingTerminal {\n    inner: Box<dyn Terminal>,\n}\n",
                "pub struct RedactingTerminal(Box<dyn Terminal>);\n",
            ),
            "only field",
        ),
        (
            "interactive answers by itself",
            WRAPPER.replace("        self.inner.interactive()\n", "        true\n"),
            "interactive",
        ),
        (
            "read_line with other arguments",
            WRAPPER.replace(
                "        self.inner.read_line(timeout)\n",
                "        self.inner.read_line(None)\n",
            ),
            "read_line",
        ),
        (
            "read_line with a scripted answer",
            WRAPPER.replace(
                "        self.inner.read_line(timeout)\n",
                "        Ok(\"yes\".to_string())\n",
            ),
            "read_line",
        ),
        (
            "read_secret from elsewhere",
            WRAPPER.replace(
                "        self.inner.read_secret()\n",
                "        Ok(SecretString::new(std::env::var(\"K\").unwrap_or_default()))\n",
            ),
            "read_secret",
        ),
        (
            "read_secret that changes the answer",
            WRAPPER.replace(
                "        self.inner.read_secret()\n",
                "        self.inner.read_secret().or_else(|_| self.inner.read_secret())\n",
            ),
            "read_secret",
        ),
        (
            "discard_typed_ahead that does nothing",
            WRAPPER.replace("        self.inner.discard_typed_ahead();\n", ""),
            "discard_typed_ahead",
        ),
        (
            "interrupted that answers by itself",
            WRAPPER.replace("        self.inner.interrupted()\n", "        false\n"),
            "interrupted",
        ),
        (
            "another impl Terminal in logging.rs",
            format!("{WRAPPER}pub struct EchoTerminal;\nimpl Terminal for EchoTerminal {{}}\n"),
            "EchoTerminal",
        ),
    ];
    for (what, text, words) in &variants {
        assert_ne!(text.as_str(), WRAPPER, "{what}: the variant differs");
        let why = offences(&[(WRAPPER_FILE, text)]);
        assert!(
            why.iter()
                .any(|w| w.contains(words) && w.contains(WRAPPER_FILE)),
            "{what}: found, naming {words}: {why:?}"
        );
    }

    // The wrapper's name in another file is another terminal.
    let why = offences(&[
        (WRAPPER_FILE, WRAPPER),
        ("crates/am-app/src/gate.rs", WRAPPER),
    ]);
    assert!(
        why.iter()
            .any(|w| w.contains("crates/am-app/src/gate.rs") && w.contains(WRAPPER_TYPE)),
        "a RedactingTerminal outside logging.rs: {why:?}"
    );
    let why = offences(&[("crates/am-net/src/lib.rs", WRAPPER)]);
    assert!(
        why.iter().any(|w| w.contains("crates/am-net/src/lib.rs")),
        "{why:?}"
    );
}
