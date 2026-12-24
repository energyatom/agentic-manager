# Round 2 review: AD-15 amendment, story 5.5 split (PR #269, 2026-12-24)

Scope: the whole change to the architecture document against `origin/main`, committed and uncommitted, read with AD-12 to AD-17, AD-48 and the three new Open Questions lines. Document text only; no code was read or run. The owner's decisions are taken as final.

**Verdict: no high finding. Two medium wording fixes before merge, three low.** No path was found that sends a key to an unconfirmed host, bypasses a lock, or lets a CLI token, run, tool, Proposal or the Assistant widen.

## Findings

### 1. MEDIUM: what the card asks for on add and remove is still not said (round 1 M6, open)

Words at fault: "each action goes only through the UI class with the confirm token" (*Retirement*), beside "the Account card removes by these same rules and steps and says the same sentence" (*Remove*).

- Migrate says "The token stands in for the typed ids". Add and remove say nothing, so web and server can each pick a typed id, a token, or both.
- AD-15 issues tokens for widenings and external-effect approvals, and says "A removal is not an `is_widening` kind", so a remove token has no rule behind it.
- An unfinished removal that the file no longer holds "asks for nothing" in the CLI; under *Retirement* the card needs a token.
- The `.memlog.md` line "Left open by the 2026-12-24 AD-15 amendment" lists the typed id for add as open. No owner answer closes it.

This is 5.5a's own scope.

Smallest fix, in *Retirement* after "which the CLI cannot present": "on the card, add and remove still ask for the typed id (and remove for the `yes`) beside the token, the server checks both, and the records keep the same `confirmation` values; remove takes a token although it widens nothing; finishing a removal the file no longer holds takes the token alone". This keeps the present behaviour. Dropping the typing instead is a choice to show the owner.

### 2. MEDIUM: the old-file hold covers opening but not Reload (round 1 M5, partly fixed)

Words at fault (AD-16): "is never refused at open for that file alone".

*Migrate* is still refused while the project "has an outside change not yet reloaded", and AD-17 makes the old file a validate error. The new text exempts only the old file's own appearance. If a git pull brings the old file and a seat edit together, migrate waits for a Reload. If Reload refuses on the validate error, Reload waits for migrate. After 5.5b no CLI route is left; the owner would have to move the file by hand. These ADs do not say whether Reload refuses on that error, so a builder may take either reading.

Smallest fix: "is never refused at open or at Reload for that file alone".

### 3. LOW: the check's limits are not in the owner's words

Words at fault: "on the Account card", "and the provider has a model list", "and the CLI makes no such check" (*New-key check*), against the Open Questions line "the new-key check also covers a key typed for a change or a first confirmation", which names no limit.

`change <id> --new-key` stays in the CLI and can complete a first confirmation, and epic 4 story 18's confirmed Reload also reads a new key (*Every path*). Both store it unchecked. That is no worse than today and may be what the owner meant, since the check was approved for the card, but the exclusion sits under "owner, final".

Smallest fix, in the Open Questions line: "on the Account card, for a provider that has a model list; a key typed in the CLI or in a confirmed Reload is not checked (architect's reading)", and name it to the owner.

### 4. LOW: a refusal in the writer's turn is not a clean refusal

Words at fault: "so an edit made in between refuses the migration instead of being overwritten" (*Migrate while the project is open* (1)).

The user-store records commit before the project half, so at that point the user list already holds the new Accounts. A screen saying nothing was changed would be false. *Migrate* also accepts an existing `--as` id only "on a re-run after a crash", which this is not.

Smallest fix: add "; this leaves what a crash between the two commits leaves, and a second run finishes it as after a crash".

### 5. LOW: whether an unreachable project blocks finishing a removal

Words at fault: "in a clear "removal unfinished" state with a way to finish it" (*Retirement*), beside "while any project of the root index could not be checked it removes nothing" (*Remove*).

A removal the CLI started with `--force`, and that stopped with the Account still in the file, runs the refusals again on the card. The card has no `--force`, so with a project on an unmounted disk it cannot finish until that disk is back. That follows from the owner's unmounted-disk decision, but the text does not say so.

Smallest fix: "finishing one that the file still holds carries *Remove*'s refusals, so the state also shows what blocks it".

## Round 1 high and medium findings

| Finding | State |
|---|---|
| Adversarial H1, rubric 2: check against AD-12, AD-17, AD-48 | Fixed: all three point to it; one `am-net` call, pinned to the confirmed address |
| Adversarial H2, rubric 3: token, retry | Fixed: a step inside the confirmed call, token redeemed first, a new call per retry |
| Adversarial H3: MCP and rendering refusal on the card | Fixed by the owner's decision, in *Retirement* and AD-13 |
| Adversarial M1: lock during the request | Fixed |
| Adversarial M2: existing keychain entry | Fixed: no request, entry not touched |
| Adversarial M3, rubric 4: 401, 403 and skip | Overtaken by the owner's decision, stated correctly |
| Adversarial M4: `user.lock` and the writer | Fixed; wording gap in finding 4 |
| Adversarial M5: hold with no rule | Fixed in AD-16 for opening; Reload left, finding 2 |
| Adversarial M6: what the card asks for | **Open**, finding 1 |
| Adversarial M7: disk that never returns | Overtaken by the owner's decision; finding 5 for unfinished removals |
| Adversarial M8: test server and the real Accounts file | Fixed: temporary home folder only, no fake terminal |
| Rubric 1: test server against the release guard | Fixed: its own am-e2e binary, no edge from `agentic` |
| Rubric 5: status of a refused key | Fixed: a call that stores nothing leaves no record |
| Rubric 6: "the one refusal that does not apply" | Fixed, rollback included |

## Owner decisions

Stated correctly, neither narrowed nor widened: migrate inside serve; the 401/403, skip and other-failure outcomes; no redirect to another host, redaction and status only; no refusal on the card's add and remove; AD-13's scope; the unmounted-disk words with no `forget`; no `--force`; retirement per verb with `change --new-key` kept; the test-only server and its release test. With a gap: which typed keys the check covers (finding 3), and the way to finish a removal (finding 5).

## Not checked

How the code treats the old Accounts file at open or Reload, and the story 5.5 ticket: both were outside this review by instruction. 5.5b's plan already tests the open case first; it should test Reload too.
