//! RULE-12 trust test (story 5.26, DR-450; owner, 2026-12-25): the commit
//! gate never touches the login Keychain. A test may use the real Keychain
//! only with `CI=true`, and then only under its own throwaway service.
//!
//! This is a source scan, so it runs on every platform and opens no store.
//! It reads the test code of every crate and of xtask (`tests/`, `benches/`,
//! `examples/`, a file named `…tests.rs`, and the items of `src/` under
//! `cfg(test)` or the `test-support` feature). A use of the real store is any
//! mention of `KeychainStore` but in an import, and `am_secrets::self_test`
//! or `am_app::keychain` (by their bare names inside those two crates). Each
//! needs, earlier in the same function, one of the [`GUARDS`] followed by a
//! `return`, and a service made fresh there. An import that would hide a use
//! (an alias, a glob, a bare `self_test`), a use outside a function and the
//! Keychain crates themselves are findings too.
//! A function that is itself `#[cfg(not(target_os = "macos"))]` is left out:
//! there every Keychain call answers `NotSupported`.
//!
//! What it does not see: a `cfg(test)` module kept in a `src/` file of
//! another name (there is none), and a test that starts `/usr/bin/security`
//! or the `agentic` binary. `crates/am-app/tests/accounts_tty.rs` does both,
//! in a temporary HOME with a keychain file of its own.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// The one file the rule does not cover: the live runs, which need
/// `AM_LIVE=1` and read the owner's spike key.
const EXCEPTION: &str = "crates/am-e2e/tests/spike/live.rs";

/// What must stand before a use, with whitespace taken out.
const GUARDS: [&str; 3] = [
    // A test: the shared guard gives no store without `CI=true`.
    "real_keychain::throwaway()else{return",
    // The shared guard itself.
    "if!runs(std::env::var(\"CI\").ok().as_deref()){",
    // Written out, as story 4.53 first did.
    "ifstd::env::var(\"CI\").as_deref()!=Ok(\"true\"){",
];

/// `src` twice, at the same byte offsets: with comments blanked, and with
/// the contents of string and character literals blanked too.
fn views(src: &str) -> (String, String) {
    let s = src.as_bytes();
    let (mut text, mut code) = (s.to_vec(), s.to_vec());
    let blank = |view: &mut Vec<u8>, from: usize, to: usize| {
        for b in &mut view[from..to] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
    };
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with(b"//") {
            let end = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
            blank(&mut text, i, i + end);
            blank(&mut code, i, i + end);
            i += end;
        } else if rest.starts_with(b"/*") {
            let (mut depth, mut j) = (1, i + 2);
            while j < s.len() && depth > 0 {
                if s[j..].starts_with(b"/*") {
                    (depth, j) = (depth + 1, j + 2);
                } else if s[j..].starts_with(b"*/") {
                    (depth, j) = (depth - 1, j + 2);
                } else {
                    j += 1;
                }
            }
            blank(&mut text, i, j);
            blank(&mut code, i, j);
            i = j;
        } else if let Some(hashes) = raw_string(rest).filter(|_| i == 0 || !word(s[i - 1])) {
            let close = [b"\"".to_vec(), vec![b'#'; hashes]].concat();
            let open = i + rest.iter().position(|b| *b == b'"').unwrap() + 1;
            let end = (open..s.len())
                .find(|j| s[*j..].starts_with(&close))
                .unwrap_or(s.len());
            blank(&mut code, open, end);
            i = (end + close.len()).min(s.len());
        } else if s[i] == b'"' {
            let mut j = i + 1;
            while j < s.len() && s[j] != b'"' {
                j += if s[j] == b'\\' { 2 } else { 1 };
            }
            let end = j.min(s.len());
            blank(&mut code, i + 1, end);
            i = end + 1;
        } else if s[i] == b'\'' {
            // A character literal, or a lifetime (no closing quote).
            let end = if rest.get(1) == Some(&b'\\') {
                rest.iter().skip(3).position(|b| *b == b'\'').map(|p| p + 3)
            } else {
                src[i + 1..].chars().next().and_then(|c| {
                    let at = 1 + c.len_utf8();
                    (rest.get(at) == Some(&b'\'')).then_some(at)
                })
            };
            if let Some(end) = end {
                blank(&mut code, i + 1, i + end);
                i += end;
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    let view = |bytes| String::from_utf8(bytes).expect("whole characters are blanked");
    (view(text), view(code))
}

/// The number of `#` when a raw string (`r"`, `br#"`) starts here.
fn raw_string(rest: &[u8]) -> Option<usize> {
    let after = rest.strip_prefix(b"b").unwrap_or(rest).strip_prefix(b"r")?;
    let hashes = after.iter().take_while(|b| **b == b'#').count();
    (after.get(hashes) == Some(&b'"')).then_some(hashes)
}

/// Every place `word` stands in `code` as whole words.
fn places(code: &str, word: &str) -> Vec<usize> {
    let part = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    code.match_indices(word)
        .map(|(at, _)| at)
        .filter(|at| {
            !part(code[..*at].chars().next_back()) && !part(code[at + word.len()..].chars().next())
        })
        .collect()
}

/// The end of the item that starts at `from`: past its body, or its `;`.
fn item_end(code: &str, from: usize) -> (Option<usize>, usize) {
    let mut depth = 0;
    let mut body = None;
    for (at, c) in code[from..].char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '{' => {
                body = body.or(Some(from + at));
                depth += 1;
            }
            '}' => {
                depth -= 1;
                if depth <= 0 {
                    return (body, from + at + 1);
                }
            }
            ';' if depth == 0 => return (None, from + at + 1),
            _ => {}
        }
    }
    (body, code.len())
}

struct Function {
    name: String,
    /// Its attributes and visibility, comments blanked.
    head: String,
    body: std::ops::Range<usize>,
}

fn functions(text: &str, code: &str) -> Vec<Function> {
    places(code, "fn")
        .into_iter()
        .filter_map(|at| {
            let (body, end) = item_end(code, at);
            let head = code[..at].rfind(['{', '}', ';']).map_or(0, |p| p + 1);
            let name = code[at + 2..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect::<String>();
            (!name.is_empty()).then_some(Function {
                name,
                head: text[head..at].to_string(),
                body: body?..end,
            })
        })
        .collect()
}

fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The argument of the call that `after` its path starts; empty when none.
fn argument(after: &str) -> &str {
    let rest = after.trim_start();
    if !rest.starts_with('(') {
        return "";
    }
    let mut depth = 0;
    for (i, c) in rest.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return rest[1..i].trim();
        }
    }
    ""
}

/// True when `arg` is the throwaway service that `before` (whitespace taken
/// out) made: the shared guard's, or a name bound to a new one.
fn fresh(arg: &str, before: &str) -> bool {
    if let Some(guard) = arg.strip_suffix(".service()") {
        return before.contains(&format!(
            "letSome({guard})=real_keychain::throwaway()else{{"
        ));
    }
    arg.strip_prefix('&').is_some_and(|name| {
        before.contains(&format!(
            "let{name}=format!(\"agentic-manager-test-{{}}\",uuid::Uuid::new_v4());"
        ))
    })
}

/// True when one of the [`GUARDS`] stands in the code of `text` (`code` is
/// its view without literals), with a `return` after it.
fn guarded(text: &str, code: &str) -> bool {
    let (text, code) = (squash(text), squash(code));
    GUARDS.iter().any(|guard| {
        let bare = squash(&views(guard).1);
        text.contains(guard)
            && code
                .find(&bare)
                .is_some_and(|p| code[p..].contains("return"))
    })
}

/// What breaks the rule in the test code `src` (all of it when `all`, else
/// its `cfg(test)` items): one line for each use.
fn findings(name: &str, src: &str, all: bool) -> Vec<String> {
    let (text, code) = views(src);
    let mut ranges = Vec::new();
    for (at, _) in code.match_indices("#[cfg(") {
        let item = at + code[at..].find(")]").map_or(0, |p| p + 2);
        let attribute = squash(&text[at..item]);
        let helper = "feature=\"test-support\"";
        if (!places(&code[at..item], "test").is_empty() && !attribute.contains("not(test"))
            || (attribute.contains(helper) && !attribute.contains(&format!("not({helper}")))
        {
            ranges.push(at..item_end(&code, item).1);
        }
    }
    let covered = |at: usize| all || ranges.iter().any(|r| r.contains(&at));
    let functions = functions(&text, &code);
    let mut out: Vec<(usize, String)> = Vec::new();

    let mut imports = Vec::new();
    for at in places(&code, "use") {
        let end = code[at..].find(';').map_or(code.len(), |p| at + p);
        imports.push(at..end);
        let line = &code[at + 3..end];
        let flat = squash(line);
        // The crate or the store renamed, the crate globbed, or the call
        // imported by name.
        let hides = |krate: &str, call: &str| {
            line.trim_start().starts_with(&format!("{krate} as "))
                || flat.starts_with(&format!("{krate}::*"))
                || flat.starts_with(&format!("{krate}::{{*"))
                || flat.starts_with(&format!("{krate}::{{selfas"))
                || (flat.starts_with(&format!("{krate}::"))
                    && (!places(line, call).is_empty() || line.contains("KeychainStore as ")))
        };
        if covered(at) && (hides("am_secrets", "self_test") || hides("am_app", "keychain")) {
            out.push((at, "an import that hides a use of the real store".into()));
        }
    }
    for krate in ["apple_native_keyring_store", "keyring_core"] {
        for at in places(&code, krate).into_iter().filter(|at| covered(*at)) {
            out.push((at, format!("{krate} is used outside am-secrets")));
        }
    }

    let mut words = vec!["KeychainStore", "am_secrets::self_test", "am_app::keychain"];
    if name.starts_with("crates/am-secrets/src/") {
        words.push("self_test");
    }
    if name.starts_with("crates/am-app/src/") {
        words.push("keychain");
    }
    let mut uses = Vec::new();
    for word in words {
        uses.extend(
            places(&code, word)
                .into_iter()
                // `keychain` is also a plain word: there, only its call.
                .filter(|at| word != "keychain" || code[at + word.len()..].starts_with('('))
                .map(|at| (at, word)),
        );
    }
    uses.retain(|(at, _)| !imports.iter().any(|i| i.contains(at)));
    uses.sort_unstable();
    for (at, word) in uses.into_iter().filter(|(at, _)| covered(*at)) {
        // The innermost function around it.
        let Some(f) = functions
            .iter()
            .filter(|f| f.body.contains(&at))
            .max_by_key(|f| f.body.start)
        else {
            out.push((at, "the real store is used outside a function".into()));
            continue;
        };
        if squash(&f.head).contains("#[cfg(not(target_os=\"macos\"))]") {
            continue;
        }
        // Only `with_service` and `self_test` take a service.
        let after = &code[at + word.len()..];
        let call = match word {
            "KeychainStore" => after.strip_prefix("::with_service"),
            "am_secrets::self_test" | "self_test" => Some(after),
            _ => None,
        };
        let before = f.body.start..at;
        let mut wrong = Vec::new();
        if !guarded(&text[before.clone()], &code[before.clone()]) {
            wrong.push("no CI=true guard before the real store");
        }
        if !call.is_some_and(|c| fresh(argument(c), &squash(&text[before]))) {
            wrong.push("a fixed service");
        }
        if !wrong.is_empty() {
            out.push((at, format!("{}: {}", f.name, wrong.join(", "))));
        }
    }
    out.sort();
    out.into_iter()
        .map(|(at, what)| {
            let line = code[..at].matches('\n').count() + 1;
            format!("{name}:{line}: {what}")
        })
        .collect()
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Every `.rs` file under `dir`.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            if entry.file_name() != "target" {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// (path, text, whether all of it is test code) of every Rust file.
fn sources() -> Vec<(String, String, bool)> {
    let root = root();
    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files);
    rust_files(&root.join("xtask"), &mut files);
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let name = path
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let all = ["/tests/", "/benches/", "/examples/"]
                .iter()
                .any(|d| name.contains(d))
                || name.ends_with("tests.rs");
            let src = std::fs::read_to_string(&path).unwrap();
            (name, src, all)
        })
        .collect()
}

/// The rule, over the repo's own test code.
#[test]
fn every_real_keychain_test_is_ci_only_on_a_throwaway_service() {
    let found: Vec<String> = sources()
        .iter()
        .filter(|(name, _, _)| name != EXCEPTION)
        .flat_map(|(name, src, all)| findings(name, src, *all))
        .collect();
    assert!(
        found.is_empty(),
        "these tests would use the login Keychain in the commit gate; start each with \
         `let Some(real) = real_keychain::throwaway() else {{ return }};`:\n{}",
        found.join("\n")
    );
}

/// The exception is still one: it uses the real store, behind `AM_LIVE`.
#[test]
fn the_live_runs_are_the_one_exception() {
    let src = std::fs::read_to_string(root().join(EXCEPTION)).unwrap();
    assert!(!findings(EXCEPTION, &src, true).is_empty());
    assert!(src.contains("std::env::var(\"AM_LIVE\").map(|v| v == \"1\")"));
}

/// The scan sees each way to break the rule, and passes what keeps it.
#[test]
fn the_scan_finds_each_way_to_reach_the_login_keychain() {
    let guard = "let Some(real) = real_keychain::throwaway() else { return };";
    let service = "let id = format!(\"agentic-manager-test-{}\", uuid::Uuid::new_v4());";
    let bad = [
        "let s = KeychainStore::new();".to_string(),
        "let s = am_secrets::KeychainStore::default();".into(),
        "let s = am_app::keychain();".into(),
        "am_secrets::self_test(SERVICE);".into(),
        // The guard after the use, in a comment, or in a string.
        format!("let s = KeychainStore::with_service(&id); {guard}"),
        format!("// {guard}\n let s = KeychainStore::with_service(&id);"),
        format!("let m = \"{guard}\"; let s = KeychainStore::with_service(&id);"),
        // Built without a path call.
        "let s: KeychainStore = Default::default();".into(),
        "let s = <KeychainStore>::default();".into(),
        // Guarded, but on a fixed service.
        format!("{guard} let id = \"agentic-manager\"; am_secrets::self_test(id);"),
        format!("{guard} let id = \"agentic-manager\"; KeychainStore::with_service(&id);"),
        format!("{guard} let id = uuid::Uuid::new_v4(); am_secrets::self_test(SERVICE);"),
        format!("{guard} let s = KeychainStore::new();"),
        format!("{guard} let s = am_app::keychain();"),
        format!("{guard} am_secrets::self_test();"),
        format!("{guard} am_secrets::self_test(am_secrets::SERVICE);"),
        format!("{guard} let s = KeychainStore::with_service(\"agentic-manager-test\");"),
        // Another test of `CI`.
        format!(
            "if std::env::var(\"CI\").is_err() {{ return; }} {service} \
             let s = KeychainStore::with_service(&id);"
        ),
    ];
    for body in &bad {
        let src = format!("#[test]\nfn t() {{ {body} }}\n");
        assert_eq!(findings("x.rs", &src, true).len(), 1, "{body}");
        let unit = format!("#[cfg(test)]\nmod tests {{ {src} }}\n");
        assert_eq!(findings("x.rs", &unit, false).len(), 1, "{body}");
        assert!(findings("x.rs", &src, false).is_empty(), "shipped: {body}");
    }
    for outside in [
        "use am_secrets::self_test;",
        "use am_secrets::{KeychainStore as K};",
        "use am_secrets::*;",
        "use am_app::keychain;",
        "use am_app::{cli, keychain};",
        "use am_app as app;",
        "use am_app::{self as app};",
        "use keyring_core::Entry;",
        "static S: X = X(KeychainStore::new);",
        "type K = KeychainStore;",
    ] {
        assert_eq!(findings("x.rs", outside, true).len(), 1, "{outside}");
    }
    // Inside the two crates the calls go by their bare names; other
    // spellings of `cfg(test)`.
    for (name, body) in [
        ("crates/am-app/src/x.rs", "let s = crate::keychain();"),
        ("crates/am-secrets/src/x.rs", "self_test(SERVICE);"),
    ] {
        for cfg in [
            "test",
            "all(target_os = \"macos\", test)",
            "any(test, feature = \"x\")",
            "feature = \"test-support\"",
        ] {
            let src = format!("#[cfg({cfg})]\nmod tests {{ fn t() {{ {body} }} }}\n");
            assert_eq!(findings(name, &src, false).len(), 1, "{src}");
        }
        for cfg in ["not(test)", "not(feature = \"test-support\")"] {
            let shipped = format!("#[cfg({cfg})]\nfn t() {{ {body} }}\n");
            assert!(findings(name, &shipped, false).is_empty(), "{shipped}");
        }
    }

    for good in [
        format!("fn t() {{ {guard} am_secrets::self_test(real.service()); }}"),
        format!(
            "fn t() {{ if std::env::var(\"CI\").as_deref() != Ok(\"true\") {{ return; }} \
             {service} let s = KeychainStore::with_service(&id); }}"
        ),
        "#[cfg(not(target_os = \"macos\"))]\n#[test]\nfn t() { KeychainStore::new(); }".into(),
        "fn t<'a>(q: &'a str) { let c = '\"'; } // KeychainStore::new()".into(),
        "fn t() { let s = r#\"KeychainStore::new()\"#; }".into(),
        "use am_secrets::{KeychainStore, SERVICE, SecretStore as _};".into(),
        "use am_app::runtime::{self as rt, Places as P, *};".into(),
        "fn t() { am_app::extract::self_test(&a, &b); }".into(),
    ] {
        assert_eq!(
            findings("x.rs", &good, true),
            Vec::<String>::new(),
            "{good}"
        );
    }
}
