## MODIFIED Requirements

### Requirement: Split Session Inheritance
The session of a pane created by `split_pane` or `new_tab` SHALL start in the op's `cwd` if given, else, beside a terminal, in the folder of the shell in it. That is the innermost shell which the program in the foreground was started from or which is in the foreground itself. A program that changes its own folder, or a Codex that reports another one (see `mux-protocol`, Folder Of A Terminal), SHALL NOT change it. The first process of an ordinary terminal counts as a shell whatever its name. In a terminal without a shell, as of a managed job or an agent tab that runs its program directly, the folder it was started in SHALL take its place. The last known folder SHALL hold while the shell cannot be observed. Where neither is known, and beside a viewer pane, the source pane's known working directory SHALL be used, else the source session's. The session SHALL use the op's shell profile if given, else the source session's shell profile, else, for a source pane without a session such as a viewer pane, the default shell profile. The source session's legacy shell value SHALL be inherited only when the op names no shell profile. On a server advertising serverDerivedPaneState, clients SHALL send cwd and shell profile only when explicitly selected; new tabs and splits use the same server inheritance.

#### Scenario: Inherit profile and directory
- **WHEN** a pane whose session uses profile `zsh` in `/work` is split without `cwd` or profile
- **THEN** the new session uses profile `zsh` and starts in `/work`

#### Scenario: Explicit profile overrides inheritance
- **WHEN** a pane whose session has a legacy shell value is split with an explicit shell profile
- **THEN** the new session uses the explicit profile and carries no legacy shell value

#### Scenario: Split of a viewer pane
- **WHEN** a viewer pane of `/home/me/app/PLAN.md` is split without `cwd` or profile
- **THEN** the new terminal's session starts in `/home/me/app` with the default shell profile

#### Scenario: Split beside an agent in a worktree
- **WHEN** an agent that was started from a shell in `/w/app` has moved to `/w/app/.claude/worktrees/fix`, and its pane is split without `cwd`
- **THEN** the new terminal's session starts in `/w/app`

#### Scenario: Split beside a shell that moved
- **WHEN** the shell of a pane has changed to `/w/app/.claude/worktrees/fix`, with or without a program started there, and the pane is split without `cwd`
- **THEN** the new terminal's session starts in `/w/app/.claude/worktrees/fix`

#### Scenario: Split beside a shell in a shell
- **WHEN** a shell in `/w/app` runs another shell that has changed to `/w/lib`, and the pane is split without `cwd`
- **THEN** the new terminal's session starts in `/w/lib`

#### Scenario: Split beside a job without a shell
- **WHEN** the pane of a managed job started in `/w/app`, whose agent has moved to `/w/app/.claude/worktrees/fix`, is split without `cwd`
- **THEN** the new terminal's session starts in `/w/app`
