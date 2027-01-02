## MODIFIED Requirements

### Requirement: Open Git changes
`splitty diff [--staged | --branch [<branch>] | <commit>] [--split] [--pane <id>] [--screen <id>]` SHALL open the comparison in the current directory with the placement, output and authority of `splitty open`. `--branch` SHALL ask for the changes since the branch began, at the nearest main branch or at the one named (see `viewer-panes`, Comparisons From A Branch). Without an option the command SHALL ask for the unstaged changes. It SHALL report an unsupported server as needing an update and refuse option-like revisions and names.

#### Scenario: Review the index
- **WHEN** a terminal runs `splitty diff --staged --split`
- **THEN** it asks for the staged comparison to its right

#### Scenario: Named base
- **WHEN** a terminal runs `splitty diff HEAD~1`
- **THEN** it asks for the working tree against HEAD~1

#### Scenario: A whole branch
- **WHEN** a terminal runs `splitty diff --branch`, and another one `splitty diff --branch develop`
- **THEN** the first asks for the changes since the nearest main branch and the second for those since `develop`

#### Scenario: A server without branch comparisons
- **WHEN** a terminal runs `splitty diff --branch` and its server does not know them
- **THEN** the command fails and names the update, and no other comparison opens
