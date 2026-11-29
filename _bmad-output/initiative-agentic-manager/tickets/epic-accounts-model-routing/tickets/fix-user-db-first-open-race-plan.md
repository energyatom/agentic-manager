# Fix: user.db first-open race (flaky `two_adds_at_once_take_turns_and_the_chain_verifies`)

## Bug
`UserReader::open` opens `user.db` without `user.lock`. Its `check()` read
`application_id`, `user_version` and the "is it empty" query as three
separate statements, each its own implicit read transaction. If another
process commits the store's first migration (it stamps the id and creates the
tables in one transaction) between those reads, the reader sees id 0, then
version 1 / tables present, and reports "not a database this app made". A real
product race, not only a test flake.

## Fix
`check()` runs its reads inside one deferred read transaction, so all three
see one snapshot (the one the first read takes). What counts as foreign, the
error words, ids, versions and migrations are unchanged.

## Project store
`check_database` / `Store::open` read the same two pragmas separately, but
`refuse_other_store` accepts id 0 and `refuse_newer` looks at the version only,
so a torn read cannot produce a refusal. No empty-check there. Not changed; a
sweep test pins it.

## Tests (written first)
- `user::tests::a_first_migration_between_the_reads_is_not_a_foreign_file`
  (unit test in `crates/am-store/src/user.rs`): commits the first migration
  from a second connection between the reads. This needs a seam: `check` now
  delegates to private `check_with(path, conn, after_first_read)`, `check`
  passing a no-op. SQLite hooks (authorizer) are not enabled in rusqlite here,
  so the interleave cannot be driven from outside. Pure refactor, behaviour
  unchanged at the time of the red run.
- `crates/am-store/tests/user_first_open_race.rs`:
  `a_reader_opening_during_the_first_migration_never_calls_it_foreign`
  (150 rounds of `UserReader::open` racing `UserStore::locked`), and
  `the_project_store_check_is_not_fooled_by_a_first_migration` (same for
  `check_database` vs `Store::open`).

## Red run (before the fix)
`cargo nextest run -p am-store a_first_migration_between`
FAIL: `mid-check migration read as foreign: Err(WrongStore { what: "not a database this app made", ... })`

`cargo nextest run -p am-store --test user_first_open_race`
FAIL (reader test, round 2): `reader refused: .../user.db is not a database this app made, not this Mac's user store (user.db)`;
the project store test PASSED (no shared pattern).

## Fix as built
`check_with` opens a `Deferred` read transaction (`new_unchecked`) around the
three reads when the connection is in autocommit. Callers that pass a
connection already inside a transaction (the write paths) keep their own
snapshot; a first version nested a BEGIN there and failed 10 `user_accounts`
tests ("cannot start a transaction within a transaction"), fixed by the
`is_autocommit()` guard. The `empty` query now runs only when id and version
are both 0 (same outcome).

## Green run
- unit test `a_first_migration_between_the_reads_...`: red with the snapshot
  removed (re-verified after adding WAL setup to the test), green with it.
- `cargo nextest run -p am-store`: 278 passed. Sweep tests 3 runs green.
- `cargo nextest run -p am-app --test user_accounts` x3: 49 passed each;
  `two_adds_at_once...` x20: 20 passed.
- `just check`: green (exit 0).

## Manager's tests-first check (2026-11-29)

The implementer added the `check_with` seam to `src/user.rs` (a pure refactor) before logging its red run. That breaks the order the tests-first rule asks for: no `src/` change before the red run is logged.

So the manager re-ran the red run with every `src/` change removed (`crates/am-store/src/user.rs` restored to `main` at `a61fbe9`), keeping only the integration test file, which uses the public API only:

```
cargo nextest run -p am-store --test user_first_open_race
FAIL a_reader_opening_during_the_first_migration_never_calls_it_foreign
  round 6: reader refused: …/user.db is not a database this app made, not this Mac's user store (user.db); move it aside and try again
PASS the_project_store_check_is_not_fooled_by_a_first_migration
```

The commit hook's `just check` on that same old tree failed the same way, in round 2. Both runs are genuine red runs of the old read behaviour, with no `src/` change in place. The fix (the seam and the read transaction) was then restored.
