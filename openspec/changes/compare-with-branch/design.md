# Design

## Context

Comparison panes (`viewer-diffs-v1`) keep a `Comparison` in a text record and read a unified patch of the whole repository. Files and folders (`viewer-changes-v1`) are compared with the last commit beside their own reads. Both run Git with private metadata, so that neither filters, hooks nor the user's index are touched. The chat reads the name of the branch from Git's files without running Git.

## Goals / Non-Goals

What is reviewed is the work on a branch, whether or not it is committed. One rule decides what "the work on this branch" is, and every place uses it. Nothing writes to a repository or fetches.

## Decisions

### What a branch is compared with

The service decides, from what the repository has:

1. Candidates are the branch that `refs/remotes/origin/HEAD` names, with the local branch of the same name. Without it, `main` and `master`, local and of `origin`. Without those, in a linked worktree, the branch of the main checkout.
2. For each candidate that exists, the fork is `git merge-base <candidate> HEAD`. The candidate whose fork has the fewest commits up to `HEAD` wins, the local one on a tie. A local `main` that is behind `origin/main`, or ahead of it, would otherwise show commits of others.
3. Where `HEAD` is on one of the candidates itself, or there is none, the comparison begins at the last commit.
4. A branch named by the user replaces the candidates.

The comparison is the working tree against the fork commit: commits, staged and unstaged edits together. New files that Git does not ignore count as added, with their content.

### In the record and on the wire

- `GitComparison` gains `branch: true`, alone for the rule above or with `base` for a named branch. `branch` excludes `staged`.
- In the stored record `branch` lies beside `diff`, not inside it. Earlier services and clients refuse unknown fields inside `diff`, and a record that a service does not know costs it the whole workspace after a downgrade. Without the field they show an ordinary comparison.
- The operation `set_comparison` gives a comparison pane another `directory`, `staged`, `base` or `branch`. It raises the revision and keeps the annotations, which are anchored again in the new patch. Reopening an identical comparison still selects its pane.
- The patch begins with lines of the form `Untracked: …` that comparisons already have: `Branch:`, `Since:` with name and commit, `Commits:` and `Behind:`. What the pane says about the comparison therefore always fits the patch in view. Earlier clients skip lines before the first file.
- `viewer.read` takes `changes.since: { base?: string }` for a file or folder. Without `since` the last commit counts, as before. The stamp of a file's answer covers the commits that the fork depends on.
- `git.summary { requestId, directory, base? }` answers `{ branch?, since?: { name, commit, ahead, behind }, files, added, removed }`, and `git.choices { requestId, directory }` the branches, most recent first and at most 200, and the worktrees of the repository with path and branch. They are about a checkout and need no pane. Failures are `git.failed` with the codes of viewer reads.
- One capability, `branch-changes-v1`, covers all of it.

### Limits

A file with more than 2 MiB of changes keeps its header and one line that says so. Beyond 8 MiB in total the remaining files are treated alike. New files follow the same limits, and beyond 2,048 of them only their names are listed. Time, concurrency and isolation stay as they are. Summaries and choices run at most two at a time per connection, apart from reads.

### New files

Git lists them only by name. The patch of a new file is either written by the service from its bytes or made by Git from a private index that holds the path with the intent to add. Neither may write an object into the repository.

### In the window

- The review's header names the branch, what the comparison begins with, the number of files and lines, and how far the other branch has gone on. A menu there switches: *Whole branch*, *Not committed*, *Other branch…*, and the other worktrees.
- The list of files stands beside the patch where the pane is wide enough, and above it otherwise.
- A tick per file is kept in the window's memory for the pane, with a digest of the file's patch. It holds while the digest does.
- The explorer has one line for Git in a repository: branch, what the marks compare with, number of changed files, and the way to the review. The default there is the last commit: while somebody reads and edits, that is what "changed" means. The choice belongs to the pane and lasts as long as it does.
- The chat asks for the summary when it comes on display, when the branch changes and when a turn ends, not in between.
- The menu of the branch in the chat and the terminal's Review Changes open the same comparison. With a service that lacks the capability they open what they did before.

### Ownership

`splitty_server::git` owns repositories: finding them, the private metadata, running Git, the rule for the fork, status and patches. It has errors of its own. Viewer reads, the two messages and the CLI are its callers. The window's part is in `viewer/changes.rs`, `viewer/diff.rs` and a new `viewer/checkout.rs`; the explorer only shows what they give it.

## Risks / Trade-offs

- A branch that began at another feature branch shows that one's commits too, until the user names it as the base.
- A squash merge leaves a branch "ahead" although its content is on `main`. The comparison then still shows the branch's changes.
- The fork of a shallow clone may be unknown. The comparison says so instead of guessing.
- The header lines make a patch of an empty comparison non-empty. The parser treats a patch of header lines alone as one without files.

## Architecture impact

`architecture/server.c4` gains the component `git` with the relationship from `client_session` and `cli`. Descriptions of core.mux, core.protocol, client_core.native_workspace, client_core.client_document and gpui_workspace change, as does Viewer Panes in `docs/architecture.md`.

## Provisional decisions

- CWB-1 (2027-01-02, provisional, tbd). Review Changes begins at the fork on a branch and at the last commit otherwise. `splitty diff` keeps the unstaged changes as Git does.
- CWB-2 (2027-01-02, provisional, tbd). The nearer of the local and the remote main branch is the fork. Alternative: always the remote one, which shows local commits of others where nobody pushes.
- CWB-3 (2027-01-02, provisional, tbd). The explorer starts with the last commit, also on a branch. Alternative: the fork everywhere, which marks whatever the branch has ever touched.
- CWB-4 (2027-01-02, provisional, tbd). Ticks stay in the window's memory. Alternative: in the record of the pane, for all windows and after a restart.
