//! Story 3.18 (DR-127): `WriteCommand::StartStep` is a test-fixture start
//! path. No production source outside am-store names it: the engine starts
//! an attempt through `StartAttempt`. Written before the code (tester,
//! 2026-12-01); it guards, so it passes now and must keep passing.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

const NEEDLE: &str = "WriteCommand::StartStep";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Every `.rs` file under `dir`.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.map(|e| e.unwrap()) {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn no_source_outside_am_store_names_start_step() {
    let crates = root().join("crates");
    let mut scanned = 0;
    let mut holding = Vec::new();
    for c in std::fs::read_dir(&crates).unwrap().map(|e| e.unwrap()) {
        if c.file_name() == "am-store" {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&c.path().join("src"), &mut files);
        for f in files {
            scanned += 1;
            if std::fs::read_to_string(&f).unwrap().contains(NEEDLE) {
                holding.push(f.strip_prefix(root()).unwrap().display().to_string());
            }
        }
    }
    assert!(scanned > 50, "the scan reached the sources: {scanned}");
    assert!(
        holding.is_empty(),
        "non-test source names {NEEDLE} (DR-127): {holding:#?}"
    );
}
