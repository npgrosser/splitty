# Proposal

## Why

A split opens where the program in the foreground is. An agent often moves to a worktree of its own, and then every terminal opened beside it lands in that worktree, although the user has not gone there. Beside an agent a split is usually the start of other work.

## What Changes

- A split or a new tab beside a terminal starts in the folder of the shell in that terminal, whatever a program does that runs there. After a `cd` in the shell it starts in the new folder, as before.
- Of a shell in a shell the inner one counts.
- Without a shell, as in a job or a tab that runs an agent directly, it starts in the folder the terminal was started in.
- The same holds for an agent started in a new tab, and for what is opened from a page that a terminal has shown.
- This replaces the rule of `show-where-agents-work` for splits. The pane still names the folder of the program, and the chat its branch.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `workspace-model`: where the terminal of a split or a new tab starts.
- `agent-session-view`: where an agent in a new tab starts.

## Impact

`splitty-core` (process metadata, a field of the session's record, mux reducer), `splitty-server` (the observer of terminals), the description of a split for the voice assistant, `docs/architecture.md`, `docs/protocol.ts`. The server decides, so a window of an older version gets the new behavior from it, and a host with an older server keeps the old one.

Out of scope: a command that opens a terminal in the folder of the program. Also where a saved template and a terminal restored after a restart start: both keep the folder of the program, which an agent needs to find its conversation again.

**Architecture impact**: none in the model. `docs/architecture.md` describes the folder of the shell beside that of the program.

## Decisions

- The shell is found by its process, from the program in the foreground upwards, and not by a report of the shell: it needs no integration and works in any shell. The first process of a terminal counts as its shell whatever its name, unless Splitty started it as a program.
- The folder is observed with the other values of the terminal and recorded, not read at the split. That keeps the reducer free of processes, and the record answers where no shell is.
- A script that is started as `bash script.sh` counts as a shell: its process does not tell the two apart. A split beside it starts where the script is, as before.
