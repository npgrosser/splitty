# agent-session-view Specification

## Purpose

Offer a compact view and safe native messaging for an existing local terminal agent.

## Requirements

### Requirement: Preserve terminal identity

Switching views SHALL retain the existing terminal, its live output and its input route. The desktop SHALL restrict native agent operations to the owning host of the terminal (local Linux or macOS, WSL, or a negotiated SSH source) and invalidate the view on binding replacement.

#### Scenario: An agent needs approval
- **WHEN** a bound agent reports a wait
- **THEN** the view shows the available reason and offers the same terminal for interaction without answering the request

#### Scenario: A Mac has both local and remote terminals
- **WHEN** an agent is recognized in an attached local or supported SSH terminal on a Mac
- **THEN** the desktop can open its conversation on the corresponding source without starting a second terminal or using a local session for a remote pane

### Requirement: Associate by evidence

The server MAY include a positive shellPid in attached. The desktop SHALL require a unique live foreground process ancestry match for automatic association. A separate worker requires native evidence tying its current session to that foreground client. A directory, title or shared service PID SHALL NOT suffice. Without proof the user must choose the destination explicitly. Ordinary new Linux and macOS terminals SHALL receive a fresh OSC7577_TOKEN at spawn. The token grants no server or delivery permission and advertised commands SHALL NOT be executed.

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

#### Scenario: Lost evidence
- **WHEN** a foreground client clears its resume identity or multiple conversations share a directory without unique process evidence
- **THEN** no previous thread or directory match authorizes automatic delivery

#### Scenario: A Mac foreground process changes
- **WHEN** an agent moves out of the foreground, loses verified terminal identity or is replaced by a process that reuses its PID
- **THEN** its previous automatic association cannot authorize a message or settings change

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
For local Linux, macOS and WSL terminals the desktop SHALL offer installed Claude Code, Codex and Antigravity launchers advertised by the local service. A launch SHALL create one interactive terminal tab and open its session view using the usual binding rules. A permission bypass SHALL require a separate expert gesture and explicit confirmation for each launch.

#### Scenario: An installed agent is selected
- **WHEN** a local terminal's new tab menu starts an advertised agent
- **THEN** the CLI uses that tab's working directory and Chat and Terminal address the same PTY without sending a prompt

#### Scenario: Confirmation is dismissed
- **WHEN** a bypass confirmation closes without approval
- **THEN** no launch occurs and subsequent ordinary launches have no bypass flag

#### Scenario: A window connects to an older service
- **WHEN** the profile response omits launchers
- **THEN** ordinary shell tabs remain available without agent launch choices

#### Scenario: A Mac starts with a minimal application environment
- **WHEN** the local service finds an installed agent in a supported absolute application or user bin directory
- **THEN** the desktop can open that executable in its own local terminal without running a user startup script for discovery

### Requirement: Private Windows agent access

The Windows desktop SHALL use the prepared local WSL target for agent access. An incompatible or disconnected adapter SHALL leave terminal control available and SHALL NOT retry a message.

#### Scenario: Losing contact during a send
- **WHEN** the worker connection ends before the desktop sees a send acknowledgement
- **THEN** the terminal remains usable and opening a new view does not resubmit the message

### Requirement: Discover local agents without a login shell

The local observer SHALL resolve installed Claude Code and Codex programs using the service launcher search when no explicit adapter override is configured. It SHALL distinguish a missing adapter from a conversation that has no transcript yet.

#### Scenario: The observer has a minimal PATH
- **WHEN** a CLI is installed in the user-local bin directory and a terminal runs that CLI
- **THEN** the observer can discover its native sessions under the same local account

#### Scenario: Fresh session
- **WHEN** a native session has a verified owner but no readable transcript
- **THEN** the session view retains the association, offers supported input or a terminal action and continues observing for history

#### Scenario: An unbound terminal needs a choice
- **WHEN** a recognized CLI has no verified session identity
- **THEN** the desktop indicates the relevant provider and keeps terminal access available without selecting an unrelated conversation

#### Scenario: An agent is suspended behind another job
- **WHEN** a terminal has a different foreground process group from a native agent below its shell
- **THEN** the background agent cannot supply an automatic session link or authorize a send through a former automatic link

### Requirement: Suggest without granting control

A local chat MAY preview a single plausible live conversation using both foreground program and exact directory evidence. A suggestion SHALL confer no link or send permission. Ambiguous matches SHALL require selection.

#### Scenario: An unverified thread is suggested
- **WHEN** a local foreground CLI lacks a frontend identity and has exactly one plausible session
- **THEN** chat may display the suggested conversation and requires explicit destination confirmation before delivery

### Requirement: Display pending submissions

The view SHALL show a local submission immediately, distinguish it from delivery evidence and preserve a subsequent draft. Reconciliation SHALL use identity within a session.

#### Scenario: History is delayed
- **WHEN** an accepted message appears later in native history
- **THEN** the pending copy disappears without merging other messages with identical text

### Requirement: Inspect native content

Chat SHALL summarize available tool activity, retain paired input and output and indicate truncation. Image previews SHALL use bounded native user attachments, embedded agent results or explicitly selected draft images associated with that conversation.

#### Scenario: Tool result arrives
- **WHEN** a native result matches a call
- **THEN** the user can inspect both available details without exposing reasoning

#### Scenario: A message mentions an image
- **WHEN** text contains a URL, a path or a placeholder without a supported attachment
- **THEN** displaying it does not fetch or open the referenced resource

### Requirement: Independent discovery

The desktop SHALL surface a complete initial snapshot from one provider while unrelated providers are still loading.

#### Scenario: An unrelated provider times out
- **WHEN** a terminal agent is ready and another provider stalls
- **THEN** the ready agent can appear in the overview and chat before the other provider times out

### Requirement: Host-specific agent operations

A remote screen SHALL use agent.control and agent.event only through a negotiated agent-bridge-v1 SSH connection for that source. Only attached terminals on that connection MAY participate. No request SHALL fall back to another source or replay after disconnect.

#### Scenario: A supported remote screen
- **WHEN** an attached screen supports agent operations
- **THEN** discovery, supported launches and chat use that host even if identical process IDs are present locally

#### Scenario: Remote source unavailable
- **WHEN** a peer lacks support or its route disappears
- **THEN** the desktop cannot send to that host through an obsolete or local route and the ordinary terminal remains independent

### Requirement: Chat input activation

Entering Chat SHALL direct typing to the active composer once ready unless focus moved elsewhere in the meantime.

#### Scenario: Delayed conversation
- **WHEN** association completes after entering Chat
- **THEN** the active composer can receive typing without an additional click and an inactive pane cannot steal focus

### Requirement: Addressed image drafts

A writable conversation SHALL support staging, inspecting and removing supported raster images without transfer until explicit submission. Submission SHALL store the images on the selected source and deliver their paths through the existing agent transport, including when there is no accompanying text. A rejected transfer or changed destination SHALL prevent the message. An uncertain submission SHALL NOT be repeated automatically.

#### Scenario: An image is sent without a caption
- **WHEN** a user submits a staged image to a writable conversation and the same connection confirms storage
- **THEN** the agent receives a single message identifying the stored image and the user can see its preview

#### Scenario: The target changes during transfer
- **WHEN** the connection, terminal, draft or conversation changes before storage completes
- **THEN** no message is sent to a different target and no bytes are written to the terminal

#### Scenario: Unsupported or removed media
- **WHEN** a user removes an image or picks unsupported or oversized media
- **THEN** the discarded media is not transferred

### Requirement: Bounded agent image results

The conversation MAY also display bounded raster data supplied explicitly as native assistant or tool output. Content in transcript text SHALL NOT cause a file read or network request.

#### Scenario: Generated image data
- **WHEN** a supported output contains valid embedded image data
- **THEN** a preview can be inspected with the corresponding result

#### Scenario: Missing or unsafe output
- **WHEN** the result provides only a path, link, opaque file identity or invalid payload
- **THEN** no resource is fetched and the rest of the conversation remains available

### Requirement: Inspect activity of the selected conversation

The conversation view SHALL distinguish native execution evidence, observed operating system descendants, and related subagent sessions. It SHALL expose available model, effort, permission and context observations with their scope. Unsupported observations SHALL remain unavailable. Native controls SHALL leave the user in charge of terminal input.

#### Scenario: An attached worker launches a background shell
- **WHEN** a verified worker has descendants after a successful background launch
- **THEN** the view can report those processes independently of the completed launch and groups matching observations of a shell task only once

#### Scenario: A session has nested children
- **WHEN** a parent has active and inactive descendants
- **THEN** the view separates waiting, busy, stale and unknown evidence and excludes unrelated sessions

#### Scenario: Switching threads or losing evidence
- **WHEN** the binding changes, a provider becomes stale or an older adapter omits observations
- **THEN** the view does not attribute previous process or settings observations to a new live session

#### Scenario: Inspecting settings
- **WHEN** only historical settings or last-call token counts are available
- **THEN** the view identifies those as historical and can offer native controls without simulating terminal input or changing permissions

### Requirement: Distinguish turn activity from availability

The conversation SHALL distinguish a busy turn, a confirmed background wait, a terminal interaction and an idle agent. It SHALL show delivery availability independently and only identify goals as active with current positive evidence for the selected session.

#### Scenario: An agent returns while its children run
- **WHEN** the selected agent is idle and a child is busy
- **THEN** the child remains visible without marking the parent busy

#### Scenario: A busy turn waits for background work
- **WHEN** an active wait is observed on a busy turn
- **THEN** the conversation distinguishes the wait from foreground work without changing delivery authority

#### Scenario: A goal expires or the selection changes
- **WHEN** evidence for the selected goal expires or loses its binding
- **THEN** the previous goal is no longer presented as active

### Requirement: Assist native commands safely

The conversation SHALL offer agent-specific completion without executing commands on selection. Skill discovery SHALL be bounded to available metadata on the session host. Control handoff SHALL require an explicit action and a matching terminal.

#### Scenario: Complete a native action
- **WHEN** a completion is chosen
- **THEN** the draft can be edited before a deliberate handoff and completion alone never submits text or changes settings

#### Scenario: A different agent takes the pane
- **WHEN** the original binding changes or an older host omits metadata
- **THEN** old skill suggestions and actions cannot be used for the replacement

### Requirement: Read conversation content without side effects

The conversation SHALL allow copying a selected passage and reading structured responses without opening embedded resources.

#### Scenario: Read a formatted response
- **WHEN** a response contains a table or markup with external resources
- **THEN** its content remains readable and selectable with no automatic resource requests

### Requirement: Revalidate a retained conversation on return

The desktop MAY retain the last conversation while the terminal is visible. It SHALL require a fresh resolution before enabling delivery from a retained page.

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

### Requirement: Keep prompt content and native image identity together

The desktop SHALL disclose a shortened message at its visible boundary, preserve full message copy and distinguish a native image companion from a user prompt without opening source paths.

#### Scenario: The agent logs image source metadata
- **WHEN** a Claude prompt with numbered images has a separate marked image-only companion
- **THEN** the conversation counts the prompt once and associates available numbered previews with it
- **AND** ordinary text that quotes such a path remains readable

### Requirement: Apply settings only to an explicit live target

A capable host MAY advertise available model and reasoning pairs for the selected Codex thread. A change SHALL require an explicit action, a current live target and an available pair. A lost acknowledgement SHALL never cause automatic replay.

#### Scenario: Apply a supported choice
- **WHEN** the user applies a selected pair to the displayed thread
- **THEN** the host revalidates the target and pair before requesting a thread-scoped change for subsequent turns

#### Scenario: Unsupported or unconfirmed destination
- **WHEN** model capability is absent, only a suggested destination is available or the target has changed
- **THEN** the desktop cannot apply a setting to that target and no command is injected into the terminal
