# Review: AD-15 amendment of 2026-12-24 (story 5.5 split), rubric and reality check

Scope: the uncommitted change to AD-15 (*Test server*, *Migrate while the project is open*, *Remove*, *New-key check*, *Retirement*), its two Open Questions lines and the three `.memlog.md` lines. Read against the owner's words and the code in this worktree. No code was built or run.

**Verdict: changes needed before commit.** Every owner decision is present and the migrate proposal is sound and clearly marked as a proposal. Two sentences do not hold: the test server's design is refused by the existing release guard, and the new-key check contradicts AD-17 and has no path in `am-net`. Four smaller wording gaps should close with them.

## Findings

### 1. HIGH: the test-server design is what the existing guard forbids

Words: "`FakeSecretStore` stays in am-testkit, which non-test code may link only as an optional dependency of that feature" and "the guard test above keeps covering every build without the feature".

The guard is `xtask/tests/release_deps.rs`. It does not look at one build. It walks declared edges and counts an optional dependency as reached ("some feature can turn it on"), and three checks fail on this design:

- `am_testkit_is_never_a_non_dev_dependency_of_the_agentic_binary`: an optional edge from am-app to am-testkit is an offender, and so is any feature of a linked crate that enables am-testkit.
- `the_guard_finds_a_normal_edge_to_the_test_kit`: asserts that the optional edge is found.
- `am_app_sources_never_name_the_test_kit`: `crates/am-app/src` may not name `am_testkit` at all.

So the second quote is false as written, and 5.5a would have to weaken a guard the owner asked for on 2026-11-22 (it also keeps `FakeTerminal` out). The text does not say so.

The owner's words need only a test-only build feature that is never in a release. A test-only server binary in `am-e2e` behind a feature meets them and leaves the guard alone: am-e2e is exempt from the dependency matrix, nothing in `agentic` depends on it, and it already has a helper binary (`src/bin/extract_child.rs`).

Smallest fix, replacing the `FakeSecretStore stays in am-testkit...` sentence: "The server is a binary of am-e2e that requires that feature; `agentic` and the crates it links gain no edge to am-testkit, optional or not, so the guard test above stays as it is."

### 2. HIGH: the new-key check contradicts AD-17, and `am-net` has no path for it

Words: "It is one model-list request through `am-net`" and "The key is held in memory only".

- AD-17 says Account keys are taken in by commands "which pass a key straight to the keychain", and that the `/api/v1` exchange carries "the Account card's key on its way to the keychain". The check uses the key before the keychain. AD-17 is unchanged and AD-15 does not name the exception.
- In the code, `am-net` reads a key only from the `SecretStore` by Account id (`AuthRef` holds a scheme and an id; "keys are read from the `SecretStore` here and nowhere else"). It sends one only when a confirmation stamp from the directory names the endpoint. A caller that sets a credential header itself is refused. A new Account has no list entry, no record and no keychain entry, so the request cannot be sent today.

Without a rule, a builder may store the key first, or open a general "send this key" path.

Smallest fix, after "just confirmed;": "`am-net` takes the key as a `SecretString` through one call used only by this check, pinned to that endpoint; this is the one exception to AD-17's 'straight to the keychain' and to *Key use*'s record check". Add one clause in AD-17 pointing here.

### 3. MEDIUM: what happens after a failed check cannot be built as written

Words: "is dropped when it ends unless the add stores it" with "nothing is stored until the person tries again or chooses to add without the check".

The key is dropped when the request ends, yet the next step needs it. The confirm token is also single use (`confirm.rs`, `take` removes it), so a retry has no confirmation left. The text does not say whether the person types the key again or confirms again.

Smallest fix: "Trying again, or adding without the check, is a new call with its own confirm token that carries the key again; the server keeps no key between calls."

### 4. MEDIUM: "never stored" for 401 or 403 is an inference shown as the owner's decision, and it clashes with skip

Words: "A key the provider refuses (401 or 403) is never stored", under "added 2026-12-24, owner, final".

The owner approved the check and the skip, and did not decide this. The memlog lists it as an assumption; AD-15 does not. "Never" also conflicts with "The person can skip the check": may a person skip after a 401? A 403 on a model list can also mean the key lacks that one permission (provider behaviour, not checked here), so a usable restricted key could be shut out. "The check belongs to the add alone" is the same kind of inference, though it says a wider use needs the owner.

Smallest fix: mark it "(architect's assumption, for the owner to confirm)" and say "is not stored by that call; the person may still add it without the check", or state that skip is refused after a 401.

### 5. MEDIUM: "only the status is recorded (in the `account_added` entry...)" has no place for a refused key

After a 401 or 403 no `account_added` is written, so the status is recorded nowhere. A redirect to another origin is also audited by `am-net` itself as `egress.blocked`, with scheme, host, port and reason. That holds no secret, but it is more than "only the status".

Smallest fix: "recorded in the `account_added` entry when the add is made; a check that ends without an add records nothing beyond AD-12's own blocked-call entry".

### 6. MEDIUM: in the migrate proposal, "The one refusal that does not apply" is not the only one

*Migrate* also refuses without a real terminal and while `agentic serve` holds the project. Neither can apply inside serve. "The token stands in for the typed ids" also leaves out the rollback, which asks for the word `rollback`. The bound plan leaves out the backup and its manifest, which are what a rollback writes from.

Smallest fix: "Besides the terminal and project-lock rules, which (3) and (1) replace, the one refusal that does not apply is...", "stands in for the typed ids and the typed `rollback`", and add "for a rollback, the backup and its manifest" to the bound list.

### 7. LOW: smaller wording

- *Retirement*: "**5.5a** ships the Accounts page, add (...) and remove" drops the owner's "card states". Fix: "the Accounts page with its card states".
- *New-key check*: "for a provider that has a model list" is a condition the owner did not set, and it is unclear for `openai-compatible`. Name the providers. "the app may test" reads as optional for the builder; "the app tests, unless the person skips it" is what was approved.
- *New-key check*: a redirect within the same origin is not addressed beside "one model-list request". `am-net` follows up to 3 for GET. Say it counts as part of that request, or that no redirect is followed.
- *New-key check*: say that `user.lock` is not held during the request. *Open* implies it, and a slow provider would otherwise block every Account command.
- *Migrate while open* (2): "The request carries no path or project id" and "one that names another project is refused" need strict body parsing to both hold. Fix: "a body with any other field is refused".
- *Remove*: the card points to `agentic projects forget` "for one whose folder is gone", which matches AD-32 (forget refuses a folder that still exists). A project that exists but cannot be read gets no next step. One clause would do: "for any other, make its folder reachable".
- **Binds** does not list `am-net`, `am-providers` or the test crates, which the new text now binds.

## Part 1: owner points

| Owner point | Present | Narrowed or widened |
|---|---|---|
| Split 5.5a / 5.5b | Yes | "card states" dropped (7). The unfinished-removal view is added to 5.5a; the memlog calls it an assumption, AD-15 does not |
| No `--force` on the card: refuse, list, point to forget | Yes | No. Listing all projects, unlike the CLI's count, is stated |
| Migrate inside serve, needed before 5.5b only | Yes, as a PROPOSAL and an Open Question | Rollback and lifting the owner-uid-children refusal are both named in the Open Question |
| Check: one model-list request, only to the host just confirmed | Yes | Provider condition added (7) |
| Check: key in memory only | Yes | Unclear after a failure (3); conflicts with AD-17 (2) |
| Check: no redirect to another host | Yes | Tightened to host, scheme or port; safe |
| Check: 4.49 redaction, only status recorded, skippable | Yes | Gaps in 4 and 5 |
| Test server: test-only feature, never released, with a test | Yes | The design breaks the present guard (1) |

*Enforceable:* yes, apart from findings 1 to 3. "No release job turns it on" has nothing to test yet, because CI has no release job until epic 11.

*Other ADs:* only AD-15 and the Open Questions lines changed, plus the memlog. AD-17 needs the clause in finding 2. AD-17's "epic 5 story 5" mentions are covered by the new "Wherever this document says" sentence. If the owner confirms the proposal, AD-16 should also carry (2)'s rule that a project still holding the old Accounts file opens held.

## Part 2: what the code supports

**Already there**

- Confirm token: `confirm.rs` binds a token to the session, its live socket, an item and a free decision string, for two minutes and one use. `reload.rs` already binds a files hash and the widening list this way, so a plan digest fits. `guard.rs` refuses the CLI token on UI-class routes.
- Migrate makes no key call: `migrate.rs` contains no `SecretStore` call, as (4) needs.
- Migrate order matches (1) and (4): project lock, then `user.lock` for the re-read and the user records, then released; then backup, hash checks and one `ConfigMigration`. `user.lock` is not held during the project write.
- Hold: `grant_hold.rs` reads the files again on each check, holds a project whose config has errors, and still reports other widenings, as (5) needs.
- Redirects: the transport follows none itself. `am-net` re-checks each hop against the Account's pinned endpoint, so another origin is refused.
- Redaction: `send_cancellable` redacts a non-200 body, `readable_message` redacts again after JSON unescaping, and AD-17 has every `SecretString` register its value, so a typed key is covered.

**5.5a must add**

- The Accounts routes and page, the card's add and remove, and the view of an unfinished removal.
- The in-memory key path in `am-net` (2) and a cloud model-list request. The only model lists in `am-providers` are the local ones in `local.rs`.
- Card wording for a refused key. `accounts/error_words.rs` tells the person to run `accounts change <id> --new-key`, which is wrong for an Account not yet added.
- *Key shape* on the card's field.
- The test server. Today `web/e2e/server.ts` starts the ordinary debug `agentic serve`, and the serve code in `main.rs` I read calls `am_app::keychain()` directly, so the store must become a parameter. CI's web job and `just web-e2e` must build the new binary.
- The release test. It should read the dependency and feature graph or a release build, not `target/debug/agentic`, which `cargo nextest run` may build with am-app's `test-support` feature on.

**5.5b must add**

- A split of `migrate.rs` into plan and commit. Today `migrate()` mixes prompts, `open_project_unchanged` (which takes the project lock) and writes in one function, so "through the same code" is a refactor, not a call.
- The same for `rollback()`, which reads the user file but never takes `user.lock`. The proposal's re-read "under `user.lock`" is new behaviour for it.
- A digest over the plan listed in (3), the preview and the two routes.

**False or unproven claims**

- False: "the guard test above keeps covering every build without the feature", given an optional dependency (1).
- Imprecise: "The one refusal that does not apply" (6).
- **Not checked:** whether a project that still holds the old Accounts file opens at all today. I was told not to look into how the crates handle that file, nor at `runtime.rs` 1250-1305. The text says "must therefore open held", which reads as a requirement. From `grant_hold.rs` and AD-17's validate error I would expect a served project to report itself held, but that is an inference; 5.5b's plan should test it first.
