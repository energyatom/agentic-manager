# Owner answers, 14 December 2026

Question numbers are those of the overnight report (`owner-questions-2026-12-14.md`, PR 180).

**Accepted as recommended:** 1–3, 5, 7–9, 11–16, 18–25 and 29.

**Changed:**

- **4 and 6:** do not refuse on missing-character warnings. Truncation and resource warnings refuse, as built. Missing-character warnings keep the text and mark the extract "incomplete: some characters couldn't be decoded". Must land before 4.7 merges (DR-351).
- **10:** kill the child's process group before reaping it. Must-close before 4.7 merges (DR-350).
- **17:** accepted only if probe mode can be triggered solely by the parent's self-test, never by file content, and the sandbox still denies network. Checked on PR 174 before merging: the only product caller of the probe argument is the self-test, a file's content goes to the child over stdin, and the trust test refuses TCP and UDP.
- **26:** DR-208 stays in 4.27, must-close before v0.1.
- **27:** approved: the hook allows read-only `git status`, `log`, `diff`, `show`, `ls-remote` and `rev-parse` beside other commands, not `fetch`. One review round. **Not applied:** an agent may not loosen the hook that restricts it (DR-347).
- **28:** the assumed register entries as a table by category, with a recommendation each, to approve in batches: `register-assumed-2026-12-14.md`.

**Order:** merge 172, 173, 174, then 179, 177, 178; this docs PR; remove finished worktrees; build the fixes for 4 and 10; then 4.7.

## Raised while writing the tickets

- No story builds the "run parsers without isolation" override. Story 4.17 classifies it; nothing owns the switch.
- Story 11.16 does not mention placing `agentic-extract` in the app bundle, though 4.16 sends that there.
- AD-13 says a child is given no path to the app data dir, with no exception in that sentence for the self-test canary. The architecture was not edited.
- The AGENTS.md exception for that canary (question 19) is written but not committed: it needs the full commit gate, which needs 50 GB free. The wording to add, in the hostile-input children rule, after "a path to the app data dir": "(except AD-13's self-test canary)".
