---
title: 'App shell signed in from agentic serve'
type: feature
ticket: 1
created: '2026-12-21'
status: built
baseline_revision: 'f9fab47'
after: ['3.2']
route: full
route_source: auto
risk: medium
review: quick
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/DESIGN.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/EXPERIENCE.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/mockups/key-org.html'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-org-seats-ui/epic-org-seats-ui.md'
warnings:
  - 'hitl: the owner confirms the shell opens on the owner''s Mac; the PR is not merged by the builder.'
  - 'Playwright WebKit, Firefox and Edge could not be run on the builder''s Mac (no engine download); they run in CI only.'
deferred: []
source_seal: 0ed1b2e7c08935f7193a843e5b4ac9cb8c66ae467a2a3186f7d5fb1162eb6b55
---

# Story 5.1: App shell signed in from agentic serve

Epic 5 (org-seats-ui) entry `id = 1`, `covers = ["R15", "R13"]`, `after = ["3.2"]` (built), hitl, risk medium.

## Intent

The tracer bullet of the UI: `web/` becomes a React + TypeScript + Vite app, built into `web/dist`, embedded in the `agentic` binary and served by `agentic serve` under a strict CSP. DESIGN.md tokens are CSS variables for light and dark following the OS. Types come from `am-api` through ts-rs into `web/src/api/generated/` (`xtask gen-types`, CI drift check). The shell is the sidebar and toolbar of `mockups/key-org.html` §1 with the company name and a breadcrumb; the Org route lists the project's teams from `/api/v1/org` after the launch-code (or pairing-code) sign-in. A token-contrast unit test checks every DESIGN.md text and icon pair against WCAG 2.2 AA in both themes, the amber status dot included. Playwright runs the shell on Chromium, WebKit, Firefox and Edge in CI.

Verify (ticket): `agentic serve` opens the browser signed in and Org lists the teams in light and dark; the contrast test passes and fails when a pair is lowered below AA; Playwright loads the shell on every engine with no CSP violation and no request off the loopback origin; changing an `am-api` type without regenerating fails CI; the owner confirms on their Mac.

## Decisions

- **D1 TypeScript version (arch Open Question "TypeScript 7").** TypeScript **7.0.2** (the native compiler), the architecture's pin. Evidence on the builder's Mac: `tsc 7.0.2 --noEmit` type-checks the app under `strict`, Vite 8.3.8 builds it (Vite compiles through oxc, never through `tsc`), Vitest 5.1.0 runs it. The architecture's fallback (newest 6.x) was for *lint tooling* that does not support 7; this story adds no lint tooling (type-check only), so nothing needs the fallback. When a lint tool is added (epic 5 later stories or epic 10), that story checks it against 7 and pins 6.x for tooling only if it must.
- **D2 Radix primitives: individual `@radix-ui/react-*` packages, not the `radix-ui` meta package.** `radix-ui@1.8.1` pulls `@radix-ui/react-dialog` → `react-remove-scroll`, `aria-hidden` → `tslib@2.9.1`, licensed **0BSD**, which is not on AGENTS.md's licence list. The shell uses `react-separator`, `react-visually-hidden` and `react-portal` (MIT; none of them pulls tslib). **Open question for the owner: story 20 (confirmation dialog) and story 9 want Radix Dialog; either 0BSD joins the allowed list (an owner decision; 0BSD is MIT-like and weaker) or those stories build the dialog on the native `<dialog>` element.** **Correction (round 1):** the first version of this plan said there was no 0BSD anywhere in the tree. That was wrong: `web/package-lock.json` holds `tslib@2.9.1` (0BSD), marked `dev` and `optional`, required by `@emnapi/core`, `@emnapi/runtime`, `@emnapi/wasi-threads` and `@tybys/wasm-util`, which are the wasm32-wasi fallback of Rolldown (`@rolldown/binding-wasm32-wasi`). It installs only on a wasm32 platform, which this project does not ship (macOS arm64; CI on Linux x64), so `node_modules` has no copy and the installed-tree check passed. `licences.mjs` now also scans `package-lock.json` and fails on any off-list licence, except the one explicit, named entry for that `tslib` (dev, optional, wasm32 only; the script checks the lock still marks it so). The runtime tree and the app bundle hold no 0BSD code. The Radix Dialog question below stands.
- **D3 Embedding: `rust-embed` 8.14.0 (arch pin) with `debug-embed`, folder `web/dist`.** `web/dist/` is git-ignored except `.gitkeep`, so a clean clone compiles without Node; with no `index.html` in it the server answers `/` with the JSON error envelope `ui-not-built` (503; its fix says run `just web-build`), because every error from this server is that envelope. `crates/am-server/build.rs` only declares `rerun-if-changed` on `web/dist`, so a new bundle is picked up. No Rust test needs the UI built; the `web` CI job builds it before it builds the binary for Playwright, and `just check` runs the UI's typecheck, vitest and licence check (`web-check`) plus `gen-types --check`. Build the UI with `just web-build` before an `agentic` you will open in a browser.
- **D4 Routes.** The spike's `/` and `/app.js` Page routes become `/` (index) and `/assets/{file}` (Vite's hashed files) in the one route table; `/api/v1/org` is a new CLI-class read (`GET`, no state change). The client routes by path; only `/` (Org) exists. Later stories add their pages to the server's page routes (one line each) and to `web/src/app/routes.tsx`.
- **D5 CSP** on `/` and every asset: `default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'none'; connect-src 'self' ws://127.0.0.1:<port> ws://localhost:<port>; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; object-src 'none'`, plus `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`. No `unsafe-inline`, no `unsafe-eval`, no remote host. The WebSocket origins are explicit because WebKit's `'self'` has not matched `ws:` in every release.
- **D6 `/api/v1/org`** returns `{ company, teams: [{ id, name, description?, parent?, seatCount }] }` from the project's config (`am-app`'s `ProjectOrg`, behind `am_server::OrgSource`, like `BudgetSource`). Without a project it refuses in words (503 `no-org-source`); a config that does not load is a 409 `config-unreadable` in generic words (round 1: the loader's own text can carry an absolute path, so it is kept out of the response; `agentic validate` shows it). No secret, path or seat instruction is in it.
- **D7 ts-rs 12.0.1** (arch pin) in `am-api` only. `#[ts(export)]` types: `OrgDto`, `TeamDto`, `ApiError`, `SessionBody`, `PairBody`. `xtask gen-types` runs `cargo test -p am-api` with `TS_RS_EXPORT_DIR` pointing at a scratch dir, replaces `web/src/api/generated/` with the result; `--check` regenerates into a scratch dir and fails, naming the file, on any difference. `just check` and CI run `--check`.
- **D8 Contrast test** reads DESIGN.md itself (`yaml`, ISC): the `colors:` map and every `background`/`foreground` pair in `components:`, plus the Contrast table pairs and the shell's own pairs. It asserts `src/styles/tokens.css` equals DESIGN.md's values in both themes. The amber dot (`warn-dot` on `surface`/`bg`) is a graphical object: dark passes 3:1; **light is 2.35:1 on `surface`, below 3:1** (DESIGN.md names the colour; I may not edit it). The test records the dot as a waived pair (it is always beside its status word, WCAG 1.4.11's exemption, EXPERIENCE "colour is never the only signal") with a floor, and fails if the ratio falls below the floor or the waiver is no longer needed. **Reported to Sofia.** Also found: light `ink-3` on `sidebar` is 4.18:1 (<4.5), so the shell sets the sidebar's TEAMS caption in `ink-2` (the mock uses `ink-3`; the spine's AA rule wins).
- **D9 No literals:** a unit test fails on a hex or `rgb()` colour or a `<n>px` length anywhere in `web/src` outside `styles/tokens.css`.
- **D10 Scope kept out:** Cost meter, Search ⌘K, Assistant ⌘J and Stop everything are later stories (they need budgets, palette, Assistant and stop endpoints wired to UI); the toolbar's right side is an empty `data-slot="toolbar-actions"`. The other eight sidebar entries are drawn disabled (`aria-disabled`) until their stories. The sidebar's Teams rows show the name and seat count (no status dot or weekly cost: no endpoint yet). Below 1280 px the sidebar shows icons only; the <1024 px overlay (⌘\) is a later story. `#item=<uuid>` from `agentic open --item` is read and kept in the session (`pendingItem`) for the Inbox story; nothing shows it yet. **Also not built (round 1): the Doctor status line** at the sidebar's foot (EXPERIENCE.md Information Architecture, `key-org.html` §1); it needs a Doctor status read the shell does not have yet, and belongs to a later story.
- **D11 Sign-in:** a well-formed launch code (64 lowercase hex) in the URL fragment is exchanged once at `POST /api/v1/session` and the fragment is stripped at once; anything else (no fragment, a malformed one) is never sent (a failed exchange invalidates every outstanding code, AD-13) and the page shows a pairing-code field (`POST /api/v1/pair`, trimmed and upper-cased). The CSRF value lives in page memory only. Errors show the envelope's `message` and `fix`.

## Extension points (kept clean for story 5.20 and later)

- `web/src/app/routes.tsx`: the route table `{ path, label, render }` (Org is the first) and the sidebar's `NAV` (an entry gets a `path` when its page exists).
- `web/src/app/Shell.tsx` slots: `data-slot="hold-banner"` (between toolbar and content, hidden while empty; since review round 2 it holds `HoldBanner`, a plain "This project is held" notice with no action, which story 5.20 extends with the confirmation: `web/src/app/HoldBanner.tsx`, `HoldView`, `holdViewOf`), `data-slot="toolbar-actions"`, `data-slot="content"`.
- `web/src/app/DialogRoot.tsx`: `<div id="am-dialog-root">` and `<DialogPortal>`, which renders its children into it through `@radix-ui/react-portal`.
- `web/src/api/client.ts`: the one typed fetch (`api.get`), carrying the CSRF header; the events WebSocket (`am.csrf.<csrf>` subprotocol) joins it in the story that needs events.
- `crates/am-server/src/routes.rs`: Page routes (`/` and `/assets/{file}` in `assets.rs`); the CSP and the other security headers are set on every response in `guard.rs` `finish`.
- `.github/workflows/ci.yml` job `web` (new; the two required job names are unchanged; adding `web` to the ruleset is the owner's setting) and the `web-*` and `gen-types-check` recipes in the justfile.

## Tests (written first, from the ticket's verify line)

Rust
- `crates/am-server/tests/app_shell.rs`: `/` carries the strict CSP (exact directive set, the port in `connect-src`, no `unsafe-*`, no `http(s):` host) and the other headers; an unknown `/assets/…` is the 404 envelope; `/api/v1/org` refuses without a source (503), 409 on an unreadable config, 200 with the camelCase shape.
- `crates/am-server/tests/route_table.rs`: the table lists `/assets/{file}` instead of `/app.js` and adds `/api/v1/org`.
- `crates/am-app/tests/org_source.rs`: `project_org` on `fixtures/projects/valid` names the company, its teams, the parent and the seat counts; an unloadable project is an error in words.
- `xtask` unit tests: `gen_types::drift` names the file that differs, the one missing and the one extra, and passes on equal trees.

Web (vitest)
- `src/styles/contrast.test.ts`: DESIGN.md pairs ≥ 4.5:1 (text) / 3:1 (non-text) in both themes, tokens.css equals DESIGN.md, the checker fails a lowered pair, the amber-dot waiver, no literals.
- `src/api/session.test.ts`: the sign-in rules (D11).
- `src/app/App.test.tsx`: after sign-in the shell shows the company name, the breadcrumb, the sidebar entries and the teams from the API; an API error shows its message and fix; the slots exist.
- Playwright `web/e2e/shell.spec.ts` (Chromium, WebKit, Firefox, Edge): real `agentic serve --no-browser` on a copy of `fixtures/projects/valid`, pairing-code sign-in, Org lists the teams, light and dark follow the OS, no CSP violation, no request off the loopback origin, axe clean in both themes, keyboard-only reach of the sidebar.

## Red run

Run before any file under `web/src`, `crates/*/src` or `xtask/src` existed or changed (only `web/package.json`, tsconfig, vite config, the test files and the route-table test were written). Playwright's `e2e/shell.spec.ts` needs the built UI and the new server, so its red run is the same absence; it is first run after the build.

`cd web && npx vitest run`:

```
 FAIL  src/api/session.test.ts [ src/api/session.test.ts ]
Error: Cannot find module './session' imported from web/src/api/session.test.ts
 FAIL  src/app/App.test.tsx [ src/app/App.test.tsx ]
Error: Failed to resolve import "./App" from "src/app/App.test.tsx". Does the file exist?
 FAIL  src/styles/contrast.test.ts [ src/styles/contrast.test.ts ]
Error: Cannot find module './contrast' imported from web/src/styles/contrast.test.ts
 Test Files  3 failed (3)
      Tests  no tests
```

`cargo nextest run -p am-server --test app_shell`:

```
error[E0432]: unresolved imports `am_api::OrgDto`, `am_api::TeamDto`
 --> crates/am-server/tests/app_shell.rs:9:14
error[E0432]: unresolved import `am_server::OrgSource`
  --> crates/am-server/tests/app_shell.rs:10:27
error: could not compile `am-server` (test "app_shell") due to 2 previous errors
```

`cargo nextest run -p am-server --test route_table`:

```
        FAIL [   0.013s] (1/4) am-server::route_table the_table_holds_exactly_the_shipped_routes
    test the_table_holds_exactly_the_shipped_routes ... FAILED
    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s
    thread 'the_table_holds_exactly_the_shipped_routes' panicked at crates/am-server/tests/route_table.rs:258:5:
     Summary [   0.058s] 4 tests run: 3 passed, 1 failed, 0 skipped
```

`cargo nextest run -p xtask --test gen_types`:

```
        FAIL [   0.354s] (1/5) xtask::gen_types equal_trees_pass_the_check
        FAIL [   0.358s] (2/5) xtask::gen_types a_missing_and_an_extra_file_fail_the_check
        FAIL [   0.358s] (3/5) xtask::gen_types a_changed_file_fails_the_check_and_names_it_and_the_fix
        FAIL [   0.358s] (4/5) xtask::gen_types it_refuses_a_folder_outside_the_web_ui_tree_unless_named
        FAIL [   0.358s] (5/5) xtask::gen_types generating_replaces_the_folder_and_removes_what_is_stale
     Summary [   0.359s] 5 tests run: 0 passed, 5 failed, 0 skipped
```

`crates/am-app/tests/org_source.rs`: not run: claimed, never observed. The first version of this plan said it "fails to compile the same way" without the output; no red run of it was seen, and its third test (`a_project_that_does_not_load_is_an_error_in_words`) only asserted a non-empty error, which is weak. Round 1 (below) strengthens it.

## Review round 1 (reopened 2026-12-21, status in-review)

The independent review of PR 246 found no high finding. Fixes, in the order of the review: (1) the macOS CI job builds the UI before the binary it uploads; (2) Playwright drives the launch-code fragment path; (3) each contrast waiver names its finding and register row DR-411; (4) this plan's two wrong claims corrected, and `licences.mjs` also scans `package-lock.json`; (5) `web/.npmrc` gets `ignore-scripts=true`; (6) `config-unreadable` no longer echoes the loader's text; (7) the Doctor status line is listed in D10 as not built.

Red run for the one new Rust test (item 6), `cargo nextest run -p am-server --test app_shell` before the handler changed:

```
        FAIL [   0.015s] ( 8/10) am-server::app_shell an_unreadable_config_is_a_conflict_in_words
    thread 'an_unreadable_config_is_a_conflict_in_words' (7965180) panicked at crates/am-server/tests/app_shell.rs:244:9:
    the body leaks /Users: {"code":"config-unreadable","message":"the teams cannot be shown: the project's config cannot be read: /Users/someone/Projects/acme/company.yaml: not valid","fix":"fix the project's config (`agentic validate`), then ask again"}
     Summary [   0.020s] 10 tests run: 9 passed, 1 failed, 0 skipped
```

Items 2 and 4's licence scan test behaviour that already exists in `session.ts` or add a check, so they could not fail first against the code, and I say so rather than fake a failure. Proof that the two launch-code Playwright tests can fail: with the address-stripping line of `signInFromLocation` commented out (a mutation, since reverted) and the UI and binary rebuilt, both failed: `Expected: "http://127.0.0.1:54149/"  Received: "http://127.0.0.1:54149/#code=abab…"` and `Expected: "http://127.0.0.1:54153/"  Received: "http://127.0.0.1:54153/#code=NOT-A-CODE&item=also-not-an-id"`. With the line restored all 7 Playwright tests pass on installed Chrome. The launch-code tests cannot take a real launch code (it goes only to the browser `agentic serve` opens, AD-13; a seam that gave it out would weaken that rule), so they answer `POST /api/v1/session` themselves with a real pairing-code session from the same server; the page, its assets, the CSP and the Org read are the real server's. The strengthened `org_source` assertions also passed the first time (the error text was already specific); they are a tightening, not a fix.

## Review round 2 (owner check of PR 246 on the owner's Mac, reopened 2026-12-21, status in-review)

The owner signed in with a pairing code and found five things; the builder fixes all five before the verify-only check. Not merged by the builder (hitl).

Decisions
- **(1) Pairing-code box nearly invisible in dark mode.** The `.field` rule drew a half-pixel (`--hairline-width`) `--control` border on a `--surface` fill, on the panel's `--surface`. DESIGN.md's `control` on `surface` is 3.26:1 light and 3.10:1 dark (both over the 3:1 non-text floor, so **no waiver and no token change**); the thin line was the problem. The shell now draws it at `--line-width` (1px). That differs from DESIGN.md's `input` component (`0.5px control`), which the builder may not edit: reported as finding 5.1-C4 on DR-411 for Sofia and Sally (1px for the input, or a fill that differs from the panel). Tokens and DESIGN.md untouched.
- **(2) Disabled pages look enabled.** A page that is not built yet is `nav-item-disabled`: words `ink-2` (5.46:1 light, 6.77:1 dark on `sidebar`), icon `ink-3`, cursor `not-allowed`, and a second line "not built yet" in `caption` size `ink-2`, on screen (not only the tooltip). Still a `<span aria-disabled="true">`: no link, no tabindex, not in the tab order. Below 1280 px (icons only) the caption is visually hidden like the label and stays in the accessible name.
- **(3) Sidebar stops short of the window.** Cause, measured (552.25 of 720 px): `.app` is a grid of two rows, the shell's `#am-dialog-root` sits alone in row 2, and the free height is shared between the rows, so row 1, which holds the sidebar, stopped at three quarters. Now `grid-template-rows: minmax(0, 1fr)` and the sidebar is `position: sticky; top: 0; height: 100dvh; overflow-y: auto`, so it is a full window tall and stays put while a taller page scrolls.
- **(4) Held banner.** The project may be held (AD-16: not confirmed on this Mac). The shell reads `GET /api/v1/config/hold` with the org (`ConfigHoldDto` and `UntrustedTextDto` now `#[ts(export)]`, `cargo xtask gen-types`, byte-identical to story 5.20's generated files) and fills the existing `data-slot="hold-banner"` with a plain notice: "This project is held. It was opened from its files for the first time on this Mac (or: Its files changed outside the app and give more access than you last approved on this Mac). Nothing runs until it is confirmed. The page to review and confirm it is not built yet." No button and no link: the confirmation (the widening sentences as untrusted data, the two-step confirm) is story 5.20's page. The widening sentences are not shown: they can carry model text, and 5.20 renders them as untrusted data. An unreadable hold shows "Could not tell whether this project is held." with the server's words; not held shows nothing. Story 5.20 extends this slot (it is listed in the PR body). A fixture `fixtures/projects/valid-ui-unheld` (a project that grants nothing, so it opens with no hold) and a `project` option in `web/e2e/server.ts` give Playwright a held project (`valid`, held on a fresh HOME) and an unheld one; both mirror 5.20's own, which are read only here.
- **(5) Sign-in text against behaviour.** Findings: `agentic serve` already opens the default browser signed in unless `--no-browser` (`SystemBrowser.launch(&state.launch_url())`), and `agentic open` already finds a foreground server (the run file `serving/<pid>` is written before the server listens). A probe of the shipped binary (a scratch HOME, `agentic serve` in the foreground, then `agentic open` in another process) opened the browser on both and `open` answered "Asked your default browser to open the app…". The owner's failure is not reproduced; the likely causes are a different `HOME` or an older `agentic` binary (the old page text). What was wrong either way: serve printed **nothing** when it opened the browser, and only a bare `agentic: <why>` when it could not. Done: (a) `serve` says "opened the app in your browser, signed in (its one-time code goes to the browser only, never to this terminal)", or says why not and to run `agentic open` or open the address and type the pairing code (`--no-browser` says so too); (b) `AppState::open_in_browser` takes back the launch code when the opener fails, since it was never delivered (AD-13); the code travels only in the URL fragment given to the opener and is never printed or logged; (c) `agentic open` with no server names the folder it looked in, so another HOME is visible; (d) the sign-in page now says exactly this: serve opens the page signed in unless `--no-browser`; if you opened it yourself or the browser did not open, type the pairing code shown in the terminal where serve runs; a code works once and expires after 60 seconds, press Enter there for a new one; or run `agentic open`. Chosen from the owner's three options: serve opens the browser (already did, now tested and said), open finds a foreground server (already did), and the text is corrected. No AD-13 rule weakened.

Tests (written first)
- vitest `src/app/App.test.tsx`: the sign-in text; every not-built page shows its caption, is not a link and has no tabindex; the banner for first load, for changed files, none when not held, the unreadable case; no button or link in the banner; the request paths include the hold read.
- vitest `src/styles/contrast.test.ts`: the `.field` border is `var(--line-width) solid var(--control)`, and `control` is at least 3:1 on the panel and on its own fill in light and dark, checked with no waiver.
- Playwright `web/e2e/shell.spec.ts` (Chromium, WebKit, Firefox, Edge in CI): the pairing box's served rule, colours and width on a 2x screen in both themes; the sidebar's bounding box is at y 0 and at least the viewport tall, also after 3000 px of content and a scroll to the bottom, and the point 4 px above the window's foot is inside the sidebar; the disabled captions are visible, the disabled label's colour differs from the enabled one, and Tab never lands on a disabled item; a project that grants nothing has no banner (and `GET /api/v1/config/hold` says `held: false`); the project `valid` shows the banner (the API says held and first load), the banner has no button or link, and the page is axe clean in both themes.
- Rust `crates/am-app/tests/serve_browser.rs`: with a fake opener, serve opens `http://127.0.0.1:<port>/#code=<64 lowercase hex>` once, no query, the code printed nowhere, the code really signs in once; `--no-browser` opens nothing and says what to do; a failing opener is said in words and its code is void. `crates/am-app/tests/service_cli.rs`: `agentic open` with no server names where it looked.

Red run (all real output of this round; the code was not changed yet)

`cd web && npx vitest run`:

```
     × has a border of at least 3:1 against the panel and against its own fill (light) 4ms
     × has a border of at least 3:1 against the panel and against its own fill (dark) 2ms
     × asks for the pairing code when there is no launch code, then signs in 11ms
     × tells the owner what to do on the sign-in page: serve opens it, or type the pairing code from the terminal 2ms
     × draws each page that is not built yet as visibly disabled, with its words on screen 5ms
     × says plainly that the project is held, and why, when it was opened from files for the first time on this Mac 1004ms
     × says plainly that the project is held when its files changed outside the app 1004ms
     × shows no banner when the project is not held 1014ms
     × says so, in the server's words, when it cannot tell whether the project is held 1006ms
AssertionError: border: expected 'var(--hairline-width) solid var(--con…' to match /^var\(--line-width\) solid var\(--con…/
AssertionError: expected 'Agentic ManagerOpen this page with ag…' not to match /open this page with/i
AssertionError: Inbox: expected '▤Inbox' to contain 'not built yet'
 Test Files  2 failed | 1 passed (3)
      Tests  9 failed | 27 passed (36)
```

Playwright, local Chrome (`AM_E2E_CHANNEL=chrome`), first run, with the new tests and the old UI:

```
  ✓   7 › on a 2x screen … › the pairing-code box has a visible 1px control border on the panel (light)   [see note]
  ✘   9 › the sidebar runs the full height of the window, and stays there when the content is taller
    Expected: >= 720
    Received:    552.25
  ✘  10 › pages that are not built yet look disabled, say so on screen and are skipped by the keyboard
    Error: Inbox … Locator: … .locator('[data-slot=\'not-built\']')  Expected: visible  Error: element(s) not found
  ✘  12 › a project opened from files for the first time on this Mac › says plainly that it is held …
    Locator: getByRole('region', { name: 'Project hold' })  Expected: visible  Error: element(s) not found
  3 failed, 10 passed
```

Note on the border test: its first form asserted Chrome's computed border width, and it passed against the old CSS too (Chrome reports a half-pixel border as `1px`, at 1x and at 2x). So it was not a failing test. It now also reads the served `.field` rule; with the old rule temporarily restored (a mutation, since reverted, UI and binary rebuilt) both the light and dark test failed: `Expected: "var(--line-width) solid var(--control)"  Received: "var(--hairline-width) solid var(--control)"`. The "no banner when not held" Playwright test also passed before the change, as expected (nothing was drawn); it guards the other direction.

`cargo nextest run -p am-app --test serve_browser`:

```
error[E0432]: unresolved imports `am_app::open_cli::ServeBrowser`, `am_app::open_cli::open_app_for_serve`
error: could not compile `am-app` (test "serve_browser") due to 1 previous error
```

`cargo nextest run -p am-app --test service_cli -E 'test(open_with_no_server)'`:

```
        FAIL [   1.552s] (1/1) am-app::service_cli open_with_no_server_says_how_to_start_one
    thread 'open_with_no_server_says_how_to_start_one' panicked at crates/am-app/tests/service_cli.rs:506:5:
     Summary [   1.553s] 1 test run: 0 passed, 1 failed, 14 skipped
```

`cargo xtask gen-types --check` after the two `#[ts(export)]` derives, before regenerating:

```
web/src/api/generated/ConfigHoldDto.ts: missing (the type is exported but not committed); run `cargo xtask gen-types` and commit web/src/api/generated
web/src/api/generated/UntrustedTextDto.ts: missing (the type is exported but not committed); run `cargo xtask gen-types` and commit web/src/api/generated
gen-types: FAILED with 2 finding(s)
```

After the change: vitest 36 passed; Playwright 13 passed on installed Chrome; `cargo nextest run -p am-app` 907 passed (1 skipped), and `-p am-api -p am-server -p xtask -p am-config` 893 passed (2 skipped); `gen-types --check`, `denylist`, `register`, `check-deps`, `check-forbid`, `runtime-paths`, `fixed-hosts`, `seam-guard`, `cargo fmt --check` and `cargo clippy --all-targets -D warnings` clean.

Not run: Playwright WebKit, Firefox and Edge (CI only). The extra fixture `fixtures/projects/valid-ui-unheld` is covered by `just validate`'s `valid*` glob in the commit gate (a manual `agentic validate` of it was refused by the commit hook, see the report).

## Finishes

- finished 2026-12-21T07:39:37Z, source f15936cdde1b
- finished 2026-12-21T08:33:45Z, source 88519aef3543
- finished 2026-12-21T09:51:55Z, source 0ed1b2e7c089
