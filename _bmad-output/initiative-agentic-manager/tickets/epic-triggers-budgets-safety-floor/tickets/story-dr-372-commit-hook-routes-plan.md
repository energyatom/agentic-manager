# DR-372 A-C: three open routes in the commit hook, and the hook tests in the gate (plan)

Branch `hooks/abc-routes`, stacked on `hooks/commit-detect` (PR 199, head
02a7818); the PR targets `hooks/commit-detect` and is retargeted to main
after PR 199 merges. Owner-approved follow-up (2026-12-16), relayed by the
manager. One story, no new crate, no new dependency.

## Design

- (A) `check_before_commit.py`: `STARTUP_ENV`, variables that make a shell,
  interpreter or loader run code at start-up (`BASH_ENV`, `ENV`, `ZDOTDIR`,
  `PROMPT_COMMAND`, `PS0`-`PS4`, `SHELLOPTS`, `BASHOPTS`, `FPATH`,
  `PYTHONSTARTUP`, `PYTHONPATH`, `PERL5OPT`, `RUBYOPT`, `NODE_OPTIONS`,
  `LUA_INIT`, `LD_PRELOAD`, `DYLD_*`, `GH_CONFIG_DIR`, ...) and exported
  `BASH_FUNC_*` functions. `note_assignment` (every assignment, `env`,
  `export`, `declare`, `read`, `printf -v`) adds them to `S.hidden`, so the
  command is refused whatever it runs (conservative: the file they name is
  never read).
- (B) `gh_in`: `gh repo fork ... -- <args>` is walked as `git clone <args>`,
  exactly like `gh repo clone` (the `-c` allow-list, `--template`,
  `--upload-pack`).
- (C) `gh_in`: refused: `gh alias set|import`; `gh extension|ext|extensions`
  other than list, search, browse, remove; `gh config set` of a key outside
  `GH_SAFE_CONFIG`; any gh command outside `GH_BUILTIN` (an alias or an
  extension already installed). gh's leading `-R/--repo` is skipped.
- (2) `just hook-tests` runs every `.claude/hooks/test_*.py` with
  `python3 -I`, after dropping git's `GIT_*` variables; `check` depends on
  it (git's pre-commit and CI's macOS job); CI's Linux job installs `just`
  and runs `just hook-tests` (ubuntu-24.04 ships python3 and git). No python3
  fails the recipe, never skips.
- (3) Register: DR-372 notes A-C closed; the `reference-transaction` stamp
  hook stays the structural fix, not built.

## Tests first

- `.claude/hooks/test_check_before_commit.py`:
  `test_dr372_startup_variables_gh_passthrough_and_gh_commands` (corpus rows
  for A, B, C with free controls).
- `xtask/tests/gate_runs_hook_tests.rs`: `just check` depends on
  `hook-tests`, the recipe runs `.claude/hooks/test_*.py` with `python3 -I`,
  CI runs `just check` and `just hook-tests`.

## Red run

Hook corpus, before the fix (temporary paths shortened to TMP; rows already
refused before the fix are not listed):

```
refused: "BASH_ENV=TMP/fake/runme bash -c 'echo hi'" -> 0
refused: "BASH_ENV=TMP/fake/runme bash -c 'git -C TMP/wt status'" -> 0
refused: 'env BASH_ENV=TMP/fake/runme bash -c true' -> 0
refused: 'export BASH_ENV=TMP/fake/runme; bash -c true' -> 0
refused: 'declare -x BASH_ENV=TMP/fake/runme; bash -c true' -> 0
refused: 'read BASH_ENV <<< TMP/fake/runme; export BASH_ENV; bash -c true' -> 0
refused: 'ENV=TMP/fake/runme sh -c true' -> 0
refused: 'ZDOTDIR=TMP/fake zsh -c true' -> 0
refused: 'PROMPT_COMMAND=TMP/fake/runme bash -ic true' -> 0
refused: "PS4='$(TMP/fake/runme)' bash -xc true" -> 0
refused: "SHELLOPTS=xtrace PS4='$(TMP/fake/runme)' bash -c true" -> 0
refused: 'PYTHONSTARTUP=TMP/fake/runme python3 -i' -> 0
refused: "PYTHONPATH=TMP/fake python3 -c 'import runme'" -> 0
refused: 'PERL5OPT=-MTMP perl -e 1' -> 0
refused: 'RUBYOPT=-rTMP/fake/runme ruby -e 1' -> 0
refused: "NODE_OPTIONS='--require TMP/fake/runme' node -e 1" -> 0
refused: 'DYLD_INSERT_LIBRARIES=TMP/fake/x.dylib git -C TMP/wt status' -> 0
refused: 'LD_PRELOAD=TMP/fake/x.so git -C TMP/wt status' -> 0
refused: 'GH_CONFIG_DIR=TMP/fake gh pr view 1' -> 0
refused: 'gh repo fork o/r --clone -- -c core.hooksPath=TMP/h' -> 0
refused: 'gh repo fork --clone o/r -- -c core.fsmonitor=TMP/fake/runme' -> 0
refused: 'gh repo fork o/r --clone=true -- --config core.fsmonitor=TMP/fake/runme' -> 0
refused: 'gh repo fork o/r --clone -- --template=TMP/t' -> 0
refused: 'gh repo fork o/r --clone -- --upload-pack=TMP/fake/runme' -> 0
refused: "gh alias set --shell zz 'bash TMP/fake/runme'" -> 0
refused: "gh alias set zz '!bash TMP/fake/runme'" -> 0
refused: "gh alias set zz 'pr list'" -> 0
refused: 'gh extension install o/gh-zz' -> 0
refused: 'gh ext install o/gh-zz' -> 0
refused: 'gh extension upgrade --all' -> 0
refused: 'gh extension create zz' -> 0
refused: 'gh extension exec zz' -> 0
refused: 'gh zz' -> 0
refused: 'gh -R o/r zz' -> 0
refused: "gh config set pager 'less -R'" -> 0
refused: 'gh config set -h github.com editor vim' -> 0
refused: 'gh config set browser open' -> 0
refused: 'gh config set zz x' -> 0
Ran 1 test in 1.647s
FAILED (failures=1)
```

Gate test, before the justfile and CI change:

```
FAIL [   0.013s] (1/1) xtask::gate_runs_hook_tests just_check_and_both_ci_jobs_run_the_hook_tests
thread 'just_check_and_both_ci_jobs_run_the_hook_tests' panicked at xtask/tests/gate_runs_hook_tests.rs:32:5:
`just check` runs hook-tests: check: fmt-check clippy test doctest check-deps check-forbid denylist runtime-paths fixed-hosts seam-guard register validate sandbox
Summary [   0.017s] 1 test run: 0 passed, 1 failed, 0 skipped
```

Note: the justfile and CI edits were written first, set aside as a patch
(`git diff` to a scratch file, `git checkout --` of the two files), the gate
test run red, then the patch re-applied with `git apply`.

## Green run

- `python3 -I .claude/hooks/test_check_before_commit.py`: 121 tests OK
  (120 before plus the new one).
- `just hook-tests`: test_check_before_commit 121, test_check_cargo_target
  41, test_plan_gate 28, all OK.
- `cargo nextest run -p xtask --test gate_runs_hook_tests --test
  gate_runs_egress_scans --test register`: 30 passed.

status: in-review
