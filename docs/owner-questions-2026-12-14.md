# Overnight report, 13–14 December 2026

Written about 02:15 IST. Nothing here is approved until you answer.

## Merged since your overnight instruction

- #175: register cleanup (DR-344 closed; PR numbers filled in).
- #176: a test that `PauseForBudget` holds a gate only for a step-cap breach.

## Open, in merge order

Stack (merge bottom up):

1. #172: the extract child is its own binary, `agentic-extract`. CI green.
2. #173 (on #172): 512 MiB heap cap, missing-page check, reader warnings refuse the file. CI green.
3. #174 (on #173): story 4.16, the macOS App Sandbox. CI green at 01:47.

On main:

4. #177: cap guard, DR-340 (migration 0042). Has questions.
5. #178: `accounts remove` wording, DR-195. Has a question.
6. #179: Keychain refusal wording, DR-205. No questions; merge when green.
7. #150: the 13 December report (older).

#175 is merged, so #177, #178 and #179 may need main merged in because of the register file.

## Questions

### #172, extract binary

1. Ticket 4.16 still says the helper is a copy of `agentic`. Built: the separate binary. Recommend: Sofia amends the ticket.
2. The test build of the child is a second file with the same code. Recommend: allow exactly those two, and check they stay identical (#173 does).
3. A group-writable child is refused (Linux with umask 002 loses extraction). Recommend: keep.

Cost: `agentic` 30.6 MB, `agentic-extract` 9.3 MB, about 0.7 s more build. Signing, notarisation and packaging of a second binary are not verified.

### #173, heap cap and reader warnings

4. Ordinary CJK and some Indic PDFs are refused (6 of 51 measured; 7 refused in all). Recommend: keep refusing.
5. A warning in the text pass refuses the file without naming a page. Recommend: accept.
6. Warnings that probably lose nothing also refuse. Recommend: keep; allow-list one only with a test.
7. The 512 MiB heap limit is fixed. Recommend: keep for v0.1.
8. DR-345 still reads open. Recommend: close it when #172 and #173 merge, naming what stays silent.
9. The operator-cap refusal could name the wrong page (the test names the right one). Recommend: keep.
10. The parent kills the child's process group after reaping it, so a reused id could be hit. Recommend: fix in a follow-up.
11. The allocator check catches accidents, not a deliberate bypass. Recommend: accept; add a symbol check in epic 11.

### #174, App Sandbox

12. Ticket 16 text (as question 1). Recommend: Sofia amends it.
13. Keep the helper identifier `app.agentic-manager.agentic-extract`? Recommend: yes.
14. The "run parsers without isolation" override is not built; it always fails closed. Recommend: build after story 4.17.
15. No Doctor UI yet; story 4.7 must use `checked_for`. Recommend: write it into 4.7's plan.
16. The self-test tests sit outside `tests/trust/`. Recommend: add them to the release gate's list.
17. The helper has a probe mode that opens a named path or address. Recommend: accept.
18. The helper can read its own folder. Recommend: accept and say so on the About page.
19. AGENTS.md forbids passing a child an app-data path; the self-test passes a canary. Recommend: Sofia adds the exception.
20. The runtime self-test checks entitlements, not the identifier or hardened runtime. Recommend: leave.
21. A hand experiment left an empty protected folder, `~/Library/Containers/app.agentic-manager.sbxtest2`. Recommend: remove it yourself if you wish; a script cannot.
22. About 1 local run in 9 had a new executable killed (SIGKILL), likely the security software here. Recommend: watch CI for it.

### #177, cap guard

23. Re-check the step cap inside `PauseStep`? Not built. Recommend: no; register as low.
24. Add a step-kind column for a full "is this a gate" check? Not built. Recommend: not now.

### #178, accounts remove

25. Register the remaining low (a key can still be in the Keychain after "It had no key")? Recommend: yes, low.

### Not built, needs you

26. DR-208: PGP private-key blocks are not redacted. It is targeted at story 4.27. Recommend: leave it there.
27. DR-347: let the commit hook allow read-only git commands. I did not loosen a safety hook overnight. Recommend: do it with you awake.
28. 102 register entries are still marked "(assumed)"; the v0.1 release gate fails until you confirm them. Recommend: one pass together.
29. Story 4.7 needs 4.16, so stacking it would be three deep. Recommend: merge #172 to #174, then build 4.7.

## Disk

65 GB free after the last clean. A full gate takes about 45 GB, so each commit needed a clean first: the build dir was fully cleaned several times.

## Looks wrong or worth knowing

- Something besides the build dir moves free space by 10–20 GB.
- One #172 CI job failed only because GitHub had no macOS runner; the rerun passed.
- The `/verify` skill would not run its checks in the last agent (it treats the repo as untrusted); the commit gate ran.
- The database flake (DR-343) is still unexplained.
- Old worktrees are piling up under `.claude/worktrees/`.
