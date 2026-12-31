---
title: "Undo after detaching a seat's only skill opens the two-step confirmation"
type: chore
ticket: '48'
created: '2027-01-01'
status: built
baseline_revision: '25ae6aa'
route: oneshot
route_source: auto
risk: high
context: ['{project-root}/AGENTS.md', '{project-root}/docs/owner-standing-rules.md']
source_seal: efc83d130739c7aff165dcbb48de09655068a606aa412ab9856bd6714ed3f524
---

<intent-contract>

## Intent

**Problem:** A seat's first skill gives it the tool `read_skill_file`. Detaching the only skill takes it away in one step, and Undo gives it back, which widens the seat. No test shows whether the app then confirms, refuses, or writes at once (DR-577).

**Approach:** Test the real behaviour first, through the API and in the browser. Where the app does not open the two-step confirmation, change it to do so through story 5.10's path (`plan_undo`, `undo_confirmed`). If every test passes on the old code, add only the tests and say so here and in DR-577. `is_widening` is not loosened, Undo of detaching one of several skills stays one step, and a Restore that widens is still refused. The same commit corrects `START-HERE.md` line 16 in the ticket's words.

</intent-contract>

## Implementation Notes

- API: `crates/am-e2e/tests/trust/widening_skill_undo.rs`, through the real routes, access desk, editor and config writer. It is a new trust file, so it has its `[[test]]` target in am-e2e's `Cargo.toml`; no dependency changes.
- Browser: `web/e2e/skill-undo.spec.ts`, on Company A (`card-seats`) and the test server `agentic-e2e`, whose Keychain is in memory. ⌘Z and the toast's Undo each have a test.

### Red run

**On the unchanged code** (2027-01-01, nothing under any `src/` touched) every test passes: the app already opens the confirmation. So, as the ticket says for this case, the story adds only tests.

`cargo nextest run -p am-e2e --test widening_skill_undo --test trust_targets --no-fail-fast`

```
        PASS [   0.695s] ( 8/10) am-e2e::widening_skill_undo undo_of_detaching_one_of_two_skills_is_one_call
        PASS [   0.772s] ( 9/10) am-e2e::widening_skill_undo undo_of_detaching_the_only_skill_is_confirmed_and_written_once
        PASS [   0.824s] (10/10) am-e2e::widening_skill_undo no_other_token_gives_the_skill_file_tool_back
     Summary [   0.828s] 10 tests run: 10 passed, 0 skipped
```

`AM_E2E_CHANNEL=chrome npm run e2e -- skill-undo.spec.ts`, on the installed Chrome:

```
  ✓  1 › Undo by ⌘Z of detaching the only skill asks first, and Return keeps the access as it is (6.1s)
  ✓  2 › Undo by the toast of detaching the only skill asks first, and Return keeps the access as it is (6.3s)
  ✓  3 › with another skill left, detaching one and its Undo ask nothing (4.9s)
  3 passed (19.0s)
```

An earlier browser run failed 3 of 3 while opening the card, before any skill was touched. The test server held an old UI: a first `cargo build`, started by mistake in the main checkout's folder and stopped, had left an `am-server` in this worktree's build dir with the main checkout's `web/dist` of 27 December in it. After `npm run build` and `cargo build` in this worktree the right UI was in the binary. That run says nothing of the app.

**On a trial change**, made after the entry above and put back: in `crates/am-config/src/widening.rs` the grants loop skipped `read_skill_file` (`g != "read_skill_file" &&`), so the classifier no longer saw the widening and Undo wrote at once. The tests of the only skill fail, each because it was not asked; the two-skill tests still pass, as they should.

```
        PASS [   1.850s] (1/3) am-e2e::widening_skill_undo undo_of_detaching_one_of_two_skills_is_one_call
        FAIL [   1.878s] (2/3) am-e2e::widening_skill_undo undo_of_detaching_the_only_skill_is_confirmed_and_written_once
    assertion `left == right` failed: HTTP/1.1 200 OK
      left: 200
     right: 202
        FAIL [   1.889s] (3/3) am-e2e::widening_skill_undo no_other_token_gives_the_skill_file_tool_back
    assertion `left == right` failed: HTTP/1.1 200 OK
      left: 200
     right: 202
     Summary [   1.890s] 3 tests run: 1 passed, 2 failed, 0 skipped
```

```
  ✘  1 › Undo by ⌘Z of detaching the only skill asks first, and Return keeps the access as it is (15.6s)
  ✘  2 › Undo by the toast of detaching the only skill asks first, and Return keeps the access as it is (10.4s)
    > 67 |     await expect(review(page).getByRole("list", { name: "Changes" }).getByRole("listitem")).toHaveCount(1);
    Expected: 1
    Received: 0
  ✓  3 › with another skill left, detaching one and its Undo ask nothing (6.1s)
  2 failed
  1 passed (36.1s)
```

### Result

- The app does what the owner decided in DR-577. No source file changes; DR-577 closes.
- The confirmation names the tool by its id: "Gives seat d1-e1 the tool read_skill_file."
- Seen and left alone, since no ticket asks for it: the card's Skills section still says "Skills add instructions, never access." (`web/src/sheet/SkillsSection.tsx`), which the new wording of AD-38 no longer fits for a first skill. For Sofia.
- After the source was put back: the Rust tests 3 of 3; the browser tests 14 of 15 with `--repeat-each=5`, then 60 of 60 with `--repeat-each=20`. The one failure came before the Undo: the skill was detached and saved, but the card's next read failed with "Could not reach the local server", so the card did not change. That is the open flake DR-526 (story 5.14 finds its cause); the sighting is added to its row. No retry or longer limit was added here.
- Browsers: run here on the installed Chrome only. WebKit, Firefox and Edge are left to CI.

### How files were changed

Edit and Write only, but for: `npm ci --ignore-scripts` (`node_modules`), `npm run build` (`web/dist`) and cargo builds (this worktree's build dir), none of them tracked; `cargo fmt`; and `plan_gate.py finish` on this plan. `widening.rs` was changed for the trial and put back, both with Edit.

## Finishes

- finished 2026-12-31T18:56:55Z, source efc83d130739
