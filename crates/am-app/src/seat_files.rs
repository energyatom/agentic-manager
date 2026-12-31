//! Story 5.17: the two files the seat's card makes, both in the project's
//! runtime folder and both by a person alone: the copy of a reference file
//! the app keeps, and a list of pasted links in the drop folder of a Source
//! the seat owns. A file that is there is never written over, no link is
//! followed, and each write has an audit entry that holds none of its text.
//! Story 5.47 (DR-574): a file that is there without its entry is not OK; the
//! next try writes the entry, or says again that it cannot.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use am_api::{KeptFileDto, PastedLinksDto};
use am_config::Seat;
use am_connectors::LocalRepository;
use am_domain::{Actor, RuntimeLayout};
use am_server::EditRefusal;
use am_store::audit::{CONTENT_HMAC, TARGET_HMAC};
use am_store::audit_key::AuditKey;
use am_store::{Store, WriteCommand};

use crate::access_desk::invalid;
use crate::accounts::one_line;
use crate::import_apply::{copy_new, plain_folder};
use crate::seat_card::{allowed, can_allow, link_target};

/// The most links one paste takes.
const MOST_LINKS: usize = 50;
/// The longest link, in bytes.
const LONGEST_LINK: usize = 2_048;

const KEPT: &str = "knowledge.file-kept";
const PASTED: &str = "inbox.links-pasted";

/// Held from the look at a file and its entry to the entry's write, so two
/// requests at once cannot write two entries for one file.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A name that is one plain part of a path, shown and typed as it is.
fn plain_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name == name.trim()
        && !name.starts_with(['.', '~'])
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
        && name.len() <= 255
}

fn write_once(top: &Path, target: &Path, bytes: &[u8]) -> Result<(), String> {
    copy_new(top, target, bytes, 0o600, 0o700, &|| Ok(()))
}

/// `why` in the log: it speaks of an import, which this is not.
fn not_saved(name: &str, why: &str) -> EditRefusal {
    tracing::warn!("a file of a seat's card could not be saved: {why}");
    invalid(format!(
        "{} could not be saved. The project's runtime folder cannot be written, or something that is not a folder is in its place.",
        one_line(name)
    ))
}

fn audit(
    store: &Store,
    layout: &RuntimeLayout,
    by: Actor,
    action: &str,
    target: String,
    bytes: &[u8],
) -> Result<(), String> {
    let key = AuditKey::open(layout).map_err(|e| e.to_string())?;
    // Keyed, both: a list of links can hold tokens, and whoever reads the log
    // could test a guess against a plain hash of it (story 5.53, DR-598).
    let args = [
        (TARGET_HMAC.to_string(), key.tag(&target)),
        (CONTENT_HMAC.to_string(), key.tag_content(bytes)),
    ];
    store
        .writer()
        .exec(
            by,
            WriteCommand::Audit {
                action: action.into(),
                target,
                outcome: "ok".into(),
                hash: None,
                args: args.into(),
            },
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Whether the log has the entry of `action` for `target` with these bytes.
fn recorded(
    store: &Store,
    layout: &RuntimeLayout,
    action: &str,
    target: &str,
    bytes: &[u8],
) -> Result<bool, String> {
    AuditKey::open(layout)
        .and_then(|key| store.reader()?.has_audit_entry(&key, action, target, bytes))
        .map_err(|e| e.to_string())
}

/// The name in its folder of the file `path` leads to: on a disk that takes
/// `GUIDE.md` for `guide.md`, the one that is there.
fn name_there(path: &Path, name: &str) -> Result<String, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let unread = |e: std::io::Error| format!("cannot read {}: {e}", path.display());
        let at = std::fs::symlink_metadata(path).map_err(unread)?.ino();
        let mut other = None;
        for entry in std::fs::read_dir(path.parent().unwrap_or(path)).map_err(unread)? {
            let entry = entry.map_err(unread)?;
            if entry.file_name() == name {
                return Ok(name.to_string());
            }
            if other.is_none() && entry.metadata().is_ok_and(|m| m.ino() == at) {
                other = entry.file_name().into_string().ok();
            }
        }
        other.ok_or_else(|| format!("no name was found for {}", path.display()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(name.to_string())
    }
}

/// The kept copy of `file` for `seat`, when it is a plain file there. Nothing
/// outside the seat's folder is looked at.
pub(crate) fn kept(layout: &RuntimeLayout, seat: &str, file: &str) -> Option<(PathBuf, u64)> {
    let inside = |c| matches!(c, std::path::Component::Normal(_));
    if !Path::new(file).components().all(inside) {
        return None;
    }
    let dir = layout.knowledge(seat);
    for folder in [layout.knowledge_dir(), dir.clone()] {
        if !plain_folder(&folder).unwrap_or(false) {
            return None;
        }
    }
    let path = dir.join(file);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    meta.is_file().then_some((path, meta.len()))
}

/// Copies `bytes` to `knowledge/<seat>/<name>`. The same file again is the
/// copy that is there, given its audit entry if that is missing; another one
/// of that name is refused.
pub(crate) fn keep(
    store: &Store,
    layout: &RuntimeLayout,
    by: Actor,
    seat: &Seat,
    name: &str,
    bytes: &[u8],
) -> Result<KeptFileDto, EditRefusal> {
    if !plain_name(name) {
        return Err(invalid(
            "The file needs a plain name: no slash, no control character, and no dot, tilde or space at its start.",
        ));
    }
    let mut done = KeptFileDto {
        file: name.to_string(),
        size: bytes.len() as u64,
    };
    let target = |file: &str| format!("{}/{file}", seat.id);
    let _held = one_at_a_time();
    if let Some((path, size)) = kept(layout, &seat.id, name) {
        let same = size == bytes.len() as u64 && std::fs::read(&path).is_ok_and(|b| b == bytes);
        if !same {
            return Err(invalid(format!(
                "The app already keeps another file named {} for this seat, and never writes over it. Rename the new one, then add it again.",
                one_line(name)
            )));
        }
        done.file = name_there(&path, name).map_err(|why| not_recorded(layout, name, &why))?;
        if recorded(store, layout, KEPT, &target(&done.file), bytes)
            .map_err(|why| not_recorded(layout, name, &why))?
        {
            return Ok(done);
        }
    } else {
        let top = layout.knowledge_dir();
        write_once(&top, &layout.knowledge(&seat.id).join(name), bytes)
            .map_err(|why| not_saved(name, &why))?;
    }
    audit(store, layout, by, KEPT, target(&done.file), bytes)
        .map_err(|why| not_recorded(layout, name, &why))?;
    Ok(done)
}

/// The file is there but its audit entry is not: said, never hidden, and with
/// what is wrong with the project's key when it is that.
fn not_recorded(layout: &RuntimeLayout, name: &str, why: &str) -> EditRefusal {
    tracing::warn!("the audit entry of a seat's file could not be written: {why}");
    let key = match AuditKey::open(layout) {
        Err(am_store::StoreError::Invalid(wrong)) => format!(" {wrong}."),
        _ => String::new(),
    };
    EditRefusal {
        kind: am_server::EditRefusalKind::Failed,
        words: format!(
            "{} was saved, but the audit log could not be written. Nothing else was changed.{key}",
            one_line(name)
        ),
    }
}

/// The links of `text`, one a line, each once and in order.
fn links_of(text: &str) -> Result<Vec<&str>, EditRefusal> {
    let mut out: Vec<&str> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.len() > LONGEST_LINK || link_target(line).is_none() {
            let shown: String = line.chars().take(80).collect();
            return Err(invalid(format!(
                "{} is not a web address this can save. Write one http or https link a line, with no name or password in it.",
                one_line(&shown)
            )));
        }
        if out.contains(&line) {
            continue;
        }
        if out.len() == MOST_LINKS {
            return Err(invalid(format!(
                "One paste takes up to {MOST_LINKS} links; this one has more."
            )));
        }
        out.push(line);
    }
    if out.is_empty() {
        return Err(invalid("There is no link in it."));
    }
    Ok(out)
}

/// The lists in `folder` that [`paste`] named and that hold exactly `list`, by
/// name. A link is never followed, and no other file is opened. One that
/// cannot be read is an error, not another list; one a load has just taken
/// away is passed over.
fn same_lists(folder: &Path, list: &str) -> Result<Vec<String>, EditRefusal> {
    use std::io::ErrorKind::NotFound;
    let refused = |what: &str, e: std::io::Error| {
        tracing::warn!("{what} could not be read ({}): {e}", folder.display());
        EditRefusal {
            kind: am_server::EditRefusalKind::Failed,
            words: format!("{what} could not be read, so the links were not saved."),
        }
    };
    let unread = |e| refused("The drop folder", e);
    let holds_it = |path: &Path| -> std::io::Result<bool> {
        let meta = std::fs::symlink_metadata(path)?;
        Ok(meta.is_file()
            && meta.len() == list.len() as u64
            && std::fs::read(path)? == list.as_bytes())
    };
    let mut names = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(unread)? {
        let Ok(name) = entry.map_err(unread)?.file_name().into_string() else {
            continue;
        };
        if !is_list_name(&name) {
            continue;
        }
        match holds_it(&folder.join(&name)) {
            Ok(true) => names.push(name),
            Ok(false) => {}
            Err(e) if e.kind() == NotFound => {}
            Err(e) => return Err(refused(&format!("The list {name} in the drop folder"), e)),
        }
    }
    names.sort();
    Ok(names)
}

/// `links-20260102T030405678Z.txt`, as [`paste`] names a list.
fn is_list_name(name: &str) -> bool {
    name.strip_prefix("links-")
        .and_then(|n| n.strip_suffix("Z.txt"))
        .and_then(|n| n.split_once('T'))
        .is_some_and(|(day, time)| {
            let digits = |s: &str, n| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
            digits(day, 8) && digits(time, 9)
        })
}

/// Writes the links of `text` as one `links-<time>.txt` in the drop folder of
/// `source`, which the caller found to be the seat's. A list of the same
/// links that is there without its audit entry is given the entry instead.
pub(crate) fn paste(
    store: &Store,
    layout: &RuntimeLayout,
    by: Actor,
    seat: &Seat,
    source: &str,
    text: &str,
) -> Result<PastedLinksDto, EditRefusal> {
    let links = links_of(text)?;
    let mut list = links.join("\n");
    list.push('\n');
    let _held = one_at_a_time();
    let now = crate::cli::system_clock().now();
    let stamp = now.strftime("%Y%m%dT%H%M%S%3fZ").to_string();
    let file = format!("links-{stamp}.txt");
    let folder = LocalRepository::new(layout, source)
        .drop_folder_made()
        .map_err(|why| not_saved(&file, &why))?;
    let target = |name: &str| format!("{source}/{name}");
    let mut missing = Vec::new();
    for name in same_lists(&folder, &list)? {
        if !recorded(store, layout, PASTED, &target(&name), list.as_bytes())
            .map_err(|why| not_recorded(layout, &name, &why))?
        {
            missing.push(name);
        }
    }
    if missing.is_empty() {
        let top = folder.parent().unwrap_or(&folder).to_path_buf();
        write_once(&top, &folder.join(&file), list.as_bytes())
            .map_err(|why| not_saved(&file, &why))?;
        missing.push(file);
    }
    for name in &missing {
        audit(
            store,
            layout,
            by.clone(),
            PASTED,
            target(name),
            list.as_bytes(),
        )
        .map_err(|why| not_recorded(layout, name, &why))?;
    }
    let file = missing.swap_remove(0);
    let (mut not_allowed, mut cannot_open): (Vec<String>, Vec<String>) = Default::default();
    for at in links.iter().filter_map(|l| link_target(l)) {
        let hosts = if can_allow(&at) {
            &mut not_allowed
        } else {
            &mut cannot_open
        };
        if !allowed(seat, &at) && !hosts.contains(&at.host) {
            hosts.push(at.host);
        }
    }
    Ok(PastedLinksDto {
        file,
        links: links.len() as u32,
        not_allowed,
        cannot_open,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_name_is_kept() {
        for name in ["guide.md", "Guide one (2).pdf", "é.txt"] {
            assert!(plain_name(name), "{name}");
        }
        for name in [
            "", " ", " a.md", "..", ".env", "~a", "a/b", "a\\b", "a\u{0}b",
        ] {
            assert!(!plain_name(name), "{name:?}");
        }
        assert!(!plain_name(&"a".repeat(256)));
    }

    #[test]
    fn a_list_is_known_by_the_name_the_app_gives_it() {
        assert!(is_list_name("links-20260102T030405678Z.txt"));
        for name in [
            "links-of-mine.txt",
            "links-20260102T030405678Z.md",
            "links-20260102T03040567Z.txt",
            "links-2026010aT030405678Z.txt",
            "my-links-20260102T030405678Z.txt",
        ] {
            assert!(!is_list_name(name), "{name}");
        }
    }
}
