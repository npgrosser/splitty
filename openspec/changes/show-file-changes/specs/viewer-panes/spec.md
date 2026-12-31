## ADDED Requirements

### Requirement: Changes Since The Last Commit
A server SHALL announce `viewer-changes-v1` for `viewer.read` with `changes` on a pane of one file or folder. Without `browse` the read SHALL compare the pane's file, with a `browse` that names a child that file, and with a `browse` of a directory alone the files below it. The comparison SHALL be between the working tree and the last commit, staged and unstaged changes together, in the repository that holds the file after following links. A file's answer SHALL be its status (`unchanged`, `modified`, `new`, `deleted` or `conflicted`) and, when it is modified, deleted or conflicted, its unified patch unless that exceeds 2 MiB. A folder's answer SHALL be the relative paths and statuses of at most 2,048 changed files with an indication of missing ones. A renamed file SHALL be a deleted and a new one. Ignored files SHALL count as unchanged. Payload shapes are in `docs/protocol.ts`.

With `documentVersion` the answer SHALL describe exactly that version of the file or fail with `changed`. On a repeated read with `ifVersion` the server SHALL answer `viewer.unchanged` without running Git while neither the file nor what the comparison depends on has changed. Outside a repository the read SHALL fail with `not_a_repository`.

A window SHALL ask only a service that announces the capability, beside the reads of the document and without delaying them. It SHALL mark the changed lines of the source and the changed entries of a folder, offer a changed file's patch as a further view of the document, and offer the changed files below a folder as a list that includes deleted ones. A failed comparison SHALL be distinguishable from an unchanged file. A comment on a line of the patch SHALL be a comment on that line of the file.

#### Scenario: An uncommitted edit
- **WHEN** a shown file has a staged and a further unstaged edit
- **THEN** the source marks the lines of both, and the file's changes show both against the last commit

#### Scenario: The edit is committed
- **WHEN** the changes of a shown file are committed in a terminal
- **THEN** the marks disappear within a few seconds although the file has not changed

#### Scenario: A file written during the comparison
- **WHEN** the file changes after the window has read it and before its changes are compared
- **THEN** the read fails with `changed`, and the window compares the new version once it shows that

#### Scenario: Going through the changed files
- **WHEN** a folder holds a modified file in a subfolder and a deleted file, and the user lists the changed files
- **THEN** both are offered without entering the subfolder, and the deleted file shows its removed lines

#### Scenario: An unusual name
- **WHEN** the changed file's name holds characters of a Git path pattern
- **THEN** only this file is compared

#### Scenario: An older service
- **WHEN** the connection lacks `viewer-changes-v1`
- **THEN** no comparison is requested and documents and folders work as before
