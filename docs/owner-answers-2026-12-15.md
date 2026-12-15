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

Story 10 is now part 1 (PR 194: the Proposal entity, its class and Inbox item, Dismiss; no apply path), with its description and verify narrowed to that. New story **4.33** is part 2, right after 4.10 in the build order, `after = [10]`: the UI-class apply route with story 3's confirm token; apply through the config writer with History and Undo, refusing when a touched file changed and offering to re-propose; 'Start my own edit from this'; Human re-proposal (never a lower class than its predecessor; tainted-origin never re-proposed); and the `inbox_items` rebuild described above. Apply binds the History entry to the Proposal's own change made after it was created and requires the UI-session token; patches may target only files am-config owns, with bounded count and size.

Stories that apply a Proposal now also wait on 4.33: 4.17, 4.11, the sweep (4.12), and 6.8, 8.5 and 12.19 in other epics. Stories 4.18 and 4.19 wait on it through 4.17 and 4.11.

## Pending

- Story 4.10 part 2 (4.33): its plan awaits the owner's approval before any code.
- Register edits wait for a separate docs commit by the manager: DR-364 (must-close before the first external-effect tool), DR-367 (journal the Proposal and its call together; now a must-fix verify line of 4.33), and a new row for the untestable half of the 4.6 open-time check (one half cannot fail on its own, so its test pins the value).
