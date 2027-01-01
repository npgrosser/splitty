# Proposal

## Why

An agent often works in a folder of its own, usually a Git worktree. Splitty does not always know it. A job whose program changes the folder, as `claude -w` does, still counts as being in the folder it was started in. `codex --worktree` keeps its process in the main checkout and works elsewhere. Once a worktree is deleted, a split beside its terminal opens in the home directory. And the chat of an agent does not say at all where the agent works.

## What Changes

- The pane of a managed job follows the folder of its program, as an ordinary terminal does. A split or a new tab beside it opens there.
- While a Codex in the foreground reports its conversation to the terminal, the folder of that conversation counts as the folder of the terminal.
- A terminal for a folder that no longer exists starts in the nearest parent that does, instead of in the home directory. The path of a deleted folder is kept as it was, without the mark that Linux adds to it.
- The chat shows the Git branch on which its agent works, next to model and context. Without a branch, as in a detached worktree, it shows the name of the folder.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `mux-protocol`: what counts as the working directory of a session and a pane.
- `terminal-sessions`: where a terminal starts when its folder is gone.
- `workspace-model`: a split beside a managed job.
- `agent-session-view`: the branch in the chat.

## Impact

`splitty-core` (process metadata, PTY registration of Codex, mux reducer), `splitty-agent` (a field of the chat's frames that older desktops ignore), `splitty-gpui` (the chat's line above the composer), `docs/architecture.md`, `docs/agent-sessions.md`. Terminals kept by an older session keeper learn nothing new about Codex until they are started again.

Out of scope: a command or a setting that creates, copies or removes worktrees. `claude -w`, `codex --worktree` and `git worktree` do that. Also where an agent works that stays in one folder and edits files in another, and the folder of a Codex that was started with options for its permissions or its configuration, which reports no conversation to its terminal. Its chat still has the branch.

**Architecture impact**: none in the model. `docs/architecture.md` describes the two sources of a terminal's folder and the branch in a frame.

## Decisions

- Codex sends the folder inside the OSC 7577 report that Splitty already verifies. It goes into a file of its own beside the registration, because older versions refuse a registration with a fourth field.
- The branch is read from Git's files on the machine of the agent, without running Git: a repository can configure programs that Git would run.
- SWA-1 (provisional, tbd) The nearest existing parent replaces the home directory. The main checkout of a deleted worktree would be closer to the work, but after the deletion nothing in the folder names it any more.
- SWA-2 (provisional, tbd) The branch alone, and the folder only where there is none. Both would take room from the model and the context on every line, and the tooltip has the full path.
