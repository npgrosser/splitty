## ADDED Requirements

### Requirement: Text of an answer while it is written

While an agent writes, the conversation SHALL contain the text it has so far, where the agent has a documented source for it. The recorded message SHALL take its place: the same text SHALL never be shown twice and SHALL not disappear before it is recorded. If the beginning of the text is not known, the conversation SHALL say so. Without a source, with an older version of the agent and with an older host or desktop, a message SHALL appear when the agent records it. The text SHALL be kept in memory only, and no log SHALL contain it.

#### Scenario: A long answer
- **WHEN** an agent has written the first lines of an answer and goes on
- **THEN** the chat shows these lines before the agent has recorded the message

#### Scenario: The agent records the message
- **WHEN** the history contains what was shown while it was written
- **THEN** the chat shows the recorded message in the same place and nothing of it a second time

#### Scenario: Another conversation on the same machine
- **WHEN** an agent inside an agent, or in another terminal, writes at the same time
- **THEN** its text does not appear in this conversation

#### Scenario: An answer is interrupted
- **WHEN** the user interrupts an answer and sends the next message
- **THEN** the chat shows of the interrupted answer what the history has, as soon as the history has the next message

#### Scenario: The next message begins before the last one is recorded
- **WHEN** an answer in front of a tool is not recorded yet and the agent already writes the answer after it
- **THEN** the chat shows both in their order

#### Scenario: A report arrives late
- **WHEN** the text of an earlier message reaches the host after the next message has begun
- **THEN** the chat goes on to show the next message

#### Scenario: The agent repeats itself
- **WHEN** an answer begins with the same words as an earlier one
- **THEN** each of them is shown once

#### Scenario: A message with several blocks
- **WHEN** the agent records the first block while it goes on with the second
- **THEN** the first block stays as the reader saw it, also if the chat joined after its beginning, and only the second is still shown as text in work

#### Scenario: An older desktop
- **WHEN** a desktop does not announce that it shows text while it is written
- **THEN** the host sends it the same updates as before

### Requirement: Following an answer changes nothing in the agent

Splitty SHALL follow the text of an answer without a change to the settings of the agent, its tools, its instructions or the answer. It SHALL answer no question that the agent asks. A session that is not loaded SHALL not be loaded for it.

#### Scenario: Codex asks for an approval while a chat follows its thread
- **WHEN** the agent wants to run a command that needs an approval
- **THEN** the question stays in the terminal, also after the chat is closed

#### Scenario: The chat is out of sight
- **WHEN** the last chat of a session rests or is closed
- **THEN** the host stops to follow that session through the service of the agent

#### Scenario: The chat returns before the answer is recorded
- **WHEN** a chat rests in the middle of an answer, other sessions write meanwhile, and the chat returns
- **THEN** it shows the text it had until the agent's service sends text or the history has it, and the reader keeps the place where the new text goes on from the old one

#### Scenario: The recipient is missing
- **WHEN** an agent writes and no part of Splitty takes the text
- **THEN** the agent goes on without a delay or a message

## MODIFIED Requirements

### Requirement: Updates carry what is new

To a desktop on another machine that reports what it has of the view, a host SHALL send thumbnails and long outputs of tools only while the desktop does not have them. If the desktop turns out to lack one that was left out, the host SHALL send it without a further change of the conversation. While only the text of an answer grows, an update SHALL carry the new text and no other part of the view. On a new connection, the first update with the history of the conversation SHALL carry the whole text so far and SHALL replace what the desktop showed before. An update that does not continue the text the desktop has SHALL not be shown. With an older host or desktop, every update SHALL be complete.

#### Scenario: An agent works in a conversation with pictures
- **WHEN** a new step appears in the conversation
- **THEN** the update does not carry the thumbnails again, and the view shows all of them

#### Scenario: An answer grows
- **WHEN** an agent adds a line to a long answer
- **THEN** the update carries that line, and a repeated update adds nothing

#### Scenario: The connection is renewed in the middle of an answer
- **WHEN** a desktop connects again to a host whose daemon went on running
- **THEN** the update that brings the history back has the text from its beginning
