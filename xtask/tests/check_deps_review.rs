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

// ------------------------------------------------------------ X4 (3.16b)

/// The gate's review display, the one allowed caller of the gate-only
/// reader (AD-29 "Person review reads", owner 2026-12-03).
const GATE_APP: &str = "crates/am-app/src/gate.rs";
const STORE_DOCUMENTS: &str = "crates/am-store/src/documents.rs";

/// The store's gate-only reader of a held version.
const HELD_READER: &str = "impl Reader {\n    pub fn held_version_text_for_review(&self, item: &str) -> Result<String, ()> { Err(()) }\n}\n";

/// `agentic gate`'s review display with its one call; a comment and a
/// literal name it too.
const GATE_SRC: &str = "// The held text comes only from held_version_text_for_review (AD-29).\nconst WHY: &str = \"held_version_text_for_review is called only here\";\nfn decide(reader: &am_store::Reader, item: &str) -> Option<String> {\n    reader.held_version_text_for_review(item).ok()\n}\n";

/// A tree of the base files, the store's reader, the gate's one call and
/// a test calling it, with `files` replacing or adding to them.
fn held_tree(files: &[(&str, &str)]) -> tempfile::TempDir {
    let mut all: Vec<(&str, &str)> = vec![
        (STORE_DOCUMENTS, HELD_READER),
        (GATE_APP, GATE_SRC),
        (
            "crates/am-app/tests/review_gate_display.rs",
            "fn t(r: &am_store::Reader) {\n    let _ = r.held_version_text_for_review(\"i\");\n}\n",
        ),
    ];
    for (file, _) in files {
        all.retain(|(f, _)| f != file);
    }
    all.extend(files.iter().copied());
    tree(&all)
}

/// X4 (3.16b, owner item (a), AD-29 "Person review reads"):
/// `held_version_text_for_review` is called only in `agentic gate`'s review
/// display, `crates/am-app/src/gate.rs`. The shipped tree passes and has
/// exactly that one caller outside am-store; the base tree with the gate's
/// call (and a test's) passes; a planted call in am-engine (the driver
/// `run.rs`, the review driver, an engine file named `gate.rs`), in
/// another am-app file (`run.rs`) and in am-server fails, naming the file,
/// the line and the reader (by method, by path, split over lines, through
/// an alias of the reader type).
#[test]
fn the_held_version_reader_is_called_only_in_the_gate_display() {
    let shipped = xtask(&["check-deps"]);
    assert!(
        shipped.status.success(),
        "the shipped tree passes: {}",
        stderr(&shipped)
    );
    let mut callers = Vec::new();
    for dir in [
        "crates/am-engine/src",
        "crates/am-app/src",
        "crates/am-server/src",
        "crates/am-config/src",
        "crates/am-tools/src",
        "crates/am-providers/src",
    ] {
        for e in walk(&repo_root().join(dir)) {
            let text = std::fs::read_to_string(&e).unwrap();
            if text.contains("held_version_text_for_review(") {
                callers.push(e.display().to_string());
            }
        }
    }
    assert_eq!(
        callers.len(),
        1,
        "exactly one shipped caller file outside am-store: {callers:?}"
    );
    assert!(callers[0].ends_with(GATE_APP), "{callers:?}");

    let base = held_tree(&[]);
    let out = deps_at(base.path());
    assert!(
        out.status.success(),
        "the gate's one call passes: {}",
        stderr(&out)
    );

    let method = "pub fn peek(r: &am_store::Reader, item: &str) -> Option<String> {\n    r.held_version_text_for_review(item).ok()\n}\n";
    let path = "pub fn peek(r: &am_store::Reader, item: &str) -> Option<String> {\n    am_store::Reader::held_version_text_for_review(r, item).ok()\n}\n";
    let split = "pub fn peek(r: &am_store::Reader, item: &str) -> Option<String> {\n    r\n        . held_version_text_for_review (item)\n        .ok()\n}\n";
    let alias = "use am_store::Reader as Journal;\npub fn peek(r: &Journal, item: &str) -> Option<String> {\n    Journal::held_version_text_for_review(r, item).ok()\n}\n";
    let run_with = format!("{RUN}{method}");
    let review_with = format!("{REVIEW_SRC}{split}");
    for (what, file, source) in [
        (
            "a method call in the engine driver",
            DRIVER,
            run_with.as_str(),
        ),
        (
            "a call split over lines in the review driver",
            REVIEW,
            review_with.as_str(),
        ),
        (
            "a path call in an engine file named gate.rs",
            "crates/am-engine/src/gate.rs",
            path,
        ),
        (
            "a method call in am-app's run.rs",
            "crates/am-app/src/run.rs",
            method,
        ),
        (
            "an alias call in am-app's run.rs",
            "crates/am-app/src/run.rs",
            alias,
        ),
        (
            "a method call in am-server",
            "crates/am-server/src/inbox.rs",
            method,
        ),
        (
            "a path call in am-server",
            "crates/am-server/src/runs.rs",
            path,
        ),
    ] {
        let tmp = held_tree(&[(file, source)]);
        let out = deps_at(tmp.path());
        let err = stderr(&out);
        assert!(!out.status.success(), "{what}: must fail: {err}");
        let lines = lines_holding(source, "held_version_text_for_review");
        assert!(
            lines.iter().any(|n| err.contains(&format!("{file}:{n}"))),
            "{what}: names {file} at a line holding the reader ({lines:?}): {err}"
        );
        assert!(
            err.contains("held_version_text_for_review"),
            "{what}: names the reader: {err}"
        );
    }
}

// ------------------------------------------------------------ X4, round 2

/// The person review display in `agentic gate`: the method `decide` of
/// `impl Gate` in `crates/am-app/src/gate.rs` (the shipped call site).
const GATE_DISPLAY: &str = "struct Gate;\nimpl Gate {\n    /// The review display: the held text through the gate-only reader.\n    async fn decide(&mut self, reader: &am_store::Reader, item: &InboxItemRow) -> Result<(), String> {\n        match reader.held_version_text_for_review(&item.id) {\n            Ok(held) => self.show(&held),\n            Err(e) => self.show(&e.to_string()),\n        }\n        Ok(())\n    }\n}\n";

/// X4 round 2 (AD-29 "Person review reads"): inside `gate.rs` the reader is
/// called only in its review display, `fn decide`. The call there passes;
/// a planted call in another function of `gate.rs` (a free function, or
/// another method of `impl Gate`, by method or by path) fails, naming the
/// file, the line and the reader.
#[test]
fn the_held_version_reader_is_called_only_in_the_review_display_function_of_gate() {
    let base = held_tree(&[(GATE_APP, GATE_DISPLAY)]);
    let out = deps_at(base.path());
    assert!(
        out.status.success(),
        "the call inside `fn decide` passes: {}",
        stderr(&out)
    );

    let free = format!(
        "{GATE_DISPLAY}pub fn peek(r: &am_store::Reader, item: &str) -> Option<String> {{\n    r.held_version_text_for_review(item).ok()\n}}\n"
    );
    let by_path = format!(
        "{GATE_DISPLAY}fn peek(r: &am_store::Reader, item: &str) -> Option<String> {{\n    am_store::Reader::held_version_text_for_review(r, item).ok()\n}}\n"
    );
    let other_method = "struct Gate;\nimpl Gate {\n    async fn decide(&mut self, reader: &am_store::Reader, item: &InboxItemRow) -> Result<(), String> {\n        match reader.held_version_text_for_review(&item.id) {\n            Ok(held) => self.show(&held),\n            Err(e) => self.show(&e.to_string()),\n        }\n        Ok(())\n    }\n    fn dismiss(&mut self, reader: &am_store::Reader, item: &InboxItemRow) {\n        let _ = reader.held_version_text_for_review(&item.id);\n    }\n}\n".to_string();
    for (what, source) in [
        ("a free function in gate.rs", free),
        ("a path call in another function of gate.rs", by_path),
        ("another method of impl Gate", other_method),
    ] {
        let tmp = held_tree(&[(GATE_APP, source.as_str())]);
        let out = deps_at(tmp.path());
        let err = stderr(&out);
        assert!(!out.status.success(), "{what}: must fail: {err}");
        // The planted call is the last line naming the reader.
        let planted = *lines_holding(&source, "held_version_text_for_review")
            .last()
            .unwrap();
        assert!(
            err.contains(&format!("{GATE_APP}:{planted}")),
            "{what}: names {GATE_APP}:{planted}: {err}"
        );
        assert!(
            err.contains("held_version_text_for_review"),
            "{what}: names the reader: {err}"
        );
    }
}
