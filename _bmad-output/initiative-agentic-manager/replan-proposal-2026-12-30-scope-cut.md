# Proposal: move dashboards, the Developer hat, dry-run and Ask a seat to v1.x

**Status: proposal of 2026-12-30, by Sofia. The owner decides. No story, ticket or register row has moved.** The initiative already allows all four to slip to v1.x (its Notes, "May slip to v1.x without blocking the dogfood").

**Recommendation:** move all four. None is needed for a safe v1.0. Dry-run is the only one whose loss is felt in cost: the first run of a new workflow is then a real one.

| | Stories that move | Other tickets touched | What stays in v1.0 |
|---|---|---|---|
| **Dashboards** (R45) | 8.8, 8.9 | 8.10 and 8.11 (lose their dashboard parts), 11.10 (config reference) | The Assistant and its answers, saved views in Tables, the `dashboards/` config files that are already built and checked |
| **Developer hat** (R51) | 10.5 | 10.6 (waits on it), 10.11 | Proposals, which the owner applies |
| **Dry-run** (R52) | 10.1, 10.3 | 10.2 (waits on 10.1), 10.11 | Estimates, caps, approvals, Stop everything |
| **Ask a seat** (R53) | 10.6 | 10.7 (waits on it), 10.11 | Seats asking each other with `ask_seat` (story 9.18), Inbox questions raised by runs |

## Safety and cost

**Dry-run**
- *Spending.* A dry-run is not free. It reserves and settles in the same ledger and under the same caps, and without a local model it uses the cheapest cloud model. Moving it changes nothing in the ledger or the caps.
- *What is lost.* The cheap rehearsal. The first run uses the seats' own models at their real price. The range estimate before the run, the caps with a reservation before each call, and Stop everything still protect it. To rehearse cheaply, the owner can set the seats to a local model first.
- *External effects.* In a dry-run such a call is only noted as "would have asked". In a real run it waits for a person's approval of the exact content. That stays, and v1 has no tools that send.
- *Stop and chains.* Stop everything acts on both kinds of run. A dry-run starts no other workflow; a real first run may, within the chain's depth and spend caps.
- *One risk goes away.* Dry-run rows go into the real tables with a flag. Without them, test data cannot be taken for real data. The estimator and `query_table` have nothing to leave out.

**Dashboards.** The read-only jail for the Assistant's queries (8.1, 8.2) stays. What goes is stored queries that run on open, and the warning when a pinned chart comes from untrusted content. Refreshing costs no model call; "Ask about this" would.

**Developer hat.** Safer without it: only the owner applies changes to tools, models and prompts. The two-step confirmation stays.

**Ask a seat.** Each question is a small paid run charged to the seat, so there is one way less to spend. The untrusted-content tests for `ask_seat` stay with 9.18. The trust gate's line on "Ask a seat questions" is then covered by `ask_seat` alone.

## What has to change if the owner says yes

- **Tickets:** 8.8, 8.9, 10.1, 10.3, 10.5 and 10.6 are dropped to v1.x, with their ids kept. 10.2 waits only on 8.6, and 10.7 on 10.4. The end-to-end stories 8.11 and 10.11 are cut down; 10.11 still proves that a learned note reaches the prompt, but the owner applies it.
- **Register:** DR-365 (no approval from a dry-run) must close before v1.0 and targets 10.1. It would block the release, so it needs the owner's word that it moves with dry-run. DR-299 and DR-361 stay, because their stories stay.
- **Architecture (Winston):** a note in AD-37 that v1.0 has only real runs. AD-34's part on dashboards moves too.
- **UX (Sally):** `key-tables-dashboards.html` §3, `key-workflow-run.html` §1 (dry-run control), `key-inbox.html` (the field at the foot of the list) and the Developer hat label in `key-assistant.html`, `key-team-sheet.html` and `key-models-doctor-history.html`. EXPERIENCE.md's rows for the four are marked v1.x. The "Dashboards" item leaves the sidebar, and ⌘6 with it.
- **Design QA (10.9)** then skips those parts.

## Effort saved (my estimate, not measured)

Six whole stories, and parts of three more (8.11, 10.9, 10.11). At a rough 800 to 1,500 lines of code a story, with at least as many lines of tests, that is about 5,000 to 9,000 lines of code, plus the reviews and CI runs. Epic 10 goes from 11 stories to 7.

**When it helps.** All six come after v0.2, so v0.2 and first testing in the browser do not come sooner. Dashboards shorten the way to the frozen dogfood build. The other three shorten the way to the Mac app (11.1 waits for the end of epic 10) and to v0.9-rc.

## The owner's choice

1. Move all four (recommended).
2. Move three and keep dry-run (10.1 and 10.3), if a cheap rehearsal matters before the first real runs.
3. Move nothing.
