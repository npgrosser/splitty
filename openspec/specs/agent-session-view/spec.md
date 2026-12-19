# agent-session-view Specification

## Purpose

Offer a compact view and safe native messaging for an existing local terminal agent.

## Requirements

### Requirement: Preserve terminal identity

Switching views SHALL retain the existing terminal, its live output and its input route. The desktop SHALL restrict native agent operations to local Linux panes (including the selected WSL distribution on Windows) and invalidate the view on binding replacement.

#### Scenario: An agent needs approval
- **WHEN** a bound agent reports a wait
- **THEN** the view shows the available reason and offers the same terminal for interaction without answering the request

### Requirement: Associate by evidence

The server MAY include a positive shellPid in attached. The desktop SHALL require a unique live process ancestry match for automatic association and an explicit choice otherwise. A directory, title or shared service PID SHALL NOT suffice.

#### Scenario: No frontend identity
- **WHEN** a thread has no terminal PID or an older service omits shellPid
- **THEN** no automatic association occurs and the user may select a session explicitly

#### Scenario: Conversation replacement
- **WHEN** a conversation continues at another address
- **THEN** following it automatically requires corroborating process evidence and no pending text is transferred to the new address

### Requirement: Separate observation from control

The view SHALL distinguish native status, transcript evidence, stale and unknown state, present recent messages and available activity, and only send to the explicitly displayed address on a user action with current native delivery support. Receipts SHALL distinguish transport acceptance from observable history and outcome. No state transition SHALL automatically repeat a send.

#### Scenario: Uncertain delivery
- **WHEN** a submission may have reached the backend and the view is reopened
- **THEN** the view can inspect the attempt without submitting the message again

#### Scenario: Missing support
- **WHEN** a session is stale or lacks native input
- **THEN** the view disallows native sends and never simulates terminal input

### Requirement: Discover local agent terminals

The desktop SHALL offer navigation to recognized agent terminals of this
window even when their chat has never been opened. A process name alone
SHALL NOT authorize session association, transcript access or delivery.

#### Scenario: An unlinked CLI is recognized
- **WHEN** a recognized CLI is in the foreground without an established session link
- **THEN** its row can navigate to the original terminal without selecting a native thread

#### Scenario: A terminal is replaced
- **WHEN** an overview row refers to a superseded terminal route
- **THEN** using the old row cannot select the replacement via that route

#### Scenario: An agent starts in a local terminal
- **WHEN** a recognized agent appears in an attached local terminal before the first visit to the overview
- **THEN** the terminal offers the switch directly without requiring a launcher or prior chat visit

### Requirement: One-shot local agent tabs
For local Linux and WSL terminals the desktop SHALL offer installed Claude Code, Codex and Antigravity launchers advertised by the local service. A launch SHALL create one interactive terminal tab and open its session view using the usual binding rules. A permission bypass SHALL require a separate expert gesture and explicit confirmation for each launch.

#### Scenario: An installed agent is selected
- **WHEN** a local terminal's new tab menu starts an advertised agent
- **THEN** the CLI uses that tab's working directory and Chat and Terminal address the same PTY without sending a prompt

#### Scenario: Confirmation is dismissed
- **WHEN** a bypass confirmation closes without approval
- **THEN** no launch occurs and subsequent ordinary launches have no bypass flag

#### Scenario: A window connects to an older service
- **WHEN** the profile response omits launchers
- **THEN** ordinary shell tabs remain available without agent launch choices

### Requirement: Private Windows agent access

The Windows desktop SHALL use the prepared local WSL target for agent access. An incompatible or disconnected adapter SHALL leave terminal control available and SHALL NOT retry a message.

#### Scenario: Losing contact during a send
- **WHEN** the worker connection ends before the desktop sees a send acknowledgement
- **THEN** the terminal remains usable and opening a new view does not resubmit the message
