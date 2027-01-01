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

#[path = "../engine/support/schedule.rs"]
mod schedule;

use std::os::unix::fs::PermissionsExt;

use am_api::{ImportAppliedDto, ImportProposalDto};
use am_domain::widening::WideningConsent;
use am_server::ImportRefusalKind;
use import::*;
use server::TOKEN_HEADER;

/// The sample's seed files: (path under `runtime-seed/knowledge/`, bytes).
fn seeds_of(template: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    files_of(template)
        .into_iter()
        .filter_map(|(k, v)| {
            k.strip_prefix("runtime-seed/knowledge/")
                .map(|rel| (rel.to_string(), v))
        })
        .collect()
}

/// Every schedule's state after the scheduler synced the project's config
/// once (the loop's own sync, with the project's config as it is now).
async fn synced_schedule_states(p: &Served) -> Vec<(String, String)> {
    let config = schedule::Config::valid(vec![]);
    config.set(am_app::schedules::schedule_config(&p.root));
    let clock = am_testkit::FakeClock::at(support::CLOCK);
    let driver = schedule::FakeDriver::new(&p.db);
    let mut l = schedule::schedule_loop(&p.store, &clock, driver, &config);
    schedule::tick(&mut l).await;
    am_engine::scheduler::list(&p.store.reader().unwrap())
        .unwrap()
        .into_iter()
        .map(|e| (e.workflow, e.state))
        .collect()
}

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

    // Round 1: the imported workflows' schedules show paused once the
    // scheduler syncs them; none is active.
    let states = synced_schedule_states(&p).await;
    assert!(!states.is_empty(), "the sample brings schedules");
    assert!(
        states.iter().all(|(_, s)| s == "paused:owner"),
        "{states:?}"
    );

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

/// Round 1: a seed file's target in the runtime folder holding other bytes
/// refuses the apply at call 1; nothing is written and the file there is
/// kept.
#[tokio::test]
async fn a_seed_target_holding_other_bytes_refuses_the_apply() {
    let cli = support::cli();
    let (template, _) = sample();
    let (root, id) = opened_with(&cli, &blank_template(), &template).await;
    let p = served(&cli, &root).await;
    let (rel, _) = seeds_of(&template).into_iter().next().expect("a seed");
    let at = p.knowledge.join(&rel);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(&at, b"the owner's own file").unwrap();

    let s = p.rig.sign_in().await;
    let _ws = p.rig.events_with_session(&s, None).await;
    let before = project_tree(&root);
    let history = p.history_count();
    let r = p.apply(&s, &id, "{}").await;
    assert_eq!(r.status, 422, "{}", r.text());
    assert_eq!(code(&r), "import-invalid");
    assert!(r.body.contains("never replaces a seed file"), "{}", r.body);
    assert_eq!(project_tree(&root), before, "nothing written");
    assert_eq!(p.history_count(), history);
    assert_eq!(std::fs::read(&at).unwrap(), b"the owner's own file");
    assert!(recorded(&cli, &root).applied.is_none());
}

/// Round 1 (L1): a seed folder in the runtime folder that is a symlink
/// refuses the apply; nothing lands where it points.
#[tokio::test]
async fn a_symlinked_seed_folder_refuses_the_apply_and_nothing_lands_outside() {
    let cli = support::cli();
    let (template, _) = sample();
    let (root, id) = opened_with(&cli, &blank_template(), &template).await;
    let p = served(&cli, &root).await;
    let (rel, _) = seeds_of(&template).into_iter().next().expect("a seed");
    let dir = rel.split('/').next().unwrap().to_string();
    let outside = cli.dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(&p.knowledge).unwrap();
    std::os::unix::fs::symlink(&outside, p.knowledge.join(&dir)).unwrap();

    let s = p.rig.sign_in().await;
    let _ws = p.rig.events_with_session(&s, None).await;
    let before = project_tree(&root);
    let r = p.apply(&s, &id, "{}").await;
    assert_eq!(r.status, 422, "{}", r.text());
    assert_eq!(code(&r), "import-invalid");
    assert_eq!(project_tree(&root), before, "nothing written");
    assert!(
        std::fs::read_dir(&outside).unwrap().next().is_none(),
        "nothing lands where the link points"
    );
}

/// Round 1 (L2): an apply that stops part-way (a folder the writer cannot
/// write) answers what was written, leaves the record unapplied, and the
/// same record applies after the cause is fixed: a new call 1 (the plan
/// recomputed against the project as it is) and a new token. Here the
/// project still validates part-way (one seat written, its workflow not).
#[tokio::test]
async fn an_apply_stopped_part_way_leaves_the_record_unapplied_and_it_applies_again() {
    let cli = support::cli();
    let (template, fixture) = sample();
    let team = fixture["teams"][0]["id"].as_str().unwrap().to_string();
    let (out, seat, workflow) = edited_department(&cli, &template, &team);
    let (root, id) = opened_with(&cli, &template, &out).await;
    let p = served(&cli, &root).await;
    let workflows = root.join("workflows");
    let wf = format!("workflows/{workflow}.yaml");
    let wf_before = std::fs::read(root.join(&wf)).unwrap();
    std::fs::set_permissions(&workflows, std::fs::Permissions::from_mode(0o555)).unwrap();

    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let history = p.history_count();
    let (_, token) = p.call_one(&s, &mut ws, &id).await;
    let r = p.apply(&s, &id, &with_token(&token)).await;
    std::fs::set_permissions(&workflows, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(r.status, 500, "{}", r.text());
    assert_eq!(code(&r), "import-failed");
    assert!(r.body.contains(&seat), "names what was written: {}", r.body);
    assert!(r.body.contains("Apply the same import again"), "{}", r.body);
    assert_eq!(p.history_count(), history + 1, "the seat was written");
    assert_eq!(std::fs::read(root.join(&wf)).unwrap(), wf_before);
    assert!(
        recorded(&cli, &root).applied.is_none(),
        "not marked applied"
    );

    let (issued, token) = p.call_one(&s, &mut ws, &id).await;
    let diff = issued.preview.expect("a preview").diff.text;
    assert!(diff.contains(&wf), "{diff}");
    let r = p.apply(&s, &id, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        std::fs::read(root.join(&wf)).unwrap(),
        std::fs::read(out.join(&wf)).unwrap()
    );
    assert_eq!(
        std::fs::read(root.join(&seat)).unwrap(),
        std::fs::read(out.join(&seat)).unwrap()
    );
    assert!(recorded(&cli, &root).applied.is_some());
}

/// Round 1 (L2): when the files written before the stop leave the project
/// with errors (here, the sample into Blank stopped before its
/// workflows), the same import is refused in words naming `agentic
/// validate` until they are fixed; nothing more is written.
#[tokio::test]
async fn after_a_stop_that_leaves_errors_applying_again_is_refused_naming_validate() {
    let cli = support::cli();
    let (template, _) = sample();
    let (root, id) = opened_with(&cli, &blank_template(), &template).await;
    let p = served(&cli, &root).await;
    let workflows = root.join("workflows");
    std::fs::create_dir(&workflows).unwrap();
    std::fs::set_permissions(&workflows, std::fs::Permissions::from_mode(0o555)).unwrap();

    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let (_, token) = p.call_one(&s, &mut ws, &id).await;
    let r = p.apply(&s, &id, &with_token(&token)).await;
    std::fs::set_permissions(&workflows, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(r.status, 500, "{}", r.text());
    // Story 5.11: the app's import dialog shows these words, so they name no
    // command; they still say that the apply waits for the errors.
    assert!(!r.body.contains("agentic "), "{}", r.body);
    assert!(
        r.body.contains("refused until they are fixed"),
        "{}",
        r.body
    );
    assert!(recorded(&cli, &root).applied.is_none());

    let before = project_tree(&root);
    let history = p.history_count();
    let r = p.apply(&s, &id, "{}").await;
    assert_eq!(r.status, 422, "{}", r.text());
    assert_eq!(code(&r), "import-invalid");
    assert!(r.body.contains("agentic validate"), "{}", r.body);
    assert_eq!(project_tree(&root), before);
    assert_eq!(p.history_count(), history);
}

/// Round 1: the applier refuses a consent that does not cover every
/// widening of the plan (the route mints it from the widenings it showed,
/// and its token is bound to the plan's fingerprint, which holds them);
/// nothing is written.
#[tokio::test]
async fn a_consent_short_of_the_plans_widenings_is_refused_by_the_applier() {
    let cli = support::cli();
    let (template, _) = sample();
    let (root, id) = opened_with(&cli, &blank_template(), &template).await;
    let p = served(&cli, &root).await;
    let applier = am_app::import_apply::applier(&root, &p.store, p.knowledge.clone(), Vec::new());
    let preview = applier.check(&id).unwrap();
    assert!(!preview.widenings.is_empty());
    let short = &preview.widenings[..preview.widenings.len() - 1];
    let before = project_tree(&root);
    let history = p.history_count();
    let refused = applier
        .apply(
            support::owner(),
            &id,
            &preview.fingerprint,
            &WideningConsent::listed(short),
        )
        .unwrap_err();
    assert_eq!(refused.kind, ImportRefusalKind::Invalid, "{refused:?}");
    assert!(refused.words.contains("widens"), "{}", refused.words);
    assert_eq!(project_tree(&root), before, "nothing written");
    assert_eq!(p.history_count(), history);
    assert!(recorded(&cli, &root).applied.is_none());
}
