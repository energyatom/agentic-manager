//! Epic 3 story 20 (AD-46 as amended 2026-12-01, owner Q3 as changed:
//! "write_document is granted through the capability system (AD-46), not
//! through tools:, so there is still only one permission path"; plan matrix
//! rows 29 (the seats' half), 30, 31 and 33; Decision D10).
//!
//! - Naming `write_document` in `tools:` with Write documents off (absent
//!   or `on: false`) is a validate error on that line: "tool
//!   'write_document' needs the write_documents capability, which is off",
//!   with the fix naming `write_documents: { on: true }`; there is no
//!   snapshot, so no seat holds the grant.
//! - With it on, the expansion grants `write_document` whether `tools:`
//!   names it or not (naming it adds nothing).
//! - It is Built-in only: a `provider` other than `builtin` is an error.
//! - `draft_message`, a built-in of no capability, listed in `tools:`, is
//!   still granted as is (the case `anatomy.rs` held for `write_document`).
//! - The shipped templates (the sample and the role templates): every seat
//!   that lists `write_document` has Write documents on; every seat of a
//!   step that declares `document:` holds the grant; every non-fan-out step
//!   whose instruction names `write_document` declares the `document:` its
//!   instruction names, and one that names `table_write` declares a
//!   `table:`. Read generically (no sample id in crates/, AD-23).
//!
//! Written before the capability exists; through `Capability::parse`, so
//! it compiles today.
#![forbid(unsafe_code)]

mod common;

use std::path::{Path, PathBuf};

use am_config::{ConfigSnapshot, Severity, load};
use am_domain::capability::Capability;
use common::*;

const TOOL: &str = "write_document";

fn write_documents() -> Option<Capability> {
    Capability::parse("write_documents")
}

/// A seat file for the small project, with `capabilities` and `tools`
/// blocks as given (each may be empty).
fn seat_text(capabilities: &str, tools: &str) -> String {
    format!(
        "---\nschema_version: 2\nname: Scribe\nrole: Writer\nteam: core\n{capabilities}{tools}---\nWrite the notes.\n"
    )
}

/// Rows 30 and 33: the listing with the capability absent or off, and the
/// capability with an Account provider, are errors on the seat file.
#[test]
fn naming_it_in_tools_with_the_capability_off_is_an_error() {
    for (what, caps) in [
        ("absent", ""),
        ("off", "capabilities:\n  write_documents:\n    on: false\n"),
    ] {
        let dir = project_with(&[(
            "seats/scribe.md",
            &seat_text(caps, &format!("tools:\n  - {TOOL}\n")),
        )]);
        let loaded = load(dir.path()).unwrap();
        let errs: Vec<_> = loaded
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error && f.file == "seats/scribe.md")
            .collect();
        let f = errs
            .iter()
            .find(|f| f.message.contains(TOOL))
            .unwrap_or_else(|| panic!("{what}: an error naming the tool: {:#?}", loaded.findings));
        assert!(
            f.message.contains(
                "tool 'write_document' needs the write_documents capability, which is off"
            ),
            "{what}: {}",
            f.message
        );
        assert!(
            f.fix.contains("write_documents: { on: true }"),
            "{what}: {}",
            f.fix
        );
        let tools_line = seat_text(caps, &format!("tools:\n  - {TOOL}\n"))
            .lines()
            .position(|l| l.trim() == "- write_document")
            .unwrap() as u32
            + 1;
        assert_eq!(f.line, tools_line, "{what}: on the listing's line");
        assert!(loaded.snapshot.is_none(), "{what}: no snapshot, no grant");
    }

    let dir = project_with(&[(
        "seats/scribe.md",
        &seat_text(
            "capabilities:\n  write_documents:\n    on: true\n    provider: some-account\n",
            "",
        ),
    )]);
    let found = findings(dir.path());
    assert!(
        errors(&found)
            .iter()
            .any(|f| f.file == "seats/scribe.md" && f.message.contains("write_documents")),
        "Built-in only: {found:#?}"
    );
}

/// Row 31: on, listed or not, the seat's grants hold `write_document`;
/// `capabilities` marks it on with the built-in provider.
#[test]
fn the_capability_on_grants_it_whether_tools_names_it_or_not() {
    let cap = write_documents().expect("the Write documents capability exists");
    for tools in ["", "tools:\n  - write_document\n"] {
        let dir = project_with(&[(
            "seats/scribe.md",
            &seat_text("capabilities:\n  write_documents:\n    on: true\n", tools),
        )]);
        let snap = snapshot(dir.path());
        let seat = &snap.seats()["scribe"];
        assert!(seat.grants.contains(TOOL), "{tools:?}: {:?}", seat.grants);
        assert!(seat.capabilities[&cap].on);
        assert_eq!(seat.capabilities[&cap].provider, "builtin");
        assert_eq!(seat.capabilities.len(), 10, "every capability filled in");
    }
    let dir = project_with(&[("seats/scribe.md", &seat_text("", ""))]);
    let snap = snapshot(dir.path());
    assert!(
        !snap.seats()["scribe"].grants.contains(TOOL),
        "off by default"
    );
}

/// The case `anatomy.rs` held for `write_document`: a built-in tool of no
/// capability, listed in `tools:`, is granted as is (`draft_message`).
#[test]
fn a_capability_less_built_in_listed_in_tools_is_granted_as_is() {
    let dir = project_with(&[(
        "seats/scribe.md",
        &seat_text("", "tools:\n  - draft_message\n"),
    )]);
    let snap = snapshot(dir.path());
    assert!(snap.seats()["scribe"].grants.contains("draft_message"));
}

fn templates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates")
}

/// Every template folder holding a `company.yaml` or a `seats/` folder:
/// the samples and the role templates.
fn template_projects() -> Vec<PathBuf> {
    let mut out = vec![];
    for group in ["samples", "roles"] {
        for e in std::fs::read_dir(templates().join(group)).unwrap() {
            let p = e.unwrap().path();
            if p.join("seats").is_dir() {
                out.push(p);
            }
        }
    }
    assert!(out.len() >= 9, "the sample and the eight roles: {out:?}");
    out
}

fn loaded_snapshot(root: &Path) -> ConfigSnapshot {
    let loaded = load(root).unwrap();
    let errs: Vec<_> = loaded
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    assert!(errs.is_empty(), "{}: {errs:#?}", root.display());
    loaded.snapshot.unwrap()
}

/// Row 29, the seats' half (D10): in every template, a seat that lists
/// `write_document` has Write documents on, and holds the grant; a seat
/// that does not list it and has the capability off does not hold it (no
/// seat gains or loses the tool).
#[test]
fn every_template_seat_that_lists_write_document_has_the_capability_on() {
    let cap = write_documents().expect("the Write documents capability exists");
    let mut listing = 0;
    for root in template_projects() {
        let snap = loaded_snapshot(&root);
        for (id, seat) in snap.seats() {
            let lists = seat.tools.iter().any(|t| t == TOOL);
            let on = seat.capabilities.get(&cap).is_some_and(|s| s.on);
            if lists {
                listing += 1;
                assert!(
                    on,
                    "{}: seat {id} lists write_document with the capability off",
                    root.display()
                );
            }
            assert_eq!(
                seat.grants.contains(TOOL),
                lists || on,
                "{}: seat {id}",
                root.display()
            );
        }
    }
    assert!(
        listing >= 11,
        "the five sample seats and six roles: {listing}"
    );
}

/// Row 29, the workflows' half: in every template, a non-fan-out step
/// whose instruction names `write_document` declares the `document:` its
/// instruction names, and its seat holds the grant; a non-fan-out step
/// whose instruction names `table_write` declares a `table:`.
#[test]
fn every_template_step_that_calls_write_document_declares_its_document() {
    let mut declaring = 0;
    for root in template_projects() {
        let snap = loaded_snapshot(&root);
        for (wf, workflow) in snap.workflows() {
            for s in &workflow.steps {
                let Some(seat) = s.seat.as_deref() else {
                    continue;
                };
                if s.fan_out {
                    continue;
                }
                if s.instruction.contains(TOOL) {
                    declaring += 1;
                    let doc = s.document.as_deref().unwrap_or_else(|| {
                        panic!(
                            "{}: {wf}/{} calls write_document and declares no document",
                            root.display(),
                            s.id
                        )
                    });
                    assert!(
                        s.instruction.contains(doc),
                        "{wf}/{}: the instruction names its document",
                        s.id
                    );
                    assert!(
                        snap.seats()[seat].grants.contains(TOOL),
                        "{wf}/{}: seat {seat} holds write_document",
                        s.id
                    );
                }
                if s.instruction.contains("table_write") {
                    assert!(
                        s.table.is_some(),
                        "{wf}/{}: calls table_write and declares no table",
                        s.id
                    );
                }
            }
        }
    }
    assert!(declaring >= 5, "the five sample steps: {declaring}");
}
