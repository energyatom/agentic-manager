//! Story 5.5a, CLI_RETIRED: `agentic accounts add` and `remove` are gone.
//! Typed, they are exit 2 with one sentence naming the Account card in
//! Models & Costs, repeating no word given (one may be a key) and reading
//! nothing. And no text the CLI or the API can print sends a person to
//! them: the shipped source holds neither phrase outside a comment. The
//! real binary, HOME in a temporary folder. Written first.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A canary of no known key shape, so no redaction can hide an echo.
const CANARY: &str = "q7zretired-canary-w9kx";
const CARD: &str = "the Account card in Models & Costs";
const RETIRED: [&str; 2] = ["accounts add", "accounts remove"];

fn agentic(home: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_agentic"))
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("xdg"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = [out.stdout, out.stderr].concat();
    (
        out.status.code(),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

fn assert_not_named(what: &str, text: &str) {
    for phrase in RETIRED {
        assert!(!text.contains(phrase), "{what} names `{phrase}`: {text}");
    }
}

/// Whatever follows them, well formed or not.
#[test]
fn the_retired_verbs_name_the_card_and_repeat_nothing() {
    for args in [
        &["accounts", "add"][..],
        &["accounts", "add", CANARY],
        &["accounts", "add", CANARY, "--provider", "anthropic"],
        &["accounts", "add", "co", "--provider", CANARY],
        &["accounts", "add", "co", "--key", CANARY],
        &["accounts", "add", "--help"],
        &["accounts", "remove"],
        &["accounts", "remove", CANARY],
        &["accounts", "remove", CANARY, "--keep-key"],
        &["accounts", "remove", CANARY, "--force"],
    ] {
        let home = tempfile::tempdir().unwrap();
        let (code, text) = agentic(home.path(), args);
        assert_eq!(code, Some(2), "{args:?}: {text}");
        assert!(text.contains(CARD), "{args:?}: {text}");
        assert!(!text.contains(CANARY), "{args:?}: {text}");
        assert_not_named(&format!("{args:?}"), &text);
        assert!(
            std::fs::read_dir(home.path()).unwrap().next().is_none(),
            "{args:?}: nothing was opened or made"
        );
    }
}

/// An Accounts file that every other verb refuses is not even looked at.
#[test]
fn the_retired_verbs_read_nothing() {
    let home = tempfile::tempdir().unwrap();
    let data = home
        .path()
        .join("Library/Application Support/agentic-manager");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
        data.join("accounts.yaml"),
        "accounts: [not\n yaml: at all\n",
    )
    .unwrap();
    for verb in ["add", "remove"] {
        let (code, text) = agentic(home.path(), &["accounts", verb, "cloud"]);
        assert_eq!(code, Some(2), "{verb}: {text}");
        assert!(text.contains(CARD), "{verb}: {text}");
        assert!(!text.contains("accounts.yaml"), "{verb}: {text}");
    }
    let left: Vec<_> = std::fs::read_dir(&data).unwrap().collect();
    assert_eq!(left.len(), 1, "nothing was made beside it");
}

/// The usage texts list the verbs that are left.
#[test]
fn no_usage_text_offers_the_retired_verbs() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        &["accounts"][..],
        &["accounts", "nothing-like-this"],
        &["accounts", "list", "stray"],
        &["accounts", "test"],
        &["nothing-like-this"],
        &[],
    ] {
        let (_, text) = agentic(home.path(), args);
        assert_not_named(&format!("{args:?}"), &text);
        assert!(
            !text.contains("accounts <add") && !text.contains("add|remove"),
            "{args:?}: {text}"
        );
    }
}

fn sources(dir: &Path, into: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        if path.is_dir() {
            sources(&path, into);
        } else if path.extension().is_some_and(|x| x == "rs") {
            into.push(path);
        }
    }
}

/// The shipped part of a source file: comments out, and nothing after a
/// unit-test module starts.
fn shipped(text: &str) -> String {
    text.split("#[cfg(test)]\nmod ")
        .next()
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every string the CLI or the API can print is in some `crates/*/src`: none
/// holds a retired phrase, in one piece or cut over two lines by a `\`.
#[test]
fn no_shipped_text_sends_a_person_to_a_retired_verb() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for e in std::fs::read_dir(crates).unwrap() {
        let src = e.unwrap().path().join("src");
        if src.is_dir() {
            sources(&src, &mut files);
        }
    }
    assert!(files.len() > 50, "the scan found the sources");
    let mut found = Vec::new();
    for file in &files {
        let text = shipped(&std::fs::read_to_string(file).unwrap());
        // A string continued with `\` skips the next line's indentation.
        let joined: String = text
            .split("\\\n")
            .map(str::trim_start)
            .collect::<Vec<_>>()
            .join("");
        for (n, line) in joined.lines().enumerate() {
            if RETIRED.iter().any(|p| line.contains(p)) {
                let name = file.strip_prefix(crates).unwrap().display();
                found.push(format!("{name} (about line {})", n + 1));
            }
        }
    }
    assert!(
        found.is_empty(),
        "shipped text names a retired verb:\n{}",
        found.join("\n")
    );
}
