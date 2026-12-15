# Owner answers, 15 December 2026

Question numbers are those of the overnight report (`owner-questions-2026-12-15.md`, PR 195).

The owner's words, verbatim:

> #195 answers: accept your recommendations on all 25, with these changes. DR-364 becomes must-close before the first external-effect tool ships. Part 2 of 4.10: approve its plan first. The Inbox rebuild uses one transaction, row counts checked, abort on mismatch, a survival test. Questions 22 and 23 go in part 2's verify lines as must-fix. Note the untestable half of the 4.6 check in the register. Merge in order on all-green: #191 → #193 → #194, then #195, then the old report PRs #150 and #180. Build folder (owner-approved hook change): each worktree gets its own target dir under ~/cargo-target/, deleted when its PR merges, still never the main checkout's dir. Keep the 40 GB auto-clean and 50 GB floor. Then continue epic 4 in ticket order. Short reports only.

Later: "Keep Auto-fix off on story and security PRs; you handle CI under the usual rules. Docs-only PRs may use it."

**Accepted as recommended:** 1–21 and 24–25 (all 25 questions, except where changed below).

**Changed:**

- **DR-364** (an approved call is not yet checked against the seat's allowed hosts, a time limit or a budget): must-close before the first external-effect tool ships (was: story 9.6).
- **18:** yes, do part 2 of story 4.10, but its plan is approved by the owner first. The `inbox_items` rebuild runs in ONE transaction, checks row counts before and after, aborts on any mismatch, and has a survival test (data present before is present after).
- **22 and 23:** accepted, and recorded as MUST-FIX lines in part 2's verify: (22, DR-367) the Proposal and its `propose_change` call are journaled together in one transaction; (23) Proposal summary and patch text reach the card as `UntrustedText`.

**Order:** merge on all-green #191, then #193, then #194; then #195; then the old report PRs #150 and #180. Then continue epic 4 in ticket order.

**Build folder (owner-approved hook change):** each worktree builds into its own target dir under `~/cargo-target/`, deleted when its PR merges; never the main checkout's dir. The 40 GB auto-clean and the 50 GB floor stay.

**Auto-fix:** off on story and security PRs; the manager handles CI under the usual rules. Docs-only PRs may use it.

## Story 4.10 split (REPLAN, Sofia)

Story 10 is now part 1 (PR 194: the Proposal entity, its class and Inbox item, Dismiss; no apply path), with its description and verify narrowed to that.

**Answers to the part 2 plan** (owner approved the plan as proposed: all eight recommendations):

- **Split:** part 2 is two stories, each its own PR. Story **4.33** ('4.33a', `after = [10]`) is the floor under apply: DR-367 journaling and `UntrustedText` as MUST-FIX, size bounds, the `inbox_items` and `proposals` rebuild in ONE transaction with row counts checked before and after, abort on mismatch and a survival test, and Human re-proposal with its class rule; no apply. Story **4.34** ('4.33b', `after = [33]`) is apply on the resolve route with the confirm token, the History entry bound to the Proposal's own change, Undo, 'Start my own edit from this' and the changed-since refusal with a re-propose offer.
- **Question 1:** single-file Proposals only in v0.1; a multi-file one is refused at apply with 'Start my own edit from this'.
- **Questions 2 to 7:** accepted as recommended (rebuild `proposals` too, Undo takes the token until 4.17, the predecessor item resolves `repropose`, no file-creating Proposals, size bounds at creation too, the split).
- **Question 8** (general schema checks for a run-less item): accepted, with the owner's addition: a test that the Rust reader refuses a run-less Proposal row (in 4.33's verify).
- **Dependencies:** the stories that apply a Proposal (4.17, 4.11, the sweep 4.12, and 6.8, 8.5 and 12.19 in other epics, whose dependencies the owner keeps) wait on 4.34, not 4.33. Stories 4.18 and 4.19 wait on it through 4.17 and 4.11.

## Pending

- Story 4.10 part 2: the plan is approved (as 4.33 and 4.34); the build follows in ticket order.
- Register edits wait for a separate docs commit by the manager: DR-364 (must-close before the first external-effect tool), DR-367 (journal the Proposal and its call together; now a must-fix verify line of 4.33), and a new row for the untestable half of the 4.6 open-time check (one half cannot fail on its own, so its test pins the value).
