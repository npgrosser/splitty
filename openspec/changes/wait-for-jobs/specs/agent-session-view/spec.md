## MODIFIED Requirements

### Requirement: Associate by evidence

The server MAY include a positive shellPid in attached. The desktop SHALL require a unique live foreground process ancestry match for automatic association. A separate worker requires native evidence tying its current session to that foreground client. A directory, title or shared service PID SHALL NOT suffice. Without proof the user must choose the destination explicitly. New Linux and macOS terminals, those of managed jobs included, SHALL receive a fresh OSC7577_TOKEN at spawn. The token grants no server or delivery permission and advertised commands SHALL NOT be executed.

#### Scenario: No frontend identity
- **WHEN** a thread has no verifiable terminal client or an older service omits shellPid
- **THEN** no automatic association occurs and the user may select a session explicitly

#### Scenario: Conversation replacement
- **WHEN** a conversation continues or resumes at another address
- **THEN** following it automatically requires corroborating process evidence and no pending text is transferred to the new address

#### Scenario: Attached worker
- **WHEN** a local foreground client verifiably attaches to a live background conversation
- **THEN** the overview and chat can identify that conversation and delivery requires fresh evidence of the same attachment

#### Scenario: Terminal client changes
- **WHEN** a client with a manual link exits and another agent takes its place
- **THEN** the old choice cannot override the new foreground client or authorize a send to the old conversation

#### Scenario: Resume in place
- **WHEN** a foreground Codex client supplies a verified OSC 7577 resume notification for another live root thread
- **THEN** Chat and the overview follow the new conversation and a queued request to the old target is rejected

#### Scenario: Codex in a managed job
- **WHEN** a managed job runs Codex, which reports its thread with the token of its terminal
- **THEN** the terminal is linked to that thread as an ordinary one is

#### Scenario: Lost evidence
- **WHEN** a foreground client clears its resume identity or multiple conversations share a directory without unique process evidence
- **THEN** no previous thread or directory match authorizes automatic delivery

#### Scenario: A Mac foreground process changes
- **WHEN** an agent moves out of the foreground, loses verified terminal identity or is replaced by a process that reuses its PID
- **THEN** its previous automatic association cannot authorize a message or settings change
