//! Story 12.49 (DR-635, DR-653): where a config file names a model. One
//! rule for the config writer's YAML and a Proposal's JSON, so both look for
//! a key ([`crate::redaction::key_shaped_model`]) in the same places.

use std::collections::BTreeSet;

use crate::redaction::{MARKER, key_shaped_model};

/// The config keys whose value is a model's name, or holds one.
const HOLDERS: [&str; 3] = ["model", "default_model", "fallback"];

/// Whether the text at `path` (its keys and list positions, from the top of
/// a config file) is a model's name: it is at or under `model`,
/// `default_model` or `fallback`, and is not the Account beside it.
pub fn names_a_model(path: &[String]) -> bool {
    path.last().is_some_and(|last| last != "account")
        && path.iter().any(|key| HOLDERS.contains(&key.as_str()))
}

/// The longest beginning of a key that is no key by itself (`ghp_`): a part
/// of a name this short is left in the words, as it may be in any word.
const BEGINNING: usize = 4;

/// `text` with the marker in place of each of `names` (models' names that are
/// shaped as keys), and of each part of one that is a key by itself: a server
/// may say `vendor/<key>` back as `<key>`. The longest goes first, so a name
/// that begins another leaves no tail of it.
pub fn without_names(text: &str, names: &BTreeSet<String>) -> String {
    if names.contains(text) {
        return MARKER.to_string();
    }
    let mut pieces: Vec<&str> = names
        .iter()
        .flat_map(|name| {
            name.split(|c: char| c == '/' || c == ':' || c.is_whitespace())
                .filter(|part| key_shaped_model(part))
                .chain([name.as_str()])
        })
        .filter(|piece| piece.len() > BEGINNING)
        .collect();
    pieces.sort_by_key(|piece| std::cmp::Reverse(piece.len()));
    pieces
        .into_iter()
        .fold(text.to_string(), |out, piece| out.replace(piece, MARKER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_taken_out_of_words_whole() {
        let names = |all: &[&str]| all.iter().map(|n| n.to_string()).collect::<BTreeSet<_>>();
        for (text, held, want) in [
            ("a", &["a-name"][..], "a"),
            (
                "no sk-Q7zcanary9 here",
                &["vendor/sk-Q7zcanary9"],
                "no [redacted] here",
            ),
            ("'sk-Q7zcanary9'", &[" sk-Q7zcanary9"], "'[redacted]'"),
            ("sk-Q7zcanary9", &["sk-Q7z", "sk-Q7zcanary9"], "[redacted]"),
            ("task-7b", &["vendor/sk-"], "task-7b"),
            ("sk-", &["sk-"], "[redacted]"),
        ] {
            assert_eq!(without_names(text, &names(held)), want, "{text}");
        }
    }

    #[test]
    fn a_models_name_is_found_in_its_places() {
        for (path, named) in [
            ("model", true),
            ("model.model", true),
            ("model.account", false),
            ("fallback.0", true),
            ("fallback.0.model", true),
            ("fallback.0.account", false),
            ("default_model.model", true),
            ("models.0.model", true),
            ("models.0.provider", false),
            ("description", false),
            ("", false),
        ] {
            let keys: Vec<String> = path.split('.').map(String::from).collect();
            assert_eq!(names_a_model(&keys), named, "{path}");
        }
        assert!(!names_a_model(&[]));
    }
}
