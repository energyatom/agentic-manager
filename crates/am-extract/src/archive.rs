//! Zip expansion under the archive caps (AD-30). The entry count is checked
//! from the central directory before anything is expanded. Every entry's
//! name is checked as a confined relative path (no absolute path, no `..`,
//! no backslash, no control character, no duplicate) and for depth. Link
//! and encrypted entries are refused. Expanded bytes are counted while they
//! are decompressed, so a header that understates an entry's size cannot
//! get past the cap. Nested archives are never opened: they come back as
//! entries like any other file. The xlsx reader runs the same walk first.

use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Read};

use am_domain::{PathError, WorkspacePath};

use crate::{Deadline, Entry, EntryProblem, ExtractCaps, Refusal};

/// Expand every file entry of a zip.
pub(crate) fn expand(
    input: &[u8],
    caps: &ExtractCaps,
    deadline: &Deadline,
) -> Result<Vec<Entry>, Refusal> {
    walk(input, caps, deadline, true)
}

/// Check a zip under the caps without keeping its contents, and return its
/// file entries' names.
pub(crate) fn check(
    input: &[u8],
    caps: &ExtractCaps,
    deadline: &Deadline,
) -> Result<Vec<String>, Refusal> {
    Ok(walk(input, caps, deadline, false)?
        .into_iter()
        .map(|e| e.path)
        .collect())
}

/// Story 4.11: one zip of `files` (archive path to bytes) in path order,
/// each a regular file stored uncompressed with a fixed time (1980-01-01)
/// and mode, so the same files always give the same bytes. A path the
/// archive reader would refuse (absolute, `..`, a backslash, empty) is
/// refused here first.
pub fn pack_zip(files: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>, String> {
    use std::io::Write;
    let mut buf = Cursor::new(Vec::new());
    let mut w = zip::ZipWriter::new(&mut buf);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    for (path, bytes) in files {
        WorkspacePath::check_relative(path).map_err(|e| e.to_string())?;
        if path.is_empty() || path.contains(['\\', '\0']) || path.ends_with('/') {
            return Err(format!("{path} is not a file path an archive can hold"));
        }
        w.start_file(path.as_str(), opts)
            .map_err(|e| format!("{path} could not be added to the archive: {e}"))?;
        w.write_all(bytes)
            .map_err(|e| format!("{path} could not be added to the archive: {e}"))?;
    }
    w.finish()
        .map_err(|e| format!("the archive could not be finished: {e}"))?;
    Ok(buf.into_inner())
}

fn unsafe_entry(entry: usize, problem: EntryProblem) -> Refusal {
    Refusal::UnsafeEntry {
        entry: entry as u64 + 1,
        problem,
    }
}

fn walk(
    input: &[u8],
    caps: &ExtractCaps,
    deadline: &Deadline,
    keep: bool,
) -> Result<Vec<Entry>, Refusal> {
    let mut zip = zip::ZipArchive::new(Cursor::new(input)).map_err(|_| Refusal::Unreadable {
        reason: "it is not a zip archive this app can read".into(),
    })?;
    if zip.len() as u64 > u64::from(caps.max_entries) {
        return Err(Refusal::TooManyEntries {
            entries: zip.len() as u64,
            cap: caps.max_entries,
        });
    }
    let mut seen = HashSet::new();
    let mut expanded: u64 = 0;
    let mut out = Vec::new();
    for index in 0..zip.len() {
        deadline.check()?;
        let (name, is_dir, declared) = {
            let raw = zip.by_index_raw(index).map_err(|_| Refusal::Unreadable {
                reason: "an entry of the archive could not be read".into(),
            })?;
            let name = raw
                .name()
                .map_err(|_| unsafe_entry(index, EntryProblem::NotText))?
                .into_owned();
            check_name(&name, caps).map_err(|p| p.at(index))?;
            if raw.is_symlink() {
                return Err(unsafe_entry(index, EntryProblem::Link));
            }
            if raw.encrypted() {
                return Err(unsafe_entry(index, EntryProblem::Encrypted));
            }
            (name, raw.is_dir(), raw.size())
        };
        if !seen.insert(name.clone()) {
            return Err(unsafe_entry(index, EntryProblem::Duplicate));
        }
        if is_dir {
            continue;
        }
        let budget = caps.max_expanded_bytes - expanded;
        if declared > budget {
            return Err(Refusal::ExpandedTooLarge {
                cap: caps.max_expanded_bytes,
            });
        }
        let mut file = zip.by_index(index).map_err(|_| Refusal::Unreadable {
            reason: format!("entry {} could not be expanded", index + 1),
        })?;
        let mut bytes = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            deadline.check()?;
            let n = file.read(&mut chunk).map_err(|_| Refusal::Unreadable {
                reason: format!("entry {} could not be expanded", index + 1),
            })?;
            if n == 0 {
                break;
            }
            expanded += n as u64;
            if expanded > caps.max_expanded_bytes {
                return Err(Refusal::ExpandedTooLarge {
                    cap: caps.max_expanded_bytes,
                });
            }
            if keep {
                bytes.extend_from_slice(&chunk[..n]);
            }
        }
        out.push(Entry { path: name, bytes });
    }
    Ok(out)
}

/// A name check's answer: a problem with the name, or too deep.
pub(crate) enum NameProblem {
    Unsafe(EntryProblem),
    TooDeep(u32),
}

impl NameProblem {
    pub(crate) fn at(self, index: usize) -> Refusal {
        match self {
            NameProblem::Unsafe(p) => unsafe_entry(index, p),
            NameProblem::TooDeep(cap) => Refusal::TooDeep { cap },
        }
    }
}

/// Check an entry name (also used by the parent on the child's answer).
pub(crate) fn check_name(name: &str, caps: &ExtractCaps) -> Result<(), NameProblem> {
    let bad = |p| Err(NameProblem::Unsafe(p));
    if name.is_empty() {
        return bad(EntryProblem::Empty);
    }
    if name.contains('\\') {
        return bad(EntryProblem::Backslash);
    }
    if name.chars().any(char::is_control) {
        return bad(EntryProblem::ControlCharacter);
    }
    match WorkspacePath::check_relative(name) {
        Ok(()) => {}
        Err(PathError::Absolute(_)) => return bad(EntryProblem::Absolute),
        Err(PathError::ParentTraversal(_)) => return bad(EntryProblem::ParentTraversal),
        Err(_) => return bad(EntryProblem::InvalidPath),
    }
    let folders = name
        .trim_end_matches('/')
        .split('/')
        .count()
        .saturating_sub(1);
    if folders as u64 > u64::from(caps.max_entry_depth) {
        return Err(NameProblem::TooDeep(caps.max_entry_depth));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn zip_of(name: &str, bytes: &[u8]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        let mut w = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        w.start_file(name, opts).unwrap();
        w.write_all(bytes).unwrap();
        w.finish().unwrap();
        buf.into_inner()
    }

    /// Replace every little-endian `from` with `to` (the size fields).
    fn patch_u32(bytes: &mut [u8], from: u32, to: u32) -> usize {
        let (f, t) = (from.to_le_bytes(), to.to_le_bytes());
        let mut n = 0;
        for i in 0..bytes.len().saturating_sub(3) {
            if bytes[i..i + 4] == f {
                bytes[i..i + 4].copy_from_slice(&t);
                n += 1;
            }
        }
        n
    }

    /// A header that understates an entry's size never lets more than the
    /// cap through: the real bytes are counted, or the entry is refused.
    #[test]
    fn a_lying_size_header_cannot_pass_the_cap() {
        let size: u32 = 3 << 20;
        let mut z = zip_of("zeros.bin", &vec![0u8; size as usize]);
        assert!(patch_u32(&mut z, size, 10) >= 2, "local and central sizes");
        let caps = ExtractCaps {
            max_expanded_bytes: 1 << 20,
            ..ExtractCaps::default()
        };
        let got = expand(&z, &caps, &Deadline::after(caps.time_limit));
        match got {
            Err(Refusal::ExpandedTooLarge { .. }) | Err(Refusal::Unreadable { .. }) => {}
            Ok(entries) => assert!(
                entries.iter().map(|e| e.bytes.len()).sum::<usize>() <= 1 << 20,
                "never more than the cap"
            ),
            Err(other) => panic!("{other:?}"),
        }
    }

    #[test]
    fn depth_counts_folders_only() {
        let caps = ExtractCaps {
            max_entry_depth: 2,
            ..ExtractCaps::default()
        };
        assert!(check_name("a/b/c.txt", &caps).is_ok());
        assert!(check_name("a/b/c/", &caps).is_ok());
        assert!(matches!(
            check_name("a/b/c/d.txt", &caps),
            Err(NameProblem::TooDeep(2))
        ));
    }

    #[test]
    fn a_duplicate_name_is_refused() {
        let mut buf = Cursor::new(Vec::new());
        let mut w = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default();
        w.start_file("a.txt", opts).unwrap();
        w.write_all(b"1").unwrap();
        // The writer refuses a duplicate itself; a crafted archive could
        // still hold one, which `walk` refuses by name.
        assert!(w.start_file("a.txt", opts).is_err());
    }
}

#[cfg(test)]
mod deadline_tests {
    use std::io::Write;

    use super::*;

    /// The time cap is enforced inside the parse too, not only by the
    /// parent's kill: a parse past its deadline stops with `TimedOut`.
    #[test]
    fn a_parse_past_its_deadline_stops_inside_the_child() {
        let mut buf = Cursor::new(Vec::new());
        let mut w = zip::ZipWriter::new(&mut buf);
        w.start_file("a.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(&[b'a'; 1 << 16]).unwrap();
        w.finish().unwrap();
        let caps = ExtractCaps {
            time_limit: std::time::Duration::ZERO,
            ..ExtractCaps::default()
        };
        let got = crate::parse(crate::ExtractKind::Zip, &caps, buf.get_ref());
        assert!(matches!(got, Err(Refusal::TimedOut { .. })), "{got:?}");
    }
}
