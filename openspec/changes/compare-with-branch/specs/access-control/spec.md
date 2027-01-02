## MODIFIED Requirements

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

### Requirement: Read-only comparisons
For comparison panes, for the changes of a file or folder and for questions about a checkout the service SHALL bound time, concurrency and output and use fixed Git operations, with the names of files and branches taken literally, without command interpolation, repository-defined helpers, external diffs, hooks, text conversion commands, paging or network fetch. The bounds SHALL cover the search for the repository and its worktrees. Where a file system does not respond, the request SHALL fail in time, and its work SHALL count as running until it ends. The service SHALL write nothing to the repository, also no object for a new file. A failure SHALL be visible without returning a partial patch as complete, and changes that are left out and folders that cannot be read SHALL be named as such.

Names of branches and worktrees can come from a host or from others who write to the repository. The service and the window SHALL take only those that are valid for a branch or a viewer pane's path, at most 255 bytes long for a branch, without control characters and without invisible or bidirectional formatting characters.

#### Scenario: Repository with a filter
- **WHEN** a changed file has a configured clean filter and an external diff driver
- **THEN** neither command runs during comparison

#### Scenario: Marks in a repository with helpers
- **WHEN** a repository configures a clean filter, an external diff driver and a file system monitor, and a window shows one of its files and folders
- **THEN** none of them runs, and the index keeps its bytes

#### Scenario: New files in a comparison
- **WHEN** a comparison from a branch shows new files with their content
- **THEN** every file that Git keeps for the repository has the same bytes and time as before

#### Scenario: A misleading name
- **WHEN** a repository holds a branch whose name turns the direction of the text
- **THEN** no answer and no patch names it
