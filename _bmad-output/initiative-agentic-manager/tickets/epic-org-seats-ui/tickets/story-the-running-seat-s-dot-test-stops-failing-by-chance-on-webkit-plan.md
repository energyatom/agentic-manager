---
title: "The running seat's dot test stops failing by chance on WebKit"
type: bugfix
ticket: 43
created: '2026-12-29'
status: built
baseline_revision: 'eac9533'
route: oneshot
route_source: auto
risk: low
review: quick
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
source_seal: 8357185058303b34cf73cdb91d418fe42e7439bfdcb87f24b8700b777987c1e4
---

## Intent

**Problem:** `web/e2e/org.spec.ts:169` ("pulses the running seat's dot at 1 Hz…") fails its first attempt on WebKit at `toHaveAccessibleName(/, Working…, /)` and passes on rerun (DR-511).

**Approach:** Test files only (`web/e2e/org.spec.ts`). Find the cause, make the failure happen on demand, fix the test's stand-in for the live stream.

## Cause (test, not app)

The test's stand-in for the events socket (`page.routeWebSocket`) sends its one `step.updated` frame 500 ms after the page opens the socket, and never again. The page opens the socket as soon as it is signed in (`connectEvents` in `App`), but the org chart subscribes to the bus only when `OrgRoute` mounts, after `GET /api/v1/org` has answered. `EventBus` keeps nothing (`web/src/api/events.ts`: "the bus keeps nothing"), so a frame published before `OrgRoute` subscribes is dropped. A page that takes more than about 500 ms from socket open to the org chart (WebKit on a loaded CI runner) never sees the frame, and the seat stays "Idle" until the 5 s limit.

This is not an app fault: at mount `OrgRoute` reads the running runs (`readRunning`) and a reconnect reads again, so a real run that began before the page opened shows up. Only the test's one-shot, timer-driven frame is lost. A person sees no wrong seat.

Evidence: with the org read held back for 1.2 s (the step the cause names) the unchanged test fails every time on Chrome, with CI's own error (`toHaveAccessibleName`, seat still "Idle"). See the Red run.

## Fix

In the test only: keep the socket the page opens, and send the frame from the test after the org chart is open (the seat card is on the page and `OrgRoute` has subscribed), re-sending the same frame until the seat's name says "Working…". The same standing again changes nothing in the page (`applyStep`), so a resend is harmless. The test also holds the org read back by 1.2 s, so the late page is exercised on every run in all four browsers instead of by chance. No retry added to the config, no longer limit, no check dropped, no browser skipped.

## Red run

WebKit is not installed on this Mac (and not downloaded), so the red run is on the installed Chrome (`AM_E2E_CHANNEL=chrome`), by holding back the step the cause names: only the 1.2 s hold on `GET /api/v1/org` added to the unchanged test. `npx playwright test org.spec.ts:169 --repeat-each=3`: 3 of 3 failed with CI's own error. Without the hold the same test passed 10 of 10.

```
  ✘  1 [local-chrome] › e2e/org.spec.ts:169:3 › Company A › pulses the running seat's dot at 1 Hz, and holds it still under reduced motion (7.5s)
  ✘  2 [local-chrome] › e2e/org.spec.ts:169:3 › ... (7.8s)
  ✘  3 [local-chrome] › e2e/org.spec.ts:169:3 › ... (7.4s)
  1) [local-chrome] › e2e/org.spec.ts:169:3 › Company A › pulses the running seat's dot at 1 Hz, and holds it still under reduced motion
    Error: expect(locator).toHaveAccessibleName(expected) failed
    Locator: getByRole('tree', { name: 'Org chart' }).getByRole('treeitem', { name: /^D2-Head,/ })
    Expected pattern: /, Working…, /
    Received string:  "D2-Head, Head, gpt-oss-20b on local-lmstudio, Idle, ₹0 this week"
    Timeout: 5000ms
      195 |     await expect(seat).toHaveAccessibleName(/, Working…, /);
```

## Result

With the fix and the same 1.2 s hold on the org read: 20 of 20 passed in a row on the installed Chrome (`--repeat-each=20`), and the whole `org.spec.ts` passed (6 of 6). WebKit is not on this Mac and was not downloaded: the 20 in a row on WebKit, and all four browsers, are for CI to show. `tsc --noEmit` clean. Diff: `web/e2e/org.spec.ts` only (20 added, 10 removed lines).

**Noted, not fixed (outside this story's test):** `thirty seats › Fit shows the whole chart…` (`org.spec.ts`, near `:223`) has the same one-shot 500 ms timer; it waits for 30 running dots, so a page slower than 500 ms from socket open to org chart would fail it the same way. It has not been seen to fail.

## Finishes

- finished 2026-12-29T11:01:24Z, source 835718505830
