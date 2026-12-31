## MODIFIED Requirements

### Requirement: Distinguish turn activity from availability

The conversation SHALL distinguish a busy turn, a confirmed background wait, a terminal interaction and an idle agent. It SHALL show delivery availability independently and only identify goals as active with current positive evidence for the selected session.

With `agents.showChatEvents` enabled (the default), a conversation SHALL place available, dated native background command results, unsuccessful turns, explicit tool decisions, context compactions and review transitions among its recent messages. The private frame MAY include these records in `chat_events`. A historical record SHALL grant no authority, create no prompt and convey no current state. The desktop SHALL keep these records independent of subagent result visibility.

#### Scenario: An agent returns while its children run
- **WHEN** the selected agent is idle and a child is busy
- **THEN** the child remains visible without marking the parent busy

#### Scenario: A busy turn waits for background work
- **WHEN** an active wait is observed on a busy turn
- **THEN** the conversation distinguishes the wait from foreground work without changing delivery authority

#### Scenario: A goal expires or the selection changes
- **WHEN** evidence for the selected goal expires or loses its binding
- **THEN** the previous goal is no longer presented as active

#### Scenario: An operation ends during another exchange
- **WHEN** a background command returns while newer messages are already visible
- **THEN** its dated outcome stays in the corresponding gap on refresh without including command text, paths or output

#### Scenario: A decision accompanies a tool result
- **WHEN** the provider records a personal approval or refusal with the result
- **THEN** the reader can distinguish the recorded decision from an automatic rule without inferring the time a prompt opened

#### Scenario: A change of course
- **WHEN** a turn ends unsuccessfully, context is compacted or review mode changes and the provider records a timestamp
- **THEN** that event can explain the next message without converting a single failed step into a failed turn

#### Scenario: Only the current state is known
- **WHEN** a process disappears, a task changes status in a snapshot, an older host reports no history events or a timestamp is unavailable
- **THEN** the conversation adds no inferred event
