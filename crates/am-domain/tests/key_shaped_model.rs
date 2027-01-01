//! Story 12.48 (DR-634; owner, 2027-01-01): the rule for a model's name that
//! is shaped as a key. Canary values only. Written before the rule.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use am_domain::redaction::{key_shaped_model, key_shaped_name};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The names of `fixtures/model-names/real.txt`.
fn real_names() -> Vec<String> {
    let text = std::fs::read_to_string(repo().join("fixtures/model-names/real.txt")).unwrap();
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

/// Every `model: <name>` line of the YAML and Markdown files under `dir`.
fn names_in(dir: &Path, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            names_in(&path, out);
        } else if path
            .extension()
            .is_some_and(|x| x == "yaml" || x == "yml" || x == "md")
        {
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            out.extend(
                text.lines()
                    .filter_map(|l| l.trim_start_matches([' ', '-']).strip_prefix("model: "))
                    .map(|name| name.trim().trim_matches('"').to_string()),
            );
        }
    }
}

#[test]
fn no_real_models_name_is_shaped_as_a_key() {
    let real = real_names();
    assert!(real.len() > 40, "the list was read: {}", real.len());
    let mut names = real;
    for dir in ["templates", "fixtures"] {
        let before = names.len();
        names_in(&repo().join(dir), &mut names);
        assert!(names.len() > before, "{dir} names models");
    }
    let refused: Vec<&String> = names.iter().filter(|n| key_shaped_model(n)).collect();
    assert!(refused.is_empty(), "{refused:?}");
}

#[test]
fn a_name_shaped_as_a_key_is_found() {
    for name in [
        // A known prefix, however short the rest.
        "sk-Q7zcanary9",
        "sk-ant-Q7z",
        "ghp_Q7z",
        "github_pat_Q7z",
        "hf_Q7z",
        "xoxb-Q7z",
        "AKIAQ7Z",
        "AIzaQ7z",
        // A known shape, whole or masked, anywhere in the name.
        "sk-ant-api03-Q7zcanary-0123456789",
        "my model sk-ant-api03-Q7zcanary-0123456789",
        "models/ghp_Q7zcanary0",
        "was sk-Q7z****w9Kx",
        // A run with a digit, in any part between slashes.
        "Q7z4canary8Kd02w9KxTm31PbV5canar",
        "q7z4canary8kd02w9kxtm31pbv5canar",
        "vendor/Q7z4canary8Kd02w9",
        "Q7z4canary8Kd02w9/vendor",
        "a/Q7z4canary8Kd02w9/b",
        "Q7z4canary+Kd02w9==",
        "1234567890123456",
        "model-Q7z4canary8Kd02w9-x",
    ] {
        assert!(key_shaped_model(name), "{name}");
    }
}

#[test]
fn a_run_counts_from_sixteen_characters_and_only_with_a_digit() {
    for (name, found) in [
        ("Q7zcanaryabcdef", false),
        ("Q7zcanaryabcdefg", true),
        ("abcdefghijklmnop", false),
        ("abcdefghijklmno1", true),
        ("1bcdefghijklmnop", true),
        ("abcdefghijklmnopqrstuvwxyzabcdef", false),
        ("abcdefghijklmn+=", false),
        ("abcdefghijklm1+=", true),
        // The digit is outside the run.
        ("abcdefghijklmnop-7b", false),
        ("7b/abcdefghijklmnop", false),
        // A slash, a dash, a dot, a colon and an underscore end a run.
        ("Q7zcanar/Q7zcanar", false),
        ("Q7zcanar-Q7zcanar", false),
        ("Q7zcanar.Q7zcanar", false),
        ("Q7zcanar:Q7zcanar", false),
        ("Q7zcanar_Q7zcanar", false),
        ("Q7zcanaré7zcanar", false),
        ("", false),
    ] {
        assert_eq!(key_shaped_model(name), found, "{name}");
    }
}

/// The name rule that hides a name in a refusal is the wider one and stays:
/// it needs no digit. So nothing that is hidden today is shown.
#[test]
fn what_hides_a_name_does_not_change() {
    for (name, hidden) in [
        ("togethercomputer/llama-2-7b-chat", true),
        ("abcdefghijklmnop", true),
        ("abcdefghijklmno", false),
        ("Q7z4canary8Kd02w9", true),
        ("sk-Q7z", true),
        ("claude-haiku-5-5", false),
    ] {
        assert_eq!(key_shaped_name(name), hidden, "{name}");
    }
}
