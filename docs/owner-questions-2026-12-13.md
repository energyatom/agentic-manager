# Overnight run, 13 Dec 2026: stopped about 03:10 IST

Stopped on your disk rule: free space fell to 32 GB (limit 40 GB). (An earlier stop at 00:10 ended when you let me free build folders.)

## Merged

- [PR 145](https://github.com/energyatom/agentic-manager/pull/145): story 4.3, Budget asks and schedule resume.
- [PR 149](https://github.com/energyatom/agentic-manager/pull/149): your PR 145 answers, with the AD-15 exception.
- [PR 151](https://github.com/energyatom/agentic-manager/pull/151): only one commit gate at a time in the worktree build dir.

## Waiting on you, in merge order (nothing is stacked)

1. [PR 152](https://github.com/energyatom/agentic-manager/pull/152): story 4.4, Stop holds across restarts. CI green. Has questions.
2. [PR 153](https://github.com/energyatom/agentic-manager/pull/153): story 4.30, closing a leftover Review item. CI was still running. Has questions. It and PR 152 both use migration 0036, so the second to merge moves to 0037.
3. [PR 154](https://github.com/energyatom/agentic-manager/pull/154): register cleanup, no questions. CI was still running; I did not merge it after stopping. Then close DR-252 once PR 152 is in.
4. PR 150: this report.

## Owner questions

### PR 152 (story 4.4): all built the conservative way; my recommendation in italics

1. Nothing starts on its own while Stop holds. *Confirm.*
2. `agentic resume` starts no queued run during the hold. *Confirm.*
3. Fires due during the hold are skipped, not caught up. *Confirm.*
4. Trigger starts during the hold are dropped, not queued. *Confirm; 4.15 tests it.*
5. Release resumes no schedule; each one is resumed by you. *Confirm.*
6. The CLI token cannot release until 9.6, so while `agentic serve` runs only a browser session can, and there is no release button yet. *Accept; the button is owed to Sally.*
7. Release asks you to type `release`. *Accept.*
8. `agentic stop` cannot set the flag while a non-serve process holds the project; it says so and exits 1. *Accept.*
9. A manual run queued through the server during the hold stays queued until release. *Accept for v0.1.*
10. Route names `/api/v1/stop` and `/api/v1/stop/release`. *Accept.*
11. DR-250: a second Ctrl-C still does nothing until the stop reaches a safe point. *Keep for v0.1.*

### PR 153 (story 4.30)

12. A review refusal does not close the leftover item by itself; only you close it. *Keep.*
13. A tainted leftover closes without typing its id. A close releases and approves nothing. *Keep.*

## Looks wrong

- **A commit gate built into the main shared cache.** At 03:07 the planning agent ran the report write and its documents-only commit as one command. The Claude hook did not treat it as that exempt commit and ran `just check` for the main checkout. It took no lock, and free space fell to 32 GB. I stopped the agent; its drafts, never written, are recovered below. Fix to consider: the hook should refuse a command it cannot place, not build.
- **Free space then read 229 GB.** I deleted nothing after your approved three folders, and I don't know what freed it.
- **Second builder not run:** 43 GiB was free and a new dir takes about 39 GiB. `agentic-worktrees-2` was never created. A second builder also needs a hook change: both gates use one dir.
- Sizes: `agentic-manager` 217 GiB, `agentic-worktrees` 39 GiB.
- Two `stop_cli` test child processes (pids 47287, 47289) have run for over a day.
- From PR 151's review, not fixed: killing a gate's parent frees the lock while the build goes on; non-UTF-8 gate output may crash the Claude hook and let the commit through (read, not reproduced).
- The planning agent reports that in 4.5, catch-up `all` behaves like `once` (against AD-18). Not verified by me.

## Draft plans for the next epic-4 stories (proposals only)

Drafted 13 Dec by a planning agent (Sofia/Winston hats) for 4.31, 4.5, 4.6, 4.16, 4.7 and 4.8, in that order (4.4 is PR 152, 4.30 is being built). Nothing here changes an AD, a ticket or code; a ticket change below is a proposal for Sofia once you answer. Sizes are rough, code and tests apart. Builds stay one at a time (the one-builder rule for the worktree target dir), so "parallel" below means the code would not collide, not two builders at once. Its questions are numbered Q2 to Q22, apart from the PR questions above, and need no answer until a story is built. Nobody has reviewed these drafts, and the planning agent was stopped just as it wrote them.

### 4.31 Call and step caps have safe defaults that are on (ready now: 4.2 and 4.3 merged)

- **Builds:** cap config keys with defaults that are on, so a $0 local loop stops with a Budget ask (DR-324, must close); also DR-327 (a large Raise once needs the amount retyped), which the register targets here but the ticket text does not carry yet.
- **What the code says:** the call and step caps from 4.2 are money caps (`CapScope::Call`/`Step` in `crates/am-store/src/budget.rs`, micro-units; `Budgets::call_caps` sets both to `None`). At $0 a money cap never trips. Count caps per attempt already exist and are on by default: `limits: { iterations: 8, tool_calls: 20, wall_clock: 600 s }` (`am-config` `StepLimits`, `am-engine/src/run.rs` `Limits`). They end the attempt with a Failure item, not a Budget ask. The ticket says "these caps are counts", so it needs new count scopes.
- **Approach (if Q2 is (b)):** `am-config` (`kinds.rs`, `entities.rs`): a workflow `caps: { max_calls_per_run, max_steps_per_run }`, with defaults when absent. `am-store` `budget.rs`: two count scopes checked in the same writer reserve check, counted from `model_calls` and step-attempt rows, so no migration; a breach raises the existing Budget ask with words naming the scope. `am-engine` `run.rs` passes the counts. DR-327: `am-api` (`raiseToMicro` request) and `am-server` `confirm.rs` add a retyped amount that must match, then `xtask gen-types`.
- **Size:** about 800 to 1,100 lines of code and 900 lines of tests. No split.
- **Dependencies and parallel:** none open. It touches am-config, budget.rs and run.rs, and none of the next five stories edits those files.
- **Q2 (budget; AD change). What do "call" and "step" caps count?** (a) money per call and step (no use at $0); (b) counts: model calls per run and step attempts per run, in the writer's reserve check, with a Budget ask on a breach; (c) both. Conservative: (b), with the money keys left absent. **Recommend (b).** AD-9 lists money scopes only, so Winston adds a "count scopes" sentence first in a documents-only PR.
- **Q3 (budget). Default values.** Conservative: 200 model calls and 50 step attempts per run, the same for manual and scheduled runs. Allowed range: 1 to 10,000 calls and 1 to 1,000 attempts. The plan checks that each default is at least 4 times the golden run's measured peak (F1 has 5 steps, one fan-out and `max_returns: 2`). **Recommend these values.**
- **Q4 (budget). Can a count breach be raised?** Conservative: the Budget ask offers Raise once for this run only (UI class, confirm token, DR-327 retype) and Leave stopped. **Recommend this.**
- **Q5 (permissions; dependency order).** `am-config::is_widening` does not exist yet; story 4.17 builds it later. Proposal, import, Assistant and UI paths also do not exist yet, so the verify line "on each of the seven paths" cannot pass in 4.31. Conservative: 4.31 adds a pure function `cap_change_widens(old, new)`, where raising a cap or removing a configured key whose default is higher is widening and lowering is not, with unit tests. Sofia moves the seven-path cases into 4.17's ticket. **Recommend this,** as a ticket restatement by Sofia.
- **Q6 (money). DR-327's "larger than the cap it replaces".** Read literally, this covers every Raise, because a Raise always sets a higher cap. Conservative: every Raise once needs the amount retyped, with the second field required to match. **Recommend the literal reading.** Sofia adds DR-327 to 4.31's ticket text.

### 4.5 Catch-up after sleep (after 4.4, PR 152)

- **Builds:** the catch-up policies from persisted state, catch-up runs with origin catch-up, and DST tests in Asia/Kolkata and one DST zone.
- **What the code says:** 4.1 already built most of this. `am-engine/src/scheduler.rs` has `due()` with the once/skip/all policies, a `catch_up_skip` skip record, and skip-while-held; `am-store` `schedule.rs` `resume` computes the next fire from now, so a resumed schedule has no catch-up. Gaps: (1) under `all`, the second missed fire meets the first catch-up run still going, gets `RunStarted::Busy` and is skipped as `unfinished_run`, so `all` behaves like `once`; (2) skip records only the first missed time, not each missed fire; (3) runs record origin `scheduled`; (4) `ScheduleLoop` has no wall-clock jump log (the older `Scheduler::run` has one); (5) there are no DST tests.
- **Approach:** in `scheduler.rs`, `all` fires start queued runs (`RunStartRequest` gains a catch-up variant, in `am-domain/src/run_driver.rs`), and skip writes one `SkipFire` per missed time. `am-store`: a new origin `catch_up` plus one helper, `is_scheduled_origin`, that replaces the `== ORIGIN_SCHEDULED` checks (`am-store/src/lib.rs:2294`, `am-engine/src/run.rs:993`). `budget.rs` `run_cap` already gives any non-manual run the lower cap. Tests go in `am-engine/tests/` and `crates/am-e2e/tests/trust/schedule_catch_up_*.rs`, using FakeClock.
- **Size:** about 350 lines of code and 700 lines of tests.
- **Dependencies and parallel:** it waits on 4.4's merge and your answer to 4.4's default (3) (fires during a hold are skipped and not caught up), which 4.5 follows. Its code does not collide with 4.31's.
- **Q7 (budget). `all` after a long sleep.** A daily schedule asleep for 30 days would queue 30 runs. Conservative: queue them in order behind each other; a run that is interrupted still blocks, with the DR-241 notice; at most 10 catch-up runs per schedule per wake, and the rest are skipped and logged by time. **Recommend the bound of 10.** This needs no AD change, plus a register row.
- **Q8 (budget). Origin `catch_up` or `scheduled`.** AD-18 says scheduled runs record `origin=scheduled`, which selects the scheduled caps; the ticket says catch-up runs record origin catch-up. Conservative: a new `catch_up` origin that every scheduled check treats as scheduled (lower cap, Busy, Stop), with a test listing every origin comparison. **Recommend this.** Winston adds a one-line AD-18 note in the same documents-only pass.

### 4.6 Confined paths and the capped extract child (after 4.5; takes DR-057)

- **Builds:** the `DocExtractor` port, and an `agentic __extract` child that takes bytes over stdio. Readers: text decoding with encoding_rs, a PDF's text layer with pdf_oxide, xlsx rows with calamine, csv rows, and zip expansion. Each enforces size, page, expansion and time caps and returns text or a worded refusal. Also the RULE-14 suite and 4 fuzz targets with a nightly job. `WorkspacePath` and confinement already exist (`am-domain/src/workspace.rs`, `am-tools`). This story hardens them and takes DR-057 (`is_config_bearing` and the hardlink refusal at access time).
- **Approach:** `am-domain`: the `DocExtractor` port and refusal types. `am-extract` (empty today): the readers and the child protocol. `am-app`: the hidden `__extract` entry and the launch, with a scrubbed environment, stdio only, its own cwd, and the reuse of process-wrap. Tests: `crates/am-e2e/tests/trust/rule_14_*.rs` (traversal, absolute path, symlink, hardlink, oversize, zip bomb, page cap, time cap, engine stays up, Windows-1252 file, scanned PDF giving "no text layer"). Nothing calls the child yet: 12.22 wires the seat's `text_fallback` and 4.7 wires PDFs; until 4.16 it runs unsandboxed on macOS.
- **Size:** about 2,400 to 2,800 lines of code and 1,600 lines of tests. Below the stop point. If the plan's estimate passes 3,500, split into 4.6a (paths, child, caps, text and PDF, RULE-14) and 4.6b (xlsx and csv rows, zip, fuzz and the nightly job).
- **Dependencies and parallel:** no code dependency on 4.5 (the order is only the lane rule about the CLI command table). Its code does not collide with 4.31's or 4.5's.
- **Q9 (new dependencies).** This is the first link of five Stack-pinned crates: pdf_oxide 0.3.78, calamine 0.38.0, zip 9.6.1, csv 1.4.0 and encoding_rs 0.8.44. They are pinned in the Stack, so this is not an AD change. Conservative: exact pins, `default-features = false`, crate notes for the three pre-1.0 crates written first, and a cargo-deny/audit pass. If a pin fails audit, the build stops and asks instead of bumping it. **Recommend approval as pinned.**
- **Q10 (dependency licence; CI cost). Fuzzing.** cargo-fuzz needs nightly Rust and `libfuzzer-sys`, whose bundled libFuzzer licence (LLVM) is not on the allow-list; it is never linked into a shipped binary. Conservative: a fuzz crate at `crates/am-extract/fuzz/`, outside the workspace (no new top-level folder); nightly Rust only in that job; an Ubuntu runner (cheaper than macOS); 4 targets × 5 min each night. **Recommend approving `libfuzzer-sys` for the fuzz-only crate** as a recorded owner exception in deny.toml.
- **Q11 (security). Cap values.** Conservative values, as constants and not config, so they need no widening classification: 50 MiB input; 500 PDF pages; zip at most 10,000 entries, 200 MiB expanded, 100:1 ratio, no nested archives, and no symlink, encrypted or non-enclosed entries; 30 s per parse; 1 MiB text out (matching 4.21's row bound). **Recommend these.**

### 4.16 Parser child runs inside the macOS App Sandbox (after 4.6)

- **Builds:** `xtask sign-helpers` (an ad hoc-signed copy `Contents/MacOS/agentic-extract` whose entitlements are exactly `com.apple.security.app-sandbox`). `am-extract` launches from the path am-app gives it. A sandbox self-test runs at server start and in a new `agentic doctor --sandbox`; no story has built `doctor` yet. If the self-test fails, extraction fails closed with the Doctor sentence from the ticket. On non-macOS it reports "not supported on this platform yet" (AD-47).
- **Approach:** `xtask/src/sign.rs` plus an entitlements file under `xtask/`; `am-app` (a `doctor` command, the self-test, the helper path under `#[cfg(target_os = "macos")]`); tests in `crates/am-e2e/tests/trust/sandbox_extract_*.rs`, run on CI's macos-15 job and skipped with a named reason elsewhere.
- **Size:** about 900 lines of code and 600 lines of tests.
- **Dependencies and parallel:** it builds on 4.6's child. Its code does not collide with 4.31's.
- **Q12 (security; dependency order). The "Run parsers without OS isolation" override.** The ticket makes it widening, which needs 4.17's classifier, and 4.17 builds later. Conservative: 4.16 ships fail-closed only, with no override; the override lands with or after 4.17. **Recommend this,** as a ticket restatement by Sofia.
- **Q13 (security). Signing risk.** Developer ID waits on your Apple account (criterion 8). A sandboxed command-line tool may also need an embedded Info.plist (a linker `-sectcreate` section, which the main `agentic` binary would carry too). Conservative: step one of the story is a probe on CI's macOS runner. If ad hoc signing plus the entitlement does not isolate the helper, the build stops for a REPLAN, and no entitlement or test is relaxed. **Recommend the probe first, and allow the embedded plist if needed,** because it adds no entitlement.
- **Q14 (permissions). A self-test failure at `agentic serve`.** Conservative: serve still starts; the text fallback and imports refuse with the Doctor sentence; one notice per start. **Recommend this.**

### 4.7 Local Repository core: drop folders loaded once, cleaned after the load (after 4.6, 4.16)

- **Builds:** the Connector, Source and SourceState ports; `sources/<id>.yaml` of type local-repository; the load run kind; claiming a file through `processed_files`; text records and content-addressed file records; delete, archive or keep only after the load commits; crash-retry once; Failure items; the notify watcher plus a periodic rescan (notify is already in the graph); a per-step cursor; the untrusted fence and taint; a native file part or a refusal with zero bytes; the rule_08 drop-folder case; and the API fields for files waiting and the last load.
- **Crates:** am-domain, am-config (a new Source kind), am-store (a migration with load runs, `processed_files`, records, `source_items` and cursors), am-connectors (empty today), am-engine, am-app, am-api/am-server.
- **Size:** about 4,500 to 5,500 lines of code and 2,500 lines of tests. That is past the ~4,000 stop point, so a split is proposed (Q17).
- **Dependencies and parallel:** after 4.6 and 4.16 (PDF text through the child), plus 3.5 and 2.9 (merged). Its code does not collide with 4.31's.
- **Q15 (data deletion). Default cleanup.** The ticket's default is `delete` after commit. A text file becomes decoded text, so its original bytes are gone; other files keep a byte-exact copy. Conservative: delete only after commit, as ticketed, with only the sha256 of a text file's original bytes kept, and `archive` available per Source. **Recommend keeping `delete` as the default; please confirm.**
- **Q16 (data deletion). Retention of records.** The copies under `.agentic/records/` grow without a limit, and v0.1 has no tool that deletes them. Conservative: nothing deletes them in v0.1, plus a register row for a later retention story. **Recommend this.**
- **Q17 (split).** 4.7a "Drop folders load once and clean up after the load": ports, Source file, load run, claim, records, cleanup, crash-retry, Failure items, watcher; about 2,600 lines of code. 4.7b "A step reads new drop-folder records, fenced and tainted": cursor, fence and taint, file part or refusal, rule_08, API; about 1,900 lines of code. 4.19 and 4.8 would then wait on 4.7b. **Recommend the split** (a ticket change for Sofia).
- **Q18 (security; disk). Size cap per drop file.** Conservative: 100 MiB, as a constant; a file over it stays in place with a Failure item. **Recommend this.**
- **Q19 (security). A cloud model reading a drop-folder file.** The two-step confirmation guards linked folders; a drop folder is not a link. Conservative: a file record reaches a non-local Account's model only after the same two-step confirmation, recorded per Source; until then it gets the worded refusal with zero bytes sent. **Recommend this.** If you agree, Winston adds an AD-30/AD-31 sentence.

### 4.8 External-effect calls wait for your approval (after 4.7, 3.23; closes DR-139's remaining part)

- **Builds:** ToolGate turns an external-effect call into an Approval item holding the tool, host, exact arguments, size and first record. Approve once is UI class with the confirm token from 4.3 (`am-server/src/confirm.rs`) and runs exactly the stored bytes. Deny returns a tool error. After a restart, a pending call goes back to the Inbox and is never replayed. Also a CI test that no built-in manifest is external-effect, the `propose_change` manifest registered as local-write, and a test-only external-effect tool in am-testkit. RULE-10 is written first.
- **Approach:** `am-engine` `toolgate.rs` (line 679 refuses external effects today) and `run.rs` (the attempt waits as waiting_human); `am-store` (a migration for the stored payload, approval states and sent marks); `am-server`/`am-api` (the Approve and Deny route, then gen-types); `am-app/src/gate.rs` ("Approve it in the app"; Deny in the terminal); `crates/am-e2e/tests/trust/rule_10_*.rs`.
- **Size:** about 1,800 lines of code and 1,400 lines of tests.
- **Dependencies and parallel:** its code is independent of 4.6, 4.16 and 4.7; the dependency on 4.7 is only lane order. Moving it right after 4.5 would be a reorder for Sofia. Its code does not collide with 4.31's except for the store migration number.
- **Q20 (security). An approved call whose send is uncertain after a crash.** Conservative: it goes back to the Inbox for a fresh approval only when the journal proves it was never sent. If the send is uncertain, it becomes a Failure item "may have run once; not retried", with no approve path (the same rule as AD-9's stop release). **Recommend this.**
- **Q21 (security). Waiting.** Conservative: while an Approval is pending, the attempt waits as waiting_human with its wall-clock cap paused; the item never expires in v1; Stop everything closes it as "run cancelled" (4.4). **Recommend this.**
- **Q22 (security). An approval display that redaction would change.** If the arguments hold a secret-shaped value, the payload you see would differ from the one that runs. Conservative: such a call is refused with a tool error and is never shown redacted for approval. **Recommend this.**

### Looks wrong (from this planning pass)

- 4.31: its ticket says the caps are counts, but 4.2 built them as money caps, which cannot stop a $0 loop (Q2). It also cites `is_widening`, which 4.17 builds later (Q5). 4.16's override has the same order problem (Q12).
- DR-327 targets 4.31, but 4.31's ticket text does not mention it.
- 4.5: most of it is already built. Under `all`, the second missed fire is skipped as "unfinished run" instead of queued, so `all` behaves like `once` (a bug against AD-18).
- 4.8 waits on 4.7 only for lane order; it could build earlier.
