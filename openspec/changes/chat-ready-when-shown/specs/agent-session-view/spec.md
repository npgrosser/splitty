## ADDED Requirements

### Requirement: Tell an unread history from an empty one

A frame of the host SHALL tell in `history_read` whether the history of its conversation was read, or that there is none to read. Before that the chat SHALL neither call the conversation empty nor the agent ready. For a host that leaves the field out, a readable conversation without content SHALL count as read two seconds after it has shown up. A history that could not be read SHALL NOT look empty: every frame that counts it as read SHALL carry its `problem`.

#### Scenario: A long history
- **WHEN** the host knows the conversation of the terminal and still reads its history
- **THEN** the chat says that it loads the conversation, and shows a question of the agent without waiting for the history

#### Scenario: A conversation without messages
- **WHEN** the history was read and holds no message
- **THEN** the chat says that there are none yet

#### Scenario: A history that cannot be read
- **WHEN** reading the history has failed, and the chat goes out of sight and returns
- **THEN** the chat says what is wrong, also before the next attempt has ended, and not that there are no messages

### Requirement: A chat out of sight rests

The host SHALL observe the history of a chat only while the chat is in sight, is being prepared or has something under way, such as a message that is typed or that the history has not recorded yet. A message that the terminal has received SHALL stay in the chat until its history shows it, and SHALL keep the chat awake for no more than a minute. From then on the chat SHALL say that the history has not confirmed the message, unless the agent still works. A chat MAY drop the oldest of these messages when more than 32 have no record. With `agents.openInChat` on, the app SHALL prepare the chats of terminals out of sight in advance, those of the shown Screen first, one at a time per host and no more than twelve in a window. A resting chat SHALL keep its drafts. The state of its agent in tabs, drawer and notifications SHALL stay current. A resting chat SHALL give way to its terminal only when its host knows that the agent has ended.

#### Scenario: A tab comes into sight
- **WHEN** a tab whose chat was prepared out of sight comes into sight
- **THEN** the chat is there at once with its last page, and the host brings it up to date

#### Scenario: A message under way
- **WHEN** the user leaves a chat while its message is being typed into the terminal
- **THEN** the message goes out, and the chat rests after the history has recorded it

#### Scenario: A message that nothing can confirm
- **WHEN** the terminal has received a message in a conversation that the host cannot identify, and the user leaves the chat
- **THEN** the chat rests after a minute at the latest, and shows on its return that the message was sent but not confirmed

#### Scenario: The agent ended meanwhile
- **WHEN** the agent of a resting chat ends
- **THEN** the pane shows its terminal when it comes into sight

### Requirement: Send a message only to what its user saw

When the user sends a message, its text and images SHALL leave the composer at once, and nothing that is written or restored later SHALL join them. The message waits while its agent starts, while a returning chat is checked, while the host reads the history of a conversation that has just shown up, while its images are being stored, and behind an earlier message. It SHALL go out only to the conversation that was on display when the user sent it, or to the new conversation of the same process, after the host has answered since the start of the agent or the return of the chat. This SHALL be true at the moment in which its text begins to go into the terminal, and that terminal SHALL have all its output then.

A frame SHALL tell that process in `process`, and in `age` how old the conversation is: `blank` when the host is sure that its history holds no record, `own` when it holds records and none is older than the process. A history that the host cannot reach SHALL leave `age` out, and so SHALL a session of which the host cannot read whether it was another one before. A new conversation that gets a name SHALL be the same one only when the process is the same and its history is `blank`. The first name that shows up in this process, when the message is sent or while it waits, SHALL be its only one. A second one SHALL count as another conversation, however new that is. While an agent starts, names do not count yet: nobody has said anything, and the message begins the new conversation that the agent shows then.

Any other change, a fact that the host leaves out, a question of the agent, a switch to the terminal and a minute of waiting, not counting the storage of images, SHALL stop the message for good, also when it is over a moment later. While a returning chat is still checked, another process and another conversation with a name SHALL do so as well. Anything else that comes and goes during that check MAY remain without effect, since the message goes out only to the conversation that its user saw. Nothing SHALL be sent then, and the text and the images SHALL return to the composer, in front of newer words, with a notice that they were not sent. A switch to another tab or Screen SHALL NOT stop a message. Where the host cannot tell the conversation at all, a message SHALL go out only if the chat had said so before the user sent it.

Drafts of two conversations with a name SHALL NOT mix. While another conversation than its own is on display, a message SHALL return to the composer only if that is empty. Otherwise it SHALL return to the draft of its own conversation, and the notice SHALL say so. What was written for a new conversation before its history was read SHALL join the draft on display instead and stay with it, since there may be nothing to go back to.

Text that nobody has sent SHALL go along with a new conversation that gets its name in the same process and has no record older than that process. When an earlier conversation shows up instead, the text SHALL stay in the composer with a notice that this is another conversation.

#### Scenario: A new conversation gets its name
- **WHEN** the user sends the first message while the agent starts, and the agent names its conversation before the message is out
- **THEN** the message goes out to this conversation

#### Scenario: An existing conversation is identified late
- **WHEN** the user sends a message in a chat that shows a new conversation, and the host then finds an earlier one in the terminal
- **THEN** nothing is typed into the terminal, and the text is in the composer again with a notice

#### Scenario: The host leaves a fact out
- **WHEN** a host without `process` or `age` names a new conversation while a message waits
- **THEN** the message is not sent, and its text is in the composer again with a notice

#### Scenario: A history out of reach
- **WHEN** a new conversation gets its name while a message waits, and the host cannot search the folder in which an earlier history of it could be
- **THEN** the chat says that the history is unavailable, and the message returns to the composer with a notice

#### Scenario: A second name
- **WHEN** a new conversation has got its name while a message waits, and another new one takes its place in the same process
- **THEN** the message is not sent, and its text is in the composer again with a notice

#### Scenario: A past that nobody can read
- **WHEN** a session without messages has a record that would tell whether it was moved, and the host cannot read that record
- **THEN** the chat says that the history is unavailable, and no waiting message follows to this session

#### Scenario: Something else for a moment
- **WHEN** another conversation, a question or the terminal is on display for a moment while a message waits
- **THEN** the message is not sent, although the chat shows its conversation again

#### Scenario: Words that follow
- **WHEN** the user goes on writing, or a draft of the conversation returns, while a message waits
- **THEN** the message goes out as it was sent, and the other words are in the composer

#### Scenario: Another draft on display
- **WHEN** a message cannot be sent because another conversation is on display, and the composer holds a draft with an image for that one
- **THEN** this draft stays as it is, and the message is in front of the draft of its own conversation, as the notice says

#### Scenario: Nobody answers for a minute
- **WHEN** a message has waited for a minute, or the machine has slept meanwhile
- **THEN** it does not go out any more, and its text is in the composer again with a notice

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

The desktop MAY retain the last conversation while the chat is out of sight. It SHALL require a fresh resolution before enabling delivery from a retained page. A message that the user sends before that SHALL wait for it. What the desktop knew about the screen of the terminal SHALL NOT count after the return either: until the host has answered and the desktop has read the screen again, from a terminal that has received all its output, the keyboard SHALL belong to the composer and never to the terminal. At any time, a question SHALL get the keyboard only if it is on the screen at that moment, and SHALL lose it with the change of the screen that ends it. A question is on the screen when the agent waits and the screen shows no input line. Keys, composed text and pastes SHALL reach it only if that is so in a terminal with all its output at that moment. Otherwise the composer SHALL get the keyboard and the text, and nothing SHALL be sent.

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

#### Scenario: A question that is gone on the return
- **WHEN** the agent asked something when the chat went out of sight, the question is answered when the chat returns, and the user types at once
- **THEN** the words stand in the composer, and the terminal receives no key

#### Scenario: A question ends while the user types
- **WHEN** a question has the keyboard and ends without the user, and the next key follows at once
- **THEN** the key goes into the composer

#### Scenario: Output is missing while a question has the keyboard
- **WHEN** the terminal of a question lacks output, and the user types, pastes or presses Enter
- **THEN** the terminal receives nothing, the text is in the composer, and no message is sent

### Requirement: The view follows the start and the end of an agent

With the setting `agents.openInChat`, which SHALL be off by default, the app SHALL open the chat once for each agent in a terminal. An agent that has just started in a visible terminal, and whose arguments, where the host can read them, start its interface, SHALL open it at once. Until the agent has drawn its input line, the chat SHALL say that it is starting, keep what the user types for the first message, and send nothing to the terminal. An agent that has run for longer SHALL NOT be shown as starting. Its chat SHALL take the place of the terminal only when it is complete: the conversation is identified or cannot be, its history was read, and it is known whether the agent waits for a message or asks something. An agent whose age and arguments the host cannot tell SHALL have run for a second before. A user who has typed, clicked or scrolled in the terminal since it was attached SHALL keep it, and so SHALL a wait of 15 seconds. What was typed before an agent has just started SHALL NOT count, because it started the agent. Turning the setting off SHALL end every preparation. A chat that the user opens SHALL appear at once. A start screen that asks something SHALL show the terminal. A user who goes back to the terminal SHALL stay there until the agent ends. When the agent of an open chat has ended, the pane SHALL show its terminal again, with or without the setting. The keyboard SHALL move only where it was in that pane already.

#### Scenario: Leaving the agent
- **WHEN** the user sends `/exit` in the chat and the shell is back in the foreground
- **THEN** the pane shows the terminal and the shell has the keyboard

#### Scenario: Enter before the agent is ready
- **WHEN** the user writes a message and presses Enter while the agent starts
- **THEN** the message goes out once when the input line is there and the host knows the conversation, unless the agent asks something first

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
- **WHEN** the user types, clicks or scrolls in the terminal before its host has found the agent, or while the chat is being prepared
- **THEN** the terminal stays until the user opens the chat or another agent starts there
