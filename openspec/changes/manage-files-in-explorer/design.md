# Design

## Context

A folder pane reads listings and previews over its own connection (`viewer-folders-v1`). The service already writes the file of a pane, or a new one in its folder (`viewer-write-v1`), one write after the other per connection. Agents and shells change the same folders at the same time.

## Goals / Non-Goals

Everyday tidying without a terminal, and no way to lose a file by it. No second file manager: what needs a terminal's care (deleting, other file systems, permissions) stays there.

## Decisions

### One message

`viewer.files { requestId, paneId, action }` on a pane that names a folder, where `action` has exactly one of

- `move: { entries: string[], directory: string }`, at most 1,000 absolute paths into an absolute folder,
- `rename: { path: string, name: string }`,
- `createFolder: { directory: string, name: string, existing?: true }`; with `existing` a folder that is there already is fine.

The answer `viewer.files_done { requestId, done: { from?: string, to: string }[], failed: { path: string, code: string }[] }` names what has happened to each entry. `viewer.failed` answers a request that as a whole is malformed, busy or on a wrong pane. The capability is `viewer-files-v1`.

Every path is absolute and passes the rule for viewer paths; every new name is one component that a listing would show. The service runs these requests in one line with the saves of the connection, so that a save and a move of the same file never overlap.

A relay ends the connection to a host when it meets an operation that it does not know. An app can be newer than its local service, and a host newer than both. The client therefore counts a capability that brings a new operation as offered by a host only where its local service offers it too.

### Never in the place of another

A move or a new name uses the system's rename that fails where something has the name (`renameat2` with `RENAME_NOREPLACE`, `renamex_np` with `RENAME_EXCL`). A file system that does not know it (NFS, drives of Windows in WSL) gets a look at the name and then an ordinary rename, as file managers do. Linking a file under its new name and removing the old one would never replace a target, but would remove what an agent has put in the place of the source in between. A name that differs from the old one only in case is allowed where both are the same entry. A link is moved itself, not what it leads to. Another file system answers `other_disk`, a folder into itself `invalid`. What has moved before a failure stays moved, and the answer says so.

### In the window

- The chosen entries are names, so that a refresh keeps them. The preview follows a plain click or the arrow keys as before; Ctrl, Shift and right clicks leave it alone.
- A drag carries the absolute paths, the connection and the machine. It survives that the list under it changes, which lets a folder open under the pointer after 0.7 s.
- A target shows whether it takes the drop and what will happen. Folders that are dragged, the folder that the entries are in, and panes of other machines take none.
- After a request the folder is listed again. The notice offers *Undo* for ten seconds: the same message the other way round, which replaces nothing either.
- A terminal takes the drop as its quoted path, like the path of a dropped file that its machine can read.

### Ownership

`viewer/files.rs` in the service carries the message out. In the window `viewer/folder/` gets `selection.rs` (which entries are chosen, no interface), `menu.rs`, `drag.rs` and `names.rs` (the field for a new or another name). `folder.rs` keeps the place, the history and the reads.

## Risks / Trade-offs

- A drag can end in the wrong folder. The target is marked, nothing is replaced, and the notice undoes it.
- A process that has the file open keeps writing to it in its new place, as after `mv`.
- Panes that show a moved file say that it is gone. They are not redirected.
- On a file system without the exclusive rename another program can create the name between the look and the rename. A file or an empty folder made in that moment would be replaced.
- *Undo* moves back whatever has the new name by then, also a version that an agent has written since. That is what undoing a move means, and nothing is replaced by it.

## Architecture impact

Descriptions of core.protocol, server.client_session, client_core.client_document and gpui_workspace, and Viewer Panes in `docs/architecture.md`. No new component or relationship.

## Provisional decisions

- MFE-1 (2027-01-02, provisional, tbd). A move happens at once and can be undone. Alternative: ask first, which makes every drag two steps.
- MFE-2 (2027-01-02, provisional, tbd). No deleting. Servers have no trash that somebody would look into, and a deletion cannot be undone. Alternative: move to the trash of the user's account where there is one.
- MFE-3 (2027-01-02, provisional, tbd). A move to another file system is refused. Alternative: copy and delete, which can stop halfway.
