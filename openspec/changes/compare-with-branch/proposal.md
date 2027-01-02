# Proposal

Follows [roadmap 117](../../../roadmap/README.md) and the changes `review-diffs` and `show-file-changes`.

## Why

An agent that works in a worktree of its own commits what it has done. Review Changes compares with the index and the explorer with the last commit, so both are empty just when somebody is to approve the branch. A comparison with the tip of another branch, which `splitty diff main` makes, shows the work of others there as if the branch had undone it.

## What Changes

- A comparison can begin where the branch left another one. It holds everything since then: commits, staged and unstaged edits, and new files with their content.
- **Review Changes** shows that on a branch, and everything since the last commit on the main branch itself. The pane says what it compares and can switch to the uncommitted changes, to another branch or to another worktree of the repository.
- A file whose changes are too large is left out by itself and named. Until now it hid the whole comparison.
- Files of a review can be ticked off as seen. A tick goes when the changes of its file change, which shows what a second round is about.
- In a repository the explorer shows the branch and what its marks compare with, offers the same choices and leads to the review.
- The branch in an agent's chat says how much has changed on it.
- `splitty diff --branch [<branch>]` opens such a review from a terminal.
- Git has a module of its own in the service, which viewer panes, the explorer and the chat use.

Out of scope: staging, committing, reverting and fetching, the history and single commits of a branch, blame, pull requests, and creating or removing worktrees. `splitty diff` without `--branch` stays as it is.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `viewer-panes`: what a comparison can begin with, how a review pane changes it, and the same for the marks of files and folders.
- `mux-protocol`: the operation that changes a comparison, and the messages about a checkout.
- `agent-session-view`: the amount of changes at the branch.
- `cli`: `splitty diff --branch`.
- `access-control`: these reads.

## Impact

`splitty-core` (comparison, changes, one operation), `splitty-server` (the Git module, two messages, the CLI), `splitty-client-core` (commands), `splitty-gpui` (review, explorer, chat), `docs/files-and-editors.md`, `docs/agent-sessions.md`, `docs/cli.md`, `docs/protocol.ts`. No new dependency.
