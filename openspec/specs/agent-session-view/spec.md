# agent-session-view Specification

## Purpose

Offer a compact view and safe native messaging for an existing local terminal agent.

## Requirements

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

### Requirement: Agent inbox in each window

For the recognized terminals attached to a window, the desktop SHALL distinguish outstanding requests and unseen outcomes from ordinary activity. A live program report takes precedence. Without one, the window MAY infer a new outcome from the same live conversation changing from working to ready or failed. Initial readiness alone SHALL NOT count. Seeing the pane follows the window's existing rules for program marks. Looking at the overview SHALL NOT acknowledge an outcome or answer a request.

#### Scenario: An agent needs input
- **WHEN** a terminal reports a block while its conversation still says it is working
- **THEN** the request takes priority and stays outstanding after a visit until the block ends

#### Scenario: A turn finishes out of sight
- **WHEN** an agent reports completion or failure, or a working conversation becomes ready without a program report, in a hidden tab
- **THEN** the outcome stays new through a visit to the overview and clears when the pane is seen

#### Scenario: Idle conversation replaces a working one
- **WHEN** the conversation or foreground process changes while the last known conversation was working
- **THEN** the idle state of the replacement alone produces no new outcome

#### Scenario: Navigate without replying
- **WHEN** the user chooses a request or result with the keyboard
- **THEN** the desktop navigates only to the same current agent terminal and sends no input

### Requirement: One-shot local agent tabs
For local Linux, macOS and WSL terminals the desktop SHALL offer installed Claude Code, Codex and Antigravity launchers advertised by the local service. A launch SHALL create one interactive terminal tab and open its session view using the usual binding rules. A permission bypass SHALL require a separate expert gesture and explicit confirmation for each launch.

#### Scenario: An installed agent is selected
- **WHEN** a local terminal's new tab menu starts an advertised agent
- **THEN** the CLI starts where a new tab of that terminal does (see `workspace-model`, Split Session Inheritance) and Chat and Terminal address the same PTY without sending a prompt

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

A writable conversation SHALL support staging, inspecting and removing supported raster images without transfer until explicit submission. Submission SHALL store the images on the selected source and deliver their paths through the existing agent transport, including when there is no accompanying text. A rejected transfer or changed destination SHALL prevent the message. An uncertain submission SHALL NOT be repeated automatically. Deleting the mark of an image from the text SHALL remove the image from the message, and undoing that or pasting the mark back SHALL return it.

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

### Requirement: Distinguish turn activity from availability

The conversation SHALL distinguish a busy turn, a confirmed background wait, a terminal interaction and an idle agent. It SHALL show delivery availability independently and only identify goals as active with current positive evidence for the selected session.

With `agents.showChatEvents` enabled (the default), a conversation SHALL place available, dated native background command results, unsuccessful turns, context compactions and review transitions among its recent messages. The private frame MAY include these records and individual tool decisions in `chat_events`. The desktop SHALL omit individual tool decisions from the timeline. A historical record SHALL grant no authority, create no prompt and convey no current state. The desktop SHALL keep these records independent of subagent result visibility.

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
- **WHEN** the host reports an approval, refusal or declined command alongside a tool call
- **THEN** the tool stays in its group with its usual details and the decision adds no separate event

#### Scenario: A change of course
- **WHEN** a turn ends unsuccessfully, context is compacted or review mode changes and the provider records a timestamp
- **THEN** that event can explain the next message without converting a single failed step into a failed turn

#### Scenario: Only the current state is known
- **WHEN** a process disappears, a task changes status in a snapshot, an older host reports no history events or a timestamp is unavailable
- **THEN** the conversation adds no inferred event

### Requirement: Assist native commands safely

The conversation SHALL offer agent-specific completion without executing commands on selection. Skill discovery SHALL be bounded to available metadata on the session host. Control handoff SHALL require an explicit action and a matching terminal.

#### Scenario: Complete a native action
- **WHEN** a completion is chosen
- **THEN** the draft can be edited before a deliberate handoff and completion alone never submits text or changes settings

#### Scenario: A different agent takes the pane
- **WHEN** the original binding changes or an older host omits metadata
- **THEN** old skill suggestions and actions cannot be used for the replacement

### Requirement: Read conversation content without side effects

The conversation SHALL allow copying a selected passage and reading structured responses without opening embedded resources. The chat SHALL display, copy and search the answers in recognized Codex question replies without transport metadata. Unrecognized text SHALL remain intact. Delivery checks SHALL use the original record.

#### Scenario: Read a formatted response
- **WHEN** a response contains a table or markup with external resources
- **THEN** its content remains readable and selectable with no automatic resource requests

#### Scenario: A recorded reply contains several answers
- **WHEN** a Codex reply identifies several questions and their answers
- **THEN** each answer stays with its question and the internal identifiers are absent from the readable text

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

### Requirement: Read the subagents of a conversation

The chat SHALL offer the history of each readable subagent of the conversation on display and a way back to where it was opened. The host SHALL show a chosen subagent only while the conversation that started it, directly or through other subagents, is the one of the terminal. The history of a subagent SHALL accept no message and no setting, and an unsent draft of the conversation SHALL be kept.

#### Scenario: A subagent is opened and left
- **WHEN** a user opens a subagent with an unsent draft in the conversation and goes back
- **THEN** its history is shown without a composer, and afterwards the conversation with the draft

#### Scenario: A subagent of another conversation is chosen
- **WHEN** a panel asks for a subagent whose conversation is not the one of the terminal
- **THEN** the conversation of the terminal stays on display

### Requirement: Say what outlives the terminal

For a session whose CLI or service reports it, the view SHALL mark a session that goes on without its terminal and SHALL say on request why the others end with it. Opening a background session in a terminal SHALL NOT change that statement.

#### Scenario: A background session is opened from the session list
- **WHEN** a session was sent to the background and is opened again in a terminal
- **THEN** the view still reports it as a background session

### Requirement: Summaries between steps

The history SHALL contain the texts that Claude Code shows between its steps as summaries, in their place among the messages and marked as summaries. Thinking that the CLI does not mark for display SHALL NOT appear.

#### Scenario: A summary stands between two commands
- **WHEN** a transcript holds a thinking record marked for display and one that is not
- **THEN** the history shows the first as a summary of the agent and nothing of the second

### Requirement: The view follows the start and the end of an agent

With the setting `agents.openInChat`, which SHALL be on by default, the app SHALL open the chat once for each agent in a terminal. An agent that has just started in a visible terminal, and whose arguments, where the host can read them, start its interface, SHALL open it at once. Until the agent has drawn its input line, the chat SHALL say that it is starting, keep what the user types for the first message, and send nothing to the terminal. An agent that has run for longer SHALL NOT be shown as starting. Its chat SHALL take the place of the terminal only when it is complete: the conversation is identified or cannot be, its history was read, and it is known whether the agent waits for a message or asks something. An agent whose age and arguments the host cannot tell SHALL have run for a second before. A user who has typed, clicked or scrolled in the terminal since it was attached SHALL keep it, and so SHALL a wait of 15 seconds. What was typed before an agent has just started SHALL NOT count, because it started the agent. Turning the setting off SHALL end every preparation. A chat that the user opens SHALL appear at once. A start screen that asks something SHALL show the terminal. A user who goes back to the terminal SHALL stay there until the agent ends. When the agent of an open chat has ended, the pane SHALL show its terminal again, with or without the setting. The keyboard SHALL move only where it was in that pane already.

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

### Requirement: The integration can be turned off

With `agents.enabled` off, the app SHALL ask no host for agents, close open chats and offer no entry point to them. Running agents and their terminals SHALL NOT be affected. The setting SHALL be on by default.

#### Scenario: Turned off with an open chat
- **WHEN** a chat is open and the user turns the integration off
- **THEN** the pane shows its terminal and the agent goes on

### Requirement: The active goal is in sight

While the CLI reports a goal of the shown session as active, the view SHALL say so next to the composer and show its text on request. A goal that is met, paused or cleared SHALL NOT appear. Chat SHALL distinguish a reported Codex Persistent mode from a saved goal and explain how to start a task in that mode when composing `/goal`. Neither the command nor the mode alone establishes a goal.

#### Scenario: A goal is met
- **WHEN** the CLI records that the goal is met
- **THEN** the goal leaves the view

#### Scenario: Persistent is enabled without an active goal
- **WHEN** the current Codex conversation reports Persistent mode without an active goal
- **THEN** chat indicates the mode alone and drops the indication when the report ceases to be current

### Requirement: Waiting messages can be taken back

Where the CLI returns messages that wait to its input line, the view SHALL offer to take them back into the composer with their pictures. It SHALL empty the input line only while the line holds nothing but messages of this view. Anything else SHALL stay in the terminal, in sight of the user.

#### Scenario: One message was taken up meanwhile
- **WHEN** two messages wait, the agent takes up the first and the user takes the messages back
- **THEN** the composer holds the second one only

### Requirement: Waiting messages can go out at once

While the CLI offers to take up at once what waits, the view SHALL offer the same. It ends the current work of the agent, and all messages that wait go out together. A draft in the composer SHALL NOT go with them. While the terminal has or may have unsent text, and where the CLI does not offer it any more, the view SHALL say so and press nothing.

#### Scenario: Several messages wait
- **WHEN** two messages wait, the composer holds a draft and the user sends what waits
- **THEN** the agent takes up both messages, and the draft stays in the composer

### Requirement: Shells that the agent left running

A shell that outlives the turn of its agent SHALL NOT count as work of the agent: the view SHALL offer to send, not to stop. Where the host can read it, the view SHALL show the end of a shell's output on request and follow it while it is on display. The host SHALL read only output files that belong to a running shell of the shown session, and the text SHALL reach the desktop without control sequences.

#### Scenario: A development server keeps running
- **WHEN** the agent ends its turn and a server that it started goes on
- **THEN** the agent appears ready, the server stands among the activity, and its output can be read

#### Scenario: A shell ends while its output is on display
- **WHEN** the shell ends
- **THEN** the last output stays readable and is marked as ended

### Requirement: Pictures of the history

A picture SHALL open at once with its preview at the size that it keeps, say that it is loading, and become sharp in place. The panel SHALL keep opened pictures in a bounded store and SHALL NOT transfer one again while it is there. A host SHALL send compressed previews only to a desktop that has announced that it reads them.

#### Scenario: Opened again
- **WHEN** a user closes a picture and opens it again
- **THEN** it is shown without another request to the host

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

### Requirement: A message is in sight as soon as it is sent

The view SHALL show a message in the conversation and empty the composer when the user sends it, before its pictures are stored on the host. If they cannot be stored or the session changes meanwhile, nothing SHALL be typed and the message SHALL return to the composer with its pictures.

#### Scenario: The host cannot store a picture
- **WHEN** storing the picture of a sent message fails
- **THEN** the message leaves the conversation and stands in the composer again

### Requirement: Links in messages

A deliberate click on a link in a message SHALL open HTTP and HTTPS addresses under the rules for links of the same terminal, including addresses that mean the machine of a remote terminal. The name of a file that an answer of the agent sets in code font SHALL be a link to it once the answer is complete, and SHALL mean the characters that the user sees. The text of the answer SHALL stay as the agent wrote it. A deliberate click on a link to a file SHALL show that file of the agent's machine in a viewer pane, placed as a document that a program shows from the terminal of the agent (see `viewer-panes`, Opening A Viewer). A relative name SHALL count from the folder of the agent's session, or from that of its terminal where the session tells none, and a leading `~/` from the home of the user whose folder that is. The file SHALL be shown at the lines that its name or the link names, such as `:12` or `#L12-L20`, and at the heading that a link names after `#` (see `viewer-panes`, Opening A File At A Place). No file SHALL be read before the click. Any other target SHALL NOT be opened, and the user SHALL learn what happened instead.

#### Scenario: A link names a local file
- **WHEN** an agent that works in `/home/me/app` on a remote host writes `docs/plan.md:12` in code font, and the user clicks it
- **THEN** a viewer pane in front of the agent's terminal shows line 12 of `/home/me/app/docs/plan.md` of that host

#### Scenario: A command in code font
- **WHEN** an answer has `cat docs/plan.md`, `self.drag` or `/release` in code font
- **THEN** none of them is a link

#### Scenario: A link that is neither a page nor a file
- **WHEN** a user clicks a link whose target is no web address and stands for no file
- **THEN** nothing is opened and the target is copied with a notice

#### Scenario: A name that looks like an address
- **WHEN** an answer has `/w/%2e%2e/notes.md` in code font, and the user clicks it
- **THEN** the pane is for the file of exactly that name, not for `/notes.md`

#### Scenario: Another session names a file
- **WHEN** a message of another session in the conversation has the name of a file in code font
- **THEN** it is no link

### Requirement: Usage limits in the chat

For Claude Code, Codex and Antigravity the chat SHALL show the windows of the subscription's usage limits that apply to all models. On request it SHALL show every window with share and reset, the plan if the CLI names it, and the time of the numbers. A window whose reset has passed SHALL NOT keep its old share, and once newer numbers name another plan, those of the previous one SHALL NOT be shown again. Without numbers the composer SHALL show nothing, and the details SHALL say whether the account has no limits or the numbers could not be read.

#### Scenario: A window resets
- **WHEN** the reset of a window passes before new numbers arrive
- **THEN** that window is no longer shown

#### Scenario: The plan changes
- **WHEN** newer numbers name another plan than the ones on display
- **THEN** no window of the previous plan stays, and none returns with later numbers that name no plan

#### Scenario: An account without limits
- **WHEN** the CLI is signed in with an API key
- **THEN** the composer shows nothing and the details say that the account has no limits

#### Scenario: A later query fails
- **WHEN** a query fails after an earlier one brought numbers
- **THEN** the earlier numbers stay with their time and the details report the failure

### Requirement: The limit of a single model stays quiet until it warns

A window that applies to one model or a group of models SHALL stand next to the composer only from a share of 75 % on, together with its name, because it can be of no concern to the model of the chat. Below that, only the details SHALL show it.

#### Scenario: A limit of an unknown kind
- **WHEN** the CLI states a limit that names no model and whose length the host does not know
- **THEN** it counts as one for all models and stands next to the composer at any share

#### Scenario: One model has used more than the plan
- **WHEN** the weekly limit of one model is used to 40 % and that of the plan to 6 %
- **THEN** the composer shows only the limit of the plan, and the details show both

#### Scenario: The limit of one model is nearly used up
- **WHEN** the weekly limit of one model reaches 75 %
- **THEN** the composer shows it with the name of the model, next to the limits of the plan

### Requirement: Usage limits are asked for only in sight

The desktop SHALL ask for the limits only while the chat is in sight in an active window: when it comes into sight, which includes the return to the window, when a turn ends, and when the user refreshes. Unless the user refreshes, the host SHALL query a provider only if its last query and its numbers are at least five minutes old, or a window has reset or a session has recorded another plan since. Time alone SHALL start no query. With `agents.showLimits` off, nothing SHALL be asked or shown. The setting SHALL be on by default.

#### Scenario: A turn ends out of sight
- **WHEN** a turn ends while the chat is hidden or its window is not active
- **THEN** the desktop asks only once the chat is in sight again

#### Scenario: The user returns to the window
- **WHEN** the window becomes active again, shows the chat and the numbers are older than five minutes
- **THEN** the host queries again without a turn or a click

#### Scenario: Two chats of one provider
- **WHEN** two chats of the same provider on the same host connection come into sight together
- **THEN** the host queries once and both chats show the result

#### Scenario: The numbers are recent
- **WHEN** a turn ends two minutes after the last query
- **THEN** the host does not query again

#### Scenario: A session records another plan
- **WHEN** a turn ends two minutes after the last query and its session has recorded another plan
- **THEN** the host queries again

#### Scenario: The user refreshes
- **WHEN** the user refreshes two minutes after the last query
- **THEN** the host queries again, or the user gets the result of the query that is already running

#### Scenario: The setting is off
- **WHEN** `agents.showLimits` is off and a chat comes into sight
- **THEN** the desktop asks no host and shows no limits

### Requirement: A query for usage limits has no side effects

A host SHALL get the limits from the installed CLI, its running service or its session records, never from credential files or a provider's API, and SHALL start no model turn. A query SHALL load no hooks or plugins of the user, leave no session behind and not count as a session of the host. A host SHALL run at most one query per provider at a time, end it after 15 seconds and leave no process of it behind, also when the host itself ends during the query. Output of a CLI, whatever its form or size, SHALL NOT hold up the chats of the host. A failed query SHALL NOT affect other providers.

#### Scenario: The CLI does not answer
- **WHEN** the CLI gives no answer within 15 seconds
- **THEN** the host ends it together with the processes it started, and a later request can start a new query

#### Scenario: The host ends during a query
- **WHEN** the connection to the host closes or the app quits while the CLI works on a query
- **THEN** the CLI and the processes it started end with the host

#### Scenario: Claude Code answers a query
- **WHEN** the host lists its sessions while Claude Code answers a query
- **THEN** no list, overview or link contains the query

### Requirement: Usage limits belong to their host

The limits SHALL be those of the account that the CLI is signed in with on the host of the agent. A host SHALL announce them only for a conversation from its own records that it has verified or the user has chosen, not for a likely one. The desktop SHALL ask no host that does not announce limits.

#### Scenario: Two hosts with different accounts
- **WHEN** chats of the same provider are open on the local machine and on an SSH host
- **THEN** each chat shows the numbers of its own host

#### Scenario: A session that the host does not know
- **WHEN** an agent runs with another configuration directory than its host and a conversation of the host only looks like a match
- **THEN** its chat shows no limits

#### Scenario: An older host
- **WHEN** a host announces no limits
- **THEN** the desktop sends it no request for them and the rest of the chat works

#### Scenario: An older desktop
- **WHEN** a desktop does not know the limits
- **THEN** the host starts no query for it

### Requirement: Usage limits name no account

A host SHALL pass on nothing but the plan, the windows with name, length, share and reset, the time of the numbers, and whether a query runs, failed or found no limits. Names or identifiers of an account, tokens and amounts of money SHALL NOT leave it. The name of a plan or a window SHALL have at most 40 letters, digits, spaces and `.-_+()/`, and no eight or more hexadecimal digits in a row with a decimal digit among them. With any other name a plan SHALL stay unnamed and a window SHALL be left out.

#### Scenario: The answer names the account
- **WHEN** the answer of a CLI contains an account identifier and an amount of money
- **THEN** the updates to the desktop contain neither

#### Scenario: An address or an identifier in place of a name
- **WHEN** a CLI states a mail address or a UUID as the name of the plan and of a model
- **THEN** the updates contain neither that text nor the window of that model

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

#### Scenario: The terminal's list of subagents has the keyboard
- **WHEN** the user has moved to the list of subagents below the input line of Claude Code and sends a message in the chat
- **THEN** the chat stays on display, leads the keyboard back to the input line first, and types nothing into the list

#### Scenario: The terminal shows a subagent
- **WHEN** the user has opened a subagent in the terminal of Claude Code, whose input line then writes to that subagent
- **THEN** the pane shows the terminal, and no message of the chat is typed there

#### Scenario: Nobody answers for a minute
- **WHEN** a message has waited for a minute, or the machine has slept meanwhile
- **THEN** it does not go out any more, and its text is in the composer again with a notice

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

#### Scenario: A shorter page
- **WHEN** the chat has seen a record replace live text and a later page no longer contains that record
- **THEN** the old live text does not appear again at the end of the conversation

#### Scenario: An answer leaves the recent page during a pause
- **WHEN** the chat returns to the same long turn with later recorded replies and the record of an earlier live reply is already outside the recent page
- **THEN** the chat withholds the earlier live reply when the newer records establish that the agent has gone on and still shows a new reply with the same words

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

### Requirement: A chat outlasts the loss of its host
When the connection to the host of a chat is lost, the chat SHALL keep its page, its drafts with their images, its messages without a record and the conversation that was picked by hand. Once the host has been away for half a second, the chat SHALL say that it is reconnecting. When the terminal is there again with the same shell, the chat SHALL check the conversation as after a rest (see Revalidate a retained conversation on return) and SHALL type nothing before that. An answer that says less than the page, because the host still looks for the conversation or still reads its history, SHALL NOT replace the page. A chat out of sight SHALL do so when it comes into sight or has a message to send. The usage limits on display SHALL stay until the host has new ones, but no window whose reset has passed.

A message whose Enter waits SHALL follow the same rules as in any other wait. Its images SHALL be stored on the host after that check. When the connection is lost while a message is typed into the terminal, the message SHALL wait for the next one as well. It SHALL be typed anew only into an empty input line, and its Enter SHALL follow only once the line has held the message once and nothing else for a moment. The line SHALL show the message itself and as a whole for that. Where it holds anything else, or nobody can tell, the message SHALL come back as a draft that needs a deliberate action to be sent, and no Enter SHALL be pressed for it. Once a part of its text was typed, it SHALL NOT go out if the history shows the same text by then; another text SHALL NOT count, even if it differs in blanks, signs or case only. If its Enter had been pressed already, nothing SHALL be typed or pressed for it without another action of its user. After the check a certainly empty line means that the message has gone out. Otherwise, or if the wait ends before that, it SHALL come back as such a draft, which says that it can have arrived. While a connected host does not answer (see `mux-protocol`, Silent Connections), no message SHALL begin, and one that has begun SHALL wait for the terminal to show it. When the host is given up, waiting messages SHALL return to the composer with a notice, and Enter SHALL send nothing. A change of a setting that was under way SHALL NOT be repeated.

A question of the agent or its list of sessions that was on display SHALL stay there. What the user enters there SHALL be dropped until the host has confirmed it.

#### Scenario: A message written while the host is away
- **WHEN** the user writes a message and presses Enter while the host is away, and the host is back 10 seconds later with the same conversation
- **THEN** the message goes out once, after the check

#### Scenario: Another conversation after the return
- **WHEN** the terminal shows another conversation after the return
- **THEN** the message stays in the composer with a notice, and nothing is typed

#### Scenario: Lost while a message is typed
- **WHEN** the connection is lost while a message is typed, and is back 10 seconds later with an empty input line
- **THEN** the message goes out once, after the check

#### Scenario: A part of the message has arrived
- **WHEN** the input line holds a part of the message, all of it or any other text after the return
- **THEN** nothing is typed, and the message is in the composer until an action of the user sends it

#### Scenario: Lost right after Enter
- **WHEN** the connection is lost before the terminal has shown that it took the Enter of a message, and is back 10 seconds later with an empty input line
- **THEN** the message counts as sent, and nothing is typed again

#### Scenario: The Enter was lost
- **WHEN** the input line still holds the message after the return, although its Enter was pressed
- **THEN** the message is in the composer and says that it may have arrived, and Enter alone does not send it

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
When the process that reads the conversations of the own machine ends, the client SHALL start it again after 1 second and then after growing delays of up to 10 seconds, and the open chats SHALL go on as after the loss of their host. After five failures in a row the chats SHALL say so and offer to try again. Once the service of the own machine has ended, the client SHALL start no other one. When what reads the conversations of a remote host ends or fails while the host stays connected, its chats SHALL keep their pages and drafts and say that the history is unavailable until the next connection. The terminals SHALL NOT be affected.

#### Scenario: The helper ends
- **WHEN** the process that reads the local conversations ends
- **THEN** the open chats keep their pages and are up to date again a few seconds later

#### Scenario: WSL is shut down
- **WHEN** the user shuts down WSL while the app runs on Windows
- **THEN** the app does not start it again, and the chats keep their pages and say that they are offline

#### Scenario: No helper starts
- **WHEN** five helpers in a row have ended at once
- **THEN** the chats say that the history is unavailable, and a click starts another one

### Requirement: The task list of the agent
While the task list that Claude Code keeps for the shown session has an open task, the view SHALL say how many of its tasks are done and SHALL list them on request with their state. A list whose tasks are all done SHALL NOT appear. The host SHALL read the list from the files of the CLI, bounded in number and size, and SHALL leave out what it cannot read.

#### Scenario: The last task is done
- **WHEN** the CLI records the last open task of the list as done
- **THEN** the list leaves the view

### Requirement: Senders of messages
A message that another agent sent to the shown session SHALL name its sender and SHALL say whether that is another session or an agent of the same one. The text that the CLI puts around such a message for its model SHALL NOT appear. If the sender is a subagent whose history can be read, the message SHALL lead to it.

#### Scenario: A subagent reports
- **WHEN** a subagent of the shown conversation sends it a message
- **THEN** the message names the subagent, does not call it another session, and leads to its history

### Requirement: Pictures leave the app
The user SHALL be able to save a picture of the conversation, whose file the desktop has or can get, to a place of their choice on the computer the window runs on, and to copy it where the desktop's clipboard takes pictures. The file SHALL be the one the desktop received, not the preview. Leaving the choice of a place SHALL write nothing. A failure SHALL be said.

#### Scenario: A picture from an SSH host
- **WHEN** a user saves a picture that an agent on an SSH host has read
- **THEN** its file is on the user's computer, at the place they chose

### Requirement: Open a queued question

When Codex offers a question above its ordinary input line while work continues, the chat SHALL let the user open that question without interrupting the composer. Only an explicit request with a current offer on the same connection SHALL send the shortcut to open the question. It SHALL NOT send an answer.

#### Scenario: An agent works while a question waits
- **WHEN** a queued question appears while the user is drafting a message
- **THEN** the draft keeps the keyboard and the user may open the agent's question without sending the draft

#### Scenario: The offer is no longer current
- **WHEN** the user asks to open the question after the offer has disappeared, during an incomplete redraw or after a connection change
- **THEN** the old offer sends no key

#### Scenario: The dialog takes time to appear
- **WHEN** the user opens a question and presses Enter or clicks again before the agent responds
- **THEN** the draft stays in the composer and no other key goes to the terminal
- **AND** the user can stop waiting without sending anything

### Requirement: Read earlier messages

When a frame offers `earlier`, the desktop MAY request an `Earlier` page of recorded messages before a given message of the displayed conversation. The host SHALL limit the response to that conversation and the desktop SHALL discard a late answer after changing conversations. Earlier messages SHALL be read on demand and SHALL NOT count as new evidence of delivery. The reader SHALL be able to return to the latest messages. Without this capability the desktop SHALL send no such request.

#### Scenario: An earlier page across compaction
- **WHEN** a reader asks for messages before the recent part and the agent identifies an earlier transcript and its cutoff
- **THEN** the chat can show earlier messages without repeating retained records or including what the origin did after the cutoff

#### Scenario: New messages during a read
- **WHEN** an earlier page arrives while more messages have been recorded in the same conversation
- **THEN** the reader keeps the passage in view and can return to the new messages

#### Scenario: A different conversation
- **WHEN** a request for older messages crosses a change of conversation
- **THEN** messages of the previous conversation do not enter the current one

#### Scenario: A host without earlier pages
- **WHEN** the current host omits `earlier`
- **THEN** the desktop continues to show recent history without requesting older messages

### Requirement: Recover from an uncertain submission or a missing input line

The view SHALL distinguish a submission whose delivery is uncertain from one that has not been sent. A terminal opened to check the submission SHALL be independently dismissible. The view SHALL preserve later drafts and SHALL NOT repeat a submission or its Enter automatically. Reconciliation SHALL use the process, conversation and a fresh user record.

#### Scenario: A command opens a picker slowly
- **WHEN** the terminal still shows a command after the chat has sent Enter
- **THEN** the chat does not send another Enter that could select an item

#### Scenario: An uncertain send
- **WHEN** the terminal may have received a submission but has not confirmed it
- **THEN** the chat indicates uncertainty, allows the user to dismiss the terminal inspection and never repeats the submission on its own

#### Scenario: A late confirmation
- **WHEN** the same conversation confirms a submission after the terminal check and the user has written more
- **THEN** the chat preserves the new draft and a terminal opened only to check that submission does not stay pinned over the chat

#### Scenario: An incomplete redraw
- **WHEN** the input line is no longer recognized and there is no evidence of a question or picker
- **THEN** the user can read and draft, and returning to the chat gives no permission to type into the program

### Requirement: The branch of a conversation
The chat SHALL show the Git branch that is checked out in the folder of its conversation, and the name of the folder when that is a repository or worktree without a branch. The machine on which the agent runs SHALL read it, from Git's files and without running Git or a program that the repository configures, and the chat SHALL follow a change within a few seconds. Outside a repository, and with a host that does not report it, the chat SHALL show neither. The name SHALL be plain text without control characters.

#### Scenario: An agent in a worktree
- **WHEN** the conversation's folder is a linked worktree of the branch `fix/export`, or a folder inside it
- **THEN** the chat shows `fix/export`

#### Scenario: A detached worktree
- **WHEN** the conversation's folder is a worktree at a commit, without a branch
- **THEN** the chat shows the name of that folder

#### Scenario: Another branch is checked out
- **WHEN** the agent switches the branch in its folder
- **THEN** the chat shows the new one while it stays open

#### Scenario: No repository
- **WHEN** no folder above the conversation's folder is a repository, or the files of the nearest one cannot be read
- **THEN** the chat shows no branch, also not that of a repository around it, and works as before

### Requirement: Offer what the agent itself offers

The commands and skills on offer in a chat SHALL be those that the agent reports for the folder of the conversation, where it can report them without a conversation of its own, together with its known built-in commands. Where an agent does not report any or does not answer, the host SHALL offer what it finds in the metadata files. The source SHALL NOT change what completion does.

#### Scenario: A skill comes from a plugin
- **WHEN** Claude Code runs in a terminal and has a skill from a plugin, or one whose folder is a symbolic link
- **THEN** the chat of that terminal offers it under the name that Claude Code uses

#### Scenario: A command exists only in the terminal
- **WHEN** an agent does not report a built-in command, such as the one that ends it
- **THEN** the chat offers the command all the same

#### Scenario: The agent does not answer
- **WHEN** a query fails or an older agent does not know it
- **THEN** the chat offers the commands and skills found in the files

#### Scenario: A service reports late
- **WHEN** the service of OpenCode has not read the folder yet and reports only some commands
- **THEN** the chat offers them together with those found in the files

### Requirement: A query for commands has no side effects

A query for commands SHALL start no model turn, run no hook of the user, a project or a plugin, start no MCP server, leave no session behind and not count as a session of the host. A query that starts a process SHALL run only in the folder of a live conversation that the agent lists itself. A host SHALL run at most one such query at a time, wait at most 15 seconds for the answer, then end it together with everything it started, and keep its answer for the following conversations in that folder.

#### Scenario: Several chats in one folder
- **WHEN** several conversations of Claude Code in the same folder are opened one after the other and no command file, plugin or setting has changed
- **THEN** one query answers for all of them for ten minutes

#### Scenario: A command file changes
- **WHEN** a command or skill is added to a folder that the host can read
- **THEN** the next look at the files starts a new query

#### Scenario: A plugin is installed
- **WHEN** a plugin of Claude Code is installed, removed, switched on or switched off for the user
- **THEN** the next look at the files starts a new query

#### Scenario: The folder of the conversation is unknown
- **WHEN** the host has no verified folder for a conversation of Claude Code
- **THEN** it starts no query

#### Scenario: The folder changes while a query waits
- **WHEN** the process of the conversation ends or its folder is replaced before its query has started
- **THEN** it starts no query

#### Scenario: The chat is closed during a query
- **WHEN** the chat that caused a query is closed or shows another conversation
- **THEN** the query ends in its own time and its answer serves the next chat in that folder

### Requirement: From the branch to its folder
Where the chat shows the branch or the folder of its conversation, it SHALL offer to open a terminal in that folder, beside the agent or in a new tab, to review the changes there and to copy its path. All of them SHALL use the folder of the conversation on display, also when the terminal of the agent counts as being in another one, and SHALL act on the machine of the agent. A path with control characters SHALL NOT be offered. Beside an agent in a floating group only the new tab SHALL be offered.

When another conversation comes on display while the actions are offered, the one chosen SHALL use the folder of that conversation. A chat that has come back and does not know yet which conversation there is SHALL NOT use the folder of the earlier one.

A command SHALL open a terminal in the same folder, beside the agent or, in a floating group, in a new tab. While no chat is open in the pane, or the chat does not know the folder, the command SHALL use the working directory of the terminal.

#### Scenario: The terminal counts as being elsewhere
- **WHEN** the conversation works in `/w/app/.worktrees/fix`, its terminal counts as being in `/w/app`, and the user opens a terminal from the branch
- **THEN** the new terminal starts in `/w/app/.worktrees/fix`

#### Scenario: The conversation changes under the open menu
- **WHEN** the menu is open and a conversation in `/w/app/.worktrees/next` comes on display before the user chooses
- **THEN** the action uses `/w/app/.worktrees/next`

#### Scenario: The chat is closed
- **WHEN** the terminal of an agent is on display instead of its chat and the command runs
- **THEN** the new terminal starts in the working directory of that terminal

#### Scenario: A floating group
- **WHEN** the command runs for an agent in a floating group
- **THEN** the terminal opens as a tab of that group
