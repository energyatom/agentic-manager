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

// ------------------------------------------------- story 4.33b, round 2 (H1)
//
// AD-15: the binding of a config write to a Proposal (`begin_proposal_intent`)
// and the writer's apply of one (`apply_proposal`) take an `Actor` below the
// API's Inbox route, so they are named in shipped code only on the apply
// chain: the History port, the store's adapter and Writer, the config
// writer and am-app's applier (plus am-store's `#[cfg(test)]` items). Any
// other shipped file naming them fails, naming the file, the line, the
// method and AD-15.

fn chain() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "crates/am-domain/src/config_history.rs",
            "pub trait ConfigHistory {\n    fn begin_proposal_intent(&self, by: Actor, i: NewIntent, p: String) -> Result<String, HistoryError>;\n}\n",
        ),
        (
            "crates/am-store/src/config_history.rs",
            "fn b(w: &Writer, by: Actor, i: NewIntent) {\n    let _ = w.begin_proposal_intent(by, \"x\", i, \"p\");\n}\n",
        ),
        (
            "crates/am-store/src/lib.rs",
            "impl Writer {\n    pub fn begin_proposal_intent(&self, by: Actor) {}\n}\n#[cfg(test)]\nmod tests {\n    fn t(w: &super::Writer) { w.begin_proposal_intent(a()); }\n}\n",
        ),
        (
            "crates/am-config/src/writer.rs",
            "impl ConfigWriter {\n    pub fn apply_proposal(&self, by: Actor) {\n        let _ = self.history.begin_proposal_intent(by);\n    }\n}\n",
        ),
        (
            "crates/am-app/src/proposal_apply.rs",
            "fn a(w: &ConfigWriter, by: Actor) {\n    w.apply_proposal(by);\n}\n",
        ),
        (
            "crates/am-engine/src/run.rs",
            "// The engine never calls begin_proposal_intent or apply_proposal (AD-15).\nconst WHY: &str = \"apply_proposal is the person's\";\n",
        ),
    ]
}

fn chain_tree(extra: &[(&str, &str)]) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let mut all = chain();
    for (file, _) in extra {
        all.retain(|(f, _)| f != file);
    }
    for (file, text) in all.iter().chain(extra.iter()) {
        common::write(tmp.path(), file, text);
    }
    tmp
}

#[test]
fn the_apply_chain_passes() {
    let tmp = chain_tree(&[]);
    let out = deps_at(tmp.path());
    assert!(out.status.success(), "{}", stderr(&out));
}

#[test]
fn the_binding_methods_elsewhere_are_a_finding() {
    for (what, file, source, line, name) in [
        (
            "the engine",
            "crates/am-engine/src/run.rs",
            "fn f(w: &am_store::Writer, i: NewIntent) {\n    let _ = w.begin_proposal_intent(Actor::Human { person: \"x\".into(), hat: \"y\".into() }, \"i\", i, \"p\");\n}\n",
            2,
            "begin_proposal_intent",
        ),
        (
            "another am-server file",
            "crates/am-server/src/proposal.rs",
            "fn f(w: &ConfigWriter, by: Actor) {\n    w\n        . apply_proposal (by);\n}\n",
            3,
            "apply_proposal",
        ),
        (
            "another am-store file",
            "crates/am-store/src/stop.rs",
            "fn f(w: &Writer, by: Actor) {\n    w.begin_proposal_intent(by);\n}\n",
            2,
            "begin_proposal_intent",
        ),
        (
            "a tool",
            "crates/am-tools/src/lib.rs",
            "fn f(w: &am_config::ConfigWriter, by: Actor) {\n    am_config::ConfigWriter :: apply_proposal(w, by);\n}\n",
            2,
            "apply_proposal",
        ),
    ] {
        let tmp = chain_tree(&[(file, source)]);
        let out = deps_at(tmp.path());
        let err = stderr(&out);
        assert!(!out.status.success(), "{what}: must fail: {err}");
        assert!(err.contains(&format!("{file}:{line}")), "{what}: {err}");
        assert!(err.contains(name), "{what}: {err}");
        assert!(err.contains("AD-15"), "{what}: {err}");
        for (ok, _) in chain() {
            if ok != file {
                assert!(
                    !err.contains(&format!("{ok}:")),
                    "{what}: {ok} is allowed: {err}"
                );
            }
        }
    }
}
