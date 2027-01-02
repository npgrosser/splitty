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
- [ ] 2.3 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 2.4 `scripts/check.py` before the merge, with the UI tests of the desktop app.
