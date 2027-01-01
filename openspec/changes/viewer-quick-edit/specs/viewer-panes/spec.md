# viewer-panes Delta

## ADDED Requirements

### Requirement: Writing A Document
With `viewer-write-v1` a client SHALL be able to save the document of a viewer pane that names one file, or the file that it previews from a folder, with `{"type":"viewer.write","requestId","paneId","text","version"}` over the connection whose screen holds the pane. For a file in a folder the message SHALL carry the same `browse` with a `name` as its read. `text` SHALL be at most 1 MiB of UTF-8 and `version` the one of the content that the user has changed. The server SHALL answer `{"type":"viewer.written","requestId","version"}` with the version of the file as it is then, or `viewer.failed` with a code. Besides those of a read the codes SHALL be `changed` when the file has another version, `exists`, `read_only` when the service may not write it, and `no_space`. A failed write SHALL leave the file as it was. The server SHALL follow symbolic links and leave them in place, write only a regular file that exists, and keep its permissions. Nobody who reads the file SHALL see a part of the new content, except where the file has several hard links, belongs to another user or lies in a folder that takes no new file; there the server SHALL write into the file itself.

With `"create":true` in place of `version` the message SHALL create a new file named by `browse` in the folder that the pane shows or one below it, with the permissions that new files of the user have, and SHALL fail with `exists` when anything has that name. It SHALL create no folder.

#### Scenario: Saved
- **WHEN** a client writes a shown file with the version that it has read last
- **THEN** the file has the new text and its old permissions, and the answer carries a version that a read answers with `viewer.unchanged`

#### Scenario: An agent was faster
- **WHEN** another program has changed the file since the client read it
- **THEN** the write fails with `changed` and the file keeps what the other program wrote

#### Scenario: A linked configuration
- **WHEN** the path of the pane is a symbolic link to a file
- **THEN** the file that it leads to has the new text, and the link is still one

#### Scenario: A new file
- **WHEN** a client creates `notes.md` in a shown folder that has no such file, and then once more
- **THEN** the first write creates it, and the second fails with `exists`

### Requirement: Editing A Document
A window SHALL let the user edit a text file of at most 1 MiB in its pane where the service announces `viewer-write-v1`, and SHALL save it only on their command. It SHALL keep the line ends and the byte order mark that the file has. While a document is edited, its pane SHALL NOT replace the user's text with a new version of the file, and SHALL say that there is one. When a save fails with `changed`, the user SHALL keep their text and choose between the file as it is now and saving theirs over it; the latter SHALL name the version that is there by then. Unsaved changes SHALL be marked, SHALL outlast a lost connection and a change of tab, and SHALL be lost only after the user has confirmed it, also when they close the Screen or the window. They SHALL NOT be written anywhere before the save.

#### Scenario: The file changes meanwhile
- **WHEN** an agent rewrites a file that the user is editing
- **THEN** their text stays, and the pane says that the file has changed

#### Scenario: Closing with changes
- **WHEN** the user closes the Screen of a pane with unsaved changes
- **THEN** the window asks first, and their text is still there after a no
