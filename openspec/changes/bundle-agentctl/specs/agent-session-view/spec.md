## MODIFIED Requirements

### Requirement: Inspect native content

Chat SHALL summarize available tool activity, retain paired input and output and indicate truncation. Image previews SHALL use bounded native user attachments, embedded agent results or explicitly selected draft images associated with that conversation.

For recognizable outgoing messages in the displayed conversation's recent tool activity, Chat SHALL identify the destination and let the reader inspect the available message text. This includes direct literal invocations of `agentctl send`, `agentctl ask`, `splitty agentctl send` and `splitty agentctl ask`, Claude Code `SendMessage` calls and Codex messages to existing agents. The view SHALL distinguish an observed request, a failed call, a queued message and evidence of successful submission. Neither a request alone nor a mention in text establishes a send. Inspecting a message SHALL NOT read a referenced file, change the input route or fetch another conversation automatically.

When Codex records a message from another thread in the receiving conversation, Chat SHALL include it in recent and older history as a peer message with its source and body. It SHALL NOT count as a local prompt or confirm delivery of one. Text alone SHALL NOT establish peer authorship.

#### Scenario: Tool result arrives
- **WHEN** a native result matches a call
- **THEN** the user can inspect both available details without exposing reasoning

#### Scenario: A message mentions an image
- **WHEN** text contains a URL, a path or a placeholder without a supported attachment
- **THEN** displaying it does not fetch or open the referenced resource

#### Scenario: An agent sends a message during a series of steps
- **WHEN** an agent records a message to another session and the corresponding result confirms the submission
- **THEN** the reader can identify the send and its recipient without searching the other steps and can inspect the recorded text

#### Scenario: An agent requests a send without confirmation
- **WHEN** the history contains only a request, a queue receipt or a failure
- **THEN** the view shows the available evidence and does not report delivery

#### Scenario: A command is only an example
- **WHEN** a message, tool output or unrelated command mentions a send
- **THEN** that mention does not count as an outgoing message

#### Scenario: A message goes to a subagent
- **WHEN** the recipient identifies a readable subagent of the displayed conversation
- **THEN** the reader can open its history on request under the same rules as for an incoming subagent message
- **AND** a name or an address of another session cannot redirect the terminal

#### Scenario: Another Codex thread sends a message
- **WHEN** a native incoming message has the same body as a pending prompt
- **THEN** the reader can identify its source and read the message while the pending prompt still awaits its own record

#### Scenario: A tool prints a copy of the message
- **WHEN** an ordinary tool result or user message includes an example of a native message
- **THEN** it creates no peer message

#### Scenario: A bundled command in shell activity
- **WHEN** a shell tool records a literal `splitty agentctl send` or `splitty agentctl ask`
- **THEN** the same recipient, message and evidence rules apply as for the standalone command
