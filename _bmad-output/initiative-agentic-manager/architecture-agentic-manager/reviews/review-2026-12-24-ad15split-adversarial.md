# Adversarial review: AD-15 amendment, story 5.5 split (2026-12-24)

Scope: the uncommitted change to AD-15 (*Test server*, *Migrate while the project is open*, *Remove*, *New-key check*, *Retirement*) and the two Open Questions lines, read against AD-4, AD-6, AD-7, AD-12 to AD-17, AD-32 and AD-48. Document text only: no code, ticket or crate was read. The owner's decisions are taken as final; each fix below only words them.

**Verdict: fix before commit.** No path lets a run, tool, Assistant or CLI token widen. Three high findings would let 5.5a be built incompatibly or leave the owner with no way to act.

## High

### H1. The new-key check is a request AD-12 and AD-48 forbid
Words at fault: "It is one model-list request through `am-net`, sent only to the scheme, host and port just confirmed".

- AD-12: "Each request carries its seat and Account (or is the one skill-import request kind below)".
- AD-48: an Account request goes only to an endpoint "read only from the user-level Account list and confirmed by its AD-15 record".
- At check time the Account is in neither the list nor the user store.

Two builds: one passes a free URL and key to `EgressClient`, opening a general fetch path; the other writes the Account and record first so the pin exists, then deletes them on a 401, which breaks "no keychain entry, Account or confirmation record is written". The same gap reaches AD-17, where the Account commands "pass a key straight to the keychain".

Smallest fix: add to AD-12 and AD-48 one more request kind: "AD-15's *New-key check*: no seat, a not-yet-stored Account, its pin taken from the redeemed confirmation, GET of the provider adapter's model list only, reachable only from the UI add handler". In AD-17, change "pass a key straight to the keychain" to "pass a key to the keychain, for a UI add after AD-15's *New-key check*".

### H2. Whether the check is tied to the redeemed confirm token is not said
Words at fault: "The check runs only after the owner has confirmed the add" and "nothing is stored until the person tries again or chooses to add without the check".

The confirm token is single-use, bound to one request and valid for 2 minutes; the key is "dropped when it ends". Unit A (am-server) redeems the token, checks, gets a timeout and drops the key and the token. Unit B (web) offers "Add without the check" and re-sends the same token: refused every time. Alternatively a builder adds a separate check route that takes an address and a key, with "confirmed" known only to the browser; a key can then go to a host the server never saw confirmed.

Smallest fix: "The check is a step inside the confirmed add call, never a route of its own: the server first redeems the confirm token, bound to the id, provider, scheme, host, port, key state and whether the check is skipped, and takes the address from it. Trying again or adding without the check is a new confirmed call with a new token and the key sent again. Nothing bound or recorded is derived from the key."

### H3. Do the card's add and remove keep the refusal for an enabled MCP server?
Words at fault: "Its refusals are the same too" (*Remove*, existing) beside the new "The one refusal that does not apply is the one for an enabled stdio or loopback-HTTP MCP server or a Source with `render: true`", said of migrate only.

AD-13 also says `add`, `change`, `remove` and `migrate` "stay refused while any reachable project enables" such a server. Because the exemption is now written for migrate alone, a 5.5a builder following the text refuses add and remove on the card. As 5.5a also removes the CLI verbs, an owner with one MCP server enabled in any project can then add or remove no Account at all. Another builder follows *Who may decide* and allows it.

Smallest fix, in *Retirement*: "The refusal for an enabled stdio or loopback-HTTP MCP server or a `render: true` Source guards CLI decisions only; no UI-class Account action carries it." Then drop the reason from migrate (4) or point it here, and in AD-13 write "the CLI's `add`, `change`, `remove` and `migrate`". For migrate this stays part of the proposal the owner confirms.

## Medium

### M1. Lock held across the network request
Words at fault: "It is one model-list request through `am-net`" (no lock rule).

*Add* holds `user.lock` "for a fresh re-read and the write", and the check sits between confirmation and write. A builder who takes the lock, re-reads, checks and writes obeys every rule, yet a slow provider then blocks each *Key use* re-check that waits on the lock, in every process on this Mac, until the bounded wait refuses.

Smallest fix: "No lock is held during the request; `user.lock` is taken after it, for the fresh re-read and the write, and a changed file, id or reference refuses the add and drops the key."

### M2. Existing keychain entry under the id
Words at fault: "A key the provider refuses (401 or 403) is never stored: no keychain entry ... is written."

*Add* reuses an existing entry and asks for the stored key to be typed and to equal it. The new text does not say whether that typed key is a "newly typed key". One build sends it to the provider before comparing it, so a wrong or unrelated key leaves the Mac; another, on 401, deletes the older entry in cleanup.

Smallest fix: "When an entry already exists under the id, *Add*'s stored-key rule runs first and no check is made; a refused check never touches an existing entry."

### M3. "Never stored" against "can skip"
Words at fault: "The person can skip the check. A key the provider refuses (401 or 403) is never stored".

After a 403 (for example a restricted key with no permission to list models), may the person add the same key with the check skipped? One builder allows it; another reads "never" literally and must remember the refused key, against "held in memory only, for that one request".

Smallest fix: "The refusal ends that add; the app does not remember the key, and a new add may skip the check." If the owner meant the opposite, that needs their word.

### M4. Migrate: user.lock and the project writer
Words at fault: "`user.lock`, which is taken only for the fresh re-read and the user-store writes, never ... while waiting for the project's writer".

User-store records commit first and the project's `ConfigMigration` second, through a writer shared with runs and UI edits. Two builds: (a) release `user.lock`, then queue the writer; a seat edit that lands in between changes a file the token was bound to, and the rename overwrites it; (b) run the whole migration as a writer command that waits for `user.lock`, stalling every run's journal writes. Both obey the text.

Smallest fix: "The project files' bytes are checked again inside the project's config-write turn, just before its intent row; a difference there refuses that half, leaving the state a crash between the two commits leaves, which a second run finishes. The writer task never waits for `user.lock`."

### M5. The legacy-file hold has no rule behind it
Words at fault: "must therefore open held (AD-16: no run, schedule, trigger or Source load starts) and never be refused at open for that file alone".

AD-16's hold exists only for widenings and is lifted by the two-step confirmation. A builder reusing it lets the owner confirm the hold away while the file is still there, although AD-17 makes that file a validate error. Also, migrate is refused while the project "has an outside change not yet reloaded"; if the file itself arrived from outside (a git pull), a Reload that rejects the validate error and a migrate that waits for the Reload block each other, and after 5.5b there is no CLI route either.

Smallest fix: "This hold is not a widening: no confirmation lifts it, only migrate or the file's removal does. The legacy file's own appearance is not an outside change that refuses migrate." Add the matching clause in AD-16. It belongs in the proposal the owner confirms.

### M6. What the person types on the card
Words at fault: "each action goes only through the UI class with the confirm token", against *Remove*'s "removes by these same rules and steps" and migrate's "The token stands in for the typed ids".

Only migrate says the token replaces typing, so for add and remove the web builder may send a typed id and `yes`, a token, or both, and am-server may require another set. Remove is also "not an `is_widening` kind", and AD-15 issues tokens only for widenings and external-effect approvals. The `confirmation` value the card's records carry is not named.

Smallest fix, in *Retirement*: state once, for add and remove, whether the token replaces the typed id and `yes` or comes with them; that remove takes a token although it widens nothing; and the `confirmation` value recorded. The architect should pick; if typing is dropped for Remove, the owner should be told.

### M7. A remove blocked by a disk that never returns
Words at fault: "points to `agentic projects forget` (AD-32) for one whose folder is gone".

AD-32 calls a recorded root gone "only when its volume is mounted and its file id is absent". A project on a lost external disk is unreachable but not gone, so the card gives no advice, and `forget` may refuse or accept it depending on the builder. With `--force` retired by 5.5a, that Account could never be removed. A removal the CLI started with `--force` could not be finished on the card either.

Smallest fix, no `--force` needed: in *Remove*, "for one on a disk that is not mounted, the card says to connect the disk or, if it is lost, to forget it by name"; in AD-32, "`--project` also accepts a project whose volume is not mounted, saying so before the yes".

### M8. The test server can touch the real Accounts file
Words at fault: "no env var, flag or setting of a release binary stands in for it".

The rule keeps the fake out of releases but not the test build away from the owner's data. Started under the real `HOME`, it writes the real `accounts.yaml` and user store while keys go to the fake: an add records `key: stored` with no real entry, and a remove records `deleted` while the real key stays in the Keychain. Linking am-testkit also brings in its fake terminal, which the text above still calls "a dev-dependency".

Smallest fix: "A build with the feature refuses to start unless its app data dir is a fresh one the test run made, and it never uses am-testkit's fake terminal." (A marker file the test harness writes there would do, since AD-13 allows no variable that names another app data dir.)

## Low

- **L1.** "The key is held in memory only ... and is dropped when it ends": AD-17 registers every `SecretString` with the process-wide redaction registry, so the value outlives the request. Add "(the redaction registry aside)".
- **L2.** "a redirect to any other host, scheme or port is not followed": a same-host redirect is left open, and AD-12 follows up to 3, which is more than "one request". Say "no redirect is followed".
- **L3.** "only the status is recorded (in the `account_added` entry ...)": *Record* lists that entry's fields without it. Name the field there, and say that an absent field means no check was made.
- **L4.** "The check belongs to the add alone": Undo of a remove "takes a new key, as an add does". Say whether that Undo runs the check, and that it belongs to 5.5a; the "read 5.5a for add and remove" mapping omits Undo.
- **L5.** Migrate (3) binds the token to "the bytes of the project's file", which does not exist for `--rollback`. Add "for a rollback, the backup's hash and the file's absence".
- **L6.** Some OpenAI-compatible servers answer a model list without checking the key, so a success is not proof. Say the card reports that the provider answered, never that the key is valid.

## Checked and found sound

- Lock order (project store, then `user.lock`) matches the CLI's *Migrate*; running inside serve opens no second store and keeps AD-32's one-process lock.
- Migrate's scope, UI class, plan-bound token and missing `SecretStore` give the CLI token, tools and the Assistant no route to widen.
- Between 5.5a and 5.5b the CLI's `change` and `migrate` still work, so an unconfirmed Account or unfinished provider change can be finished, within the CLI's existing refusals.
- `change <id> --new-key` stays consistent across *Key replacement*, *Retirement* and AD-17.
- The Open Questions lines match the AD text, and the proposal is marked as unconfirmed in both places.
