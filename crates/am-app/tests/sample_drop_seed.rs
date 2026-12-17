//! Story 4.19 (AD-32, AD-39, AD-30, AD-10): a template ships the synthetic
//! files of a Local Repository Source under
//! `runtime-seed/drop/<source-id>/<file>`; applying the template copies
//! them into the runtime folder's drop folder for that Source
//! (`RuntimeLayout::drop`), as a person, and nowhere else.
//!
//! Pinned here (tests first, 2026-12-18):
//!
//! ```text
//! am_app::sample_seed::seed_drop_files(template: &Path, layout: &RuntimeLayout, by: &Actor)
//!     -> Result<DropSeedReport, String>
//! am_app::sample_seed::DropSeedReport { copied: Vec<String>, unchanged: Vec<String> }
//!     (paths as `drop/<source-id>/<file>`, sorted)
//! ```
//!
//! The sample company's ids never appear here (AD-23): the sample and its
//! Sources are found at run time from `templates/samples/`. The sample's
//! Source writes to a table, and table loads belong to epic 12's story 9,
//! so what a load does with these files is not tested here (the PR says
//! so). No network, no model, no secret.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use am_app::sample_seed::seed_drop_files;
use am_domain::{Actor, HumanActor, RuntimeLayout};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The one sample company under `templates/samples/`.
fn sample() -> PathBuf {
    let samples: Vec<PathBuf> = std::fs::read_dir(repo().join("templates/samples"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("company.yaml").is_file())
        .collect();
    assert_eq!(samples.len(), 1, "{samples:?}");
    samples[0].clone()
}

fn owner() -> Actor {
    HumanActor::new("owner", "Owner").into()
}

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

/// Every seed file of `template`: `<source>/<name>` to its bytes.
fn shipped(template: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let drop = template.join("runtime-seed/drop");
    for source in std::fs::read_dir(&drop).unwrap().map(|e| e.unwrap()) {
        for file in std::fs::read_dir(source.path())
            .unwrap()
            .map(|e| e.unwrap())
        {
            out.insert(
                format!(
                    "{}/{}",
                    source.file_name().to_string_lossy(),
                    file.file_name().to_string_lossy()
                ),
                std::fs::read(file.path()).unwrap(),
            );
        }
    }
    out
}

struct Rig {
    _dir: tempfile::TempDir,
    template: PathBuf,
    layout: RuntimeLayout,
}

/// A copy of the sample (so a test may change it) and an empty runtime
/// folder, as a fresh project's.
fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let template = dir.path().join("template");
    am_testkit::copy_tree(&sample(), &template);
    let runtime = dir.path().join("runtime");
    std::fs::create_dir(&runtime).unwrap();
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
    Rig {
        layout: RuntimeLayout::at(runtime),
        template,
        _dir: dir,
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn the_sample_ships_synthetic_files_for_a_source_it_has() {
    let template = sample();
    let files = shipped(&template);
    assert!(!files.is_empty(), "the sample ships no drop file");
    for (path, bytes) in &files {
        let (source, name) = path.split_once('/').unwrap();
        let file = template.join("sources").join(format!("{source}.yaml"));
        let text = std::fs::read_to_string(&file)
            .unwrap_or_else(|_| panic!("{path}: the sample has no Source {source}"));
        assert!(text.contains("type: local-repository"), "{path}");
        assert!(
            name.ends_with(".csv"),
            "{path}: only plain text files are shipped"
        );
        assert!(bytes.len() <= 64 * 1024, "{path} is large");
        let body = String::from_utf8(bytes.clone()).expect("a synthetic file is text");
        for word in ["sk-", "http", "password", "secret", "@"] {
            assert!(!body.to_lowercase().contains(word), "{path} holds {word}");
        }
    }
}

#[test]
fn each_file_has_the_mapping_columns_and_synthetic_distinct_rows() {
    let template = sample();
    let mut ids = Vec::new();
    for (path, bytes) in shipped(&template) {
        let (source, _) = path.split_once('/').unwrap();
        let yaml = std::fs::read_to_string(template.join("sources").join(format!("{source}.yaml")))
            .unwrap();
        // The Source's mapping lines: `    <column>: <file column>`.
        let mapped: Vec<String> = yaml
            .lines()
            .skip_while(|l| l.trim_end() != "  mapping:")
            .skip(1)
            .take_while(|l| l.starts_with("    "))
            .map(|l| l.split_once(':').unwrap().1.trim().to_string())
            .collect();
        assert!(!mapped.is_empty(), "{source}: no mapping lines");
        let text = String::from_utf8(bytes).unwrap();
        let mut lines = text.lines();
        let header: Vec<&str> = lines.next().unwrap().split(',').collect();
        assert_eq!(
            header, mapped,
            "{path}: the header is the mapping's columns"
        );
        let mut rows = 0;
        for line in lines.filter(|l| !l.is_empty()) {
            let fields: Vec<&str> = line.split(',').collect();
            assert_eq!(fields.len(), header.len(), "{path}: {line}");
            assert!(
                fields.iter().all(|f| !f.starts_with(['=', '+', '-', '@'])),
                "{path}: a formula-like field: {line}"
            );
            assert_eq!(*fields.last().unwrap(), "new", "{path}: {line}");
            ids.push(fields[0].to_string());
            rows += 1;
        }
        assert!(rows >= 3, "{path}: {rows} rows");
    }
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "item ids repeat: {ids:?}");
}

#[test]
fn applying_the_sample_places_its_files_in_each_sources_drop_folder() {
    let rig = rig();
    let want = shipped(&rig.template);
    let report = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap();
    let mut listed: Vec<String> = want.keys().map(|k| format!("drop/{k}")).collect();
    listed.sort();
    assert_eq!(report.copied, listed);
    assert!(report.unchanged.is_empty());
    for (path, bytes) in &want {
        let (source, name) = path.split_once('/').unwrap();
        let target = rig.layout.drop(source).join(name);
        assert_eq!(&std::fs::read(&target).unwrap(), bytes, "{path}");
        let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{path}: owner-only");
        let folder = std::fs::metadata(rig.layout.drop(source)).unwrap();
        assert_eq!(folder.permissions().mode() & 0o777, 0o700);
    }
    // Nothing else: no archive, no record copy, nothing in the template.
    assert_eq!(names(rig.layout.dir()), vec!["drop".to_string()]);
    assert_eq!(shipped(&rig.template), want);
}

#[test]
fn applying_again_changes_nothing_and_says_so() {
    let rig = rig();
    let first = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap();
    let again = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap();
    assert!(again.copied.is_empty(), "{again:?}");
    assert_eq!(again.unchanged, first.copied);
}

#[test]
fn a_file_the_owner_already_dropped_with_other_bytes_is_never_replaced() {
    let rig = rig();
    let want = shipped(&rig.template);
    let (first, _) = want.iter().next().unwrap();
    let (source, name) = first.split_once('/').unwrap();
    let folder = rig.layout.drop(source);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(name), b"the owner's own file\n").unwrap();

    let refused = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap_err();
    assert!(refused.contains(name), "{refused}");
    assert!(refused.contains("never replaces"), "{refused}");
    assert_eq!(
        std::fs::read(folder.join(name)).unwrap(),
        b"the owner's own file\n"
    );
    // The whole apply was refused before anything was written.
    let count: usize = std::fs::read_dir(rig.layout.drops())
        .unwrap()
        .map(|e| names(&e.unwrap().path()).len())
        .sum();
    assert_eq!(count, 1, "only the owner's file is there");
}

#[test]
fn a_linked_drop_folder_refuses_the_apply_and_nothing_lands_outside() {
    let rig = rig();
    let want = shipped(&rig.template);
    let (first, _) = want.iter().next().unwrap();
    let source = first.split_once('/').unwrap().0;
    let outside = rig._dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::create_dir_all(rig.layout.drops()).unwrap();
    std::os::unix::fs::symlink(&outside, rig.layout.drop(source)).unwrap();

    let refused = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap_err();
    assert!(refused.contains("not a plain folder"), "{refused}");
    assert!(names(&outside).is_empty(), "nothing went through the link");
}

#[test]
fn a_linked_runtime_folder_refuses_the_apply() {
    let rig = rig();
    let real = rig._dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = rig._dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let refused = seed_drop_files(&rig.template, &RuntimeLayout::at(link), &owner()).unwrap_err();
    assert!(refused.contains("not a plain folder"), "{refused}");
    assert!(names(&real).is_empty());
}

#[test]
fn a_linked_seed_file_in_the_template_refuses_the_apply_and_writes_nothing() {
    let rig = rig();
    let want = shipped(&rig.template);
    let (first, _) = want.iter().next().unwrap();
    let path = rig.template.join("runtime-seed/drop").join(first);
    let secret = rig._dir.path().join("elsewhere.txt");
    std::fs::write(&secret, b"not for the drop folder\n").unwrap();
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&secret, &path).unwrap();

    let refused = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap_err();
    assert!(refused.contains("link"), "{refused}");
    assert!(!rig.layout.drops().exists(), "nothing was written");
}

#[test]
fn a_linked_seed_folder_in_the_template_refuses_the_apply() {
    let rig = rig();
    let want = shipped(&rig.template);
    let (first, _) = want.iter().next().unwrap();
    let source = first.split_once('/').unwrap().0;
    let folder = rig.template.join("runtime-seed/drop").join(source);
    let moved = rig._dir.path().join("moved");
    std::fs::rename(&folder, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &folder).unwrap();

    let refused = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap_err();
    assert!(refused.contains("link"), "{refused}");
    assert!(!rig.layout.drops().exists());
}

#[test]
fn a_folder_for_a_source_the_template_does_not_have_is_refused() {
    let rig = rig();
    let stray = rig.template.join("runtime-seed/drop/no-such-source");
    std::fs::create_dir_all(&stray).unwrap();
    std::fs::write(stray.join("a.csv"), b"x\n").unwrap();
    let refused = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap_err();
    assert!(refused.contains("no-such-source"), "{refused}");
    assert!(refused.contains("no Source"), "{refused}");
    assert!(!rig.layout.drops().exists());
}

#[test]
fn a_hidden_or_odd_file_name_is_refused() {
    for bad in [".hidden.csv", "a b.csv", "a\\b.csv", "x.csv.part"] {
        let rig = rig();
        let want = shipped(&rig.template);
        let (first, _) = want.iter().next().unwrap();
        let source = first.split_once('/').unwrap().0;
        std::fs::write(
            rig.template
                .join("runtime-seed/drop")
                .join(source)
                .join(bad),
            b"x\n",
        )
        .unwrap();
        let refused = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap_err();
        assert!(refused.contains(bad), "{bad}: {refused}");
        assert!(!rig.layout.drops().exists(), "{bad}");
    }
}

#[test]
fn a_file_over_the_size_cap_is_refused() {
    let rig = rig();
    let want = shipped(&rig.template);
    let (first, _) = want.iter().next().unwrap();
    let source = first.split_once('/').unwrap().0;
    std::fs::write(
        rig.template
            .join("runtime-seed/drop")
            .join(source)
            .join("big.csv"),
        vec![b'a'; 1024 * 1024 + 1],
    )
    .unwrap();
    let refused = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap_err();
    assert!(refused.contains("big.csv"), "{refused}");
    assert!(!rig.layout.drops().exists());
}

#[test]
fn only_a_person_applies_the_seed() {
    let rig = rig();
    let refused = seed_drop_files(&rig.template, &rig.layout, &engine()).unwrap_err();
    assert!(refused.contains("Only a person"), "{refused}");
    assert!(!rig.layout.drops().exists());
}

#[test]
fn a_template_with_no_drop_seed_applies_as_nothing() {
    let rig = rig();
    std::fs::remove_dir_all(rig.template.join("runtime-seed/drop")).unwrap();
    let report = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap();
    assert!(report.copied.is_empty() && report.unchanged.is_empty());
    assert!(!rig.layout.drops().exists());
}

/// The first seed file and its Source of a rig's template.
fn first_seed(rig: &Rig) -> (String, String, PathBuf) {
    let want = shipped(&rig.template);
    let (first, _) = want.iter().next().unwrap();
    let (source, name) = first.split_once('/').unwrap();
    let path = rig
        .template
        .join("runtime-seed/drop")
        .join(source)
        .join(name);
    (source.to_string(), name.to_string(), path)
}

#[test]
fn a_seed_file_with_a_second_name_is_refused() {
    let rig = rig();
    let (_, _, path) = first_seed(&rig);
    std::fs::hard_link(&path, rig._dir.path().join("second-name")).unwrap();
    let refused = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap_err();
    assert!(refused.contains("one name"), "{refused}");
    assert!(!rig.layout.drops().exists());
}

#[test]
fn more_than_thirty_two_files_for_one_source_are_refused() {
    let rig = rig();
    let (source, _, path) = first_seed(&rig);
    let folder = path.parent().unwrap().to_path_buf();
    for n in 0..33 {
        std::fs::write(folder.join(format!("extra-{n}.csv")), b"x\n").unwrap();
    }
    let refused = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap_err();
    assert!(
        refused.contains(&source) && refused.contains("32"),
        "{refused}"
    );
    assert!(!rig.layout.drops().exists());
}

/// True when `folder` keeps `a` and `b` apart (not a case-insensitive
/// volume): then the collision is real, and the template is refused.
fn keeps_apart(folder: &Path, a: &str, b: &str) -> bool {
    std::fs::write(folder.join(a), b"x\n").unwrap();
    std::fs::write(folder.join(b), b"y\n").unwrap();
    names(folder)
        .iter()
        .filter(|n| n.as_str() == a || n.as_str() == b)
        .count()
        == 2
}

#[test]
fn two_file_names_that_differ_only_in_case_are_refused() {
    let rig = rig();
    let (_, _, path) = first_seed(&rig);
    let folder = path.parent().unwrap().to_path_buf();
    if !keeps_apart(&folder, "dup.csv", "DUP.csv") {
        return; // this volume cannot hold both names, so no template does
    }
    let refused = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap_err();
    assert!(refused.to_lowercase().contains("dup.csv"), "{refused}");
    assert!(refused.contains("case"), "{refused}");
    assert!(!rig.layout.drops().exists());
}

#[test]
fn two_source_folders_that_differ_only_in_case_are_refused() {
    let rig = rig();
    let (source, _, _) = first_seed(&rig);
    let upper = source.to_uppercase();
    if upper == source {
        return;
    }
    let seed = rig.template.join("runtime-seed/drop");
    if !keeps_apart(rig._dir.path(), "probe-a", "PROBE-A") {
        return;
    }
    std::fs::create_dir(seed.join(&upper)).unwrap();
    std::fs::write(seed.join(&upper).join("a.csv"), b"x\n").unwrap();
    let yaml = std::fs::read(rig.template.join("sources").join(format!("{source}.yaml"))).unwrap();
    std::fs::write(
        rig.template.join("sources").join(format!("{upper}.yaml")),
        yaml,
    )
    .unwrap();
    let refused = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap_err();
    assert!(refused.contains("case"), "{refused}");
    assert!(!rig.layout.drops().exists());
}

#[test]
fn a_target_with_other_bytes_over_the_cap_is_refused_without_reading_it_all() {
    let rig = rig();
    let (source, name, _) = first_seed(&rig);
    let folder = rig.layout.drop(&source);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(&name), vec![b'a'; 1024 * 1024 + 10]).unwrap();
    let refused = seed_drop_files(&rig.template, &rig.layout, &owner()).unwrap_err();
    assert!(refused.contains("other bytes"), "{refused}");
}
