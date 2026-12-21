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
source_seal: 90e2ee4bd8bb03a106fbcae4822bf96b926ae96640f5e79e6409f4d71049be62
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

## Security review round 1 (reopened 2026-12-21)

Reopened 2026-12-21 for PR 247's round-1 security review (no high, two medium, three low).

- **M1 (AD-10, DESIGN "Untrusted"):** each effect sentence comes as `UntrustedTextDto {untrusted: true}`, but the page and the dialog kept only `.text` and drew it in the app's own plain well, so text from a seat file could pass for app copy at the moment of consent. Fix: keep the whole DTO through the state; draw every untrusted sentence inside DESIGN.md's `untrusted-well` (`untrusted` background, 3px `untrusted-edge` left edge, faint hatch, the label "⚠ Untrusted · from the project's files" in `warn` caption, content in `mono` `ink-2`), as text only. Any sentence not marked untrusted is drawn apart in a plain list. Contrast test: `ink-2` on `untrusted` and `warn` on `untrusted`, both themes, no waiver. The edge is decorative: the label carries the meaning.
- **M2 (4.18c):** a Reload that sets a Source to `cleanup: delete` needs `typedSourceIds` on call 2 (else 422 `typed-source-id-required`). The page dropped call 1's `words` and never sent the ids, so such a project stayed held forever. Fix:
  - am-api's `ConfirmIssuedDto` gains `sourceIdsToType` (optional; omitted when empty), set by the Reload route from the same `deleting_sources` list it already words, so the UI never parses words.
  - The dialog shows call 1's `words` and "Deleting dropped files cannot be undone." before the buttons, with one empty text field per Source id ("Type <id> to confirm"; no prefill; exact match).
  - The widening button stays disabled until every id matches; Keep stays the default.
  - Call 2 sends `typedSourceIds`.
  - New fixture `valid-ui-held-delete`: a copy of `drop-folder`'s shape with its Source set to `cleanup: delete`, so its first open is held.
- **L2:** when call 1's list differs in length from the page's, the dialog says "The list changed since this page loaded" and shows the new list.
- **L3:** the e2e "no token" case is renamed to say what it asserts: the UI's words after a 202 (nothing written), not an API 4xx.
- **L1:** left as designed.

### Red run (round 1, 2026-12-21, tests written before any source change)

vitest (`npx vitest run`), excerpts:

```
 FAIL  src/app/App.test.tsx > the app shell > opens the held-project page first while the project is held (story 5.20)
TestingLibraryElementError: Unable to find an accessible element with the role "group" and name "⚠ Untrusted · from the project's files"
 FAIL  src/confirm/WideningDialog.test.tsx > the privilege-widening confirmation dialog > draws every untrusted sentence inside the untrusted well, apart from the app's own words
 FAIL  src/confirm/WideningDialog.test.tsx > the privilege-widening confirmation dialog > shows the warning words and asks for each Source id typed before the widening button works
 FAIL  src/confirm/WideningDialog.test.tsx > the privilege-widening confirmation dialog > asks for every Source id when more than one deletes
 FAIL  src/confirm/WideningDialog.test.tsx > the privilege-widening confirmation dialog > says so when the list changed since the page loaded
 (and the five earlier dialog tests, now given the API's sentence objects)
Error: Objects are not valid as a React child (found: object with keys {text, label, untrusted}).
 FAIL  src/confirm/confirm.test.ts > the two calls > call 1 asks with an empty body and lists each effect sentence; keeping sends nothing
-     {
-       "label": "config:reload:widening-0",
-       "text": "Lets seat alpha reach one.example.org.",
-       "untrusted": true,
+     "Lets seat alpha reach one.example.org.",
-   "sourceIdsToType": [],
 FAIL  src/confirm/confirm.test.ts > the two calls > call 1 keeps the Source ids to type and its words; call 2 sends the typed ids with the token
-   "sourceIdsToType": [
-     "drops",
-   ],
 FAIL  src/styles/contrast.test.ts > ... > draws the untrusted well with DESIGN.md's untrusted tokens (security review round 1, M1)
AssertionError: .untrusted-well is a rule of confirm.css: expected null not to be null
 Test Files  4 failed | 1 passed (5)
      Tests  13 failed | 49 passed (62)
```

The two new contrast pairs (`ink-2` and `warn` on `untrusted`) passed at once in both themes, as DESIGN.md's table says.

Rust (`cargo nextest run -p am-e2e --test widening_reload_cleanup_delete --test widening_reload_hold -E ...`):

```
        FAIL [   0.495s] (1/2) am-e2e::widening_reload_cleanup_delete cleanup_delete_is_confirmed_only_with_the_source_id_typed
    assertion `left == right` failed: {"expiresAt":...,"words":"Taking these changes in widens access in 1 way(s); read each before you confirm. Deleting dropped files cannot be undone: to confirm, type the id of each Source that will delete them (drops) and send it with the token (typedSourceIds)."}
      left: Null
     right: Array [String("drops")]
        PASS [   0.733s] (2/2) am-e2e::widening_reload_hold the_two_step_reload_confirms_the_shown_list_and_starts_run_again
     Summary [   0.734s] 2 tests run: 1 passed, 1 failed, 13 skipped
```

The second test passes before and after: it guards that no id is asked for when nothing deletes.

Playwright (`npx playwright test e2e/hold.spec.ts`, installed Chrome):

```
  ✘  1 ... › a project held for a widening seat file › opens on the held page; Return keeps current access; the named button confirms with the token (7.3s)
  ✓  2 ... › the API refuses the CLI token and a wrong token; a confirm with no token writes nothing and the page says so (1.1s)
  ✓  3 ... › the banner shows on the other routes while the hold lasts (1.2s)
  ✘  4 ... › a project held for a Source that deletes dropped files › the warning shows, the id must be typed, and only then the confirm takes it in (5.9s)
  ✓  5 ... › a project with no hold opens on Org and shows no banner (908ms)
    Locator: getByRole('group', { name: '⚠ Untrusted · from the project\'s files' })
    Error: element(s) not found
    Locator: getByRole('dialog').getByText('Deleting dropped files cannot be undone.').first()
    Error: element(s) not found
  2 failed
  3 passed (18.2s)
```

Test 2 is only renamed (L3) and passes as before. Test 4 got past its hold checks, which shows the new fixture opens held with the deleting sentence.

### Build and green run (round 1)

- `crates/am-api`: `ConfirmIssuedDto.source_ids_to_type: Option<Vec<String>>` (omitted when `None`). `crates/am-server/src/confirm.rs` issues it `None`; `reload.rs` sets it to `deleting_sources` beside the words it already appended. `cargo xtask gen-types` rewrote `ConfirmIssuedDto.ts`.
- `web/src/confirm/SentenceList.tsx` (new): untrusted sentences in the well, labelled group, text only; the rest in a plain list. Used by the page ("What it grants") and the dialog ("Changes").
- `confirm.ts`: `ReviewStart` keeps the DTOs, `words` and `sourceIdsToType`; `confirmReview(..., typedSourceIds)` adds `typedSourceIds` only when there are ids, so the body is otherwise unchanged; `UNTRUSTED_LABEL`.
- `WideningDialog.tsx`: the list-changed line, `SentenceList`, call 1's words, the warning, one empty text field per id (autocomplete, autocorrect and spellcheck off). The widening button is disabled until every field equals its id exactly, and `onConfirm` gets what was typed. Return in a field still keeps current access.
- `HoldPage.tsx`: keeps the review's words and ids, passes `pageCount`, sends the typed ids.
- `confirm.css`: `untrusted-well` (edge `calc(var(--line-width) * 3)`, hatch by `color-mix` of `untrusted-edge`), label, mono text, the typed-id fields. A comment first said "3px" and the no-literal-size scan flagged it; reworded.
- Fixture `fixtures/projects/valid-ui-held-delete/` (company, seat `keeper` with folder access off, Source `drops` with `cleanup: delete`).
- Green: vitest `Test Files  5 passed (5)`, `Tests  62 passed (62)`; Playwright on installed Chrome, all specs `18 passed (20.8s)`; `cargo nextest run -p am-e2e --test widening_reload_cleanup_delete --test widening_reload_hold` 15 passed; `-p am-server` 24 passed; `cargo fmt --check`, clippy `-D warnings` on am-api and am-server, `denylist` (885 files clean), `register` (408), `gen-types --check` (12 current): clean.

## Firefox page crash in CI (reopened 2026-12-21)

Reopened 2026-12-21. PR 247's `web` job fails on [firefox] only, deterministically, in `hold.spec.ts` test 1 ("opens on the held page; …"): `Error: frame.evaluate: Page crashed` inside `AxeBuilder.analyze` → `runPartialRecursive` (`frame.evaluate(axeRunPartial, …)`, `@axe-core/playwright` 4.14.1, Firefox 159.0 / playwright firefox v1572), at the test's first `axeClean(page)` on the held page. It failed the same way at 972a974 (run 50789661802, `hold.spec.ts:95`) and at e7973d3 (run 50793467149, attempts 1 and 2, `hold.spec.ts:105`). Every other test passes on all four browsers.

**The red run for this is the CI log, not a local run**: no Firefox is installed on the builder's Mac and none is downloaded (owner rule), so this was not run locally, and the fix below is checked only by CI.

What the log and the code show:
- axe's script injection and its frame-context step succeed; the page dies in axe's own rule run. So the trigger is something axe walks, not the app's sockets or token handling. The page is idle at that point: no dialog is open and no call is in flight.
- On Firefox, a full-page axe passes on Org (with and without the held notice). A dialog-scoped axe also passes on the held page with the dialog open (test 4, round 1), and that dialog draws the same sentences, wells, buttons and pre-wrap text.
- What only the held page's own content has, in both failing heads:
  - the sentences as `<ul>` (disc markers) of `<li>` with `white-space: pre-wrap; overflow-wrap: anywhere` (the dialog uses `<ol>`);
  - the Review button's `aria-haspopup="dialog"`;
  - an empty `role="status"` paragraph.
- Of these, only the first is layout work of the kind a content process can crash in (axe measures every text node's line boxes for colour contrast). The ARIA attribute and the empty paragraph are not laid out differently.

Fix (best cause from the evidence, not reproduced):
- The page draws its sentences exactly as the dialog does, as a numbered `<ol>`, the markup Firefox already passes axe on. The well, its label and the text-only rendering are unchanged.
- The test keeps every assertion and its full-page `axeClean(page)`. It adds a `main`-scoped `axeClean` just before it, so a repeat crash on CI shows whether the page's own content is the trigger.
- If Firefox still crashes with the same error, the remaining suspects are `aria-haspopup="dialog"` and the empty live region. The builder stops and reports.

## Page or axe? (reopened 2026-12-21, owner instruction)

Reopened 2026-12-21. The numbered-list change (37d7fd9) did not cure it: CI run 50803984263 still shows `[firefox] hold.spec.ts:77 … frame.evaluate: Page crashed` (1.8 s). It is reverted: the page lists its sentences as a bulleted list again, as before that commit.

Owner instruction: find out whether the held page itself crashes Firefox or only axe does. `hold.spec.ts`'s first test is split, with no assertion dropped and none skipped:
- the hold flow alone, with no axe call (opens on the held page, Return and Escape keep current access, the named button confirms with the token, the hold clears, the token is never stored);
- three axe tests: `main` alone on the held page, the full held page, and the dialog open.

All four engines run them. The evidence is the CI log of that run, not a local run (no Firefox here). If the flow test crashes on Firefox, it is a page bug, and the cause gets fixed. If only an axe test crashes, that one Firefox case gets `test.fixme` for project firefox only, with a register row naming axe-core's and Firefox's versions.

**Result (reopened 2026-12-21, CI run 50808252333 at 1623762; the CI log is the evidence, not a local run):** all 84 tests passed on all four engines. On Firefox:
- `hold.spec.ts:77` "the hold flow …" ✓ (2.9s);
- `:171` axe on `main` ✓ (2.3s);
- `:178` axe on the whole held page ✓ (2.6s);
- `:185` axe with the dialog open ✓ (2.6s).

So it was not the page: the held page does not crash Firefox, either through the flow or under axe alone. It was axe running inside the flow test's page, with the `watchConfirm` listeners and before any socket frame. That is axe-only in the owner's sense, so it is recorded as DR-412, with axe-core 4.14.1 (`web/package-lock.json`) and Firefox 159.0 / playwright firefox v1572 (the CI install line). No test crashes now, so nothing gets `test.fixme`. The workaround is the split itself, with every assertion kept.

Owner answers to the PR's three questions (2026-12-21):
1. 0BSD is allowed in the licence list (the manager's separate PR); 5.20 keeps the native dialog.
2. DR-411: `button-destructive-confirm` stays; Sally gives it a passing dark pair in her contrast docs PR, with the 5.1 pairing-box fix; no token change in 5.20.
3. A no-widening hold's outside edit goes to 5.3's Reload banner.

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
- finished 2026-12-21T11:32:09Z, source 90e2ee4bd8bb
- finished 2026-12-21T12:33:28Z, source c2a33ee06ff9
- finished 2026-12-21T12:59:02Z, source 90e2ee4bd8bb
- finished 2026-12-21T13:57:34Z, source 90e2ee4bd8bb
