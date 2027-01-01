//! RULE-15 trust test (story 3.2, AD-13): owner-only start. The server
//! refuses to start, in words naming the path and the `chmod`, when the
//! app data dir or the open project's runtime folder is not 0700, or a file
//! in either is not 0600 (2.12's owner-only check, extended to the runtime
//! folder and the `serving` records). `am_app::serving::owner_only_at_start`
//! is the check `agentic serve` runs before it binds. Rows: "Loose app
//! data", "Loose runtime folder". Written first.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use am_app::runtime::Places;
use am_app::serving::{owner_only_at_start, write_cli_token};
use am_domain::RuntimeLayout;

#[path = "../../../am-app/tests/support/pasted.rs"]
mod pasted;
use pasted::{CONTROL_NAMES, ODD_NAMES, assert_suggests};

fn chmod(p: &Path, mode: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

struct Env {
    dir: tempfile::TempDir,
    places: Places,
    runtime: RuntimeLayout,
}

/// An owner-only app data dir (with a `serving` folder and a token file)
/// and an owner-only runtime folder holding a 0600 file.
fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let places = Places::under(&dir.path().join("support"), &dir.path().join("home"));
    let server = am_server::AppState::new(1);
    write_cli_token(&places, 4242, &server.cli_token()).unwrap();
    let rt = dir.path().join("rt");
    std::fs::create_dir_all(&rt).unwrap();
    chmod(&rt, 0o700);
    let runtime = RuntimeLayout::at(rt);
    std::fs::write(runtime.serve_port(), "1\n").unwrap();
    chmod(&runtime.serve_port(), 0o600);
    Env {
        dir,
        places,
        runtime,
    }
}

fn refused(e: &Env, path: &Path, chmod_words: &str) {
    let err = owner_only_at_start(&e.places, Some(&e.runtime))
        .expect_err("the server must not start")
        .to_string();
    assert!(
        err.contains(&path.display().to_string()),
        "names the path {}: {err}",
        path.display()
    );
    assert!(
        err.contains(&format!("{chmod_words} {}", path.display())),
        "names `{chmod_words} {}`: {err}",
        path.display()
    );
}

/// The owner-only case starts (so the refusals below are about the modes).
#[test]
fn owner_only_folders_and_files_start() {
    let e = env();
    owner_only_at_start(&e.places, Some(&e.runtime)).unwrap();
    owner_only_at_start(&e.places, None).unwrap();
    let _ = &e.dir;
}

/// Loose app data: the app data dir at 0755 refuses the start, worded with
/// `chmod 700 <dir>`.
#[test]
fn a_loose_app_data_dir_refuses_the_start() {
    let e = env();
    chmod(&e.places.app_data, 0o755);
    refused(&e, &e.places.app_data, "chmod 700");
    // Also with no project open.
    assert!(owner_only_at_start(&e.places, None).is_err());
}

/// Loose app data: a token file at 0644 (from an earlier launch, or this
/// one loosened) refuses the start, worded with `chmod 600 <file>`.
#[test]
fn a_loose_token_file_refuses_the_start() {
    let e = env();
    let token = e.places.user.cli_token(4242);
    assert!(token.exists());
    chmod(&token, 0o644);
    refused(&e, &token, "chmod 600");
}

/// Loose app data: the `serving` folder at 0755 refuses the start.
#[test]
fn a_loose_serving_folder_refuses_the_start() {
    let e = env();
    let serving = e.places.user.serving_dir();
    chmod(&serving, 0o755);
    refused(&e, &serving, "chmod 700");
}

/// Loose runtime folder: the project's runtime folder at 0755 refuses the
/// start, worded with `chmod 700 <folder>`.
#[test]
fn a_loose_runtime_folder_refuses_the_start() {
    let e = env();
    chmod(e.runtime.dir(), 0o755);
    refused(&e, e.runtime.dir(), "chmod 700");
}

/// Loose runtime folder: a file in it at 0644 refuses the start, worded
/// with `chmod 600 <file>`.
#[test]
fn a_loose_file_in_the_runtime_folder_refuses_the_start() {
    let e = env();
    chmod(&e.runtime.serve_port(), 0o644);
    refused(&e, &e.runtime.serve_port(), "chmod 600");
}

// ------------------------------------------- review patch round 1 (P1)

/// A 0700 folder (and its parents, 0700) under `root`.
fn private_dirs(root: &Path, rel: &str) -> std::path::PathBuf {
    let mut p = root.to_path_buf();
    for part in rel.split('/') {
        p = p.join(part);
        if !p.exists() {
            std::fs::create_dir(&p).unwrap();
        }
        chmod(&p, 0o700);
    }
    p
}

/// A file at `mode`.
fn file_at(path: &Path, mode: u32) {
    std::fs::write(path, "x\n").unwrap();
    chmod(path, mode);
}

/// P1: a 0644 file two levels deep in the app data dir refuses the start,
/// worded with its path and `chmod 600 <file>` (the walk is recursive).
#[test]
fn a_loose_file_two_levels_deep_in_app_data_refuses_the_start() {
    let e = env();
    let deep = private_dirs(&e.places.app_data, "one/two");
    let file = deep.join("record");
    file_at(&file, 0o644);
    refused(&e, &file, "chmod 600");
}

/// P1: a 0644 file two levels deep in the runtime folder refuses the start.
#[test]
fn a_loose_file_two_levels_deep_in_the_runtime_folder_refuses_the_start() {
    let e = env();
    let deep = private_dirs(e.runtime.dir(), "one/two");
    let file = deep.join("record");
    file_at(&file, 0o644);
    refused(&e, &file, "chmod 600");
}

/// P1: a 0755 subfolder of the app data dir refuses the start, worded with
/// `chmod 700 <folder>`.
#[test]
fn a_loose_subfolder_of_app_data_refuses_the_start() {
    let e = env();
    let sub = private_dirs(&e.places.app_data, "one");
    chmod(&sub, 0o755);
    refused(&e, &sub, "chmod 700");
}

/// P1: a 0755 subfolder two levels deep in the runtime folder refuses the
/// start.
#[test]
fn a_loose_subfolder_of_the_runtime_folder_refuses_the_start() {
    let e = env();
    let sub = private_dirs(e.runtime.dir(), "one/two");
    chmod(&sub, 0o755);
    refused(&e, &sub, "chmod 700");
}

/// P1: a symlink anywhere inside the app data dir or the runtime folder
/// refuses the start, in words naming it (even one pointing at a 0600
/// file).
#[test]
fn a_symlink_inside_refuses_the_start() {
    for in_runtime in [false, true] {
        let e = env();
        let target = e.dir.path().join("elsewhere");
        file_at(&target, 0o600);
        let root = if in_runtime {
            e.runtime.dir().to_path_buf()
        } else {
            e.places.app_data.clone()
        };
        let link = private_dirs(&root, "one").join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let err = owner_only_at_start(&e.places, Some(&e.runtime))
            .expect_err("a symlink inside must refuse the start")
            .to_string();
        assert!(
            err.contains(&link.display().to_string()),
            "names the link {}: {err}",
            link.display()
        );
    }
}

/// P1: a clean nested tree (folders 0700, files 0600 at every depth) starts,
/// and a missing app data dir or runtime folder is still accepted.
#[test]
fn a_clean_nested_tree_and_missing_folders_start() {
    let e = env();
    for root in [e.places.app_data.clone(), e.runtime.dir().to_path_buf()] {
        let deep = private_dirs(&root, "one/two/three");
        file_at(&deep.join("record"), 0o600);
        file_at(&root.join("one").join("other"), 0o600);
    }
    owner_only_at_start(&e.places, Some(&e.runtime)).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let places = Places::under(&dir.path().join("support"), &dir.path().join("home"));
    let missing = RuntimeLayout::at(dir.path().join("rt"));
    owner_only_at_start(&places, Some(&missing)).unwrap();
}

// ------------------------------------------------ story 12.33 (DR-587)

fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o7777
}

/// The drop folder of a Source in `e`'s runtime folder, owner-only.
fn drop_folder(e: &Env) -> std::path::PathBuf {
    private_dirs(e.runtime.dir(), "drop/source-1");
    e.runtime.drop("source-1")
}

/// Story 12.33: a person's own files in a drop folder are made owner-only at
/// the start, which then goes on. Rights are only taken away, and the bytes,
/// the name and the time stay.
#[test]
fn a_loose_file_in_a_drop_folder_is_made_owner_only_and_starts() {
    let e = env();
    let folder = drop_folder(&e);
    let rows = [
        ("copied.txt", 0o644, 0o600),
        ("shared.txt", 0o666, 0o600),
        ("read-only.txt", 0o444, 0o400),
        ("program", 0o755, 0o700),
        (".hidden", 0o644, 0o600),
        ("private.txt", 0o600, 0o600),
    ];
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    for (name, loose, _) in rows {
        let path = folder.join(name);
        std::fs::write(&path, name).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(old).unwrap();
        chmod(&path, loose);
    }
    let modified = |name: &str| {
        std::fs::metadata(folder.join(name))
            .unwrap()
            .modified()
            .unwrap()
    };
    let before = rows.map(|(name, ..)| modified(name));

    owner_only_at_start(&e.places, Some(&e.runtime)).unwrap();

    for ((name, loose, want), before) in rows.into_iter().zip(before) {
        let path = folder.join(name);
        assert_eq!(mode(&path), want, "{name} was {loose:o}");
        assert_eq!(std::fs::read(&path).unwrap(), name.as_bytes());
        assert_eq!(modified(name), before, "{name}");
    }
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), rows.len());
}

/// Story 12.33: only files directly in a Source's drop folder (and, story
/// 12.34, its archive folder; story 12.37, `drop/` itself) are changed. A
/// loose file anywhere else, in a folder inside one (a load never enters or
/// makes one), or under a `drop` folder that is not the runtime folder's own
/// is refused as before, and left as it is.
#[test]
fn a_loose_file_beside_a_drop_folder_still_refuses_the_start() {
    for place in [
        "drop/source-1/inner",
        "drop-archive",
        "drop-archive/source-1/inner",
        "records",
        "records/source-1",
        "one/drop",
        "one/drop/source-1",
    ] {
        let e = env();
        drop_folder(&e);
        let file = private_dirs(e.runtime.dir(), place).join("copied.txt");
        file_at(&file, 0o644);
        refused(&e, &file, "chmod 600");
        assert_eq!(mode(&file), 0o644, "{place}");
    }
    // The app data dir has no drop folders.
    for place in ["drop", "drop/source-1"] {
        let e = env();
        let file = private_dirs(&e.places.app_data, place).join("copied.txt");
        file_at(&file, 0o644);
        refused(&e, &file, "chmod 600");
        assert_eq!(mode(&file), 0o644, "{place}");
    }
}

/// Story 12.33: a loose drop folder is refused as before.
#[test]
fn a_loose_drop_folder_still_refuses_the_start() {
    let e = env();
    let folder = drop_folder(&e);
    let file = folder.join("copied.txt");
    file_at(&file, 0o644);
    chmod(&folder, 0o755);
    refused(&e, &folder, "chmod 700");
    assert_eq!(mode(&folder), 0o755);
    assert_eq!(mode(&file), 0o644);
}

/// Story 12.33: a symbolic link in a drop folder is refused as before, and
/// the file it points at keeps its mode.
#[test]
fn a_symlink_in_a_drop_folder_still_refuses_the_start() {
    let e = env();
    let target = e.dir.path().join("elsewhere");
    file_at(&target, 0o644);
    let link = drop_folder(&e).join("link.txt");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    refused(&e, &link, "rm");
    assert_eq!(mode(&target), 0o644);
}

/// Story 12.33: a file with a second name shares its mode with that name,
/// which can lie outside the runtime folder, so it is refused as before.
#[test]
fn a_loose_hard_link_in_a_drop_folder_still_refuses_the_start() {
    let e = env();
    let other = e.dir.path().join("elsewhere");
    file_at(&other, 0o644);
    let linked = drop_folder(&e).join("linked.txt");
    std::fs::hard_link(&other, &linked).unwrap();
    refused(&e, &linked, "chmod 600");
    assert_eq!(mode(&other), 0o644);
}

/// Story 12.33: a file whose mode cannot be changed (locked in the Finder)
/// is refused in words that say so.
#[cfg(target_os = "macos")]
#[test]
fn a_file_whose_mode_cannot_be_changed_still_refuses_the_start() {
    let e = env();
    let file = drop_folder(&e).join("locked.txt");
    file_at(&file, 0o644);
    let chflags = |flag: &str| {
        let ran = std::process::Command::new("/usr/bin/chflags")
            .arg(flag)
            .arg(&file)
            .status()
            .unwrap();
        assert!(ran.success(), "chflags {flag}");
    };
    chflags("uchg");
    let result = owner_only_at_start(&e.places, Some(&e.runtime));
    chflags("nouchg");
    let err = result.expect_err("the server must not start").to_string();
    assert!(
        err.contains(&format!("chmod 600 {}", file.display())),
        "{err}"
    );
    assert!(err.contains("could not change that"), "{err}");
    assert_eq!(mode(&file), 0o644);
}

// ------------------------------------------------ story 12.37 (DR-596)

/// Story 12.37: a loose file directly in `drop/`, such as the one Finder
/// writes when a person opens the folder, is made owner-only at the start,
/// whatever its name, and the start goes on. Rights are only taken away, and
/// the bytes, the name and the time stay.
#[test]
fn a_loose_file_directly_in_drop_is_made_owner_only_and_starts() {
    let e = env();
    drop_folder(&e);
    let drops = e.runtime.drops();
    let rows = [
        (".DS_Store", 0o644, 0o600),
        ("copied.txt", 0o666, 0o600),
        ("read-only.txt", 0o444, 0o400),
        ("program", 0o755, 0o700),
        ("private.txt", 0o600, 0o600),
    ];
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    for (name, loose, _) in rows {
        let path = drops.join(name);
        std::fs::write(&path, name).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(old).unwrap();
        chmod(&path, loose);
    }

    owner_only_at_start(&e.places, Some(&e.runtime)).unwrap();

    for (name, loose, want) in rows {
        let path = drops.join(name);
        assert_eq!(mode(&path), want, "{name} was {loose:o}");
        assert_eq!(std::fs::read(&path).unwrap(), name.as_bytes());
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(modified, old, "{name}");
    }
    // The files and the Source's folder: nothing added, nothing removed.
    let entries = std::fs::read_dir(&drops).unwrap().count();
    assert_eq!(entries, rows.len() + 1);
}

/// Story 12.37: directly in `drop/`, a symbolic link, a loose hard link to a
/// file elsewhere and a loose folder are refused as before, as is a loose
/// `drop/` itself, and nothing's mode changes.
#[test]
fn links_and_loose_folders_directly_in_drop_still_refuse_the_start() {
    let e = env();
    drop_folder(&e);
    let drops = e.runtime.drops();
    let target = e.dir.path().join("elsewhere");
    file_at(&target, 0o644);
    let link = drops.join("link.txt");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    refused(&e, &link, "rm");
    assert_eq!(mode(&target), 0o644);
    std::fs::remove_file(&link).unwrap();

    std::fs::hard_link(&target, &link).unwrap();
    refused(&e, &link, "chmod 600");
    assert_eq!(mode(&target), 0o644);
    std::fs::remove_file(&link).unwrap();

    let folder = private_dirs(&drops, "source-2");
    chmod(&folder, 0o755);
    refused(&e, &folder, "chmod 700");
    assert_eq!(mode(&folder), 0o755);
    chmod(&folder, 0o700);

    let file = drops.join(".DS_Store");
    file_at(&file, 0o644);
    chmod(&drops, 0o755);
    refused(&e, &drops, "chmod 700");
    assert_eq!(mode(&drops), 0o755);
    assert_eq!(mode(&file), 0o644);
}

// ------------------------------------------------ story 12.44 (DR-623)

/// The file that Finder writes into a folder a person opens.
const FINDER: &str = ".DS_Store";

/// The two places of story 12.44, owner-only: `drop-archive/` and the
/// runtime folder itself.
fn finder_places(e: &Env) -> [std::path::PathBuf; 2] {
    private_dirs(e.runtime.dir(), "drop-archive");
    [e.runtime.drop_archives(), e.runtime.dir().to_path_buf()]
}

/// Story 12.44: a loose `.DS_Store` directly in `drop-archive/` or in the
/// runtime folder is made owner-only at the start, which then goes on.
/// Rights are only taken away, and the bytes and the time stay.
#[test]
fn a_loose_finder_file_in_the_archive_or_runtime_folder_is_made_owner_only_and_starts() {
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    for place in 0..2 {
        for (loose, want) in [
            (0o644, 0o600),
            (0o640, 0o600),
            (0o602, 0o600),
            (0o666, 0o600),
            (0o444, 0o400),
        ] {
            let e = env();
            let folder = &finder_places(&e)[place];
            let before = std::fs::read_dir(folder).unwrap().count();
            let path = folder.join(FINDER);
            std::fs::write(&path, "finder").unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(old).unwrap();
            chmod(&path, loose);

            owner_only_at_start(&e.places, Some(&e.runtime)).unwrap();

            let row = format!("{} was {loose:o}", path.display());
            assert_eq!(mode(&path), want, "{row}");
            assert_eq!(std::fs::read(&path).unwrap(), b"finder", "{row}");
            let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
            assert_eq!(modified, old, "{row}");
            assert_eq!(std::fs::read_dir(folder).unwrap().count(), before + 1);
        }
    }
}

/// Story 12.44: in the same two places a loose file with any other name is
/// refused as before and left as it is: the runtime folder also holds the
/// database and the audit key. A Finder file beside it changes nothing.
#[test]
fn a_loose_file_with_any_other_name_there_still_refuses_the_start() {
    let layout = RuntimeLayout::at("rt".into());
    let named = |path: std::path::PathBuf| path.file_name().unwrap().to_str().unwrap().to_string();
    let names = [
        named(layout.state_db()),
        named(layout.audit_target_key()),
        "state.db-wal".into(),
        "copied.txt".into(),
        ".ds_store".into(),
        ".DS_STORE".into(),
        "DS_Store".into(),
        "._.DS_Store".into(),
        ".DS_Store ".into(),
        ".DS_Store.txt".into(),
    ];
    for name in names {
        for place in 0..2 {
            let e = env();
            let path = finder_places(&e)[place].join(&name);
            file_at(&path, 0o644);
            let words = owner_only_at_start(&e.places, Some(&e.runtime))
                .expect_err("the server must not start")
                .to_string();
            assert_suggests(&words, &["chmod", "600"], &path, &[]);
            assert_eq!(mode(&path), 0o644, "{}", path.display());
        }
    }
    let e = env();
    finder_places(&e);
    file_at(&e.runtime.dir().join(FINDER), 0o644);
    file_at(&e.runtime.state_db(), 0o644);
    refused(&e, &e.runtime.state_db(), "chmod 600");
    assert_eq!(mode(&e.runtime.state_db()), 0o644);
}

/// Story 12.44: a loose `.DS_Store` anywhere else is refused as before, and
/// left as it is. The app data folder has none of these places.
#[test]
fn a_loose_finder_file_in_any_other_folder_still_refuses_the_start() {
    for place in [
        "records",
        "records/source-1",
        "logs",
        "backups/daily",
        "one/drop-archive",
        "drop/source-1/inner",
        "drop-archive/source-1/inner",
    ] {
        let e = env();
        let file = private_dirs(e.runtime.dir(), place).join(FINDER);
        file_at(&file, 0o644);
        refused(&e, &file, "chmod 600");
        assert_eq!(mode(&file), 0o644, "{place}");
    }
    for place in ["", "serving", "drop-archive"] {
        let e = env();
        let folder = match place {
            "" => e.places.app_data.clone(),
            place => private_dirs(&e.places.app_data, place),
        };
        let file = folder.join(FINDER);
        file_at(&file, 0o644);
        refused(&e, &file, "chmod 600");
        assert_eq!(mode(&file), 0o644, "app data, {place}");
    }
}

/// Story 12.44: under the name `.DS_Store`, a symbolic link, a loose hard
/// link to a file elsewhere, a loose folder and a FIFO are refused as before
/// in the two places, and nothing's mode changes.
#[test]
fn a_finder_name_that_is_not_one_plain_file_still_refuses_the_start() {
    for place in 0..2 {
        let e = env();
        let folder = &finder_places(&e)[place];
        let path = folder.join(FINDER);
        let target = e.dir.path().join("elsewhere");
        file_at(&target, 0o644);
        std::os::unix::fs::symlink(&target, &path).unwrap();
        refused(&e, &path, "rm");
        assert_eq!(mode(&target), 0o644);
        std::fs::remove_file(&path).unwrap();

        std::fs::hard_link(&target, &path).unwrap();
        refused(&e, &path, "chmod 600");
        assert_eq!(mode(&target), 0o644);
        std::fs::remove_file(&path).unwrap();

        std::fs::create_dir(&path).unwrap();
        chmod(&path, 0o755);
        refused(&e, &path, "chmod 700");
        assert_eq!(mode(&path), 0o755);
        // Inside a folder of that name it is another place. (Any folder in
        // `drop-archive/` is a Source's, whose files story 12.34 repairs.)
        if folder == e.runtime.dir() {
            chmod(&path, 0o700);
            let inner = path.join(FINDER);
            file_at(&inner, 0o644);
            refused(&e, &inner, "chmod 600");
            assert_eq!(mode(&inner), 0o644);
        }
        std::fs::remove_dir_all(&path).unwrap();

        let made = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(made.unwrap().success());
        chmod(&path, 0o644);
        refused(&e, &path, "chmod 600");
        assert_eq!(mode(&path), 0o644);
    }
}

/// Story 12.44: when one of the two folders is itself loose, the start is
/// refused for the folder, and the Finder file in it stays as it is.
#[test]
fn a_finder_file_in_a_loose_folder_is_not_changed() {
    for place in 0..2 {
        let e = env();
        let folder = &finder_places(&e)[place];
        let file = folder.join(FINDER);
        file_at(&file, 0o644);
        chmod(folder, 0o755);
        refused(&e, folder, "chmod 700");
        assert_eq!(mode(folder), 0o755);
        assert_eq!(mode(&file), 0o644);
    }
}

// ------------------------------------------------ story 12.34 (DR-590)

/// The archive folder of the Source of [`drop_folder`], owner-only.
fn archive_folder(e: &Env) -> std::path::PathBuf {
    private_dirs(e.runtime.dir(), "drop-archive/source-1");
    e.runtime.drop_archive("source-1")
}

/// The hidden name a load gives a file while it moves it.
fn aside(e: &Env) -> std::path::PathBuf {
    drop_folder(e).join(format!(".loaded-{}", "a1".repeat(32)))
}

/// Story 12.34: a file archived with a loose mode before this story is made
/// owner-only at the start, which then goes on.
#[test]
fn a_loose_file_in_an_archive_folder_is_made_owner_only_and_starts() {
    let e = env();
    let folder = archive_folder(&e);
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let rows = [
        ("copied.txt", 0o644, 0o600),
        ("read-only.txt", 0o444, 0o400),
        ("private.txt", 0o600, 0o600),
    ];
    for (name, loose, _) in rows {
        let path = folder.join(name);
        std::fs::write(&path, name).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(old).unwrap();
        chmod(&path, loose);
    }

    owner_only_at_start(&e.places, Some(&e.runtime)).unwrap();

    for (name, loose, want) in rows {
        let path = folder.join(name);
        assert_eq!(mode(&path), want, "{name} was {loose:o}");
        assert_eq!(std::fs::read(&path).unwrap(), name.as_bytes());
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(modified, old, "{name}");
    }
}

/// Story 12.34: in an archive folder a symbolic link, a loose hard link to a
/// file elsewhere and a loose folder are refused as before, and the file
/// each leads to keeps its mode.
#[test]
fn links_and_a_loose_archive_folder_still_refuse_the_start() {
    let e = env();
    let target = e.dir.path().join("elsewhere");
    file_at(&target, 0o644);
    let link = archive_folder(&e).join("link.txt");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    refused(&e, &link, "rm");
    std::fs::remove_file(&link).unwrap();

    std::fs::hard_link(&target, &link).unwrap();
    refused(&e, &link, "chmod 600");
    assert_eq!(mode(&target), 0o644);
    std::fs::remove_file(&link).unwrap();

    let folder = archive_folder(&e);
    chmod(&folder, 0o755);
    refused(&e, &folder, "chmod 700");
    assert_eq!(mode(&folder), 0o755);
}

/// Story 12.34: a crash between the hard link and the removal leaves a file
/// under the hidden name and its new one, in the archive or (put back) in
/// the drop folder. The next start leaves the one whole copy, owner-only.
#[test]
fn a_move_cut_in_half_leaves_one_owner_only_copy() {
    for loose in [0o644, 0o600] {
        for archived in [true, false] {
            let e = env();
            let hidden = aside(&e);
            file_at(&hidden, loose);
            let folder = if archived {
                archive_folder(&e)
            } else {
                drop_folder(&e)
            };
            let kept = folder.join("copied.txt");
            std::fs::hard_link(&hidden, &kept).unwrap();

            owner_only_at_start(&e.places, Some(&e.runtime)).unwrap();

            let row = format!("mode {loose:o}, archived {archived}");
            assert!(!hidden.exists(), "{row}");
            assert_eq!(std::fs::read(&kept).unwrap(), b"x\n", "{row}");
            assert_eq!(mode(&kept), 0o600, "{row}");
        }
    }
}

/// Story 12.34: only a move's own two names are told apart. A hidden name
/// whose other name lies elsewhere, one of three names, and a second name
/// that is not a move's are left as they are, and refused when loose.
#[test]
fn a_hard_link_the_app_did_not_make_is_left_and_refused() {
    // The other name is outside the runtime folder.
    let e = env();
    let outside = e.dir.path().join("elsewhere");
    file_at(&outside, 0o644);
    let hidden = aside(&e);
    std::fs::hard_link(&outside, &hidden).unwrap();
    refused(&e, &hidden, "chmod 600");
    assert_eq!(mode(&outside), 0o644);

    // The other name is another Source's.
    let e = env();
    let hidden = aside(&e);
    file_at(&hidden, 0o600);
    let other = private_dirs(e.runtime.dir(), "drop-archive/source-2").join("copied.txt");
    std::fs::hard_link(&hidden, &other).unwrap();
    owner_only_at_start(&e.places, Some(&e.runtime)).unwrap();
    assert!(hidden.exists() && other.exists());

    // A third name.
    let e = env();
    let hidden = aside(&e);
    file_at(&hidden, 0o644);
    let archived = archive_folder(&e).join("copied.txt");
    std::fs::hard_link(&hidden, &archived).unwrap();
    std::fs::hard_link(&hidden, e.dir.path().join("third")).unwrap();
    assert!(owner_only_at_start(&e.places, Some(&e.runtime)).is_err());
    assert!(hidden.exists());
    assert_eq!(mode(&archived), 0o644);

    // Not a move's name.
    let e = env();
    let named = drop_folder(&e).join(".loaded-notes");
    file_at(&named, 0o644);
    std::fs::hard_link(&named, archive_folder(&e).join("copied.txt")).unwrap();
    assert!(owner_only_at_start(&e.places, Some(&e.runtime)).is_err());
    assert!(named.exists());
    assert_eq!(mode(&named), 0o644);
}

/// Story 12.34: no name is removed in or beside a folder that others can
/// enter or that is a link; the start is refused for the folder, as before.
#[test]
fn a_move_cut_in_half_is_left_in_a_loose_or_linked_folder() {
    let half = |e: &Env| {
        let hidden = aside(e);
        file_at(&hidden, 0o600);
        let kept = archive_folder(e).join("copied.txt");
        std::fs::hard_link(&hidden, &kept).unwrap();
        (hidden, kept)
    };
    for place in ["", "drop", "drop/source-1", "drop-archive/source-1"] {
        let e = env();
        let (hidden, kept) = half(&e);
        let folder = match place {
            "" => e.runtime.dir().to_path_buf(),
            place => e.runtime.dir().join(place),
        };
        chmod(&folder, 0o755);
        refused(&e, &folder, "chmod 700");
        assert!(hidden.exists() && kept.exists(), "{place}");
    }
    for place in ["drop", "drop/source-1", "drop-archive/source-1"] {
        let e = env();
        let (hidden, kept) = half(&e);
        let folder = e.runtime.dir().join(place);
        let moved = e.dir.path().join("elsewhere");
        std::fs::rename(&folder, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &folder).unwrap();
        refused(&e, &folder, "rm");
        assert!(hidden.exists() && kept.exists(), "{place}");
    }
}

/// Story 12.34: a hidden file with one name (a crash before the hard link)
/// is the only copy, so it stays; it is made owner-only like any other.
#[test]
fn a_hidden_file_with_one_name_is_never_removed() {
    let e = env();
    let hidden = aside(&e);
    file_at(&hidden, 0o644);
    archive_folder(&e);
    owner_only_at_start(&e.places, Some(&e.runtime)).unwrap();
    assert_eq!(std::fs::read(&hidden).unwrap(), b"x\n");
    assert_eq!(mode(&hidden), 0o600);
}

/// Story 12.43 (DR-622): whatever a file or a folder is called, the command
/// that the refused start suggests is that command and exactly that one
/// path. For a name with a control character there is no command, and the
/// name is shown with that character escaped.
#[test]
fn the_suggested_command_takes_any_name_as_one_argument() {
    for name in ODD_NAMES.into_iter().chain(CONTROL_NAMES) {
        let refused = |e: &Env| {
            let refused = owner_only_at_start(&e.places, Some(&e.runtime));
            refused.expect_err("the server must not start").to_string()
        };
        let e = env();
        let path = e.runtime.dir().join(name);
        file_at(&path, 0o644);
        assert_suggests(&refused(&e), &["chmod", "600"], &path, &[]);

        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(e.dir.path(), &path).unwrap();
        assert_suggests(&refused(&e), &["rm"], &path, &[]);

        // A loose folder; one that cannot be read; one whose entries cannot
        // be looked at; and one that cannot be looked at itself.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        chmod(&path, 0o755);
        assert_suggests(&refused(&e), &["chmod", "700"], &path, &[]);
        chmod(&path, 0o000);
        assert_suggests(&refused(&e), &["chmod", "700"], &path, &[]);
        chmod(&path, 0o700);
        let inner = path.join(name);
        file_at(&inner, 0o600);
        chmod(&path, 0o600);
        let words = refused(&e);
        chmod(&path, 0o700);
        assert!(words.contains("cannot be checked"), "{words}");
        assert_suggests(&words, &["chmod", "600"], &inner, &[]);
        assert_suggests(&words, &["chmod", "700"], &inner, &[]);

        let parent = private_dirs(e.dir.path(), "parent");
        let e = Env {
            runtime: RuntimeLayout::at(parent.join(name)),
            ..e
        };
        chmod(&parent, 0o000);
        let words = refused(&e);
        chmod(&parent, 0o700);
        assert!(words.contains("cannot be checked"), "{words}");
        assert_suggests(&words, &["chmod", "700"], e.runtime.dir(), &[]);
    }
}

/// P1: a metadata error other than "not found" is refused, not taken for a
/// missing folder: the app data dir cannot be looked at because its parent
/// denies search.
#[test]
fn an_unreadable_app_data_dir_refuses_the_start() {
    let e = env();
    let parent = e.places.app_data.parent().unwrap().to_path_buf();
    chmod(&parent, 0o000);
    let result = owner_only_at_start(&e.places, Some(&e.runtime));
    chmod(&parent, 0o700);
    assert!(
        result.is_err(),
        "a folder that cannot be looked at must not pass as missing"
    );
}
