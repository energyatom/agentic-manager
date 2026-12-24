//! Story 4.49 (owner, 2026-12-22; same class as DR-421): a mistyped option
//! may carry a key (`--newkey=<key>`), so no usage error of `agentic`
//! repeats a word it does not know. It names an option only when that is a
//! known option of the command. The canary has no known key shape and is
//! registered nowhere, so redaction cannot hide an echo. The real binary,
//! with HOME in a temporary folder; every command stops at its usage error,
//! before it opens anything. Written first.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Stdio};

const CANARY: &str = "q7zplain-canary-w9kx";

/// Every command that reads options, up to where a mistyped one would go.
const COMMANDS: [&[&str]; 30] = [
    &["accounts", "add", "co", "--provider", "anthropic"],
    &["accounts", "change", "co"],
    &["accounts", "remove", "co"],
    &["accounts", "test", "co"],
    &["accounts", "list"],
    &["accounts", "probe", "co", "m"],
    &["accounts", "chips"],
    &["accounts", "migrate", "--project", "p"],
    &["run", "w"],
    &["resume"],
    &["status"],
    &["stop"],
    &["stop", "--release"],
    &["gate"],
    &["lineage", "x"],
    &["schedules", "list"],
    &["schedules", "pause", "x"],
    &["schedules", "resume", "x"],
    &["sources", "load", "x"],
    &["service", "status"],
    &["open"],
    &["export", "t", "--out", "o"],
    &["import", "f"],
    &["audit", "export", "p"],
    &["audit", "verify", "p"],
    &["validate"],
    &["doctor"],
    &["golden-local"],
    &["smoke-local"],
    &["spike"],
];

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

fn never_repeated(home: &Path, args: &[&str]) -> String {
    let (code, text) = agentic(home, args);
    assert_eq!(code, Some(2), "{args:?}: {text}");
    assert!(!text.contains(CANARY), "{args:?}: {text}");
    text
}

#[test]
fn an_unknown_option_is_never_repeated_by_any_command() {
    let dir = tempfile::tempdir().unwrap();
    for command in COMMANDS {
        for typed in [
            vec![format!("--newkey={CANARY}")],
            vec!["--newkey".to_string(), CANARY.to_string()],
            vec![format!("-k={CANARY}")],
            vec![format!("-{CANARY}")],
            vec![format!("--{CANARY}")],
        ] {
            let mut args = command.to_vec();
            args.extend(typed.iter().map(String::as_str));
            let text = never_repeated(dir.path(), &args);
            assert!(!text.contains("newkey"), "{args:?}: {text}");
            // Story 5.5a: `add` and `remove` left the command line; whatever
            // follows them, the answer is the card.
            if matches!(command[1..], ["add" | "remove", ..]) {
                assert!(
                    text.contains("the Account card in Models & Costs"),
                    "{args:?}: {text}"
                );
            }
        }
    }
}

/// `--known=<value>`: the known option is named, its value is not.
#[test]
fn a_known_option_written_with_an_equals_sign_is_named_without_its_value() {
    let dir = tempfile::tempdir().unwrap();
    for (command, option) in [
        (&["accounts", "test", "co"][..], "--model"),
        (&["accounts", "change", "co"], "--base-url"),
        (&["accounts", "change", "co"], "--provider"),
        (&["accounts", "migrate"], "--project"),
        (&["run", "w"], "--project"),
        (&["export", "t"], "--out"),
        (&["audit", "export", "p"], "--out"),
        (&["open"], "--item"),
        (&["lineage", "x"], "--project"),
    ] {
        let typed = format!("{option}={CANARY}");
        let mut args = command.to_vec();
        args.push(&typed);
        let text = never_repeated(dir.path(), &args);
        assert!(
            text.contains(&format!(
                "agentic: {option} takes its value as the next word"
            )),
            "{args:?}: {text}"
        );
    }
}

/// A word where a command's own word belongs.
#[test]
fn an_unknown_subcommand_or_a_stray_word_is_never_repeated() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        &[CANARY][..],
        &["accounts", CANARY],
        &["accounts", "migrate", "--project", "p", CANARY],
        &["accounts", "list", CANARY],
        &["accounts", "test", "co", CANARY],
        &["audit", CANARY],
        &["schedules", CANARY],
        &["sources", CANARY],
        &["service", CANARY],
        &["open", CANARY],
        &["open", "--item", CANARY],
        &["status", CANARY],
        &["resume", CANARY],
        &["stop", CANARY],
        &["doctor", CANARY],
        &["spike", CANARY],
        &["lineage", "x", "--format", CANARY],
    ] {
        never_repeated(dir.path(), args);
    }
}
