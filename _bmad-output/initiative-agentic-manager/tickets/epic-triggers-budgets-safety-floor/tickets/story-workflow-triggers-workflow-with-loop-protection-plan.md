---
title: 'Workflow triggers workflow, with loop protection'
type: feature
ticket: '15'
created: '2026-12-13'
status: built
baseline_revision: '412ae29f6b9c6ca4ebf2c1f3975758b4c6214898'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: 407972c4bfef093dbac1298d38101f1889f9e42cf10ebba77f9f3e8cc968203d
---

<intent-contract>

## Intent

**Problem:** A workflow's `event:` trigger (`document_updated:<id>`, `step_completed:<workflow>/<step>`, `workflow_completed:<id>`, `only_if: succeeded|any`) is parsed by am-config but nothing fires it; there is no chain context, no runtime loop guard, no chain budget, and validate's cycle check covers workflow hand-offs only (DR-013, DR-111, DR-257, DR-260).

**Approach:** Ticket 4.15 (epic 4 `tickets.toml` entry `id = 15`; its `description` and `verify` are the spec), AD-9 (chain scope), AD-10, AD-18, AD-19, AD-20, AD-44. Stacked on story 4.5 (branch `story/4-5`, migration 0038).

1. **Events are decided by the writer, in the transaction that commits them.** The writer's one executor (`am-store` `execute`) reads the command's own audit entries after it ran (`chains::on_commit`): a run reaching `succeeded`, `failed` or `cancelled` with a started step (`workflow_completed`), a non-branch step attempt reaching a terminal state (`step_completed`), a document version that becomes current (`document.versioned` not held for review, or a held one approved) (`document_updated`). For each `event:` trigger whose `on` matches, in the same transaction: not `active` or Stop everything holds → dropped (audited `trigger.event_dropped`); `only_if: succeeded` and the outcome is not `succeeded` → no match; the target already in the source's chain, or depth past `max_chain_depth` → refused with one Failure Inbox item per chain (on the source run's latest started step run) and one `trigger.refused` audit entry naming the chain; the target workflow already has a queued triggered run → coalesced (audited, the queued run's chain taint raised); else a run `queued` with origin `triggered`, its `trigger_chains` row and a `fires` row naming its trigger. The loop's existing queued-run phase starts it through the run driver (AD-19: it waits behind an active run). No outbox and no cursor: an event cannot be lost between commit and decision, and none is decided twice. (Design changed during the build from an outbox read by a loop phase; the writer hook is smaller and leaves no window.)
2. **Runs a run starts keep their chain.** Every route by which one run makes another start goes through a writer command that reads the starting run's chain: an event trigger (`chains::fire`) and a hand-off delivery (`handoff::deliver` → `chains::handoff_check`, `handoff_join`). A scheduled, catch-up or person-started run is not started by a run, so it is a chain root. A coalesced event adds nothing to a chain (the queued run keeps its own row, its taint raised). A resumed, retried, looped-back or fanned-out run keeps its run id and so its chain row. Rows in `trigger_chains` are never deleted and never change except their taint, which only rises (database triggers), so no command can reset a chain to depth 1.
3. **Chain context** (`trigger_chains`, one row per run in a chain): `chain_id`, `depth`, the ordered workflow ids, the parent run, the chain's taint and its depth limit. A root gets its row (depth 1, fresh chain id) when its first triggered or hand-off child is queued. A run started by a hand-off joins its sending run's chain the same way (depth + 1); a hand-off into a workflow already in the chain is refused (cycle, so A→B→A is stopped whichever mix of triggers and hand-offs makes it) and, within a chain a trigger started (which records the company's `max_chain_depth` in force), one past that depth is refused like a trigger.
4. **Chain budget** (AD-9): `max_chain_spend` in `company.yaml` (company-currency units; default the lowest workflow `scheduled_per_run` × `max_chain_depth`, none when no workflow sets one). Every call of a run at depth ≥ 2 also reserves against the chain scope (`CapScope::Chain`, key the chain id) in the same writer check as AD-9's scopes; a breach raises one Budget ask naming the chain's workflows and pauses the chain workflows' triggers (budget).
5. **Taint never clears across a trigger** (AD-10): an event carries its source's taint; a triggered run's chain taint is the highest of its parent's and the event's; every step attempt of a run whose chain is tainted starts tainted.
6. **Stop everything** (AD-20): its existing pause covers event triggers (same `triggers` table, `paused:stop`); while it holds, every pending event is dropped (audited `trigger.event_dropped`, reason `stopped`), never queued, never fired after the release (owner, 2026-12-13, PR 152 item 4). Every pause of a trigger (stop, budget, owner, invalid-config) and its removal also cancel its still-queued triggered runs (as 4.5 does for catch-up runs).
7. **Cross-department triggers are privilege-widening** (AD-15, "story 3's confirm token"): no config-edit path or classifier exists before story 4.17, so the widening decision is the trigger's resume. Every new event trigger starts `paused:owner` (owner answer 1 of 4.1); one whose source is in another team than its workflow is marked `cross_team` and only `ResumeEventTrigger { confirmed: true }` resumes it; the API's resume route sends that only after story 4.3's confirm token (issued on the session's live WebSocket, single use, 2 minutes); `agentic schedules resume` and an unconfirmed resume are refused naming the app.
8. **Validate** (`am-config` `hand_offs::check`): event-trigger edges join the hand-off graph (source workflow → triggered workflow; a `document_updated` source is every workflow with a step declaring that document); every cycle is an error at the edge that closes it, naming each edge's file and line, with a fix. A cycle of hand-offs alone keeps story 3.15's words.
9. **Words**: `agentic schedules list` (and the API's schedule list) read an event trigger back in words, e.g. `When workflow "Weekly update of Table T1" (<id>) completes successfully · from another department`.

## Boundaries & Constraints

**Always:** tests first from the ticket's verify, red run logged before any `src/` change; FakeClock and FakeLlm only, no network, no key; ids of the sample read from `fixtures/` (AD-23); only a Human resumes a trigger; the writer decides every start (no read-then-write race); taint only rises.

**Conservative choices (owner questions in the PR body):**
- (Q1) A new event trigger starts `paused:owner`, as a schedule does; a changed `on` or `only_if` pauses it again (`paused:owner`).
- (Q2) A cross-department trigger is resumed only from the app with the confirm token; the CLI resume refuses it.
- (Q3) An event committed while no `agentic serve` runs (a CLI run) queues its triggered run like any other; it starts at serve's next tick, as a delivered hand-off's run does. Stop everything drops events, so nothing queued while it holds.
- (Q4) `max_chain_spend`'s default when unset: the lowest `scheduled_per_run` of any workflow × `max_chain_depth`; none when no workflow sets a scheduled cap. A chain cap is never raised once (refused in words naming `max_chain_spend`); the chain stays stopped until the file's cap changes. No 80 % alert for the chain scope (the alerts table's scope list has no `chain`). Migration 0039 rebuilds `budget_breaches` to admit the `chain` scope (as 0035 did for its scopes).
- (Q5) A triggered run whose chain is tainted runs every step tainted.
- (Q6) Hand-off depth is enforced only inside a chain a trigger started (the depth limit it recorded); a hand-off-only chain stays bounded by story 3.15's cycle refusal.
- (Q7) Every pause or removal of a trigger cancels its queued triggered runs.
- (Q8) Every hand-off counts in the chain (same-department ones too), since A→B→A may mix hand-offs and triggers.
- (Q9) A scheduled or person-started run starts a fresh chain, so a scheduled A re-triggers B on each schedule; only runs a run started share a chain.
- (Q10) A change of `max_chain_spend` or `max_chain_depth` is not classified as widening until story 4.17's classifier; a raised depth does pause the event triggers it reaches (`paused:owner`).

**Never:** no AD, ticket, PRD, initiative or UX edit; no new dependency or version change; no story 4.17 classifier; no resume of a run or a trigger by the engine; no taint lowered; no department vocabulary in `crates/`.

## I/O & Edge-Case Matrix

| Scenario | Expected |
|---|---|
| F2 → D1 → F1 (sample's triggers) | D1 and F1 origin `triggered`; one chain id; depths 1, 2, 3; workflows in order |
| validate on the loop fixture | exit 1; an error naming the cycle with each file:line and a fix |
| hop back into a workflow in the chain | no run; one Failure item naming the chain; one `trigger.refused` |
| depth 4 with max 3 | same |
| three document updates while the target runs | exactly one queued triggered run; two `trigger.coalesced` |
| `agentic stop`, then events | none starts or queues anything; dropped (audited); after release still nothing until a person resumes the trigger |
| manual run's event while Stop holds | nothing queued; dropped; nothing fires after the release |
| cross-department trigger resumed without the token | refused, nothing written; with the token: active |
| chain budget 1.5 × one run | third run's first reservation refused; one Budget ask naming the chain; settled chain spend ≤ cap |
| `only_if: succeeded`, failed run | nothing; `any` fires |
| tainted source | triggered run's attempts tainted |
| `agentic schedules list` | event triggers in words |

## Code Map

- `crates/am-store/migrations/0039_event_triggers.sql`; `src/{lib.rs,schedule.rs,chains.rs (new),budget.rs,handoff.rs,migrations.rs}`
- `crates/am-config/src/{entities.rs,kinds.rs,refs.rs,hand_offs.rs}` (`max_chain_spend`, event lines, the cycle graph)
- `crates/am-engine/src/{scheduler.rs,run.rs}` (sync, words, resume; a run's inputs take its chain's taint)
- `crates/am-app/src/{schedules.rs,prices.rs,cli.rs,gate.rs}` (event specs, cross-team, chain cap, list, resume refusal, chain cap words)
- `crates/am-server/src/runs.rs`, `crates/am-api/src/lib.rs` (confirmed resume)
- Tests: `crates/am-e2e/tests/engine/trigger_chain_*.rs`, `fixtures/overlays/sample-loop/`, `fixtures/templates/sample.json`

</intent-contract>

## Implementation Notes

### Tests written first

- `crates/am-e2e/tests/engine/support/trigger.rs` — the rig and the pinned API.
- `trigger_chain_flows.rs` — F2 → D1 → F1 on the sample's own config (origin, chain, depths 1–3, words, `agentic schedules list`); `only_if`; taint across a trigger.
- `trigger_chain_refusals.rs` — hop back, depth 4 with max 3, three document updates coalesce, Stop (dropped, not fired after release, only a person's resume), cross-team resume refused without confirmation.
- `trigger_chain_budget.rs` — chain cap 1.5 × one run: third run's first reservation refused, one Budget ask naming the chain, settled ≤ cap.
- `trigger_chain_handoff.rs` — hand-off runs join the chain; a hand-off past a trigger chain's depth is refused (Q6); owner requirement 2026-12-13: A→B by event then back to A by hand-off refused, and A→B by hand-off then back to A by event refused with the chain rows not deletable or resettable to depth 1 (writable connection).
- `trigger_chain_validate.rs` — the sample plus the overlay `fixtures/overlays/sample-loop/` (the verify's "fixtures/company-a-loop": an overlay of one file on a copy of the sample, because the sample's name may not appear in `crates/` and a second full copy would drift) fails naming each edge's file:line.
- `crates/am-e2e/tests/trust/widening_cross_team_trigger.rs` — the API's two-step resume with the confirm token.

### Red run

- 2026-12-13, `cargo nextest run -p am-e2e --test trigger_chain_flows --test trigger_chain_refusals --test trigger_chain_budget --test trigger_chain_handoff --test trigger_chain_validate --test widening_cross_team_trigger --no-fail-fast`: does not compile — `unresolved import am_engine::scheduler::EventSpec`, `unresolved import am_store::ChainRow`, `no variant named SyncEventTrigger / ResumeEventTrigger found for enum WriteCommand`, `no variant named Triggers found for enum ScheduleConfig`, `struct Budgets has no field named chain`, `no field event / cross_team on type ScheduleEntry`, `no method named run_chain`, `cannot find function resume_trigger_confirmed` (6 targets, 40 errors). No `src/` change before this run.
- 2026-12-13, second red run for the owner requirement added mid-build (A→B→A over mixed routes; the two tests `a_to_b_by_event_then_back_to_a_by_hand_off_is_refused` and `a_to_b_by_hand_off_then_back_to_a_by_event_is_refused_and_the_chain_cannot_be_reset`): written after the migration and `migrations.rs` were edited but before any Rust `src/` change; `cargo nextest run -p am-e2e --test trigger_chain_handoff` does not compile on the same missing API (`run_chain`, `EventSpec`, `ScheduleConfig::Triggers`).
- Green: 2026-12-13, all 16 tests of the six targets pass (19 after review round 1).

### Owner answers to PR 159 (2026-12-13)

The owner accepted the recommendations except (a)-(e), built here after a rebase onto `story/4-5` at 8711dbc:

- (a) Cross-department resume: a person at a real interactive terminal resumes it with `agentic schedules resume <id>` by typing `widen` after the words naming the source (the `agentic stop --release` pattern: interactive check first, typed-ahead input discarded, an interrupt writes nothing); a piped or scripted stdin is refused before the project is opened; only the CLI token stays refused until 4.17. The UI resume path is a must-close row for epic 5 (coordinator's docs PR).
- (b) Events while serve is off (and at any time, the stricter reading): at most one run queued by triggers waits per workflow, since every further event for it is folded into that queued run (stricter than 4.5's newest 10). No folded or dropped event is log-only: a folded event, an event dropped while Stop everything holds, and one dropped while its trigger is paused each raise a `fire_skipped` notice (one open notice per workflow and reason, as 4.5's `fire_skipped`; its body says further events of that reason fold into it while it is open; each is audited). Events that do not match `only_if` are not skipped events and raise nothing.
- (c) Chain cap: every run of a chain counts, the root included (AD-44). The budget test's cap moved from 1.5 to 2.5 runs (root and second run spend, third refused); the ticket's "1.5x, third run" wording is for the docs PR. A root joins its chain when its first child is queued, so its calls before then count in the chain's spend but are not checked against it.
- (d) No default chain cap when no workflow sets `scheduled_per_run`: `agentic validate` (a warning finding at company.yaml) and `agentic status` warn when such a chain's workflows (event-trigger targets and sources, a document's writers, and their hand-off targets) have a seat (primary, fallbacks, or the company default) that may run a paid model. Free means on this Mac (a reserved local Account or a loopback endpoint) or priced 0 in and out; an unknown Account, no Accounts file (a template) or no price counts as paid.
- (e) The `budget_breaches` rebuild: one transaction, row counts checked, abort on mismatch; survival and mismatch-abort tests added (`am-store/tests/chain_breach_migration.rs`).

Red run (2026-12-13, after the rebase, before any src change for (a)-(d)): `cargo nextest run -p am-app --test schedules_cli -p am-store --test chain_breach_migration --test catch_up_notice_migration -p am-e2e --test trigger_chain_budget --test trigger_chain_refusals --test trigger_chain_validate`: 7 of 20 failed — the CLI typed resume (refused as before), the warning test (no warning), the budget test (third run not refused at 2.5 runs while the root is outside the scope), the three-updates and Stop tests (no notice), and both `chain_breach_migration` tests on their own setup (foreign keys on; fixed in the test, after which both pass on the existing 0039: (e) confirmed, not changed).

## Review Triage Log

Round 1 (independent reviewer, 2026-12-13): no critical or high.

- (1, medium, fixed) A coalesced event dropped its source chain, so a loop could close one lap later. Fix: `trigger_chain_merges` (migration 0039, never deleted or changed); a run's chain reads every chain merged into it (workflows added, deepest depth, highest taint, lowest limit). Test `an_event_coalesced_into_another_chains_run_keeps_its_chain_so_its_loop_is_still_refused`, seen failing with the merge write disabled.
- (2, medium, fixed) The confirm token was not tied to the trigger's source. Fix: the token's request names `resume_trigger <on>`, re-read before the take; a sync between the calls voids it (widening_cross_team_trigger).
- (3, low, fixed) An event trigger turned into a schedule kept its queued triggered runs: `schedule::sync` now cancels them (Q7).
- (4, low, fixed) A free `Audit` or `RecordRefusal` entry named like an event no longer reaches `on_commit`.
- (5, low, not fixed) Hand-off runs delivered before 0039 have no chain row, so an event from them roots a new chain; the hand-off path itself still walks `runs.parent_run`. Pre-release data only; noted.
- (6, low, not fixed) Entries `on_commit` adds are audited with the actor of the command that caused them (the audit hash chain takes one actor per command). Noted for the owner.
- (7, low, fixed) Tests: reset refusals assert the trigger's words, including taint never clearing; token replay proved on the same trigger; a resume with no live socket writes nothing.
- (8, low, owner question) The chain scope counts runs at depth 2 and deeper, as the ticket's own verify (cap 1.5 runs, third run refused) needs; AD-44's "every run in a chain" would count the root. In the PR's owner questions.

Round 1 fixed two mediums, so round 2 runs (the last).

Round 2 (same reviewer, 2026-12-13): none at medium or higher. Low notes kept: after a merge the chain budget charges the queued run's chain id only; a few milliseconds remain between the token's take and the resume write (the store does not re-check `on`).


Owner-answer round (independent Opus reviewer, 2026-12-13): no critical or high.

- (1, medium, fixed) The chain cap warning missed a workflow that hands off into a chain workflow (its run is the chain's root and counts under (c)): the chain set now closes over hand-offs both ways. Hand-off-only chains (no event trigger) still do not warn: for the owner.
- (2, low, fixed) budget.rs comment on when a root joins its chain corrected.
- (3, low, fixed) The CLI test adds Ctrl-C and end of input at the prompt (nothing written).
- (4, low, fixed) The rollback test asserts the row-count CHECK fails the step.
- (5, low, not fixed) The local-models case rewrites seat files only; the sample's seats each name their model.
- Round 2: none at medium or higher.

## Verification

- `cargo nextest run -p am-e2e -E 'binary(/trigger_chain/)'`
- `just check`, `just golden`
- `git diff --stat story/4-5 -- Cargo.lock` (no change)

Size estimate: code 1,800–2,600 lines, tests 1,800–2,400 lines. Stop and report a split if code nears 3,500.

## Finishes

- finished 2026-12-29T09:33:49Z, source 407972c4bfef
