//! Story 2.5, review round 1, I4 (AD-17; manager's triage, 2026-11-26):
//! the `agentic` binary's own lines are redacted too, not only the lines
//! of the `am_app::cli` commands. `main` prints some refusals itself:
//! `serve`'s (a project that cannot be opened names its path) and every
//! `fail()` line (here `spike c3`'s unknown time zone, which names the
//! zone it was given). Given a key-shaped canary where a path or a word
//! goes, each refusal shows `[redacted]`, and nothing the binary prints
//! holds the canary, whole or as a 16-character fragment.
//!
//! The real binary (`CARGO_BIN_EXE_agentic`) runs with HOME and
//! XDG_DATA_HOME in a temporary folder; nothing opens a port, a browser or
//! the Keychain (each command stops at its refusal). A fresh process has
//! registered nothing, so the canary is key-shaped: its shape alone
//! redacts it. Canaries only. Written first (tester, 2026-11-26): red
//! because `main`'s `eprintln!` and `fail()` lines are written raw.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output, Stdio};

/// Key-shaped, test-only.
const SHAPED: &str = "sk-ant-api03-c25mainA-0123456789abcdefABCDEF";

fn agentic(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agentic"))
        .args(args)
        .env("HOME", dir.join("home"))
        .env("XDG_DATA_HOME", dir.join("xdg"))
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn printed(out: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// No piece of 16 characters of `SHAPED`, nor `SHAPED` whole, is in `text`.
fn free_of_the_canary(what: &str, text: &str) {
    let chars: Vec<char> = SHAPED.chars().collect();
    for piece in chars
        .windows(16)
        .map(|w| w.iter().collect::<String>())
        .chain(std::iter::once(SHAPED.to_string()))
    {
        assert!(
            !text.contains(&piece),
            "{what}: a piece of the canary: {text}"
        );
    }
}

/// `agentic serve --project <a folder named with the canary>` that does
/// not exist: refused (exit 1), the refusal names the folder with the
/// canary `[redacted]`.
#[test]
fn serve_names_a_project_path_holding_a_key_only_redacted() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("home")).unwrap();
    let project = dir.path().join(SHAPED).join("project");
    let out = agentic(
        dir.path(),
        &[
            "serve",
            "--project",
            project.to_str().unwrap(),
            "--no-browser",
        ],
    );
    let text = printed(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("cannot open the project"), "{text}");
    assert!(text.contains("[redacted]"), "{text}");
    free_of_the_canary("serve's refusal", &text);
}

/// A `fail()` line of `main`: `agentic spike c3 --tz <the canary>` stops
/// at the unknown time zone (exit 1) and names it `[redacted]`.
#[test]
fn a_fail_line_of_main_names_a_key_only_redacted() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("home")).unwrap();
    let db = dir.path().join("c3.db");
    let out = agentic(
        dir.path(),
        &[
            "spike",
            "c3",
            "--db",
            db.to_str().unwrap(),
            "--cron",
            "*/5 * * * *",
            "--tz",
            SHAPED,
        ],
    );
    let text = printed(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("time zone"), "{text}");
    assert!(text.contains("[redacted]"), "{text}");
    free_of_the_canary("main's fail() line", &text);
}
