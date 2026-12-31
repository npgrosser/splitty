# Design

## Context

A comparison pane runs Git with private metadata, so that neither filters, hooks nor the user's index are touched. It covers a whole repository and is refreshed by hand. File and folder panes read over the same connection with versions and bounded answers.

## Goals / Non-Goals

Show at a glance what is uncommitted, where the reader already is, for local files and hosts alike. Keep the document's own reads as fast as before. Exclude writing to the repository and a second diff presentation.

## Decisions

- **One question beside the document.** `viewer.read` takes `changes` for the pane's file, or together with `browse` for a folder or one of its files. The answer is a JSON document in the usual chunks. It has places of its own beside the document's reads, on both ends, and holds only Git's output against the connection's budget. A slow repository therefore never delays a file or a listing. An older service is not asked.
- **The last commit is the base.** Staged and unstaged changes count together. A new file has a status and no patch, since every line would be marked. Git's status decides between unchanged, modified, new, deleted and conflicted. A file that only left the index is still there: it counts as new, or as unchanged once it is ignored.
- **The answer fits the text shown.** The question names the version of the document. The service checks it before and after running Git and fails with `changed` otherwise. Marks show only beside the version they describe. The diff of the previous version stays in view until the next one arrives, and its numbers lead to no line meanwhile. A preview in the explorer is read again after `changed`.
- **Asking again is cheap.** The version of a file's answer holds a digest of what decides it: the metadata of the file, index, configuration and ignore files, and the commit that `HEAD` names. The service recomputes this digest from metadata alone and answers `viewer.unchanged` without running Git. A shown file is asked about every five seconds, so a commit removes the marks. A folder is compared when it is listed.
- **One row model.** The list of changed files replaces the rows of the folder. Selection, filter, keys and preview work the same. Paths from the service are joined one checked component at a time.
- **Comments belong to the file.** In the changes of a file, a line number of the new version stands for that line of the document. Removed lines take no comment. Comparison panes keep their comments on sides.

## Risks / Trade-offs

- A repository too large for ten seconds of `git status` has no marks in the explorer. The window says so, and reading files is unaffected.
- Filters configured by the user do not run. A file kept in Git LFS therefore compares as a binary change once it is modified.
- A change that is staged and undone in the working tree is marked in the explorer, as the next commit would hold it, while the file itself shows no difference.
- Repositories with another ref storage than files are refused instead of showing every file as new.

## Architecture impact

Extend the descriptions of core.protocol, server.client_session, client_core.client_document and gpui_workspace in `architecture/*.c4` and Viewer Panes in `docs/architecture.md`. No new component or relationship.

## Provisional decisions

- SFC-1 (2026-12-31, provisional, tbd). Compare with the last commit. The index as base would hide what is staged.
- SFC-2 (2026-12-31, provisional, tbd). Show a rename as a deleted and a new file. Finding renames needs a comparison of the whole repository for each file.
- SFC-3 (2026-12-31, provisional, tbd). Compare a folder on listing and refresh, and a shown file every five seconds. Polling folders would run Git over the whole tree again and again.
- SFC-4 (2026-12-31, provisional, tbd). Files opened from the list of changed files start with their changes, others with the document and its marks.
