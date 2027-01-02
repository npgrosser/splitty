## ADDED Requirements

### Requirement: Comparisons From A Branch
A server SHALL announce `branch-changes-v1` for a comparison with `branch`, alone or with a `base` that names a branch. It SHALL compare the working tree with the commit at which the checked out branch left the other one: commits, staged and unstaged edits together, and the files that Git neither knows nor ignores with their content. `branch` SHALL exclude `staged`.

Without `base` the server SHALL choose among the main branches of the repository. These are the branch that `refs/remotes/origin/HEAD` names, local and of `origin`. Where neither exists they are `main` and `master`, local and of `origin`, and where none of those exists, in a linked worktree the branch of the main checkout. It SHALL take the one since which the branch has the fewest commits, a local one on a tie. The comparison SHALL begin at the last commit on one of these branches itself, where there is none, and with the base `HEAD`. Before the first commit every file SHALL be new. Where the repository knows no commit that both branches have, the read SHALL fail with `no_common_commit`, and a `base` that names no branch SHALL fail with `revision`.

The patch SHALL begin with what it compares: the branch, the other branch with the common commit, how many commits each of them has since, and the further main branches. What a window says about a comparison SHALL come from there. Wherever in a checkout such a comparison is opened, or another one becomes it, its record SHALL name the top folder of the checkout, so that it is the same review. The record SHALL hold `branch` beside the comparison, and there too the name of a branch that clients and servers without the capability do not compare with, so that these read the record and show an ordinary comparison.

#### Scenario: Everything is committed
- **WHEN** an agent has committed all its work in a worktree, and the user reviews the changes there
- **THEN** the review shows what these commits have changed

#### Scenario: The nearest main branch
- **WHEN** a branch began at a commit of `origin/main` that the local `main` does not have
- **THEN** its comparison begins at that commit, holds only the work on the branch and names `main` as a further choice

#### Scenario: The other branch goes on
- **WHEN** `main` gets three commits after the branch began
- **THEN** the comparison does not show them as undone, and says that `main` has three commits more

#### Scenario: Commits, edits and new files
- **WHEN** a branch has a commit, a staged file, an unstaged edit, a moved file that is not staged and a new file
- **THEN** one comparison holds all of them, the moved file as moved and the new one with its content

#### Scenario: Everything is merged
- **WHEN** the nearest main branch has every commit of the branch, and nothing else has changed
- **THEN** the window says that this branch has everything already, and offers the further main branches

#### Scenario: From a folder inside
- **WHEN** the user opens the review from an explorer in `/w/app/src`, and then from a terminal in `/w/app`, the top folder of that checkout
- **THEN** both lead to the same pane with the same comments

#### Scenario: Another comparison becomes the review
- **WHEN** a pane shows the unstaged changes of `/w/app/src`, the user switches it to the whole branch, and then opens the review from a terminal in `/w/app`
- **THEN** that pane is the review, with its comments

#### Scenario: The host comes back
- **WHEN** the branches and worktrees of a host are on offer, the host is away for a moment, and the user then chooses one of them
- **THEN** nothing is compared or opened, and the window says that the list has to be opened again

#### Scenario: No common commit
- **WHEN** a shallow clone ends after the commit at which the branch began
- **THEN** the comparison fails with `no_common_commit`, and the window still offers the changes since the last commit

#### Scenario: An earlier version reads the workspace
- **WHEN** a service or client without `branch-changes-v1` reads a workspace with such a comparison, also one from the branch `fix/#12`
- **THEN** it reads the whole workspace and shows an ordinary comparison in that pane

### Requirement: Ticking Off Files
A review SHALL let the user tick off a file as seen. A tick SHALL hold while the changes of its file stay the same, also when they have moved within the file or the comparison begins at another commit, and SHALL go when they differ. It SHALL be kept in the memory of the window for the pane, and no server SHALL learn of it. A file whose changes are left out SHALL NOT offer one.

#### Scenario: A second round
- **WHEN** the user has ticked off two files, and the agent then changes one of them
- **THEN** the tick of that file is gone and the other one remains

#### Scenario: The start moves
- **WHEN** the main branch is merged into the reviewed branch, and a ticked file keeps its changes at other line numbers
- **THEN** its tick remains

## MODIFIED Requirements

### Requirement: Repository diffs
A server SHALL announce `viewer-diffs-v1` for `open_viewer` with source `kind: diff`, absolute `directory`, optional `staged`, `base` or `branch` as in docs/protocol.ts. It SHALL keep just the comparison in a text record with a `diff` field. A terminal's Review Changes action SHALL ask its own server for the changes of the branch in its folder (Comparisons From A Branch), or without `branch-changes-v1` for the unstaged changes, and only with `viewer-diffs-v1`. Identical comparisons on one Screen SHALL reopen as files do.

#### Scenario: Another host
- **WHEN** a user opens changes from a terminal on a host
- **THEN** only that host receives the request and a repeated request reuses the same viewer and its threads

#### Scenario: A host without branch comparisons
- **WHEN** the host announces `viewer-diffs-v1` and not `branch-changes-v1`
- **THEN** Review Changes opens the unstaged changes as before

#### Scenario: An old host
- **WHEN** the server lacks `viewer-diffs-v1`
- **THEN** the window requests an update and sends no diff operation

### Requirement: Reading diffs
A comparison SHALL use versioned viewer reads on its own connection. It SHALL show Working Tree against Index, Index against HEAD for staged, or Working Tree against a named commit for base, with untracked names separately for Working Tree, or the changes of a branch (Comparisons From A Branch). The window SHALL offer the file list and both patch views, distinguish an empty result from an error and support refreshing. No diff content SHALL be persisted apart from annotations.

A comparison SHALL hold at most 8 MiB, 200,000 lines and 5,000 files. A file with more than 2 MiB of changes, one for whose changes there is no room and a new one that cannot be read SHALL be named with the reason in place of its changes. Files without room for their names SHALL be counted. None of them SHALL hide the changes of another file, and neither SHALL a carriage return or a NUL within a line, which the patch shows by their pictures. A path SHALL count once, also when the file was only taken out of the index, unless it cannot be read.

A folder that cannot be read SHALL NOT fail a comparison. The patch SHALL say how many there are, and the window SHALL show that and SHALL NOT call such a comparison unchanged.

The window SHALL let the user change what a comparison pane compares: the whole branch, what is not committed, or another branch. The annotations SHALL stay and find their passages in the new patch. Another worktree of the repository SHALL open as a review of its own.

#### Scenario: A changed comparison
- **WHEN** the working tree changes after the first chunk
- **THEN** the next chunk fails with changed and a fresh read can show the new diff

#### Scenario: One file is too large
- **WHEN** a generated file has 3 MiB of changes and two others have a few lines
- **THEN** the comparison shows the two others, and names the generated one as not shown

#### Scenario: More changes than a comparison holds
- **GIVEN** a branch whose changes fill a comparison before its last files
- **WHEN** it is compared
- **THEN** every one of these files is named as not shown or counted, and the last one with room keeps its changes

#### Scenario: A folder that cannot be read
- **WHEN** a checkout holds the data of a container that the service may not read, and nothing else has changed
- **THEN** the review says that no changes were found and that 1 folder cannot be read

#### Scenario: A large file that the index has lost
- **WHEN** a file of 3 MiB is taken out of the index, and stays in the working tree as it was without being ignored
- **THEN** the comparison of the branch does not name it

#### Scenario: A line with control characters
- **WHEN** a changed line holds a carriage return before its end
- **THEN** the review shows one line with the picture of that character, and the other files as without it

#### Scenario: Only what is not committed
- **WHEN** the user switches the review of a branch to what is not committed
- **THEN** the same pane shows the changes since the last commit, and its annotations remain

### Requirement: Changes Since The Last Commit
A server SHALL announce `viewer-changes-v1` for `viewer.read` with `changes` on a pane of one file or folder. Without `browse` the read SHALL compare the pane's file, with a `browse` that names a child that file, and with a `browse` of a directory alone the files below it. The comparison SHALL be between the working tree and the last commit, staged and unstaged changes together, in the repository that holds the file after following links. A file's answer SHALL be its status (`unchanged`, `modified`, `new`, `deleted` or `conflicted`) and, when it is modified, deleted or conflicted, its unified patch unless that exceeds 2 MiB. A folder's answer SHALL be the relative paths and statuses of at most 2,048 changed files with an indication of missing ones, also where a folder cannot be read. A renamed file SHALL be a deleted and a new one. The patch of a file that was of another kind before, such as a link, SHALL hold both. Ignored files SHALL count as unchanged. Payload shapes are in `docs/protocol.ts`.

With `branch-changes-v1`, `changes.since` SHALL make the comparison begin where the branch began, by the rule and with the failures of Comparisons From A Branch. Files that were changed in commits since then SHALL be named too. A folder's answer SHALL say which branch is checked out and what its entries compare with.

With `documentVersion` the answer SHALL describe exactly that version of the file or fail with `changed`. On a repeated read with `ifVersion` the server SHALL answer `viewer.unchanged` without running Git while neither the file nor what the comparison depends on has changed. Outside a repository the read SHALL fail with `not_a_repository`.

A window SHALL ask only a service that announces the capability, beside the reads of the document and without delaying them. It SHALL mark the changed lines of the source and the changed entries of a folder, offer a changed file's patch as a further view of the document, and offer the changed files below a folder as a list that includes deleted ones. A folder pane SHALL compare with the last commit until the user chooses the start of the branch or another branch for it. That choice SHALL last as long as the pane does in this window. From the folder the user SHALL reach the review of the branch. A failed comparison SHALL be distinguishable from an unchanged file. A comment on a line of the patch SHALL be a comment on that line of the file.

#### Scenario: An uncommitted edit
- **WHEN** a shown file has a staged and a further unstaged edit
- **THEN** the source marks the lines of both, and the file's changes show both against the last commit

#### Scenario: A link becomes a file
- **WHEN** a link is replaced with a file of two lines
- **THEN** the file's changes show the former target as removed and both lines as added, and the source marks both lines

#### Scenario: The edit is committed
- **WHEN** the changes of a shown file are committed in a terminal
- **THEN** the marks disappear within a few seconds although the file has not changed

#### Scenario: Since the branch began
- **WHEN** everything on a branch is committed, and the user has the marks of a folder begin where the branch did
- **THEN** the files that these commits changed are marked, and a shown one has the lines of all of them marked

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

#### Scenario: A service without branch comparisons
- **WHEN** the connection has `viewer-changes-v1` and not `branch-changes-v1`
- **THEN** the folder compares with the last commit and offers no other start
