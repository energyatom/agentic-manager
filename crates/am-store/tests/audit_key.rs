//! Story 5.47 (owner, 2026-12-31): the audit log names a target by a keyed
//! hash (HMAC-SHA256) under a random key of the project, kept in its runtime
//! folder with mode 600 and never in the log.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use am_domain::RuntimeLayout;
use am_store::audit_key::AuditKey;

/// The runtime folder of a project of its own in `root`.
fn layout(root: &Path, name: &str) -> RuntimeLayout {
    let layout = RuntimeLayout::at(root.join(name));
    std::fs::create_dir(layout.dir()).unwrap();
    layout
}

fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777
}

/// A key file holding `bytes`, with `mode`.
fn put_key(layout: &RuntimeLayout, bytes: &[u8], mode: u32) {
    let path = layout.audit_target_key();
    std::fs::write(&path, bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// RFC 4231, test cases 1 and 2. HMAC fills a short key with zeros, so the
/// RFC's keys with zeros up to 32 bytes give the RFC's answers.
#[test]
fn the_tag_is_hmac_sha256() {
    let dir = tempfile::tempdir().unwrap();
    for (name, key, data, want) in [
        (
            "one",
            &[0x0b; 20][..],
            "Hi There",
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
        ),
        (
            "two",
            b"Jefe",
            "what do ya want for nothing?",
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
        ),
    ] {
        let at = layout(dir.path(), name);
        let mut bytes = key.to_vec();
        bytes.resize(32, 0);
        put_key(&at, &bytes, 0o600);
        assert_eq!(AuditKey::open(&at).unwrap().tag(data), want, "case {name}");
    }
}

/// Story 5.55: content written in pieces has the hash of the whole, the one
/// a kept file's entry has.
#[test]
fn content_in_pieces_has_the_hash_of_the_whole() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let key = AuditKey::open(&layout(dir.path(), "p")).unwrap();
    let content = vec![0xc3; 200];
    for size in [1, 63, 64, 65, 200] {
        let mut tagger = key.content_tagger();
        for piece in content.chunks(size) {
            tagger.write_all(piece).unwrap();
        }
        let tag = tagger.finish();
        assert_eq!(tag.as_str(), key.tag_content(&content), "pieces of {size}");
    }
    let empty = key.content_tagger().finish();
    assert_eq!(empty.as_str(), key.tag_content(b""));
}

/// Made once, owner-only, alone in the folder; the same key from then on.
#[test]
fn a_projects_key_is_made_once_and_owner_only() {
    let dir = tempfile::tempdir().unwrap();
    let at = layout(dir.path(), "p");
    let path = at.audit_target_key();
    assert_eq!(path.parent(), Some(at.dir()));
    let first = AuditKey::open(&at).unwrap().tag("s1/a.md");
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!((bytes.len(), mode(&path)), (32, 0o600));
    assert_eq!(AuditKey::open(&at).unwrap().tag("s1/a.md"), first);
    assert_ne!(AuditKey::open(&at).unwrap().tag("s1/b.md"), first);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let there = std::fs::read_dir(at.dir()).unwrap().count();
    assert_eq!(there, 1, "nothing else is left in the folder");
}

#[test]
fn two_projects_have_different_keys() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (layout(dir.path(), "a"), layout(dir.path(), "b"));
    let tag = |at: &RuntimeLayout| AuditKey::open(at).unwrap().tag("s1/a.md");
    assert_ne!(tag(&a), tag(&b));
    let key = |at: &RuntimeLayout| std::fs::read(at.audit_target_key()).unwrap();
    assert_ne!(key(&a), key(&b));
}

#[test]
fn keys_asked_for_at_once_are_one_key() {
    let dir = tempfile::tempdir().unwrap();
    let at = layout(dir.path(), "p");
    let mut tags: Vec<String> = std::thread::scope(|s| {
        let asked: Vec<_> = (0..8)
            .map(|_| s.spawn(|| AuditKey::open(&at).unwrap().tag("s1/a.md")))
            .collect();
        asked.into_iter().map(|t| t.join().unwrap()).collect()
    });
    tags.dedup();
    assert_eq!(tags.len(), 1);
}

/// A key others can read, a cut one and a link are refused by the file's
/// name alone, and nothing is put in their place.
#[test]
fn a_key_that_is_not_right_is_refused_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes, bits) in [
        ("loose", vec![7u8; 32], 0o644),
        ("short", vec![7u8; 31], 0o600),
        ("long", vec![7u8; 33], 0o600),
        ("empty", vec![], 0o600),
    ] {
        let at = layout(dir.path(), name);
        put_key(&at, &bytes, bits);
        let path = at.audit_target_key();
        let e = AuditKey::open(&at).expect_err(name).to_string();
        assert!(e.contains(&path.display().to_string()), "{name}: {e}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{name}");
        assert_eq!(mode(&path), bits, "{name}");
    }
    let at = layout(dir.path(), "link");
    let outside = dir.path().join("outside");
    std::fs::write(&outside, [7u8; 32]).unwrap();
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&outside, at.audit_target_key()).unwrap();
    AuditKey::open(&at).expect_err("a link");
}

#[test]
fn debug_does_not_show_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let at = layout(dir.path(), "p");
    put_key(&at, &[0xab; 32], 0o600);
    let shown = format!("{:?}", AuditKey::open(&at).unwrap());
    assert_eq!(shown, "AuditKey(<redacted>)");
}
