---
title: "'+ OpenAI-compatible URL' opens the dialog with that provider chosen"
type: feature
ticket: 31
created: '2026-12-27'
status: built
baseline_revision: '5e37d0ddb51fdd9241bbadf370962d1793491a74'
route: oneshot
route_source: auto
risk: low
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: []
deferred: []
source_seal: 4e97ef232c4eb1001756af2077a93ecce36ffb83d45c24d29fb927faba3f769c
---

<intent-contract>

## Intent

**Problem:** In the wizard's step 2, '+ OpenAI-compatible URL' opens the Add Account dialog with no provider chosen, the same as 'Add API key', because the dialog cannot be told one (DR-471). The dialog also leaves a typed key in its field when it closes, unlike Replace key (DR-464).

**Approach:** The dialog takes an optional starting provider. That one button passes OpenAI-compatible, so the address field is shown and has the focus; the provider can still be changed. Every other way in still opens with nothing chosen (RULE-20). The key field is emptied when it leaves the page. The id, the host before Add, the yes, the token and the new-key check do not change, and opening the dialog sends no request.

</intent-contract>

## Implementation Notes

Oneshot: about 25 lines of source in `web/src/accounts/AddDialog.tsx` and `web/src/wizard/ModelsStep.tsx`; the rest is tests. Risk low: no route, grant, token or stored value changes.

### Decisions

- **The starting provider's type is `"openai-compatible"` alone, not any provider.** A caller cannot pre-select a named paid provider without changing that type, which is RULE-20 kept by the compiler.
- **The key is emptied by an effect tied to the key field being there**, as Replace key does it with the field it captured. So it is emptied when the dialog closes in any way, and also when a refused first call takes the dialog back to its first step.
- The first red run is the Playwright tests in `web/e2e`, outside `src/`. The vitest file sits under `web/src`, which the tests-first hook keeps closed until a red run is logged, so it comes after that and before the source change.
- Playwright 1.65.1 wants Chromium build 1255 and this Mac has 1254, so the browser tests run here in the installed Google Chrome, by the repo's own switch `AM_E2E_CHANNEL=chrome`. Nothing was downloaded. CI runs the other browsers.

### Red run

Before any change under `src/`. In `web/`, `export CARGO_TARGET_DIR=~/cargo-target/s531 AM_E2E_CHANNEL=chrome && npx playwright test wizard.spec.ts -g "OpenAI-compatible"`:

```
  ✘  1 [local-chrome] › e2e/wizard.spec.ts:461:3 › an OpenAI-compatible URL › shows its host before Add and its models after (27.2s)
  ✘  2 [local-chrome] › e2e/wizard.spec.ts:489:3 › an OpenAI-compatible URL › whose server is stopped is not ready; Continue waits until it answers (6.5s)
  ✘  3 [local-chrome] › e2e/wizard.spec.ts:519:3 › the OpenAI-compatible row › opens at the address and sends nothing; another provider can be chosen (6.6s)
  ✘  4 [local-chrome] › e2e/wizard.spec.ts:538:3 › the OpenAI-compatible row › a typed key is gone once the dialog closes, and when it opens again (6.5s)
  ✘  5 [local-chrome] › e2e/wizard.spec.ts:561:3 › the OpenAI-compatible row › adds a server with the keyboard alone (6.6s)

    Error: + OpenAI-compatible URL: the provider
    expect(locator).toHaveValue(expected) failed
    Locator:  getByRole('dialog', { name: 'Add an Account' }).getByRole('combobox', { name: 'Provider' })
    Expected: "openai-compatible"
    Received: ""
  (5) Error: expect(locator).toBeFocused() failed
    Locator: getByRole('dialog', { name: 'Add an Account' }).getByRole('textbox', { name: 'Server URL' })
    Error: element(s) not found
  5 failed
```

The unit tests were then run from a scratch folder, against the unchanged source, with a config that only maps imports (`npx vitest run --config <scratch>/red531/vitest.config.mjs`):

```
 FAIL  add-dialog.test.tsx > which provider is chosen > is OpenAI-compatible from its own button, with the focus in the address and nothing sent
AssertionError: expected '' to be 'openai-compatible' // Object.is equality
 FAIL  add-dialog.test.tsx > which provider is chosen > can still be changed there, and the focus stays with the choice
AssertionError: expected '' to be 'openai-compatible' // Object.is equality
 FAIL  add-dialog.test.tsx > the typed key > is emptied when Cancel closes the dialog, and is not there when it opens again
 FAIL  add-dialog.test.tsx > the typed key > is emptied when Escape closes the dialog, and is not there when it opens again
AssertionError: expected 'sk-ant-canary-add-5a31-WXYZ' to be '' // Object.is equality
 FAIL  add-dialog.test.tsx > the typed key > is emptied when a refused call takes the dialog back to its first step
AssertionError: expected 'sk-ant-canary-add-5a31-WXYZ' to be '' // Object.is equality
 Test Files  1 failed (1)
      Tests  5 failed | 2 passed (7)
```

The two that pass are the ways in that must stay as they are: Add API key and the Accounts page's Add choose no provider.

## Review Triage Log

### 2026-12-27 — Review pass (round 1, one fresh read-only reviewer)

- verdicts: 2 findings — high 0, medium 0, low 2, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` The "opens again" half of the typed-key tests stopped at the dialog's first step, which never shows a key field, so it could not fail — both the browser test and the unit test now go on to the second step again and find the key field there empty.
  - `[low]` `[reject]` EXPERIENCE.md:185 still says "until then the dialog opens with no provider chosen", and DR-464 and DR-471 are still open — true, but the builder may not edit the UX spine or the register; left for Sally and Sofia, named in the PR body.

No round 2: round 1 fixed nothing medium or higher.

## Auto Run Result

- The wizard's "+ OpenAI-compatible URL" opens the Add Account dialog with that provider chosen and the focus in the address. The other three ways in (Add API key, the Accounts page, the seat sheet's model picker) still choose none.
- The dialog's key field is emptied when it leaves the page.
- Files: `web/src/accounts/AddDialog.tsx`, `web/src/wizard/ModelsStep.tsx`; tests in `web/src/accounts/add-dialog.test.tsx` (new), `web/e2e/wizard.spec.ts`, `web/e2e/accounts.spec.ts`, `web/e2e/model-picker.spec.ts`.
- Verified: typecheck clean; vitest 486 passed; Playwright in the installed Google Chrome 76 passed over the six specs that open an Account dialog, then the five changed wizard tests again after the review fix. WebKit, Firefox and Edge run first in CI.
- Follow-up review: not recommended.

## Verification

**Commands:**
- `cd web && npm run typecheck && npm test` -- expected: all pass
- `cd web && npx playwright test wizard.spec.ts accounts.spec.ts model-picker.spec.ts` -- expected: all pass (needs the built test server; CI runs every browser)

## Finishes

- finished 2026-12-27T17:02:44Z, source 4e97ef232c4e
