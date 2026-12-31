# Proposal

Follows [roadmap 117](../../../roadmap/README.md), which reviews the changes of a whole repository.

## Why

While looking through a project, a reader wants to know what an agent or they themselves changed in the file at hand. Today that needs a separate comparison pane or `git diff` in a terminal. The file explorer and the source view say nothing about it.

## What Changes

- The source view marks lines added, changed or removed since the last commit. A mark leads to the change.
- A changed file has a third view beside the rendered document and its source: its own diff, unified or side by side, in its tab and in the explorer's preview. Comments made there are comments on the file.
- The explorer marks changed files and the folders that hold some. It can list only the changed files below the folder, deleted ones included.
- Read-only. Staging, reverting, committing, history, blame and a choice of the base are out of scope. `splitty diff` and Review Changes stay as they are.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `viewer-panes` gains the comparison of a file and a folder with the last commit.
- `access-control` covers these reads.

## Impact

A negotiated extension of `viewer.read`, answered by the service of the pane with the isolated Git calls that comparisons already use. No stored state, CLI command or dependency.
