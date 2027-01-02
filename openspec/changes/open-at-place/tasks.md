# Tasks

## 1. Places

- [x] 1.1 `external_links` returns the lines or the heading that a link names, for documents, messages and names in code font. Unit tests.
- [x] 1.2 A window keeps the place until the pane has read and drawn the file, and shows it in the rendered document, the source, a diff and the changes. View tests: a new pane, a pane shown again with a changed file, a large document that is parsed later, a file that is not there in time, a second link before the first file arrives, and the changes.
- [x] 1.3 The chat opens files at their place. View test.

## 2. Documentation and verification

- [x] 2.1 `docs/files-and-editors.md`, `docs/architecture.md`, `openspec/open-decisions.md`.
- [x] 2.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The reviewer is a GPT model, the builder a Claude model. It reviewed the whole commit in a checkout of its own, with temporary view tests.
  - Its probes. A pane for the same file on another Screen is read first. Expected: it stays. Observed: it jumped. Two quick links to one file. Expected: the second place. Observed: none in the end. A hidden pane after another link, and after 33 seconds. Expected: it stays. Observed: it jumped. A fresh comparison, an open editor and a patch header. Expected: the place in each. Observed: the source, nothing, nothing.
  - Lead decisions: all fixed now, with one place per window that knows its Screen and its revision. `#LL12`, `.markdown` and a `#` inside a path were fixed alongside. Rejected: headings behind a name in code font, which stands for the characters that the reader sees.
  - The first recheck closed all but two cases of the editor: one out of sight moved too early, and a heading was looked up in the saved text. The second recheck closed both and passed.
- [x] 2.3 `scripts/check.py` before the merge. Every check passed after the last correction, on the `main` of that moment.
