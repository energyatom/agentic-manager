//! Epic 3 story 16 (AD-29 as amended, AD-42, AD-15; plan X1 to X3, owner
//! Q5): `cargo xtask check-deps` call-site rules for the AI review gate,
//! over whole-file shipped text (whitespace around `.` and `::` normalised,
//! line breaks joined):
//!
//! - X1: the reviewer reads its payload only through the engine driver's
//!   one hand-off input assembly (`fn hand_off_input` in
//!   `crates/am-engine/src/run.rs`); a `delivered_document_text` call in the
//!   review driver, `crates/am-engine/src/review.rs`, fails, even inside a
//!   function of the same name there.
//! - X2: `verdict::read`, the verdict grammar, is called only in the review
//!   driver; a call (by path, spaced, through an import or an alias) in the
//!   engine's `run.rs`, another engine file, am-app or am-server fails.
//! - X3: the review driver never names `HumanActor`, `resolve_inbox_item`
//!   or `answer_question` (AD-15: only a person resolves an Inbox item).
//!
//! Each finding names the file and line. Tests, comments and literals are
//! not shipped code. Written before the X2 rule exists (tester,
//! 2026-12-02).
#![forbid(unsafe_code)]

mod common;

use common::{repo_root, stderr, xtask};

fn metadata(name: &str) -> String {
    repo_root()
        .join("xtask/tests/fixtures/metadata")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn deps_at(root: &std::path::Path) -> std::process::Output {
    xtask(&[
        "check-deps",
        "--metadata",
        &metadata("clean.json"),
        "--root",
        &root.to_string_lossy(),
    ])
}

const REVIEW: &str = "crates/am-engine/src/review.rs";
const VERDICT: &str = "crates/am-engine/src/verdict.rs";
const DRIVER: &str = "crates/am-engine/src/run.rs";
const STORE_HANDOFF: &str = "crates/am-store/src/handoff.rs";

/// The store's delivered-version reader.
const STORE: &str = "impl Reader {\n    pub fn delivered_document_text(&self, d: &str) -> Result<Option<String>, ()> { Ok(None) }\n}\n";

/// The engine driver with its one hand-off input assembly.
const RUN: &str = "fn hand_off_input(r: &am_store::Reader, d: &str) -> Option<String> {\n    r.delivered_document_text(d).unwrap()\n}\npub fn review_payload(r: &am_store::Reader, d: &str) -> Option<String> {\n    hand_off_input(r, d)\n}\n";

/// The verdict grammar's definition, with a doc example naming its call.
const VERDICT_SRC: &str = "use am_domain::StopReason;\npub struct ReviewReply { pub text: String, pub stop: StopReason, pub tool_calls: usize }\npub enum Reading { Clear(Verdict), Unclear(Unclear) }\n/// ```\n/// let r = am_engine::verdict::read(&reply, None);\n/// ```\npub fn read(reply: &ReviewReply, branch_keys: Option<&[String]>) -> Reading {\n    todo!()\n}\n";

/// The review driver: it reads the payload through the driver's assembly,
/// calls the grammar (once, and once more for the repair) and names no
/// Human-only path; a comment and a literal mention them.
const REVIEW_SRC: &str = "use crate::verdict::{self, ReviewReply, Reading};\n// Never HumanActor, resolve_inbox_item or answer_question here (AD-15);\n// the payload comes from crate::run::review_payload, never delivered_document_text.\nconst WHY: &str = \"verdict::read is called only here; never .delivered_document_text( or HumanActor::new\";\npub fn judge(reply: &ReviewReply, keys: Option<&[String]>) -> Reading {\n    verdict::read(reply, keys)\n}\npub fn judge_repair(reply: &ReviewReply, keys: Option<&[String]>) -> Reading {\n    crate::verdict::read(reply, keys)\n}\npub fn payload(r: &am_store::Reader, d: &str) -> Option<String> {\n    crate::run::review_payload(r, d)\n}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn reads() {\n        let _ = super::verdict::read(&reply(), None);\n    }\n}\n";

fn base_files() -> Vec<(&'static str, &'static str)> {
    vec![
        (STORE_HANDOFF, STORE),
        (DRIVER, RUN),
        (VERDICT, VERDICT_SRC),
        (REVIEW, REVIEW_SRC),
        (
            "crates/am-engine/tests/review_gate.rs",
            "fn t(r: &am_store::Reader, x: &ReviewReply) {\n    let _ = am_engine::verdict::read(x, None);\n    let _ = r.delivered_document_text(\"d\");\n    let _: Option<HumanActor> = None;\n}\n",
        ),
    ]
}

/// A tree of the base files with `files` replacing or adding to them.
fn tree(files: &[(&str, &str)]) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let mut all = base_files();
    for (file, _) in files {
        all.retain(|(f, _)| f != file);
    }
    for (file, text) in all.iter().chain(files.iter()) {
        common::write(tmp.path(), file, text);
    }
    tmp
}

/// The lines holding one of the `|`-separated markers.
fn lines_holding(source: &str, marker: &str) -> Vec<usize> {
    source
        .lines()
        .enumerate()
        .filter(|(_, l)| marker.split('|').any(|m| l.contains(m)))
        .map(|(i, _)| i + 1)
        .collect()
}

/// `check-deps` with `(file, source)` planted fails, naming `file:<line>`
/// for a line holding `marker` and every one of `words`.
fn refused(what: &str, file: &str, source: &str, marker: &str, words: &[&str]) {
    let tmp = tree(&[(file, source)]);
    let out = deps_at(tmp.path());
    let err = stderr(&out);
    assert!(!out.status.success(), "{what}: must fail: {err}");
    let lines = lines_holding(source, marker);
    assert!(!lines.is_empty(), "{what}: the source holds {marker}");
    assert!(
        lines.iter().any(|n| err.contains(&format!("{file}:{n}"))),
        "{what}: names {file} at a line holding {marker} ({lines:?}): {err}"
    );
    for w in words {
        assert!(err.contains(w), "{what}: names `{w}`: {err}");
    }
}

/// The base tree passes: the grammar's definition, its calls in the review
/// driver (and the driver's own unit test), the one assembly call, tests,
/// comments and literals.
#[test]
fn the_allowed_review_sites_pass() {
    let tmp = tree(&[]);
    let out = deps_at(tmp.path());
    assert!(out.status.success(), "{}", stderr(&out));
}

// ------------------------------------------------------------ X1

/// X1 (Q5): the reviewer reads the payload only through `fn
/// hand_off_input` in the driver; a planted `delivered_document_text` call
/// in the review driver fails (by method, by path, split over lines, or
/// inside a function of the same name in review.rs). The shipped tree
/// passes with its one caller.
#[test]
fn the_reviewer_reads_the_payload_only_through_hand_off_input() {
    let shipped = xtask(&["check-deps"]);
    assert!(
        shipped.status.success(),
        "the shipped tree passes: {}",
        stderr(&shipped)
    );
    // The shipped tree has exactly one caller outside am-store.
    let mut callers = Vec::new();
    for dir in [
        "crates/am-engine/src",
        "crates/am-app/src",
        "crates/am-server/src",
    ] {
        for e in walk(&repo_root().join(dir)) {
            let text = std::fs::read_to_string(&e).unwrap();
            let n = text.matches("delivered_document_text").count();
            if n > 0 {
                callers.push((e.display().to_string(), n));
            }
        }
    }
    assert_eq!(callers.len(), 1, "one caller file: {callers:?}");
    assert!(
        callers[0].0.ends_with("crates/am-engine/src/run.rs"),
        "{callers:?}"
    );

    for (what, source) in [
        (
            "a method call in the review driver",
            "pub fn payload(r: &am_store::Reader, d: &str) -> Option<String> {\n    r.delivered_document_text(d).unwrap()\n}\n",
        ),
        (
            "a path call in the review driver",
            "pub fn payload(r: &am_store::Reader, d: &str) -> Option<String> {\n    am_store::Reader::delivered_document_text(r, d).unwrap()\n}\n",
        ),
        (
            "a call split over lines",
            "pub fn payload(r: &am_store::Reader, d: &str) -> Option<String> {\n    r\n        .delivered_document_text(d)\n        .unwrap()\n}\n",
        ),
        (
            "a function of the same name in review.rs",
            "fn hand_off_input(r: &am_store::Reader, d: &str) -> Option<String> {\n    r.delivered_document_text(d).unwrap()\n}\n",
        ),
        (
            "beside an honest call of the assembly",
            "pub fn payload(r: &am_store::Reader, d: &str) -> Option<String> {\n    let _ = crate::run::review_payload(r, d);\n    r . delivered_document_text (d).unwrap()\n}\n",
        ),
    ] {
        refused(
            what,
            REVIEW,
            source,
            "delivered_document_text",
            &["delivered_document_text"],
        );
    }
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
    out
}

// ------------------------------------------------------------ X2

/// X2 (C4): `verdict::read` is called only in the review driver. Planted
/// calls in the engine's driver `run.rs` (by path, `crate::` path, spaced
/// `::`, split over lines), in another engine file, through a `use` import
/// or an alias, in am-app and in am-server fail, naming the file, the line
/// and `verdict`.
#[test]
fn verdict_read_is_called_only_in_the_review_driver() {
    for (what, file, source, marker) in [
        (
            "a path call in run.rs",
            DRIVER,
            "fn hand_off_input(r: &am_store::Reader, d: &str) -> Option<String> {\n    r.delivered_document_text(d).unwrap()\n}\nfn shortcut(x: &ReviewReply) -> bool {\n    matches!(verdict::read(x, None), Reading::Clear(_))\n}\n",
            "verdict::read",
        ),
        (
            "a crate path call in run.rs",
            DRIVER,
            "fn hand_off_input(r: &am_store::Reader, d: &str) -> Option<String> {\n    r.delivered_document_text(d).unwrap()\n}\nfn shortcut(x: &ReviewReply) -> Reading {\n    crate::verdict::read(x, None)\n}\n",
            "verdict::read",
        ),
        (
            "spaces around :: in run.rs",
            DRIVER,
            "fn hand_off_input(r: &am_store::Reader, d: &str) -> Option<String> {\n    r.delivered_document_text(d).unwrap()\n}\nfn shortcut(x: &ReviewReply) -> Reading {\n    crate :: verdict :: read (x, None)\n}\n",
            "verdict :: read",
        ),
        (
            "a call split over lines in run.rs",
            DRIVER,
            "fn hand_off_input(r: &am_store::Reader, d: &str) -> Option<String> {\n    r.delivered_document_text(d).unwrap()\n}\nfn shortcut(x: &ReviewReply) -> Reading {\n    crate::verdict::\n        read(x, None)\n}\n",
            "crate::verdict::|read(x, None)",
        ),
        (
            "an import in run.rs",
            DRIVER,
            "use crate::verdict::read;\nfn hand_off_input(r: &am_store::Reader, d: &str) -> Option<String> {\n    r.delivered_document_text(d).unwrap()\n}\nfn shortcut(x: &ReviewReply) -> Reading {\n    read(x, None)\n}\n",
            "verdict::read",
        ),
        (
            "an alias in another engine file",
            "crates/am-engine/src/gate.rs",
            "use crate::verdict::read as judge;\nfn shortcut(x: &ReviewReply) -> Reading {\n    judge(x, None)\n}\n",
            "verdict::read",
        ),
        (
            "an import group in another engine file",
            "crates/am-engine/src/fanout.rs",
            "use crate::verdict::{read, Reading};\nfn shortcut(x: &ReviewReply) -> Reading {\n    read(x, None)\n}\n",
            "verdict::{read",
        ),
        (
            "a call in am-app",
            "crates/am-app/src/run.rs",
            "pub fn shortcut(x: &am_engine::verdict::ReviewReply) -> bool {\n    matches!(am_engine::verdict::read(x, None), am_engine::verdict::Reading::Clear(_))\n}\n",
            "verdict::read(",
        ),
        (
            "a call in am-app's gate",
            "crates/am-app/src/gate.rs",
            "use am_engine::verdict;\npub fn shortcut(x: &verdict::ReviewReply) -> verdict::Reading {\n    verdict::read(x, None)\n}\n",
            "verdict::read(",
        ),
        (
            "a call in am-server",
            "crates/am-server/src/runs.rs",
            "pub fn shortcut(x: &am_engine::verdict::ReviewReply) -> am_engine::verdict::Reading {\n    am_engine::verdict::read(x, None)\n}\n",
            "verdict::read(",
        ),
    ] {
        refused(what, file, source, marker, &["verdict"]);
    }
}

// ------------------------------------------------------------ X3

/// X3 (C1, AD-15): the review driver never names `HumanActor` (its type or
/// `::new`), `resolve_inbox_item` or `answer_question`; a planted use fails,
/// naming the file, the line and the token.
#[test]
fn human_actor_is_never_named_in_the_review_driver() {
    for (what, source, marker) in [
        (
            "HumanActor::new",
            "pub fn forge(hat: &str) -> am_domain::HumanActor {\n    am_domain::HumanActor::new(hat)\n}\n",
            "HumanActor",
        ),
        (
            "HumanActor imported",
            "use am_domain::HumanActor;\npub fn forge(h: Option<HumanActor>) -> bool {\n    h.is_some()\n}\n",
            "HumanActor",
        ),
        (
            "resolve_inbox_item",
            "pub fn release(w: &am_store::Writer, h: am_domain::Actor, id: &str) {\n    let _ = w.resolve_inbox_item(h, id);\n}\n",
            "resolve_inbox_item",
        ),
        (
            "resolve_inbox_item split over lines",
            "pub fn release(w: &am_store::Writer, h: am_domain::Actor, id: &str) {\n    let _ = w\n        . resolve_inbox_item (h, id);\n}\n",
            "resolve_inbox_item",
        ),
        (
            "answer_question",
            "pub fn answer(w: &am_store::Writer, id: &str) {\n    let _ = w.answer_question(id, \"approve\");\n}\n",
            "answer_question",
        ),
        (
            "an alias of HumanActor",
            "use am_domain::HumanActor as Person;\npub fn forge(p: Option<Person>) -> bool {\n    p.is_some()\n}\n",
            "HumanActor",
        ),
    ] {
        let source = format!("{REVIEW_SRC}{source}");
        refused(what, REVIEW, &source, marker, &[marker]);
    }
}
