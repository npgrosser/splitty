## ADDED Requirements

### Requirement: A chat outlasts the loss of its host
When the connection to the host of a chat is lost, the chat SHALL keep its page, its drafts with their images, its messages without a record and the conversation that was picked by hand, and SHALL say that it is reconnecting. When the terminal is there again, the chat SHALL check the conversation as after a rest (see Revalidate a retained conversation on return) and SHALL type nothing before that. A message whose Enter waits SHALL follow the same rules as in any other wait. A message that was being typed into the terminal when the connection was lost SHALL come back as a draft that needs a deliberate action to be sent, since it can have arrived. A change of a setting that was under way SHALL NOT be repeated.

#### Scenario: A message written while the host is away
- **WHEN** the user writes a message and presses Enter while the host is away, and the host is back 10 seconds later with the same conversation
- **THEN** the message goes out once, after the check

#### Scenario: Another conversation after the return
- **WHEN** the terminal shows another conversation after the return
- **THEN** the message stays in the composer with a notice, and nothing is typed

#### Scenario: Lost while a message is typed
- **WHEN** the connection is lost while a message is being typed into the terminal
- **THEN** the message is in the composer again and says that it may have arrived

### Requirement: The helper of the chats is started again
When the process or stream that reads the conversations of a host ends while the host stays connected, the client SHALL start it again after 1 second and then after growing delays of up to 10 seconds, and the open chats SHALL go on as after the loss of their host. After five failures in a row the chats SHALL say so and offer to try again. The terminals SHALL NOT be affected.

#### Scenario: The helper ends
- **WHEN** the process that reads the local conversations ends
- **THEN** the open chats keep their pages and are up to date again a few seconds later
