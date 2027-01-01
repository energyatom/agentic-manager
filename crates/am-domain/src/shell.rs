//! A path, or a model's name, in a command that a message suggests (stories
//! 12.43 and 12.45; DR-622, DR-627).
//!
//! A person pastes such a command into a shell, so the value must be one
//! plain argument there, whatever it holds. Every message that puts one into
//! a command builds it here; nothing here runs anything.

use std::path::Path;

use crate::text::is_hidden;

/// Why a message gives no command.
const NOT_GIVEN: &str =
    "no command is given to paste, because the path holds characters that are not safe to paste";

/// Why a message gives no command for a model's name ([`shell_value`]).
pub const NO_MODEL_COMMAND: &str = "no command is given to paste, because the model's name starts with a dash or holds characters that are not safe to paste";

fn unsafe_to_show(c: char) -> bool {
    c.is_control() || is_hidden(c)
}

/// `text` as a terminal may show it: every control character, and every
/// other hidden one ([`is_hidden`]), escaped (`\n`, `\u{1b}`, ...), so no
/// name can move the cursor, erase a line or reorder what is shown.
pub fn shown(text: &str) -> String {
    text.chars()
        .map(|c| {
            if unsafe_to_show(c) {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// `path` for a message, as [`shown`] shows text.
pub fn shown_path(path: &Path) -> String {
    shown(&path.display().to_string())
}

/// `path` as one argument for a POSIX shell: as it is when it holds only
/// plain characters, else in single quotes. A relative path that starts
/// with a dash gets `./` in front, so no command takes it for an option.
/// `None` when what is pasted could be another path than the one shown: a
/// control or hidden character, or a path that is not UTF-8 (U+FFFD stands
/// for such bytes in a path that was made text before).
pub fn shell_path(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    if text.starts_with('-') {
        quoted(&format!("./{text}"))
    } else {
        quoted(text)
    }
}

/// `value`, which is no path (a model's name), as one argument for a POSIX
/// shell, quoted as [`shell_path`] quotes (story 12.45, DR-627). `None` for
/// the characters that gives none for, and for a leading dash: a command
/// would take the value for an option, and `./` would make it another value.
pub fn shell_value(value: &str) -> Option<String> {
    if value.starts_with('-') {
        return None;
    }
    quoted(value)
}

fn quoted(text: &str) -> Option<String> {
    if text
        .chars()
        .any(|c| unsafe_to_show(c) || c == char::REPLACEMENT_CHARACTER)
    {
        return None;
    }
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+@:,".contains(c));
    Some(if plain {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    })
}

/// "`agentic <command> <flag> <path><after>`" in backticks, for a project
/// folder; `flag` may be empty. In words, with the folder as [`shown_path`]
/// shows it, when [`shell_path`] gives no path.
pub fn agentic(command: &str, flag: &str, path: &Path, after: &str) -> String {
    match shell_path(path) {
        Some(path) if flag.is_empty() => format!("`agentic {command} {path}{after}`"),
        Some(path) => format!("`agentic {command} {flag} {path}{after}`"),
        None => format!(
            "agentic {command}{after} for the folder {} ({NOT_GIVEN}; rename the folder first)",
            shown_path(path)
        ),
    }
}

/// "run `chmod <mode> <path>`" (700 for a folder, 600 for a file), or what
/// to do in words when [`shell_path`] gives no path.
pub fn owner_only(path: &Path, mode: &str) -> String {
    match shell_path(path) {
        Some(path) => format!("run `chmod {mode} {path}`"),
        None => format!("take every other user's access to it away yourself ({NOT_GIVEN})"),
    }
}

/// "remove it (`rm <path>`)", or what to do in words when [`shell_path`]
/// gives no path.
pub fn remove(path: &Path) -> String {
    match shell_path(path) {
        Some(path) => format!("remove it (`rm {path}`)"),
        None => format!("remove it yourself ({NOT_GIVEN})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arg(path: &str) -> Option<String> {
        shell_path(Path::new(path))
    }

    #[test]
    fn a_plain_path_is_written_as_it_is() {
        for path in ["/a/b_c-1.2", ".", "a@b:c,d+e"] {
            assert_eq!(arg(path).as_deref(), Some(path));
        }
    }

    #[test]
    fn any_other_path_stands_in_single_quotes() {
        for (path, want) in [
            ("/a b", "'/a b'"),
            ("/it's", "'/it'\\''s'"),
            ("/$(x)`y`;\"\\", "'/$(x)`y`;\"\\'"),
            ("~/a", "'~/a'"),
            ("/é", "'/é'"),
            ("", "''"),
            ("-rf", "./-rf"),
            ("-r f", "'./-r f'"),
        ] {
            assert_eq!(arg(path).as_deref(), Some(want));
        }
    }

    /// Nor is a command given for a character that does not show, or for
    /// bytes that are no text.
    #[test]
    fn a_path_that_does_not_show_as_it_is_gets_no_command() {
        for path in [
            "/a\nb",
            "/a\tb",
            "/a\u{1b}[2J",
            "/a\u{202E}b",
            "/a\u{200B}b",
            "/a\u{FFFD}",
        ] {
            assert_eq!(arg(path), None, "{path:?}");
            let path = Path::new(path);
            for words in [
                agentic("serve", "--project", path, " --take-over"),
                owner_only(path, "700"),
                remove(path),
            ] {
                assert!(words.contains(NOT_GIVEN), "{words}");
                assert!(!words.contains('`'), "{words}");
            }
        }
        assert_eq!(shown_path(Path::new("/a\n\u{202E}b")), "/a\\n\\u{202e}b");
    }

    /// A value that is no path: never another value, so no `./`.
    #[test]
    fn a_value_is_quoted_as_a_path_is_but_never_changed() {
        for (value, want) in [
            ("qwen3.5:9b", Some("qwen3.5:9b")),
            ("org/model-1.2", Some("org/model-1.2")),
            ("a b", Some("'a b'")),
            ("it's;$(x)`y`", Some("'it'\\''s;$(x)`y`'")),
            ("~/m", Some("'~/m'")),
            ("", Some("''")),
            ("-rf", None),
            ("--a b", None),
            ("a\nb", None),
            ("a\u{1b}[2J", None),
            ("a\u{202E}b", None),
            ("a\u{200B}b", None),
        ] {
            assert_eq!(shell_value(value).as_deref(), want, "{value:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf_8_gets_no_command() {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/a\xff"));
        assert_eq!(shell_path(path), None);
    }

    #[test]
    fn the_commands_read_as_commands() {
        let path = Path::new("/a b");
        assert_eq!(
            agentic("serve", "--project", path, " --take-over"),
            "`agentic serve --project '/a b' --take-over`"
        );
        assert_eq!(
            agentic("validate", "", path, ""),
            "`agentic validate '/a b'`"
        );
        assert_eq!(owner_only(path, "600"), "run `chmod 600 '/a b'`");
        assert_eq!(remove(path), "remove it (`rm '/a b'`)");
    }
}
