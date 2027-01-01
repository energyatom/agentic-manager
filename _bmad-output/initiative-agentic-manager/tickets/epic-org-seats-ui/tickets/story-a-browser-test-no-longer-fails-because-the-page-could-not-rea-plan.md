---
title: 'The flake "Could not reach the local server" is traced, and a failing test names the request'
type: chore
ticket: '58'
created: '2027-01-01'
status: built
baseline_revision: '7b36b78'
route: oneshot
route_source: auto
risk: medium
context: ['{project-root}/AGENTS.md', '{project-root}/docs/owner-standing-rules.md']
source_seal: 3ab4145ac8ee6f205c48f24200f1c2a14575f6aeea854c8c1458ff01a454aaca
---

<intent-contract>

## Intent

**Problem:** On a busy Mac a browser test sometimes fails because the page says "Could not reach the local server." while the server runs (DR-526). Nothing records which request failed or why.

**Approach:** Find the cause and fix it where it is. No retry, skip, quarantine, added wait or longer limit. If the cause is not found, say what was tried, leave logging that names the failed request, and keep DR-526 open.

</intent-contract>

## Outcome

**The cause is not found.** The flake was seen once more, in 1 of 5,810 runs of the two named flows, and not again. This story adds the logging and its tests; DR-526 stays open. No file under `crates/` or `web/src` changes.

## What is known

- **Which request.** In story 5.48's sighting and in the new one the words stand in the card's "Tools & connectors" with "Try again", while the rest of the card is still drawn and the toast says "Changed Skills.". Only a failed `GET /api/v1/seats/d1-e1/access` in `web/src/sheet/AccessSection.tsx` (`refresh`, `unread`) gives that page: the read after a saved change. The third test of `lost-request.spec.ts` makes the same page by losing that one request.
- **What the page saw.** `fetch` rejected. `createApi` (`web/src/api/client.ts`) catches every rejection and drops the browser's reason.
- **What the server saw.** In the new sighting it was still running at the end of the test, with no message after its start lines. It keeps no request log, so whether it got the read is not known.
- **What the browser reported.** In the new sighting Playwright had heard of no failed request and of none without an answer. In Playwright 1.65.1's code for Chrome that is so when Chrome never announced the request, but this was not seen directly: that run did not yet keep the whole list. The logging now does.
- **Where the fault is** (test, page, browser or server) is therefore open. The app's page does what it should with a failed read: it says so and offers "Try again".

The sighting of PR 345 (allowing a held project) left no record beyond the register's words. The WebKit failure of `replace-key.spec.ts:220` in PR 412's CI says only "Test timeout of 60000ms exceeded"; its log never has these words, so it is not shown to be this flake.

## What was tried

All on this Mac with the installed Chrome; WebKit, Firefox and Edge are not installed here. "The two flows" are the two Undo tests of `skill-undo.spec.ts` and the hold flow of `hold.spec.ts:77`.

| Setup | Runs | Failed |
|---|---|---|
| Both files, 1 worker (stopped early) | 60 | 0 |
| Both files, 6 workers | 1,100 | 0 |
| The two flows, 16 workers, am-e2e building and its tests running | 300 | **1** |
| The Undo tests, 16 workers, am-e2e's tests for part of it, `fetch` wrapped in the page | 400 | 0 |
| The same, 20 workers, load average 59 to 87 | 1,400 | 0 |
| The two flows, 16 workers, am-e2e's tests beside them, page untouched | 1,500 | 0 |
| The two flows alone, 1 worker, 50 times each | 150 | 0 |
| The two flows, 16 workers, across 07:21 | 900 | 0 |

Requests without the app's page:

- 1,690,551 reads of `/api/v1/health` in 12 minutes: none lost.
- 32 newly started Chromes against a plain Node server, each request on its own connection, about 700,000 requests: none lost.
- A save and eight reads after it, again and again on 12 servers, 1,599 saves: none lost.

Ideas with no support:

- **Load alone:** 4,200 later runs with 16 or 20 workers, most of them beside am-e2e's tests, passed.
- **A change of the Mac's network:** the system log has none at either time (00:21:20 and about 06:21:38).
- **Something that runs each hour,** since both times are 21 minutes past: the run across 07:21 passed.
- **A crash or panic of the server:** in the new sighting it was still running, and there is no crash report of it or of Chrome that day.

Not ruled out: the Mac's security software, which hooks into the system, and a fault in Chrome.

## Implementation Notes

- `web/e2e/server.ts`: the `page` fixture listens to the page's requests and changes nothing in the page. When a test fails it prints each lost request with the browser's reason, each one without an answer, the last 40 events of all requests with the browser's console errors, and the browser's own record of its `/api/` requests (Resource Timing, status 0 for no answer). The `served` fixture prints whether the server still runs and its last lines. Paths only: no header, body, query or pairing code.
- `web/e2e/lost-request.spec.ts`: a server that is really gone gives the same words, at sign-in and on a card, and the helper names the request; and the page of the sightings, made on purpose.

### Red run

The flake itself, on the unchanged app (16 workers, 2027-01-01 06:21; lines picked from the run's output):

```
server at the end of the test: running
  ✘  196 [local-chrome] › e2e/skill-undo.spec.ts:57:3 › Undo by ⌘Z of detaching the only skill asks first, and Return keeps the access as it is (20.6s)
    Error: expect(locator).toHaveCount(expected) failed
    Expected: 0
    Received: 1
    > 51 |   await expect(card(sheet, name)).toHaveCount(0);
  1 failed
  299 passed (4.9m)
```

From the same failure's saved page (shortened):

```
region "Tools & connectors":
  paragraph: "Could not reach the local server. Check that `agentic serve` is still running, then reload this page."
  button "Try again"
```

The new tests. The recording was drafted before them, so for this run the line that keeps a lost request was taken out of the helper, then put back. The checks of the page's words passed already; only the naming failed.

```
  ✘  1 [local-chrome] › e2e/lost-request.spec.ts:34:1 › signing in to a server that is gone says so, and the helper names the request (10.2s)
  ✘  2 [local-chrome] › e2e/lost-request.spec.ts:43:1 › a change on a card whose server is gone says so, and the helper names the request (12.0s)
  ✘  3 [local-chrome] › e2e/lost-request.spec.ts:53:1 › a card whose read after a saved change is lost says so until it is read again (8.0s)
    Error: expect(received).toContainEqual(expected) // deep equality
    Expected value: StringMatching /^\S+Z POST \/api\/v1\/pair: \S/
    Received array: []
  3 failed
```

### Result

On the installed Chrome, with the finished helper:

- The new tests: 60 passed (20 times each, 6 workers).
- The whole browser suite: 215 passed (1 worker).
- `npm run typecheck` is clean; Vitest: 729 passed. No file under `web/src` changed.
- The two named flows: 50 times alone and 300 times under load, in the table above. They pass, but that proves no fix: none was made.

WebKit, Firefox and Edge are left to CI, once each and not 50 times.

### Seen on the way

Two tests of `widening_import_apply` failed once in three runs of am-e2e under this load, with status 0 and an empty body. Their client (`raw` in `tests/trust/support/server.rs`) stops reading after 5 seconds and hands back what it has, so a slow answer looks like none. That is the likely reason, not a proven one, and not this flake. Left alone; for Sofia.

### How files were changed

Edit and Write only, but for: `npm ci --ignore-scripts` (`node_modules`), `npm run build` (`web/dist`) and cargo builds (this worktree's build dir), none of them tracked; `rm` of `web/e2e/probe558.spec.ts`, a spec made for the experiments and never committed; and `plan_gate.py finish` on this plan.

## Finishes

- finished 2027-01-01T02:01:42Z, source 3ab4145ac8ee
