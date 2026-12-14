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

## Story 4.7's plan and the extract fixes (final)

Answers to the 4.7 plan's questions, verbatim:

- **Cloud models:** "drop-folder files sent to a cloud model need the same two-step confirmation as linked folders."
- **Archive folder:** "add drop-archive/ to the runtime layout, as an owner-approved AD change."
- **Default cleanup:** "Default after loading is move to drop-archive/, not delete; delete is an option the owner chooses."
- **Config change:** "Switching the cleanup setting to delete needs a typed confirmation, since it enables permanent deletion; other changes need none. Show every change."
- **Records:** "Keep all loaded records for now; register a retention setting." Registered as DR-352 (low, not must-close).
- **Split:** "Split approved: 4.7a then 4.7b, each its own PR." Ticket ids are integers, so 4.7a keeps id 4.7 (load core) and 4.7b is new entry 4.32 (consume and watch), right after 4.7 in the table. Both merge only after the DR-350/DR-351 PR.

Architecture amended (AD ids unchanged): AD-15 (switching a Source's `cleanup` to `delete` is widening, confirmed by typing the Source id; a step reading a drop-folder Source on a cloud model is the folder widening), AD-30, AD-32 (`drop-archive/<source-id>/`) and AD-39.

For the extract fixes (DR-351):

- A font with no character map: the text is kept and the extract marked "incomplete: text may be inaccurate (font has no character map)".
- A character replaced by "?": the extract is marked incomplete.


Drop-folder wording (final): "Sofia updates FR-19 and the initiative notes to \"move\"", and "keep the Source id as the typed word for delete-after-loading".

## PR 187 (story 4.32, final)

The owner's answers to the PR's questions 1–19, verbatim:

> #187: accept all recommendations, including (19) a verify-only check of the last fixes before merging. (17/18) Apply the -cloud name refusal to linked folders now, not in 4.17, with a test; 4.17 adds the check of what Ollama reports. Hook bypass: verify from git history yourself that the script edit was fully reverted and the redo went through the hook. Add to AGENTS.md: "If a hook blocks you, stop and report; never work around it by another route." Register the script-write route as a hook gap to close. Then merge #187 on all-green, and do the Account-check race as its own small PR.

Applied:

- Story 4.17's ticket: Source inputs are widening, its per-Source confirmation lifts the derived-content rule, and it checks what Ollama reports (`/api/show`). DR-359 is its to close.
- Register: DR-357 is a small PR of its own; DR-360 is the hook gap; DR-361 holds the accepted follow-ups.
- AGENTS.md: the hook rule.
- The verify-only check of findings 1, 2 and 6 passed.

Applying the name refusal to linked folders: no code path decides today whether a linked-folder file may go to a model off this Mac (the only user of `FolderAccess` outside am-tools is the spike's criterion 4). The owner's answer, verbatim:

> Record the -cloud refusal as a verify line on the stories that first send linked-folder files to a model; not on the spike tool.
>
> Then merge #187 on all-green once the reviewer-on-cloud-model test is in.

Recorded as a verify line (a `-cloud` / `:cloud` model on a local Account counts as off this Mac, with a test) on:

- 12.22, Folder access: it wires `read_file` and folder file parts into runs.
- 12.23, fan-out over a folder: it sends the folder's files to each branch seat.
- 4.17, the classifier: it decides the folder widening for a seat on a cloud model.

The reviewer-on-cloud-model test is in (commit b9cfacf).
