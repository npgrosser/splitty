# Proposal

## Why

What the file explorer and the review of a branch can do is only on their buttons, menus and keys. Whoever works from the command palette, gives a function a key of their own or talks to the assistant does not get to it. Two commands that exist already do the wrong thing there: with an explorer in focus, *Find in Pane* does nothing, and *Review Changes* takes the folder above the one that is shown.

## What Changes

- A group *Files* of commands: *File Explorer*, *New File…*, *New Folder…*, *Rename File or Folder…*, *Download*, *Upload Files…*, *Upload Folder…*, *Undo Move or Rename*, *Compare with Branch or Worktree…* and *Toggle Changed Files Only*. *Recent Files* and *Review Changes* move there from other groups and keep their identifiers.
- They act in the explorer that has the focus, or in the only one in view.
- *Compare with Branch or Worktree…* also works from a terminal, a chat and a file, and opens the review then.
- *Undo Move or Rename* works after the notice has gone, and takes itself back.
- A drag that begins in an explorer gives it the focus, as a click does. Before, keys went nowhere after one from another pane.
- *Find in Pane*, *Review Changes*, *Copy Working Directory* and the explorer of the tab menu take the folder that the focused pane shows. For a chat that is the folder in which its agent works, such as a worktree.
- The assistant gets the commands, and calls of its own where it has to say more: which branch, which files, which folder (see the change `assistant`).

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `viewer-panes`: the commands for files and the folder that a pane stands for.

## Impact

`splitty-client-core` (the registry of commands, the calls of the assistant), `splitty-gpui` (explorer, review, palette, assistant), `docs/keyboard.md`, `docs/files-and-editors.md`, `docs/assistant.md`. Nothing crosses the protocol.

Out of scope: a move by keyboard, for which a folder would have to be chosen in a list of its own, and commands for going through the list (back, parent folder, refresh, hidden names, choosing entries), which have keys and buttons there.

**Architecture impact**: none.

## Decisions

- **EXC-1** (provisional, tbd): without an explorer in focus, a command takes the only one in view. The palette is mostly opened from a terminal beside it, and what happens is in sight. Alternative: only the one in focus, which would answer most attempts with a refusal.
- **EXC-2** (provisional, tbd): all of them are in the palette at any time and say why where they cannot be carried out. Alternative: list them only with an explorer in view, where nobody would learn that they exist.
- **EXC-3** (provisional, tbd): none has a default key. F2, Ctrl+V, Ctrl+F and F5 stay keys of the list itself, since programs in a terminal use them too.
- Undoing is a move like any other: it has its notice, and it can be undone. So one step is kept, until the window closes.
