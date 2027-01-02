# Proposal

Follows `browse-viewer-folders` and `viewer-quick-edit`.

## Why

The explorer shows, previews and edits files. To put one into another folder, give it another name or make a folder, the user has to leave it for a terminal. What can be done with an entry is spread over small buttons, and only one entry can be chosen.

## What Changes

- A context menu on an entry, on several and on the empty area offers what can be done there.
- Several entries can be chosen with Ctrl or Shift and a click, `⌘` on macOS.
- Entries can be dragged onto a folder, onto the button for the parent folder or into another explorer of the same machine, which moves them. A folder that the pointer rests on during a drag opens.
- Entries can be renamed, and folders created.
- Nothing is ever replaced by a move or a new name. A notice says what has moved and can undo it.
- An entry dropped onto a terminal of the same machine inserts its path there.

Out of scope: deleting, copying within a machine, moving between machines or file systems, permissions, and a tree of folders.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `viewer-panes`: moving, renaming and creating entries of a folder pane.
- `access-control`: who may ask for that, and what never happens.
- `key-bindings`: the keys of the explorer.

## Impact

`splitty-core` (the request), `splitty-server` (carrying it out), `splitty-client-core` (the command), `splitty-gpui` (the explorer), `docs/files-and-editors.md`, `docs/keyboard.md`, `docs/protocol.ts`, `SECURITY.md`. No new dependency.
