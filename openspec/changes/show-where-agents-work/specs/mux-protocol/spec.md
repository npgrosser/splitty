## ADDED Requirements

### Requirement: Folder Of A Terminal
The working directory of a session and of its pane, a managed job's included, SHALL be that of the program in the foreground, refreshed like the other values of Pane State From Session Snapshots. While the program in the foreground reports a Codex conversation with the registration token of its terminal (see `agent-session-view`, Associate by evidence), the folder of that conversation SHALL take its place, provided that it existed on this machine when it was reported. A folder that is deleted below a program SHALL keep its path, without a suffix that the platform adds and also when another folder has that path with the suffix. What a job's record names as `cwd` SHALL stay the folder it was launched in.

#### Scenario: The program of a job changes the folder
- **WHEN** the program of a managed job started in `/w/app` changes to `/w/app/.claude/worktrees/fix`
- **THEN** within about a second the session and the pane name that folder, and the job's `cwd` is still `/w/app`

#### Scenario: Codex works in a worktree
- **WHEN** Codex runs in `/w/app` and reports a conversation whose folder is `/home/me/.codex/worktrees/1f2e/app`
- **THEN** the session and the pane name that folder until Codex reports another one, withdraws the conversation or leaves the foreground

#### Scenario: A report without the token
- **WHEN** such a report without the token of the terminal is printed, as part of a file for example
- **THEN** the folder stays that of the program

#### Scenario: The worktree is deleted
- **WHEN** the folder `/w/trees/fix` is deleted while a shell stands in it
- **THEN** the session and the pane still name `/w/trees/fix`
