# Design

## Context

Comparison panes (`viewer-diffs-v1`) keep a `Comparison` in a text record and read a unified patch of the whole repository. Files and folders (`viewer-changes-v1`) are compared with the last commit beside their own reads. Both run Git with private metadata, so that neither filters, hooks nor the user's index are touched. The chat reads the name of the branch from Git's files without running Git.

## Goals / Non-Goals

What is reviewed is the work on a branch, whether or not it is committed. One rule decides what "the work on this branch" is, and every place uses it. Nothing writes to a repository or fetches.

## Decisions

### What a branch is compared with

The service decides, from what the repository has:

1. Candidates are the branch that `refs/remotes/origin/HEAD` names, with the local branch of the same name. Without it, also where it names a branch that is gone, `main` and `master`, local and of `origin`. Without those, in a linked worktree, the branch of the main checkout.
2. For each candidate that exists, the fork is `git merge-base <candidate> HEAD`. The candidate whose fork has the fewest commits up to `HEAD` wins, the local one on a tie. A local `main` that is behind `origin/main`, or ahead of it, would otherwise show commits of others.
3. Where `HEAD` is on one of the candidates itself, or there is none, the comparison begins at the last commit. Before the first commit it begins at the tree without files.
4. A branch named by the user replaces the candidates. It is looked up as a local branch, then as one of a remote, always by its full name, so that no name can be an option, a tag or another way to write a commit. `HEAD` as the name means the last commit.

The comparison is the working tree against the fork commit: commits, staged and unstaged edits together. New files that Git does not ignore count as added, with their content.

What a branch has changed can not be read from `git status`: on a branch where everything is committed it is empty. So marks, patches and numbers all come from the comparison with the fork. The status only adds which files Git does not know yet and which have conflicts.

The nearest branch can already hold everything, such as a local `main` after a merge that nobody has pushed. The rule stays as it is, and the answer names the other candidates that exist. The window then says that the branch is merged there and offers `origin/main` beside it.

Where the repository knows no commit that both branches have, the answer is a failure of its own. That is so for a branch that began without the history of the other one, and in a shallow clone that ends too early. The rule takes a related candidate before an unrelated one.

### In the record and on the wire

- `GitComparison` gains `branch: true`, alone for the rule above or with `base` for a named branch. `branch` excludes `staged`.
- In the stored record `branch` lies beside `diff`, not inside it. Earlier services and clients refuse unknown fields inside `diff`, and a record that a service does not know costs it the whole workspace after a downgrade. Without the field they show an ordinary comparison. They also compare only with what can be the name of a commit to them: at most 128 bytes of ASCII letters, digits and a few signs. The name of another branch, such as `fix/#12`, lies beside `diff` as well, and they then show the unstaged changes.
- The operation `set_comparison` replaces `staged`, `base` and `branch` of a comparison pane together. It raises the revision and keeps the annotations, which are anchored again in the new patch. Reopening an identical comparison still selects its pane. The checkout stays: another worktree is another review, with comments of its own, and opens with `open_viewer` beside the pane. While a process waits for the review of the pane the operation is refused, like the replacement of a text, since the answer would judge what that process never showed. Only a window sends it.
- The record of such a comparison names the top folder of the checkout, which the service looks up before the operation reaches the reducer, in at most a second. That holds for one that is opened and for one that another comparison becomes, whose folder the service takes from the record. Otherwise the explorer in `src` and a terminal in the folder above would open two reviews of the same changes, with comments apart. Comparisons without `branch` keep the folder that they were opened with.
- "Not committed" is `branch` with the base `HEAD`: unlike `base: "HEAD"` alone it holds new files with their content.
- The patch begins with lines of the form `Untracked: …` that comparisons already have: `Branch:`, `Since:` with name and commit, `Commits:` and `Behind:`, an `Other:` for each further candidate, `Unlisted:` with the number of files that not even their names have room for, and `Unreadable:` with the number of folders that cannot be read. What the pane says about the comparison therefore always fits the patch in view. Earlier clients skip lines before the first file.
- `viewer.read` takes `changes.since: { base?: string }` for a file or folder. Without `since` the last commit counts, as before. The stamp of a file's answer covers the question and the refs that the fork depends on. A folder's answer also says what its entries compare with, in the form of the summary below.
- `git.summary { requestId, directory, base? }` is answered with `git.summarized { branch?, since?: { name, commit, ahead, behind }, others?, files, added, removed, incomplete? }`, and `git.choices { requestId, directory }` with `git.listed`: the branches, most recent first and at most 200, and the other worktrees of the repository with path and branch. They are about a checkout and need no pane. Failures are `git.failed` with the codes of viewer reads.
- Git runs on private metadata and would name only that one worktree. The service therefore reads `worktrees/*/gitdir` and `HEAD` itself, bounded, and leaves out what is gone, also where another repository has taken its place. The main checkout is the folder around the shared files, unless these have no index, as in a bare repository.
- One capability, `branch-changes-v1`, covers all of it. `git.summary` and `git.choices` are new session operations, and a relay ends the connection of a host when it meets one that it does not know. They go to a host only if the local service announces the capability as well.

### Limits

A file with more than 2 MiB of changes keeps its header and one line, `Not shown: …`, that says so. A comparison has at most 8 MiB, 200,000 lines and 5,000 files, the limits of what reads it, so that one file with many short lines hides the others as little as a large one. A file that no longer fits is treated alike, while smaller ones after it still fit. 1 MiB is kept for the names of such files, also of those that come after all room for changes is used up, and what has no room even there is counted. The window says how many files it does not show. New files follow the same limits, and beyond 2,048 of them only their names are listed. A new file that cannot be read and a repository inside this one are named with that reason.

A folder that the service may not read, such as the data of a container, is no failure: such folders are common, and a review that fails there is of no use. Git passes over them and succeeds. What it says about them is counted, and the patch, the summary and the list of an explorer say that something can be missing. A comparison that shows nothing does not count as unchanged then.

No piece of Git's output is held beyond what the changes of one file may have. The names of new files without their content have the same bound as in the patch, and the rest is counted.

A carriage return or a NUL within a line would spoil the patch of all files: readers begin another line at the one and take a text with the other for something binary. The service writes their pictures in their place, U+240D and U+2400. Line ends with a carriage return stay.

Git treats files above a threshold as binary. The threshold rises from 2 to 8 MiB, the size of what a viewer pane shows, so that a small edit in a large file shows as that edit.

Time and concurrency stay as they are, and cover the search for the repository and its worktrees too. Summaries and choices run at most two at a time per connection, apart from reads, and four in the service. A file system that no longer responds cannot be interrupted. Whoever asked hears after 15 seconds that it takes too long, and the work keeps its places until it ends.

### New files

Git lists them only by name. `git add --intent-to-add` would have it compare them, and writes an object for the empty file into the repository. Instead the service puts the paths into its private index with the ID of the empty file, which needs no object, since Git reads the working tree for them. A patch that the service writes from the bytes of a file would do without this, but would need Git's rules for binary files, attributes, modes and quoted names once more, and would show a file that was moved without staging it as deleted and new.

The private metadata now has an object directory of its own too, with the repository's as its alternate. So Git has no place in the repository where it could write, whatever a version of it does.

The service checks each path before it goes into the index, by size, kind and whether it can be read, because Git gives up on all files for one that it cannot read. Together these files are no larger than what a comparison has room for.

A file that was only taken out of the index looks like a new one, and the fork has it. Git compares such a file whatever its size, since only its changes need room. Otherwise it would count twice, as deleted and as new. Where new files found no room, Git names those that the index has lost, and all new files are gone through once more with that in mind, so that it holds beyond the names that there is room for as well. Where there are too many lost files even for that, the comparison fails instead of counting wrong.

### In the window

- The review's header names the branch and what the comparison begins with. That name opens a menu: *Whole Branch*, the further main branches, *Since the Last Commit*, and *Other Branch or Worktree…*. The last one opens the panel of the command palette with both, where a name is found by typing. A branch stands right above the worktree that has it: who types `main` mostly means the branch, and the changes in the main checkout are something else. A menu would have to wait for the service, and a repository can have hundreds of branches.
- The entries of that panel belong to the connection that was asked. After the host was away its branches and folders can be others, so a choice then does nothing but say so.
- A file that has become one of another kind, such as a link, comes from Git in two parts, as deleted and as new. In the window it is one file, as in Git's own count.
- Above the files stand their number, the lines, the commits of the branch, how far the other one has gone on, and what is missing. All of it comes from the patch in view, never from the record, which may already name the next comparison.
- While a process waits for the review the menu is off, since the service would refuse the change.
- The list of files stands beside the patch where the pane is wide enough, and above it otherwise. It names the file first and then its folder, because a narrow column cuts off the end.
- The ticks of a pane are digests of files' patches in the window's memory. A digest leaves out the line numbers and the IDs of the contents, so it holds when the changes only move or the comparison begins at another commit. A file that is known by its ID alone, such as a picture, keeps that. Files that are only named have none and offer no tick.
- The explorer has one line for Git in a repository, below its list and preview: branch, what the marks compare with, number of changed files, and the way to the review. The default there is the last commit: while somebody reads and edits, that is what "changed" means. The choice belongs to the pane and lasts as long as it does, also when the host was away. The same menu as in a review changes it, without the worktrees, since an explorer goes to one by its path.
- The chat asks for the summary when it comes on display, when the branch or the folder changes and when a turn ends, not in between. The last numbers stand until the next come. Where the service is busy it asks again with the next news of the agent. It asks only while it shows the branch: a chat that has rested knows its folder before it knows the branch there.
- Questions about a checkout wait in the client until the service takes them, two at a time. A question that nobody waits for any more is dropped, and one without an answer after 30 seconds gives way to the next.
- The menu of the branch in the chat and the terminal's Review Changes open the same comparison. With a service that lacks the capability they open what they did before.

### Ownership

`splitty_server::git` owns repositories: finding them, the private metadata, running Git, the rule for the fork, status and patches. It has errors of its own. Viewer reads, the two messages and the CLI are its callers. The window's part is in `viewer/changes.rs`, `viewer/diff.rs`, a new `viewer/checkout.rs` and `agent/chat/amount.rs`; the line of the explorer is drawn around its view, which knows nothing of it.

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
