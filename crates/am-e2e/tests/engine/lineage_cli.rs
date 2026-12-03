//! Epic 3 story 17, `agentic lineage <id> [--project <folder>] [--format
//! text|json|markdown]` (AD-43; owner requirements 2026-12-03): it prints
//! the chain the library returns for a document version, an Inbox item, a
//! run or a step run; it is read-only (only read-only connections, no
//! writer command: every table keeps its rows and the lineage modules name
//! no writer); it shows no output text, key, secret or reasoning; its
//! fenced text is the gate's own helpers' (reused, not copied).
//!
//! FakeLlm only; generic ids (AD-23). Written before the command exists.
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/fanout.rs"]
mod fanout;

#[path = "support/lineage.rs"]
mod rig;

use std::path::Path;

use am_app::cli::lineage_from_db as print_from_db;
use am_app::lineage::Format;
use fanout::*;
use handoff::*;
use rig::*;
use support::*;

fn print(db: &Path, id: &str, format: Format) -> (i32, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = print_from_db(db, id, format, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// `agentic lineage <argv>` through the shipped entry point.
fn command(cli: &Cli, argv: &[&str]) -> (i32, String, String) {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::lineage(&argv, &cli.places, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// The row count of every table, by name.
fn counts(db: &Path) -> Vec<(String, i64)> {
    let raw = raw(db);
    let names: Vec<String> = raw
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    names
        .into_iter()
        .map(|n| {
            let c: i64 = raw
                .query_row(&format!("SELECT COUNT(*) FROM \"{n}\""), [], |r| r.get(0))
                .unwrap();
            (n, c)
        })
        .collect()
}

/// `agentic lineage <document-version-id>` prints the same chain as the
/// library: each node's step key, its seat and its Account and model, in
/// order, one line each; the Inbox item id and the run id print the same
/// nodes; the JSON is the library's value (every string redacted, so
/// equal when nothing was); and the text names no output of any step.
#[tokio::test]
async fn the_command_prints_the_same_chain_for_a_version_an_item_and_a_run() {
    let p = project();
    let c = full_chain(&p).await;
    let want = lineage(&p.db, &c.version);

    let (code, text, err) = print(&p.db, &c.version, Format::Text);

    assert_eq!(code, 0, "{err}");
    let mut at = 0;
    for n in &want.nodes {
        let line = n.id.to_string();
        let found = text[at..]
            .find(&line)
            .unwrap_or_else(|| panic!("{} not in order after {at}: {text}", n.id));
        at += found + line.len();
    }
    for seat in SEATS {
        assert!(text.contains(&format!("model-of-{seat}")), "{text}");
    }
    assert!(text.contains(&c.version), "{text}");
    for canary in [GATHERED, FIRST_SAYS, "The report body."] {
        assert!(!text.contains(canary), "no output text: {text}");
    }
    let draft = journal(&p.db)
        .items
        .into_iter()
        .find(|i| i.kind == am_domain::InboxKind::Draft)
        .unwrap();
    for id in [draft.id, c.taken.run_id.clone()] {
        let (code, other, err) = print(&p.db, &id, Format::Text);
        assert_eq!(code, 0, "{err}");
        for n in &want.nodes {
            assert!(other.contains(&n.id), "{id}: {other}");
        }
    }
    let (code, json, err) = print(&p.db, &c.version, Format::Json);
    assert_eq!(code, 0, "{err}");
    let got: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(got, want.to_json());
    let (code, md, err) = print(&p.db, &c.version, Format::Markdown);
    assert_eq!(code, 0, "{err}");
    for n in &want.nodes {
        assert!(md.contains(&n.id), "{md}");
    }
}

/// The command changes nothing: every table has the rows it had, in every
/// format, and for an unknown id.
#[tokio::test]
async fn the_command_writes_nothing() {
    let p = project();
    let c = full_chain(&p).await;
    let before = counts(&p.db);

    for format in [Format::Text, Format::Markdown, Format::Json] {
        let (code, _, err) = print(&p.db, &c.version, format);
        assert_eq!(code, 0, "{err}");
    }
    let (code, _, _) = print(&p.db, "no-such-id-0001", Format::Text);

    assert_eq!(code, 1);
    assert_eq!(counts(&p.db), before);
}

/// An id no table holds is exit 1 with words that name it; a missing id, an
/// unknown option or format is exit 2 with the usage; a project with no
/// database is exit 1 in words.
#[tokio::test]
async fn bad_ids_and_bad_usage_are_refused_in_words() {
    let p = project();
    let _ = full_chain(&p).await;

    let (code, out, err) = print(&p.db, "no-such-id-0001", Format::Text);
    assert_eq!(code, 1);
    assert!(out.is_empty(), "{out}");
    assert!(err.contains("no-such-id-0001"), "{err}");

    let cli = cli();
    let root = cli.copy_of("hand-offs");
    for argv in [
        vec![],
        vec!["--project", "x"],
        vec!["an-id", "--format", "pdf"],
        vec!["an-id", "--frobnicate"],
        vec!["one", "two"],
    ] {
        let (code, _, err) = command(&cli, &argv);
        assert_eq!(code, 2, "{argv:?}: {err}");
        assert!(err.contains("usage: agentic lineage"), "{err}");
    }
    let (code, _, err) = command(&cli, &["an-id", "--project", root.to_str().unwrap()]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("agentic"), "{err}");
}

/// Through `agentic run` and `agentic lineage --project`: a run's lineage
/// from its id lists its three steps in order, with a resolved producer for
/// each input, and prints nothing a step said.
#[tokio::test]
async fn the_command_reads_a_project_a_run_made() {
    let cli = cli();
    let root = cli.copy_of("hand-offs");
    let llm = texts(&[
        "the first version canary-a",
        "the edited version canary-b",
        r#"{"reasons":[]}"#,
    ]);
    let ran = cli.run(&root, "relay", local(llm)).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let (id, _) = ran.run_line();

    let (code, out, err) = command(&cli, &[id.as_str(), "--project", root.to_str().unwrap()]);

    assert_eq!(code, 0, "{err}");
    let mut at = 0;
    for key in ["draft", "edit", "check"] {
        let found = out[at..]
            .find(&format!("`{key}`"))
            .unwrap_or_else(|| panic!("step {key} not in order: {out}"));
        at += found;
    }
    assert!(
        !out.contains("canary-a") && !out.contains("canary-b"),
        "{out}"
    );
    let (code, json, err) = command(
        &cli,
        &[
            id.as_str(),
            "--project",
            root.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["nodes"].as_array().unwrap().len(), 3);
}

/// The lineage modules are read-only by construction (owner requirement):
/// they open nothing but a `Reader`, name no writer command and no
/// reader of a document's, a held version's, a reply's or reasoning's
/// text, and am-app's reuses the gate's helpers rather than copying them.
#[test]
fn the_lineage_modules_are_read_only_and_read_no_text() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../");
    let read = |rel: &str| std::fs::read_to_string(here.join(rel)).unwrap();
    let store = read("am-store/src/lineage.rs");
    let engine = read("am-engine/src/lineage.rs");
    let app = read("am-app/src/lineage.rs");
    let server = read("am-server/src/lineage.rs");
    for (name, src) in [
        ("store", &store),
        ("engine", &engine),
        ("app", &app),
        ("server", &server),
    ] {
        for forbidden in [
            "Writer",
            "WriteCommand",
            "Store::open",
            ".writer(",
            "INSERT ",
            "UPDATE ",
            "DELETE ",
            "document_version_text",
            "held_version_text_for_review",
            "delivered_document_text",
            "turn_replies",
            "prompt_parts",
            "result_text",
            "reasoning",
        ] {
            assert!(
                !src.contains(forbidden),
                "{name}/lineage.rs names `{forbidden}`"
            );
        }
    }
    assert!(app.contains("Reader::open"), "the command opens a Reader");
    assert!(
        app.contains("gate::payload_block") || app.contains("payload_block"),
        "the note is fenced with the gate's own helper"
    );
    for copied in [
        "fn payload_block",
        "fn segmented",
        "fn one_line",
        "PAYLOAD_PREFIX: &str",
    ] {
        assert!(!app.contains(copied), "am-app's lineage copies `{copied}`");
    }
}
