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

For a session whose CLI or service reports it, the view SHALL mark a session that goes on without its terminal and SHALL say on request why the others end with it. Opening a background session in a terminal SHALL NOT change that statement.

#### Scenario: A background session is opened from the session list
- **WHEN** a session was sent to the background and is opened again in a terminal
- **THEN** the view still reports it as a background session

### Requirement: Summaries between steps

The history SHALL contain the texts that Claude Code shows between its steps as summaries, in their place among the messages and marked as summaries. Thinking that the CLI does not mark for display SHALL NOT appear.

#### Scenario: A summary stands between two commands
- **WHEN** a transcript holds a thinking record marked for display and one that is not
- **THEN** the history shows the first as a summary of the agent and nothing of the second

### Requirement: The view follows the start and the end of an agent

With the setting `agents.openInChat`, which SHALL be off by default, the app SHALL open the chat once for each agent that starts in a visible terminal. An agent whose arguments, where the host can read them, start its interface SHALL open it at once, any other only after it has run for a second. Until the agent has drawn its input line, the chat SHALL say that it is starting, keep what the user types for the first message, and send nothing to the terminal. A start screen that asks something SHALL show the terminal. A user who goes back to the terminal SHALL stay there until the agent ends. When the agent of an open chat has ended, the pane SHALL show its terminal again, with or without the setting. The keyboard SHALL move only where it was in that pane already.

#### Scenario: Leaving the agent
- **WHEN** the user sends `/exit` in the chat and the shell is back in the foreground
- **THEN** the pane shows the terminal and the shell has the keyboard

#### Scenario: Enter before the agent is ready
- **WHEN** the user writes a message and presses Enter while the agent starts
- **THEN** the message goes out once when the input line is there, unless its text has changed or the agent asks something first

#### Scenario: A command that prints and ends
- **WHEN** the setting is on and the user runs `claude --version`
- **THEN** the pane keeps showing the terminal

#### Scenario: Back to the terminal
- **WHEN** the setting is on and the user switches from the chat to the terminal while the agent runs
- **THEN** the chat does not open again by itself until another agent starts there

### Requirement: The integration can be turned off

With `agents.enabled` off, the app SHALL ask no host for agents, close open chats and offer no entry point to them. Running agents and their terminals SHALL NOT be affected. The setting SHALL be on by default.

#### Scenario: Turned off with an open chat
- **WHEN** a chat is open and the user turns the integration off
- **THEN** the pane shows its terminal and the agent goes on

### Requirement: The active goal is in sight

While the CLI reports a goal of the shown session as active, the view SHALL say so next to the composer and show its text on request. A goal that is met, paused or cleared SHALL NOT appear.

#### Scenario: A goal is met
- **WHEN** the CLI records that the goal is met
- **THEN** the goal leaves the view

### Requirement: Waiting messages can be taken back

Where the CLI returns messages that wait to its input line, the view SHALL offer to take them back into the composer with their pictures. It SHALL empty the input line only while the line holds nothing but messages of this view. Anything else SHALL stay in the terminal, in sight of the user.

#### Scenario: One message was taken up meanwhile
- **WHEN** two messages wait, the agent takes up the first and the user takes the messages back
- **THEN** the composer holds the second one only

### Requirement: Links in messages

A deliberate click on a link in a message SHALL open HTTP and HTTPS addresses under the rules for links of the same terminal, including addresses that mean the machine of a remote terminal. Any other target SHALL NOT be opened, and the user SHALL learn what happened instead.

#### Scenario: A link names a local file
- **WHEN** a user clicks a link whose target is no web address
- **THEN** nothing is opened and the target is copied with a notice
