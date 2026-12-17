# Owner decisions, 2026-12-17

The owner's answers to `docs/owner-questions-2026-12-17.md` (PR 214), relayed by the manager. Question numbers follow that report and each PR's own body. Nothing here changes the PRD, the reference workload, the initiative, the architecture, the UX spines or the decision record.

## PR 211 (story 4.17b, merged)

All 13 questions accepted as recommended.

- Q11: story 17's verify text no longer says "a model or rate added is not widening". It now says an added price (a cloud model or paid service that had none) or an added company-currency rate that makes a previously refused model or currency usable is widening (kinds `price_added`, `rate_added`; AD-15 as finalized), and an added model or rate that unblocks nothing is not. Edited in `tickets.toml` of epic 4, story 17.
- Q9: DR-301 closed as won't-fix for v1.
- Q10, Q8, Q12, Q13: kept. DR-359 (1) to (3) stay open (the read tools and table-output Sources they guard are not built). An unanswered `/api/show` counts as off this Mac. A keyless loopback `openai-compatible` Account gets no drop-folder records until a per-Account owner confirmation exists, and that confirmation also covers the reserved `local-lmstudio` Account, which stays trusted by its port as a v1 residual.
- Q1 to Q7: as recommended (`cleanup: delete` and 4.32's cloud refusal lift in 4.18b; the last-owner record is 4.18b's; unbuilt settings are classified by the story that adds them; `accept_migrations` stays fail-closed; an added service price is `price_added`).

## PR 212 (story 4.11a)

- Split accepted: 4.11a (read-only export and import as a diff, PR 212) and 4.11b (the import Proposal record beside `proposals`, API routes, multi-file apply, runtime-seed copy, paused schedules, validate-after-apply).
- Q2 to Q7 accepted. Every import path must be ASCII; a non-ASCII path is refused and named.
- Part b's conditions accepted: at apply, recompute the plan from the stored sha-pinned bytes with `plan_import`; rely only on the UI confirm token; `widening_import_*` trust tests under `crates/am-e2e/tests/trust/`.
- Added to 4.11b: export refuses the same names import refuses (non-ASCII names; the ASCII `A.md` against `a.md` case, tested).
- Edited in `tickets.toml` of epic 4, story 11 (id, after and order unchanged).

## PR 213 (story 4.18a)

- Q1, Q2, Q4, Q5 accepted. Q1: the split into 4.18a and 4.18b; every cloud Account stays refused until 4.18b.
- Q3: no terminal confirmation for the hold. A new story 20 in epic 5 (the two-step confirmation dialog and the held-project page) is listed right after story 1 in `tickets.toml` (table order is the build order; ids are not sorted); story 9 waits on it and reuses the dialog. The v0.1 gate (4.13) builds before epic 5, so a project opened from files stays held through v0.1: a known limit (DR-382).
- 4.18b also: `BeginConfigIntent` and `CommitConfigEntry` become crate-private; the hold line fails closed (`migration_offers(..).unwrap_or_default()` in grant_hold.rs must not fail open).
- Edited in `tickets.toml` of epic 4, story 18.

## PR 207 (DR-377, the ref gate)

Q1 to Q4 keep. Q5 yes, as the first follow-up. Q6 relax items 1 to 5 after a week live with no false refusals. Q7 yes. Q8 was already accepted. Q9 keep. Q10 keep, and when it happens the owner wants the exact commands written out.

The ref gate's register rows are named DR-376 and DR-377 on the `story/ref-txn` branch, but main already uses those ids for other rows. They are recorded here as register row DR-381; whoever merges PR 207 renumbers its rows and applies these answers to them.

## Register changes

DR-301 closed; DR-359 note added; DR-381 (ref gate answers) and DR-382 (v0.1 known limit) added.
