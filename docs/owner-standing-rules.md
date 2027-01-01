# Owner standing rules

## Decide yourself (record the choice and reason in the plan; don't ask)
- Field names, test structure, internal crate/module layout, error and fix wording.
- Small scope trims inside a story, and ranges/limits that stay within the architecture.
- Picking the recommended option when it is a pure engineering call.
- Test timing limits and flaky-test fixes, with the cause recorded.
- Merging a story whose CI is green on BOTH jobs, after review findings are triaged.
- Tightening an xtask check (check-deps, register, seam-guard and similar): adding a rule or narrowing an allowance, with a failing-first test and a note in the PR (owner, 2026-12-29).

## Always stop and ask the owner
- Money: spending, budgets, caps, anything touching the ledger.
- User data: anything that deletes, moves or overwrites user files or project data.
- Licences, and any new dependency not in the Stack.
- Security: egress, permissions, grants, sandbox, secrets, any widening.
- Changing an AD, a ticket's intent or a frozen plan.
- Anything irreversible, or anything that publishes (repo visibility, releases).
- Merging when CI is not green on both jobs.
- A tests-first breach (no logged red run before src/ changes).
- Loosening or removing an xtask check (owner, 2026-12-29).
- Any change to the hook files, tightening included: `.claude/hooks/`, `.githooks/`, `ref_gate.py` and the `justfile`'s gate recipes. They stay the owner's in every case (owner, 2026-12-29).

## Always (unchanged)
- Plan size estimates report code lines and test lines separately. The overrun stop is about 4,000 lines of code (owner, 2026-11-24): a story whose code estimate or actual code nears or passes that stops and is reported, never split without the owner.
- Tests first: the red run (command + failing output) is logged before any src/ change.
- Builders follow the workflow as written and try `/verify` before the commit; when it is refused, the PR notes that (owner, 2027-01-01, relayed by the manager). They skip it, and note that in the PR, when it asks for trust in the repo's commands, which only the owner gives, or when it would run cargo in the main checkout (manager, 2027-01-02).
- One story = one squash commit. Planning documents are never edited to fit the code.
- Any commit that touches an xtask check, a security panel or a confirmation flow gets a verify-only review pass, however small the commit (owner, 2026-12-29).
- A verify-only pass on a change of a CI workflow or of security goes to a separate reviewer, not to the agent that merges (owner, 2026-12-30).
- Until v0.2 ships, only security, data-loss, money and blocking review findings become stories. Every other review finding is registered as a low in `docs/deferred-register.md` (Target `unassigned` or the epic's batch row), for one batch review after v0.2. Rows registered before this rule stay as they are (owner, 2026-12-30).
- Every morning report shows the count of these postponed lows, from the tally in `docs/deferred-register.md`, which Sofia keeps. When it passes 40, it goes to the owner early (owner, 2026-12-30).
- Owner-level deviations are asked, never decided silently. Exceptions so far: 1.1, 1.13.
