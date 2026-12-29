//! Story 5.19 (AD-32, DR-036): the one line the app may add to a project's
//! root `.gitignore`, so that git does not take the open marker in. Only a
//! person adds it, and only when it is missing. `.gitignore` is no config
//! file: the change is audited (`record`), with no History entry.

use std::io::Write;
use std::path::Path;

use am_domain::Actor;

const NAME: &str = ".gitignore";

/// Whether the project at `root` lies in a git work tree and its root
/// `.gitignore` does not list `line`, a file name in the root.
pub fn lacks_ignore_line(root: &Path, line: &str) -> Result<bool, String> {
    let in_git = root
        .ancestors()
        .any(|dir| std::fs::symlink_metadata(dir.join(".git")).is_ok());
    Ok(in_git && !lists(&read(root)?.unwrap_or_default(), line))
}

/// Appends `line` to the project's root `.gitignore`, made when absent, for
/// the person `by`; every other byte and the file's mode stay. `record`
/// runs before the file changes, and a failure there leaves it as it was.
pub fn add_ignore_line(
    by: &Actor,
    root: &Path,
    line: &str,
    record: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if !matches!(by, Actor::Human { .. }) {
        return Err(format!("only a person adds a line to {NAME}"));
    }
    if !lacks_ignore_line(root, line)? {
        return Err(format!("{NAME} needs no line for {line}"));
    }
    let before = read(root)?;
    let text = before.as_deref().unwrap_or_default();
    let ending = if text.contains(&b'\r') { "\r\n" } else { "\n" };
    let mut after = text.to_vec();
    if !text.is_empty() && !text.ends_with(b"\n") {
        after.extend_from_slice(ending.as_bytes());
    }
    after.extend_from_slice(line.as_bytes());
    after.extend_from_slice(ending.as_bytes());
    record()?;
    let written = match before {
        None => create(root, &after),
        Some(before) => replace(root, &before, &after),
    };
    written.map_err(|e| format!("{NAME} cannot be written: {e}"))
}

fn lists(text: &[u8], line: &str) -> bool {
    String::from_utf8_lossy(text)
        .lines()
        .map(str::trim)
        .any(|l| l.strip_prefix('/').unwrap_or(l) == line)
}

/// The file's bytes, `None` when there is none; a link or a folder in its
/// place is refused.
fn read(root: &Path) -> Result<Option<Vec<u8>>, String> {
    let path = root.join(NAME);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(m) if !m.is_file() => {
            return Err(format!(
                "{NAME} is a link or not a file, so the app does not write it"
            ));
        }
        _ => {}
    }
    std::fs::read(&path)
        .map(Some)
        .map_err(|e| format!("{NAME} cannot be read: {e}"))
}

/// A new file; one that appeared meanwhile is left as it is.
fn create(root: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(root.join(NAME))?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// By a temp file beside it and a rename, while it still holds `before`.
fn replace(root: &Path, before: &[u8], after: &[u8]) -> std::io::Result<()> {
    let path = root.join(NAME);
    let tmp = root.join(format!("{NAME}.am-tmp-{}", std::process::id()));
    let written = (|| {
        let mode = std::fs::metadata(&path)?.permissions();
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(after)?;
        f.set_permissions(mode)?;
        f.sync_all()?;
        if std::fs::read(&path)? != before {
            return Err(std::io::Error::other("it changed meanwhile"));
        }
        std::fs::rename(&tmp, &path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}
