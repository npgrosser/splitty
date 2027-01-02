# Tasks

## 1. Recent tabs

- [x] 1.1 The commands `tab.recent` and `file.recent`, and the other key of `drawer.focus`. Extend the unit test of the registry's table.
- [x] 1.2 The order by use and the filter. Unit tests: used tabs before the others, a closed one left out, every word in the title, the Screen or the host.
- [x] 1.3 The list in the palette's panel, with the row and the click of the drawer as shared parts. View tests (in-process):
  - back and forth with the key and Enter, and passing through tabs,
  - a tab of another Screen and of a host, and a host that is away,
  - a tab that closes while the list is open,
  - a floating, a minimized and a covered tab, each against the click in the drawer,
  - the keys, the filter and a click,
  - the list from the settings and in a small window.
- [x] 1.4 The assistant leaves the keyboard to an open list. Extend its view test (in-process) for the command palette.

## 2. Recent files

- [x] 2.1 The files that were shown, by machine. Unit tests: what counts and what does not, and the 50 latest of each machine. View tests (in-process): files of a host, a file that is read again, one that does not exist.
- [x] 2.2 Ctrl+E. View tests (in-process): a terminal's program receives it; in the file explorer and in a file it opens the list; the filter field, a file that is being edited and a chat keep it.
- [x] 2.3 Choosing a file. View tests (in-process): in the explorer, in the same and in another folder; from a terminal as an ordinary open, whose way to an open pane of the file has its tests in the server.
- [x] 2.4 Both lists in one panel. View test (in-process) of the Tab key, the clicks and the words that are typed already.

## 3. Documentation and verification

- [x] 3.1 `docs/keyboard.md`, `docs/guide.md`.
- [x] 3.2 Targeted tests, format, lints of the crates concerned and the architecture check.
- [x] 3.3 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The same review as in `manage-files-in-explorer`, at `edf55475`.
  - Its own probes. A tab above the chosen one closes while the list is open. Expected: the choice stays. Observed: Enter led to a tab of another Screen. Ctrl+E in the open list of tabs. Expected: the files. Observed: nothing.
  - Lead decisions. Fixed alongside: both, each with a test. No blocker.
- [x] 3.4 `scripts/check.py` before the merge, with the UI tests of the desktop app.
  - The same run as in `manage-files-in-explorer`.
