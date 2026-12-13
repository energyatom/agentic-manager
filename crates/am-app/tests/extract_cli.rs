//! Story 4.6 (AD-30, AD-13): the real `agentic` binary runs the extract
//! child. `am_app::extract::command_for` starts it as `agentic __exec-clean
//! <agentic> __extract` (descriptors 0 to 2 only), and the `Extractor`
//! reads a file in a linked folder through it. A request it cannot read is
//! answered with a refusal line, not a crash.
#![forbid(unsafe_code)]
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use am_domain::{Access, GrantRoot, UntrustedContent};
use am_extract::{ExtractCaps, ExtractKind, Extraction, Extractor};

fn agentic() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_agentic"))
}

#[tokio::test]
async fn the_agentic_binary_extracts_through_exec_clean() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), b"caf\xe9").unwrap();
    let root = GrantRoot::new("work", dir.path().canonicalize().unwrap(), Access::Read);
    let command = am_app::extract::command_for(agentic());
    assert_eq!(command.args[0], "__exec-clean");
    assert_eq!(command.args[2], "__extract");
    let ex = Extractor::new(command, ExtractCaps::default());
    match ex
        .extract_file(&root, "a.txt", ExtractKind::Text)
        .await
        .unwrap()
    {
        Extraction::Text(part) => {
            assert!(matches!(part.content(), UntrustedContent::Text(t) if t == "café"));
            assert!(part.label().starts_with("file:work/a.txt@"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_request_it_cannot_read_is_answered_with_a_refusal() {
    let mut child = Command::new(agentic())
        .arg("__extract")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"not a header\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let line = String::from_utf8(out.stdout).unwrap();
    assert!(line.starts_with("{\"refused\":"), "{line}");
    assert_eq!(line.matches('\n').count(), 1, "one answer line");
    assert!(out.stderr.is_empty(), "nothing on stderr");
}
