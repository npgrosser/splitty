## ADDED Requirements

### Requirement: The task list of the agent
While the task list that Claude Code keeps for the shown session has an open task, the view SHALL say how many of its tasks are done and SHALL list them on request with their state. A list whose tasks are all done SHALL NOT appear. The host SHALL read the list from the files of the CLI, bounded in number and size, and SHALL leave out what it cannot read.

#### Scenario: The last task is done
- **WHEN** the CLI records the last open task of the list as done
- **THEN** the list leaves the view

### Requirement: Senders of messages
A message that another agent sent to the shown session SHALL name its sender and SHALL say whether that is another session or an agent of the same one. The text that the CLI puts around such a message for its model SHALL NOT appear. If the sender is a subagent whose history can be read, the message SHALL lead to it.

#### Scenario: A subagent reports
- **WHEN** a subagent of the shown conversation sends it a message
- **THEN** the message names the subagent, does not call it another session, and leads to its history

### Requirement: Pictures leave the app
The user SHALL be able to save a picture of the conversation, whose file the desktop has or can get, to a place of their choice on the computer the window runs on, and to copy it where the desktop's clipboard takes pictures. The file SHALL be the one the desktop received, not the preview. Leaving the choice of a place SHALL write nothing. A failure SHALL be said.

#### Scenario: A picture from an SSH host
- **WHEN** a user saves a picture that an agent on an SSH host has read
- **THEN** its file is on the user's computer, at the place they chose
