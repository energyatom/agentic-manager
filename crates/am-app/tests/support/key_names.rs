//! Story 12.48: keys typed where a model's name belongs, and where a byte of
//! one may stand afterwards. Canary values only. Pulled in with `#[path]`.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A key with a known prefix, a short one, 32 characters with none, and
/// (story 12.49) the short one after each separator.
pub const CANARIES: [&str; 7] = [
    "sk-ant-api03-Q7zcanary-0123456789-w9Kx",
    "sk-Q7zcanary9",
    "Q7z4canary8Kd02w9KxTm31PbV5canar",
    " sk-Q7zcanary9",
    "my sk-Q7zcanary9",
    "vendor/sk-Q7zcanary9",
    "vendor:sk-Q7zcanary9",
];

/// The names of `fixtures/model-names/real.txt`.
pub fn real_names() -> Vec<String> {
    let text = std::fs::read_to_string(am_testkit::fixture("model-names/real.txt")).unwrap();
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

/// Every file under `dir`, with its bytes.
pub fn files_under(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut all = BTreeMap::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                dirs.push(entry.path());
            } else if kind.is_file() {
                all.insert(entry.path(), std::fs::read(entry.path()).unwrap());
            }
        }
    }
    all
}

fn holds(bytes: &[u8], canary: &str) -> bool {
    bytes.windows(canary.len()).any(|w| w == canary.as_bytes())
}

/// Where `canary` stands: the raw bytes of `files` (the database, its WAL and
/// the log among them), and the audit export of the database at `state_db`.
pub fn places_of(
    files: &BTreeMap<PathBuf, Vec<u8>>,
    state_db: Option<&Path>,
    canary: &str,
) -> Vec<String> {
    let mut found: Vec<String> = files
        .iter()
        .filter(|(_, bytes)| holds(bytes, canary))
        .map(|(path, _)| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    if let Some(db) = state_db.filter(|db| db.exists()) {
        let mut export = Vec::new();
        am_store::Reader::open(db)
            .unwrap()
            .export_audit_jsonl(&mut export)
            .unwrap();
        if holds(&export, canary) {
            found.push("the audit export".into());
        }
    }
    found
}

/// `words` refuse a key typed as a model's name, say why, and do not repeat it.
pub fn refuses_a_key(words: &str, canary: &str) {
    assert!(!words.contains(canary), "the key is shown: {words}");
    assert!(!words.contains("Q7z"), "a piece of the key: {words}");
    for part in [
        "looks like a key",
        "16 or more letters, digits, `+` or `=` in a row with a digit among them",
        "othing was sent and nothing was stored",
        "the Account card in Models & Costs",
    ] {
        assert!(words.contains(part), "{part}: {words}");
    }
}
