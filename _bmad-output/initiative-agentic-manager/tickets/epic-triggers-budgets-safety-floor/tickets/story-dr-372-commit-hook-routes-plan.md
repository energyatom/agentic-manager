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

## Review round 1 (2026-12-16)

Findings fixed: 1 (high) A-C behind an unknown launcher: `other_program`
walks an unknown program's words from `env`, `gh` or `git` and refuses a
start-up variable among them; 2 (medium) an unparsable command that sets a
start-up variable or names gh is refused (`UNREAD_STARTUP`); 3 (medium)
`gh config --host h set <key>`: the verbs are looked for in every word; 7
(low) seven more start-up variables; 8 (low) clone's
`--config=<key>=<value>` crashed (`AttributeError`), now a Word again and
refused normally. 10: `just` pinned to 1.59.0 in the Linux job (the
version the macOS job last installed; that job's own line stays
unpinned). Recorded, not fixed (register DR-372): 4 gh config on disk, 5
`gh api`, 6 shell start-up files, 9 false positives kept on purpose.

### Red run (review round 1)

`python3 -I .claude/hooks/test_check_before_commit.py Hook.test_dr372_review1_findings`
before the fix (temporary paths shortened to TMP):

```
refused: 'caffeinate env BASH_ENV=./y2 bash -c true' -> 0
refused: 'stdbuf -o0 env BASH_ENV=./y bash -c true' -> 0
refused: 'arch -arm64 env BASH_ENV=./y bash -c true' -> 0
refused: 'ionice -c3 env BASH_ENV=./y bash -c true' -> 0
refused: 'sandbox-exec -p x env BASH_ENV=./y bash -c true' -> 0
refused: 'script -q /dev/null env BASH_ENV=./y bash -c true' -> 0
refused: 'nohup caffeinate env PYTHONSTARTUP=./y python3 -i' -> 0
refused: 'caffeinate gh extension install o/x' -> 0
refused: 'caffeinate gh zz' -> 0
refused: 'stdbuf -o0 gh repo fork o/r -- -c core.hooksPath=/dev/null' -> 0
refused: 'caffeinate gh repo clone o/r -- -c core.hooksPath=/dev/null' -> 0
refused: "BASH_ENV=./y2 bash -c 'case a in a) :;; esac'" -> 0
refused: "ENV=./x sh -c 'case a in a) :;; esac'" -> 0
refused: 'gh zz; case a in a) :;; esac' -> 0
refused: 'gh config --host github.com set browser /usr/bin/true' -> 0
refused: 'gh repo fork o/r -- --config=core.hooksPath=x' -> 2 Blocked: the commit hook failed (AttributeError: 'str' object has no attribute 'dynamic'), so this command cannot be checked.
refused: 'git -C TMP clone --config=core.hooksPath=x o d' -> 2 Blocked: the commit hook failed (AttributeError: 'str' object has no attribute 'dynamic'), so this command cannot be checked.
refused: 'JAVA_TOOL_OPTIONS=-javaagent:x.jar true' -> 0
refused: '_JAVA_OPTIONS=-Dx=y true' -> 0
refused: 'GCONV_PATH=TMP/fake true' -> 0
refused: 'RUSTC_WRAPPER=TMP/fake/w true' -> 0
refused: 'RUSTC_WORKSPACE_WRAPPER=TMP/fake/w true' -> 0
refused: 'npm_config_script_shell=TMP/fake/s true' -> 0
refused: 'NPM_CONFIG_SCRIPT_SHELL=TMP/fake/s true' -> 0
Ran 1 test in 0.884s
FAILED (failures=1)
```

Green: `test_check_before_commit.py` 122 tests OK.

## Review round 2 (2026-12-16)

Since PR 199 merged, the commit hook refuses running an edited hook test
from a worktree. Owner decision (2026-12-16): the sanctioned red run is a
commit attempt whose pre-commit gate fails on the new test, so the red
run below is the gate's output. The branch first merged origin/main
(8cb84a9; register conflict on DR-372 only, this branch's row kept).

Fixes: 1 (critical) export, declare, typeset, local, readonly, env and
plain prefixes read a variable's name after quotes and escapes resolve
(`assignment`); a name the hook cannot resolve is refused. 2 (high)
osascript, automator and `shortcuts run` are refused; `open` with an app
that runs command lines (`-a Terminal`, `-b com.apple.Terminal`, iTerm,
Warp, ...) or a file that runs (`.command`, `.tool`, `.scpt`, `.workflow`,
`.app`, ...) is refused. 3 (medium) when the hook cannot parse a command,
every word naming an existing file is read as a script and a missing path
with a `/` refuses (`unreadable_script`); cost: an unparsable command that
names such a path is refused. 4 (low) `gh repo create --clone -- <args>` is
checked as clone; `git clone --recurse-submodules`/`--recursive` (also
through gh) is refused, fail closed.

### Red run (review round 2)

Commit attempt with only the test file staged; the gate's `hook-tests`
step (temporary paths shortened to TMP):

```
hook-tests: .claude/hooks/test_check_before_commit.py
FAIL: test_dr372_review2_findings (__main__.Hook.test_dr372_review2_findings)
First list contains 27 additional elements.
refused: 'export "GIT_CONFIG_PARAMETERS=\'core.hooksPath=/dev/null\'"; git -C TMP/wt commit -m x' -> 0
refused: 'export "BASH_ENV=./y2"; bash -c true' -> 0
refused: 'declare -x "GIT_DIR=/tmp/x"; git -C TMP/wt status' -> 0
refused: 'export "HOME=/tmp"; git -C TMP/wt status' -> 0
refused: 'export "PATH=/tmp/fake"; git -C TMP/wt status' -> 0
refused: "export 'BASH_ENV'=./y2; bash -c true" -> 0
refused: 'export B\\ASH_ENV=./y2; bash -c true' -> 0
refused: 'export "ZDOTDIR=."; zsh -c true' -> 0
refused: 'f() { local "BASH_ENV=./y2"; bash -c true; }; f' -> 0
refused: 'readonly "BASH_ENV=./y2"; bash -c true' -> 0
refused: 'osascript -e \'do shell script "sh ./y2"\'' -> 0
refused: 'osascript -e \'tell app "Terminal" to do script "./y2"\'' -> 0
refused: 'shortcuts run zz' -> 0
refused: 'open -a iTerm .' -> 0
refused: 'open -b com.apple.Terminal TMP/r2' -> 0
refused: './y2; case a in a) :;; esac' -> 0
refused: "./y2 'unclosed" -> 0
refused: 'sh y2; case a in a) :;; esac' -> 0
refused: '. ./y2; case a in a) :;; esac' -> 0
refused: 'make -f y2; case a in a) :;; esac' -> 0
refused: "python3 y2 'x" -> 0
refused: 'xargs sh < y2; case a in a) :;; esac' -> 0
refused: './missing; case a in a) :;; esac' -> 0
refused: 'gh repo create x --clone -- -c core.hooksPath=/dev/null' -> 0
refused: 'gh repo clone o/r d -- --recurse-submodules' -> 0
refused: 'git -C TMP clone --recurse-submodules o d' -> 0
refused: 'git -C TMP clone --recursive o d' -> 0
Ran 123 tests in 47.688s
FAILED (failures=1)
error: recipe `hook-tests` failed with exit code 1
pre-commit: 'just check' is red; commit refused. Fix it and commit again.
```

## Verify-only check of round 2 (2026-12-16)

Items 1, 2, 4 verified; item 3 had one more medium in the same family: in
a command the hook cannot parse, a script path built by a `$` expansion
or a glob was not read. Fix (`unreadable_script`, fail closed): a word
with `$` and `/`, a glob word (`[..]`, `?`, `*` beside other characters),
or any backtick refuses. Cost: an unparsable command with such a word (a
case pattern such as `foo*)`, say) is refused. Not independently reviewed
(no further review round).

### Red run (verify fixes)

Commit attempt with only the test file staged; the gate's `hook-tests`
step (temporary paths shortened to TMP; the backtick row was already
refused):

```
hook-tests: .claude/hooks/test_check_before_commit.py
FAIL: test_dr372_verify_unparsed_built_paths (__main__.Hook.test_dr372_verify_unparsed_built_paths)
First list contains 8 additional elements.
refused: 'sh $PWD/y2; case a in a) :;; esac' -> 0
refused: 'sh "$PWD/y2" \'x' -> 0
refused: "sh ${PWD}/y2 'x" -> 0
refused: "$PWD/y2 'x" -> 0
refused: '"$PWD"/y2; case a in a) :;; esac' -> 0
refused: 'sh y[2]; case a in a) :;; esac' -> 0
refused: ". y[2] 'x" -> 0
refused: 'sh y?; case a in a) :;; esac' -> 0
Ran 124 tests in 46.258s
FAILED (failures=1)
error: recipe `hook-tests` failed with exit code 1
pre-commit: 'just check' is red; commit refused. Fix it and commit again.
```

status: in-review
