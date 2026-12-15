//! Epic 4 story 33 ('4.33a'), MUST-FIX (b) (PR 195 question 23; AD-10,
//! AD-15): `cargo xtask check-deps` allows the typed-patch accessor
//! `UntrustedPatches::edit_ops` only in `crates/am-store/src/` and in
//! `crates/am-app/src/proposal_apply.rs` (story 4.33b's applier); a call
//! anywhere else in shipped code (another am-app file, am-server, am-engine;
//! split over lines; spaced around `.`; by path) fails, naming the file, the
//! line, `edit_ops` and AD-10. Tests, comments and literals are not
//! shipped code. Written before the rule exists.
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
            "crates/am-store/src/proposal.rs",
            "impl UntrustedPatches {\n    pub fn edit_ops(&self) -> &[ConfigPatch] {\n        &self.patches\n    }\n}\nfn again(p: &UntrustedPatches) -> usize {\n    p.edit_ops().len()\n}\n",
        ),
        (
            "crates/am-app/src/proposal_apply.rs",
            "fn apply(p: &am_store::ProposalRow) -> usize {\n    p.patches.edit_ops().len()\n}\n",
        ),
        (
            "crates/am-server/src/inbox.rs",
            "// The card never calls edit_ops; it shows .text() only.\nconst WHY: &str = \"no .edit_ops( here\";\nfn card(p: &am_store::ProposalRow) -> String {\n    p.patches.text().text\n}\n",
        ),
        (
            "crates/am-e2e/tests/trust/proposal_repropose.rs",
            "fn t(p: &am_store::ProposalRow) -> usize {\n    p.patches.edit_ops().len()\n}\n",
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

#[test]
fn edit_ops_elsewhere_is_a_finding() {
    for (what, file, source, line) in [
        (
            "am-server",
            "crates/am-server/src/inbox.rs",
            "fn card(p: &am_store::ProposalRow) -> usize {\n    p.patches.edit_ops().len()\n}\n",
            2,
        ),
        (
            "another am-app file",
            "crates/am-app/src/gate.rs",
            "fn show(p: &am_store::ProposalRow) -> usize {\n    p.patches\n        . edit_ops ()\n        .len()\n}\n",
            3,
        ),
        (
            "am-engine by path",
            "crates/am-engine/src/run.rs",
            "fn f(p: &am_store::UntrustedPatches) -> usize {\n    am_store::UntrustedPatches :: edit_ops(p).len()\n}\n",
            2,
        ),
    ] {
        let tmp = tree(&[(file, source)]);
        let out = deps_at(tmp.path());
        let err = stderr(&out);
        assert!(!out.status.success(), "{what}: must fail: {err}");
        assert!(err.contains(&format!("{file}:{line}")), "{what}: {err}");
        assert!(err.contains("edit_ops"), "{what}: {err}");
        assert!(err.contains("AD-10"), "{what}: {err}");
        for (ok, _) in allowed() {
            if ok != file {
                assert!(!err.contains(ok), "{what}: {ok} is allowed: {err}");
            }
        }
    }
}
