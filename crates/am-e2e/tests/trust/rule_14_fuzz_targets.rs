//! RULE-14 trust test, fuzzing (story 4.6, AD-30): `fuzz/` has one target
//! per parser of the extract child, each over `am_extract::parse` with its
//! own kind and a seed folder, and the nightly workflow runs every target
//! the crate declares. `fuzz/` stays outside the workspace (never shipped)
//! and uses no libFuzzer crate (its NCSA licence is not on the allow-list).
#![forbid(unsafe_code)]

use std::path::Path;

fn repo() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo().join(rel)).unwrap()
}

/// The `[[bin]]` names of fuzz/Cargo.toml.
fn targets() -> Vec<String> {
    read("fuzz/Cargo.toml")
        .split("[[bin]]")
        .skip(1)
        .filter_map(|block| {
            block.lines().find_map(|l| {
                let (k, v) = l.split_once('=')?;
                (k.trim() == "name").then(|| v.trim().trim_matches('"').to_string())
            })
        })
        .collect()
}

#[test]
fn one_target_per_parser_each_with_its_kind_and_seeds() {
    let want = [
        ("fuzz_text", "Text"),
        ("fuzz_pdf", "PdfText"),
        ("fuzz_csv", "Csv"),
        ("fuzz_xlsx", "Xlsx"),
        ("fuzz_zip", "Zip"),
        ("fuzz_html", "Html"),
    ];
    let got = targets();
    assert_eq!(got, want.map(|(n, _)| n.to_string()).to_vec());
    for (name, kind) in want {
        let src = read(&format!("fuzz/fuzz_targets/{name}.rs"));
        assert!(
            src.contains(&format!("am_extract::ExtractKind::{kind},")),
            "{name} parses as {kind}"
        );
        assert!(src.contains("am_extract::parse("), "{name}");
        let seeds = repo()
            .join("fuzz/seeds")
            .join(name.trim_start_matches("fuzz_"));
        assert!(
            std::fs::read_dir(&seeds).unwrap().next().is_some(),
            "{name} has seeds"
        );
    }
}

#[test]
fn the_nightly_job_runs_every_target() {
    let job = read(".github/workflows/fuzz-nightly.yml");
    assert!(
        job.contains("schedule:") && job.contains("cron:"),
        "nightly"
    );
    let matrix = job
        .lines()
        .find(|l| l.trim_start().starts_with("target: ["))
        .expect("a target matrix");
    for name in targets() {
        assert!(
            matrix.contains(&name),
            "{name} is not in the nightly matrix"
        );
    }
}

#[test]
fn fuzz_stays_outside_the_workspace_and_off_libfuzzer() {
    let root = read("Cargo.toml");
    assert!(
        root.contains(r#""fuzz"]"#),
        "fuzz/ is excluded from the workspace"
    );
    let fuzz = read("fuzz/Cargo.toml");
    assert!(
        fuzz.contains("\n[workspace]\n"),
        "fuzz/ is its own workspace"
    );
    assert!(fuzz.contains("publish = false"));
    let lock = read("fuzz/Cargo.lock");
    for banned in ["libfuzzer-sys", "honggfuzz"] {
        assert!(!lock.contains(&format!("name = \"{banned}\"")), "{banned}");
    }
}

/// The fuzz targets run with the extract child's limits: the default caps
/// (no target narrows or widens one but the time limit) and the same
/// in-stream FlateDecode limit the parent sets on the child.
#[test]
fn the_fuzz_job_uses_the_childs_limits() {
    let job = read(".github/workflows/fuzz-nightly.yml");
    let mib = am_extract::flate_limit_mib(&am_extract::ExtractCaps::default());
    assert!(
        job.contains(&format!("{}: \"{mib}\"", am_extract::FLATE_LIMIT_ENV)),
        "the nightly job sets {}={mib}",
        am_extract::FLATE_LIMIT_ENV
    );
    for name in targets() {
        let src = read(&format!("fuzz/fuzz_targets/{name}.rs"));
        assert!(
            src.contains("..am_extract::ExtractCaps::default()"),
            "{name}"
        );
        let set: Vec<&str> = src
            .lines()
            .filter(|l| l.trim_start().starts_with("max_") || l.contains("time_limit:"))
            .collect();
        assert!(
            set.iter().all(|l| l.contains("time_limit:")),
            "{name} changes only the time limit: {set:?}"
        );
    }
}
