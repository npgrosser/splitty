# Tasks

## 1. Commands

- [x] 1.1 The group *Files* in the registry. Extend the unit test of the registry's table.
- [x] 1.2 The folder of a pane, for *Review Changes*, *Copy Working Directory*, *File Explorer* and the explorer of the tab menu. View tests (in-process): an explorer that has gone elsewhere, a file, a chat whose agent works in another folder than its shell.
- [x] 1.3 *Find in Pane* does in an explorer what Ctrl+F does there. View test (in-process), also for a file that is being edited.
- [x] 1.4 The commands for files. A press in the list gives its pane the focus. View tests (in-process): each in the explorer in focus and from the terminal beside it, two explorers in view, none, the list of changed files, an older service.
- [x] 1.5 *Undo Move or Rename* after the notice has gone, twice, and without an explorer. View test (in-process).
- [x] 1.6 *Compare with Branch or Worktree…* from a terminal, a chat, an explorer and a review. View test (in-process).

## 2. Documentation and verification

- [x] 2.1 `docs/keyboard.md`, `docs/files-and-editors.md`, `openspec/open-decisions.md`.
- [x] 2.2 Targeted tests, format, lints of the crates concerned and the architecture check.
- [x] 2.3 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The builder is a Claude model. A GPT model reviewed the commands at `32d12562`, together with the use of files by the assistant (3.23 of `assistant`), on Linux and with view tests of its own.
  - Its probes for the commands. The branches of one folder come while the terminal is in another repository already. Expected: a review of the first folder, or none. Observed: one of the other repository. A file is moved and then the folder around it, and both are taken back. Expected: the folder goes first. Observed: the file went first, into a folder that was not there yet. The assistant is stopped while a move is under way. Expected: the move can be taken back. Observed: *Undo* knew of none.
  - Lead decisions: confirmed and fixed, each with a test. So are two more: a download began through an explorer that was hidden meanwhile, and the folder for downloads was looked up on the thread of the window. That *Undo* may go through an explorer out of view stays, since its notice belongs to the whole window; the spec says so now.
  - The recheck at `81cb4fd1` closed them. A try in the app then showed that the list for comparing put the worktree of a branch before the branch itself, which has a test now.
- [x] 2.4 `scripts/check.py` before the merge, with the UI tests of the desktop app.
  - On Linux, with `main` of that moment merged: format, specs, the architecture check, Clippy for the workspace and all 3726 tests of the workspace. One of the new tests had failed in a run before, since it took a step that needs more than four seconds under load for one that is over; it waits for the end now.
