---
title: 'API routes that return stored text pass through redaction'
type: feature
ticket: 27
created: '2026-12-03'
status: built
baseline_revision: '805c5b8'
route: full
route_source: auto
risk: high
review: ''
review_source: 'owner, 2026-12-03: build on Opus; stop if code passes 3,600 lines'
lenses_ran: []
review_loop_iteration: 0
context:
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-lineage-from-the-journal-and-agentic-lineage-plan.md'
warnings:
  - 'Owner decision 2026-12-03 (verbatim): "redact GET /api/v1/inbox/{id}, and audit every route that returns stored text, with a canary-key test per route."'
  - 'Owner decision 2026-12-03 (verbatim): "Lineage route: redact every string it returns; add am-server/src/lineage.rs to the allowed redaction callers."'
deferred: ['DR-271']
---

<intent-contract>

## Intent

**Story:** 3.27, epic 3 entry 27 (`covers = ["R12"]`, `after = [17]`, risk high, hitl false). Binding: AD-17 (one redaction layer at every sink), with AD-10 and AD-27 where they apply. The ticket's description and verify are the spec; this plan does not repeat them.

**Problem:** only `GET /api/v1/lineage/{kind}/{id}` (story 3.17) passes its response through `am_domain::redaction::redact`. Every other am-server route that returns stored text sends it as stored, so a secret a model echoed into a step output, a note or a title reaches the browser or the CLI.

**Approach:** one shared helper, `crates/am-server/src/redacted.rs`: `redacted::value(&Value) -> Value` (3.17's recursion, moved: every string and every key through `redact`, colliding keys kept as `#2`, `#3`), `redacted::json(status, &T) -> Response` (serialise, redact, answer as `envelope::json` does) and `redacted::text(&str) -> String`. Each route file that returns stored text answers through it; the event stream redacts each frame at send. Response path only: nothing stored, journaled or reshaped.

## Route audit (every route in `routes.rs::shipped()`, plus the stream)

| Route | File | Stored text it returns | Disposition |
|-------|------|------------------------|-------------|
| `GET /`, `GET /app.js` | `routes.rs` | none (compiled-in page and script) | none needed |
| `POST /api/v1/session`, `POST /api/v1/pair` | `routes.rs` | none (a fresh CSRF value; fixed refusal words) | none needed |
| `GET /api/v1/health` | `routes.rs` | none (`{ok: true}`) | none needed |
| `GET /api/v1/runs` | `runs.rs` | each run's `workflow`, `status`, times | fixed: `redacted::json` |
| `GET /api/v1/runs/{id}` (the run detail) | `runs.rs` | the run's `workflow`; each step's `stepKey`, `status`, times | fixed: `redacted::json` |
| `GET /api/v1/events` (WebSocket) | `events.rs` (frames), `routes.rs` (upgrade) | `run.updated` (the run DTO: `workflow`), `step.updated` (the step DTO: `stepKey`), `inbox.updated` (id and status only), replayed and live | fixed: each frame is redacted at send (`events::stream`) |
| `GET /api/v1/lineage/{kind}/{id}` | `lineage.rs` | step keys, labels, seats, models, verdict notes | already redacted (3.17, DR-270); moved onto the shared helper |
| `GET /api/v1/inbox` | `inbox.rs` | each open item's `title`, `body` | fixed: `redacted::json` |
| `GET /api/v1/inbox/{id}` | `inbox.rs` | the item's `title`, `body`, the raw step output (`payload`) and the note | fixed: `redacted::json` |
| `POST /api/v1/inbox/{id}/resolve` | `inbox.rs` | the item after the decision (`title`, `body`) and the run (`workflow`); refusal words built from engine or store text (`not-continuable`, `bad-request`, `note-invalid`, `config-changed`, `decision-not-allowed`, `choice-not-offered`) | fixed: `redacted::json` for the 200, `redacted::text` on each refusal's words |
| `/api/v1/fixture` | `fixture.rs` | test-only route (`router_with_fixture`), not shipped | none needed |

No route in this version returns a document version, a row, an audit entry or settings; the ticket's list names them for whichever route comes first, and the check-deps rule below binds that route file when it is added.

## Decisions this plan takes (engineering; the owner may overrule)

- **R1 The event stream is in scope.** The ticket says "every `/api/v1` route that returns stored text"; the stream is served at `/api/v1/events` and its `run.updated` and `step.updated` frames carry the same `workflow` and `stepKey` the runs routes return. Redacting it is this ticket, not a widening; it is redacted at send (the sink), not at publish, so the watcher's change detection and the held window are untouched.
- **R2 One helper, listed.** `crates/am-server/src/redacted.rs` is the only am-server file that calls `redact`. Per the ticket, every route file fixed is added to `REDACTION_CHECK_SITES` as well (`runs.rs`, `inbox.rs`, `events.rs`; `lineage.rs` is there already), with the helper: the list grows by exactly these five am-server files.
- **R3 The check-deps rule (`route_redaction_findings`).** A shipped file under `crates/am-server/src/` that reads the project store, that is whose code outside its test module names `Reader` (am-store's read-only connection) or calls the free function `read(` (`runs::read`, the routes' reader; a method `.read(`, a path `X::read(` and a definition `fn read(` do not count), must be listed in `REDACTION_CHECK_SITES`, and may not call `envelope::json` (a stored-text route file answers through `redacted::json`). Comments, literals and test modules are not shipped code. Residual: a future route that reaches stored text by another path (an am-engine function handed a database path) is not seen by this rule; recorded as DR-271.
- **R4 Refusal words.** The inbox refusals that carry words from the engine or the store pass them through `redacted::text`; the fixed words of every other envelope are compiled in and need nothing.
- **R5 The resolve test checks what was stored, not row counts.** A resolve is a state change by design, so its test asserts the canary is gone from the response and still in the stored item title, body and step output (nothing stored was rewritten); every other route's test compares every table's row count before and after.
- **R6 A registered, non-key-shaped canary.** The tests register `canary-route-7d41c09e5b2a8f36` with `am_domain::redaction::register`; it has no key prefix, so only the registry can catch it, which is the AD-17 path a model-echoed Account key takes.

## Tests (written first, from the ticket's verify)

Shared rig `crates/am-e2e/tests/trust/support/route_redaction.rs`: the canary, a run planted by System commands (workflow, step keys, the draft's output, a Review item's title and body all holding the canary), every table's row count, and the response assertion (200, canary absent, `[redacted]` present).

| # | Where | Proves |
|---|-------|--------|
| 1 | `trust/rule_12_route_redaction_inbox_item.rs` | `GET /api/v1/inbox/{id}`: canary in the raw step output, title and body, then in the note of a return: absent from each response; row counts unchanged |
| 2 | `trust/rule_12_route_redaction_inbox_list.rs` | `GET /api/v1/inbox`: canary in title and body absent; row counts unchanged |
| 3 | `trust/rule_12_route_redaction_inbox_resolve.rs` | `POST /api/v1/inbox/{id}/resolve`: the 200 holds no canary; stored title, body and output still hold it (R5) |
| 4 | `trust/rule_12_route_redaction_runs.rs` | `GET /api/v1/runs`: canary in `workflow` absent; row counts unchanged |
| 5 | `trust/rule_12_route_redaction_run_detail.rs` | `GET /api/v1/runs/{id}`: canary in `workflow` and step keys absent; row counts unchanged |
| 6 | `trust/rule_12_route_redaction_lineage.rs` | `GET /api/v1/lineage/{run,inbox-item}/{id}`: canary in step keys absent; row counts unchanged (green before the build: 3.17 fixed it) |
| 7 | `trust/rule_12_route_redaction_events.rs` | `GET /api/v1/events`: `run.updated` and `step.updated` frames for the planted run hold no canary; row counts unchanged |
| 8 | `xtask/tests/check_deps_route_redaction.rs` | the shipped tree passes; a planted unlisted am-server file naming `Reader`, or calling `read(&state, …)`, fails naming file, line and `REDACTION_CHECK_SITES`; a listed one answering with `envelope::json` fails; `Route::read(`, `.read(`, comments, literals and test modules pass |

</intent-contract>

## Implementation Notes

### Red run

Tester (the build agent), 2026-12-03, branch `story/3-27` at `805c5b8`, no `src/` file touched (`git diff --name-only -- '*/src/*'` empty). Seven new `[[test]]` targets in `crates/am-e2e/Cargo.toml`, the rig `crates/am-e2e/tests/trust/support/route_redaction.rs` and `xtask/tests/check_deps_route_redaction.rs`.

- `cargo nextest run -p am-e2e --test rule_12_route_redaction_{inbox_item,inbox_list,inbox_resolve,runs,run_detail,lineage,events} --test trust_targets`: 6 of the 7 route tests fail on the canary alone ("the canary is in the response": `title`/`body`/`payload` of the item, `workflow` of the runs and the run detail, the resolution's item, and `"workflow":"wf canary-route-…"` in the first `run.updated` frame); `rule_12_route_redaction_lineage` passes (3.17 built that route redacted, as the plan says); `trust_targets` passes (every new file has its target).
- `cargo nextest run -p xtask --test check_deps_route_redaction`: 5 of 6 fail. The base tree and the comments/literals tree fail because the helper's `redact` call is not yet a listed site; the three planted cases fail because no finding names the planted file and line (the rule does not exist). `the_shipped_tree_passes` passes.

### Build

Coder (the build agent), 2026-12-03, after the red run above. No `cargo clean`, no new dependency, nothing committed.

- **`crates/am-server/src/redacted.rs`** (new): `json`, `value`, `text`. 3.17's recursion moved here from `lineage.rs`, which now answers through `redacted::json`.
- **`runs.rs`, `inbox.rs`:** every 200 that carries stored text answers through `redacted::json`. The inbox refusals' words go through `redacted::text` (R4).
- **`events.rs`:** each frame is redacted at send in `stream` (R1).
- **`xtask/src/deps.rs`:** `REDACTION_CHECK_SITES` gains `redacted.rs`, `runs.rs`, `inbox.rs` and `events.rs` (13 to 17), and the new rule `route_redaction_findings` is added (R3).
- **Register:** DR-271 (residual, R3). No route was left out.
- **Lines:** code is +148 / −43 across `crates/am-server/src` and `xtask/src`. Tests are 720 lines in new files, plus 30 lines of `Cargo.toml` targets.

### Verification (2026-12-03)

`just check` is green: 2885 tests passed and 8 were skipped. That includes the 7 `rule_12_route_redaction_*` tests, the 6 `check_deps_route_redaction` tests, and the rule_12 and rule_15 suites. The first run failed only on `cargo fmt`, which was fixed by running `cargo fmt --all`.

### Red run (review fixes)

Final review round, coordinator, 2026-12-03. Branch `story/3-27` now includes main at `268457c` (3.17 squashed in). No src file has been edited since the build above. New tests in `xtask/tests/check_deps_route_redaction.rs`, plus `crates/am-e2e/tests/trust/rule_12_route_redaction_inbox_refusal.rs` with its target.

- `cargo nextest run -p xtask --test check_deps_route_redaction`: 4 of the 10 tests fail, each with "must fail" because check-deps passes the planted tree:
  - `an_unlisted_file_calling_a_qualified_reader_fails` (`runs::read(`, review 1);
  - `an_unlisted_file_importing_a_reader_under_an_alias_fails` (`use crate::runs::read as load`, review 1);
  - `a_listed_file_answering_another_way_fails` (`axum::Json(`, review 2). Its first case, an imported `envelope::json`, already fails at the import line.
  - `only_the_helper_calls_redact_in_am_server` (review 3).
- `rule_12_route_redaction_inbox_refusal` (review 4) passes before any change. The build already sends every refusal's words through `redacted::text` (plan R4), so this test pins that behaviour; it was not red.

### Review fixes built (2026-12-03)

Only `route_redaction_findings` in `xtask/src/deps.rs` changed (about +54 code lines). It now counts these as store reads:

- `runs::read(` and `crate::runs::read(`;
- any `use` of `runs`' `read`, under any alias;
- `Reader`, under any alias.

It reports each store-read line in an unlisted file (fix 1). In a file that reads the store, it now also refuses an imported `envelope::json`, axum's `Json` and `Response::builder` (fix 2). In am-server, only `ROUTE_HELPER` (`redacted.rs`) may name `redact` or `redaction` (fix 3).

Fix 4 is covered by the new test `rule_12_route_redaction_inbox_refusal`. DR-271's text now names what the rule does not see: a reply built by `.into_response()` on a tuple or string, or by `Body::from`, and a store reached another way.

Test lines added in this round: 98 in `check_deps_route_redaction.rs`, 46 in the refusal test and 5 in `Cargo.toml`.

`just check` is green: 2890 tests passed, 8 skipped. No `cargo clean`; nothing committed.
