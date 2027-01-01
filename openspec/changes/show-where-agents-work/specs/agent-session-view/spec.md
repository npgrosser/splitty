## ADDED Requirements

### Requirement: The branch of a conversation
The chat SHALL show the Git branch that is checked out in the folder of its conversation, and the name of the folder when that is a repository or worktree without a branch. The machine on which the agent runs SHALL read it, from Git's files and without running Git or a program that the repository configures, and the chat SHALL follow a change within a few seconds. Outside a repository, and with a host that does not report it, the chat SHALL show neither. The name SHALL be plain text without control characters.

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
