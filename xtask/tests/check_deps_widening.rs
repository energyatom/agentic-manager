//! Story 4.17 (AD-15; DR-375; part a), T7: `cargo xtask check-deps` allows
//! the two constructors of a `WideningConsent` only where the person's
//! confirmation is taken: `WideningConsent::listed` in am-domain's own
//! module and am-server's confirm registry
//! (`crates/am-server/src/confirm.rs`), whose take of the confirm token gives
//! the consent (story 5.44, DR-527: no route file builds one), and
//! `WideningConsent::typed_account_ids` in am-domain and the CLI Account
//! commands (`crates/am-app/src/accounts.rs`, `crates/am-app/src/accounts/`,
//! after the typed id). A call anywhere else in shipped code fails, naming
//! the file, the line, the constructor and AD-15. Tests, comments and
//! literals are not shipped code. Written before the rule exists.
#![forbid(unsafe_code)]

mod common;

use common::{repo_root, stderr, xtask};

fn deps_at(root: &std::path::Path) -> std::process::Output {
    let metadata = repo_root()
        .join("xtask/tests/fixtures/metadata/clean.json")
        .to_string_lossy()
        .into_owned();
    xtask(&[
        "check-deps",
        "--metadata",
        &metadata,
        "--root",
        &root.to_string_lossy(),
    ])
}

fn allowed() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "crates/am-domain/src/widening.rs",
            "impl WideningConsent {\n    pub fn listed(shown: &[Widening]) -> Self { todo!() }\n    pub fn typed_account_ids(ids: Vec<String>) -> Self { todo!() }\n}\n",
        ),
        (
            "crates/am-server/src/confirm.rs",
            "fn taken(w: &[Widening]) -> WideningConsent {\n    WideningConsent::listed(w)\n}\n",
        ),
        (
            "crates/am-app/src/accounts.rs",
            "fn typed(id: &str) -> WideningConsent {\n    WideningConsent::typed_account_ids(vec![id.to_string()])\n}\n",
        ),
        (
            "crates/am-app/src/accounts/change.rs",
            "fn typed(id: &str) -> WideningConsent {\n    WideningConsent::typed_account_ids(vec![id.to_string()])\n}\n",
        ),
        (
            "crates/am-app/src/proposal_apply.rs",
            "// The applier takes the consent it is handed; it never builds one.\nconst WHY: &str = \"no WideningConsent::listed( here\";\nfn apply(c: &WideningConsent) {}\n",
        ),
        (
            "crates/am-e2e/tests/trust/widening_paths.rs",
            "fn t(w: &[Widening]) -> WideningConsent {\n    WideningConsent::listed(w)\n}\n",
        ),
    ]
}

fn tree(extra: &[(&str, &str)]) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let mut all = allowed();
    for (file, _) in extra {
        all.retain(|(f, _)| f != file);
    }
    for (file, text) in all.iter().chain(extra.iter()) {
        common::write(tmp.path(), file, text);
    }
    tmp
}

#[test]
fn the_allowed_sites_pass() {
    let tmp = tree(&[]);
    let out = deps_at(tmp.path());
    assert!(out.status.success(), "{}", stderr(&out));
}

/// Story 5.44 (DR-527): the token's take gives the consent, so a route that
/// builds one itself, as these four did, is a finding.
#[test]
fn a_consent_built_in_a_route_is_a_finding() {
    let mut missed = Vec::new();
    for route in ["proposal", "import", "models", "seat_access"] {
        let file = format!("crates/am-server/src/{route}.rs");
        let tmp = tree(&[(
            &file,
            "fn after_token(w: &[Widening]) -> WideningConsent {\n    WideningConsent::listed(w)\n}\n",
        )]);
        let out = deps_at(tmp.path());
        let err = stderr(&out);
        let named =
            err.contains(&format!("{file}:2:")) && err.contains("listed") && err.contains("AD-15");
        if out.status.success() || !named {
            missed.push(file);
        }
    }
    assert!(missed.is_empty(), "no finding for {missed:?}");
}

#[test]
fn a_consent_built_elsewhere_is_a_finding() {
    for (what, file, source, token, line) in [
        (
            "the applier",
            "crates/am-app/src/proposal_apply.rs",
            "fn apply(w: &[Widening]) -> WideningConsent {\n    WideningConsent::listed(w)\n}\n",
            "listed",
            2,
        ),
        (
            "the engine",
            "crates/am-engine/src/run.rs",
            "fn sneak(w: &[Widening]) {\n    let _ = am_domain::widening::WideningConsent::listed(w);\n}\n",
            "listed",
            2,
        ),
        (
            "the Inbox route",
            "crates/am-server/src/inbox.rs",
            "fn sneak() {\n    let _ = WideningConsent::typed_account_ids(vec![]);\n}\n",
            "typed_account_ids",
            2,
        ),
        (
            "the CLI account ids outside accounts",
            "crates/am-app/src/gate.rs",
            "fn sneak() {\n    let _ = WideningConsent::\n        typed_account_ids(vec![]);\n}\n",
            "typed_account_ids",
            3,
        ),
        (
            "a qualified path (review round 1)",
            "crates/am-engine/src/driver.rs",
            "fn sneak(w: &[Widening]) {\n    let _ = <WideningConsent>::listed(w);\n}\n",
            "listed",
            2,
        ),
        (
            "a qualified path split over lines",
            "crates/am-engine/src/step.rs",
            "fn sneak() {\n    let _ = < am_domain::widening::WideningConsent >\n        ::typed_account_ids(vec![]);\n}\n",
            "typed_account_ids",
            3,
        ),
        (
            "the model desk (story 5.4)",
            "crates/am-app/src/model_desk.rs",
            "fn sneak(w: &[Widening]) {\n    let _ = WideningConsent::listed(w);\n}\n",
            "listed",
            2,
        ),
        (
            "the access desk (story 5.9)",
            "crates/am-app/src/access_desk.rs",
            "fn sneak(w: &[Widening]) {\n    let _ = WideningConsent::listed(w);\n}\n",
            "listed",
            2,
        ),
        (
            "typed ids in the model routes (story 5.4)",
            "crates/am-server/src/models.rs",
            "fn sneak() {\n    let _ = WideningConsent::typed_account_ids(vec![]);\n}\n",
            "typed_account_ids",
            2,
        ),
        (
            "listed from the CLI",
            "crates/am-app/src/accounts.rs",
            "fn sneak(w: &[Widening]) {\n    let _ = WideningConsent::listed(w);\n}\n",
            "listed",
            2,
        ),
    ] {
        let tmp = tree(&[(file, source)]);
        let out = deps_at(tmp.path());
        assert!(!out.status.success(), "{what}: must fail");
        let err = stderr(&out);
        let at = format!("{file}:{line}:");
        assert!(err.contains(&at), "{what}: names {at}: {err}");
        assert!(err.contains(token), "{what}: names {token}: {err}");
        assert!(err.contains("AD-15"), "{what}: names AD-15: {err}");
    }
}
