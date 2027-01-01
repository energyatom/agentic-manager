# Live chat trial report (spike 5.71)

2027-01-02. Branch `spike/live-chat`, commit cc332a5 on base ec96e7e: local only, never pushed, never merged. This report approves nothing for release.

**Answer so far: yes, it works on fake models and test servers, but six blockers stand before a real build. Status of the owner check: NOT DONE. It is the owner's (15 min, at most USD 1), so the trial has not passed yet.**

**Built:** a page `/chat` where a person writes to one AI seat and the reply arrives live, with Stop, its cost and Erase. About 2,000 lines of code and 1,100 of tests and test support.

## Results

| Test | Result |
|---|---|
| 1 Live, 2 Stop, 4 Cost, 5 Erase, 6 Stop everything | Pass, in Rust and in the browser |
| 3 Restart | Pass, in Rust only: the runtime is dropped mid-reply, not a killed process |
| 7 Nothing else broke | Pass. `just check`: 6,056 Rust tests on the base, 6,080 on the branch, 730 vitest on both. `just web-e2e` on installed Chrome: 216 of 216, then 220 of 220. The base's app (its test server, with a fake Keychain and network) opens a project the branch used, still at version 58. No chat text is in the project's database |

- **Existing test changed:** `route_table.rs` lists six more routes; nothing loosened. No trust test was edited.
- **Flaky timeout:** the first commit was refused when `config_reload_outside_edit_waits_for_reload_on_a_real_store` saw no event in 10 s. It passed alone and in the one rerun.
- **`/verify`:** build and lint pass. It ran no tests (769 files, its limit is 300). Its gstack upgrade and telemetry questions are left unanswered.
- **Red-run gaps:** the page was drafted before its valid red run, because the first browser red run failed at the sign-in page. Eleven of the 12 `live_chat` tests were red only as compile errors. The twelfth (an `agentic stop` ends a reply) and the three chat-file tests have no red run.

## Answers

**(a) Direct call or hidden run? A direct call, with a chat spend table of its own.** The table would hold seat, Account and model, and count in the seat's caps. Cost: one migration and a change to the cap sums. A hidden run per message would give caps and attribution at once, but puts the text in `prompt_parts`, which can never be erased.

Today each message is reserved, sent, then settled once, in i64 micro-units with the rate snapshot, and the company week is checked atomically. But chat escapes the seat's week and month caps and workflow caps, and its cost shows under no seat, Account or model. The seat's `per_run` limits one message, never a whole chat. With neither `per_run` nor a company week cap, chat has no money cap.

**(b) A reservation left open by a stop mid-reply** stays open until the next start. Then the reply is marked interrupted, the reservation is settled in full and nothing is sent again. Gaps:
- A kill after the reserve but before the send is also charged in full, as there is no "sent" mark.
- A settlement that fails on a reply that did end is never retried.
- If `chat.db` is lost or cannot be opened, its reservations stay open. The project still opens, without chats.

**(c) Keep a file of its own.** It is owner-only (0600), has its own migrations and can be erased without touching the append-only project database. Where erased text can remain:

| Place | Own file | In the project's database |
|---|---|---|
| File and write-ahead log | None: overwritten and truncated, tested by byte search | The same work, on a database that keeps its other text for good |
| Pre-migration copies | Any made by a future chat migration (three newest kept) | Every project migration's copies |
| Daily backups (AD-7; not built yet) | None unless chat is added | Up to 14 copies |
| Mac backups and snapshots, the provider's records | Yes | Yes |

**(d) ADs that would change** (proposed words, for Winston and the owner):

| AD | Proposed |
|---|---|
| AD-7, AD-35 | "Chats live in a third database with its own migrations. Erasing a chat also removes it from every backup the app keeps." |
| AD-8 | "A chat call is not journaled. It is never sent again after a restart." |
| AD-9 | "Chat spend names its seat, Account and model, counts in the seat's and company's caps, and records when it was sent. Free local use above a cap follows story 12.38." |
| AD-10 | "A chat message carries its taint at rest and into every later prompt." |
| AD-14 | "Live chat text is a private frame to the asking session, without seq or replay." |
| AD-20 | "A chat reply is in the cancellation tree, and the writer refuses a chat reserve while Stop everything holds." |
| AD-27 | "A chat prompt is the seat's instructions, goal, backstory, the Today line, earlier messages, then the new one." |
| Audit rule | "Sending, stopping and erasing a chat each leave an audit entry, without the text." |

**(e) Estimate for a first release** (a judgement from the trial's size, not a measurement):

| Story | Code | Tests |
|---|---|---|
| 1. Chat file, taint, audit entries, backups, erase (B3, B5) | 550 | 650 |
| 2. Chat spend table, seat caps, sent mark, stop in the writer (B1, B2) | 800 | 1,000 |
| 3. Engine: prompt, recovery, limits, journaled destination, 12.38's rule (B4, B6) | 700 | 850 |
| 4. Routes and live text, several tabs | 350 | 450 |
| 5. The page, with Markdown | 500 | 600 |
| **Total** | **2,900** | **3,550** |

## Independent review

**Blockers for a real build**
- **B1:** seat caps and spend attribution.
- **B2:** the stop is not checked inside the writer's reserve. The chat registers its cancel first and asks both stops before and after the reserve, but no test forces that race.
- **B3, erase race:** a send reads the history, then plans, then saves. An erase in that gap succeeds, yet the erased text still goes to the model. Refuse erase while the seat has a live reply.
- **B4:** recover every open chat reservation. A reply whose final save fails stays "writing" until a restart: erase is refused, and the page keeps Send off.
- **B5:** a taint column before any tools, attachments or knowledge; audit entries without text; a backup policy that honours erase.
- **B6:** per-Account limits, journaling the destination, and 12.38's free-local rule.

**What holds:** live text goes only to the asking session, never to the EventLog, `prompt_parts`, `turn_replies` or `audit_log`. All of that session's sockets get it; only confirm tokens go to the latest one, which corrects the trial's brief. Replies are shown as plain text and go back to the model as `AssistantText`, never as an `Instruction`. There are no tools, new config fields, telemetry or keys in files.

**Lows**
- A tab signed in separately gets no live text and can stay on "Writing…".
- Replies are stored unredacted (redacted when shown) and sent again as history.
- Each piece redacts the whole reply again, so the work grows with the square of its length.
- Stop all's count leaves out chats.
- No test covers the file's mode or two tabs.

## Other shortcuts

- **Prompt:** skills, CEO goals, guidance, reference files and links are left out. A cloud model's window is checked only when the capabilities file holds it. The window check starts from the Account probe's prompt mark, as `run.rs` may not name its own.
- **Chats:** one per seat, one reply at a time, no fallback model. A kill loses the text of the reply in progress.
- **Above a cap,** a free local model is refused too.
- **Live channel:** private frames have no queue limit.
- **Page:** opening `/chat` by address asks for a pairing code first, as every page does. A held project opens on its held page. Markdown was out of scope. The browser tests never reload the page.
- **Code:** `PER_CALL_LIMIT` was made public, its value unchanged.

**Next:** the owner does the check, then records go, change or stop in the epic's Notes.
