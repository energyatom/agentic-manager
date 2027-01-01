//! Story 12.43 (DR-622): what a shell would make of the commands a message
//! suggests. Nothing is run: a command is split by the rules of a POSIX
//! shell, and a character the shell would act on fails the split.
#![allow(dead_code)]

use std::path::Path;

/// A name with everything a shell acts on: a leading dash, a space, a
/// single quote, `;`, `$(...)`, a backtick and more.
pub const ODD: &str = "-it's; $(touch x) `id` & \"b\" * ~ \\ !";

/// Each of them alone, as the ticket lists them.
pub const ODD_NAMES: [&str; 7] = [
    "with space",
    "it's",
    "a;b",
    "$(touch x)",
    "back`tick",
    "-dash",
    ODD,
];

/// Names no command can show: a line break and an escape sequence.
pub const CONTROL_NAMES: [&str; 2] = ["line\nbreak", "esc\u{1b}[2Jape"];

/// The words of the command at the start of `text`, up to an unquoted `end`,
/// as a shell splits them; the error says what the shell would act on.
pub fn split(text: &str, end: char) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            _ if c == end => {
                words.extend(word);
                return Ok(words);
            }
            ' ' => words.extend(word.take()),
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => return Err(format!("an open quote in: {text}")),
                    }
                }
            }
            '\\' => word
                .get_or_insert_default()
                .push(chars.next().ok_or("a last backslash")?),
            c if c.is_ascii_alphanumeric() || "/._-+@:,".contains(c) => {
                word.get_or_insert_default().push(c);
            }
            c => return Err(format!("the shell acts on {c:?} in: {text}")),
        }
    }
    Err(format!("no end of the command in: {text}"))
}

/// Every command between backticks in `message`, each as its words.
pub fn commands(message: &str) -> Vec<Result<Vec<String>, String>> {
    message
        .match_indices('`')
        .map(|(at, _)| &message[at + 1..])
        .filter(|rest| {
            ["agentic ", "chmod ", "rm ", "ollama "]
                .iter()
                .any(|p| rest.starts_with(p))
        })
        .map(|rest| split(rest, '`'))
        .collect()
}

/// Story 12.45 (DR-627): `message` suggests exactly the command `before`
/// `value`, with `value` (a model's name, no path) as one plain argument.
/// When `value` starts with a dash or holds a control character it suggests
/// no command, and shows `value` with that character escaped.
pub fn assert_suggests_value(message: &str, before: &[&str], value: &str) {
    assert!(
        !message.chars().any(char::is_control),
        "a raw control character: {message:?}"
    );
    let found = commands(message);
    if value.starts_with('-') || value.chars().any(char::is_control) {
        assert!(found.is_empty(), "a command: {found:?} in: {message:?}");
        let escaped: String = value
            .chars()
            .map(|c| match c.is_control() {
                true => c.escape_default().to_string(),
                false => c.to_string(),
            })
            .collect();
        assert!(message.contains(&escaped), "no {escaped}: {message:?}");
        return;
    }
    let want: Vec<String> = before
        .iter()
        .chain([&value])
        .map(|w| w.to_string())
        .collect();
    assert_eq!(found, [Ok(want)], "in: {message}");
}

fn has_control(path: &Path) -> bool {
    path.to_str().unwrap().chars().any(char::is_control)
}

/// `message` suggests the command `before` `path` `after` with `path` as one
/// plain argument. When `path` holds a control character it suggests none,
/// and shows the path with that character escaped.
pub fn assert_suggests(message: &str, before: &[&str], path: &Path, after: &[&str]) {
    let shown = path.to_str().unwrap();
    if has_control(path) {
        assert!(!message.contains(shown), "the raw path: {message:?}");
        assert!(
            !message.chars().any(|c| c.is_control() && c != '\n'),
            "a raw control character: {message:?}"
        );
        assert!(
            !message.contains(&format!("`{} ", before.join(" "))),
            "a command: {message:?}"
        );
        let escaped: String = shown
            .chars()
            .map(|c| match c.is_control() {
                true => c.escape_default().to_string(),
                false => c.to_string(),
            })
            .collect();
        assert!(message.contains(&escaped), "no {escaped}: {message:?}");
        return;
    }
    let mut want: Vec<&str> = before.to_vec();
    want.push(shown);
    want.extend(after);
    let found = commands(message);
    assert!(
        found
            .iter()
            .any(|c| c.as_ref().is_ok_and(|words| *words == want)),
        "no command {want:?}; found {found:#?} in: {message}"
    );
    assert!(found.iter().all(Result::is_ok), "{found:#?} in: {message}");
}
