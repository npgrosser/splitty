# Spec Delta

## ADDED Requirements

### Requirement: Read the subagents of a conversation

The chat SHALL offer the history of each readable subagent of the conversation on display and a way back to where it was opened. The host SHALL show a chosen subagent only while the conversation that started it, directly or through other subagents, is the one of the terminal. The history of a subagent SHALL accept no message and no setting, and an unsent draft of the conversation SHALL be kept.

#### Scenario: A subagent is opened and left
- **WHEN** a user opens a subagent with an unsent draft in the conversation and goes back
- **THEN** its history is shown without a composer, and afterwards the conversation with the draft

#### Scenario: A subagent of another conversation is chosen
- **WHEN** a panel asks for a subagent whose conversation is not the one of the terminal
- **THEN** the conversation of the terminal stays on display

### Requirement: Say what outlives the terminal

For a session whose CLI or service reports it, the view SHALL say whether the session ends with its terminal or runs in the background service of the agent. Opening a background session in a terminal SHALL NOT change that statement.

#### Scenario: A background session is opened from the session list
- **WHEN** a session was sent to the background and is opened again in a terminal
- **THEN** the view still reports it as a background session

### Requirement: Summaries between steps

The history SHALL contain the texts that Claude Code shows between its steps as summaries, in their place among the messages and marked as summaries. Thinking that the CLI does not mark for display SHALL NOT appear.

#### Scenario: A summary stands between two commands
- **WHEN** a transcript holds a thinking record marked for display and one that is not
- **THEN** the history shows the first as a summary of the agent and nothing of the second

### Requirement: Links in messages

A deliberate click on a link in a message SHALL open HTTP and HTTPS addresses under the rules for links of the same terminal, including addresses that mean the machine of a remote terminal. Any other target SHALL NOT be opened, and the user SHALL learn what happened instead.

#### Scenario: A link names a local file
- **WHEN** a user clicks a link whose target is no web address
- **THEN** nothing is opened and the target is copied with a notice
