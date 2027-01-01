---
title: 'Stop everything also cancels a hand-off that is not delivered yet'
type: bugfix
ticket: 65
created: '2027-01-02'
status: built
baseline_revision: 'c1155a7a5570d49d0407283af5d2fcdecb3a7a74'
route: full
route_source: pinned
risk: high
review: quick
review_source: pinned
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred: []
source_seal: aa68ae5d88622d55e62278eb659e76662471b70750a54248e6cf316b75114de0
---

<intent-contract>

## Intent

**Problem:** Stop everything cancels the queued runs that hand-offs made (story 46), but not a hand-off that made no run yet. A delivery still pending when the stop lands, or one that a run from before the stop sends while it ends, becomes a run after the release and can spend (DR-648).

**Approach:** The stop cancels every pending delivery into another workflow in its own transaction, each with an audit entry. A delivery that a run from before the stop sends later is cancelled in the commit that sends it. After a stop that could not be saved, the owed cancel takes them too, and the app counts them.

**Owner's answers:**
- DR-648: "yes, a stop cancels a hand-off whose delivery is pending; leave one sent during the hold by a person-started run."
- 2027-01-02, option B: "A Stop all through the server also cancels an interrupted run whose hand-off is held for an AI review, the same as agentic stop with no server does. agentic resume never restarts such a run by itself; a person starts it again. Test first, separate verify-only reviewer."

## Boundaries & Constraints

**Always:** The cancel is the person's. What is counted is what is cancelled. There is one hold, the store's (`unsaved_stop()`). A run this server drives is its driver's to stop, never the store's.

**Never:** No hand-off that a run started in the hold by a person sends is touched, nor one held for a person's review (also after an AI review escalated to a person). Nothing is delivered again; the payload stays. No migration, no change to AD-20, caps, the ledger or what the stop of a single run does.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Pending at a saved stop | The sender was killed before the delivery | Cancelled with the stop, one `handoff.cancelled` entry by the person; no run after release and resume | The stop and its cancels commit together |
| Sent after the flag | The sender began before the stop | Cancelled in the sending commit; the step's own work is kept | One commit |
| Sent in the hold | A person started the sender in the hold | Left; its run starts after the release | None |
| Unsaved stop | The flag and the cancel cannot be written | Counted in `queuedRuns`, `queuedCancelOwed` true; cancelled once writes work, or as the writer ends | Tried again until done |
| Unsaved, sent later | The owed cancel is done; a run from before the stop sends | Cancelled in the sending commit | One commit |
| No server | `agentic stop` | The same, named in its output; never "nothing is running" | As above |
| Held for an AI review, interrupted | Stop all, or `agentic stop` through the server | Run and delivery cancelled; `agentic resume` restarts nothing | Unsaved and not writable: owed, as above |
| Held for an AI review, driven | The server drives the run | Left to its driver | None |
| Held for a person | A person reviews, or the AI review escalated | As today | None |

</intent-contract>

## Code Map

- `crates/am-store/src/handoff.rs` -- `cancel_queued`, `queued_runs`; writes and cancels deliveries.
- `crates/am-store/src/stop_flag.rs` -- `set`, the owed cancel, `UnsavedStop`, the reader's count.
- `crates/am-store/src/stop.rs` -- `stop_run`, `waiting_runs`; gets the list of AI-held runs.
- `crates/am-store/src/lib.rs` -- the writer loop and `execute`; kept small, PR #433 changes it too.
- `crates/am-engine/src/scheduler.rs` -- `cancel_waiting_report`, shared by the HTTP route and the loop.
- `crates/am-server/src/stop.rs`, `crates/am-api/src/lib.rs` -- the counts and words.
- `crates/am-app/src/run.rs` -- `stop_directly`, `agentic stop` with no server.
- `web/src/stop/StopEverything.tsx` -- the dialog's words.

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-e2e/tests/engine/schedule_loop_work.rs` -- the loop: pending at a stop, AI-held saved and unsaved with a restart, escalated left alone
- [x] `crates/am-e2e/tests/trust/rule_11_stop_unsaved.rs` -- over HTTP: counts, words, sent after the flag, sent in the hold, unsaved
- [x] `crates/am-app/tests/stop_hold_cli.rs` -- `agentic stop` with no server
- [x] `web/src/stop/StopEverything.test.tsx` -- the dialog's words
- [x] `crates/am-store/src/{handoff,stop_flag,stop,lib}.rs` -- the cancels, the count, the owed runs
- [x] `crates/am-engine/src/scheduler.rs`, `crates/am-server/src/stop.rs`, `crates/am-api/src/lib.rs`, generated types -- option B through the server
- [x] `crates/am-app/src/run.rs`, `web/src/stop/StopEverything.tsx` -- the words

**Acceptance Criteria:**
- Given a pending delivery, or a run from before the stop that sends one after it, when a person stops everything, releases it and runs `agentic resume`, then no run is made of it, no call goes out and the audit log names it as cancelled; also after a stop that could not be saved, and with no server.
- Given an interrupted run whose hand-off is held for an AI review, when a person stops everything through the server and releases it, then `agentic resume` has nothing to restart.

## Implementation Notes

- Both phases (tests, then code) are done by this builder itself, not by two subagents as the full route says: here a subagent runs only in the background. The gate between them is the same: no `src/` edit before the red run below.

### Red run

2027-01-02, unchanged `src/` at c1155a7, in this worktree with `CARGO_TARGET_DIR=~/cargo-target/s1265`:
`cargo nextest run -p am-e2e -p am-app --no-fail-fast --test schedule_loop_work --test rule_11_stop_unsaved --test stop_hold_cli`

```
     Summary [  18.428s] 47 tests run: 33 passed, 14 failed, 0 skipped
        FAIL am-e2e::rule_11_stop_unsaved a_hand_off_sent_after_the_stop_is_cancelled_unless_its_run_began_after_it
        FAIL am-e2e::rule_11_stop_unsaved a_hand_off_that_is_not_delivered_is_counted_and_cancelled
        FAIL am-app::stop_hold_cli an_unsaved_stop_with_no_server_cancels_a_hand_off_that_is_not_delivered
        FAIL am-app::stop_hold_cli stop_with_no_server_cancels_a_hand_off_that_is_not_delivered
        FAIL am-e2e::rule_11_stop_unsaved an_interrupted_run_held_for_an_ai_review_is_counted_and_cancelled
        FAIL am-e2e::rule_11_stop_unsaved the_cancel_of_a_run_held_for_an_ai_review_is_said_to_be_owed
        FAIL am-e2e::rule_11_stop_unsaved the_words_count_a_hand_off_that_is_not_delivered_until_it_is_cancelled
        FAIL am-app::stop_hold_cli stop_with_no_server_cancels_a_run_held_for_an_ai_review
        FAIL am-e2e::schedule_loop_work a_delivery_pending_at_a_stop_makes_no_run_after_the_release
        FAIL am-e2e::schedule_loop_work a_delivery_pending_at_an_unsaved_stop_makes_no_run_after_the_restart
        FAIL am-e2e::schedule_loop_work a_run_held_for_an_ai_review_at_an_unsaved_stop_is_cancelled_by_the_restart
        FAIL am-e2e::schedule_loop_work an_interrupted_run_held_for_an_ai_review_is_cancelled_by_a_stop_through_the_server
        FAIL am-e2e::schedule_loop_work the_cancel_of_a_run_held_for_an_ai_review_is_owed_by_an_unsaved_stop
        FAIL am-e2e::schedule_loop_work the_cancel_of_a_pending_delivery_is_owed_by_an_unsaved_stop

a_delivery_pending_at_a_stop_makes_no_run_after_the_release: schedule_loop_work.rs:1285:9: it was delivered
the_cancel_of_a_pending_delivery_is_owed_by_an_unsaved_stop: schedule_loop_work.rs:1351:5: its cancel is not owed
an_interrupted_run_held_for_an_ai_review_is_cancelled_by_a_stop_through_the_server: schedule_loop_work.rs:1388:5
      left: "running"
     right: "cancelled"
the_cancel_of_a_run_held_for_an_ai_review_is_owed_by_an_unsaved_stop: schedule_loop_work.rs:1404:5: its cancel is not owed
a_hand_off_that_is_not_delivered_is_counted_and_cancelled: rule_11_stop_unsaved.rs:479:5
      left: (Number(0), Number(0))
     right: (Number(0), Number(1))
an_interrupted_run_held_for_an_ai_review_is_counted_and_cancelled: rule_11_stop_unsaved.rs:595:5
      left: Null
     right: 1
stop_with_no_server_cancels_a_run_held_for_an_ai_review: stop_hold_cli.rs:903:9: saved: false
    agentic: run 01a2d2e9-e89d-7518-8566-f80535c54cb8 was not cancelled: database error: test fault: this commit fails
      left: "running"
     right: "cancelled"
stop_with_no_server_cancels_a_hand_off_that_is_not_delivered: stop_hold_cli.rs:797:5
      left: "agentic: nothing is running in …: no run is running, waiting, queued or interrupted …"
     right: "hand-off 01a2d2e9-d23a-738d-bca7-cb3f9a7e094a into inbound cancelled: it was not delivered yet …"
```

In that run `a_hand_off_sent_after_the_stop…` failed on its own rig (two active runs of one workflow). With one workflow per sender, `src/` still unchanged, it fails for its reason:

```
thread 'a_hand_off_sent_after_the_stop_is_cancelled_unless_its_run_began_after_it' panicked at crates/am-e2e/tests/trust/rule_11_stop_unsaved.rs:508:5:
      left: "pending"
     right: "cancelled"
     Summary [   2.201s] 4 tests run: 2 passed, 2 failed, 7 skipped
```

`npm test -- src/stop/StopEverything.test.tsx` in `web/`:

```
     × names the interrupted runs it cancels, whose hand-off waits for an AI review (DR-648)
Expected: "Cancels 1 interrupted run whose hand-off waits for an AI review. Nothing is deleted."
Received: "Nothing is running now. Nothing starts on its own until you release it."
      Tests  1 failed | 27 passed (28)
```

`a_driven_run_and_one_passed_on_to_a_person_are_not_cancelled_as_interrupted` passes before and after: it pins what is left as it is.

### Changes to existing tests

- `a_stop_that_cannot_be_written_holds_all_the_loop_starts` (`schedule_loop_work.rs`) asserted that a hand-off pending at an unsaved stop stays pending. The owner's answer changes that: it now asserts that it is no longer pending and that no run came of it.
- `rule_11_stop_waiting.rs`, `StopEverything.test.tsx`, `CostMeter.test.tsx`: the new field `interruptedRuns: 0` in full `StopStateDto` values.
- Added after the red run, in the review of the diff: `a_hand_off_an_ai_approves_after_the_stop_is_never_delivered`, and the banner's words for an interrupted run alone.

## Plan Change Log

- 2027-01-02: planning stopped for an owner decision (a hand-off held for an AI review could start a run after the release); answered with option B, recorded in Intent. The probe that showed it is replaced by the acceptance tests.

## Review Triage Log

### 2027-01-02 — Review pass
- By the builder on its own diff, not by a context-free reviewer; the owner's separate verify-only reviewer follows on the PR.
- verdicts: 5 findings — high 0, medium 1, low 3, false 1, maybe-false 0
- findings:
  - `[medium]` `[patch]` no test covered an AI approval that commits after the stop (`execute`, `CommitReview`) — added `a_hand_off_an_ai_approves_after_the_stop_is_never_delivered`; with the hook taken out it fails (left "delivered", right "cancelled"), with it back it passes.
  - `[low]` `[patch]` the banner would have spoken of the queue when only an interrupted run is owed — `holdWords` says each kind apart, with a test.
  - `[low]` `[patch]` a doc comment in `scheduler.rs` ran over its width — wrapped.
  - `[low]` `[reject]` `am-server/src/stop.rs`, `cancel_waiting`: when the waiting runs were cancelled and the read of the interrupted ones then fails, the answer says that both kinds are left — needs a failing read between two good ones; the answer errs towards "press Stop all again".
  - `[false]` `[reject]` `pending_hand_offs` in `agentic stop` could name a hand-off held for a person as not cancelled — the new engine test shows that it does not list a held one (0 at every commit of the review).

## Design Notes

**Which runs began before the stop.** The audit log orders it: the newest `run.created`, `run.started` or `run.resumed` of the sender against the newest `stop.set`. No migration is needed. A stop that could not be saved has no `stop.set`, so the store's hold keeps the log's newest number at that moment, in memory, as long as the hold itself.

**An interrupted run held for an AI review** is unfinished, not queued, does not wait for a person, and has a delivery with `review = 'held'` and no Inbox item for it (an escalation makes one). The writer does not know which runs are driven, so the engine picks them and asks for each run's stop; only a stop of such a run that fails under an unsaved hold is remembered by the writer and tried again with the owed cancel.

**Who is named in the audit log.** A cancel made by the stop, or owed by one that could not be saved, names the person. One made in the commit that sends or approves the hand-off after the stop names that commit's actor (the engine), with reason `stopped`.

**Edges.** A hold whose mark could not be read covers every run. An interrupted run that a person started again since the stop is not cancelled by the loop's late looks. While an unsaved stop still owes its cancel, a hand-off that a person approves in that time is cancelled too, when its run began before the stop.

## Verification

**Commands:**
- `cargo nextest run -p am-store -p am-engine -p am-server -p am-app -p am-e2e` -- expected: all pass
- `cargo clippy --all-targets -- -D warnings`, `cargo xtask check-deps`, `cargo xtask denylist`, `cargo xtask gen-types --check` -- expected: clean
- `npm test`, `npm run typecheck` in `web/` -- expected: pass

## Auto Run Result

**Summary:** Stop everything cancels every hand-off into another workflow that made no run yet, in its own transaction; one that a run from before the stop sends or an AI approves later is cancelled in that commit; an interrupted run held for an AI review is cancelled through the server too (option B). After a stop that could not be saved all of it is owed, counted and retried.

**Files changed:**
- `am-store/src/{handoff,stop_flag,stop,lib}.rs` -- the cancels, which runs began before a stop, what is owed, the counts
- `am-engine/src/scheduler.rs` -- `cancel_interrupted_report`, used by the loop and the HTTP route
- `am-server/src/stop.rs`, `am-api/src/lib.rs`, `StopStateDto.ts` -- `interruptedRuns`, the words
- `am-app/src/{run,serve,stop_hold}.rs` -- the words of `agentic stop` and the hold
- `web/src/stop/StopEverything.tsx` -- the dialog's and the banner's words

**Review:** 3 patched (1 medium, 2 low), 0 deferred, 2 rejected (reasons above). Follow-up review recommended: false; the owner's verify-only reviewer follows.

**Verification:**
- Whole workspace, `cargo nextest run --no-fail-fast`: 6134 run, 6133 passed, 1 failed: `an_owner_child_that_reads_every_file_cannot_apply_a_proposal`, `Attempt { how: "cookie", status: 0 }`, a request with no HTTP answer, in a file this story does not touch. Alone it passes.
- After the last edits, that test and `schedule_loop_work`: 27 run, 27 passed.
- clippy, check-deps, denylist, gen-types --check: clean. Web: 748 tests passed, typecheck clean.

- `/verify`: refused by the project's hook ("it runs the program "$HOME/.claude/skills/gstack/bin/gstack-checks", named by an expansion"), so skipped.

**Residual risk:** PR #433 changes `am-store/src/lib.rs`, `run.rs` and `serve.rs` too; merge and rerun when it lands.

## Finishes

- finished 2027-01-01T20:47:23Z, source aa68ae5d8862
