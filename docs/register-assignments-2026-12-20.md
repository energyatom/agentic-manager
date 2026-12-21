# Register assignments for owner approval, 2026-12-20

Sofia (Product Owner), on main at 4ddc07c. Owner order, 2026-12-20: "Sofia assigns each of the 47 unassigned register rows a story, or proposes a downgrade with a reason, as one table for my batch approval."

**Scope.** Every `open` row of `docs/deferred-register.md` whose Target is `unassigned` (58 rows, including the 12 Validate-pass rows DR-394..DR-405) or names only stories already merged on main (42 rows, the list in DR-394). That makes 100 rows. Nothing in the register, tickets, ADs, PRD, initiative, architecture or UX docs changes in this PR. After you approve, Sofia applies the table in one register-and-tickets PR.

**What is built.** Every epic 4 story except 4.13 (the v0.1 gate) is merged. Some were merged under part letters: 4.17a #209, 4.17b #211 (entry 35), 4.18a #213, 4.18b #217, 4.18c #219 (entry 37), 4.18d #223 (entry 39), 4.33a #201, 4.33b #205 (entry 34), 4.11a #212, 4.11b #218 (entry 36). Story 4.42 is open as PR #232. So a row that must close before v0.1 needs Target 4.13 or a new epic 4 story. A must-close row whose Target builds after 4.13 is carried forward by the gate's release mode and does not fail it.

**Actions.**
- (a) Target an unbuilt story.
- (b) A new story.
- (c) Downgrade: Must close to `no`, or Status `accepted` with Target `none`.
- (d) Owner decision, with the question.
- (e) Close. The merged story did the work, or a later decision superseded the row. This action is added for the 42 DR-394 rows, because they are register drift rather than work to place. Whoever applies the table checks the named PR or test before setting `closed`.

**Risk column.** It gives the row's risk. `owner` marks a row that touches money, security, permissions or deletion: there the action is only Sofia's recommendation, and you decide. Approving a row also confirms its Must close as the action leaves it, which removes any `(assumed)` mark.

## Table

| DR id | Row | Current Target | Must close | Action | Proposed Target or new story | Reason | Risk |
|---|---|---|---|---|---|---|---|
| DR-037 | First open on this Mac skips AD-16's first-load hold | 4.18 | yes | e | close: 4.18a #213 | 4.18a's plan builds the first-load hold for a project with no runtime folder | high · owner |
| DR-038 | Reload has no widening check | 4.17, 4.18 | yes | e | close: 4.17a #209, 4.18a #213 | The classifier and the held two-step Reload both shipped | high · owner |
| DR-039 | ConfigSession not wired into serve (config routes, events, banner) | unassigned | yes (assumed) | a | 5.3 | 5.3 shows the "changed outside the app" banner with Reload, which needs these routes; carried past v0.1 (the CLI covers v0.1) | medium |
| DR-052 | No surface offers or accepts a config migration | unassigned | yes (assumed) | a | 5.19 | 5.19 owns the decisions taken when a project opens; accepting a migration is one of them; carried past v0.1 | medium |
| DR-053 | A config migration has no widening classification | 4.17 | yes (assumed) | e | close: 4.17a #209 | Listed in 4.17a's plan scope; the exhaustive match covers every path, migration included | high · owner |
| DR-058 | `recent_roots` reach only `agentic validate` | unassigned | yes (assumed) | a | 5.19 | The story that opens projects through the session passes them; carried past v0.1 | medium · owner |
| DR-066 | Adding an Account updates no approved grant set | 4.17, 4.18 | yes | e | close: 4.18b #217 | 4.18b built the per-project Account destination record | high · owner |
| DR-072 | A widening `allowed_hosts` or MCP URL hand edit applies at next open | 4.18 | yes | e | close: 4.18a #213 | 4.18a holds widening outside edits and startup until the two-step | high · owner |
| DR-076 | Fixed-host scan misses a host in a sentence; `Agentic.app` counts | 4.27 | yes (assumed) | c | Status accepted, Target none, Must close no | You answered on PR 225 (2026-12-19): keep the sentence rule and leave it counted; fails closed | low · owner |
| DR-078 | Tainted-step URL set and EgressClient re-check not built | 4.9 | yes (assumed) | e | close: 4.9 #193 | 4.9 built the recorded URL set and am-net's `Caller::TaintedSeat` re-check | high · owner |
| DR-081 | Keychain comparison checks existence only (entry swapped mid-prompt) | unassigned | yes (assumed) | c | Status accepted, Target none, Must close no | Same-user swap, outside the threat model as DR-084 and DR-096; nothing is sent to a new host | low · owner |
| DR-091 | Window between final stamp check and the send | unassigned | yes (assumed) | c | Status accepted, Target none, Must close no | Millisecond same-user window; only a lock closes it, the same call as DR-043 and DR-060 | low · owner |
| DR-093 | No per-project record of where each Account sends | 4.17, 4.18 | yes | e | close: 4.18b #217 | 4.18b's approved destinations are this record | high · owner |
| DR-095 | `apply_migration` takes any `RenameAccount`; rule only in am-app | 4.17 | yes (assumed) | e | close: 4.17a #209 | Listed in 4.17a's plan scope; the writer now classifies every path | high · owner |
| DR-100 | A port, path or scheme change on the same host passes | 4.18 | yes | e | close: 4.18b #217 | The destination record compares the whole endpoint | high · owner |
| DR-106 | Hand edit of a file the app never wrote runs unchecked | 4.17, 4.18 | yes | e | close: 4.18a #213 | 4.18a compares each start with the approved grant set, whoever wrote the file | high · owner |
| DR-128 | Fence has no per-request random marker; near-miss closing tags kept | 4.9 | yes (assumed) | b | new 4.44 (below) | 4.9 did not build it, and it is prompt-injection hardening worth having before v0.1; it needs an AD-27 note first | high · owner |
| DR-129 | `from_step_output` takes a bare Taint, not a journal proof | unassigned | yes (assumed) | c | Must close no, Target 11.13 | check-deps allows only am-engine to call it, and all 5 calls read taint from a journal row; the proof type adds depth, not a fix | medium · owner |
| DR-133 | Removing `gate:` by hand edit passes the gate unconfirmed | 4.17, 4.18 | yes | e | close: 4.17a #209, 4.18a #213 | Gate weakening is classified and held | high · owner |
| DR-134 | Raising `max_returns`, `loop_back.max`, `limits` not classified | 4.17 | yes (assumed) | e | close: 4.17a #209 | Listed in 4.17a's plan scope | high · owner |
| DR-146 | Terminal under 76 columns can soft-wrap model text into app lines | unassigned | yes (assumed) | c | Must close no, Target 6.7 | Only the CLI gate is affected, and 6.7's Inbox review replaces it as the main path | low · owner |
| DR-151 | Plan-input text has no size cap | unassigned | yes (assumed) | a | 5.8 | 5.8 (CEO goals, guidance notes) first fills plan inputs; carried past v0.1 | medium |
| DR-168 | Pairing-code route test not in `tests/trust/` | unassigned | yes (assumed) | a | 4.13 | The gate story adds the trust copy so the release sweep runs it | medium · owner |
| DR-177 | `document_versions` records no owning team after a team move | 4.17 | yes (assumed) | e | close: 4.17a #209 | Listed in 4.17a's plan scope: a document moved to another team is widening and held | high · owner |
| DR-189 | An Account key-state flip must be classified widening | 4.17 | yes | e | close: 4.17a #209 | 4.17a's plan classifies key state as widening both ways | high · owner |
| DR-191 | Keyless rule for search or crawl Accounts | unassigned | yes | a | 12.6 | 12.6 adds keyed and public search providers, the first search Account calls; carried past v0.1 | high · owner |
| DR-202 | MCP results and stderr not redacted before the journal | unassigned | yes | a | 9.6 | 9.6 runs MCP servers scrubbed and untrusted; v0.1 has no MCP | high · owner |
| DR-203 | Leak scan has not met a real key in a run | unassigned | yes | a | 4.13 | Owner step beside DR-215 at the gate: repeat `just leak-scan` after the first real-key run | high · owner |
| DR-208 | PGP private-key blocks not a key shape | 4.27 | yes | e | close: 4.27 #225 | Built in 4.27, PGP armored key redacted | high · owner |
| DR-212 | PEM stream tail stops redacting past 16 KiB | 4.41 | yes | e | close: 4.41 #229 | 4.41 gives PEM the same tail as PGP; the 4.42 follow-up is PR #232 | high · owner |
| DR-229 | `default_model` not classified as widening | 4.17 | yes | e | close: 4.17a #209 | Listed in 4.17a's plan scope | high · owner |
| DR-236 | May a local seat fall back to cloud with tainted or folder data | 4.18 | yes | e | close: 4.18b #217 | Built as decided: a local primary never falls back off this Mac (4.18 plan Q6: keep) | high · owner |
| DR-258 | Adding a hand-off target or `accepts:` is widening, unchecked | 4.17 | yes | e | close: 4.17a #209 | The classifier covers both (Validate pass DR-401) | high · owner |
| DR-263 | Hand edits that swap a person reviewer for an AI apply unchecked | 4.17, 4.18 | yes | e | close: 4.17a #209, 4.18a #213 | Classified as `gate_weakened` and held | high · owner |
| DR-274 | User-added Ollama Account: no window check, no `num_ctx`, no `accounts add` | unassigned | yes | b | new 4.43 (below) | You made it must-close before v0.1 (2026-12-04), and no unbuilt v0.1 story fits | medium |
| DR-277 | `structured_output` must be classified not widening | 4.17 | yes | e | close: 4.17a #209 | Listed in 4.17a's plan scope | medium |
| DR-282 | Seven file-limit fields and `reads_*` must be classified | 4.17 | yes | e | close: 4.17a #209 | Listed in 4.17a's plan scope | medium |
| DR-285 | Recheck that cloud file probes send only app fixtures, priced | 4.18 | yes | e | close: 4.18d #223 (entry 39) | 4.18d sends the cloud probe through its own ledger reservation | high · owner |
| DR-300 | `call_timeouts` must be classified not widening | 4.17 | yes | e | close: 4.17a #209 | Listed in 4.17a's plan scope | medium |
| DR-329 | Refused Host or Origin log line not rate-limited | 4.27 | yes | e | close: 4.27 #225 | Built (10 a minute, then a count); you checked it on 4.27 (count 40) | medium |
| DR-338 | Widening test for the two count caps not written | 4.17 | yes | e | close: 4.17a #209 | 4.17a's table-driven test covers both keys | medium · owner |
| DR-359 | Record trace gaps: read tools, Source rows, mixed rows, cloud detection | 4.17 | yes | a | 12.1, 12.5, 12.11, 9.17 | Parts 1 to 3 wait for read tools and table-output Sources that build there; part 4's residuals are already accepted (PR 211); carried past v0.1 | high · owner |
| DR-367 | Proposal committed before its call finishes | 4.33 | yes | e | close: 4.33a #201 | 4.33a journals the call and the Proposal in one transaction | high · owner |
| DR-368 | Generic item paths can make a Proposal item with no row | 4.10 | yes | e | close: 4.33a #201 | 4.33a refuses kind `proposal` on every other path | high · owner |
| DR-369 | Apply must restrict targets to am-config files and bound sizes | 4.10 | yes | e | close: 4.33a #201, 4.33b #205 | Bounds at creation (4.33a) and target refusal at apply (4.33b test T6) | high · owner |
| DR-377 | Approved grant set as a versioned, hashed record | 4.18 | yes | e | close: 4.18a #213 | 4.18a's plan keeps it as a versioned, hashed, append-only record | high · owner |
| DR-015 | Sample ships no synthetic drop files or T1 rows | 4.19 | no (assumed) | e | close: 4.19 #221 | 4.19 ships the synthetic drop files | low |
| DR-034 | `/.vol` gone-detection checked on the build Mac only | unassigned | no (assumed) | a | 11.3 | The clean-Mac installer check is the second Mac it runs on | low |
| DR-116 | Watcher and `GET /runs` read every run, no paging | unassigned | no (assumed) | a | 6.1 | The live run view is the first screen that lists runs | low |
| DR-123 | Events only from the once-a-second watcher | unassigned | no (assumed) | a | 6.1 | The live run view needs engine-published events | low |
| DR-154 | Two plan inputs with one label give a store error | unassigned | no (assumed) | a | 5.8 | It goes with DR-151 in the story that fills plan inputs | low |
| DR-181 | validate does not warn of an unpriced cloud model or missing rate | unassigned | no | a | 5.5 | Accounts in Models & Costs shows prices and rates, so it can warn there | low · owner |
| DR-207 | Audit export to stdout is redacted, so verify reports a break | 4.11 | no | c | Status accepted, Target none | 4.11 did not take it; `--out` is the verifiable export and stdout is for reading, so document that | low · owner |
| DR-211 | Registered-value matching misses case, percent and double-escaped forms | 4.27 | no | e | close: 4.27 #225 | Built in 4.27 | medium · owner |
| DR-224 | Anthropic thinking blocks not sent back | 4.18 | no | c | Status accepted, Target none | 4.18 plan Q5: the adapter never asks for thinking, so nothing is owed (keep) | low |
| DR-242 | Call time between reservation and kill not counted in the wall clock | unassigned | no | c | Status accepted, Target none | Bounded to one per-call limit per kill, and 4.2 merged without it | low · owner |
| DR-255 | Branch over its context window fails instead of pausing | unassigned | no (assumed) | c | Status accepted, Target none | You said "accept as built, keep it open" (2026-12-02); with no story owed, accepted is the honest status | low |
| DR-268 | validate does not refuse `review:` on a rows hand-off from a document step | unassigned | no | c | Status accepted, Target none | The approve already fails closed; AD-42 allows the refusal but does not require it | low |
| DR-276 | Probe refuses cloud Accounts, so cloud chips never read tested | 4.18 | no | e | close: 4.18d #223 (entry 39) | 4.18d lifted the probe's cloud refusal through its own ledger | low |
| DR-311 | TLS or DNS failure words may name the owner's host | 4.27 | no (assumed) | e | close: 4.27 #225 | Built: the host is taken out of resolver and transport words | low |
| DR-312 | `accounts change` calls a path-only change the "same endpoint" | 4.17 | no (assumed) | e | close: 4.17a #209 | 4.17a treats a path change as a new endpoint; when closing, check the `accounts change` words | low |
| DR-328 | No second 80% alert after a raise in the same period | unassigned | no | a | 5.6 | The live cost meter owns the 80% amber state; alert at 80% of the raised cap there | low · owner |
| DR-330 | One `trigger.skipped` per schedule; silent when the store cannot be read | unassigned | no | a | 9.8 | Doctor and the status line report an unreadable store; enforcement already fails closed | low |
| DR-333 | Crash between a catch-up start and its fire record can re-run the fire | unassigned | no | c | Status accepted, Target none | You listed it as a known limit (PR 158) | low · owner |
| DR-335 | No default chain cap | unassigned | no | a | 6.5 | Schedule picker and workflow caps is where a default chain cap is set | medium · owner |
| DR-336 | Hand-off-only chain gets no "no chain cap" warning | unassigned | no | a | 6.5 | Same place as DR-335 | low · owner |
| DR-337 | Shared build dir can link stale artifacts | unassigned | no | e | close: owner rule 2026-12-15 | Each worktree now builds into its own dir, so nothing is shared | low |
| DR-341 | merge, rebase, cherry-pick and similar commits skip the local gate | unassigned | no | c | Status accepted, Target none | The ref gate (#207) refuses merge, rebase, cherry-pick and revert; the rest falls under DR-383's accepted same-user residuals, with CI as the wall | low · owner |
| DR-342 | Extract child's memory cap is soft (sampled) | unassigned | no | a | 11.7 | Parser hardening before release; the parser fuzzing gate exercises it | medium · owner |
| DR-343 | Flake: `user_first_open_race` "database is locked" | unassigned | no | a | 5.14 | Investigate the cause in the next refactor sweep, as you asked | low |
| DR-346 | Named pipe swapped in can stall the extract parent's read | unassigned | no | a | 11.7 | Belongs with DR-342 in parser hardening | low · owner |
| DR-348 | Keyed `add` with a failed clean-up gives "It had no key" later | unassigned | no | a | 9.19 | Recovering Accounts reconciles the Keychain with the user store | low · owner |
| DR-349 | `PauseStep` does not re-check the step cap (unreachable) | unassigned | no | c | Status accepted, Target none | You said leave it as is (2026-12-14) | low · owner |
| DR-352 | Loaded records kept forever; no retention setting | unassigned | no | a | 12.14 | Source health and ingest reports are where a retention setting lives | low · owner |
| DR-355 | Extract answer cap off by one byte | unassigned | no | a | 11.7 | Parser hardening | low |
| DR-356 | Two ends before the extract mark count as file start failures | unassigned | no | a | 11.7 | Parser hardening | low |
| DR-358 | Overlapping runs of one workflow read the same new records | unassigned | no | a | 12.9 | Local Repository loads by key there; nothing is lost meanwhile | low |
| DR-361 | Follow-ups: per-step `max_records`, journaled reads, cloud pinned-endpoint test | unassigned | no | a | 5.9, 9.18, 12.9 | (6) seat sheet tools and budget; (12) the new write paths; (16) the next drop-folder story | low |
| DR-362 | Wrong refusal reason when two app writes overlap a Key-use check | unassigned | no | a | 5.14 | Fails closed; a one-call directory ask in the sweep fixes the words | low · owner |
| DR-363 | Plan gate: four small gaps (capital `Dropped`, unnamed old plan, …) | unassigned | no | c | Status accepted, Target none | Hooks are your call; each gap only misleads or lets through a plan status, and CI and review remain | low · owner |
| DR-371 | Build-folder hook misses some shell forms | unassigned | no | c | Status accepted, Target none | A full fix needs a real shell parser; the per-worktree dirs and CI limit the harm | low · owner |
| DR-379 | Three 4.17a lows (cloud move sentence, Source/workflow id, writes outside the guard) | 4.17 | no | e | close: 4.17b #211 (entry 35) | 4.17b's plan takes part a's residuals | low |
| DR-380 | Renamed step dropping a person review gets no sentence | 4.17 | no | e | close: 4.17b #211 (entry 35) | 4.17b's plan adds the `gate_weakened` sentence for it | low |
| DR-381 | Renumber the ref gate's rows and apply your answers | unassigned | no | e | close: done as DR-383, DR-384 | The rows are on main with your answers; while closing, move the leftover builder items (GIT_DIR confusion, PATH scrub, residuals k and l) into DR-384 | low |
| DR-385 | `service.log` not rotated | unassigned | no | a | 9.8 | Doctor checks the service and can rotate or flag its log | low |
| DR-386 | No macOS CI test loads a real LaunchAgent | unassigned | no | a | 11.3 | The macOS installer job is the first macOS CI that can load a real job | low |
| DR-389 | No trace from an imported Source to the tables it fills | unassigned | no | a | 12.14 | You said it goes with the story that schedules Source loads; 12.14 adds the Source-load trigger | low |
| DR-390 | No trace along an event-trigger chain | unassigned | no | a | 12.14 | You deferred it with DR-389 | low |
| DR-394 | 42 open rows target only merged stories | unassigned | no | e | close when this table is applied | This table re-targets or closes all 42 | low |
| DR-395 | 4.32's interim "until 4.9" Source-record rule still in force; words name 4.9 | unassigned | no | d | Keep the stricter rule? Recommend yes, and fix its words in 5.14 | It is fail-safe and stricter than AD-10; lifting it is a security behaviour change | medium · owner |
| DR-396 | `before_story_18` still refuses loopback-to-remote moves after 4.18b | unassigned | no | d | Keep the guard? Recommend keep and rename in 5.14 | It is fail-safe and costs only a re-add; removing it is a permission behaviour change | low · owner |
| DR-397 | Hand-offs into another workflow delivered on two paths | unassigned | no | a | 5.14 | AD-41 wants one path in am-engine; both use the exactly-once row, so no duplicate meanwhile | medium |
| DR-398 | Stale comment in am-server `proposal.rs` ("until 4.17") | unassigned | no | a | 5.14 | Comment only | low |
| DR-399 | Stale comments on the pre-4.18 cloud fallback refusal | unassigned | no | a | 5.14 | Comment only | low |
| DR-400 | Classifier still counts a keyless loopback Account as off this Mac | unassigned | no | d | Give the classifier the confirmed destinations? Recommend 5.5 (per-Account confirmation), comment fixed in 5.14 | It over-reports widening (fail-safe); narrowing it is a permission change | low · owner |
| DR-401 | Stale comments in `entities.rs` ("until epic 4 story 17") | unassigned | no | a | 5.14 | Comment only | low |
| DR-402 | `NoKeyInRuns` refusal words name 4.18 as future | unassigned | no | a | 5.14 | Words reached only by tests and smoke discovery | low |
| DR-403 | Comments date the record-input cloud refusal "until 4.17" | unassigned | no | a | 5.14 | Comment only; the lift belongs to 12.22 | low |
| DR-404 | `cli.rs` comment "(until 4.17)" for the CLI-token resume | unassigned | no | a | 5.14 | Comment only; it should name 9.6 | low |
| DR-405 | Trust families AD-33 does not name | unassigned | no | d | Rename the files or name the families in AD-33? Recommend an AD-33 note (architect, docs only) | Renaming 16 test files is churn; naming the families keeps their history | low · owner |

## New stories proposed

1. **4.43 · A user-added Ollama Account is a full Ollama Account.** Epic 4. Risk medium, hitl false, after 4.20 and 4.39 (4.18d), before 4.13. `agentic accounts add` makes an `ollama` Account at a URL, and its calls use Ollama's native API with `num_ctx` and the window check, as `local-ollama` does; its endpoint stays under 4.17b's remote rules and 4.18b's destination record. (DR-274)
2. **4.44 · The untrusted fence carries a per-request marker, and near-miss closing tags are neutralised.** Epic 4. Risk high, hitl false, after 4.9, before 4.13. It needs an AD-27 note from the architect first (docs only, owner-approved). Every fence and trusted header carries a random marker per request; text that nearly matches a closing tag inside data is neutralised, never removed; the golden snapshot is re-pinned deliberately. (DR-128; owner decision)

Both take the next free entry ids in epic 4 (42 is taken by PR #232), placed before 4.13 in table order.

## Counts

- **By action:** a 39 · b 2 · c 15 · d 4 · e 40. Total 100.
- **By Must close:** yes 46 · no 54.
- **Must-close yes rows by action:** e 30 · a 9 · c 5 · b 2.
- **Must-close no rows by action:** a 30 · c 10 · e 10 · d 4.
- **What the v0.1 gate (4.13) would still have to close after approval:** DR-168 and DR-203 (Target 4.13), the two new stories, and the rows already targeting 4.13 outside this table (DR-067 and the other real-key rows). Every other must-close row here would be closed, downgraded, or carried forward to a story after 4.13.
- **Rows marked owner:** 59. Approve or override each one.

## Approved by the owner 2026-12-21

The owner approved the whole table ("approve all") with three exceptions, and Sofia applied it to `docs/deferred-register.md` in the same PR. Approving a row confirmed its Must close, so the `(assumed)` mark is gone from every row of this table.

1. **DR-300** is not closed. It gets a small test first: story 4.46 (test-only, `am-config`) shows that changing `call_timeouts` is not widening. The row stays open, Target 4.46, and closes when that test merges.
2. **DR-379** closes with the L7 note: L4 (cloud move) and L5 (Source or workflow id) were built with tests in 4.17b (PR 211); L7 (writes outside the guard) was never built and stays a pre-open, by-design residual.
3. **DR-052, DR-058 and DR-181** had weak fits and were rechecked against the target stories' tickets:
   - **DR-052** stays at 5.19, marked for the owner. No epic 5 ticket names a config-migration offer; 5.19 (decisions taken when a project opens) is the nearest home, so its ticket needs a sentence naming it when that story is planned.
   - **DR-058** stays at 5.19, confirmed: its ProjectOpener port and root index are where projects open through the session.
   - **DR-181** moves from 5.5 to **5.4, 5.5**: 5.4's model picker shows each model's price with worded warnings, so it warns of an unpriced cloud model; 5.5 shows the price file and rates, so it warns of a missing rate.

Other answers applied: DR-128 closed by 4.44 (PR 237, AD-27 note PR 240) and DR-274 by 4.43 (PR 236); DR-212 also closed by 4.42 (PR 232). DR-396 and DR-312 were already closed by 4.45 (PR 238). DR-395 keeps its stricter rule and DR-400 goes to 5.5 with the comment fix in 5.14. DR-405's AD-33 note is an architect, docs-only change, owned by 5.14 until it lands. DR-381's leftover builder items moved into DR-384 as items (8) to (11). DR-410 (the `serve_job_control` macOS flake) is already registered beside DR-373.
