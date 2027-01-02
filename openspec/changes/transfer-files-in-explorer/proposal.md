# Proposal

Follows `browse-viewer-folders` and `stream-viewer-media`, and builds on `manage-files-in-explorer`.

## Why

The explorer shows the files of a host beside those of the own machine, and still they cross over one at a time, through a dialog. A folder needs `splitty download` in a terminal and arrives as an archive. Files from the computer can be dropped onto a terminal, which stores them under changed names, but not into the folder that is on display.

## What Changes

- **Download** saves files and whole folders from the explorer to the download folder of this computer, a folder as a folder.
- Files and folders dropped from the system onto the explorer are uploaded into the folder on display or the one under the pointer. The menu and the clipboard do the same.
- Uploaded files keep their names. Where something has the name already, the user is asked once for the whole upload: replace, keep both or skip.
- Entries dragged out of the window can be dropped into the file manager of the system or another program.
- The explorer shows what is under way, with its progress and a way to cancel it.

Out of scope: resuming an interrupted transfer, moving between two hosts, synchronizing folders, and dragging files of a host out of the window on Linux.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `viewer-panes`: the contents of a folder at any depth, downloads, uploads and dragging out.
- `access-control`: what a drop, a download and a drag out of the window permit.
- `client-connections`: nothing changes; an upload still ends with its connection.

## Impact

`splitty-core` (upload fields, the tree), `splitty-server` (the tree), `splitty-client-core` (a module for transfers), `splitty-gpui` (the explorer, drags of the system), `vendor/gpui_platform_windows` (drags out of a window), `docs/files-and-editors.md`, `docs/protocol.ts`, `SECURITY.md`. No new dependency.
