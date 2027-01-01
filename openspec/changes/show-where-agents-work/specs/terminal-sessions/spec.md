## MODIFIED Requirements

### Requirement: Working Directory
The server SHALL start a pane's session in the directory its session names (`cwd`), resolved as follows: a relative directory of a template's pane is joined onto the root the template is applied with (see `templates`); a leading `~` expands to the server user's home directory; an absolute path that is missing or no directory falls back to its nearest existing parent directory; an empty path, and one of which only the root directory exists, falls back to the home directory. This SHALL hold for an agent that is started at the root of a terminal as well. A managed job SHALL start in its own directory or not at all (see `managed-jobs`, Launch Validation).

#### Scenario: Relative directory with root
- **WHEN** a template whose pane names the directory `src` is applied with the root `/home/me/project`
- **THEN** the pane's session starts in `/home/me/project/src` if that directory exists

#### Scenario: Tilde expansion
- **WHEN** a pane's session is spawned with `cwd` `~/code`
- **THEN** the session starts in the `code` directory under the server user's home

#### Scenario: Nonexistent directory
- **WHEN** a pane's session is spawned with a `cwd` of which no part exists
- **THEN** the session starts in the server user's home directory instead of failing

#### Scenario: Deleted worktree
- **WHEN** a pane's session is spawned with the `cwd` `/home/me/trees/fix/src` after `/home/me/trees/fix` was deleted
- **THEN** the session starts in `/home/me/trees`
