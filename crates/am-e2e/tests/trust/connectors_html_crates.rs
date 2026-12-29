//! Story 12.1 trust test (AD-13, AD-39; owner, 2026-12-29): HTML is parsed
//! only in the extract child. The three HTML crates are dependencies of
//! am-extract alone, and its one use of dom_smoothie keeps the JSON-LD
//! reader (gjson 0.8.1, DR-513) off. robots.txt is parsed only in
//! am-connectors. Written before any of the four is used.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

const HTML_CRATES: [&str; 3] = ["scraper", "dom_smoothie", "htmd"];

fn repo() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The packages of Cargo.lock that depend on `name` directly.
fn dependents(name: &str) -> Vec<String> {
    let lock = read(&repo().join("Cargo.lock"));
    let mut out = Vec::new();
    for block in lock.split("[[package]]").skip(1) {
        let package = block
            .lines()
            .find_map(|l| l.strip_prefix("name = \""))
            .map(|l| l.trim_end_matches('"').to_string())
            .expect("a package has a name");
        let named = block
            .lines()
            .filter_map(|l| l.trim().strip_prefix('"'))
            .any(|l| {
                let dep = l.trim_end_matches(',').trim_end_matches('"');
                dep == name || dep.starts_with(&format!("{name} "))
            });
        if named {
            out.push(package);
        }
    }
    out
}

/// Every `.rs` file under `dir`.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn only_the_extract_crate_depends_on_an_html_parser() {
    for name in HTML_CRATES {
        assert_eq!(dependents(name), vec!["am-extract"], "{name}");
    }
    assert_eq!(dependents("texting_robots"), vec!["am-connectors"]);
    assert_eq!(dependents("gjson"), vec!["dom_smoothie"]);
}

#[test]
fn the_json_ld_reader_is_never_called_and_stays_off() {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(repo().join("crates")).unwrap() {
        sources(&entry.unwrap().path().join("src"), &mut files);
    }
    assert!(files.len() > 50, "the scan saw the crates");
    let (mut uses, mut off) = (0, 0);
    for file in &files {
        let text = read(file);
        assert!(
            !text.contains("parse_json_ld"),
            "{} names the JSON-LD reader",
            file.display()
        );
        assert!(
            !text.contains("disable_json_ld: false"),
            "{} turns JSON-LD on",
            file.display()
        );
        uses += text.matches("Readability::").count();
        off += text.matches("disable_json_ld: true").count();
    }
    assert_eq!(uses, 1, "one place builds a Readability");
    assert_eq!(off, 1, "and it switches JSON-LD off");
}

#[test]
fn scraper_comes_without_its_program() {
    let root = read(&repo().join("Cargo.toml"));
    let line = root
        .lines()
        .find(|l| l.starts_with("scraper = "))
        .expect("scraper is pinned in the workspace");
    assert!(line.contains("default-features = false"), "{line}");
    assert!(line.contains("features = [\"errors\"]"), "{line}");
}
