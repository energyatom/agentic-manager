//! Story 5.17: the two files the seat's card makes, both in the project's
//! runtime folder and both by a person alone: the copy of a reference file
//! the app keeps, and a list of pasted links in the drop folder of a Source
//! the seat owns. A file that is there is never written over, no link is
//! followed, and each write has an audit entry that holds none of its text.

use std::path::{Path, PathBuf};

use am_api::{KeptFileDto, PastedLinksDto};
use am_config::Seat;
use am_connectors::LocalRepository;
use am_domain::{Actor, RuntimeLayout};
use am_server::EditRefusal;
use am_store::{Store, WriteCommand};

use crate::access_desk::invalid;
use crate::accounts::one_line;
use crate::import_apply::{copy_new, plain_folder};
use crate::seat_card::{allowed, can_allow, link_target};

/// The most links one paste takes.
const MOST_LINKS: usize = 50;
/// The longest link, in bytes.
const LONGEST_LINK: usize = 2_048;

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
    by: Actor,
    action: &str,
    target: String,
    bytes: &[u8],
) -> Result<(), String> {
    store
        .writer()
        .exec(
            by,
            WriteCommand::Audit {
                action: action.into(),
                target,
                outcome: "ok".into(),
                hash: Some(am_config::sha256_hex(bytes)),
                args: Default::default(),
            },
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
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
/// copy that is there; another one of that name is refused.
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
    let done = KeptFileDto {
        file: name.to_string(),
        size: bytes.len() as u64,
    };
    if let Some((path, size)) = kept(layout, &seat.id, name) {
        let same = size == bytes.len() as u64 && std::fs::read(&path).is_ok_and(|b| b == bytes);
        return if same {
            Ok(done)
        } else {
            Err(invalid(format!(
                "The app already keeps another file named {} for this seat, and never writes over it. Rename the new one, then add it again.",
                one_line(name)
            )))
        };
    }
    let top = layout.knowledge_dir();
    write_once(&top, &layout.knowledge(&seat.id).join(name), bytes)
        .map_err(|why| not_saved(name, &why))?;
    audit(
        store,
        by,
        "knowledge.file-kept",
        format!("{}/{name}", seat.id),
        bytes,
    )
    .map_err(|why| not_recorded(name, &why))?;
    Ok(done)
}

/// The file is there but its audit entry is not: said, never hidden.
fn not_recorded(name: &str, why: &str) -> EditRefusal {
    tracing::warn!("the audit entry of a seat's file could not be written: {why}");
    EditRefusal {
        kind: am_server::EditRefusalKind::Failed,
        words: format!(
            "{} was saved, but the audit log could not be written. Nothing else was changed.",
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

/// Writes the links of `text` as one `links-<time>.txt` in the drop folder of
/// `source`, which the caller found to be the seat's.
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
    let now = crate::cli::system_clock().now();
    let stamp = now.strftime("%Y%m%dT%H%M%S%3fZ").to_string();
    let file = format!("links-{stamp}.txt");
    let folder = LocalRepository::new(layout, source)
        .drop_folder_made()
        .map_err(|why| not_saved(&file, &why))?;
    let top = folder.parent().unwrap_or(&folder).to_path_buf();
    write_once(&top, &folder.join(&file), list.as_bytes()).map_err(|why| not_saved(&file, &why))?;
    audit(
        store,
        by,
        "inbox.links-pasted",
        format!("{source}/{file}"),
        list.as_bytes(),
    )
    .map_err(|why| not_recorded(&file, &why))?;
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
}
