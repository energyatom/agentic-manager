# Overnight run, Tue 15 Dec 2026

## Merged
- [#188](https://github.com/energyatom/agentic-manager/pull/188): commit-time plan gate (DR-360), after its verify-only check.
- [#189](https://github.com/energyatom/agentic-manager/pull/189): DR-357, a write during the Key-use read is in flight.
- [#190](https://github.com/energyatom/agentic-manager/pull/190): tests for the late script edits.
- [#192](https://github.com/energyatom/agentic-manager/pull/192): the key-use race test added by #189 was itself racy; test only.

## Open, in merge order (none merged, all have questions)
1. [#191](https://github.com/energyatom/agentic-manager/pull/191): story 4.8, approvals for external-effect calls. Main brought in. All checks green.
2. [#193](https://github.com/energyatom/agentic-manager/pull/193): story 4.9, taint. Stacked on #191. All checks green.
3. [#194](https://github.com/energyatom/agentic-manager/pull/194): story 4.10 **part 1** (Proposal and its class, nothing can apply one). Stacked on #191 through #193.

Merge #191 first, then point #193 at main, then #194. Squash merging the lower one means the next needs main merged into it.

Older, still open and not from tonight: #150 and #180 (earlier overnight report docs).

Epic 4 stops here until you merge: the other stories wait on these, are two stories too deep to stack, or need you in the loop (14, 27, 13).

## Questions

### #191 (story 4.8)
1. A returned call fails its run and is never asked again. Recommend: keep; re-asking needs an `inbox_items` rebuild.
2. A second external-effect call in one attempt fails the step. Recommend: keep for v0.1.
3. A returned call shows on resume or stop of its run, not at server start. Recommend: keep; the Inbox UI story can add it.
4. The approving server runs the call; the model continues on `agentic resume`. Recommend: keep until the server drives runs on.
5. Fan-out branches and AI review steps cannot make external-effect calls. Recommend: keep.
6. Arguments holding a secret-shaped value cannot be approved (Deny works). Recommend: keep.
7. A call naming no host is never raised; the model gets a tool error. Recommend: later show the MCP server's name as the destination.
8. The round-2 fixes had no further review. Done: a verify-only check passed (20 of 20 tests, no new defect). Nothing to decide.

Also: an approved call is not yet checked against the seat's allowed hosts, a time limit or a budget. Nothing can run one yet. DR-364, must close, story 9.6.

### #193 (story 4.9)
9. Approve once of a held tainted read is refused; only Deny works. Recommend: epic 9's real read tools run an approved read limited to exactly that URL.
10. A step that read dropped files still gets no network or runner tool (4.32's rule, stricter than this one). Recommend: lift for network reads only when epic 9's tools land.
11. A tainted fan-out branch or review step fails instead of waiting. Recommend: keep.
12. URLs from a search are remembered in memory only, so after a restart a fetch of one is held. Recommend: keep.
13. URLs written in step instructions or seat config do not count as recorded. Your call: counting them amends AD-11. Recommend: leave as built until you want it.
14. A tainted search must be one unbroken run of words from one instruction. Narrower than the ticket's "words found in its instructions", because word choice, order and punctuation could carry data out. Recommend: keep; loosening needs a length cap and an AD-11 note.
15. Tainted requests are GET only, no body, no header but `accept`, redirects only to recorded URLs. Recommend: keep.
16. The injection pack's PDF, docx and xlsx are built in test code. Recommend: keep.
17. The week-later document case shows the reader tainted but never tries a fetch. Recommend: add a test-only tool runner to the queued start later.

### #194 (story 4.10 part 1)
18. Do part 2 (apply, History, Undo, "start my own edit") next? It needs an `inbox_items` rebuild, which is your data decision. Recommend: yes, approve the rebuild plan first.
19. Every Proposal is marked privilege-widening until story 4.17's classifier exists. Recommend: keep.
20. Proposing taints the step, because the receipt is not one of AD-10's engine results. Recommend: keep until the architect decides.
21. One Proposal per step attempt. Recommend: keep.
22. A Proposal is saved before its tool call is marked finished, so a crash can leave an open one behind a failed call. Recommend: save both together in part 2, before apply exists (DR-367).
23. Proposal summary and patch text are plain strings on reader rows. Recommend: part 2 carries them as `UntrustedText`.
24. `agentic stop` leaves a stopped run's Proposal open. Recommend: keep it and say on its card that the run was stopped.
25. The check that a cited source exists tells the model whether any id exists, other teams' included. Recommend: keep; the ids are random.

## Late script edits (#190)
Each late change in 4.31, 4.6 and 4.7a was reverted on its own.
- **4.31:** 7 changes had no test that failed, including the main one (the step cap counting by `begun_seq`; nothing failed in 2,895 tests). Tests added. The rest already had one.
- **4.6:** `root_path()` had none; added. One half of an open-time check cannot fail on its own, so the test pins the value.
- **4.7a:** the drop, archive and records paths had none; added. The held-file notice already had one.

## Disk
458 GB free. The worktree build folder is 37 GB. I cleared its incremental data once (114 GB to 87 GB).

## Looks wrong
- **My mistake:** worktrees share one build folder and cargo then serves one branch's crates to another. A verify check failed to compile because of it. I ran `cargo clean -p` on the workspace crates before switching; the hooks or gate should do this.
- **One hook refusal:** the 4.10 builder put a stray `git commit --dry-run` inside a compound command. The hook refused the whole command; the builder then committed in the allowed plain form and reported it. It did not stop at the refusal, as your rule says it should.
- The known start-up flake DR-354 refused one commit; it passed on retry.
- macOS runners were often not assigned; reruns fixed it.
- Builders handed back before finishing several times and had to be sent back.
- Two stale comments in `inbox_resolve.rs` on #194 still name the removed `mark_proposal_applied`; fix with part 2.

## Files I changed myself
Register row DR-362 and the key-use test (Edit tool), two temporary probes now removed, this report (Write tool), scratch commit and PR texts, and git work (worktrees, merges, pushes). Builders' lists are in their PR bodies.
