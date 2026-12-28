# Tasks

## 1. Model

- [x] 1.1 Single tabs put aside in the window's model: the group without them, what brings them back, the last one in sight, changes by the server (unit: `workspace/catalog/tests.rs`)

## 2. Window

- [x] 2.1 The shelf as a drop target for tabs and groups, also while it is empty, and tabs on it (view tests: `workspace/minimize/view_tests.rs`)
- [x] 2.2 Drawer rows, the outline, names of untitled tabs and the tab menu's closing of other tabs (view tests)
- [x] 2.3 Architecture and handoff documents, open decisions

## 3. Completion

- [x] 3.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - Reviewed: the integrated change by a reviewer of another model family that did not build it, with three probes of its own against the window's model.
  - Confirmed and fixed, each with a test: a document that is shown again while its tab is minimized took the keyboard and the selection out of sight; a tab dropped on itself beside a minimized one changed the order for all windows; the wrong tab came back when the last group in sight closed.
  - Tabs of floating groups cannot be dragged, which is an older limit. The menu of the tab minimizes them.
  - Recheck: the last two are fixed. The first one left a case open, a document whose group is minimized too, and a second recheck found that fixed.
- [x] 3.2 Final checks (AGENTS.md, Checks)
  - Format, Clippy over the workspace and with the view tests, the workspace's tests, 744 view tests, the architecture check, the main specs.
