# Rolling back

Roll a change of a prompt, a model, an instruction or a memory note back when one of these misses its target two weeks running:

- **SM-2**: at least 50% of outputs reach approval at their gates without a return.
- **SM-3**: at least 95% of the unattended weekly runs succeed.

One bad week is not enough. SM-2 is judged against your recorded baseline, so it counts only once you have one.

## How

1. Open **Settings**, then **History**. Every config change is there, with its file, its date and its difference.
2. Find the change made before the first bad week, by its file and its date.
3. If it is the file's latest change, choose **Undo**. If newer changes followed it, choose **Restore** on the entry you want back: the whole file returns to how that entry left it, so the newer changes to that file go too.
4. Both write a new History entry and delete none, so you can go forward again.
5. If putting the file back would give a seat more than it has now (a tool, a folder, another model), Undo and Restore refuse and write nothing. Make that change again by hand where you first made it (a model: on the seat's sheet) and confirm it there.

Runs that already started keep the config they started with. Judge the next two weeks before you change the same thing again.
