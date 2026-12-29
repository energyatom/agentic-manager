//! RULE-14 trust test, the nightly fuzzing really runs and a red night is
//! seen (story 5.34, DR-487, DR-488). The nightly workflow failed in its own
//! setup for two weeks and nobody noticed. These tests hold the setup step,
//! the rule that judges one fuzz job (`.github/fuzz_verdict.sh`), the rule
//! behind the `fuzz-status` check (`.github/fuzz_status.sh`, on recorded
//! answers of GitHub's run list, no network) and both workflows' tokens.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

const NIGHTLY: &str = ".github/workflows/fuzz-nightly.yml";
const STATUS: &str = ".github/workflows/fuzz-status.yml";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The workflow's lines without comments, so words in a comment prove
/// nothing.
fn code(rel: &str) -> String {
    read(rel)
        .lines()
        .map(|l| l.split(" # ").next().unwrap_or(l).trim_end())
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The steps of a workflow with one job, each as its text.
fn steps(rel: &str) -> Vec<String> {
    let code = code(rel);
    let (_, steps) = code.split_once("\n    steps:\n").expect("one job");
    let mut out: Vec<String> = Vec::new();
    for line in steps.lines() {
        if line.starts_with("      - ") {
            out.push(String::new());
        }
        let step = out.last_mut().expect("a step");
        step.push_str(line);
        step.push('\n');
    }
    out
}

/// The position of the one step that holds `text`.
fn step_with(steps: &[String], text: &str) -> usize {
    let found: Vec<usize> = (0..steps.len())
        .filter(|&i| steps[i].contains(text))
        .collect();
    assert_eq!(found.len(), 1, "steps with {text:?}: {found:?}");
    found[0]
}

/// Runs a script of `.github/`; (exit was 0, what it printed). What it
/// prints is also what it adds to the job's summary.
fn script(name: &str, args: &[&str]) -> (bool, String) {
    let tmp = tempfile::tempdir().unwrap();
    let summary = tmp.path().join("summary.md");
    let out = Command::new("bash")
        .arg(repo().join(".github").join(name))
        .args(args)
        .env("GITHUB_STEP_SUMMARY", &summary)
        .output()
        .unwrap();
    let said = String::from_utf8(out.stdout).unwrap().trim().to_string();
    let err = String::from_utf8_lossy(&out.stderr);
    let summary = std::fs::read_to_string(&summary)
        .unwrap_or_else(|e| panic!("{name} wrote no summary ({e}): {err}"));
    assert_eq!(summary.trim(), said, "the summary says the same");
    (out.status.success(), said)
}

// ---- the setup step ----

/// `cargo install cargo-afl` already builds the AFL++ runtime, and building
/// it again without `--force` panics. The install only warns when its own
/// build fails, so the forced build is what stops a job with no runtime.
#[test]
fn the_setup_step_builds_the_runtime_again_only_by_force() {
    let steps = steps(NIGHTLY);
    let setup = &steps[step_with(&steps, "cargo install cargo-afl")];
    let builds: Vec<&str> = setup
        .lines()
        .map(str::trim)
        .filter(|l| l.contains("cargo afl config"))
        .collect();
    assert_eq!(builds, ["cargo afl config --build --force"]);
    assert!(!setup.contains("continue-on-error"), "{setup}");
    assert!(!setup.contains("||"), "no failure is swallowed: {setup}");
}

/// The pins, the time and AFL's limits are what story 4.6 set.
#[test]
fn the_pins_time_and_limits_are_unchanged() {
    let job = code(NIGHTLY);
    for line in [
        "RUST_TOOLCHAIN: \"1.100.0\"",
        "CARGO_AFL_VERSION: \"0.19.2\"",
        "FUZZ_SECONDS: \"600\"",
        "target: [fuzz_text, fuzz_pdf, fuzz_csv, fuzz_xlsx, fuzz_zip, fuzz_html]",
    ] {
        assert!(job.lines().any(|l| l.trim() == line), "missing: {line}");
    }
    let fuzz = "cargo afl fuzz -i \"$seeds\" -o \"out/$TARGET\" -V \"$FUZZ_SECONDS\" -t 3000 -m 2048 \"target/release/$TARGET\"";
    assert!(job.lines().any(|l| l.trim().starts_with(fuzz)), "{fuzz}");
}

/// AFL checks that the kernel hands it crashes; the job sets that up rather
/// than silencing the check, and a crashing seed is a finding, not a warning.
#[test]
fn afl_is_not_told_to_overlook_crashes() {
    let job = code(NIGHTLY);
    let told: Vec<&str> = job
        .lines()
        .map(str::trim)
        .filter(|l| l.contains("AFL_") && !l.contains("CARGO_AFL_VERSION"))
        .collect();
    assert_eq!(
        told,
        [
            "AFL_SKIP_CPUFREQ: \"1\"",
            "AFL_CRASHING_SEEDS_AS_NEW_CRASH: \"1\"",
            "AFL_NO_UI: \"1\"",
        ],
        "a new AFL variable must not hide a finding; add it here knowingly"
    );
    let steps = steps(NIGHTLY);
    let cores = step_with(
        &steps,
        "run: echo core | sudo tee /proc/sys/kernel/core_pattern\n",
    );
    assert!(cores < step_with(&steps, "cargo afl fuzz"));
}

/// AFL does not make the parent of its output folder, and it only prints a
/// line when it skips a seed that hangs: the fuzz step makes the folder and
/// keeps AFL's log beside its output, without losing AFL's own exit code.
#[test]
fn the_fuzz_step_makes_its_folder_and_keeps_afls_log() {
    let steps = steps(NIGHTLY);
    let fuzz = &steps[step_with(&steps, "cargo afl fuzz")];
    let at = |text: &str| fuzz.find(text).unwrap_or_else(|| panic!("{text}: {fuzz}"));
    assert!(at("mkdir -p out\n") < at("cargo afl fuzz"));
    assert!(at("cargo afl fuzz") < at(" 2>&1 | tee \"out/$TARGET.log\"\n"));
    // Actions runs `shell: bash` with `-o pipefail`; the default has none.
    assert!(fuzz.contains("\n        shell: bash\n"), "{fuzz}");
}

/// The verdict runs whatever happened before it, on the fuzz step's own
/// outcome; the findings are packed (an artifact path may hold no colon, and
/// AFL names its files `id:...`) and uploaded whenever the verdict is red, a
/// cancelled or timed-out job included (`failure()` is false there).
#[test]
fn every_job_ends_in_a_verdict_and_keeps_its_findings() {
    let steps = steps(NIGHTLY);
    let fuzz = step_with(&steps, "cargo afl fuzz");
    let verdict = step_with(&steps, "bash .github/fuzz_verdict.sh");
    let pack = step_with(&steps, "tar -czf");
    let upload = step_with(&steps, "actions/upload-artifact@");
    assert!(fuzz < verdict && verdict < pack && pack < upload);
    assert!(steps[fuzz].contains("\n        id: fuzz\n"));
    assert!(steps[verdict].contains("if: always()\n"));
    assert!(steps[verdict].contains("OUTCOME: ${{ steps.fuzz.outcome }}"));
    // To the end of the line: a `|| true` would swallow a red verdict.
    assert!(steps[verdict].contains(
        "run: bash .github/fuzz_verdict.sh \"$TARGET\" \"fuzz/out/$TARGET\" \"$OUTCOME\"\n"
    ));
    assert!(steps[verdict].contains("\n        id: verdict\n"));
    for step in [pack, upload] {
        let when = "\n        if: always() && steps.verdict.outcome == 'failure'\n";
        assert!(steps[step].contains(when), "{}", steps[step]);
    }
    assert!(steps[pack].contains("tar -czf fuzz-findings.tar.gz fuzz/out;"));
    assert!(steps[upload].contains("path: fuzz-findings.tar.gz"));
    assert!(!code(NIGHTLY).contains("continue-on-error"));
}

// ---- the rule that decides a fuzz job ----

/// AFL's output folder for one target, with `stats` as its `fuzzer_stats`
/// and an empty file at each of `files`, judged for the fuzz step's `outcome`.
fn verdict(stats: Option<&str>, files: &[&str], outcome: &str) -> (bool, String) {
    let log = "[+] All test cases processed.\n[*] We're done here. Have a nice day!\n";
    verdict_with_log(Some(log), stats, files, outcome)
}

fn verdict_with_log(
    log: Option<&str>,
    stats: Option<&str>,
    files: &[&str],
    outcome: &str,
) -> (bool, String) {
    let tmp = tempfile::tempdir().unwrap();
    if let Some(log) = log {
        std::fs::write(tmp.path().join("fuzz_csv.log"), log).unwrap();
    }
    let out = tmp.path().join("fuzz_csv");
    for dir in ["crashes", "hangs", "queue"] {
        std::fs::create_dir_all(out.join("default").join(dir)).unwrap();
    }
    if let Some(stats) = stats {
        std::fs::write(out.join("default/fuzzer_stats"), stats).unwrap();
    }
    for file in files {
        std::fs::write(out.join("default").join(file), "").unwrap();
    }
    script(
        "fuzz_verdict.sh",
        &["fuzz_csv", out.to_str().unwrap(), outcome],
    )
}

fn stats(execs: &str) -> String {
    format!(
        "start_time        : 1798362000\nrun_time          : 600\nexecs_done        : {execs}\nexecs_per_sec     : 205.76\nsaved_crashes     : 0\n"
    )
}

const CRASH: &str = "crashes/id:000000,sig:06,src:000000,time:12,execs:99,op:havoc,rep:2";
const HANG: &str = "hangs/id:000000,src:000000,time:12,execs:99,op:havoc,rep:2";

#[test]
fn a_job_that_ran_and_found_nothing_is_green_with_its_executions() {
    let (ok, said) = verdict(
        Some(&stats("123456")),
        &["queue/id:000000,orig:rows.csv"],
        "success",
    );
    assert!(ok, "{said}");
    assert!(
        said.contains("fuzz_csv: green") && said.contains("123456 executions"),
        "{said}"
    );
}

#[test]
fn a_job_with_no_executions_is_red() {
    for (stats, case) in [
        (Some(stats("0")), "zero executions"),
        (Some(stats("")), "no number"),
        (Some(stats("many")), "not a number"),
        (Some("run_time          : 600\n".to_string()), "no count"),
        (None, "no stats file"),
    ] {
        let (ok, said) = verdict(stats.as_deref(), &[], "success");
        assert!(!ok, "{case}: {said}");
        assert!(said.contains("fuzz_csv: setup failed"), "{case}: {said}");
    }
}

#[test]
fn a_job_that_never_reached_the_fuzzer_is_red() {
    let (ok, said) = script(
        "fuzz_verdict.sh",
        &["fuzz_csv", "/nonexistent/out", "skipped"],
    );
    assert!(!ok);
    assert!(said.contains("fuzz_csv: setup failed"), "{said}");
}

#[test]
fn a_fuzzer_that_stopped_with_an_error_is_red_whatever_it_counted() {
    for outcome in ["failure", "cancelled", "skipped", ""] {
        let (ok, said) = verdict(Some(&stats("123456")), &[], outcome);
        assert!(!ok, "{outcome}: {said}");
        assert!(said.contains("fuzz_csv: setup failed"), "{outcome}: {said}");
    }
}

#[test]
fn one_crash_or_one_hang_is_red_and_counted() {
    for (file, words) in [
        (CRASH, "1 crash(es) and 0 hang(s)"),
        (HANG, "0 crash(es) and 1 hang(s)"),
    ] {
        for outcome in ["success", "failure"] {
            let (ok, said) = verdict(Some(&stats("123456")), &[file], outcome);
            assert!(!ok, "{file}: {said}");
            assert!(
                said.contains("fuzz_csv: an input was found") && said.contains(words),
                "{said}"
            );
        }
    }
    // A crash saved before AFL wrote its stats is still a finding.
    let (ok, said) = verdict(None, &[CRASH], "failure");
    assert!(!ok);
    assert!(said.contains("an input was found"), "{said}");
}

/// AFL skips a seed that runs out of time with a line in its log and no file
/// in `hangs/`; the parser hung on it all the same.
#[test]
fn a_seed_that_afl_skipped_is_a_finding() {
    for line in [
        "\u{1b}[1;93m[!] \u{1b}[1;97mWARNING: \u{1b}[0mTest case results in a timeout (skipping)\u{1b}[0m",
        "[!] WARNING: Skipped 1 test cases (50.00%) due to timeouts or crashes.",
        "[-] PROGRAM ABORT : Test case 'id:000000' results in a timeout",
    ] {
        for outcome in ["success", "failure"] {
            let log = format!("[*] Attempting dry run\n{line}\n");
            let (ok, said) = verdict_with_log(Some(&log), Some(&stats("9")), &[], outcome);
            assert!(!ok, "{line}: {said}");
            assert!(said.contains("fuzz_csv: an input was found"), "{said}");
            assert!(said.contains("seed"), "{said}");
        }
    }
}

#[test]
fn a_green_job_needs_afls_log() {
    let (ok, said) = verdict_with_log(None, Some(&stats("9")), &[], "success");
    assert!(!ok);
    assert!(said.contains("fuzz_csv: setup failed"), "{said}");
}

/// AFL puts a README.txt beside the crashes; it is no finding by itself.
#[test]
fn the_readme_beside_the_crashes_is_not_a_finding() {
    let (ok, said) = verdict(Some(&stats("7")), &["crashes/README.txt"], "success");
    assert!(ok, "{said}");
}

// ---- the rule that decides `fuzz-status` ----

/// 2026-12-27T12:00:00Z.
const NOW: &str = "1798372800";

/// One run as GitHub lists it (the fields of run 52085635048, recorded
/// 2026-12-27, that the rule reads).
fn run(
    id: u64,
    created: &str,
    branch: &str,
    status: &str,
    conclusion: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "name": "fuzz-nightly",
        "head_branch": branch,
        "event": "schedule",
        "status": status,
        "conclusion": conclusion,
        "created_at": created,
        "run_started_at": created,
        "updated_at": created,
        "html_url": format!("https://github.com/energyatom/agentic-manager/actions/runs/{id}"),
    })
}

fn judge(answer: &str) -> (bool, String) {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("runs.json");
    std::fs::write(&file, answer).unwrap();
    script("fuzz_status.sh", &[file.to_str().unwrap(), NOW])
}

fn status(runs: &[serde_json::Value]) -> (bool, String) {
    judge(&serde_json::json!({"total_count": runs.len(), "workflow_runs": runs}).to_string())
}

#[test]
fn a_fresh_green_night_is_green_and_named() {
    let (ok, said) = status(&[
        run(
            52085635049,
            "2026-12-27T09:06:17Z",
            "main",
            "completed",
            Some("success"),
        ),
        run(
            52085635048,
            "2026-12-26T09:06:17Z",
            "main",
            "completed",
            Some("failure"),
        ),
    ]);
    assert!(ok, "{said}");
    assert!(
        said.starts_with("green: ") && said.contains("/actions/runs/52085635049"),
        "{said}"
    );
}

#[test]
fn a_newest_run_that_did_not_succeed_is_red_and_named() {
    for conclusion in [
        "failure",
        "cancelled",
        "timed_out",
        "startup_failure",
        "skipped",
    ] {
        let (ok, said) = status(&[
            run(
                52085635048,
                "2026-12-27T09:06:17Z",
                "main",
                "completed",
                Some(conclusion),
            ),
            run(
                51924344115,
                "2026-12-26T08:52:00Z",
                "main",
                "completed",
                Some("success"),
            ),
        ]);
        assert!(!ok, "{said}");
        assert!(
            said.contains("/actions/runs/52085635048") && said.contains(conclusion),
            "{said}"
        );
    }
}

/// The newest run decides, whatever order the list comes in.
#[test]
fn the_newest_run_is_found_in_any_order() {
    let (ok, said) = status(&[
        run(
            1,
            "2026-12-26T08:52:00Z",
            "main",
            "completed",
            Some("success"),
        ),
        run(
            2,
            "2026-12-27T09:06:17Z",
            "main",
            "completed",
            Some("failure"),
        ),
    ]);
    assert!(!ok, "{said}");
    assert!(said.contains("/actions/runs/2)"), "{said}");
}

#[test]
fn no_finished_run_on_main_is_red() {
    let (ok, said) = status(&[]);
    assert!(!ok);
    assert!(
        said.contains("no finished fuzz-nightly run on main"),
        "{said}"
    );
    let (ok, said) = status(&[
        run(
            3,
            "2026-12-27T09:06:17Z",
            "story/5-34",
            "completed",
            Some("success"),
        ),
        run(4, "2026-12-27T10:06:17Z", "main", "in_progress", None),
    ]);
    assert!(!ok);
    assert!(
        said.contains("no finished fuzz-nightly run on main"),
        "{said}"
    );
}

/// A run still going does not hide the finished one before it.
#[test]
fn a_run_in_progress_is_passed_over() {
    let (ok, said) = status(&[
        run(4, "2026-12-27T10:06:17Z", "main", "in_progress", None),
        run(
            5,
            "2026-12-27T09:06:17Z",
            "main",
            "completed",
            Some("success"),
        ),
    ]);
    assert!(ok, "{said}");
    assert!(said.contains("/actions/runs/5)"), "{said}");
}

#[test]
fn a_green_run_older_than_48_hours_is_red_and_named() {
    let (ok, said) = status(&[run(
        6,
        "2026-12-25T12:00:00Z",
        "main",
        "completed",
        Some("success"),
    )]);
    assert!(ok, "exactly 48 hours: {said}");
    let (ok, said) = status(&[run(
        6,
        "2026-12-25T11:59:59Z",
        "main",
        "completed",
        Some("success"),
    )]);
    assert!(!ok, "{said}");
    assert!(
        said.contains("older than 48 hours") && said.contains("/actions/runs/6)"),
        "{said}"
    );
}

/// Without the time the age is unknown, so an old green run is not green.
#[test]
fn a_missing_time_is_red() {
    let runs = serde_json::json!({"workflow_runs": [run(
        6,
        "2026-12-27T09:06:17Z",
        "main",
        "completed",
        Some("success"),
    )]});
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("runs.json");
    std::fs::write(&file, runs.to_string()).unwrap();
    let file = file.to_str().unwrap();
    for args in [&[file][..], &[file, ""][..], &[file, "soon"][..]] {
        let (ok, said) = script("fuzz_status.sh", args);
        assert!(!ok, "{args:?}: {said}");
        assert!(said.contains("could not be read"), "{args:?}: {said}");
    }
}

#[test]
fn an_answer_that_cannot_be_read_is_red() {
    for answer in [
        "",
        "not json",
        "[]",
        "{}",
        r#"{"message":"Resource not accessible by integration","status":"403"}"#,
        r#"{"workflow_runs":[{"head_branch":"main","status":"completed","conclusion":"success"}]}"#,
    ] {
        let (ok, said) = judge(answer);
        assert!(!ok, "{answer}: {said}");
        assert!(said.contains("could not be read"), "{answer}: {said}");
    }
    let (ok, said) = script("fuzz_status.sh", &["/nonexistent/runs.json", NOW]);
    assert!(!ok);
    assert!(said.contains("could not be read"), "{said}");
}

// ---- the tokens ----

/// Every `permissions:` block of a workflow: (its indent, its `key: value`
/// lines).
fn permissions(rel: &str) -> Vec<(usize, Vec<String>)> {
    let code = code(rel);
    let indent = |l: &str| l.len() - l.trim_start().len();
    let lines: Vec<&str> = code.lines().collect();
    let mut out = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        let Some(rest) = line.trim_start().strip_prefix("permissions:") else {
            continue;
        };
        let mut granted: Vec<String> = lines[n + 1..]
            .iter()
            .take_while(|l| indent(l) > indent(line))
            .map(|l| l.trim().to_string())
            .collect();
        if !rest.trim().is_empty() && rest.trim() != "{}" {
            granted.push(rest.trim().to_string());
        }
        out.push((indent(line), granted));
    }
    out
}

#[test]
fn the_nightly_token_is_read_only() {
    assert_eq!(
        permissions(NIGHTLY),
        [(0, vec!["contents: read".to_string()])]
    );
}

/// Nothing at the top; `actions: read` on the one job alone, with the read
/// of the repository its checkout needs.
#[test]
fn the_status_job_alone_reads_actions_and_writes_nothing() {
    assert_eq!(
        permissions(STATUS),
        [
            (0, vec![]),
            (
                4,
                vec!["contents: read".to_string(), "actions: read".to_string()]
            ),
        ]
    );
}

#[test]
fn neither_workflow_names_a_secret_and_every_action_is_pinned() {
    for rel in [NIGHTLY, STATUS] {
        let text = read(rel);
        assert!(!text.to_lowercase().contains("secrets"), "{rel}");
        for line in text.lines().filter(|l| l.contains("uses: ")) {
            let sha = line.split('@').nth(1).unwrap_or("");
            let sha = sha.split(' ').next().unwrap_or("");
            assert!(
                sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit()),
                "{rel}: {line}"
            );
        }
    }
}

/// `fuzz-status` runs on every pull request and hands the rule the run list
/// of main and the time.
#[test]
fn the_status_check_runs_on_every_pull_request() {
    let job = code(STATUS);
    assert!(
        job.contains("\non:\n  pull_request:\n\n"),
        "no filter: {job}"
    );
    assert!(job.contains("\n  fuzz-status:\n    name: fuzz-status\n"));
    let steps = steps(STATUS);
    let step = &steps[step_with(
        &steps,
        "bash .github/fuzz_status.sh runs.json \"$(date +%s)\"",
    )];
    assert!(step.contains("actions/workflows/fuzz-nightly.yml/runs?branch=main"));
    // The rule's own exit code ends the step: nothing follows it.
    assert!(
        step.trim_end()
            .ends_with("bash .github/fuzz_status.sh runs.json \"$(date +%s)\""),
        "{step}"
    );
    assert!(!job.contains("continue-on-error") && !job.contains(" if: "));
}
