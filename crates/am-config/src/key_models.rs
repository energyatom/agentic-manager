//! Story 12.49 (DR-635, DR-653): the models' names of a config file that are
//! shaped as keys. Each is a secret-looking value to the writer, so no write,
//! import, export or History entry holds it; an approval refuses a project
//! that has one, and the count at the start looks for them in the approved
//! copies. A name is told only by its place and its hash.

use std::collections::BTreeMap;

use am_domain::model_keys::names_a_model;
use am_domain::redaction::{key_shaped_model, shown_model};

use crate::canon::{self, FileKind};
use crate::node::{Kind, Node};

/// One key-shaped model's name in a config file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyModel {
    /// The file, relative to the project.
    pub file: String,
    /// The field, as `fallback[2].model` (a list counts from 1).
    pub field: String,
    /// The line in the file.
    pub line: u32,
    /// The hash of the name, by which two are told apart without it.
    pub sha256: String,
}

/// The key-shaped models' names in `files` (each file's path and bytes), by
/// file and then in the file's order. A file that is not YAML has none.
pub fn key_models(files: &BTreeMap<String, Vec<u8>>) -> Vec<KeyModel> {
    let mut out = Vec::new();
    for (file, bytes) in files {
        let Some(kind) = canon::kind_of(file) else {
            continue;
        };
        let text = String::from_utf8_lossy(bytes);
        if let Ok(doc) = canon::parse(kind, &text) {
            out.extend(in_tree(kind, file, &doc.tree));
        }
    }
    out
}

/// [`key_models`] of one file already read.
pub(crate) fn in_tree(kind: FileKind, file: &str, tree: &Node) -> Vec<KeyModel> {
    let mut out = Vec::new();
    if matches!(
        kind,
        FileKind::Company | FileKind::Seat | FileKind::Prices | FileKind::Capabilities
    ) {
        walk(tree, &mut Vec::new(), &mut |path, line, name| {
            out.push(KeyModel {
                file: file.to_string(),
                field: field(path),
                // A Markdown file's frontmatter starts on line 2.
                line: line + u32::from(kind.markdown()),
                sha256: crate::sha256_hex(name.as_bytes()),
            });
        });
    }
    out
}

fn walk(node: &Node, path: &mut Vec<String>, found: &mut dyn FnMut(&[String], u32, &str)) {
    let name = match &node.kind {
        Kind::Map(entries) => {
            for (key, value) in entries {
                path.push(key.name.clone());
                // One typed as the field's own name, under a model.
                if names_a_model(path) && key_shaped_model(&key.name) {
                    found(path, key.line, &key.name);
                }
                walk(value, path, found);
                path.pop();
            }
            return;
        }
        Kind::Seq(items) => {
            for (i, item) in items.iter().enumerate() {
                path.push(format!("[{}]", i + 1));
                walk(item, path, found);
                path.pop();
            }
            return;
        }
        Kind::Str(text) => Some(text),
        // A name of digits alone is a number to YAML.
        _ => node.raw.as_ref(),
    };
    if let Some(name) = name
        && names_a_model(path)
        && key_shaped_model(name)
    {
        found(path, node.line, name);
    }
}

fn field(path: &[String]) -> String {
    let mut out = String::new();
    for part in path {
        if !out.is_empty() && !part.starts_with('[') {
            out.push('.');
        }
        out.push_str(&shown_model(part));
    }
    out
}
