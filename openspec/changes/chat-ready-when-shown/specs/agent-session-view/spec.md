## ADDED Requirements

### Requirement: Tell an unread history from an empty one

A frame of the host SHALL tell in `history_read` whether the history of its conversation was read, or that there is none to read. Before that the chat SHALL neither call the conversation empty nor the agent ready. For a host that leaves the field out, a readable conversation without content SHALL count as read after two seconds.

#### Scenario: A long history
- **WHEN** the host knows the conversation of the terminal and still reads its history
- **THEN** the chat says that it loads the conversation, and shows a question of the agent without waiting for the history

#### Scenario: A conversation without messages
- **WHEN** the history was read and holds no message
- **THEN** the chat says that there are none yet

### Requirement: A chat out of sight rests

The host SHALL observe the history of a chat only while the chat is in sight, is being prepared or has something under way, such as a message that is typed or that the history has not recorded yet. With `agents.openInChat` on, the app SHALL prepare the chats of terminals out of sight in advance, those of the shown Screen first, one at a time per host and no more than twelve in a window. A resting chat SHALL keep its drafts. The state of its agent in tabs, drawer and notifications SHALL stay current.

#### Scenario: A tab comes into sight
- **WHEN** a tab whose chat was prepared out of sight comes into sight
- **THEN** the chat is there at once with its last page, and the host brings it up to date

#### Scenario: A message under way
- **WHEN** the user leaves a chat while its message is being typed into the terminal
- **THEN** the message goes out, and the chat rests after the history has recorded it

#### Scenario: The agent ended meanwhile
- **WHEN** the agent of a resting chat ends
- **THEN** the pane shows its terminal when it comes into sight

## MODIFIED Requirements

### Requirement: Preserve terminal identity

Switching views SHALL retain the existing terminal, its live output, its input route and the size of its pane. The desktop SHALL restrict native agent operations to the owning host of the terminal (local Linux or macOS, WSL, or a negotiated SSH source) and invalidate the view on binding replacement.

#### Scenario: An agent needs approval
- **WHEN** a bound agent reports a wait
- **THEN** the view shows the available reason and offers the same terminal for interaction without answering the request

#### Scenario: A Mac has both local and remote terminals
- **WHEN** an agent is recognized in an attached local or supported SSH terminal on a Mac
- **THEN** the desktop can open its conversation on the corresponding source without starting a second terminal or using a local session for a remote pane

#### Scenario: The pane changes its size behind a chat
- **WHEN** a pane becomes narrower while it shows the chat of its terminal
- **THEN** the program in the terminal has the new size before the terminal or a question comes into sight

### Requirement: Revalidate a retained conversation on return

The desktop MAY retain the last conversation while the chat is out of sight. It SHALL require a fresh resolution before enabling delivery from a retained page. A message that the user sends before that SHALL go out after the resolution, and only if the terminal still shows the same conversation. Otherwise it SHALL stay a draft of the conversation it was written in.

#### Scenario: An earlier wake arrives late
- **WHEN** a terminal is reopened repeatedly while the selected thread changes
- **THEN** an acknowledgement for a previous wake cannot authorize sending to the previous thread

#### Scenario: A host lacks resume acknowledgements
- **WHEN** the subscription does not support a resume sequence
- **THEN** the desktop reopens without reusing a cached selection as authorization

#### Scenario: An explicitly chosen thread has no native identity report
- **WHEN** the view switches on the same terminal connection
- **THEN** the choice stays manual and a newer verified thread or explicit clear supersedes it
- **AND** a title match alone cannot create a link

#### Scenario: Enter right after the return
- **WHEN** a chat comes back into sight and the user presses Enter before the host has answered
- **THEN** nothing is typed into the terminal until the host has confirmed the conversation
- **AND** the message goes out then, also if the user has left the chat again

### Requirement: The view follows the start and the end of an agent

With the setting `agents.openInChat`, which SHALL be off by default, the app SHALL open the chat once for each agent in a terminal. An agent that has just started in a visible terminal, and whose arguments, where the host can read them, start its interface, SHALL open it at once. Until the agent has drawn its input line, the chat SHALL say that it is starting, keep what the user types for the first message, and send nothing to the terminal. An agent that has run for longer SHALL NOT be shown as starting. Its chat SHALL take the place of the terminal only when it is complete: the conversation is identified or cannot be, its history was read, and it is known whether the agent waits for a message or asks something. An agent whose age and arguments the host cannot tell SHALL have run for a second before. A user who types, clicks or scrolls in the terminal meanwhile SHALL keep it, and so SHALL a wait of 15 seconds. A chat that the user opens SHALL appear at once. A start screen that asks something SHALL show the terminal. A user who goes back to the terminal SHALL stay there until the agent ends. When the agent of an open chat has ended, the pane SHALL show its terminal again, with or without the setting. The keyboard SHALL move only where it was in that pane already.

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

#### Scenario: The app starts with a running agent
- **WHEN** the setting is on and the app attaches to a terminal in which an agent has run for hours
- **THEN** the pane changes once, from the terminal to the chat with its history

#### Scenario: The terminal is in use before the chat is there
- **WHEN** the user types, clicks or scrolls in the terminal while its chat is being prepared
- **THEN** the terminal stays until the user opens the chat or another agent starts there
