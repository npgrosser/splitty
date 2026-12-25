## ADDED Requirements

### Requirement: A chat outlasts the loss of its host
When the connection to the host of a chat is lost, the chat SHALL keep its page, its drafts with their images, its messages without a record and the conversation that was picked by hand. Once the host has been away for half a second, the chat SHALL say that it is reconnecting. When the terminal is there again with the same shell, the chat SHALL check the conversation as after a rest (see Revalidate a retained conversation on return) and SHALL type nothing before that. An answer that says less than the page, because the host still looks for the conversation or still reads its history, SHALL NOT replace the page. A chat out of sight SHALL do so when it comes into sight or has a message to send. The usage limits on display SHALL stay until the host has new ones, but no window whose reset has passed.

A message whose Enter waits SHALL follow the same rules as in any other wait. Its images SHALL be stored on the host after that check. A message that was being typed into the terminal when the connection was lost SHALL NOT be continued over another one, but wait on. What the input line still shows of it SHALL be removed before it is typed again, and it SHALL NOT be typed again if the history shows it by then. If its Enter had been pressed already, the input line SHALL decide after the check: an empty one means that the message has gone out, one with the message that it has not. If the line shows something else, or the wait ends before that, the message SHALL come back as a draft that needs a deliberate action to be sent, since it can have arrived. While a connected host does not answer (see `mux-protocol`, Silent Connections), no message SHALL begin, and one that has begun SHALL wait for the terminal to show it. When the host is given up, waiting messages SHALL return to the composer with a notice, and Enter SHALL send nothing. A change of a setting that was under way SHALL NOT be repeated.

A question of the agent or its list of sessions that was on display SHALL stay there. What the user enters there SHALL be dropped until the host has confirmed it.

#### Scenario: A message written while the host is away
- **WHEN** the user writes a message and presses Enter while the host is away, and the host is back 10 seconds later with the same conversation
- **THEN** the message goes out once, after the check

#### Scenario: Another conversation after the return
- **WHEN** the terminal shows another conversation after the return
- **THEN** the message stays in the composer with a notice, and nothing is typed

#### Scenario: Lost while a message is typed
- **WHEN** the connection is lost when a message stands in the input line without its Enter, and is back 10 seconds later
- **THEN** the message goes out once, after the check, and nothing of the first attempt stays in the input line

#### Scenario: Lost right after Enter
- **WHEN** the connection is lost before the terminal has shown that it took the Enter of a message, and is back 10 seconds later
- **THEN** the message goes out again only if the input line still shows it

#### Scenario: Nobody can tell
- **WHEN** the connection is lost right after the Enter of a message, and is back after two minutes
- **THEN** the message is in the composer, says that it may have arrived, and Enter alone does not send it

#### Scenario: Written before anybody knows about the loss
- **WHEN** a host has stopped to answer a moment ago, the user sends a message, and the connection is replaced 30 seconds later
- **THEN** the message waits and goes out once after the return, without another action

#### Scenario: A question on display
- **WHEN** the agent asks for an approval, the connection is lost, and the user presses a key
- **THEN** the question stays in sight, and the agent gets no key before the host has confirmed the question

#### Scenario: The new connection has no usage limits yet
- **WHEN** the host is there again and still asks the CLI for the usage limits
- **THEN** the chat shows the ones from before the loss

#### Scenario: The host still reads
- **WHEN** the host is there again and has not read the history yet
- **THEN** the chat shows its last page until it has

### Requirement: The helper of the chats is started again
When the process that reads the conversations of the own machine ends, the client SHALL start it again after 1 second and then after growing delays of up to 10 seconds, and the open chats SHALL go on as after the loss of their host. After five failures in a row the chats SHALL say so and offer to try again. Once the service of the own machine has ended, the client SHALL start no other one. When what reads the conversations of a remote host ends while the host stays connected, its chats SHALL keep their pages and say that the history is unavailable until the next connection. The terminals SHALL NOT be affected.

#### Scenario: The helper ends
- **WHEN** the process that reads the local conversations ends
- **THEN** the open chats keep their pages and are up to date again a few seconds later

#### Scenario: WSL is shut down
- **WHEN** the user shuts down WSL while the app runs on Windows
- **THEN** the app does not start it again, and the chats keep their pages and say that they are offline

#### Scenario: No helper starts
- **WHEN** five helpers in a row have ended at once
- **THEN** the chats say that the history is unavailable, and a click starts another one

## MODIFIED Requirements

### Requirement: Revalidate a retained conversation on return

The desktop MAY retain the last conversation while the chat is out of sight. It SHALL require a fresh resolution before enabling delivery from a retained page. A message that the user sends before that SHALL wait for it. What the desktop knew about the screen of the terminal SHALL NOT count after the return either: until the host has answered and the desktop has read the screen again, from a terminal that has received all its output, the keyboard SHALL belong to the composer and never to the terminal. At any time, a question SHALL get the keyboard only if it is on the screen at that moment, and SHALL lose it with the change of the screen that ends it. A question is on the screen when the agent waits and the screen shows no input line. Keys, composed text and pastes SHALL reach it only if that is so in a terminal with all its output at that moment. Otherwise the composer SHALL get the keyboard and the text, and nothing SHALL be sent. Only a question that was on the screen when the connection to its host was lost SHALL stay on display and keep the keyboard until the host has answered (see A chat outlasts the loss of its host).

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
