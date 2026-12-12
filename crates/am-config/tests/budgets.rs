//! Epic 4 story 2, "Caps reserve against every scope" (RULE-11, AD-9): a
//! seat's `budget:` gains `per_month`, and `company.yaml` gains
//! `budget: { per_week }`, both in company-currency units, read as i64
//! micro-units; an unknown key under either is refused at its line.
//!
//! The API pinned here (tester, 2026-12-12): `Budget::per_month:
//! Option<i64>`; `Company::budget: Option<CompanyBudget>` with
//! `CompanyBudget::per_week: Option<i64>`. Written before the fields exist.
#![forbid(unsafe_code)]

mod common;

use common::{COMPANY_V2, errors, findings, project_with, snapshot, write};

const SEAT: &str = "---\nschema_version: 2\nname: Beta\nrole: Analyst\nteam: core\nbudget:\n  per_run: 1.5\n  per_week: 10\n  per_month: 30.25\n---\nRead.\n";

#[test]
fn a_seat_budget_reads_per_month_in_micro_units() {
    let dir = project_with(&[("seats/beta.md", SEAT)]);
    let snap = snapshot(dir.path());
    let budget = snap.seats()["beta"].budget.clone().expect("a budget");
    assert_eq!(budget.per_run, Some(1_500_000));
    assert_eq!(budget.per_week, Some(10_000_000));
    assert_eq!(budget.per_month, Some(30_250_000));
}

#[test]
fn a_seat_budget_without_per_month_has_none() {
    let dir = project_with(&[(
        "seats/beta.md",
        "---\nschema_version: 2\nname: Beta\nrole: Analyst\nteam: core\nbudget:\n  per_run: 2\n---\nRead.\n",
    )]);
    let snap = snapshot(dir.path());
    let budget = snap.seats()["beta"].budget.clone().expect("a budget");
    assert_eq!(budget.per_month, None);
}

#[test]
fn an_unknown_key_under_a_seat_budget_is_refused() {
    let dir = project_with(&[(
        "seats/beta.md",
        "---\nschema_version: 2\nname: Beta\nrole: Analyst\nteam: core\nbudget:\n  per_year: 100\n---\nRead.\n",
    )]);
    let found = findings(dir.path());
    let errs = errors(&found);
    assert!(
        errs.iter()
            .any(|f| f.file == "seats/beta.md" && f.message.contains("per_year")),
        "{found:#?}"
    );
}

#[test]
fn company_budget_per_week_parses_in_micro_units() {
    let dir = project_with(&[]);
    write(
        dir.path(),
        "company.yaml",
        &format!("{COMPANY_V2}budget:\n  per_week: 600\n"),
    );
    let snap = snapshot(dir.path());
    let budget = snap.company().budget.clone().expect("a company budget");
    assert_eq!(budget.per_week, Some(600_000_000));
}

#[test]
fn a_company_without_budget_has_none() {
    let dir = project_with(&[]);
    let snap = snapshot(dir.path());
    assert!(snap.company().budget.is_none());
}

#[test]
fn an_unknown_key_under_the_company_budget_is_refused() {
    let dir = project_with(&[]);
    write(
        dir.path(),
        "company.yaml",
        &format!("{COMPANY_V2}budget:\n  per_day: 5\n"),
    );
    let found = findings(dir.path());
    let errs = errors(&found);
    assert!(
        errs.iter()
            .any(|f| f.file == "company.yaml" && f.message.contains("per_day")),
        "{found:#?}"
    );
}

#[test]
fn a_negative_company_week_cap_is_refused() {
    let dir = project_with(&[]);
    write(
        dir.path(),
        "company.yaml",
        &format!("{COMPANY_V2}budget:\n  per_week: -1\n"),
    );
    let found = findings(dir.path());
    assert!(
        errors(&found).iter().any(|f| f.file == "company.yaml"),
        "{found:#?}"
    );
}
