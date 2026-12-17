//! Epic 3 story 13, "Golden Company A run" (plan
//! the story plan of ticket 3.13; after story 3.24's golden copy;
//! AD-8, AD-10, AD-23, AD-33, AD-40..AD-43).
//!
//! The sample company is validated as `just validate` validates it, then
//! its R1 flow (the flow `fixtures/templates/sample.json` names as
//! `report_flow`), as the
//! reference sample holds it, runs through the shipped `agentic run` in
//! process to its end, on one FakeLlm script per seat that has a model:
//! the reviewer's review returns the reviewed draft once, then accepts it, and
//! the Owner's `gate: review` step is answered by a scripted `agentic gate`
//! on a FakeTerminal. The journal, the offered tools of every attempt, the
//! tables, the documents, the ledger per seat (each branch its own), the
//! Inbox and the lineage of R1's last version are the snapshot, compared
//! with the hand-written `fixtures/golden/<flow>/snapshot.txt`.
//!
//! Three variants: a branch whose script faults (the fan-in asks a
//! Question and the run waits), a kill -9 during the fan-out resumed with
//! `agentic resume`, and a fixture-tainted row read by the first step
//! (every later attempt, delivery and Draft tainted). Their compact lines
//! are the snapshot's `variant <name>` sections.
//!
//! There is no cut-down copy any more, no removed list, no drift test and
//! no pinned refusal (story 3.24's scaffolding, deleted by this story).
//!
//! `just check` runs this target (`cargo nextest run`) with no feature, no
//! ignore and no recipe of its own; `just golden` runs it alone. No real
//! model: FakeLlm, FakeClock, FakeProjectIdentity, FakeTerminal and a
//! temporary HOME per stage. No network and no keychain, structurally (the
//! router and a tripwire on an empty `FakeEgress`, no secret port). Every
//! sample id is read from `fixtures/`; this folder spells none.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/mod.rs"]
mod rig;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use am_config::ModelRef;
use am_domain::rows::{ColumnKind, ColumnSpec, DeclaredTable, RowInput};
use am_domain::{ChatRequest, Instruction, LlmProvider, Message, Part, Role, Taint};
use am_engine::run::{RunPlan, StepPlan};
use am_testkit::{FakeLlm, ScriptedTurn};
use rig::*;
use serde_json::json;

/// A diff's `-` and `+` lines.
fn diff_lines(text: &str, sign: char) -> Vec<String> {
    let prefix = format!("  {sign} ");
    text.lines()
        .filter_map(|l| l.strip_prefix(prefix.as_str()))
        .map(str::to_string)
        .collect()
}

/// The word after `<name> ` in a prompt line (`bytes`, `sha256`).
fn word_after<'a>(line: &'a str, name: &str) -> &'a str {
    line.split_once(&format!(" {name} "))
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .unwrap_or_else(|| panic!("no `{name}` in {line:?}"))
}

/// The byte count of a prompt line.
fn bytes_of(line: &str) -> usize {
    word_after(line, "bytes").parse().unwrap()
}

/// The verdicts the reviewer seat's script gives the review step, in order
/// (each scripted turn tagged with the review key is a verdict object).
fn scripted_verdicts(g: &Golden, review_key: &str) -> Vec<String> {
    g.scripts
        .values()
        .flat_map(|s| s.turns.iter())
        .filter(|t| t.step == review_key)
        .map(|t| {
            let v: serde_json::Value = serde_json::from_str(&t.text)
                .unwrap_or_else(|e| panic!("a review turn is a verdict object: {e}: {}", t.text));
            v["verdict"].as_str().expect("a verdict").to_string()
        })
        .collect()
}

// ------------------------------------------------------------------ the baseline

/// Matrix row "Golden baseline" and the first acceptance criterion: the
/// sample validates with no error; the real flow runs from the reference
/// sample to its end on the scripts (run `succeeded`, `agentic run` and the
/// scripted `agentic gate` both exit 0); the normalised snapshot (tables,
/// documents, ledger per branch, Inbox, R1's lineage) equals the
/// hand-written one; every scripted turn is served, one script per seat of
/// the flow that has a model; the golden sources spell no sample id.
#[tokio::test]
async fn golden_so_far() {
    let g = golden();

    let pass = pass(&g, Plant::None).await;

    assert_snapshot(&g.expected, &pass.snapshot);
    assert_eq!(pass.code, 0, "agentic run exits 0 with the run at the gate");
    assert_eq!(pass.gate_code, Some(0), "the scripted gate exits 0");
    let j = pass.journal();
    let runs: Vec<_> = j.runs.iter().filter(|r| r.workflow == g.workflow).collect();
    assert_eq!(runs.len(), 1, "{runs:#?}");
    assert_eq!(runs[0].status, "succeeded", "the real flow ends succeeded");
    let snapshot = load(&g);
    let real = flow_of(&g, &snapshot);
    let with_models: BTreeSet<String> = seats_with_models(&snapshot, &real).into_keys().collect();
    let scripted: BTreeSet<String> = g.scripts.keys().cloned().collect();
    assert_eq!(
        scripted, with_models,
        "one script per seat of the flow that has a model (fixtures/golden/<flow>/scripts/)"
    );
    assert!(
        flow_seats(&real).len() > with_models.len(),
        "the flow has a seat with no model (the Owner's), and it has no script"
    );
    for (seat, (served, total)) in &pass.counts {
        assert_eq!(
            served, total,
            "every scripted turn of `{seat}` is served: {served} of {total}"
        );
    }
    let spelled = spelled_ids(&g, &real);
    assert!(
        spelled.is_empty(),
        "the golden sources spell sample ids, which live only in fixtures/ (AD-23): {spelled:#?}"
    );
}

/// Two full passes, each in its own temporary folders and HOMEs, give the
/// same normalised snapshot.
#[tokio::test]
async fn the_snapshot_is_the_same_on_a_second_run() {
    let g = golden();

    let first = pass(&g, Plant::None).await;
    let second = pass(&g, Plant::None).await;

    if let Err(m) = compare(&first.snapshot, &second.snapshot) {
        panic!("two passes differ at {}:\n{}", m.tags.join(", "), m.text);
    }
}

/// The reviewed hand-off's review (`<step>.review` on the reviewer's seat)
/// returns the draft once, so the producing step runs a second attempt,
/// and then accepts it: two review attempts, two producing attempts, the
/// verdicts in the scripts' order (a return first), the reviewer's three
/// turns and the producer's turns all served.
#[tokio::test]
async fn the_review_returns_once_then_accepts() {
    let g = golden();
    let real = flow_of(&g, &load(&g));
    let (reviewed, review_key) = reviewed_step(&real);
    let wanted = scripted_verdicts(&g, &review_key);
    assert_eq!(wanted.len(), 2, "the scripts give two verdicts: {wanted:?}");
    assert_eq!(wanted[0], "return", "the first verdict returns");
    assert_ne!(wanted[1], "return", "the second does not");

    let pass = pass(&g, Plant::None).await;

    let j = pass.journal();
    let producing = j.attempts(&reviewed.id);
    assert_eq!(producing.len(), 2, "{producing:#?}");
    assert_eq!(
        producing[0].status, "looped_back",
        "returned: {producing:#?}"
    );
    assert_eq!(producing[1].status, "succeeded", "{producing:#?}");
    let reviews = j.attempts(&review_key);
    assert_eq!(reviews.len(), 2, "{reviews:#?}");
    let run = &j.runs.iter().find(|r| r.workflow == g.workflow).unwrap().id;
    let verdicts: Vec<String> = am_store::Reader::open(&pass.db())
        .unwrap()
        .verdicts_of_run(run)
        .unwrap()
        .into_iter()
        .filter(|v| v.review_step_run_id.is_some())
        .map(|v| v.verdict)
        .collect();
    assert_eq!(verdicts, wanted, "the AI review's verdicts, in order");
    let reviewer = reviewed
        .handoff
        .as_ref()
        .and_then(|h| h.review.as_ref())
        .map(|r| r.seat.clone())
        .unwrap();
    let served_reviews = pass
        .served
        .iter()
        .filter(|t| t.seat == reviewer && t.step == review_key)
        .count();
    assert_eq!(served_reviews, 2);
}

/// The Owner's gate (the flow's `gate: review` step) is answered by a
/// scripted `agentic gate <item>`: the Review waited open after `agentic
/// run`, the owner typed the decision and (the Review being tainted: its
/// payload is a document hand-off, AD-10) its id back; the item is
/// resolved by a person, the gate step succeeded and the run ended
/// `succeeded`.
#[tokio::test]
async fn the_owners_gate_is_answered_by_a_scripted_agentic_gate() {
    let g = golden();
    let real = flow_of(&g, &load(&g));
    let gate_key = gate_step(&real).id;

    let pass = pass(&g, Plant::None).await;

    assert_eq!(pass.gate_code, Some(0));
    let term = pass.gate_term.as_ref().unwrap();
    assert_eq!(term.reads(), 2, "the decision and the item's id typed back");
    let j = pass.journal();
    let gated = j.attempts(&gate_key);
    assert_eq!(gated.len(), 1, "{gated:#?}");
    assert_eq!(gated[0].status, "succeeded");
    let reviews: Vec<_> = j
        .items
        .iter()
        .filter(|i| {
            i.step_run_id.as_deref() == Some(&gated[0].id[..]) && i.kind.as_str() == "review"
        })
        .collect();
    assert_eq!(reviews.len(), 1, "{reviews:#?}");
    assert_eq!(reviews[0].status, "resolved");
    assert!(
        reviews[0].taint.is_tainted(),
        "a document payload is never trusted"
    );
    assert!(
        reviews[0]
            .resolved_by
            .as_deref()
            .is_some_and(|by| by.contains("human")
                || by.contains("owner")
                || by.contains("Reviewer")),
        "resolved by a person: {:?}",
        reviews[0].resolved_by
    );
    assert_eq!(
        j.runs
            .iter()
            .find(|r| r.workflow == g.workflow)
            .unwrap()
            .status,
        "succeeded"
    );
}

/// Plan Boundaries: golden offers the model only `table_write` and
/// `write_document`, and each attempt's offered tool names are journaled
/// (`Reader::offered_tools`), so the run's journal shows it: per step, the
/// journaled names are what the router saw offered; every name is one of
/// the two; the run offers both.
#[tokio::test]
async fn each_attempts_offered_tools_are_journaled_and_only_the_two() {
    let g = golden();

    let pass = pass(&g, Plant::None).await;

    let db = pass.db();
    let j = pass.journal();
    let mut journaled: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for s in &j.steps {
        let names = offered_tools(&db, &s.id);
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "name order: {names:?}");
        for name in &names {
            assert!(
                OFFERABLE.contains(&name.as_str()),
                "attempt {} of `{}` was offered `{name}`",
                s.attempt,
                s.step_key
            );
        }
        journaled
            .entry(s.step_key.clone())
            .or_default()
            .extend(names);
    }
    let mut seen: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for t in &pass.served {
        seen.entry(t.step.clone())
            .or_default()
            .extend(t.offered.iter().cloned());
    }
    for (step, offered) in &seen {
        assert_eq!(
            journaled.get(step).cloned().unwrap_or_default(),
            *offered,
            "the journal shows what step `{step}` was offered"
        );
    }
    let all: BTreeSet<String> = journaled.values().flatten().cloned().collect();
    assert_eq!(
        all,
        OFFERABLE
            .iter()
            .map(|s| s.to_string())
            .collect::<BTreeSet<_>>(),
        "the run offers both"
    );
}

/// R1's lineage (`agentic lineage <version> --format json`) names every
/// seat of the flow that has a model, each node of such a seat with its
/// model and its cost, and the reviewer's review steps.
#[tokio::test]
async fn r1s_lineage_names_every_seat_with_model_and_cost() {
    let g = golden();
    let snapshot = load(&g);
    let real = flow_of(&g, &snapshot);
    let models = seats_with_models(&snapshot, &real);
    let (_, review_key) = reviewed_step(&real);

    let pass = pass(&g, Plant::None).await;

    let l = pass
        .lineage
        .as_ref()
        .expect("the lineage command printed JSON");
    let nodes = l["nodes"].as_array().expect("nodes");
    let mut named = BTreeSet::new();
    for node in nodes {
        let Some(seat) = node["seat"].as_str() else {
            continue;
        };
        named.insert(seat.to_string());
        // The account a node names is the provider's own id (here the
        // golden router's); the model is the seat's.
        if let Some((_, model)) = models.get(seat) {
            let used: Vec<String> = node["models"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|m| m["model"].as_str().unwrap_or_default().to_string())
                .collect();
            assert!(
                used.contains(model),
                "the node of `{seat}` names its model: {node:#}"
            );
            assert!(
                !node["costMicroUsd"].is_null(),
                "the node of `{seat}` names its cost: {node:#}"
            );
        }
    }
    let wanted: BTreeSet<String> = models.keys().cloned().collect();
    assert!(
        wanted.is_subset(&named),
        "every seat with a model is named: {wanted:?} in {named:?}"
    );
    assert!(
        nodes.iter().any(|n| n["stepKey"] == review_key.as_str()),
        "the review is in the lineage"
    );
}

/// The ledger per branch: each fan-out seat has its own ledger entries on
/// the fan-out step, with its branch key; the snapshot's `ledger step …
/// seat …` lines hold their totals.
#[tokio::test]
async fn the_ledger_holds_each_branch_seats_calls() {
    let g = golden();
    let real = flow_of(&g, &load(&g));
    let fan = fan_out_step(&real);

    let pass = pass(&g, Plant::None).await;

    let j = pass.journal();
    let keys: BTreeMap<&str, &str> = j
        .steps
        .iter()
        .map(|s| (s.id.as_str(), s.step_key.as_str()))
        .collect();
    for seat in &fan.seats {
        let mine: Vec<_> = j
            .ledger
            .iter()
            .filter(|l| keys.get(l.step_run_id.as_str()) == Some(&fan.id.as_str()))
            .filter(|l| l.seat.as_deref() == Some(seat.as_str()))
            .collect();
        assert!(
            !mine.is_empty(),
            "the branch seat `{seat}` has ledger entries"
        );
        assert!(
            mine.iter().all(|l| l.branch_key.is_some()),
            "each with its branch key: {mine:#?}"
        );
        assert!(
            pass.snapshot
                .lines()
                .any(|l| l.starts_with(&format!("ledger step {} seat {seat}: calls ", fan.id))),
            "the snapshot holds `{seat}`'s ledger line"
        );
    }
}

/// The reference sample is never changed by a pass: every file under its
/// folder hashes the same before and after; its flow declares the Owner's
/// `gate: review` step (DR-137), so nothing is cut out of it.
#[tokio::test]
async fn the_sample_is_byte_identical_after_a_pass() {
    let g = golden();
    let before = hashes(&g.sample_dir());

    let pass = pass(&g, Plant::None).await;

    assert_eq!(pass.code, 0);
    assert_eq!(
        hashes(&g.sample_dir()),
        before,
        "the reference sample changed"
    );
    let real = flow_of(&g, &load(&g));
    let gate = gate_step(&real);
    assert_eq!(
        Some(&gate.id),
        real.steps.last().map(|s| &s.id),
        "the gate is the flow's last step"
    );
}

/// The second acceptance criterion: no `so-far` copy, removed list or
/// drift test remains, and the golden run pins no refusal: `fixtures/
/// golden/` holds the one run's folder, which holds no flow copy;
/// `golden.json` is only `about` and `clock` (`Settings` refuses anything
/// else); the snapshot holds no `stop:` or `copy:` line; the golden
/// sources name none of the deleted scaffolding.
#[test]
fn no_copy_removed_list_or_drift_test_remains() {
    let golden_dir = am_testkit::fixture("golden");
    let folders: Vec<String> = std::fs::read_dir(&golden_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let run_folder = home().file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(folders, vec![run_folder], "one golden run's folder");
    assert!(!golden_dir.join(["so", "-far"].concat()).exists());
    let files: Vec<String> = std::fs::read_dir(home())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        !files.iter().any(|f| f.ends_with(".yaml")),
        "no flow copy: {files:?}"
    );
    let g = golden();
    for (tag, line) in tagged(&g.expected) {
        assert!(
            tag != "stop" && tag != "copy",
            "the snapshot pins no refusal or copy: {line}"
        );
    }
    let gone = [
        ["removed", "_keys"].concat(),
        ["removed", "_steps"].concat(),
        ["put", "_back"].concat(),
        ["Story", "Book"].concat(),
        ["text", "_drift"].concat(),
        ["structure", "_drift"].concat(),
        ["planted", "_drift_cases"].concat(),
    ];
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let mut stack = vec![dir];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let text = read(&path);
            for word in &gone {
                assert!(
                    !text.contains(word.as_str()),
                    "{} still names `{word}`",
                    path.display()
                );
            }
        }
    }
}

// ------------------------------------------------------------------ planted changes

/// The first turn of the seat of the flow's first step gets other text, in
/// memory: the compare fails first at that step, showing both output lines.
#[tokio::test]
async fn a_planted_script_change_fails_naming_the_step() {
    let g = golden();

    let pass = pass(&g, Plant::ScriptText).await;

    let m = compare(&g.expected, &pass.snapshot)
        .expect_err("a planted script change fails the compare");
    let first = format!("step {}", pass.first_step);
    assert_eq!(m.tags.first(), Some(&first), "{}", m.text);
    let own: String = m
        .text
        .split(&format!("step `{}`:\n", pass.first_step))
        .nth(1)
        .and_then(|rest| rest.split("\n\n").next())
        .unwrap_or_default()
        .to_string();
    let outputs = |sign: char| -> Vec<String> {
        diff_lines(&own, sign)
            .into_iter()
            .filter(|l| l.contains(": output "))
            .collect()
    };
    assert_eq!(outputs('-').len(), 1, "{}", m.text);
    assert_eq!(outputs('+').len(), 1, "{}", m.text);
    assert!(outputs('+')[0].ends_with(PLANTED), "{}", m.text);
}

/// The installed copy's first step gets a suffix on its instruction, in the
/// temporary project only: the compare fails at that step alone, at its
/// step instruction's byte count, as journaled and as sent.
#[tokio::test]
async fn a_planted_change_to_the_first_step_fails_naming_it() {
    let g = golden();
    let before = hashes(&g.sample_dir());

    let pass = pass(&g, Plant::FirstStep).await;

    let m = compare(&g.expected, &pass.snapshot)
        .expect_err("a planted change to the first step fails the compare");
    assert_eq!(
        m.tags,
        vec![format!("step {}", pass.first_step)],
        "{}",
        m.text
    );
    let minus = diff_lines(&m.text, '-');
    let plus = diff_lines(&m.text, '+');
    assert_eq!(minus.len(), plus.len(), "{}", m.text);
    assert!(!minus.is_empty(), "{}", m.text);
    for (was, now) in minus.iter().zip(&plus) {
        assert_eq!(bytes_of(now), bytes_of(was) + PLANTED.len(), "{}", m.text);
        assert_ne!(
            word_after(now, "sha256"),
            word_after(was, "sha256"),
            "{}",
            m.text
        );
    }
    assert_eq!(
        hashes(&g.sample_dir()),
        before,
        "the sample is never changed by a plant"
    );
}

/// When every hand-on reaches its step empty (the router records it so),
/// the compare fails only at steps that receive one: never at the first
/// step, at the fan-out step among them, and every changed line a hand-on
/// of 0 bytes.
#[tokio::test]
async fn an_empty_hand_on_fails_naming_the_steps_that_receive_it() {
    let g = golden();
    let real = flow_of(&g, &load(&g));
    let fan = fan_out_step(&real);

    let pass = pass(&g, Plant::EmptyHandOn).await;

    let m = compare(&g.expected, &pass.snapshot).expect_err("an empty hand-on fails the compare");
    assert!(
        m.tags.iter().all(|t| t.starts_with("step ")),
        "only steps differ: {}",
        m.text
    );
    assert!(
        !m.tags.contains(&format!("step {}", pass.first_step)),
        "{}",
        m.text
    );
    assert!(m.tags.contains(&format!("step {}", fan.id)), "{}", m.text);
    for line in diff_lines(&m.text, '+') {
        assert!(line.contains(" bytes 0 "), "{}", m.text);
    }
}

/// No model, and no network or keychain wired on the run's path: the
/// factory was asked only for the flow's seats' primary models (the
/// router), and the tripwire's egress holds no request after a pass; the
/// tripwire does record one when it is asked (a fallback model), with no
/// credential. `RunContext` and `GateContext` are built field by field in
/// the rig, so no secret port exists on this path.
#[tokio::test]
async fn no_network_or_keychain_is_wired_on_the_runs_path() {
    let g = golden();

    let pass = pass(&g, Plant::None).await;

    assert_eq!(pass.requests, 0, "no request reached the tripwire");
    assert!(!pass.asked.is_empty(), "the run asked for its models");
    for model in &pass.asked {
        assert!(
            pass.primaries.contains(model),
            "asked only for the flow's seats' primary models, not {model:?}"
        );
    }

    let snapshot = load(&g);
    let real = flow_of(&g, &snapshot);
    let fallback = seats_with_models(&snapshot, &real)
        .into_keys()
        .flat_map(|seat| snapshot.seats()[&seat].fallback.clone())
        .find(|m| {
            !pass
                .primaries
                .contains(&(m.account.clone(), m.model.clone()))
        })
        .expect("a seat of the flow has a fallback model");
    let factory = Factory::new(Router::new(&snapshot, &g.scripts), pass.primaries.clone());
    let provider: Arc<dyn LlmProvider> = (factory.providers())(&ModelRef {
        account: fallback.account.clone(),
        model: fallback.model.clone(),
    })
    .unwrap();
    assert_eq!(provider.account_id(), TRIPWIRE);
    let request = ChatRequest {
        model: fallback.model.clone(),
        system: vec![],
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Instruction(Instruction::authored("tripwire"))],
        }],
        tools: vec![],
        max_output_tokens: 16,
        context_window: am_domain::CheckedWindow::no_window_checked(),
    };
    let sent = provider
        .stream(
            request,
            am_engine::TokenSignal::signal(tokio_util::sync::CancellationToken::new()),
            Arc::new(am_testkit::CollectEvents::default()),
        )
        .await;
    assert!(sent.is_err(), "the tripwire's egress has no route");
    let requests = factory.egress.requests();
    assert_eq!(requests.len(), 1, "the tripwire records the request");
    assert!(
        requests[0].url.starts_with(TRIPWIRE_URL),
        "{}",
        requests[0].url
    );
    assert!(requests[0].auth.is_none(), "with no credential");
}

// ------------------------------------------------------------------ variant: a failed branch

/// Matrix row "Failed branch": one branch seat's script faults (it holds no
/// turn, so the router refuses its call). The fan-in's `on_branch_failure:
/// ask` raises a Question in the Inbox and the run waits; nothing after the
/// fan-in starts. The compact lines equal the snapshot's `variant
/// failed-branch` section.
#[tokio::test]
async fn a_failed_branch_makes_the_fan_in_ask_and_the_run_wait() {
    let g = golden();
    let snapshot = load(&g);
    let real = flow_of(&g, &snapshot);
    let fan = fan_out_step(&real);
    let fan_in = real
        .steps
        .iter()
        .find(|s| s.join.is_some())
        .cloned()
        .expect("a fan-in");
    let faulty = fan.seats[1].clone();
    let mut scripts = g.scripts.clone();
    scripts.get_mut(&faulty).unwrap().turns.clear();
    let primaries: BTreeSet<(String, String)> =
        seats_with_models(&snapshot, &real).into_values().collect();
    let router = Router::new(&snapshot, &scripts);
    let factory = Factory::new(router.clone(), primaries);
    let cli = support::cli();
    let root = cli.copy_from(&g.sample_dir());

    let ran = run_flow(&cli, &root, &g.workflow, factory.providers(), g.clock()).await;

    let db = cli.db(&root);
    let actual = compact("failed-branch", &[("run", ran.code)], &db, &g.workflow).join("\n") + "\n";
    assert_snapshot_as(
        "golden_failed_branch.actual.txt",
        &expected_variant(&g, "failed-branch"),
        &actual,
    );
    let j = support::journal(&db);
    let run = j.runs.iter().find(|r| r.workflow == g.workflow).unwrap();
    assert_eq!(run.status, "running", "the run waits: {}", ran.all());
    let questions: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind.as_str() == "question" && i.status == "open")
        .collect();
    assert_eq!(
        questions.len(),
        1,
        "a Question in the Inbox: {:#?}",
        j.items
    );
    let asked_at = j
        .steps
        .iter()
        .find(|s| Some(s.id.as_str()) == questions[0].step_run_id.as_deref())
        .unwrap();
    assert_eq!(asked_at.step_key, fan_in.id, "the fan-in asks");
    let after: Vec<&str> = real
        .steps
        .iter()
        .skip_while(|s| s.id != fan_in.id)
        .skip(1)
        .map(|s| s.id.as_str())
        .collect();
    for key in after {
        assert!(
            j.attempts(key).iter().all(|s| s.started_at.is_none()),
            "`{key}` never started"
        );
    }
}

// ------------------------------------------------------------------ variant: kill mid-fan-out

/// A provider that hangs on the `at`-th model call of the whole run
/// (0-based), after one delta, and otherwise passes each call to the golden
/// router.
struct HangAt {
    inner: Arc<dyn LlmProvider>,
    count: Arc<std::sync::atomic::AtomicUsize>,
    hung: Arc<std::sync::atomic::AtomicBool>,
    at: usize,
}

impl LlmProvider for HangAt {
    fn reports_off_this_mac(&self, model: &str) -> bool {
        self.inner.reports_off_this_mac(model)
    }
    fn account_id(&self) -> String {
        self.inner.account_id()
    }
    fn capabilities(&self, model: &str) -> am_domain::ModelCapabilities {
        self.inner.capabilities(model)
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), am_domain::ProviderError> {
        self.inner.check_file_parts(request)
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn am_domain::CancelSignal>,
        sink: Arc<dyn am_domain::EventSink>,
    ) -> am_domain::BoxFuture<Result<am_domain::ChatOutcome, am_domain::ProviderError>> {
        use std::sync::atomic::Ordering;
        let n = self.count.fetch_add(1, Ordering::SeqCst);
        if n != self.at {
            return self.inner.stream(request, cancel, sink);
        }
        let hung = self.hung.clone();
        Box::pin(async move {
            sink.on_event(am_domain::StreamEvent::TextDelta("partial ".into()));
            hung.store(true, Ordering::SeqCst);
            cancel.cancelled().await;
            Ok(am_domain::ChatOutcome {
                text: String::new(),
                tool_calls: vec![],
                usage: None,
                stop: am_domain::StopReason::Cancelled,
                reasoning_chars: 0,
            })
        })
    }
}

/// What one run of the real flow left: its rendered journal with ids and
/// instants normalised (every id `<id>`), the step keys whose calls were
/// lost, and its compact lines.
struct Journaled {
    lines: Vec<String>,
    lost: Vec<String>,
    compact: Vec<String>,
}

/// The real flow run clean, or killed at model call `kill_at` (its future
/// dropped while the call hangs, which leaves the journal as a kill -9
/// does) and then resumed with `agentic resume`; either way the Owner's
/// gate is then answered as in the baseline.
async fn real_journal(g: &Golden, kill_at: Option<usize>) -> Journaled {
    let snapshot = load(g);
    let real = flow_of(g, &snapshot);
    let gate_key = gate_step(&real).id;
    let primaries: BTreeSet<(String, String)> =
        seats_with_models(&snapshot, &real).into_values().collect();
    let tables: Vec<String> = snapshot.tables().keys().cloned().collect();
    let cli = support::cli();
    let root = cli.copy_from(&g.sample_dir());
    let router = Router::new(&snapshot, &g.scripts);
    let factory = Factory::new(router.clone(), primaries);
    let mut codes = Vec::new();
    match kill_at {
        None => {
            let ran = run_flow(&cli, &root, &g.workflow, factory.providers(), g.clock()).await;
            assert_eq!(ran.code, 0, "{}", ran.all());
            codes.push(("run", ran.code));
        }
        Some(at) => {
            let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let hung = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let inner = factory.providers();
            let (c, h) = (count.clone(), hung.clone());
            let hanging: support::Providers = Arc::new(move |model: &ModelRef| {
                let provider = inner(model)?;
                Ok(Arc::new(HangAt {
                    inner: provider,
                    count: c.clone(),
                    hung: h.clone(),
                    at,
                }) as Arc<dyn LlmProvider>)
            });
            let running = run_flow(&cli, &root, &g.workflow, hanging, g.clock());
            tokio::select! {
                ran = running => panic!("the run ended before call {at} hung: {}", ran.all()),
                _ = async {
                    while !hung.load(std::sync::atomic::Ordering::SeqCst) {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                } => {}
            }
            let ctx = am_app::cli::RunContext {
                places: cli.places.clone(),
                identity: Arc::new(am_testkit::FakeProjectIdentity::new("Test Mac")),
                terminal: Box::new(am_testkit::FakeTerminal::new()),
                providers: am_app::cli::fixed(factory.providers()),
                clock: am_testkit::FakeClock::at(g.clock()),
                limits: am_engine::limits::ExecLimits::new(),
                raw_stream: None,
            };
            let argv = vec!["--project".to_string(), root.to_string_lossy().into_owned()];
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = am_app::cli::resume(&argv, ctx, &mut out, &mut err).await;
            let said = format!(
                "{}\n{}",
                String::from_utf8_lossy(&out),
                String::from_utf8_lossy(&err)
            );
            assert_eq!(code, 0, "{said}");
            assert!(
                said.contains("Resumed after restart · lost 1 in-flight call ("),
                "{said}"
            );
            codes.push(("resume", code));
        }
    }
    let (gated, _, _) = answer_gate(&cli, &root, &gate_key, factory.providers(), g.clock())
        .await
        .expect("a Review waits at the gate step");
    assert_eq!(gated.code, 0, "{}", gated.all());
    codes.push(("gate", gated.code));
    let db = cli.db(&root);
    let journal = support::journal(&db);
    let lost: Vec<String> = journal
        .calls
        .iter()
        .filter(|c| c.status == "lost")
        .filter_map(|c| journal.steps.iter().find(|s| s.id == c.step_run_id))
        .map(|s| s.step_key.clone())
        .collect();
    let text = render_journal(&journal, &db, &tables, &flow_documents(&real), &router).join("\n");
    let normal = without_id_numbers(&normalise(&text, &[root]));
    Journaled {
        lines: normal.lines().map(str::to_string).collect(),
        lost,
        compact: compact("kill", &codes, &db, &g.workflow),
    }
}

/// Matrix row "Kill mid-fan-out": the real flow killed during its second
/// model call (a branch call of the fan-out) and resumed with `agentic
/// resume` goes on to the gate; once the gate is answered it ends as the
/// clean run does, and its journal differs only by the lost call (its
/// step's lines), its re-issue and the resume's record. The compact lines
/// equal the snapshot's `variant kill` section.
#[tokio::test]
async fn a_kill_mid_fan_out_resumes_and_differs_only_by_the_lost_call_and_the_record() {
    let g = golden();
    let real = flow_of(&g, &load(&g));
    let fan = fan_out_step(&real);

    let clean = real_journal(&g, None).await;
    let resumed = real_journal(&g, Some(1)).await;

    assert!(clean.lost.is_empty());
    assert_eq!(resumed.lost, vec![fan.id.clone()], "one branch call lost");
    let key = &resumed.lost[0];
    let differs = |line: &str| {
        line.contains(&format!("step {key}:"))
            || line.contains(&format!("step {key} "))
            || line.to_lowercase().contains("lost")
            || line.to_lowercase().contains("resum")
    };
    let clean_set: BTreeSet<&String> = clean.lines.iter().collect();
    let resumed_set: BTreeSet<&String> = resumed.lines.iter().collect();
    for line in resumed_set.difference(&clean_set) {
        assert!(
            differs(line),
            "a resumed line that is not the lost call's: {line}"
        );
    }
    for line in clean_set.difference(&resumed_set) {
        assert!(differs(line), "a clean line the resumed run lacks: {line}");
    }
    assert!(
        resumed
            .lines
            .iter()
            .any(|l| l.to_lowercase().contains("resumed after restart")),
        "the record is rendered"
    );
    let run_line = |lines: &[String]| lines.iter().find(|l| l.starts_with("run ")).cloned();
    assert_eq!(
        run_line(&resumed.lines),
        run_line(&clean.lines),
        "the run ends as the clean one"
    );
    let actual = resumed.compact.join("\n") + "\n";
    assert_snapshot_as(
        "golden_kill.actual.txt",
        &expected_variant(&g, "kill"),
        &actual,
    );
}

// ------------------------------------------------------------------ variant: a tainted row

/// A value for a required column of `kind`.
fn value_for(column: &ColumnSpec) -> serde_json::Value {
    match column.kind {
        ColumnKind::Text => json!("seeded-1"),
        ColumnKind::Url => json!("https://example.invalid/seeded-1"),
        ColumnKind::Number => json!(1.5),
        ColumnKind::Integer => json!(1),
        ColumnKind::Boolean => json!(false),
        ColumnKind::Date => json!("2026-11-25"),
        ColumnKind::Datetime => json!("2026-11-25T09:00:00Z"),
        ColumnKind::Status => json!(column.values.first().expect("a status column has values")),
        ColumnKind::Json => json!({}),
    }
}

/// The table `id` as the loaded sample declares it (ids and types only;
/// AD-23: nothing spelled here).
fn declared(snapshot: &am_config::ConfigSnapshot, id: &str) -> DeclaredTable {
    let table = &snapshot.tables()[id];
    DeclaredTable {
        id: id.to_string(),
        team: table.team.clone(),
        columns: table
            .columns
            .iter()
            .map(|c| ColumnSpec {
                id: c.id.clone(),
                kind: ColumnKind::parse(&c.column_type).expect("a column type"),
                required: c.required,
                values: c.values.clone(),
            })
            .collect(),
    }
}

/// A fixture-tainted row of the first step's table, in the opened project's
/// journal: a poisoned engine step (an untrusted input) inserts it, so it
/// carries taint at rest (the pattern of `taint_handoff_cross.rs`).
async fn seed_tainted_row(
    cli: &support::Cli,
    root: &std::path::Path,
    snapshot: &am_config::ConfigSnapshot,
    table_id: &str,
) -> RowInput {
    cli.open_confirmed(root);
    let db = cli.db(root);
    let decl = declared(snapshot, table_id);
    let data: serde_json::Map<String, serde_json::Value> = decl
        .columns
        .iter()
        .filter(|c| c.required)
        .map(|c| (c.id.clone(), value_for(c)))
        .collect();
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("recording").tool_call(
            "table_write",
            &support::insert_into(table_id, serde_json::Value::Object(data)).to_string(),
        ),
        ScriptedTurn::text("recorded"),
    ]));
    let seed = StepPlan {
        grants: support::tables_on(),
        seat_team: decl.team.clone(),
        table: Some(decl.clone()),
        ..support::poisoned(support::step("seed", llm))
    };
    let mut plan = RunPlan {
        workflow: "seed".into(),
        ..support::plan(vec![seed])
    };
    // Story 4.2: the seed's ledger rows are in the company currency, so the
    // sample's company week cap can be checked against them (a row in
    // another currency fails closed, RULE-11).
    plan.money.rate.currency = snapshot.company().currency.clone();
    let store = am_store::Store::open(&db).unwrap();
    let outcome = am_engine::run::run_plan(
        &store,
        support::owner(),
        "manual",
        &plan,
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .expect("the seed run is journaled");
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    drop(store);
    let row = support::only_row(&db, table_id);
    assert_eq!(
        row.taint,
        Taint::Tainted,
        "the seeded row is tainted at rest"
    );
    RowInput {
        table_id: table_id.to_string(),
        row_id: uuid::Uuid::parse_str(&row.row_id).unwrap(),
    }
}

/// Matrix row "Tainted row": a fixture-tainted row of the first step's table
/// is read by the first step (am-app's test-support seam
/// `am_app::run::testing::with_row_inputs`; `agentic run` passes no row
/// inputs until epic 4). Every later attempt, every delivery and every
/// Draft of the run is tainted, the Owner's tainted Review is answered with
/// its id typed back and the run ends `succeeded`; in the baseline the first
/// step is clean. The compact lines equal the snapshot's `variant
/// tainted-row` section.
#[tokio::test]
async fn a_tainted_row_read_by_the_first_step_taints_everything_after_it() {
    let g = golden();
    let snapshot = load(&g);
    let real = flow_of(&g, &snapshot);
    let gate_key = gate_step(&real).id;
    let first = real.steps[0].clone();
    let table_id = first
        .table
        .clone()
        .expect("the first step declares its table");
    let primaries: BTreeSet<(String, String)> =
        seats_with_models(&snapshot, &real).into_values().collect();

    let baseline = pass(&g, Plant::None).await;
    let clean = baseline.journal();
    assert_eq!(
        clean.attempt(&first.id, 1).taint,
        Taint::Clean,
        "the baseline's first step is clean"
    );

    let cli = support::cli();
    let root = cli.copy_from(&g.sample_dir());
    let row = seed_tainted_row(&cli, &root, &snapshot, &table_id).await;
    let router = Router::new(&snapshot, &g.scripts);
    let factory = Factory::new(router.clone(), primaries);
    let ran = am_app::run::testing::with_row_inputs(
        vec![(first.id.clone(), row)],
        run_flow(&cli, &root, &g.workflow, factory.providers(), g.clock()),
    )
    .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let (gated, term, _) = answer_gate(&cli, &root, &gate_key, factory.providers(), g.clock())
        .await
        .expect("a Review waits at the gate step");
    assert_eq!(gated.code, 0, "{}", gated.all());
    assert_eq!(term.reads(), 2, "a tainted Review needs its id typed back");

    let db = cli.db(&root);
    let actual = compact(
        "tainted-row",
        &[("run", ran.code), ("gate", gated.code)],
        &db,
        &g.workflow,
    )
    .join("\n")
        + "\n";
    assert_snapshot_as(
        "golden_tainted_row.actual.txt",
        &expected_variant(&g, "tainted-row"),
        &actual,
    );
    let j = support::journal(&db);
    let run = j.runs.iter().find(|r| r.workflow == g.workflow).unwrap();
    assert_eq!(run.status, "succeeded");
    let mine: Vec<_> = j
        .steps
        .iter()
        .filter(|s| reader_run_of(&db, &s.id) == run.id)
        .collect();
    let read_row = mine
        .iter()
        .find(|s| s.step_key == first.id)
        .expect("the first step ran");
    assert!(
        j.inputs_of(&read_row.id)
            .iter()
            .any(|i| i.taint.is_tainted() && i.from_row.is_some()),
        "the first step journaled the row as a tainted input"
    );
    for s in &mine {
        assert!(
            s.taint.is_tainted(),
            "attempt {} of `{}` is tainted",
            s.attempt,
            s.step_key
        );
    }
    let reader = am_store::Reader::open(&db).unwrap();
    let deliveries = reader.deliveries_of_run(&run.id).unwrap();
    assert!(!deliveries.is_empty());
    for d in deliveries {
        assert!(d.taint.is_tainted(), "the delivery from `{}`", d.from_step);
    }
    let drafts: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.run_id == run.id && i.kind.as_str() == "draft")
        .collect();
    assert!(!drafts.is_empty());
    for d in drafts {
        assert!(d.taint.is_tainted(), "the Draft `{}`", d.title);
    }
}

/// Story 4.21, matrix row 9 (AD-10, AD-36 *Declared-table rows*): the same
/// fixture-tainted row, read with no test seam: the first step declares its
/// table, so it reads the row through its declared table at its start.
/// The first step journals the row as a tainted `row` input; every later
/// attempt, every delivery and every Draft of the run is tainted; the
/// compact lines equal the snapshot's `variant tainted-row` section.
#[tokio::test]
async fn a_tainted_row_in_the_declared_table_taints_everything_after_it() {
    let g = golden();
    let snapshot = load(&g);
    let real = flow_of(&g, &snapshot);
    let gate_key = gate_step(&real).id;
    let first = real.steps[0].clone();
    let table_id = first
        .table
        .clone()
        .expect("the first step declares its table");
    let primaries: BTreeSet<(String, String)> =
        seats_with_models(&snapshot, &real).into_values().collect();

    let cli = support::cli();
    let root = cli.copy_from(&g.sample_dir());
    let row = seed_tainted_row(&cli, &root, &snapshot, &table_id).await;
    let router = Router::new(&snapshot, &g.scripts);
    let factory = Factory::new(router.clone(), primaries);
    let ran = run_flow(&cli, &root, &g.workflow, factory.providers(), g.clock()).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let (gated, term, _) = answer_gate(&cli, &root, &gate_key, factory.providers(), g.clock())
        .await
        .expect("a Review waits at the gate step");
    assert_eq!(gated.code, 0, "{}", gated.all());
    assert_eq!(term.reads(), 2, "a tainted Review needs its id typed back");

    let db = cli.db(&root);
    let actual = compact(
        "tainted-row",
        &[("run", ran.code), ("gate", gated.code)],
        &db,
        &g.workflow,
    )
    .join("\n")
        + "\n";
    assert_snapshot_as(
        "golden_tainted_row_declared.actual.txt",
        &expected_variant(&g, "tainted-row"),
        &actual,
    );
    let j = support::journal(&db);
    let run = j.runs.iter().find(|r| r.workflow == g.workflow).unwrap();
    assert_eq!(run.status, "succeeded");
    let mine: Vec<_> = j
        .steps
        .iter()
        .filter(|s| reader_run_of(&db, &s.id) == run.id)
        .collect();
    let read_row = mine
        .iter()
        .find(|s| s.step_key == first.id)
        .expect("the first step ran");
    let label = format!("row:{}/{}@1", row.table_id, row.row_id);
    let edges: Vec<_> = j
        .inputs_of(&read_row.id)
        .into_iter()
        .filter(|i| i.kind == "row")
        .collect();
    assert_eq!(edges.len(), 1, "{edges:#?}");
    assert_eq!(edges[0].label, label);
    assert!(edges[0].taint.is_tainted() && edges[0].from_row.is_some());
    for s in &mine {
        assert!(
            s.taint.is_tainted(),
            "attempt {} of `{}` is tainted",
            s.attempt,
            s.step_key
        );
    }
    let reader = am_store::Reader::open(&db).unwrap();
    let deliveries = reader.deliveries_of_run(&run.id).unwrap();
    assert!(!deliveries.is_empty());
    for d in deliveries {
        assert!(d.taint.is_tainted(), "the delivery from `{}`", d.from_step);
    }
    let drafts: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.run_id == run.id && i.kind.as_str() == "draft")
        .collect();
    assert!(!drafts.is_empty());
    for d in drafts {
        assert!(d.taint.is_tainted(), "the Draft `{}`", d.title);
    }
}

/// The run id of the step run `step_run_id`.
fn reader_run_of(db: &std::path::Path, step_run_id: &str) -> String {
    let reader = am_store::Reader::open(db).unwrap();
    for run in reader.runs().unwrap() {
        if reader
            .steps(&run.id)
            .unwrap()
            .iter()
            .any(|s| s.id == step_run_id)
        {
            return run.id;
        }
    }
    panic!("no run holds {step_run_id}")
}
