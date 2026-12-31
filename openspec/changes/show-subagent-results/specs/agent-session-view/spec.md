## MODIFIED Requirements

### Requirement: Inspect activity of the selected conversation

The conversation view SHALL distinguish native execution evidence, observed operating system descendants, and related subagent sessions. It SHALL expose available model, effort, permission and context observations with their scope. Unsupported observations SHALL remain unavailable. Native controls SHALL leave the user in charge of terminal input.

With `agents.showSubagentResults` enabled (the default), a chat SHALL show available dated outcomes of subagent runs in the selected conversation's recent history. A host MAY supply these in `subagent_results` on a frame. Only an explicit native outcome counts. An outcome SHALL NOT be a message, proof of delivery or permission to send. Opening a readable subagent from it follows the same restrictions as opening one from activity.

#### Scenario: An attached worker launches a background shell
- **WHEN** a verified worker has descendants after a successful background launch
- **THEN** the view can report those processes independently of the completed launch and groups matching observations of a shell task only once

#### Scenario: A new conversation
- **WHEN** Claude has started in the terminal and has not answered yet
- **THEN** the view shows the model and the effort that its start screen names

#### Scenario: A session has nested children
- **WHEN** a parent has active and inactive descendants
- **THEN** the view separates waiting, busy, stale and unknown evidence and excludes unrelated sessions

#### Scenario: Switching threads or losing evidence
- **WHEN** the binding changes, a provider becomes stale or an older adapter omits observations
- **THEN** the view does not attribute previous process or settings observations to a new live session

#### Scenario: Inspecting settings
- **WHEN** only historical settings or last-call token counts are available
- **THEN** the view identifies those as historical and can offer native controls without simulating terminal input or changing permissions

#### Scenario: An agent returns to earlier work
- **WHEN** a background agent finishes between two messages and its provider records the outcome with a duration
- **THEN** the reader can identify the agent and its duration there, once even after a refresh, and open its available history without sending anything

#### Scenario: A second run of the same agent
- **WHEN** a subagent is used again and the provider records a failure or interruption
- **THEN** that outcome is distinct from a successful finish and no missing duration is inferred from the age of the session

#### Scenario: No reliable result
- **WHEN** an agent becomes idle, disappears, sends an ordinary message, or is listed by a host without recorded outcomes
- **THEN** that observation alone adds no result to the chat

#### Scenario: Results are hidden
- **WHEN** the reader turns off `agents.showSubagentResults`
- **THEN** live activity, tool details and messages stay available while the historical outcomes are hidden
