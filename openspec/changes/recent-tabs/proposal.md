# Proposal

## Why

Work goes back and forth between a few tabs, and those are often on different Screens or hosts. The keys for the next tab and the next Screen follow the layout, and the drawer has to be read each time. The same holds for files, which are found again only through their folder.

## What Changes

- *Recent Tabs* (`tab.recent`, Alt+E, on macOS ⌘E) lists the tabs of all Screens of the window, the one used last first. The key and Enter go back to the tab before.
- *Recent Files* (`file.recent`, no default key) lists the files of the machine in use that the window has shown. In a document and in the file explorer, Ctrl+E opens it.
- Both are in the panel of the command palette. The words that are typed filter by title, Screen and host, or by file and folder. The Tab key leads from one list to the other.
- *Focus Drawer* moves from Alt+E to Alt+Shift+E, on macOS from ⌘E to ⇧⌘E.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `desktop-windows`: the tabs of a window by their last use.
- `viewer-panes`: the files that a window has shown.
- `key-bindings`: Ctrl+E in documents, and the keys in the open lists.

## Impact

`splitty-client-core` (two commands, one default key), `splitty-gpui` (the panel of the palette, the row and the click of a tab in the drawer as shared parts, one entry into the file explorer), `docs/keyboard.md`, `docs/guide.md`. Nothing crosses the protocol.

Out of scope: the order of tabs in their group and of Screens in the drawer, the tab that comes forward when another one closes, files that a program or an agent has used without showing them, and a memory beyond the running application.

**Architecture impact**: none.

## Decisions

- A tab counts as used after the second in which the focus has stayed on it, the same rule by which a pane counts as seen. Without it every tab on the way would change what the key and Enter lead to.
- A file counts when its content comes into view, or its pane gets the focus again. It does not count again when it is read again, which happens every two seconds while it is open. Files that come back into view together, with their Screen or from the settings, keep their order.
- The order of an open list does not change. A tab that closes leaves it.
- Choosing a tab is the click on its row in the drawer, so that both treat minimized, floating and covered tabs alike.
- Ctrl+E is a fixed key of documents, like Ctrl+L and Ctrl+S in a file pane. On macOS it is this key as well, since ⌘E is for the tabs.
- **RT-1** (provisional, tbd): *Focus Drawer* gives its key to *Recent Tabs*. Alt+E is the nearest key to the Ctrl+E of other editors that programs in a terminal do not need, and the drawer is mostly used with the pointer.
- **RT-2** (provisional, tbd): nothing is stored. The local terminals end with the application, so after a start hardly a tab would be left to go back to. A list of opened files on disk is something that a user would have to know of.
