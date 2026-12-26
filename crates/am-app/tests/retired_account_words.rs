//! Story 5.5a, CLI_RETIRED: `agentic accounts add` and `remove` are gone, and
//! with story 5.5b so are `migrate` and every form of `change` but
//! `change <id> --new-key`. Typed, they are exit 2 with one sentence naming
//! the Account card in Models & Costs, repeating no word given (one may be a
//! key) and reading nothing. And no text the CLI or the API can print sends
//! a person to them: the shipped source holds none of the phrases outside a
//! comment. What is left (`change <id> --new-key`, `list`, `test`, `probe`,
//! `chips`) still does its work. The real binary, HOME in a temporary
//! folder. Written first.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A canary of no known key shape, so no redaction can hide an echo.
const CANARY: &str = "q7zretired-canary-w9kx";
const CARD: &str = "the Account card in Models & Costs";
const RETIRED: [&str; 3] = ["accounts add", "accounts remove", "accounts migrate"];
/// The one form of `change` that is left has this flag after its id.
const CHANGE: &str = "accounts change";
const NEW_KEY: &str = "--new-key";

/// The retired command that `text` names, if it does: one of [`RETIRED`], or
/// `accounts change` whose id is not followed by `--new-key`.
fn retired_in(text: &str) -> Option<&'static str> {
    if let Some(phrase) = RETIRED.iter().find(|p| text.contains(**p)) {
        return Some(phrase);
    }
    text.match_indices(CHANGE)
        .any(|(at, _)| {
            let after = &text[at + CHANGE.len()..];
            // `accounts change|list|…` in a usage line lists the verbs.
            let flag = after.split_whitespace().nth(1);
            !after.starts_with('|') && flag.is_none_or(|word| !word.starts_with(NEW_KEY))
        })
        .then_some(CHANGE)
}

#[test]
fn only_the_new_key_form_of_change_is_left() {
    for fine in [
        "run `agentic accounts change cloud --new-key`",
        "agentic accounts change <id> --new-key\n",
        "agentic accounts change {} --new-key, then",
        "agentic accounts change|list|test|probe|chips",
    ] {
        assert_eq!(retired_in(fine), None, "{fine}");
    }
    for gone in [
        "run `agentic accounts change cloud`",
        "agentic accounts change",
        "agentic accounts change <id> [--provider anthropic]",
        "agentic accounts change a --new-key, or accounts change a --no-key",
    ] {
        assert_eq!(retired_in(gone), Some(CHANGE), "{gone}");
    }
}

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
    if let Some(phrase) = retired_in(text) {
        panic!("{what} names `{phrase}`: {text}");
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
        &["accounts", "migrate"],
        &["accounts", "migrate", CANARY],
        &["accounts", "migrate", "--project"],
        &["accounts", "migrate", "--project", CANARY],
        &["accounts", "migrate", "--project", CANARY, "--dry-run"],
        &["accounts", "migrate", "--project", CANARY, "--rollback"],
        &["accounts", "migrate", "--project", ".", "--as", CANARY],
        &["accounts", "migrate", "--help"],
        &["accounts", "change"],
        &["accounts", "change", CANARY],
        &["accounts", "change", "co", "--provider", CANARY],
        &["accounts", "change", "co", "--provider", "openai"],
        &["accounts", "change", "co", "--base-url", CANARY],
        &["accounts", "change", "co", "--no-key"],
        &["accounts", "change", "co", "--key", CANARY],
        &["accounts", "change", "co", "--force"],
        &["accounts", "change", "co", "--force", CANARY],
        &["accounts", "change", "--help"],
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
    let here = home.path().display().to_string();
    for args in [
        &["add", "cloud"][..],
        &["remove", "cloud"],
        &["change", "cloud"],
        &["change", "cloud", "--provider", "openai"],
        &["migrate", "--project", &here],
        &["migrate", "--project", &here, "--dry-run"],
    ] {
        let (code, text) = agentic(home.path(), &[&["accounts"], args].concat());
        assert_eq!(code, Some(2), "{args:?}: {text}");
        assert!(text.contains(CARD), "{args:?}: {text}");
        assert!(!text.contains("accounts.yaml"), "{args:?}: {text}");
    }
    let left: Vec<_> = std::fs::read_dir(&data).unwrap().collect();
    assert_eq!(left.len(), 1, "nothing was made beside it");
}

/// The verbs that are left are not sent to the card as retired ones are:
/// each refuses in its own words here, where there is no Account, no project
/// and no terminal. `list` works with neither, but asks the real Keychain
/// for its names, so it runs in process only (`accounts_cli.rs`,
/// `accounts_orphans.rs`).
#[test]
fn the_verbs_that_are_left_still_answer() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        &["change", "cloud", NEW_KEY][..],
        &["test", "cloud"],
        &["probe", "cloud", "example-large"],
        &["chips"],
    ] {
        let (code, text) = agentic(home.path(), &[&["accounts"], args].concat());
        assert_ne!(code, Some(2), "{args:?} is a command: {text}");
        assert_not_named(&format!("{args:?}"), &text);
    }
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
        for flag in ["--dry-run", "--rollback", "--as ", "--no-key"] {
            assert!(!text.contains(flag), "{args:?} offers {flag}: {text}");
        }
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
            if let Some(phrase) = retired_in(line) {
                let name = file.strip_prefix(crates).unwrap().display();
                found.push(format!("{name} (about line {}): {phrase}", n + 1));
            }
        }
    }
    assert!(
        found.is_empty(),
        "shipped text names a retired verb:\n{}",
        found.join("\n")
    );
}
