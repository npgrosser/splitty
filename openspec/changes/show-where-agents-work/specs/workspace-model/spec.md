## MODIFIED Requirements

### Requirement: Split Session Inheritance
The session of a pane created by `split_pane` or `new_tab` SHALL start in the op's `cwd` if given, else in the source pane's known working directory (see `mux-protocol`, Folder Of A Terminal), which for a managed job is that of its program and not that of its launch, else in the source session's working directory. It SHALL use the op's shell profile if given, else the source session's shell profile, else, for a source pane without a session such as a viewer pane, the default shell profile. The source session's legacy shell value SHALL be inherited only when the op names no shell profile. On a server advertising serverDerivedPaneState, clients SHALL send cwd and shell profile only when explicitly selected; new tabs and splits use the same server inheritance.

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
- **WHEN** the pane of a managed job started in `/w/app`, whose agent has moved to `/w/app/.claude/worktrees/fix`, is split without `cwd`
- **THEN** the new terminal's session starts in `/w/app/.claude/worktrees/fix`
