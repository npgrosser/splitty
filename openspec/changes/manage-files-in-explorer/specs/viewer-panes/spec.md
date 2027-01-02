# viewer-panes Delta

## ADDED Requirements

### Requirement: Arranging A Folder
With `viewer-files-v1` a client SHALL be able to move, rename and create entries with `{"type":"viewer.files","requestId","paneId","action"}` over the connection whose screen holds a pane that names a folder. `action` SHALL hold exactly one of `move` with at most 1,000 absolute `entries` and an absolute `directory`, `rename` with an absolute `path` and a `name`, or `createFolder` with an absolute `directory`, a `name` and optionally `existing`, with which a folder that is there already is a success. A name SHALL be one component that a listing would show.

The server SHALL answer `{"type":"viewer.files_done","requestId","done","failed"}`: for each entry that has moved or was created its path then and, where it had one, its path before, and for each other one its path and a code. What has moved before a failure SHALL stay moved. Besides those of a read the codes SHALL be `exists` when something has the name, `read_only`, `other_disk` when the folder lies on another file system, and `invalid` also for a folder that would go into itself. `viewer.failed` SHALL answer a request that as a whole is malformed or names a pane that shows no folder. The server SHALL carry these requests and the writes of a connection out one after the other.

Nothing that has the name already SHALL be replaced by a move, a new name or a new folder. Where the file system cannot rename exclusively, the server SHALL look for the name right before. A symbolic link SHALL itself be moved or renamed and not what it leads to. A name that differs only in case from that of the same entry SHALL be accepted.

#### Scenario: Several entries
- **WHEN** a client moves a file, a folder and an entry whose name is taken in the destination
- **THEN** the answer names the first two with their new paths and the third with `exists`, and what had that name is as it was

#### Scenario: Into itself
- **WHEN** a client moves a folder into itself or into a folder below it
- **THEN** that entry fails with `invalid` and nothing has changed

#### Scenario: A link
- **WHEN** a client renames a symbolic link to a file
- **THEN** the link has the new name and leads where it did before, and the file has kept its name

#### Scenario: Another file system
- **WHEN** a client moves a file into a folder on another file system
- **THEN** the entry fails with `other_disk`, and the file is where it was

### Requirement: Arranging Files In The Explorer
A window SHALL let the user choose several entries of a folder pane, move them by dragging them onto a folder of the same machine, rename one and create a folder, where the service announces `viewer-files-v1`. It SHALL name what a drop will do before it happens, take no drop that would do nothing, and never ask for a move between two machines. A move and a new name SHALL happen without a question, and a notice SHALL offer to undo them for a while; undoing SHALL replace nothing either. The preview of an entry that has moved SHALL follow it. An entry that is dropped onto a terminal of its machine SHALL insert its quoted path there without sending it.

The explorer SHALL NOT delete anything.

#### Scenario: Undo a move
- **WHEN** the user has dragged two files into a folder and chooses *Undo*
- **THEN** both are back in the folder they came from

#### Scenario: Undo over something new
- **WHEN** another program has made a file with the old name before the user chooses *Undo*
- **THEN** that file stays as it is, and the window says that the entry was not moved back

#### Scenario: Another machine
- **WHEN** the user drags an entry of a host onto an explorer of this computer
- **THEN** the explorer does not take it and nothing is moved
