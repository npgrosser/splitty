## ADDED Requirements

### Requirement: Changing A Comparison
A server that lists `branch-changes-v1` in `mux.welcome.capabilities` SHALL take the op `set_comparison` from a client connection. It SHALL replace what a comparison pane compares with the op's `staged`, `base` and `branch` together, raise the pane's `revision`, give the pane the title of the new comparison, and keep its annotations. The directory SHALL stay, or with `branch` become the top folder of its checkout, whatever the op says about it. Opening the same comparison again SHALL then find that pane.

The server SHALL refuse the op with `mux.op_failed` naming the pane and change nothing when the pane shows no comparison, when `open_viewer` would refuse the comparison, and while a process waits for the review of the pane. The control API SHALL answer 400. A client SHALL NOT send the op without the capability.

#### Scenario: Another base
- **WHEN** a window sends `set_comparison` with `branch` and the base `develop` for a pane with two annotations
- **THEN** the pane keeps both, its revision has risen by one, and the next read compares with where the branch left `develop`

#### Scenario: Somebody waits for the review
- **WHEN** a process waits for the review of a comparison pane, and a window sends `set_comparison` for it
- **THEN** the window receives `mux.op_failed` with the pane, and the pane shows what it did

#### Scenario: From a process in a pane
- **WHEN** a process sends `POST /api/mux/op` with `set_comparison` over the owner control socket
- **THEN** it answers 400, and nothing changes

### Requirement: Questions About A Checkout
A server that lists `branch-changes-v1` SHALL answer `git.summary` with `git.summarized` and `git.choices` with `git.listed`, on the same connection, to its sender only and under the same `requestId`, or with `git.failed` and a code of `viewer.failed` (shapes in `docs/protocol.ts`). Both name a directory and need no pane. They SHALL change nothing, and SHALL follow the rule, the limits and the care of comparisons from a branch.

`git.summary` SHALL say which branch is checked out, what its changes begin with, and how many files and lines a comparison with the same `base` has, including what that leaves out, and SHALL say when there can be more because a folder cannot be read. `git.choices` SHALL name at most 200 branches, local and of remotes, with the most recent commit first, and at most 200 other worktrees of the repository that exist, with their branches. Another repository in the place of a worktree SHALL NOT count as one. Names that are not valid for a branch or a viewer pane's path SHALL be left out.

The server SHALL run at most two of these questions of a connection at once, beside its viewer reads, and answer `busy` beyond. It MAY drop an answer for which the connection has no room. A client SHALL count an answer as lost after 30 seconds and go on with its other questions. A window that shows a host through the local service SHALL ask only when both announce the capability.

#### Scenario: The size of a branch
- **WHEN** a branch has changed three files in commits and has one new file that is not committed
- **THEN** `git.summarized` names four files, and the lines of all of them

#### Scenario: Branches and worktrees
- **WHEN** a window asks for the choices in a folder below one of three worktrees
- **THEN** it receives the branches and the two other worktrees

#### Scenario: Lost answers
- **WHEN** the answers to two questions are lost, and a third question waits for its turn
- **THEN** the third one is asked 30 seconds later, although nothing else arrives

#### Scenario: A name that looks like an option
- **WHEN** a client sends `git.summary` with the base `--exec=x`, or with a relative directory
- **THEN** it receives `git.failed` with the code `invalid`, and Git is not run

#### Scenario: No repository
- **WHEN** the directory is in no Git working tree
- **THEN** the answer is `git.failed` with the code `not_a_repository`
