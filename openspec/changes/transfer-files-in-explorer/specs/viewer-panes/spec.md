# viewer-panes Delta

## ADDED Requirements

### Requirement: Reading A Folder At Any Depth
A server SHALL announce `viewer-trees-v1` for `viewer.read` with `tree` and a `browse` of a directory alone, on a pane that names a folder. The answer SHALL be one JSON document in the chunks of an ordinary one: for each file and folder below that directory its relative path, its kind, and for a file its size and its version, folders before what they hold. Symbolic links, special files and folders that cannot be read SHALL be left out and counted, and SHALL NOT be followed. At most 20,000 entries and 2 MiB of paths SHALL be listed, with an indication when there are more. Unfinished uploads SHALL be left out of trees and listings. Payload shapes are in `docs/protocol.ts`.

#### Scenario: A folder with a link
- **WHEN** a folder holds a file, a subfolder with another file and a symbolic link to a folder elsewhere
- **THEN** the answer lists both files and the subfolder, counts one entry as left out, and names nothing of the folder elsewhere

#### Scenario: Too many entries
- **WHEN** a folder holds more entries than the bound
- **THEN** the answer says that it is incomplete

### Requirement: Downloading From A Folder
A window SHALL let the user download files and whole folders of a folder pane to the download folder of this computer, a folder as a folder. It SHALL read each file at one version, and read one that changes meanwhile once more from its beginning. What is downloaded SHALL get its name only once it is complete, SHALL replace nothing, and SHALL leave nothing behind when it fails or is cancelled. Names of the host SHALL be made fit for this computer, so that no name of a host leads out of the new folder, and two that become one SHALL be told apart. A folder whose tree is incomplete, and a file above 512 MiB in a folder or a selection, SHALL fail the download before it writes anything. The window SHALL say how many entries were left out.

#### Scenario: A folder of a host
- **WHEN** the user downloads a folder of a host that holds files at several depths
- **THEN** a new folder with the same files and subfolders is in the download folder, and one that had the name before is as it was

#### Scenario: Cancelled
- **WHEN** the user cancels a download or closes its pane before it is complete
- **THEN** the download folder holds nothing of it

#### Scenario: Names that this computer cannot hold
- **WHEN** a folder of a host holds `a:b` and `a?b` and is downloaded to Windows
- **THEN** both files arrive under two different names that Windows accepts

### Requirement: Uploading Into A Folder
A window SHALL let the user upload files and folders of this computer into a folder pane by a drop, from the clipboard and with a dialog, where the service announces `viewer-files-v1`, `viewer-trees-v1` and `upload-exact-v1`. During a drag it SHALL name the folder that will take the files. Files SHALL keep their names and, where this computer knows them, their permissions. Links and special files SHALL be left out and counted.

It SHALL ask before an upload of more than 500 files or 500 MiB. Before anything is sent, it SHALL look which of the files are there already and, if any are, ask once whether to replace these, to keep both or to skip them. Replacing SHALL cover only the files that the question was about, each at the version that it had then. Keeping both SHALL give each dropped file or folder that meets such a file a free name as a whole. What is taken or has changed since the question SHALL stay as it is and be reported. A folder that is there already without any of the files SHALL be no conflict.

An upload SHALL show its progress and end with its pane or when the user cancels it; complete files SHALL stay.

#### Scenario: Keep both
- **WHEN** the user drops a folder `docs` with a file that exists in the `docs` of the explorer, and chooses to keep both
- **THEN** the whole folder is uploaded as `docs (2)` and the old one is as it was

#### Scenario: Changed since the question
- **WHEN** an agent writes one of the files after the window has asked and before the user chooses to replace
- **THEN** that file keeps what the agent wrote and the window names it, and the others are replaced

#### Scenario: An older service
- **WHEN** the service lacks one of the three capabilities
- **THEN** the explorer takes no files and offers no upload

### Requirement: Dragging Entries Out Of The Window
A window SHALL let the user drag entries of a folder pane to the file manager of the system or another program, where the system takes such a drag. It SHALL offer a copy and nothing else. Entries of this computer SHALL go by their paths. Entries of a host SHALL be promised on Windows and macOS: nothing of them SHALL be read before the user has let go over a program that takes them, and then only over the connection of the pane, under names made fit for this computer as for a download. Each file SHALL arrive at the size and in the version that it had when it was taken, or fail.

While they are read, the explorer SHALL show it like a download and let the user cancel it, and closing the pane SHALL end it. The window SHALL say when something did not arrive.

#### Scenario: A folder of a host
- **WHEN** the user drags a folder of a host into the file manager of this computer
- **THEN** a folder with the same files and subfolders is there, and the one on the host is as it was

#### Scenario: Nobody takes it
- **WHEN** the user presses Escape during the drag or lets go where nothing takes it
- **THEN** nothing of the host has been read

#### Scenario: The file changes meanwhile
- **WHEN** a file of a host changes after another program has taken it and before it has been read
- **THEN** it does not arrive as if it were complete, and the window says so
