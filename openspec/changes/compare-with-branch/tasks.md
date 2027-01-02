# Tasks

## 1. Service and protocol

- [x] 1.1 `splitty_server::git` owns repositories: finding them, the private metadata, running Git, and errors of its own. The changes of files and folders move there. Unit tests cover the settings that remain, a split index and an edit in the second of the commit.
- [x] 1.2 The rule for the start of a branch. Unit tests over temporary repositories cover *The nearest main branch*, *The other branch goes on*, *Everything is merged* and *No common commit*, with packed refs, a detached head, a missing `origin`, a shallow clone, an unborn branch and a linked worktree.
- [x] 1.3 The patch of a branch with new files and its limits. Unit tests cover *Commits, edits and new files*, *One file is too large*, *More changes than a comparison holds*, *A misleading name* and a repository that keeps every byte and time (*New files in a comparison*).
- [x] 1.4 Marks since the start of the branch. A unit test covers *Since the branch began* with conflicts and the stamp; in-process tests over the wire cover it again, with *Everything is committed*.
- [x] 1.5 `branch` in the record beside the comparison. A unit test reads the output with the earlier shape (*An earlier version reads the workspace*).
- [x] 1.6 `set_comparison`. Unit tests of the reducer cover *Another base* and *Somebody waits for the review*; an in-process test covers *From a process in a pane*.
- [x] 1.7 `git.summary` and `git.choices`. In-process tests cover *The size of a branch*, *A name that looks like an option*, *No repository* and the limit; a unit test covers *Branches and worktrees*.
- [x] 1.8 `splitty diff --branch`. Unit tests of the arguments cover *A whole branch* and *A server without branch comparisons*.
- [x] 1.9 `docs/protocol.ts` and the lists of operations.

## 2. Client library

- [x] 2.1 The commands for a comparison, the questions with their answers on a channel, and what a service without the capability is never sent. In-process tests against a real service cover the questions in turn; unit tests cover each command (*A host without branch comparisons*).

## 3. Review

- [x] 3.1 What is compared, and the ways to begin elsewhere. View tests cover *Only what is not committed*, another branch, another worktree, *Everything is merged*, *No common commit* and a service without the capability.
- [x] 3.2 The files beside the patch, and ticks. View tests cover *A second round* and *The start moves*; a unit test covers pictures and files that are only named.

## 4. Explorer

- [x] 4.1 A review keeps the top folder of its checkout, wherever in it it was opened. A unit test covers *From a folder inside*, with a folder outside a repository; an in-process test covers both ways to open it.
- [x] 4.2 The line about the branch, and marks since its start. View tests extend those of the marks: the choice, a file that is open, another folder, a host that is back, the way to the review and *A service without branch comparisons*.

## 5. Chat

- [x] 5.1 The amount of changes at the branch. A view test covers *The agent has committed its work* with the occasions, a busy service, a failure and *A service without branch comparisons*.

## 6. Documents

- [x] 6.1 `docs/files-and-editors.md`, `docs/agent-sessions.md`, `docs/guide.md`, `docs/cli.md`, `docs/agent-instructions.md`, `docs/architecture.md`, `docs/native-ui-handoff.md`, `architecture/*.c4`, `openspec/open-decisions.md`.

## 7. In the app

- [x] 7.1 Use it in the Linux app on a display of its own, with a worktree that has commits, edits, a new file and one that is too large, and a stand-in for an agent: both ways to the review, the other starts, two widths beside the wide one, a second round after a tick, the explorer and the numbers after a turn.
- [ ] 7.2 Use it on Windows with a repository in WSL, on macOS and on a host.

## 8. Completion

- [x] 8.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The same review as in `manage-files-in-explorer`, at `7d5ad0d5`.
  - Its own probes. A new file lies in a folder that cannot be read. Expected: the review says that something is missing. Observed: no changes. The record of a comparison with `fix/#1` meets the checks of the version before. Expected: an ordinary comparison. Observed: a refusal. A worktree has moved away, and another repository is in its place. Expected: it is not offered. Observed: it was, with the old branch. A large file is taken out of the index and not changed. Expected: no change. Observed: one that is deleted and one that is new.
  - Lead decisions. Fixed now: these four, a line of any length and any number of names in memory, and a choice of branches that outlived its connection. Alongside: a review for each folder of a checkout, a split index among many, control characters within a line, a link that has become a file, answers that got lost, a file system that does not answer, the numbers of an earlier folder in the chat, and one more invisible character in names.
  - Backlog: a tracked file that cannot be read fails a comparison, as it always has, and a large review is compared anew for every part of it ([baseline findings](../../../docs/issues/openspec-baseline-findings.md)).
  - The first recheck, at `2712a840`, closed five of the six. A large file that the index has lost still counted twice once more new files had been left out than there is room for names, because those names had been dropped before the files of the commit were known. The corrections had also caused two defects: the handle of a folder no longer compiled for Android, and two files whose names look alike when they are made safe to show became one. All three are fixed in `fix(git): count a file that the index has lost once, however many new ones there are`. The second recheck, at `695318f2`, closed these but for a bound of their own: with more than 16 MiB of names the count was wrong again, and names that are not text still looked alike. A comparison that there is no room to count right fails since `fix(git): refuse a comparison that there is no room to count right`, and only a change of kind makes two sections one file. The last one, at `4051d4f7`, found no blocker. Backlog: a deleted link and a new file whose names are no text and differ only there still count as one.
- [x] 8.2 `scripts/check.py`.
  - The same run as in `manage-files-in-explorer`.
