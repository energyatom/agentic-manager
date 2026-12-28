//! Story 4.6 (AD-30, AD-13), its own binary since the owner's 2026-12-13
//! decision: the real `agentic` binary starts the extract child
//! `agentic-extract`, found only beside itself.
//! `am_app::extract::command_for` starts it as `agentic __exec-clean
//! <dir>/agentic-extract __extract` (descriptors 0 to 2 only), and the
//! `Extractor` reads a file in a linked folder through it. A request it
//! cannot read is answered with a refusal line, not a crash. A missing,
//! linked or non-executable child is refused before anything starts, and
//! `agentic` itself has no extract mode any more.
#![forbid(unsafe_code)]
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use am_domain::{Access, GrantRoot, UntrustedContent};
use am_extract::{ExtractCaps, ExtractKind, Extraction, Extractor};

fn agentic() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_agentic"))
}

fn agentic_extract() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_agentic-extract"))
}

#[tokio::test]
async fn the_agentic_binary_extracts_through_exec_clean() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), b"caf\xe9").unwrap();
    let root = GrantRoot::new("work", dir.path().canonicalize().unwrap(), Access::Read);
    let command = am_app::extract::command_for(&agentic()).unwrap();
    let real = agentic().canonicalize().unwrap();
    assert_eq!(command.program, real);
    assert_eq!(command.args[0], "__exec-clean");
    assert_eq!(
        PathBuf::from(&command.args[1]),
        real.parent().unwrap().join("agentic-extract")
    );
    assert_eq!(
        PathBuf::from(&command.args[1]),
        agentic_extract().canonicalize().unwrap(),
        "the child is the agentic-extract binary cargo built beside agentic"
    );
    assert_eq!(command.args[2], "__extract");
    assert_eq!(command.args.len(), 3);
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
    let mut child = Command::new(agentic_extract())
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

/// `agentic-extract` runs only as `agentic-extract __extract`: a bare
/// start, another word or an extra argument exits 2 without reading stdin
/// or answering.
#[test]
fn the_child_refuses_any_other_command_line() {
    for args in [
        vec![],
        vec!["serve"],
        vec!["__extract", "extra"],
        vec!["--version"],
    ] {
        let mut child = Command::new(agentic_extract())
            .args(&args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Written but never read: a refusal exits without reading stdin.
        let _ = child.stdin.take().unwrap().write_all(b"not a header\n");
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}: no answer");
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(err.contains("started by agentic only"), "{args:?}: {err}");
    }
}

/// `agentic` itself no longer has an `__extract` mode: the extract child is
/// only the separate binary.
#[test]
fn agentic_has_no_extract_mode() {
    let mut child = Command::new(agentic())
        .arg("__extract")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(b"not a header\n");
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("usage: agentic"), "{stderr}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains("\"refused\""),
        "no extract answer: {stdout}"
    );
}

/// A folder holding a copy of `agentic` and, maybe, something called
/// `agentic-extract`.
fn install(child: Option<&dyn Fn(&Path)>) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("agentic");
    std::fs::write(&exe, b"#!/bin/sh\nexit 0\n").unwrap();
    set_mode(&exe, 0o755);
    if let Some(make) = child {
        make(&dir.path().join("agentic-extract"));
    }
    (dir, exe)
}

fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Fail closed: a missing child, a link, a folder, a file that cannot be
/// run or that others can change, and a relative `agentic` path are
/// refused in words naming the path; nothing is started.
#[test]
fn a_missing_or_wrong_child_is_refused_in_words() {
    let (_d, exe) = install(None);
    let err = am_app::extract::command_for(&exe).unwrap_err();
    assert!(
        err.contains("agentic-extract") && err.contains("is missing"),
        "{err}"
    );
    assert!(err.contains("text extraction is off"), "{err}");

    let (_d, exe) = install(Some(&|p: &Path| {
        std::os::unix::fs::symlink(agentic_extract(), p).unwrap();
    }));
    let err = am_app::extract::command_for(&exe).unwrap_err();
    assert!(err.contains("is a link"), "{err}");

    let (_d, exe) = install(Some(&|p: &Path| std::fs::create_dir(p).unwrap()));
    let err = am_app::extract::command_for(&exe).unwrap_err();
    assert!(err.contains("is not a file"), "{err}");

    let (_d, exe) = install(Some(&|p: &Path| {
        std::fs::write(p, b"#!/bin/sh\n").unwrap();
        set_mode(p, 0o644);
    }));
    let err = am_app::extract::command_for(&exe).unwrap_err();
    assert!(err.contains("is not executable"), "{err}");

    let (_d, exe) = install(Some(&|p: &Path| {
        std::fs::write(p, b"#!/bin/sh\n").unwrap();
        set_mode(p, 0o775);
    }));
    let err = am_app::extract::command_for(&exe).unwrap_err();
    assert!(err.contains("can be changed by other users"), "{err}");

    let err = am_app::extract::command_for(Path::new("agentic")).unwrap_err();
    assert!(err.contains("is not absolute"), "{err}");

    let err = am_app::extract::command_for(Path::new("/nonexistent/agentic")).unwrap_err();
    assert!(
        err.contains("cannot find the running agentic binary"),
        "{err}"
    );
}

/// The child is looked up beside the real `agentic` file, never beside a
/// link to it: a link to `agentic` in another folder that holds its own
/// `agentic-extract` does not make that one the child. The command names
/// the child by absolute path, so nothing looks it up through PATH.
#[test]
fn the_child_is_found_beside_the_real_binary_only() {
    let (real_dir, exe) = install(Some(&|p: &Path| {
        std::fs::write(p, b"#!/bin/sh\n").unwrap();
        set_mode(p, 0o755);
    }));
    let other = tempfile::tempdir().unwrap();
    let link = other.path().join("agentic");
    std::os::unix::fs::symlink(&exe, &link).unwrap();
    let decoy = other.path().join("agentic-extract");
    std::fs::write(&decoy, b"#!/bin/sh\n").unwrap();
    set_mode(&decoy, 0o755);
    let command = am_app::extract::command_for(&link).unwrap();
    let real = real_dir.path().canonicalize().unwrap();
    assert_eq!(command.program, real.join("agentic"));
    assert_eq!(
        PathBuf::from(&command.args[1]),
        real.join("agentic-extract")
    );
    assert!(PathBuf::from(&command.args[1]).is_absolute());
}

/// DR-345 (AD-30): the real `agentic-extract` runs under the hard heap
/// limit. A page that shows one string of 60 MiB (RunLength, about 1 MB in
/// the file) passes pdf_oxide 0.3.82's decompression limit, but the records
/// the reader keeps for its characters do not fit: refused at the heap
/// limit, with the memory watchdog far above it, in words.
#[tokio::test]
async fn the_agentic_child_refuses_a_bomb_at_its_heap_limit() {
    let mut data = Vec::new();
    for literal in [b"BT /Fa 1 Tf 72 720 Td (".as_slice(), b") Tj ET"] {
        data.push(literal.len() as u8 - 1);
        data.extend_from_slice(literal);
        if data.len() < 100 {
            for _ in 0..60 * 8192 {
                data.extend_from_slice(&[129, b'a']);
            }
        }
    }
    data.push(128);
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    let mut stream = format!(
        "<< /Length {} /Filter /RunLengthDecode >>\nstream\n",
        data.len()
    )
    .into_bytes();
    stream.extend_from_slice(&data);
    stream.extend_from_slice(b"\nendstream");
    let objs: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> /Contents 4 0 R >>".to_vec(),
        stream,
    ];
    for (i, body) in objs.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offsets {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("bomb.pdf"), &pdf).unwrap();
    let root = GrantRoot::new("work", dir.path().canonicalize().unwrap(), Access::Read);
    let ex = Extractor::new(
        am_app::extract::command_for(&agentic()).unwrap(),
        ExtractCaps {
            max_child_memory: 2 << 30,
            ..ExtractCaps::default()
        },
    );
    let err = ex
        .extract_file(&root, "bomb.pdf", ExtractKind::PdfText)
        .await
        .unwrap_err();
    assert!(
        matches!(err, am_extract::Refusal::MemoryLimit { cap } if cap == 512 << 20),
        "{err:?}"
    );
    assert!(err.to_string().contains("file was refused"), "{err}");
}

/// DR-350: the parent kills the child's process group before it reaps the
/// child, also after a good answer. The real child has written its answer
/// and is exiting when its output closes, so the kill must not turn a
/// success into a refusal: 50 parses in a row all succeed.
#[tokio::test]
async fn parses_still_succeed_with_the_group_killed_before_the_reap() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), b"plain words").unwrap();
    let root = GrantRoot::new("work", dir.path().canonicalize().unwrap(), Access::Read);
    let ex = Extractor::new(
        am_app::extract::command_for(&agentic()).unwrap(),
        ExtractCaps::default(),
    );
    for i in 0..50 {
        match ex.extract_file(&root, "a.txt", ExtractKind::Text).await {
            Ok(Extraction::Text(_)) => {}
            other => panic!("parse {i}: {other:?}"),
        }
    }
}

/// PR 184 final review (finding 2): behind the real launcher
/// (`agentic __exec-clean`), a missing or unrunnable helper is the
/// launcher's own failure (its exit 126 or 127, before the helper exists):
/// `NotStarted` with `launched: false`, so a load never counts it against
/// the file.
#[tokio::test]
async fn a_helper_the_launcher_cannot_start_is_not_launched() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), b"words").unwrap();
    let root = GrantRoot::new("work", dir.path().canonicalize().unwrap(), Access::Read);
    let unrunnable = dir.path().join("not-runnable");
    std::fs::write(&unrunnable, b"not a program").unwrap();
    for helper in [dir.path().join("no-such-helper"), unrunnable] {
        let command = am_extract::ChildCommand {
            program: agentic(),
            args: vec![
                "__exec-clean".into(),
                helper.into_os_string(),
                "__extract".into(),
            ],
        };
        let err = Extractor::new(command, ExtractCaps::default())
            .extract_file(&root, "a.txt", ExtractKind::Text)
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                am_extract::Refusal::NotStarted {
                    launched: false,
                    ..
                }
            ),
            "{err:?}"
        );
    }
}
