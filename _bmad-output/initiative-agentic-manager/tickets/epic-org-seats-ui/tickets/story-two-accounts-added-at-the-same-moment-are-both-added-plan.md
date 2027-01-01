---
title: 'Two Accounts added at the same moment are both added (5.72)'
type: bugfix
ticket: 72
created: '2027-01-01'
status: built
baseline_revision: '5fc09880588db320503121640418508c8da379d8'
route: full
route_source: pinned
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/crates/am-app/src/accounts/add.rs'
  - '{project-root}/crates/am-app/src/user.rs'
warnings: []
deferred:
  - summary: >-
      An add that looks while another process writes the Accounts file can be told that the file changed outside the app.
    evidence: |-
      Standing::read_with reads the file, then its latest History entry, then the pending intents, without user.lock. A write that lands between the first two reads looks like an outside change. It was so before this story, fails safe (nothing added or stored), and only the words are wrong. Read from the code, not reproduced.
    location: >-
      crates/am-app/src/user.rs:114
    severity: low
source_seal: 082c425f214698a8f73541c185eb93d320d7be15fbb78cc2c9eba290be5c7261
---

<intent-contract>

## Intent

**Problem:** `two_adds_at_once_take_turns_and_the_chain_verifies` fails by chance on macOS CI and stops merges: the second of two adds is refused because something changed since its sentence (DR-437).

**Approach:** Prove the cause with a test that fails every time and say whether it is the app or the test. Then make the smallest change, unless AD-15 or AD-17 asks for the binding as it is; in that case stop for the owner.

## Boundaries & Constraints

**Always:** A change to this Account, its key, what names it, what cannot be reached, or the file from outside the app still refuses the add.

**Never:** A retry, a wait or a weaker assertion in the test; a change to `change`, `replace key`, `remove` or `migrate`; an edit of the architecture.

</intent-contract>

## Code Map

- `crates/am-app/src/accounts/add.rs` -- `Reads::digest` puts the whole file's SHA-256 in the binding; `add` plans again and compares it before the key check and before the lock. `Reads::still`, called by `commit` under `user.lock`, is the later look.
- `crates/am-app/src/user.rs` -- `Standing::still` accepts new bytes that the app's own later History entry wrote, with the id as it was.
- `crates/am-app/tests/accounts_card.rs` -- `an_add_planned_on_an_older_state_is_refused` (story 5.5a) requires the refusal after the app itself added another Account.
- `change_card.rs`, `replace_key.rs`, `remove.rs` (both of its bindings) and `migrate.rs` (move and rollback) bind the whole file's hash in the same way. Not changed here.

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-app/tests/user_accounts.rs` -- force the order of the chance test -- one add, one refusal, every time
- [x] `crates/am-app/tests/accounts_card.rs` -- change things during the key check -- holds the look under the lock to AD-15
- [x] `crates/am-app/src/accounts/add.rs` -- `Reads::still` compares the same hash as the confirmation -- both looks are equally strict

**Acceptance Criteria (option B):**
- Given two adds that were both shown their sentence, when the first is added and the second then answers, then the second is refused, to start again; only the first is in the file, no key of the second is stored, and the audit chain verifies. Started again, the second is added.
- Given an add in its key check, when the app adds another Account, then the look under the lock refuses it, with no Account added and no key stored.
- Given the same hold, when the same id is added, the file is changed by hand, a project names the id, a project cannot be reached any more, or a key appears under the id, then the add is refused in that case's own words.

## Implementation Notes

### Cause

It is the app's behaviour, not a race that only the test has. The add's confirmation holds the hash of the whole Accounts file. When another add is saved after the sentence and before the answer is compared, the hashes differ and the add is refused, before any key check and before the lock. When the other add is saved after that comparison, the look under the lock lets it pass. The chance test meets either order.

### Red run

The order is forced with the fake terminal's `line_and`: the first add waits at its id prompt while the second runs from start to end. No `src/` file was changed.

`cargo nextest run -p am-app --test user_accounts --test accounts_card --no-fail-fast -E 'test(an_add_goes_on_after_another) | test(an_account_added_during_the_key_check) | test(an_add_planned_on_an_older_state) | test(two_adds_at_once)'`

```
FAIL [   0.078s] (1/4) am-app::user_accounts an_add_goes_on_after_another_account_was_added_since_its_sentence
thread 'an_add_goes_on_after_another_account_was_added_since_its_sentence' panicked at crates/am-app/tests/user_accounts.rs:932:5:
assertion `left == right` failed: the first add: 
agentic: Something this was built on changed since you were shown it: this Mac's Accounts, its key, or what names it (now nothing). No Account was added and no key was stored; start again to see how things are now.
  left: 1
 right: 0
PASS [   0.098s] (2/4) am-app::accounts_card an_account_added_during_the_key_check_does_not_refuse_the_add
PASS [   0.107s] (3/4) am-app::user_accounts two_adds_at_once_take_turns_and_the_chain_verifies
PASS [   0.126s] (4/4) am-app::accounts_card an_add_planned_on_an_older_state_is_refused
Summary [   0.127s] 4 tests run: 3 passed, 1 failed, 125 skipped
```

Repeated with `--stress-count 20`: `20/20 stress run iterations: 0 passed, 20 failed`.

### Red run 2, after the owner's decision (option B)

The tests now ask for what AD-15 says. No `src/` file was changed yet.

`cargo nextest run -p am-app --test user_accounts --test accounts_card --no-fail-fast -E 'test(after_another_account_was_added) | test(during_the_key_check) | test(an_add_planned_on_an_older_state) | test(two_adds_at_once)'`

```
PASS [   0.059s] (1/5) am-app::user_accounts an_add_is_refused_after_another_account_was_added_since_its_sentence
FAIL [   0.077s] (2/5) am-app::accounts_card an_account_added_during_the_key_check_refuses_the_add
thread 'an_account_added_during_the_key_check_refuses_the_add' panicked at crates/am-app/tests/accounts_card.rs:899:10:
something changed during the key check: AccountDoneDto { id: "cloud", words: "Added the Account 'cloud' (anthropic, https://api.anthropic.com) to this Mac's Accounts. Its key is in the Keychain.", ... key_check: Some("200") }
FAIL [   0.099s] (3/5) am-app::user_accounts two_adds_at_once_take_turns_and_the_chain_verifies
thread 'two_adds_at_once_take_turns_and_the_chain_verifies' panicked at crates/am-app/tests/user_accounts.rs:902:9:
one add and one refusal, not 2 adds
PASS [   0.128s] (4/5) am-app::accounts_card an_add_planned_on_an_older_state_is_refused
PASS [   0.526s] (5/5) am-app::accounts_card any_other_change_during_the_key_check_still_refuses_the_add
Summary [   0.526s] 5 tests run: 3 passed, 2 failed, 125 skipped
```

## Plan Change Log

- 2027-01-01, owner decision, option B: AD-15 stays as written. The look under the lock becomes as strict as the first, and the chance test gets a forced order that ends with one add and one refusal. This replaces the ticket's "both are added" and its "both looks allow another Account's write"; the ticket's text is Sofia's to align. `change`, `replace key`, `remove` and `migrate` keep their whole-file binding and are not touched.

## Review Triage Log

### 2027-01-01 — Review pass
- verdicts: 4 findings — high 0, medium 1, low 3, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` the rewritten chance test could still fail by chance — real: the first look reads the file, its latest History entry and the pending intents without the lock, so a write landing between those reads is refused as "changed on disk outside the app", not with the asserted words. The test now lets the second add answer only after the first has ended.
  - `[low]` `[patch]` the order was not forced, only its start — same fix. My separate test of that order became the same test, so the two are one, under the old name.
  - `[low]` `[patch]` the test of the other changes did not check why each was refused — each case now asserts its own words.
  - `[low]` `[patch]` no case for a project that cannot be reached any more — added.

## Design Notes

**The change.** `read` still refuses, under the lock, a file with a problem, an outside change and an id already there, so comparing the hash drops no check. `Standing::still` in `user.rs` stays as it is: `remove` and `migrate` use it.

**Why it stopped first.** AD-15, *Open*, on `add`, `change` and `remove`: "anything that changed since the sentence was shown (the file's bytes, the id, the references) refuses the command, to be run again." The fix this ticket describes would let a change of the file's bytes through. The ticket and the owner's standing rules both stop here. The fix would also reverse the "The file." part of `an_add_planned_on_an_older_state_is_refused`.

The look under the lock is already more lenient than that sentence, since story 2.12, so code and architecture disagree today whichever way the owner decides.

**The choices the owner had** (B was chosen, 2027-01-01).

- **A. Allow it.** AD-15 is amended first: an add is not refused because the app itself wrote another Account since the sentence. Then both looks allow that and nothing else, and the 5.5a test changes to match. The binding must still refuse a file that has no History entry and changed, because `outside_change` does not judge such a file.
- **B. Keep AD-15 as written.** The app's refusal before the lock is right. The chance test is then wrong to expect two successes and is rewritten with a forced order, and the look under the lock should become as strict.

## Verification

**Commands:**
- `cargo nextest run -p am-app --test user_accounts --test accounts_card --stress-count 200 -E 'test(two_adds_at_once) | test(during_the_key_check)'` -- the chance test with the two new ones: `200/200 stress run iterations: 200 passed`. Most of it ran beside the next command, so not quite alone.
- The same two files whole, in parallel, `--stress-count 50 -E 'not test(waits_its_bounded_time)'` -- the chance test under load: `50/50 stress run iterations: 50 passed`.
- `just check` -- run by git's pre-commit on the commit; its result is in the PR.

## Auto Run Result

The cause was the app's two looks disagreeing, and a test that expected what AD-15 does not allow. By the owner's option B the look under `user.lock` is now as strict as the first, and the chance test has a forced order.

- `crates/am-app/src/accounts/add.rs`: `Reads::still` compares the hash the confirmation is bound to.
- `crates/am-app/tests/user_accounts.rs`: the chance test, reordered and with its new ending.
- `crates/am-app/tests/accounts_card.rs`: two tests of the look under the lock.

Review: one pass, four findings patched (one medium, three low), one low deferred. No follow-up pass is recommended by the count; the owner asked for a separate verify-only reviewer.

Left over: the ticket's title and text still describe option A. The wrong words of the deferred finding can still be shown to a person.

## Finishes

- finished 2027-01-01T17:25:06Z, source 082c425f2146
