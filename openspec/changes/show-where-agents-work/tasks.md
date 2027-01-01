# Tasks

## 1. Folder of a terminal

- [x] 1.1 Keep the path of a deleted folder without the suffix of Linux. Unit test with a folder whose name ends like that suffix.
- [x] 1.2 Let the pane of a managed job follow the folder of its program and leave its title alone. Extend the reducer's unit tests, including a split beside it.
- [x] 1.3 Keep the folder that Codex reports with its conversation in a file of its own beside the registration, and use it while that Codex is in the foreground. Unit tests for the report with, without and with an invalid folder, for its withdrawal and for an older registration; extend the PTY test of the registration.
- [x] 1.4 Start a terminal in the nearest existing parent of a folder that is gone. An agent at the root of a terminal still needs its own folder. Unit tests for the choice, extend the in-process test of a split.

## 2. Branch in the chat

- [x] 2.1 Read the branch of a folder from Git's files: a repository, a linked worktree, a submodule, a folder inside it, a detached head, no repository, malformed and oversized files. Unit tests over temporary directories.
- [x] 2.2 Send it with the frames of a chat and refresh it while the chat is open. Extend the in-process test of the frames and the one for a frame without the field.
- [x] 2.3 Show it beside model and context, with the full path as its tooltip. View test with a branch, without one and in a narrow chat.

## 3. Documentation and verification

- [x] 3.1 `docs/architecture.md`, `docs/agent-sessions.md`, `openspec/open-decisions.md`.
- [x] 3.2 Try it with the real tools in an isolated server: `claude -w` and `codex --worktree` as jobs, a split beside each, a deleted worktree.
- [x] 3.3 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The reviewer is a GPT model and did not build the change, whose builder is a Claude model. It reviewed all three changes of this branch together (`main...`): the built binary in disposable homes, real terminals, and OpenSSH in a namespace of its own. Each round of corrections had a recheck. The last one, of `fix(jobs): take no answer of a host about another job`, approved the whole branch.
  - Its own probes. A folder `tree` is deleted beside an existing one that is named `tree (deleted)`. Expected: the session keeps the path of `tree`. Observed: it took the other folder. A linked checkout with an unreadable `.git` file lies in a repository on `main`. Expected: no branch. Observed: `main`.
  - Lead decisions. Fixed now: both. Alongside: a Git file that is replaced by a pipe while it is opened. Rejected: a program in the foreground that is not Codex can report a folder with the token of its own terminal. The program in the foreground decides the folder anyway, and the spec says now what the token proves.
  - The first recheck closed the folder. A nested repository whose `.git` folder cannot be entered showed the branch around it, which the correction had caused. Only what does not exist is passed by now, and the second recheck closed it.
- [ ] 3.4 Full check before the merge as listed in AGENTS.md under Checks, with the GPUI view tests.
