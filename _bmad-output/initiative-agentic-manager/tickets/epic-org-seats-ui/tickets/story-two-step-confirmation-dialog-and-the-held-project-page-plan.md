---
title: 'Two-step confirmation dialog and the held-project page'
type: feature
ticket: 20
created: '2026-12-21'
status: built
baseline_revision: '71b3069'
after: [1, '4.3', '4.18']
route: full
route_source: auto
risk: high
review: full
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/DESIGN.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/EXPERIENCE.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/mockups/key-seat-sheet.html'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/mockups/key-states-keyboard.html'
warnings:
  - 'First built stacked on story 5.1 (PR 246); reopened 2026-12-21 and moved onto main (71b3069) after 246 merged, see "Moved onto main".'
deferred: []
source_seal: f346fff686b5e01f1dea4a47f0a7dc203b05dc6fc47b139dc6fcea14cbfae4d8
---

# Story 5.20: Two-step confirmation dialog and the held-project page

Epic 5 (org-seats-ui) entry `id = 20`, `covers = ["R9", "R10", "R19"]`, `after = [1, "4.3", "4.18"]`, not hitl, risk high (privilege widening, AD-15, AD-16).

## Intent

The shell's one two-step privilege-widening confirmation dialog, and the held-project page. When `GET /api/v1/config/hold` (4.18a) says the project is held, the shell opens `/hold` first: it lists every widening by its effect sentence (plain text), offers Keep current access (primary) and one "Review N changes…" button, and the other routes show a banner while the hold lasts. "Review N changes…" makes call 1 of the UI-class `POST /api/v1/config/reload` (no body: the server answers 202 with the preview and sends a single-use confirm token on this session's own WebSocket, `confirm.token`, 4.3); the dialog lists each widening sentence, Keep current access is primary, default and focused (Return and Escape keep, nothing is sent), and the widening button, named by its effect ("Yes, apply all 3"), makes call 2 with `{confirmToken}`. The token lives in page memory only (a `TokenWaiter` map, cleared on keep, after any confirm and on close) and goes nowhere else. Nothing else confirms the hold: the route is UI class (the guard refuses the CLI token, `ui-class-only`) and the server takes the token only for this session, socket, file hash and widening list (4.18a).

Verify (ticket): Playwright (axe clean in light and dark, keyboard only) on a fixture held for a widening seat file: the held page lists each widening; Return keeps and the project stays held with zero runs; the named button confirms with the token and the hold clears; a confirm with the CLI token or no token is refused by the API; three pending widenings show one "Review 3 changes…" and one dialog listing three sentences; a project with no hold shows no banner.

## Decisions

- **D1 Native `<dialog>`, own focus handling (owner decision (a) via the manager).** `@radix-ui/react-dialog` pulls `tslib` (0BSD), not on the licence list. The dialog is an HTML `<dialog>` opened with `showModal()` (the browser makes the rest of the page inert and traps focus), focus put on Keep current access on open and returned to the opener on close; `cancel` (Escape) keeps. No new dependency. Question for the owner in the PR: allow 0BSD and switch to Radix Dialog?
- **D2 The widening button's colours (DR-411, decision (b)).** DESIGN.md's `button-destructive-confirm` (literal `#FFFFFF` on `err`, 2.4:1 in dark) is not used. The mockup (`key-seat-sheet.html` §1–2, §5a) and EXPERIENCE ("the widening button is secondary and named by its effect") draw it as the secondary button, so it is `button-secondary`: `ink` on `surface` with a `control` hairline (16.8:1 light, 14.9:1 dark). Keep current access is `button-primary`, `on-accent` on `accent-fill` (5.4:1, 5.2:1). The contrast test checks the dialog's pairs in both themes with no waiver, and a test checks the dialog's CSS never paints with `--err`. The 5.1-C2 waiver stays (the token pair itself is unchanged and still fails; Sofia's and Sally's REPLAN owns it); DR-411 records the choice.
- **D3 Text only.** Effect sentences, the hold's words and every refusal are React text children (escaped), never `dangerouslySetInnerHTML`, never the Markdown renderer. A unit test renders a sentence holding HTML and Markdown and finds it verbatim as text with no element made from it.
- **D4 Routing.** `/hold` is one more Page route in am-server (the same embedded page) and one entry in `ROUTES`. Navigation inside the signed-in shell becomes client-side (`history.pushState`), because a full page load drops the in-memory sign-in; the sidebar's links keep their `href`. The hold is read once after sign-in, and again after a confirm or a refusal.
- **D5 Fixtures.** `fixtures/projects/valid-ui-held-three`: one seat file granting three hosts, so its first open on a Mac is held with exactly three widenings. `fixtures/projects/valid-ui-unheld`: the 5.1 company and teams with no seat, so nothing is held. The Playwright default fixture moves from `valid` (held on first open now that the shell routes to the hold) to `valid-ui-unheld`; 5.1's assertions are unchanged. Both match `fixtures/projects/valid*/`, so `just check` validates them.
- **D6 API.** No API change: 4.18a's `POST /api/v1/config/reload` (UI class, two calls, confirm token) and `GET /api/v1/config/hold` are the endpoints; their Rust tests (`widening_reload_hold.rs`) already refuse the CLI token (`ui-class-only`) and a token from another call. The Playwright test asserts the refusals end to end: the CLI token (403 `ui-class-only`), the page's own confirm with the token removed (the server answers a new call 1, 202, and confirms nothing) and a wrong token (403 `confirm-token-invalid`).
- **D7 What a confirm that is not 200 means.** Only a 200 `ConfigReloadedDto` is a confirmation; a 202 on call 2 (no token reached the server) or any refusal shows its words in an alert, keeps the project held, and forgets every token.

## Tests (written first, from the ticket's verify line)

- `web/e2e/hold.spec.ts` (Playwright, keyboard only, axe light and dark): held page first; dialog lists three sentences; Keep focused; Return keeps (one call, `{}`), Escape keeps, still held, zero runs; "Yes, apply all 3" sends exactly `{confirmToken: <the WebSocket's token>}`, hold clears, Org with no banner; the token never in storage, the address or the console; CLI token, no token and a wrong token refused; banner on Org while held, linking back; no hold, no banner.
- `web/src/confirm/confirm.test.ts` (vitest): labels; the frame parser; the token waiter (early and late frames, single take, clear, never printed); call 1 and call 2 bodies; a confirm with no held token sends nothing; non-200 confirms nothing; landing path and banner rule.
- `web/src/confirm/WideningDialog.test.tsx` (vitest, happy-dom): focus on Keep; Return on it and Escape keep; the widening button names its effect; sentences render as text.
- `web/src/app/App.test.tsx`: a held project lands on `/hold`.
- `web/src/styles/contrast.test.ts`: the dialog's pairs pass AA in both themes; the dialog CSS never uses `--err`.
- `crates/am-server/tests/route_table.rs`: `GET /hold` is a Page route.

## Red run

Observed 2026-12-21 on the builder's Mac, before any app source changed (`web/src` held only 5.1's code plus the new tests; the binary embedded 5.1's UI build).

vitest (`npx vitest run` in `web/`, lines filtered with grep):

```
 FAIL  src/confirm/WideningDialog.test.tsx [ src/confirm/WideningDialog.test.tsx ]
Error: Failed to resolve import "./WideningDialog" from "src/confirm/WideningDialog.test.tsx". Does the file exist?
 FAIL  src/confirm/confirm.test.ts [ src/confirm/confirm.test.ts ]
Error: Cannot find module './confirm' imported from /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/s520/web/src/confirm/confirm.test.ts
⎯⎯⎯⎯⎯⎯⎯ Failed Tests 3 ⎯⎯⎯⎯⎯⎯⎯
 FAIL  src/app/App.test.tsx > the app shell > asks for the pairing code when there is no launch code, then signs in
AssertionError: expected [ '/api/v1/org', '/api/v1/pair' ] to deeply equal [ '/api/v1/config/hold', …(2) ]
 FAIL  src/app/App.test.tsx > the app shell > opens the held-project page first while the project is held (story 5.20)
TestingLibraryElementError: Unable to find role="heading" and name "This project is held"
 FAIL  src/styles/contrast.test.ts > the confirmation dialog's colours (story 5.20, DR-411) > never paints with the destructive confirm's red
Error: ENOENT: no such file or directory, open '/Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/s520/web/src/confirm/confirm.css'
 Test Files  4 failed | 1 passed (5)
      Tests  3 failed | 29 passed (32)
```

The dialog-colour pair tests passed already (they check DESIGN.md's tokens, which this story does not change); the App test "shows no banner when nothing is held" passed already (5.1 draws no banner).

Rust (`cargo nextest run -p am-server --test route_table`):

```
        FAIL [   0.013s] (2/4) am-server::route_table the_table_holds_exactly_the_shipped_routes
    test the_table_holds_exactly_the_shipped_routes ... FAILED
    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s
    thread 'the_table_holds_exactly_the_shipped_routes' (8254087) panicked at crates/am-server/tests/route_table.rs:261:5:
    assertion `left == right` failed
     Summary [   0.067s] 4 tests run: 3 passed, 1 failed, 0 skipped
```

(`right` holds `("GET", "/hold")`, `left` does not.)

Playwright (`AM_E2E_CHANNEL=chrome npx playwright test e2e/hold.spec.ts`, installed Chrome). A first run showed the held fixture had seven widenings, not three (a new seat gets Folder access on by default, which grants three tools); the fixture now switches it off, and the run below is the second:

```
  ✘  1 [local-chrome] › e2e/hold.spec.ts:76:3 › a project held for a widening seat file › opens on the held page; Return keeps current access; the named button confirms with the token (5.9s)
  ✘  2 [local-chrome] › e2e/hold.spec.ts:155:3 › a project held for a widening seat file › a confirm with the CLI token, with no token or with a wrong one is refused by the API (5.9s)
  ✘  3 [local-chrome] › e2e/hold.spec.ts:206:3 › a project held for a widening seat file › the banner shows on the other routes while the hold lasts (5.9s)
  ✓  4 [local-chrome] › e2e/hold.spec.ts:224:1 › a project with no hold opens on Org and shows no banner (905ms)
  1) [local-chrome] › e2e/hold.spec.ts:76:3 › a project held for a widening seat file › opens on the held page; Return keeps current access; the named button confirms with the token 
    Error: expect(page).toHaveURL(expected) failed
    Expected: "http://127.0.0.1:49780/hold"
    Received: "http://127.0.0.1:49780/"
  2) [local-chrome] › e2e/hold.spec.ts:155:3 › a project held for a widening seat file › a confirm with the CLI token, with no token or with a wrong one is refused by the API 
    Error: expect(page).toHaveURL(expected) failed
    Expected: "http://127.0.0.1:49785/hold"
    Received: "http://127.0.0.1:49785/"
  3) [local-chrome] › e2e/hold.spec.ts:206:3 › a project held for a widening seat file › the banner shows on the other routes while the hold lasts 
    Error: expect(page).toHaveURL(expected) failed
    Expected: "http://127.0.0.1:49790/hold"
    Received: "http://127.0.0.1:49790/"
  3 failed
  1 passed (20.4s)
```

Test 4 (no hold, no banner) passed before the change, as expected: 5.1 draws no banner; it guards against a banner shown without a hold.

## Build

- `web/src/confirm/confirm.ts`: labels, the frame parser, `TokenWaiter` (a private map, at most four tokens, prints and serialises as nothing), `startReview` (call 1, then waits up to 10 s for its token), `confirmReview` (call 2 with that request's token only; anything but 200 confirms nothing; every token forgotten after), `keepCurrentAccess`, `landingPath`, `showBanner`.
- `web/src/confirm/WideningDialog.tsx` and `confirm.css`: the native dialog in 5.1's dialog root (`DialogPortal`); it opens when the portal attaches it (a layout effect alone ran before the portal mounted, found in the unit test).
- `web/src/pages/HoldPage.tsx`, `web/src/app/HoldBanner.tsx`; `App.tsx` reads the hold with the org, opens the events socket (`web/src/api/events.ts`), routes inside the page; `Shell.tsx` takes the banner and a `navigate`; `routes.tsx` adds `/hold`; `client.ts` adds `post` and `getHold`; `session.ts` adds `pushUrl`, `openSocket`, `eventsUrl` to the page env.
- `crates/am-api`: `ts-rs` export of `ConfigHoldDto`, `ConfirmIssuedDto`, `ApplyPreviewDto`, `UntrustedTextDto`, `ConfigReloadedDto`, `ConfirmTokenDto` (`cargo xtask gen-types` wrote them); `crates/am-server/src/routes.rs`: `GET /hold`, a Page route serving the embedded page.
- `docs/deferred-register.md` DR-411: what the dialog draws and the leftover token question (row stays open).
- A first draft named "decision D1" in a comment; the denylist scan read `d1` as department vocabulary, so the comment now says "the plan's first decision".

## Green run

- vitest: `Test Files  5 passed (5)`, `Tests  48 passed (48)`.
- Playwright on installed Chrome (`AM_E2E_CHANNEL=chrome`), all specs: `11 passed (13.4s)` (hold 4, shell 7). WebKit, Firefox and Edge run in CI only (no engine download on the builder's Mac).
- `cargo xtask denylist`, `register`, `gen-types --check`, `cargo fmt --check`, `npm run licences` (no new package): clean. The full `just check` runs in the commit's pre-commit gate.

## Moved onto main (reopened 2026-12-21)

Reopened 2026-12-21 (`status: in-review`): PR 246 (story 5.1) merged as 71b3069 with its round-2 owner-check fixes, so this work moved off the old 5.1 head (49d2351) onto main and the PR goes to main, not stacked. The red run above is kept as it was (it was taken before any 5.20 source existed and still shows each test failing for the missing feature); it was not run again on 71b3069. What changed in the move:

- 5.1's round 2 put a plain held banner in the `hold-banner` slot (`HoldBanner.tsx`, region "Project hold", no action, "the page to review and confirm it is not built yet"). 5.20 extends that banner instead of adding a second one: same region name and wording, the "not built yet" sentence dropped, and one link ("Review N changes…", or "See why…" with no widening) that moves to `/hold` inside the page. It still has no button and still shows no widening sentence (only their count). `HoldView` keeps the read hold; `Shell` shows the banner on every route but `/hold` (`showBanner`), and still shows main's "could not tell" notice when the hold cannot be read. My separate "Project held" banner and the App's own unreadable-hold alert are gone.
- `getHold`, `ConfigHoldDto`, `UntrustedTextDto`, the fixture `valid-ui-unheld` and the e2e server's `project` option and `cliToken()` came from main; the copies in this work are dropped (the stash re-applied identical files; a second `getHold` was removed). `cargo xtask gen-types` re-run: `12 file(s) current`.
- Tests: main's App tests for the banner now reach it from Org (a held project opens on `/hold`) and assert the one link to `/hold` and no "not built yet" instead of no link; main's `shell.spec.ts` held test (fixture `valid`) does the same; `hold.spec.ts` uses main's region name and wording and also asserts no button and no "not built yet". The vitest "no banner" test of 5.20 is dropped as a duplicate of main's. Nothing is weaker: each assertion main had still holds except "no link", which 5.20 replaces with "exactly this link".
- DR-411: the 5.20 note now follows 5.1-C4 in main's row.

Green run on 71b3069: vitest `Test Files  5 passed (5)`, `Tests  56 passed (56)`; Playwright on installed Chrome, all specs `17 passed (18.9s)` (hold 4, shell 13); `cargo xtask denylist` (893 files clean), `register` (408 entries), `gen-types --check`, `cargo fmt --check`, `route_table` (4 passed): clean.

## Size

Code about 880 lines added (web 840 incl. 135 of CSS, Rust 18), plus 70 generated; tests about 630 (Playwright 263 incl. the helper, vitest 367, Rust 3); fixtures 38.

## Questions for the owner (in the PR)

1. Allow 0BSD (tslib) and switch the dialog to Radix Dialog? Built on the native `<dialog>` meanwhile.
2. DR-411: `button-destructive-confirm` is unused now; give it a passing dark pair or drop it from DESIGN.md (Sofia and Sally).
3. A hold with no widening (a config error, a waiting migration, a non-widening outside edit) shows its words and no button here; taking a non-widening outside edit in is story 5.3's Reload banner. Right split?

## Finishes

- finished 2026-12-21T09:02:08Z, source c97a3bdb43cd
- finished 2026-12-21T11:08:44Z, source 162976a5911a
- reopened 2026-12-21 (self-review): `confirm.css` still held the styles of the dropped "Project held" banner; removed, keeping only the link style used in 5.1's notice.
- finished 2026-12-21T11:09:33Z, source f346fff686b5
