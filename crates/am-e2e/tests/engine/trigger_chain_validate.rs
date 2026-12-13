//! Epic 4 story 15 (ticket verify: `agentic validate` on the sample's
//! loop fixture fails naming the cycle's files and lines;
//! AD-16, AD-44; DR-260): the sample company with the overlay
//! `fixtures/overlays/sample-loop/` (its update workflow also triggered by
//! the report workflow's completion) closes a cycle of event triggers.
//! `agentic validate` exits 1 with an error at a trigger's `on:` line that
//! names every edge of the cycle by file and line. The sample itself still
//! validates (its triggers make a chain, not a cycle).
//!
//! The fixture lives as an overlay on a copy of the sample (AD-23: the
//! sample's name stays out of `crates/`; one changed file, not a second
//! copy of the company). Written before the trigger cycle check exists
//! (tester, 2026-12-13).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/schedule.rs"]
mod schedule;

#[path = "support/trigger.rs"]
mod trigger;

use std::path::Path;

use support::*;
use trigger::*;

fn validate(root: &Path) -> Ran {
    let args = vec![
        "--template".to_string(),
        root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::validate(&args, &mut out, &mut err);
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

/// `workflows/<stem>.yaml:<line>` of every `on: workflow_completed:` line.
fn event_lines(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(root.join("workflows"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    for f in files {
        let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&f).unwrap();
        for (i, l) in text.lines().enumerate() {
            if l.trim_start().starts_with("on: workflow_completed:") {
                out.push(format!("workflows/{stem}.yaml:{}", i + 1));
            }
        }
    }
    out
}

#[test]
fn validate_refuses_a_cycle_of_event_triggers_naming_each_file_and_line() {
    let cli = cli();
    let root = cli.copy_from(&sample_dir());
    let clean = validate(&root);
    assert_eq!(
        clean.code,
        0,
        "the sample's chain is no cycle: {}",
        clean.all()
    );

    copy_files(&repo().join("fixtures/overlays/sample-loop"), &root);
    let at = event_lines(&root);
    assert_eq!(at.len(), 3, "three event triggers make the loop: {at:?}");

    let ran = validate(&root);
    assert_eq!(ran.code, 1, "{}", ran.all());
    let lines: Vec<&str> = ran
        .out
        .lines()
        .chain(ran.err.lines())
        .filter(|l| {
            !l.contains("warning:")
                && l.to_lowercase().contains("cycle")
                && at.iter().any(|a| l.starts_with(&format!("{a}: ")))
        })
        .collect();
    assert_eq!(
        lines.len(),
        1,
        "one error at a trigger line:\n{}",
        ran.all()
    );
    for a in &at {
        assert!(lines[0].contains(a.as_str()), "names `{a}`: {}", lines[0]);
    }
}

/// Every line of each file under `dir` with `edit` applied.
fn rewrite(dir: &Path, edit: impl Fn(&str) -> Option<String>) {
    for f in std::fs::read_dir(dir).unwrap() {
        let f = f.unwrap().path();
        let text = std::fs::read_to_string(&f).unwrap();
        let mut out = String::new();
        for l in text.lines() {
            if let Some(l) = edit(l) {
                out.push_str(&l);
                out.push('\n');
            }
        }
        std::fs::write(&f, out).unwrap();
    }
}

/// The chain warning's lines in an output.
fn chain_warnings(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| l.contains("max_chain_spend") && l.contains("paid"))
        .map(str::to_string)
        .collect()
}

fn status(cli: &Cli, root: &Path) -> Ran {
    let argv = vec!["--project".to_string(), root.to_string_lossy().into_owned()];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::run::status(&argv, &cli.places, &mut out, &mut err);
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

/// Owner answer (d) to PR 159 (2026-12-13): with no chain cap
/// (`max_chain_spend` unset and no workflow `scheduled_per_run` to derive
/// one from) and a chain workflow whose seat may run a paid model (any
/// model not on this Mac, a price unknown counting as paid), `agentic
/// validate` and `agentic status` warn; a cap, or local models only, and
/// neither warns. The sample itself (a derived cap) does not warn.
#[test]
fn a_trigger_chain_with_no_cap_and_a_paid_model_is_warned_by_validate_and_status() {
    let cli = cli();
    let root = cli.copy_from(&sample_dir());
    let clean = validate(&root);
    assert!(chain_warnings(&clean.all()).is_empty(), "{}", clean.all());

    rewrite(&root.join("workflows"), |l| {
        (!l.contains("scheduled_per_run")).then(|| l.to_string())
    });
    let ran = validate(&root);
    assert_eq!(ran.code, 0, "a warning, not an error: {}", ran.all());
    let warned = chain_warnings(&ran.all());
    assert_eq!(warned.len(), 1, "{}", ran.all());
    assert!(warned[0].contains("warning:"), "{}", warned[0]);

    // A chain cap: no warning.
    let company = root.join("company.yaml");
    let text = std::fs::read_to_string(&company).unwrap();
    std::fs::write(&company, format!("{text}max_chain_spend: 5\n")).unwrap();
    let capped = validate(&root);
    assert_eq!(capped.code, 0, "{}", capped.all());
    assert!(chain_warnings(&capped.all()).is_empty(), "{}", capped.all());
    std::fs::write(&company, &text).unwrap();

    // Local models only (every Account a reserved local one): no warning.
    rewrite(&root.join("seats"), |l| {
        Some(match l.split_once("account: ") {
            Some((lead, account)) if !account.starts_with("local-") => {
                format!("{lead}account: local-ollama")
            }
            _ => l.to_string(),
        })
    });
    let local = validate(&root);
    assert!(chain_warnings(&local.all()).is_empty(), "{}", local.all());

    // `agentic status` on an opened copy with no chain cap warns; with a
    // cap it does not.
    let cli = support::cli();
    let other = cli.copy_from(&sample_dir());
    rewrite(&other.join("workflows"), |l| {
        (!l.contains("scheduled_per_run")).then(|| l.to_string())
    });
    cli.open_once(&other);
    let s = status(&cli, &other);
    assert_eq!(s.code, 0, "{}", s.all());
    assert_eq!(chain_warnings(&s.all()).len(), 1, "{}", s.all());
    let company = other.join("company.yaml");
    let text = std::fs::read_to_string(&company).unwrap();
    std::fs::write(&company, format!("{text}max_chain_spend: 5\n")).unwrap();
    let s = status(&cli, &other);
    assert!(chain_warnings(&s.all()).is_empty(), "{}", s.all());
}
