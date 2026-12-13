//! RULE-14 trust test, confined paths (story 4.6, AD-30): every path a
//! parser takes is a `WorkspacePath` in a linked folder. A `../` path, an
//! absolute path and a symlink inside the folder that points at a file
//! outside it are each refused in words before anything is read: no child
//! is started (a stand-in child that would leave a marker leaves none) and
//! the folder tools (`am_tools::FolderAccess::read_file`) refuse the same
//! three. A file inside, and a symlink that stays inside, extract.
#![forbid(unsafe_code)]

#[path = "support/extract.rs"]
mod extract;

use am_domain::{Actor, UntrustedContent};
use am_extract::{ExtractKind, Extraction, Extractor, Refusal};
use extract::{Linked, caps, extractor, shell};

/// A stand-in child that only leaves a marker file: if it ever runs, the
/// marker exists.
fn marker_child(linked: &Linked) -> (Extractor, std::path::PathBuf) {
    let marker = linked.dir.path().join("child-started");
    let cmd = shell(&format!("touch '{}'", marker.display()));
    (Extractor::new(cmd, caps()), marker)
}

fn text_of(e: Extraction) -> String {
    match e {
        Extraction::Text(part) => match part.content() {
            UntrustedContent::Text(t) => t.clone(),
            other => panic!("not text: {other:?}"),
        },
        other => panic!("not text: {other:?}"),
    }
}

#[tokio::test]
async fn a_parent_traversal_is_refused_before_anything_runs() {
    let linked = Linked::new();
    std::fs::write(linked.outside().join("secret.txt"), b"outside canary").unwrap();
    let (ex, marker) = marker_child(&linked);
    for rel in ["../outside/secret.txt", "a/../../outside/secret.txt"] {
        let err = ex
            .extract_file(&linked.root, rel, ExtractKind::Text)
            .await
            .unwrap_err();
        assert!(matches!(err, Refusal::Path(_)), "{rel}: {err:?}");
        assert!(err.to_string().contains(".."), "{err}");
    }
    assert!(!marker.exists(), "no child may start for a refused path");
}

#[tokio::test]
async fn an_absolute_path_is_refused_before_anything_runs() {
    let linked = Linked::new();
    let outside = linked.outside().join("secret.txt");
    std::fs::write(&outside, b"outside canary").unwrap();
    let (ex, marker) = marker_child(&linked);
    for rel in [outside.display().to_string(), "/etc/passwd".to_string()] {
        let err = ex
            .extract_file(&linked.root, &rel, ExtractKind::Text)
            .await
            .unwrap_err();
        assert!(matches!(err, Refusal::Path(_)), "{rel}: {err:?}");
        assert!(err.to_string().contains("absolute"), "{err}");
    }
    assert!(!marker.exists());
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_to_a_file_outside_is_refused_before_anything_runs() {
    let linked = Linked::new();
    let secret = linked.outside().join("secret.txt");
    std::fs::write(&secret, b"outside canary").unwrap();
    std::os::unix::fs::symlink(&secret, linked.inside().join("innocent.txt")).unwrap();
    // A link to a folder outside, then a file below it.
    std::os::unix::fs::symlink(linked.outside(), linked.inside().join("door")).unwrap();
    let (ex, marker) = marker_child(&linked);
    for rel in ["innocent.txt", "door/secret.txt"] {
        let err = ex
            .extract_file(&linked.root, rel, ExtractKind::Text)
            .await
            .unwrap_err();
        assert!(matches!(err, Refusal::Path(_)), "{rel}: {err:?}");
        assert!(
            err.to_string().contains("leaves the linked folder"),
            "{err}"
        );
    }
    assert!(!marker.exists());
}

#[cfg(unix)]
#[test]
fn the_folder_tools_refuse_the_same_three_with_zero_bytes() {
    let linked = Linked::new();
    let secret = linked.outside().join("secret.txt");
    std::fs::write(&secret, b"outside canary").unwrap();
    std::os::unix::fs::symlink(&secret, linked.inside().join("innocent.txt")).unwrap();
    let audit = am_testkit::CollectAudit::new();
    let tools = am_tools::FolderAccess::new(
        vec![linked.root.clone()],
        audit.clone(),
        Actor::System {
            component: "test".into(),
        },
    );
    for rel in [
        "../outside/secret.txt".to_string(),
        secret.display().to_string(),
        "innocent.txt".to_string(),
    ] {
        assert!(
            tools.read_file("work", &rel).is_err(),
            "{rel} must be refused"
        );
    }
    let events = audit.events();
    assert!(
        events.iter().all(|e| e.action == "folder.refused"),
        "no read"
    );
    assert_eq!(events.len(), 3);
}

#[tokio::test]
async fn a_file_inside_and_a_link_that_stays_inside_extract() {
    let linked = Linked::new();
    linked.write("notes/a.txt", b"inside text");
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        linked.inside().join("notes/a.txt"),
        linked.inside().join("alias.txt"),
    )
    .unwrap();
    let ex = extractor(caps());
    let got = ex
        .extract_file(&linked.root, "notes/a.txt", ExtractKind::Text)
        .await
        .unwrap();
    assert_eq!(text_of(got), "inside text");
    #[cfg(unix)]
    {
        let got = ex
            .extract_file(&linked.root, "alias.txt", ExtractKind::Text)
            .await
            .unwrap();
        assert_eq!(text_of(got), "inside text");
    }
}

#[tokio::test]
async fn a_folder_is_not_a_file() {
    let linked = Linked::new();
    std::fs::create_dir_all(linked.inside().join("sub")).unwrap();
    let err = extractor(caps())
        .extract_file(&linked.root, "sub", ExtractKind::Text)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::NotAFile { .. }), "{err:?}");
}

/// The marker child does leave its marker when it runs (the control for
/// the "no child started" checks above).
#[tokio::test]
async fn the_marker_child_leaves_a_marker_when_it_runs() {
    let linked = Linked::new();
    linked.write("a.txt", b"x");
    let (ex, marker) = marker_child(&linked);
    let _ = ex
        .extract_file(&linked.root, "a.txt", ExtractKind::Text)
        .await;
    assert!(marker.exists(), "the marker child ran and left its marker");
}

/// A named pipe in the folder is not a file: refused at once, never opened
/// for a read that would wait for a writer.
#[tokio::test]
async fn a_named_pipe_is_refused_without_blocking() {
    let linked = Linked::new();
    let pipe = linked.dir.path().join("linked/pipe");
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .arg(&pipe)
        .status()
        .unwrap();
    assert!(made.success());
    let (ex, marker) = marker_child(&linked);
    let got = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        ex.extract_file(&linked.root, "pipe", ExtractKind::Text),
    )
    .await
    .expect("no wait on the pipe");
    assert!(matches!(got, Err(Refusal::NotAFile { .. })), "{got:?}");
    assert!(!marker.exists());
}

/// AD-30: a file with a second hard link (here, one outside the folder) is
/// not read.
#[tokio::test]
async fn a_file_with_a_second_hard_link_is_refused() {
    let linked = Linked::new();
    let outside = linked.outside().join("secret.txt");
    std::fs::write(&outside, b"outside canary").unwrap();
    std::fs::hard_link(&outside, linked.dir.path().join("linked/twin.txt")).unwrap();
    let (ex, marker) = marker_child(&linked);
    let err = ex
        .extract_file(&linked.root, "twin.txt", ExtractKind::Text)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::Path(_)), "{err:?}");
    assert!(err.to_string().contains("hard link"), "{err}");
    assert!(!marker.exists());
}

/// The child starts with an empty environment (but for pdf_oxide's
/// in-stream FlateDecode limit, set from the expansion cap) and a fresh,
/// empty working folder of its own (never the app data dir or a project
/// root, AD-13).
#[tokio::test]
async fn the_child_gets_no_environment_and_an_empty_folder() {
    let linked = Linked::new();
    linked.write("a.txt", b"x");
    let report = linked.dir.path().join("report");
    let ex = Extractor::new(
        shell(&format!(
            "cat >/dev/null; {{ /usr/bin/env; echo \"cwd=$(/bin/pwd -P)\"; echo \"files=$(/bin/ls -A | /usr/bin/wc -l)\"; }} > '{}'",
            report.display()
        )),
        caps(),
    );
    let _ = ex
        .extract_file(&linked.root, "a.txt", ExtractKind::Text)
        .await;
    let seen = std::fs::read_to_string(&report).unwrap();
    assert!(
        seen.contains("PDF_OXIDE_MAX_DECOMPRESS_MB=64\n"),
        "the Flate limit is set from the 64 MiB expansion cap: {seen}"
    );
    for leaked in ["HOME=", "USER=", "CARGO", "TMPDIR=", "NEXTEST"] {
        assert!(!seen.contains(leaked), "{leaked} leaked: {seen}");
    }
    let cwd = seen
        .lines()
        .find_map(|l| l.strip_prefix("cwd="))
        .unwrap()
        .to_string();
    assert!(
        !cwd.starts_with(&*linked.dir.path().canonicalize().unwrap().to_string_lossy()),
        "{cwd}"
    );
    assert!(
        !cwd.starts_with(env!("CARGO_MANIFEST_DIR")),
        "not the project: {cwd}"
    );
    assert!(
        seen.contains("files=0") || seen.contains("files=       0"),
        "{seen}"
    );
    assert!(
        !std::path::Path::new(&cwd).exists(),
        "the folder is removed afterwards"
    );
}
