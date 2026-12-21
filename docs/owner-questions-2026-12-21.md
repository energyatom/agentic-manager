# Owner questions, overnight run 2026-12-20 22:47 IST to 2026-12-21

Written by the manager session. State at 03:25 IST on main 423c298; nothing was running except CI on #236. Every number below was read from the PRs, the reviewers' reports or the register, not estimated.

## Merged during the run

| PR | What | Merge |
|---|---|---|
| #235 | gate: refuse GIT_TRACE2_PARENT_SID and the four extra GIT_* names (your hooks-off commit; I merged it on all-green) | b595659 |
| #238 | Story 4.45: `accounts change` moves a named Account, held until confirmed; closes DR-396 and DR-312 | 423c298 |

Earlier the same day (already reported): #224, #225, #229, #230, #231, #232, #233, #234.

## Open PRs, each with questions (all unmerged by your rule)

### #236, Story 4.43, a user-added keyless Ollama Account (head 3001615)
Built conservatively: `accounts add <id> --provider ollama --base-url http://127.0.0.1:<port>`, no key, no Keychain call. About 400 code lines, about 900 test lines. Round 1 (Opus) found no medium; four lows fixed; verify-only found one low (`//` after the port), fixed; main merged into it after #238 (conflict resolved, no behaviour change). Gate passed (4587 tests). CI was still running at 03:25.
Questions, each built the conservative way (my recommendation in brackets):
1. Remote or LAN Ollama endpoint: refused [keep refused until you decide on keyless remote Accounts].
2. `change` into or out of ollama: refused [keep for v0.1; remove and re-add].
3. `migrate` of an ollama entry: refused [keep].
4. `probe`: refused [add a register row for v0.1.x].
5. `local_windows` for a listed Ollama Account: not read; declared `ollama` model windows are shared across every listed Ollama Account [keep to local-ollama only].
6. Keyless-loopback exemption from the destination record: not extended [keep the record required].
7. Risk set to high, not the proposal's medium [accept high].
8. `/api/show` not wired for a user-added Ollama Account (`Unchecked` already reports every model off this Mac) [leave unwired].
DR-400 (the classifier never given the confirmed destinations) is NOT folded in: narrowing it is a permission decision [story 5.5].

### #237, Story 4.44, a per-request fence marker (head 6721273)
Every untrusted fence carries one fresh 16-hex marker per model request in its opening and closing tag; the neutraliser now also catches near-miss closing tags (hidden characters, combining marks, look-alike letters, encoded openers `%3C`, `\x3c`, `&#60;`). About 360 code lines, 540 test lines. Round 1 (Opus): no medium; lows fixed; verify-only: no medium, one test-only low fixed. All four checks green after one rerun (the first macOS run failed two `serve_job_control` tests, a timing flake unrelated to this change).
Questions:
1. DR-406 (BLOCKS MERGE): AD-27 does not record that the rendered fence carries a per-request value the journal does not hold. Recommendation: a documents-only AD-27 note (REPLAN to Sofia and the architect), then merge.
2. DR-407: the trusted headings (trusted-input, owner-note) are unchanged; fences only [keep].
3. DR-408: the window check under-counts by about 7 tokens per fenced part, inside its 25% margin; a text-fallback File part's two fences are now counted (window check only; reservation and D5 untouched) [accept; raising the overhead constant and re-pinning D5 can follow separately].
Cost note: the prompt-prefix cache now misses from the first fence on every turn.

## Spot-check of Sofia's table (#234), Sonnet, read-only
- 40 close-with-evidence rows: 37 CONFIRMED, 3 PARTIAL, 0 MISMATCH.
  - DR-300: `call_timeouts` is classified not-widening only by a doc comment; no widening test names it. Not widening by omission, but not a built, tested classification.
  - DR-312: classifier done; the words were not (fixed tonight by #238, now closed for real).
  - DR-379: L4 and L5 built with tests; L7 (writes outside the guard) in neither plan nor diff; the row calls them pre-open or by design: close with that noted.
- Counts match: 100 rows; a39 b2 c15 d4 e40; Must close yes 46, no 54; owner marks 59; register 402 rows (178 open); open and unassigned 58 (46 older plus the 12 new DR-394..DR-405); 42 merged-only; none missing, none extra. Your "47 unassigned" is 46 plus the 12.
- 8 non-close rows checked: all targets exist and none is built; weak fits: DR-052 and DR-058 to 5.19, DR-181 to 5.5.

## Refusals and flakes (exact text; none worked around)
- Builders, cargo without the worktree's `CARGO_TARGET_DIR`: "Blocked: 'cargo' would build … a linked worktree builds only with CARGO_TARGET_DIR=… (its own dir) …" (reran with the variable; three builders).
- Builder, git config in a worktree-add command: "Blocked: this command sets git config core.hooksPath, which makes git run a program or read other config, so the hook cannot tell whether it commits. Command refused." (reran the worktree add alone).
- Readers using `sed` ranges or `pgrep` with git and commit words: "Blocked: the hook cannot tell whether this command makes a git commit: it runs the script /Q1\|Question\|question/,$p, which the hook cannot find. Run git commit yourself, in plain form and alone, and run a script only when it is the main checkout's committed copy or names no git commit. Command refused." and the same for `pgrep given words or input that name git and commit`.
- Edit hook, src edit before the plan: "Blocked: story 4.44 has no open plan in tickets/epic-triggers-budgets-safety-floor/tickets; write and approve the plan, then log the red run, before any src/ edit." (4.44 and 4.45; the builders wrote the plan first; also used to reopen a plan for a conflict resolution).
- Pre-commit: "pre-commit: 'just check' is red; commit refused. Fix it and commit again." (4.44: the seam guard flagged `am_domain::CheckedWindow::no_window_checked` named in `crates/am-engine/src/count.rs:112`; the test moved to `tests/count.rs`. 4.45: cargo fmt in a new test. 4.45 once: the flaky hook test `test_ref_gate.py test_r2_4_a_stamped_commit_keeps_mains_gate_and_its_justfile_recipes`, `OSError: [Errno 66] Directory not empty: 'objects'` in tearDown; the same plain commit passed unchanged.)
- CI flake: #237 macOS, `serve_job_control::after_ctrl_z_and_bg_serve_keeps_answering_and_issues_no_code_until_fg` (line 739) and `in_the_background_no_route_signal_typed_line_or_file_issues_a_pairing_code` (line 758); one rerun passed. Worth a look when you can: the same job-control tests came with 4.14.
- Earlier today (already reported): after three hook refusals, Sofia's table agent wrote a read-only script to the scratchpad and ran it by its literal path. That is the write-then-run route the rules forbid; no repo file was changed that way.

## How files were changed tonight (mine and the builders')
Builders: Edit and Write only for file contents (plus `cargo fmt --all` in write mode three times, in 4.43, 4.43 and 4.45 builders, fmt output only); `python3 -I .claude/hooks/plan_gate.py finish` for plans; `git add`, plain `git -C <worktree> commit -F`, `git push`, `gh pr create` and `gh pr edit`; `git merge --no-commit origin/main` for conflict resolutions; `git worktree add` (one per builder).
Me: Write for the notes file (`/private/tmp/claude-501/s/701696659717/scratchpad/overnight-1221-notes.md`) and this document; `gh pr merge` for #235 and #238; `gh run rerun --failed` for #237; `git fetch` and `git merge --ff-only` in the main checkout; `git worktree add` and `git worktree remove`; `rm -rf` of merged worktrees' build dirs (`s445`) and locks. One read-only `sed` of a CI log (output only).

## Disk
451 GiB free at 03:25 (floor 50 GiB). Build dirs now under `~/cargo-target`: s443, s444 (the open PRs' worktrees; removed when they merge), refenv (your #207 worktree; not mine, leave or remove after you are done), plus empty lock files. Nothing over 40 GB.

## Your remaining v0.1 to-dos
- **A2:** the #220 Q5 justfile line (`fixtures/projects/import-outside/` after `fixtures/projects/drop-folder/` in the `validate` loop; exact commands in `docs/owner-packet-2026-12-20.md`, part A).
- **Part B:** the real-key checks DR-215, DR-067, DR-233, DR-203 (`docs/owner-packet-2026-12-20.md`, part B; DR-233 and DR-203 steps are "proposed").
- **Table approval:** `docs/register-assignments-2026-12-20.md`: "approve all" or per-row overrides. Before you approve: the three PARTIAL rows above (DR-300, DR-379; DR-312 is now really closed), the three weak target fits (DR-052, DR-058, DR-181), new stories 4.43 (built, #236) and 4.44 (built, #237), and each `(assumed)` mark removed on approval.
- **The two PRs above:** your answers to #236's eight questions, #237's DR-406 (AD-27 note) and the other two, then merge.
- **Spike Keychain entry**, `just golden-local` (never run by me), 4.13 (the v0.1 gate), and DR-395, DR-396 (done), DR-400 keep-or-lift calls from the Validate pass (DR-395 and DR-400 remain yours; DR-405 changes AD-33 only if you name new trust-test families).
