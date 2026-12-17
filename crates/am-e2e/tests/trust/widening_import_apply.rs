//! Trust test, story 4.11b (R12; AD-15, AD-16, AD-38; ticket 11's verify):
//! the sample company's template imported into a Blank project. `agentic
//! import` records the import Proposal and writes nothing to the project;
//! the UI-class route answers call 1 with the diff and every widening and
//! writes nothing; call 2 with the confirm token writes every file as
//! imported, copies the template's seed files sha-identical into the
//! runtime folder's `knowledge/` (never the project), leaves no
//! `runtime-seed/` or `.agentic/` in the project, and the project
//! validates. A second apply is refused. The API pinned is in
//! `support/import.rs`. No model, no network. Written before the apply
//! exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/import.rs"]
mod import;

use am_api::{ImportAppliedDto, ImportProposalDto};
use import::*;
use server::TOKEN_HEADER;

#[tokio::test]
async fn the_sample_template_into_a_blank_project_applies_only_with_the_token() {
    let cli = support::cli();
    let (template, _) = sample();
    let (root, id) = opened_with(&cli, &blank_template(), &template).await;
    let p = served(&cli, &root).await;

    // The list is a CLI-class read.
    let r = p.rig.get(IMPORTS, &[(TOKEN_HEADER, p.rig.token())]).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.body.contains("\"createdAt\""), "camelCase: {}", r.body);
    let listed: Vec<ImportProposalDto> = serde_json::from_str(&r.body).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, id);
    assert!(!listed[0].applied);
    assert!(
        listed[0].source.untrusted,
        "the source is shown as untrusted"
    );

    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let before = project_tree(&root);
    let history = p.history_count();
    let (issued, token) = p.call_one(&s, &mut ws, &id).await;
    let preview = issued.preview.expect("the import's preview");
    assert!(
        !preview.widenings.is_empty(),
        "the template widens a Blank project"
    );
    assert!(preview.widenings.iter().all(|w| w.untrusted));
    assert!(preview.diff.untrusted);
    assert!(
        preview.diff.text.contains("company.yaml"),
        "{}",
        preview.diff.text
    );
    assert_eq!(project_tree(&root), before, "call 1 writes nothing");
    assert_eq!(p.history_count(), history);

    let r = p.apply(&s, &id, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let applied: ImportAppliedDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(applied.id, id);
    assert!(!applied.history_ids.is_empty());

    // Every taken file holds the template's bytes, exactly.
    let source = files_of(&template);
    let now = files_of(&root);
    for path in source.keys().filter(|k| {
        k.starts_with("seats/")
            || k.starts_with("workflows/")
            || (k.starts_with("skills/") && k.ends_with("SKILL.md"))
    }) {
        assert_eq!(now.get(path), source.get(path), "{path} as imported");
    }
    // The seed files: in the runtime folder, sha-identical; never in the project.
    let seeds: Vec<(&String, &Vec<u8>)> = source
        .iter()
        .filter(|(k, _)| k.starts_with("runtime-seed/knowledge/"))
        .collect();
    assert!(!seeds.is_empty());
    for (path, bytes) in seeds {
        let rel = path.trim_start_matches("runtime-seed/knowledge/");
        let copied = std::fs::read(p.knowledge.join(rel))
            .unwrap_or_else(|e| panic!("{path} copied to the runtime folder: {e}"));
        assert_eq!(sha(&copied), sha(bytes), "{path}");
        assert!(applied.seed_files.iter().any(|f| f == path), "{path}");
    }
    assert!(
        !root.join(am_domain::runtime::RUNTIME_SEED).exists(),
        "no seed in the project"
    );
    assert!(
        !root.join(am_domain::runtime::LEGACY_DIR).exists(),
        "no runtime folder in the project"
    );
    assert!(
        !root.join("files").exists(),
        "folder files are never imported"
    );

    // validate-after-apply: the project loads with no error.
    let loaded = am_config::load(&root).unwrap();
    let errors: Vec<_> = loaded
        .findings
        .iter()
        .filter(|f| f.severity == am_config::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");

    let record = recorded(&cli, &root);
    assert!(record.applied.is_some(), "the application is recorded");

    // Applied once: call 1 again is refused; nothing is written.
    let after = project_tree(&root);
    let r = p.apply(&s, &id, "{}").await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(code(&r), "import-applied");
    assert_eq!(project_tree(&root), after);

    // An unknown id.
    let r = p.apply(&s, "no-such-import", "{}").await;
    assert_eq!(r.status, 404, "{}", r.text());
    assert_eq!(code(&r), "import-not-found");
}
