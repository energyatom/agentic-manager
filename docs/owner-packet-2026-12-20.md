# Owner packet, 2026-12-20

Two parts, both for the owner to run by hand on their Mac. Nothing here was run by the agent that wrote it; everything was read from the repo at main `4ddc07c` (Story 4.12, #230).

- Part A: the hooks-off commands for the #207 follow-up (branch `story/ref-env`) and the #220 Q5 justfile line. An agent may not run these; the commit hooks refuse them.
- Part B: the real-key checks DR-215, DR-067, DR-233 and DR-203. **An agent must never enter, see or store a key.** The key goes into the OS keychain only through the Key field of **Add an Account** on the app's Accounts page, typed or pasted by you; never into a file, a command line, an environment variable, chat or a screenshot.

Shorthand used below (set in each Terminal tab you use; nothing here needs it exported to other tools):

```bash
export MAIN=/Users/hiteshmamgain/Developer/agentic-manager
```

---

## Part A: hooks-off commands

### A1. The #207 follow-up (`story/ref-env`)

**State found (read-only, 2026-12-20):** worktree `/Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/refenv`, branch `story/ref-env`, HEAD `e78e528` (Q11 #220), behind `origin/main` by 10 commits (can fast-forward). Four files are staged, nothing committed:

| File | Staged change |
|---|---|
| `.githooks/pre-commit` | +3: `unset GIT_ASKPASS GIT_SSH_COMMAND GIT_TERMINAL_PROMPT GIT_PAGER` before the plan gate |
| `.githooks/reference-transaction` | +19/-7: the stub's two first git calls drop the same four names (`env -u`); comments for owner orders 2026-12-18 and 2026-12-19 (GIT_TRACE2_PARENT_SID refused) |
| `.claude/hooks/test_ref_gate.py` | +73: test_q5 (trace2 canary run over every git the gate starts), test_q4 (fetch and `pull --ff-only` still pass), test_q6 |
| `docs/deferred-register.md` | one row changed: DR-384 gets the 2026-12-18/19 owner orders and the builder audit |

(`git diff --cached --stat`: 4 files, 90 insertions, 7 deletions.)

**Commit message file: gone.** `/private/tmp/claude-501/s/701696659717/scratchpad/msg-ref-env.txt` no longer exists. Below is a replacement drafted from the staged diff; save it yourself (step 1).

**Predicted merge conflict: none.** `git -C <wt> diff HEAD origin/main -- .githooks .claude/hooks --stat` printed nothing, so main has not touched the gate files since the branch point. The one place that can still conflict is the DR-384 row in `docs/deferred-register.md` (one long line) if another PR edited that row; see step 3.

**1. Write the commit message.**

```bash
cat > /tmp/msg-ref-env.txt <<'EOF'
Ref gate: the four transport and pager names never reach a git the gate or pre-commit starts (DR-384)

Owner order 2026-12-18 (#207): GIT_ASKPASS, GIT_SSH_COMMAND, GIT_TERMINAL_PROMPT
and GIT_PAGER stay on the stub's allow-list only if the gate's own git calls
never see them.

- .githooks/reference-transaction: the two git calls before the env -i scrub
  run with those four names unset.
- .githooks/pre-commit: unset them before the plan gate runs.
- Owner order 2026-12-19: GIT_TRACE2_PARENT_SID refuses a judged update
  (already off the allow-list; now named and tested, test_q6).
- .claude/hooks/test_ref_gate.py: test_q5 traces every git the gate starts with
  the four set to canaries; test_q4 keeps fetch and pull --ff-only passing.
- docs/deferred-register.md: DR-384 records the audit and the orders.

Gate files, so committed by the owner with hooks off.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>
EOF
```

Success: no output.

**2. Commit with hooks off** (this is the step the hooks refuse an agent).

```bash
git -C /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/refenv -c core.hooksPath=/dev/null commit -F /tmp/msg-ref-env.txt
```

Success: `[story/ref-env <sha>] Ref gate: the four transport...` and `4 files changed, 90 insertions(+), 7 deletions(-)`.

**3. Bring the branch up to main** (hooks off again: a clean merge is otherwise refused by the gate, DR-384 (1)).

```bash
git -C /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/refenv fetch origin
git -C /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/refenv -c core.hooksPath=/dev/null merge --no-edit origin/main
```

Success: `Merge made by the 'ort' strategy.` (or `Already up to date.` if main has not moved since the fetch).

If it reports `CONFLICT`:

- In a gate file (`.githooks/*`, `.claude/hooks/*`): main changed it after this was written. Do not guess; `git -C <wt> merge --abort` and ask for the branch to be redone on the new main.
- In `docs/deferred-register.md` (the DR-384 row): keep main's version of the row and re-add this branch's sentences from "Owner order (2026-12-18, #207)" to the end of the row's Item cell ("... Open follow-ups: (5), (6) after a week live, (7)."). Then `git -C <wt> add docs/deferred-register.md` and `git -C <wt> -c core.hooksPath=/dev/null commit --no-edit`.

**4. Push.**

```bash
git -C /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/refenv push -u origin story/ref-env
```

Success: `* [new branch] story/ref-env -> story/ref-env` (or a plain update). If a hook refuses the push, repeat it with `-c core.hooksPath=/dev/null` after `git -C <wt>`.

**5. Open the PR.**

```bash
gh pr create --repo energyatom/agentic-manager --base main --head story/ref-env --title "Ref gate: the four transport and pager names never reach a gate git (DR-384)" --body "Gate files: .githooks/pre-commit, .githooks/reference-transaction, .claude/hooks/test_ref_gate.py, plus the DR-384 row. Owner orders 2026-12-18 and 2026-12-19. Committed by the owner with hooks off."
```

Success: prints the PR URL.

**6. Wait for CI, then merge** (both jobs must be green; read the result first).

```bash
gh pr checks --repo energyatom/agentic-manager story/ref-env --watch
```

Success: every check `pass`, exit 0.

```bash
gh pr merge --repo energyatom/agentic-manager story/ref-env --squash
```

Success: `Merged pull request` (add `--delete-branch` only if you also want the remote branch gone).

**7. Pull the main checkout with hooks off.** A gate change reaches local main only this way (DR-384 (9)); a plain pull is refused.

```bash
git -C /Users/hiteshmamgain/Developer/agentic-manager -c core.hooksPath=/dev/null pull --ff-only origin main
```

Success: `Fast-forward` listing the four files; `git -C /Users/hiteshmamgain/Developer/agentic-manager status -sb` shows `## main...origin/main` with no ahead/behind.

**8. Repin the ref gate.** Verified against the code, not assumed: `.githooks/reference-transaction` loads the gate from the pin `am-ref-gate/main` under the common git dir, and DR-383's recovery text gives exactly this command. In the main checkout the common git dir is `.git`, and `.git/am-ref-gate/main` exists today. Until you write the pin, the pin still names the old main and every branch update is refused (DR-383 (q)).

```bash
cd /Users/hiteshmamgain/Developer/agentic-manager && git rev-parse refs/heads/main > "$(git rev-parse --git-common-dir)/am-ref-gate/main"
```

Success: no output. Check: `cat /Users/hiteshmamgain/Developer/agentic-manager/.git/am-ref-gate/main` prints the same sha as `git -C /Users/hiteshmamgain/Developer/agentic-manager rev-parse main`. Do not remove the pin (the old "remove it" recovery is superseded; DR-384 (9)).

(The shorter form `git rev-parse refs/heads/main > .git/am-ref-gate/main` is the same thing when run at the root of the main checkout; the form above also works from any folder of it.)

**9. Clean up** (optional): `git -C /Users/hiteshmamgain/Developer/agentic-manager worktree remove /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/refenv` and delete its dir under `~/cargo-target/` if one exists (the manager's job per AGENTS.md; skip if unsure).

**If it fails:** a refusal text from a hook, copy it verbatim into the PR; do not work around it by another route. If step 2 says nothing is staged, the index was reset: `git -C <wt> status` will show; the changes are lost from the index only if someone ran `git reset`, and the diff can be rebuilt from DR-384's row.

### A2. The #220 Q5 justfile line

**State found:** on main `4ddc07c`, `grep -n 'drop-folder' justfile` gives one hit, line 95 (the `validate` loop), and `grep -n 'import-outside' justfile` gives nothing. `fixtures/projects/import-outside/` exists. So the line is **still missing**.

The edit: on line 95, insert `fixtures/projects/import-outside/ ` right after `fixtures/projects/drop-folder/ ` (before `templates/departments/*/`). One line changes.

Before:

```
... fixtures/projects/scheduled/ fixtures/projects/drop-folder/ templates/departments/*/ templates/roles/*/ templates/samples/*/; do
```

After:

```
... fixtures/projects/scheduled/ fixtures/projects/drop-folder/ fixtures/projects/import-outside/ templates/departments/*/ templates/roles/*/ templates/samples/*/; do
```

**1. Fresh branch worktree off main.**

```bash
cd /Users/hiteshmamgain/Developer/agentic-manager && git fetch origin && git worktree add -b chore/validate-import-outside /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/q5line origin/main
```

Success: `HEAD is now at <sha> ...`. Re-check that it is still missing: `grep -c 'import-outside' /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/q5line/justfile` should print `0`; if it prints 1 or more, stop, someone already did it.

**2. Make the edit** (macOS `sed`; it changes only the one line that holds `drop-folder/`).

```bash
sed -i '' 's#fixtures/projects/drop-folder/ #fixtures/projects/drop-folder/ fixtures/projects/import-outside/ #' /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/q5line/justfile
```

Success: `git -C /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/q5line diff --stat` shows `justfile | 2 +-` (1 insertion, 1 deletion) and the diff is only the inserted words.

**3. Check it validates** (builds into your own target dir; do it from the worktree; one minute or so).

```bash
cd /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/q5line && CARGO_TARGET_DIR=$HOME/cargo-target/q5line just validate
```

Success: exit 0 with no `error` lines, and `import-outside` among the validated folders. (If `just validate` is not the recipe's name here, `grep -n 'drop-folder' justfile` shows which recipe holds the loop; run that.) If `import-outside` fails validation, that is a real fixture finding: do not commit; report it.

**4. Commit with hooks off.**

```bash
git -C /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/q5line add justfile && git -C /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/q5line -c core.hooksPath=/dev/null commit -m "justfile: validate fixtures/projects/import-outside/ (#220 Q5)" -m "Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>"
```

Success: `1 file changed, 1 insertion(+), 1 deletion(-)`. Note: a commit that changes a recipe `just check` runs is the DR-384 (10) case, which is why this needs hooks off.

**5. Push, PR, wait, merge.**

```bash
git -C /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/q5line push -u origin chore/validate-import-outside
```

```bash
gh pr create --repo energyatom/agentic-manager --base main --head chore/validate-import-outside --title "justfile: validate import-outside (#220 Q5)" --body "One-line change: fixtures/projects/import-outside/ added to the validate loop after drop-folder/. Committed with hooks off (a recipe change, DR-384 (10))."
```

```bash
gh pr checks --repo energyatom/agentic-manager chore/validate-import-outside --watch
```

```bash
gh pr merge --repo energyatom/agentic-manager chore/validate-import-outside --squash
```

Success: checks all `pass`; `Merged pull request`. Then pull main and, because the justfile is a recipe file the gate compares (DR-384 (10)), repin as in A1 step 7 and 8 (the pull needs hooks off for the same reason).

**If you do A1 and A2:** do A1 first and finish its repin, then start A2 from the new main so the worktree does not carry the old gate.

---

## Part B: real-key checks

Common rules for all four:

- **Key:** a real, valid key with a little credit. Keep it in your password manager. You type or paste it yourself in the **Key** field on the app's Accounts page ("Accounts on the page" below); it is stored in the macOS login Keychain only (service `agentic-manager`). Never put it in a file, a command line, an environment variable, a screenshot or a message to an agent.
- **An agent must never enter the key,** run these steps, or read a Keychain dialog's password prompt. If an agent is helping, it only reads what you paste back (the outcome lines named under "Record").
- **Keychain dialogs:** if macOS asks whether `agentic` or `security` may use the item, enter your login password and click **Allow**, never **Always Allow**.
- **Build once, and do not rebuild between add and test** (a rebuild changes the binary and makes macOS ask again, which is harmless but noisy). The binary is `"$CARGO_TARGET_DIR/debug/agentic"`; below it is `$AGENTIC`.
- Run each in a real Terminal, from the main checkout, after the two Part A PRs are merged and main is pulled.

Setup (once):

```bash
cd /Users/hiteshmamgain/Developer/agentic-manager && just web-build && cargo build -q -p am-app --bin agentic && export AGENTIC="${CARGO_TARGET_DIR:-$PWD/target}/debug/agentic" && "$AGENTIC" accounts list
```

Success: the build finishes and `accounts list` prints the local Accounts (`local-lmstudio`, `local-ollama`) with their health; no error. (If your target dir is elsewhere, set `AGENTIC` to the path `cargo` printed.) `just web-build` comes first because the binary holds the web pages.

**Accounts on the page** (changed 2026-12-25). Story 5.5a (PR #272) takes `agentic accounts add` and `accounts remove` out of the CLI, so adding and removing an Account is done on the app's Accounts page. These steps need a build of main with #272 merged. `accounts list` and `accounts test` stay in the CLI.

- **Open the page:** in a second Terminal tab (set `AGENTIC` there too), run `"$AGENTIC" serve --project <one of your project folders>`. The app opens in your browser; go to **Models & Costs**, which shows **Accounts**. Press Ctrl-C in that tab when you are done.
- **Add:** click **Add Account**, choose the provider, type the id, click **Continue**. Read where calls will go. Paste the key in **Key**, leave **Check the key with the provider** on, type the id again to confirm, click **Add**. The check is one request for the model list, to that provider only; it uses no tokens. If the provider refuses the key (401 or 403), nothing is saved. If the check fails for another reason, the key is saved and the page says "couldn't check this key".
- **Clear the clipboard** straight after: `pbcopy < /dev/null`.
- **Remove:** click **Remove** on the Account's card, leave **Keep the key in the Keychain** off, type the id, type `yes`, click **Remove**. It is refused while a seat still names the Account; the page lists what to change first.

Where the existing procedure lives: the 2.5 plan's "What the owner must do (hitl)" table, steps R1 to R8, in `_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-keys-never-leave-the-keychain-plan.md`. DR-215 and DR-067 use it; DR-233 and DR-203 have **no written procedure** beyond their rows, so theirs are marked proposed.

### B1. DR-215: "The owner's real-key review of story 2.5 on their Mac" (deferred, target 4.13, must close: yes, open)

Row text: build the branch's `agentic`, run `agentic accounts add anthropic` with the real key, then `accounts list` and `accounts test anthropic`, then `just leak-scan` over the logs, journal and config, and record the summary lines. Also (owner, 2026-12-01): with `anthropic` added, run a project step on it and check live that the refusal names epic 4 story 18, with no Keychain dialog. Procedure exists: the 2.5 plan's R1 to R8 (first part). The second part ("run a project step") has no written steps; the one below is **proposed**. Note: 4.18a to 4.18d are merged now, so the refusal wording may have changed from "epic 4 story 18"; record what you actually see. The row was written before story 5.5a: `agentic accounts add` is now the Accounts page, as in step 2.

Key: your real Anthropic API key (with a little credit). Cost: `accounts test` with the default model is about US$0.002; with `--model claude-haiku-5-5` about US$0.0001. Under one US cent in total.

1. Stop any `agentic serve` started from an older build. Confirm no Account named `anthropic` exists yet: `"$AGENTIC" accounts list`.
2. Open the Accounts page and add the Account ("Accounts on the page" above): provider **Anthropic**, id `anthropic`. The page must say that calls go to `api.anthropic.com`. You paste the key yourself in **Key** (it shows as dots). Expected: a new card `anthropic` with the key masked, no Keychain dialog. Then clear the clipboard and stop `serve` with Ctrl-C:

   ```bash
   pbcopy < /dev/null
   ```

3. `"$AGENTIC" accounts list`. Expected: `anthropic` with dots and only the last four characters of the key, no dialog.
4. Call it once (cheapest model):

   ```bash
   "$AGENTIC" accounts test anthropic --model claude-haiku-5-5
   ```

   Expected: a short reply streams ("one", "two", "three") and the endpoint is named. If macOS asks about the `agentic-manager` item: login password, **Allow**.
5. (Optional, as R6) make sure a real log exists to scan: `"$AGENTIC" serve --project <one of your project folders> --no-browser` for a minute, then Ctrl-C.
6. The leak scan (steps in B2 below, which is DR-067's; run it once and use the same lines for both rows).
7. **Proposed: the 4.18 refusal check.** From a project folder of yours that has a workflow with one step on a cloud model (or after pointing a seat's model at `anthropic`):

   ```bash
   "$AGENTIC" run <workflow> --project <your project folder>
   ```

   Expected: the run is refused, with no Keychain dialog, in words that name the destination approval (before 4.18 the wording said epic 4 story 18; check what it says now). If the run is held for a destination approval, that is also the expected 4.18 behaviour; do not approve a cloud destination here unless you mean to send a real call (that is B4).
8. **Record:** paste into the register row's closing PR or `docs/owner-checks/` note only: step 4's outcome (did the reply stream, first words), the scan's summary lines, step 7's exact refusal sentence. Never the key.
9. **If it fails:** a Keychain dialog at step 2 or 3 (should not appear, the binary created the entry) means a bug: click **Deny**, record the text, stop. A scan finding means stop: do not merge or release; record the path, offset and form it printed (it prints no value) and treat the key as exposed (revoke it in the Anthropic console and make a new one). To undo: point any seat that names `anthropic` at another Account, then **Remove** on its card ("Accounts on the page" above).

### B2. DR-067: "2.1, Anthropic plan residuals" (deferred, target 4.13, must close: yes (assumed), open)

Row text: "No live Anthropic call and no add against the real login Keychain have run." Closed by DR-215's real add and call (the row says so: "the owner's real-key add and call is DR-215"). Procedure exists (2.5 plan R2 to R7); this is the register's confirm item, so do B1 steps 2 to 4 and this scan, then close both rows with the same record.

Key and cost: same as B1.

1. Do B1 steps 1 to 4 first (add, list, test).
2. The leak scan: the key travels only through the pipe from Apple's `security` tool to the scanner. macOS asks whether `security` may use the item: login password, **Allow**, never **Always Allow**. Replace the folder list with your own project folders:

   ```bash
   cd /Users/hiteshmamgain/Developer/agentic-manager && security find-generic-password -s agentic-manager -a anthropic -w | just leak-scan --needle-stdin "$HOME/Library/Application Support/agentic-manager" "$HOME/Library/Application Support/agentic-manager-projects" "$HOME/<your project folder>"
   ```

   Expected: a summary like `N files, X MB read; needle (from stdin): 0 findings; key shapes: 0 findings; masked fragments: 0 findings`, exit 0. (The last count is new since story 4.49: scans run before it did not look for masked key fragments, so run those again. It finds a key's start and end with a mask of three or more `*`, `.`, `#`, `•`, `·` or `●`, one `…`, or three or more of the same `x`, `X`, `-` or `_` between. It does not find a mask of two characters, one with spaces or brackets in it such as `sk-ab * * * yz` or `sk-ab[...]yz`, a start or an end alone, or a fragment straight after an escape other than `\n`, `\r`, `\t`, `\uXXXX`, `\xXX` and `%XX`; so 0 findings does not rule those out. Exit 1 = a finding, 2 = bad usage.)
3. Fallback with no Keychain dialog (key shapes only):

   ```bash
   cd /Users/hiteshmamgain/Developer/agentic-manager && just leak-scan --patterns-only "$HOME/Library/Application Support/agentic-manager" "$HOME/Library/Application Support/agentic-manager-projects" "$HOME/<your project folder>"
   ```

4. **Record:** the real add worked with no dialog, the test streamed, the scan's summary line (counts only). Put it in the DR-215/DR-067 closing note.
5. **If it fails:** as B1 step 9; a finding means do not release.

### B3. DR-233: "2.11, plan Tasks (OpenAI output-limit key)" (deferred, target 4.13, must close: yes, open)

Row text: the owner's real-key check of ticket 11: after story 5's redaction layer and leak scan, run `agentic accounts test` once against a real OpenAI Account with a `max_completion_tokens` model (for example `gpt-6.1-terra`), run `just leak-scan` over the logs, journal and config, and record the result. Also DR-083 ("2.3, OpenAI plan residuals": nothing ran against a live OpenAI server) points here. No written procedure exists beyond the row: **proposed** steps.

Key: your real OpenAI API key with a little credit. Cost: one `accounts test` of a few tokens on `gpt-6.1-terra`, well under one US cent. The model name needs your account to have access to it; if `gpt-6.1-terra` is refused, use another model of yours that takes `max_completion_tokens` and record which.

1. **(Proposed)** Open the Accounts page and add the Account ("Accounts on the page" above): provider **OpenAI**, id `openai`. If an OpenAI Account of yours is already there (DR-233 names `openai-main`), do not add another: use its id in place of `openai` in the steps below. The page must say that calls go to `api.openai.com`; paste the key in **Key** yourself. Expected: a new card with the key masked, no Keychain dialog. Clear the clipboard (`pbcopy < /dev/null`) and stop `serve` with Ctrl-C.
2. **(Proposed)** `"$AGENTIC" accounts list`. Expected: `openai` with dots and the last four characters.
3. **(Proposed)** One real call (`--model` is required for an OpenAI Account):

   ```bash
   "$AGENTIC" accounts test openai --model gpt-6.1-terra
   ```

   Expected: a short reply streams and the endpoint is named; no error about `max_tokens` being unsupported (that is what the story fixed: the adapter sends `max_completion_tokens` for marked models).
4. **(Proposed)** The scan, as B2 step 2 but with the account name `openai`:

   ```bash
   cd /Users/hiteshmamgain/Developer/agentic-manager && security find-generic-password -s agentic-manager -a openai -w | just leak-scan --needle-stdin "$HOME/Library/Application Support/agentic-manager" "$HOME/Library/Application Support/agentic-manager-projects" "$HOME/<your project folder>"
   ```

   Expected: `needle (from stdin): 0 findings; key shapes: 0 findings; masked fragments: 0 findings`. (If the Keychain account name differs, `security find-generic-password -s agentic-manager` alone, without `-w`, lists the entries' names; never print a value.)
5. **Record:** whether the reply streamed, the model used, whether a limit-parameter error appeared, and the scan's summary lines; into the DR-233 (and DR-083) closing note. Never the key.
6. **If it fails:** an error naming `max_tokens` or an unsupported parameter is the finding DR-233 exists to catch: record the exact error text (it contains no key) and stop; it goes to Sofia as a bug against 2.11's marked-model list ("the marked-model list is from docs, not a live call"). A scan finding: as B1 step 9. Undo: **Remove** on the Account's card ("Accounts on the page" above).

### B4. DR-203: "2.5, plan Deferred (hitl, Conflicts 5)" (deferred, target unassigned, must close: yes, open)

Row text: the owner's leak scan over their logs and journal has not met a real key in a run, because in 2.5 the real key is used only by `accounts test`, which writes no log or journal. The owner-approved plan says: repeat `just leak-scan` after the first real-key run (the run path sends a cloud key from 4.18); "Sofia names the owner step." No owner step has been written, so these steps are **proposed**. Prerequisite: 4.18 (merged as 4.18a to 4.18d) so a run can send a cloud key; do this after B1.

Key: the Anthropic Account from B1 (already in the Keychain; do not add it again). Cost: one real model call from a run; pick a one-step workflow with a tiny prompt and the cheapest model (`claude-haiku-5-5`); a few hundredths of a US cent to a cent. Real money is spent, so use a project whose budget cap is small.

1. **(Proposed)** Choose a small project of yours (not a fixture) with one workflow that has a single seat on `anthropic` and a short prompt. Check its validation first: `"$AGENTIC" validate <your project folder>`. Expected: valid.
2. **(Proposed)** Run it. Approve the destination and the real-call confirmations in the app's own prompts if it asks (that is the 4.18 behaviour; read each sentence before approving):

   ```bash
   "$AGENTIC" run <workflow> --project <your project folder>
   ```

   Expected: the run completes with a real reply, a journal and a log are written under `~/Library/Application Support/agentic-manager-projects/<project-id>/`. If a Keychain dialog appears: login password, **Allow**, never **Always Allow**.
3. **(Proposed)** Scan those files and your config for the key, as B2 step 2 (account `anthropic`), naming the project's runtime folder and the project folder itself:

   ```bash
   cd /Users/hiteshmamgain/Developer/agentic-manager && security find-generic-password -s agentic-manager -a anthropic -w | just leak-scan --needle-stdin "$HOME/Library/Application Support/agentic-manager" "$HOME/Library/Application Support/agentic-manager-projects" "$HOME/<your project folder>"
   ```

   Expected: `needle (from stdin): 0 findings; key shapes: 0 findings; masked fragments: 0 findings`, and the file count is now larger than in B2 (it includes the run's journal and log).
4. **Record:** the run's outcome (completed or the held/refused words), the scan's summary line, and that the log and journal existed. Into DR-203's closing note.
5. **If it fails:** a finding means stop and do not release: record the path and the form it printed (never a value), revoke the key, and report to Sofia as a security bug. A refusal at step 2 (held for confirmation, budget, destination) is not a failure; record the words and, if the run could not be started at all, the row stays open.
