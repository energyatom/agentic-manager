---
title: 'The Skills section says what a first skill gives'
type: chore
ticket: '57'
created: '2027-01-01'
status: built
baseline_revision: 'd6fa819'
route: oneshot
route_source: auto
risk: low
context: ['{project-root}/AGENTS.md', '{project-root}/docs/owner-standing-rules.md']
source_seal: 9ff15ae189f7a2f750aa4ae09789ab94af32436d40ec148ff439ea61b2892308
---

<intent-contract>

## Intent

**Problem:** The seat card's Skills section says "Skills add instructions, never access." A seat's first skill gives it the tool `read_skill_file` (AD-38), so that is wrong (DR-612).

**Approach:** Put the caption of EXPERIENCE.md (Skills) on the card, word for word: "A skill adds instructions. The first one also lets this seat read the skill's own files." Correct every other sentence in `web/src`, `crates/` and `docs/config-schema.md` that says a skill never gives access. Words only: nothing that is confirmed, granted or undone changes.

</intent-contract>

## Implementation Notes

- The card and its file comment: `web/src/sheet/SkillsSection.tsx`. The caption keeps its class, `sheet-hint`; no style changes.
- `docs/config-schema.md`: the sentence under "Skills", and "A skill never adds a grant." under the capability table, which contradicts the sentence before it.
- `crates/am-config/src/lib.rs`: the crate comment says "a skill never adds a grant". The ticket's check covers `crates/`, so the comment is corrected; no Rust code changes.
- Read and left, because they are true: a tool a skill **asks for** is never given (`SkillAskDto`, `am-api`, `access_desk.rs`), nothing a skill **says** reaches the grants (`skills.rs`, `entities.rs`), no skill is in the capability table (`capability.rs`), and the sentence for a further skill (`seat_card.rs`).
- Unit test: `web/src/sheet/AccessSection.test.tsx`. Browser test: `web/e2e/skill-undo.spec.ts`, beside the helper that opens this card, at 1024×700, the minimum window of DESIGN.md (Layout).

### Red run

On the unchanged code, 2027-01-01. The browser test, on the test server `agentic-e2e` and the installed Chrome (`AM_E2E_CHANNEL=chrome npm run e2e -- skill-undo.spec.ts -g "Skills caption"`):

```
  ✘  1 [local-chrome] › e2e/skill-undo.spec.ts:117:3 › in the smallest window › the Skills caption fits the card in light and dark, with no axe violation (8.5s)
    Error: expect(locator).toBeVisible() failed
    Locator: getByRole('dialog', { name: 'D1-E1 seat sheet' }).getByRole('region', { name: 'Skills', exact: true }).getByText('A skill adds instructions. The first one also lets this seat read the skill\'s own files.', { exact: true })
    Expected: visible
    Timeout: 5000ms
    Error: element(s) not found
  1 failed
```

The unit test, `npm test -- src/sheet/AccessSection.test.tsx` (the printed page is cut here):

```
 FAIL  src/sheet/AccessSection.test.tsx > the card > attaches a skill by S, a filter and Return, and detaches with Delete
TestingLibraryElementError: Unable to find an element with the text: A skill adds instructions. The first one also lets this seat read the skill's own files..
      Skills add instructions, never access.
 Test Files  1 failed (1)
      Tests  1 failed | 35 passed (36)
```

### Result

- `npm test`: 730 of 730. `npm run build` (with the type check) passes.
- `skill-undo.spec.ts --repeat-each=3` on the installed Chrome: 12 of 12. At 1024×700 the caption is whole inside the card in light and dark, and axe finds nothing. WebKit, Firefox and Edge are left to CI.
- The title of a test in `web/e2e/agent-card.spec.ts` now says "a further skill gives instructions and no access": it attaches a second one. Its steps are unchanged; it was not run here, because it starts the real `agentic serve`. CI runs it.
- DR-612 can close once this is merged; the row is left to Sofia.

### How files were changed

Edit and Write only, but for `npm ci --ignore-scripts` (`node_modules`), `npm run build` (`web/dist`) and cargo builds (this worktree's build dir), none of them tracked, and `plan_gate.py finish` on this plan.

## Finishes

- finished 2027-01-01T07:34:20Z, source 9ff15ae189f7
