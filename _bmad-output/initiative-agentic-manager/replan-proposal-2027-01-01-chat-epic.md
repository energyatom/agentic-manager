# Proposal: a new epic 13, "Chat with your team", between epics 5 and 6

**Status: proposal of 2027-01-01, by Sofia, from the owner's handover of the same day. The owner decides. Nothing here is applied:** the PRD, the initiative, the architecture, the UX documents and every existing ticket are unchanged.

**Already approved by the owner:** the trial (spike 5.71) and planning this epic. **Not approved:** building it, or any change listed below. The owner reads the trial report first and says go, change or stop.

**Recommendation:** approve the epic's place and contents now, so planning can go on. Decide the changes to the plan together with the trial report, because the report may change them.

## Goal

The owner opens the app, picks an AI seat, types, and watches the answer arrive. The chat is kept, its cost is known, and it can be stopped or erased. One person, one Mac, one organization.

## What the first release contains

| | Contents |
|---|---|
| **Talking** | Start a chat with any AI seat, also from its Agent card. The reply shows as it is written, with Stop. |
| **Keeping** | Chats are kept, named by topic with the seat's name shown. They can be searched and pinned. |
| **Cost** | Each chat shows its cost. It counts under the same caps as other work. |
| **Erasing** | Erasing a chat removes its text and keeps its cost record. |
| **Home** | Chat is the home screen. The org chart is one click away, under Team. |
| **Sidebar** | New chat, Search, Chief of staff, Team, Inbox, Workflows, Activity, pinned chats, projects, recent chats and the week's cost. An item shows only once its page exists. |
| **Ready for more people** | Every chat has an owner and is private. Every message records its author. Every approval names a person. |

## What waits

| Later | When |
|---|---|
| The Chief of staff starts workflows and reports back in chat | After epic 6, which brings the run view and the Inbox |
| Creating seats and teams by chatting | With epic 8 |
| App lock with a local profile, and the anonymous weekly count | After basic chat, before v1.0 |
| Linked people, online accounts and the sync service | v2.0 |

## Rules that do not bend

- The owner's standing rules apply: tests first, all required checks green, and a stop for money, user data, security and AD changes.
- No chat call avoids the spend caps or Stop everything, whether the stop was saved or not.
- No trust test is loosened to make chat fit.
- No chat work runs on a real project until its migration, if it has one, is reviewed and merged.
- Every message works with a free local model. No key is needed and no paid provider is pre-selected (RULE-20).

## Story slices (headings only)

Tickets, sizes and ids come after the trial report, from its estimate. The order may change with it.

1. Where chats are stored, with an owner and an author
2. One message, one reply: charged, capped and stoppable
3. The reply shows as it is written
4. The chat page, with Stop and restart
5. The cost of each chat
6. Erase a chat
7. Chat list, names, pins and search
8. Talk to a seat from its Agent card
9. Chat becomes home, and the new sidebar
10. Refactor sweep and the architect's check
11. End to end and design QA

Slices 1, 2, 3 and 6 touch user data, money, Stop everything or a private channel, so each gets a separate verify-only reviewer.

## What it depends on

- **Trial 5.71:** the owner's "go". Its answers (a) to (e) settle how a chat is charged, where its text lives and what erasing can reach.
- **Epic 4:** the Assistant's spend path (4.2) and the private channel (4.3).
- **Epic 5:** the whole epic closed, with 5.13 built to leave room for chat.
- **Question 1 below** is decided (2027-01-01): an ordinary seat from the Specialist template.
- **Later, not now:** Sally's sidebar and home screen, from the owner's mock-up. Winston's AD changes, from the trial report.

## Changes proposed, not applied

| Where | Today | Proposed |
|---|---|---|
| **PRD, "Deferred to v1.x"**, and the same line in the initiative | "a free chat window with a seat outside the Inbox" waits for v1.x | Taken off the list. Chat with a seat becomes a v1 requirement with its own number. |
| **PRD RULE-1** | A new concept needs the owner's approval | "Chat" is added as a concept. The trial approves it only to try. |
| **Epic table** | Epic 6 follows epic 5 | Epic 13 stands between them. Table order is build order, so its high id does no harm. |
| **Epic 6's `after`** | Epics 3, 4 and 5 | Epic 13 is added: home screen, sidebar and shortcuts. |
| **5.13** | Waits on 5.12 only | Held until the owner has answered the trial report. 5.18 goes first if the report is late. This is an order for the build agent and the ticket is unchanged. |
| **EXPERIENCE.md** (Sally) | "The org chart is home." | Chat is home, and the org chart is under Team. |
| **AGENTS.md** | "the ad-hoc feature is 'Ask a seat'" | Names chat instead, if question 3 is a yes. |

### Stories that overlap, so that each thing is built once

| Story | Today | Proposed |
|---|---|---|
| **8.1** Ask a question and see the query | Builds the Assistant's panel, streamed answers and the query tool | Uses epic 13's streaming, message view and Stop. Keeps what is its own: the ⌘J panel, the query tool, its read-only connection and the query shown. |
| **8.3** Citations, run explanations and low confidence | Also builds saved history | Uses epic 13's saved history. Keeps citations, explanations and low confidence. Each conversation still keeps its untrusted mark (AD-34). |
| **10.6** Ask a seat | An Inbox thread to any seat | Dropped, if question 3 is a yes. Chat gives the question and the answer. **One thing is lost at first:** 10.6's answers may cite rows and runs, and the first chat has no tools. |
| **9.18** | Its answer run also serves 10.6 | Stays, for seats that ask each other. |

### With the scope proposal of 30 December

That proposal moves dashboards, the Developer hat, dry-run and Ask a seat to v1.x and is still unanswered. Chat changes only its fourth row: 10.6 would be replaced, not postponed. 10.7 then waits on 10.4, as that proposal already says. If the owner keeps the Developer hat, 10.7 waits on 10.5 instead. The other three rows stand as written.

## What it costs the plan

- **v0.2 comes later,** by the length of this epic, because epic 6 is v0.2. I have no estimate yet; the trial report gives one.
- **Holding 5.13 delays other work.** 6.1, one story each in epics 7 and 9, and two in epic 12 wait on it, and so does the close of epic 5. Building 5.18 first fills one slot only.

## Conflicts found with the plan and the code

**With rules, so the owner decides**

1. **Anonymous weekly count.** RULE-5 says "no telemetry", and AGENTS.md forbids a telemetry host. A count that is sent out needs that rule changed, even if it can be turned off.
2. **Linked people, online accounts and sync.** RULE-6 says one user and loopback only in v1. It is no conflict while this stays in v2.0. Owner and author fields alone do not break it.
3. **"Chief of staff".** AGENTS.md and the initiative say never to give a template that name; the role is called Coordinator. As a sidebar item it needs either an exception or the seat's own name.
4. **Erasing.** Today's prompt and reply tables can never be deleted, so chat text must not go there. Backups made before an erase may still hold the text. The trial reports what remains.

**With architecture decisions, for Winston after the report**

5. **AD-7** (migrations) and **AD-35** (who owns what): chats have no place yet. The project's database is at version 58, and the trial uses a file of its own.
6. **AD-8** (run journal): a chat message makes no run, so nothing resumes or settles it after a crash.
7. **AD-9** (spend): the Assistant's path checks only the single-call cap and the company week, and its row names no seat, Account or model. A chat could not count under its seat's cap or show under its seat. That path also lacks 12.38's rule, so above a cap a free local model is refused too.
8. **AD-14** (one API, one event stream): run replies are not streamed to the page at all today. The private channel carries only confirm tokens, and has no replay.
9. **AD-20** (Stop everything): it stops runs, and a chat call has none. Chat needs its own link to Stop.
10. **AD-27** (prompt order): it has no place for a chat's earlier messages. They must keep any untrusted mark, and a chat too long for the model is refused, never cut.
11. **AD-34** (the Assistant): its conversations are kept in the project's database. If chats stay in their own file, saved history cannot be shared with 8.3 as it stands.

**With the screens, for Sally**

12. **Sidebar.** The handover's list leaves out Tables, Connectors, Dashboards, Models & Costs, Settings, the Teams list and the Doctor line. All are in EXPERIENCE.md, and some are already built. They need a place.
13. **Shortcuts.** ⌘1 to ⌘9 are all taken, with ⌘1 on the org chart as home.
14. **Two names.** "Activity" has no page; the nearest is Runs. "Projects" already means a company's folder in this app, so a group of chats needs another word.

**In the handover itself**

15. It calls the trial 5.70. That id was used and dropped, so the trial is **5.71**.

## Questions for the owner

**1. Is there a Personal assistant seat for everyday questions?** **Decided on 2027-01-01: A.** The owner left this one to the manager, who chose A. Questions 2 and 3 stay open.
- A. Yes, as an ordinary seat made from the existing Specialist template, with a local model where there is one. **Recommended:** no new concept and no new kind of permission.
- B. Yes, as a new built-in kind of seat. This adds a template and needs changes to the PRD and the architecture.
- C. No. The owner chats only with the seats of the organization.

**2. May the Chief of staff start saved workflows only, at first, after the owner presses Run?** Needed before epic 6 ends.
- A. Yes. **Recommended:** it is the rule the plan already has for the Assistant (8.7), and nothing starts by itself.
- B. It may also put together new workflows. This should wait for epic 8's proposals.

**3. Do dashboards, the Developer hat and dry-run move to v1.x, and does chat replace Ask a seat?** Needed before epic 8 starts.
- A. Yes to both. **Recommended.**
- B. Move the three, and keep Ask a seat as well. The owner then has two ways to ask a seat, against RULE-1's "one obvious way".
- C. Move nothing.

## If the answer to the trial is stop

Epic 13 is not created, 5.13 is built as written, and epic 6 follows epic 5 as today. Ask a seat and stories 8.1 and 8.3 stay as they are.
