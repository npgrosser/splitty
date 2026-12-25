# Proposal

## Why

`splitty open` splits the terminal it was called from, which leaves both halves narrow on a Screen that has several panes already. And a document that arrives in a tab group with another tab in front stays behind it without a sign, although the command prints that it shows the file: `splitty review` then waits for an answer to a document that nobody sees.

## What Changes

- `splitty open <file>` adds the document as a tab to the group of the calling terminal. `--split` places it to the right of the terminal, as the command has done so far. `--tab` stays and names the default. `splitty review` shows its document in the same place.
- Where documents of the terminal stand in a group of their own, because a tab was dragged there or `--split` was used, further documents go there, with and without `--split`.
- A document that is opened or shown again comes to the front of its group in the window that has its Screen. The keyboard goes along only if it was in the pane that the document covers.
- A document does not cover a pane that somebody writes in, a terminal it does not come from, or a document under review. It waits behind, and its tab has a mark until it was in front.
- A document that is closed or moved away brings the terminal it was opened from back to the front of the group, instead of the group's first tab. So does the answer to a review.
- The menu for a new tab with another shell or an agent works while a document is in front of the group's terminal.
- Two mistakes on the way: a window learned that a process waits for a review on a host only with a later change of the Screen, and a review that was asked for before the window had read the file claimed that the document had changed since.

Out of scope: where a window places the documents that its own menus open.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `cli`: where `splitty open` places a document.
- `viewer-panes`: which group a document joins, and when a window brings it to the front.
- `workspace-model`: which pane becomes active when a document leaves its group.

## Impact

- `crates/splitty-core/src/mux/reducer.rs`: the group that a document joins and the pane that follows it.
- `crates/splitty-server/src/cli`: the default and `--split`.
- `crates/splitty-client-core`: `workspace/arrivals.rs` for the tab that a window shows, and what the worker knows about writing.
- `crates/splitty-gpui`: keys, the mark on the tab and in the drawer, and the way back after a review.
- `docs/files-and-editors.md`, `docs/architecture.md` and the agent guide.
- An older service takes the new default as it took `--tab`: in the group of the terminal, also where documents stand elsewhere. No stored data and no message changes.

**Architecture impact**: none.

## Decisions

- **ODT-1** (provisional, tbd): writing counts for 5 seconds after the last character and ends with Enter, so that a command that somebody types and runs shows its document at once. Text that an input method composes is not noticed. Alternatives: always in front, or never while the terminal has the keyboard.
- **ODT-2** (provisional, tbd): a new document comes in front of another document that somebody reads, unless a process waits for the review of that one. Alternative: it waits with a mark there too.
- **ODT-3** (provisional, tbd): the answer to a review brings the terminal back at once. Alternative: the document stays until its tab is closed.
