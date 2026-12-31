## MODIFIED Requirements

### Requirement: Viewer Documents Stay With Their Connection
A client SHALL read a viewer pane's document only over the connection whose screen holds the pane, and SHALL show it only in that pane. A server SHALL read only the named file, the requested folder listing or preview of a folder pane, the permitted HTML resource supplement, the recorded repository comparison, or the changes of that file or folder since the last commit for viewer reads, anchors and reviews, and SHALL leave user files, the index and repository untouched. Only private temporary metadata for isolating Git may be created and removed. Patch paths are labels and SHALL never cause file access. Every client connection of a server MAY open viewer panes and read their documents, the authority it already has by starting a terminal on that server. The control API, and with it the processes in panes, MAY open viewer panes but SHALL NOT read a document's content or a `text` document's text, except the passages that annotations the user handed over quote (see `viewer-annotations`, Agents Read And Reply To Handed-Over Threads). A restricted agent grant socket SHALL do neither.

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
- **WHEN** a host includes an absolute path, parent segment or other invalid child name in a listing
- **THEN** the window refuses it and never uses it for a read, a shell command or a local destination

### Requirement: Read-only comparisons
For comparison panes and for the changes of a file or folder the service SHALL bound time, concurrency and output and use fixed Git operations, with file names taken literally, without command interpolation, repository-defined helpers, external diffs, hooks, text conversion commands, paging or network fetch. A failure SHALL be visible without returning a partial patch as complete.

#### Scenario: Repository with a filter
- **WHEN** a changed file has a configured clean filter and an external diff driver
- **THEN** neither command runs during comparison

#### Scenario: Marks in a repository with helpers
- **WHEN** a repository configures a clean filter, an external diff driver and a file system monitor, and a window shows one of its files and folders
- **THEN** none of them runs, and the index keeps its bytes
