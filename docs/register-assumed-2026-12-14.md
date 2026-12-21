# "(assumed)" register rows for approval, 2026-12-14

## Approved by the owner 2026-12-16 (applied 2026-12-21)

The owner approved all 8 batches below on 2026-12-16 ("approve all"), and confirmed it on 2026-12-21. Every recommendation was applied to `docs/deferred-register.md` and every `(assumed)` mark on a register row was removed (79 rows unmarked; the three mentions that remain in that file's own header text describe the mark and are not rows).

- Value changes made in this pass: DR-075 must-close yes to no; DR-083 no to yes; DR-312 no to yes.
- Value changes already in the register before this pass (the owner-approved register table of 2026-12-21, which also placed the targets): DR-081, DR-091, DR-129, DR-168, DR-039, DR-052, DR-151. Those rows carried no mark any more.
- DR-395: kept as it stands; the stricter rule stays and story 5.14 fixes its words.
- DR-400: Target 5.5 (the classifier gets the confirmed destinations) and 5.14 (the comment fix); the row and the register agree.
- DR-405: the owner decision of 2026-12-21 is to rename the test files, not to add an AD-33 note. The row now says so (story 5.14 renames the files; AD-33 is not changed, so nothing is owed to the architect).
- Every other row: confirmed as it stood, mark removed, text unchanged.

The batch tables below are kept as they were approved.

102 rows; 10 changes recommended (listed first in each batch). "Current" is the must-close mark and status in `docs/deferred-register.md`.

To approve, say "approve batch 3" (or "approve all"), naming any exceptions: "approve batch 3 except DR-075". Approving applies the recommendation and removes the "(assumed)" mark.

Note: confirming alone does not clear the v0.1 gate. These rows would stay open, must-close yes, with no target story, so they still block it: DR-017, DR-058, DR-135, DR-146, DR-183. Each needs your decision or a story.

| Batch | Category | Rows | Changes |
|---|---|---|---|
| 1 | Money and budgets | 8 | 0 |
| 2 | Secrets, accounts and network | 14 | 4 |
| 3 | Trust, taint and permissions | 12 | 2 |
| 4 | Files, config and storage | 7 | 2 |
| 5 | Providers and local models | 10 | 1 |
| 6 | Engine, runs and scheduling | 26 | 1 |
| 7 | CLI, UI wording and samples | 13 | 0 |
| 8 | Tests, build and docs | 12 | 0 |

## Batch 1: Money and budgets

| DR id | What it is | Current | Recommendation | Why |
|---|---|---|---|---|
| DR-014 | Sample omitted the company-wide weekly spending cap. | yes, closed | confirm | Closed by story 4.2. |
| DR-017 | Default role budgets may be generous for a USD company. | yes, open | confirm | Money; needs your decision. |
| DR-134 | Raising loop or step limits is not treated as widening. | yes, open | confirm | Uncontrolled spend without confirmation. |
| DR-135 | Loop cap defaults and ceilings are still placeholders. | yes, open | confirm | Caps control spend. |
| DR-180 | Attached files are cost-estimated by bytes, not type. | yes, open | confirm | Reservation could be wrong. |
| DR-182 | The ledger could not record Assistant spend. | yes, closed | confirm | Closed by story 4.2. |
| DR-183 | One price per model under-states long Haiku prompts. | yes, open | confirm | Under-states real money. |
| DR-256 | Parallel branches could together pass a shared cap. | yes, closed | confirm | Closed by story 4.2. |

## Batch 2: Secrets, accounts and network

| DR id | What it is | Current | Recommendation | Why |
|---|---|---|---|---|
| DR-075 | Some rare IPv6 translation addresses cannot be checked. | yes, open | **change to no** | Cannot be fixed; accept the limit. |
| DR-081 | A Keychain entry replaced mid-prompt goes unnoticed. | yes, open | **change to no** | Needs a same-user race; no leak path. |
| DR-091 | Tiny window between the final account check and sending. | yes, open | **change to no** | Needs same-user microsecond race. |
| DR-312 | Changing an endpoint's path is reported as "same endpoint". | no, open | **change to yes** | Misleads about where data is sent. |
| DR-022 | Pre-migration database backups are not encrypted. | yes, open | confirm | Data could be read from disk. |
| DR-025 | Audit text had no secret-scanning layer. | yes, closed | confirm | Closed by story 2.5. |
| DR-076 | The fixed-host scan misses hosts written inside sentences. | yes, open | confirm | Weakens an egress guard. |
| DR-077 | MCP calls have no time limit of their own. | yes, open | confirm | MCP calls not built yet. |
| DR-078 | Extra network checks for tainted steps are not built. | yes, open | confirm | Data could be carried out. |
| DR-079 | Accounts without keys were not supported. | no, closed | confirm | Closed by story 2.10. |
| DR-085 | History notes are matched by timestamp, not by id. | no, open | confirm | Only direct database edits exploit it. |
| DR-086 | A key-use check blocked the async worker. | yes, closed | confirm | Closed by story 2.6. |
| DR-092 | Runs did not pin the Accounts file. | yes, closed | confirm | Closed by story 2.6. |
| DR-213 | Allowed internal code could probe the redaction layer. | no, open | confirm | Needs our own reviewed code. |

## Batch 3: Trust, taint and permissions

| DR id | What it is | Current | Recommendation | Why |
|---|---|---|---|---|
| DR-129 | Trusted input accepts a taint value without journal proof. | yes, open | **change to no** | Call-site check already guards all five callers. |
| DR-168 | The pairing-code refusal test sits outside the trust folder. | yes, open | **change to no** | Test still runs on every check. |
| DR-053 | Config migrations are not checked for widening permissions. | yes, open | confirm | Could widen permissions. |
| DR-057 | Folder tools must re-check config files and hard links. | yes, open | confirm | Folder access safety. |
| DR-058 | Server loads skip the recent-projects folder refusal. | yes, open | confirm | Permissions; assign a story. |
| DR-095 | Account rename through the config writer is unguarded. | yes, open | confirm | Could redirect where data goes. |
| DR-127 | A second step-start path skipped inputs and taint. | yes, closed | confirm | Closed by story 3.18. |
| DR-128 | Untrusted-content fence has no random marker. | yes, open | confirm | Prompt injection defence. |
| DR-157 | Trust level of skill-file reads is undecided. | yes, open | confirm | Trust boundary. |
| DR-177 | Moving a document to another team shares its history. | yes, open | confirm | Permissions widen silently. |
| DR-299 | Stored provider error text must stay untrusted when read. | yes, open | confirm | Injection risk for later readers. |
| DR-315 | The inbox shows other text than approval makes current. | yes, open | confirm | You could approve unseen content. |

## Batch 4: Files, config and storage

| DR id | What it is | Current | Recommendation | Why |
|---|---|---|---|---|
| DR-039 | The server does not watch or show outside config edits. | yes, open | **change to no** | UI feature for epic 5; no banner yet. |
| DR-052 | No screen or command accepts a config version upgrade. | yes, open | **change to no** | Nothing lost; no old projects exist. |
| DR-033 | Cloud-only old files are downloaded on a plain read. | no, open | confirm | Minor; belongs to folder story. |
| DR-034 | Deleted-file detection was tested on one Mac only. | no, open | confirm | No known failure. |
| DR-036 | Several project setup, move and backup features are deferred. | yes, open | confirm | Includes daily backups; data safety. |
| DR-094 | A fresh user store could be read as foreign. | yes, closed | confirm | Closed by story 3.12. |
| DR-146 | Narrow terminals can wrap model text into app lines. | yes, open | confirm | Could mislead at an approval. |

## Batch 5: Providers and local models

| DR id | What it is | Current | Recommendation | Why |
|---|---|---|---|---|
| DR-083 | No call has run against a real OpenAI server. | no, open | **change to yes** | Same as DR-067 and DR-233. |
| DR-067 | No real Anthropic call or real Keychain add has run. | yes, open | confirm | Real money and key path unproven. |
| DR-080 | Newer OpenAI models need a different output-limit field. | no, closed | confirm | Closed by story 2.11. |
| DR-107 | No model provider was wired into the program. | yes, closed | confirm | Closed by story 2.6. |
| DR-110 | Provider errors stored no failure item. | yes, closed | confirm | Closed by story 3.8. |
| DR-131 | Raw provider error text reached the terminal. | yes, closed | confirm | Closed by story 3.8. |
| DR-295 | No recommended minimum local model per role. | yes, open | confirm | Small models fail reviews. |
| DR-296 | Gemma 4 tool calls can fail on Ollama. | no, open | confirm | Fault is in Ollama. |
| DR-298 | A long run-log line can lose its fallback ending. | no, open | confirm | Step reason keeps the full text. |
| DR-302 | Three small gaps in call time-limit settings. | no, open | confirm | Minor; no loss or leak. |

## Batch 6: Engine, runs and scheduling

| DR id | What it is | Current | Recommendation | Why |
|---|---|---|---|---|
| DR-151 | Plan-input text has no size limit. | yes, open | **change to no** | Spend caps count bytes, so bounded. |
| DR-001 | Fan-out rows clashed with the step-attempt uniqueness rule. | yes, closed | confirm | Closed by story 3.14. |
| DR-002 | A resumed fan-in could not record its seat. | yes, closed | confirm | Closed by story 3.14. |
| DR-003 | A looped-back step creates a new attempt row. | no, closed | confirm | Closed; reading kept. |
| DR-013 | Some workflow step keys are accepted without checks. | yes, open | confirm | Unchecked config can surprise. |
| DR-023 | Commands that changed nothing were audited as successful. | yes, closed | confirm | Closed by story 3.18. |
| DR-108 | A killed run stayed marked as running. | yes, closed | confirm | Closed by story 3.9. |
| DR-109 | A store error left money reserved on an unfinished call. | yes, closed | confirm | Closed by story 3.7. |
| DR-111 | Workflow event triggers did not fire. | yes, closed | confirm | Closed by story 4.15. |
| DR-115 | Event numbering restarts at each launch. | no, open | confirm | Cosmetic until the UI. |
| DR-116 | Run lists have no paging. | no, open | confirm | Performance only. |
| DR-123 | Events come from a once-a-second watcher. | no, open | confirm | Delay only. |
| DR-125 | The database was reopened on every turn. | no, closed | confirm | Closed by story 3.9. |
| DR-126 | Loop limits were checked outside the write. | yes, closed | confirm | Closed by stories 3.14 and 3.16. |
| DR-136 | Unclear whether downtime counts against a time limit. | no, closed | confirm | Closed by story 3.9. |
| DR-147 | Approved runs could wait until resumed. | yes, closed | confirm | Closed by story 3.9. |
| DR-154 | Duplicate input labels show a raw error. | no, open | confirm | Wording only. |
| DR-156 | Goal, guidance and memory never reach prompts yet. | yes, open | confirm | Promised feature missing. |
| DR-158 | Skill reference names lack a single file list. | yes, open | confirm | Needed before skill files are read. |
| DR-159 | Resuming a half-built prompt was unhandled. | yes, closed | confirm | Closed by story 3.9. |
| DR-160 | Later-turn prompts are not recorded in full. | no, open | confirm | Tool calls are still kept. |
| DR-163 | Parallel attempts could not be told apart. | no, closed | confirm | Closed by story 3.14. |
| DR-252 | Fan-in deadlines waited for someone to resume the run. | yes, closed | confirm | Closed by the scheduler loop. |
| DR-253 | A parallel join gets only one retry. | no, open | confirm | Accepted by you. |
| DR-254 | Fan-out over a folder is not built. | yes, open | confirm | Planned feature; refused in words. |
| DR-255 | An oversized parallel branch fails instead of asking. | no, open | confirm | You accepted it as built. |

## Batch 7: CLI, UI wording and samples

| DR id | What it is | Current | Recommendation | Why |
|---|---|---|---|---|
| DR-015 | The sample ships no example rows or drop files. | no, open | confirm | Sample content only. |
| DR-018 | The sample lacks an open-items view filter. | no, open | confirm | Cosmetic. |
| DR-019 | The sample lacks one spreadsheet refusal route. | no, open | confirm | Sample content only. |
| DR-020 | The sample lacks a CEO goal and guidance note. | no, open | confirm | Sample content only. |
| DR-137 | The sample's owner approval step was not a gate. | yes, closed | confirm | Closed by story 3.13. |
| DR-138 | Two Inbox item kinds are not added. | yes, open | confirm | Promised inbox behaviour. |
| DR-169 | Background serve still prints its startup code once. | no, open | confirm | Recorded reading; harmless. |
| DR-291 | A sample step named a document it never received. | no, closed | confirm | Closed by story 4.22. |
| DR-297 | Status-change reasons cannot be recorded in tables yet. | no, open | confirm | You deferred it. |
| DR-307 | Two small wording gaps after a dropped escalation. | no, closed | confirm | Closed in PR 132. |
| DR-308 | Models wrote their own "APPROVED" lines into documents. | no, closed | confirm | Closed in the 2.8 sweep. |
| DR-310 | Review repair text pointed "below" at earlier content. | no, closed | confirm | Closed by story 4.30. |
| DR-311 | Network error words may name your configured host. | no, open | confirm | Your own host, shown to you. |

## Batch 8: Tests, build and docs

| DR id | What it is | Current | Recommendation | Why |
|---|---|---|---|---|
| DR-010 | Three dependency audit warnings are allowed. | yes, open | confirm | Review before release. |
| DR-035 | One test was flaky under load. | no, closed | confirm | Closed by story 3.12. |
| DR-112 | No CI job enforced test coverage. | yes, closed | confirm | Closed by story 3.13. |
| DR-124 | Tests could not tell journal counts from memory counts. | yes, closed | confirm | Closed by story 3.9. |
| DR-130 | Static code scans could miss reachable files. | yes, closed | confirm | Closed by story 3.12. |
| DR-139 | Only read tools are allowed on the engine path. | no, open | confirm | Fails closed. |
| DR-170 | Weekly smoke test would add Keychain entries. | no, open | confirm | Handled; only a label remains. |
| DR-173 | Golden runs will start creating a backup key. | yes, open | confirm | Release claims must stay true. |
| DR-304 | Four small gaps in the review prompt check. | no, closed | confirm | Closed by story 4.28. |
| DR-313 | A fallback failure message had no test. | no, closed | confirm | Closed by story 4.28. |
| DR-314 | Small models may misread the "APPROVED" wording. | no, closed | confirm | Closed after your local run. |
| DR-316 | The design document trailed the code in four places. | no, closed | confirm | Closed by PR 135. |
