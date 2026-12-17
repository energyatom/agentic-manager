//! Story 4.11 part a (AD-16, AD-38, AD-17), T1: `am_config::department::
//! export` picks one team's definition files from a project, byte for byte,
//! after a secret scan of every tracked file. Written before the module
//! exists (plan matrix rows Export folder, Export secret, Export misuse).
//!
//! Pinned here (tester, 2026-12-17; the plan's Code Map):
//!
//! ```text
//! am_config::department::export(root: &Path, team: &str)
//!     -> Result<ExportedDepartment, ExportRefusal>
//! ExportedDepartment {
//!     team: String,
//!     files: BTreeMap<String, Vec<u8>>,          // project-relative path -> bytes
//!     reference_files: Vec<(String, String)>,    // (seat, knowledge file) not included
//!     accounts: Vec<String>,                     // Account ids the seats name
//!     hosts: Vec<(String, String)>,              // (seat, allowed host)
//! }
//! ExportRefusal: Display = the words
//! ```
//!
//! The sample company's ids never appear here (AD-23): the team, its seats
//! and its skill are found at run time from `templates/samples/`.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use am_config::ConfigSnapshot;
use am_config::department::export;

/// A canary key: key-shaped, so the secret scan finds it (never a real key).
const KEY: &str = "sk-ant-canary0canary0canary";
const HOST: &str = "example.org";
const REFERENCE: &str = "guide.md";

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

fn snapshot(root: &Path) -> ConfigSnapshot {
    let loaded = am_config::load(root).unwrap();
    let errors: Vec<_> = loaded
        .findings
        .iter()
        .filter(|f| f.severity == am_config::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
    loaded.snapshot.expect("the project loads")
}

/// Every file and folder under `root` (links not followed) with its bytes.
fn tree(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let ft = e.file_type().unwrap();
            if ft.is_dir() {
                out.insert(rel, None);
                stack.push(p);
            } else {
                out.insert(rel, Some(std::fs::read(&p).unwrap()));
            }
        }
    }
    out
}

/// The prepared copy: the sample company, with the seat that attaches a
/// skill given a reference file and an allowed host, and its skill given a
/// reference file.
struct Prepared {
    _dir: tempfile::TempDir,
    root: PathBuf,
    team: String,
    seat: String,
    skill: String,
}

fn prepared() -> Prepared {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    am_testkit::copy_tree(&sample(), &root);
    let root = root.canonicalize().unwrap();
    let snap = snapshot(&root);
    let (seat, s) = snap
        .seats()
        .iter()
        .find(|(_, s)| !s.skills.is_empty())
        .expect("a seat that attaches a skill");
    let (seat, team, skill) = (seat.clone(), s.team.clone(), s.skills[0].clone());
    let rel = format!("seats/{seat}.md");
    let text = std::fs::read_to_string(root.join(&rel)).unwrap();
    assert!(text.contains("knowledge: []\n"), "{rel}");
    std::fs::write(
        root.join(&rel),
        text.replacen(
            "knowledge: []\n",
            &format!("knowledge:\n  - file: {REFERENCE}\nallowed_hosts:\n  - {HOST}\n"),
            1,
        ),
    )
    .unwrap();
    let refs = root.join(format!("skills/{skill}/references"));
    std::fs::create_dir_all(&refs).unwrap();
    std::fs::write(refs.join("notes.md"), "Reference notes for the skill.\n").unwrap();
    snapshot(&root);
    Prepared {
        _dir: dir,
        root,
        team,
        seat,
        skill,
    }
}

/// The files the export of `team` must hold, other than the generated
/// `department.yaml` (and `tools.yaml`, which no seat here needs).
fn expected(root: &Path, team: &str) -> BTreeSet<String> {
    let snap = snapshot(root);
    let seats: BTreeSet<&String> = snap
        .seats()
        .iter()
        .filter(|(_, s)| s.team == team)
        .map(|(id, _)| id)
        .collect();
    let mut files = BTreeSet::new();
    for id in &seats {
        files.insert(format!("seats/{id}.md"));
        for skill in &snap.seats()[*id].skills {
            files.insert(format!("skills/{skill}/SKILL.md"));
            let refs = root.join(format!("skills/{skill}/references"));
            if refs.is_dir() {
                for e in std::fs::read_dir(refs).unwrap() {
                    let name = e.unwrap().file_name().to_string_lossy().into_owned();
                    files.insert(format!("skills/{skill}/references/{name}"));
                }
            }
        }
    }
    for (id, w) in snap.workflows() {
        if w.team == team {
            files.insert(format!("workflows/{id}.yaml"));
            for step in &w.steps {
                if let Some(schema) = &step.output_schema {
                    files.insert(format!("schemas/{schema}.json"));
                }
            }
        }
    }
    for (id, t) in snap.tables() {
        if t.team == team {
            files.insert(format!("tables/{id}.yaml"));
        }
    }
    for (id, d) in snap.dashboards() {
        if d.team.as_deref() == Some(team) {
            files.insert(format!("dashboards/{id}.yaml"));
        }
    }
    for (id, s) in snap.sources() {
        if seats.contains(&s.owner_seat) {
            files.insert(format!("sources/{id}.yaml"));
        }
    }
    files
}

/// Matrix row "Export folder": the team's seats, workflows, tables,
/// Sources and skill folder byte-identical, `department.yaml` with only
/// that team; the summary names the reference files not included, the
/// Accounts the seats name and their hosts. Nothing in the project changes.
#[test]
fn export_holds_the_teams_files_byte_for_byte_and_names_what_it_leaves_out() {
    let p = prepared();
    let before = tree(&p.root);
    let snap = snapshot(&p.root);

    let ex = export(&p.root, &p.team).unwrap_or_else(|e| panic!("{e}"));

    assert_eq!(ex.team, p.team);
    let mut want = expected(&p.root, &p.team);
    want.insert("department.yaml".into());
    let got: BTreeSet<String> = ex.files.keys().cloned().collect();
    assert_eq!(got, want, "exactly the team's files");
    assert!(
        got.contains(&format!("skills/{}/references/notes.md", p.skill)),
        "{got:?}"
    );
    assert!(
        got.iter().any(|f| f.starts_with("sources/")),
        "a Source of the team: {got:?}"
    );
    for (rel, bytes) in &ex.files {
        if rel == "department.yaml" {
            continue;
        }
        assert_eq!(
            bytes,
            &std::fs::read(p.root.join(rel)).unwrap(),
            "{rel} as on disk"
        );
    }
    for f in &got {
        for refused in [
            am_domain::runtime::LEGACY_DIR,
            "runtime-seed/",
            "models/",
            "files/",
        ] {
            assert!(!f.starts_with(refused), "{f}");
        }
        assert_ne!(f, "company.yaml");
        assert_ne!(f, "tools.yaml", "no seat names an MCP tool");
    }

    // department.yaml: schema_version 2 and only this team's entry.
    let dept = String::from_utf8(ex.files["department.yaml"].clone()).unwrap();
    assert!(dept.starts_with("schema_version: 2\n"), "{dept}");
    assert!(dept.contains("teams:"), "{dept}");
    assert!(dept.contains(&format!("id: {}\n", p.team)), "{dept}");
    for t in &snap.company().teams {
        if t.id != p.team {
            assert!(!dept.contains(&format!("id: {}\n", t.id)), "{dept}");
        }
    }
    for key in ["hats:", "budget:", "currency:", "timezone:", "project_id"] {
        assert!(!dept.contains(key), "{key}: {dept}");
    }
    let team = snap
        .company()
        .teams
        .iter()
        .find(|t| t.id == p.team)
        .unwrap();
    for entry in &team.accepts {
        assert!(dept.contains(entry.as_str()), "{entry}: {dept}");
    }

    // The summary.
    assert!(
        ex.reference_files
            .contains(&(p.seat.clone(), REFERENCE.to_string())),
        "{:?}",
        ex.reference_files
    );
    assert!(
        ex.hosts.contains(&(p.seat.clone(), HOST.to_string())),
        "{:?}",
        ex.hosts
    );
    for (_, s) in snap.seats().iter().filter(|(_, s)| s.team == p.team) {
        for m in s.model.iter().chain(s.fallback.iter()) {
            assert!(
                ex.accounts.contains(&m.account),
                "{}: {:?}",
                m.account,
                ex.accounts
            );
        }
    }

    assert_eq!(tree(&p.root), before, "the project is unchanged");
}

/// Matrix row "Export secret": a canary key on a line of a seat file, or
/// of a skill reference file, refuses the whole export naming that file
/// and line, never the value.
#[test]
fn a_secret_in_a_seat_file_or_a_skill_reference_refuses_naming_file_and_line() {
    for target in ["seat", "reference"] {
        let p = prepared();
        let rel = match target {
            "seat" => format!("seats/{}.md", p.seat),
            _ => format!("skills/{}/references/notes.md", p.skill),
        };
        let text = std::fs::read_to_string(p.root.join(&rel)).unwrap();
        let text = format!("{text}\nUse {KEY} for the call.\n");
        let line = text
            .lines()
            .position(|l| l.contains(KEY))
            .map(|i| i + 1)
            .unwrap();
        std::fs::write(p.root.join(&rel), &text).unwrap();
        let before = tree(&p.root);

        let err = export(&p.root, &p.team).expect_err("refused");

        let words = err.to_string();
        assert!(words.contains(&rel), "{target}: {words}");
        assert!(words.contains(&line.to_string()), "{target}: {words}");
        assert!(!words.contains(KEY), "{target}: {words}");
        assert!(!words.contains("canary0"), "{target}: {words}");
        assert_eq!(tree(&p.root), before, "{target}: nothing written");
    }
}

/// Matrix row "Export misuse": an unknown team is refused naming the
/// teams there are; a project with an error is refused pointing at
/// `agentic validate`. Nothing is written.
#[test]
fn an_unknown_team_or_a_project_with_an_error_is_refused_in_words() {
    let p = prepared();
    let snap = snapshot(&p.root);
    let before = tree(&p.root);
    let err = export(&p.root, "nosuchteam").expect_err("refused");
    let words = err.to_string();
    assert!(words.contains("nosuchteam"), "{words}");
    for t in &snap.company().teams {
        assert!(words.contains(&t.id), "names {}: {words}", t.id);
    }
    assert_eq!(tree(&p.root), before);

    std::fs::write(
        p.root.join("workflows/broken.yaml"),
        "schema_version: 2\nname: [\n",
    )
    .unwrap();
    let before = tree(&p.root);
    let err = export(&p.root, &p.team).expect_err("refused");
    let words = err.to_string();
    assert!(words.contains("agentic validate"), "{words}");
    assert_eq!(tree(&p.root), before);
}

// ------------------------------------------- story 4.11b (part b, entry 36)

/// Part b condition: export refuses a name import refuses (not ASCII),
/// naming it; nothing is written.
#[test]
fn an_export_holding_a_non_ascii_name_is_refused_naming_it() {
    let p = prepared();
    let rel = format!("skills/{}/references/caf\u{E9}.md", p.skill);
    std::fs::write(p.root.join(&rel), "Notes.\n").unwrap();
    let before = tree(&p.root);
    let words = export(&p.root, &p.team).expect_err("refused").to_string();
    assert!(words.contains("ASCII"), "{words}");
    assert!(
        words.contains(&format!("skills/{}/references/caf", p.skill)),
        "{words}"
    );
    assert_eq!(tree(&p.root), before);
}

/// Part b condition: export refuses two names one Mac folder holds as one
/// file (`A.md` beside `a.md`), naming both. Only a case-sensitive volume
/// can hold both; on a case-insensitive one the second write replaces the
/// first, and the test says so and checks the one name exports.
#[test]
fn an_export_holding_ascii_names_equal_after_case_folding_is_refused() {
    let p = prepared();
    let dir = p.root.join(format!("skills/{}/references", p.skill));
    std::fs::write(dir.join("A.md"), "One.\n").unwrap();
    std::fs::write(dir.join("a.md"), "Two.\n").unwrap();
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.eq_ignore_ascii_case("a.md"))
        .collect();
    let result = export(&p.root, &p.team);
    if names.len() < 2 {
        eprintln!("this volume is case-insensitive: one of A.md and a.md stands");
        result.unwrap_or_else(|e| panic!("{e}"));
        return;
    }
    let words = result.expect_err("refused").to_string();
    assert!(words.contains("A.md"), "{words}");
    assert!(words.contains("a.md"), "{words}");
}
