# access-control Delta

## MODIFIED Requirements

### Requirement: File Transfers Need The User
A client SHALL send `save_image` and `upload` only for the user's own drop or paste into a pane or a scratchpad, for files or folders that the user drops, pastes or chooses for a folder pane (see `viewer-panes`, Uploading Into A Folder), or for a review the user sends to a terminal pane as a file (see `viewer-annotations`), only to the server of that pane's connection, and SHALL paste or insert the returned paths only there. A server SHALL store an upload under its temporary directory by default, or under the existing absolute directory explicitly selected by the user. Without `exact` the server SHALL sanitize the filename; in every case `name` SHALL NOT select a directory. Durable uploads SHALL never follow an existing destination symlink, and SHALL overwrite a file only where the user has chosen to replace it in the version that `replaces` names. A client SHALL read an offered file only after the user chose Save for it, only from the connection that offered it, and SHALL save it only as a download of the window under its sanitized name. File bytes SHALL be relayed by the hub like any other session message and SHALL NOT be passed to a shell.

#### Scenario: Upload name with a path
- **WHEN** an upload names `../../.ssh/authorized_keys`
- **THEN** the server stores it as `authorized_keys` inside a new `upload-` directory of its paste directory

#### Scenario: An exact name with a path
- **WHEN** an upload with `exact` names `../../.ssh/authorized_keys`
- **THEN** it fails with `invalid` and nothing is stored

#### Scenario: Offer without Save
- **WHEN** a host offers a file and the user does nothing
- **THEN** the window reads nothing and the offer expires

#### Scenario: A review sent as a file
- **WHEN** the user sends a review to a terminal pane as a file
- **THEN** the window uploads it to the server of that pane's connection under its temporary directory and inserts the returned path only in that pane

### Requirement: Viewer Documents Stay With Their Connection
A client SHALL read a viewer pane's document only over the connection whose screen holds the pane, and SHALL show it only in that pane. A server SHALL read only the named file, the requested folder listing, tree or preview of a folder pane, the permitted HTML resource supplement, the recorded repository comparison, or the changes of that file or folder since the last commit or the start of its branch for viewer reads, anchors and reviews, and SHALL leave user files, the index and repository untouched. Only private temporary metadata for isolating Git may be created and removed. Patch paths are labels and SHALL never cause file access. Every client connection of a server MAY open viewer panes, read their documents, and ask about the checkout in a directory (see `mux-protocol`, Questions About A Checkout), the authority it already has by starting a terminal on that server. The control API, and with it the processes in panes, MAY open viewer panes but SHALL NOT read a document's content or a `text` document's text, except the passages that annotations the user handed over quote (see `viewer-annotations`, Agents Read And Reply To Handed-Over Threads). A restricted agent grant socket SHALL do neither.

#### Scenario: A host names a local path
- **WHEN** a host's snapshot holds a viewer pane naming `/home/me/.ssh/id_ed25519` and the window shows that host's screen next to local screens
- **THEN** the window reads the document only over the host's connection, the local server reads nothing, and the host answers from its own file system

#### Scenario: A process in a pane reads the workspace
- **WHEN** a viewer pane shows a terminal selection and a process in a pane sends `GET /api/mux/state` over the owner control socket
- **THEN** the answer holds the viewer pane without the selected text

#### Scenario: A handed-over quote
- **WHEN** the user handed over a comment on a passage of a terminal selection shown in a viewer pane, and a process in a pane sends `GET /api/viewer/comments` over the owner control socket
- **THEN** the answer holds the comment with its quoted passage, and neither the rest of the selected text nor annotations the user has not handed over

#### Scenario: Grant socket
- **WHEN** an agent grant socket receives `POST /api/mux/op` with `open_viewer`
- **THEN** it answers 404 and no pane appears

#### Scenario: A file named by a patch
- **WHEN** a patch names an absolute path or a parent directory
- **THEN** the viewer reads only the patch

#### Scenario: An untrusted directory entry
- **WHEN** a host includes an absolute path, parent segment or other invalid child name in a listing or a tree
- **THEN** the window refuses it and never uses it for a read, a shell command or a local destination

### Requirement: Local file copies
Only the user's explicit save, download or drag out of the window, or a download of the assistant that has passed its gate (see `assistant`), SHALL write a copy of a file or folder to this computer. A save SHALL write the complete version in view to the place that the user chooses, with a sanitized suggestion for its name. A download SHALL write to the download folder of this computer. What is dragged out SHALL go where the user drops it. None of them SHALL replace an existing file without the system's own question, send a destination to the source service or write to it.

#### Scenario: Save while switching previews
- **WHEN** the user starts saving a file from a host and another preview arrives before the choice
- **THEN** the chosen new local file contains exactly the original bytes and cancellation creates nothing

#### Scenario: A host lists a folder
- **WHEN** the user only looks at a folder of a host
- **THEN** nothing of it is written to this computer
