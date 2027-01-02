## MODIFIED Requirements

### Requirement: The branch of a conversation
The chat SHALL show the Git branch that is checked out in the folder of its conversation, and the name of the folder when that is a repository or worktree without a branch. The machine on which the agent runs SHALL read it, from Git's files and without running Git or a program that the repository configures, and the chat SHALL follow a change within a few seconds. Outside a repository, and with a host that does not report it, the chat SHALL show neither. The name SHALL be plain text without control characters and without invisible or bidirectional formatting characters.

Where the service of the agent's machine announces `branch-changes-v1`, the chat SHALL show beside the branch how much has changed on it, with the numbers of a comparison from the branch. It SHALL ask for them when the chat comes on display, when the branch or the folder changes and when a turn ends, and in between only to repeat a question for which the service was busy. It SHALL NOT ask while it does not show a branch. Any other failure SHALL leave the branch without numbers.

#### Scenario: An agent in a worktree
- **WHEN** the conversation's folder is a linked worktree of the branch `fix/export`, or a folder inside it
- **THEN** the chat shows `fix/export`

#### Scenario: A detached worktree
- **WHEN** the conversation's folder is a worktree at a commit, without a branch
- **THEN** the chat shows the name of that folder

#### Scenario: Another branch is checked out
- **WHEN** the agent switches the branch in its folder
- **THEN** the chat shows the new one while it stays open

#### Scenario: No repository
- **WHEN** no folder above the conversation's folder is a repository, or the files of the nearest one cannot be read
- **THEN** the chat shows no branch, also not that of a repository around it, and works as before

#### Scenario: The agent has committed its work
- **WHEN** an agent commits its changes to four files and its turn ends
- **THEN** the chat shows at the branch the lines that were added and removed in them

#### Scenario: A service without branch comparisons
- **WHEN** the service of the agent's machine lacks `branch-changes-v1`
- **THEN** the chat shows the branch without numbers and asks nothing

### Requirement: From the branch to its folder
Where the chat shows the branch or the folder of its conversation, it SHALL offer to open a terminal in that folder, beside the agent or in a new tab, to review the changes of the branch there and to copy its path. All of them SHALL use the folder of the conversation on display, also when the terminal of the agent counts as being in another one, and SHALL act on the machine of the agent. A path with control characters SHALL NOT be offered. Beside an agent in a floating group only the new tab SHALL be offered.

When another conversation comes on display while the actions are offered, the one chosen SHALL use the folder of that conversation. A chat that has come back and does not know yet which conversation there is SHALL NOT use the folder of the earlier one.

A command SHALL open a terminal in the same folder, beside the agent or, in a floating group, in a new tab. While no chat is open in the pane, or the chat does not know the folder, the command SHALL use the working directory of the terminal.

#### Scenario: The terminal counts as being elsewhere
- **WHEN** the conversation works in `/w/app/.worktrees/fix`, its terminal counts as being in `/w/app`, and the user opens a terminal from the branch
- **THEN** the new terminal starts in `/w/app/.worktrees/fix`

#### Scenario: Reviewing the branch of an agent
- **WHEN** an agent has committed its work in `/w/app/.worktrees/fix`, and the user chooses the review at the branch
- **THEN** the comparison from the branch opens for `/w/app/.worktrees/fix`, the same one that Review Changes opens for a terminal there

#### Scenario: The conversation changes under the open menu
- **WHEN** the menu is open and a conversation in `/w/app/.worktrees/next` comes on display before the user chooses
- **THEN** the action uses `/w/app/.worktrees/next`

#### Scenario: The chat is closed
- **WHEN** the terminal of an agent is on display instead of its chat and the command runs
- **THEN** the new terminal starts in the working directory of that terminal

#### Scenario: A floating group
- **WHEN** the command runs for an agent in a floating group
- **THEN** the terminal opens as a tab of that group
