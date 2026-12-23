## ADDED Requirements

### Requirement: One history across a move

The history of a conversation that its CLI continues under a new identity SHALL include the messages before the change, as long as the CLI keeps them.

#### Scenario: A moved session without a new message
- **WHEN** a session of Claude Code went to the background or was reopened, and its own transcript has no message yet
- **THEN** the chat shows the earlier history

#### Scenario: A session was compacted before the move
- **WHEN** the new transcript starts at the compaction
- **THEN** the chat shows the messages before it as well, each once and in their order

#### Scenario: A branch goes its own way
- **WHEN** a conversation was copied and both copies continue
- **THEN** neither chat shows later messages of the other

### Requirement: Chat input goes to its terminal

A message, command, skill, image or stop request from the chat SHALL go to the terminal of its pane as typed input and take no other route. The history on display SHALL NOT decide who receives it. A terminal of another pane, source or window SHALL NOT receive it.

#### Scenario: Several terminals show similar sessions
- **WHEN** two terminals run the same CLI in the same directory and a message is sent from the chat of one of them
- **THEN** only the conversation on that terminal's screen receives it

#### Scenario: The conversation is unknown
- **WHEN** no evidence identifies the conversation in the terminal
- **THEN** a message still reaches it

#### Scenario: The conversation changed a moment ago
- **WHEN** the terminal has switched to another conversation and the chat still displays the previous history
- **THEN** the message reaches the conversation on the screen and the chat follows to it

### Requirement: Type only into a free input line

The desktop SHALL type a message only while the CLI shows its input line, SHALL press Enter only while the line holds this message and nothing else, and SHALL type a message at most once. A long message SHALL be typed in parts, each after the line shows the one before. Control characters in a message SHALL NOT reach the terminal. Text in the line that was not sent SHALL be put aside where the CLI can bring it back, or the message SHALL be refused without typing.

#### Scenario: A question opens while a message is typed
- **WHEN** the input line disappears before the text is complete
- **THEN** Enter is not pressed, the message returns to the composer and the terminal is shown

#### Scenario: A command for the shell
- **WHEN** a message without images begins with `!`
- **THEN** it runs as a shell command of the CLI, as it would from the terminal, and the composer says so before it is sent

#### Scenario: The line is waiting for a shell command
- **WHEN** the CLI's line takes a shell command and a message without `!` is sent
- **THEN** the message does not run as a command

#### Scenario: The CLI has ended
- **WHEN** the CLI ends and the shell shows its prompt before the host reports it
- **THEN** nothing is typed

#### Scenario: Put aside text returns
- **WHEN** the CLI restores an unsent text after the message was sent, even one that contains the message or equals it
- **THEN** no further Enter is pressed

#### Scenario: A failed command and later words
- **WHEN** a shell command does not get through while the user writes a message
- **THEN** the composer holds both, and neither runs as a command

#### Scenario: The next message was begun
- **WHEN** a message does not get through while the user already writes the next one
- **THEN** the composer holds both texts and all images

#### Scenario: The line holds an unsent text
- **WHEN** a message is sent while the terminal holds text that was typed there
- **THEN** Claude Code and Codex keep that text for later and receive only the message
- **AND** another CLI receives nothing and the user is told why

#### Scenario: A message contains terminal sequences
- **WHEN** a message contains the end mark of a paste or another control sequence
- **THEN** the CLI receives it as harmless text of one message

#### Scenario: The terminal is lost
- **WHEN** the terminal disconnects or is replaced while a message is typed
- **THEN** the rest of the message is typed nowhere else and nothing is repeated without a new action

#### Scenario: An uncertain message
- **WHEN** a message returned to the composer after its text may have reached the terminal
- **THEN** a repeated Enter does not send it, also after more text or a new address of the conversation, and a deliberate click does

### Requirement: Dialogs inside the chat

While the CLI shows a question, a picker or its session list, the chat SHALL show the live terminal of the pane and give it the keyboard. Words in the composer SHALL NOT answer a question. Opening the chat or a dialog SHALL NOT change the size of the PTY.

#### Scenario: Approve from the chat
- **WHEN** the CLI asks for approval while the chat is open
- **THEN** the user can answer in the embedded terminal, and the composer returns afterwards

#### Scenario: A question opens in the middle of a sentence
- **WHEN** the user is writing in the composer and the CLI opens a question
- **THEN** the words stay in the composer and further keys go there

#### Scenario: Pick another session
- **WHEN** the user opens the CLI's session list from the chat and selects a session
- **THEN** the chat shows the history of the selected session

### Requirement: Terminal reports to the agent host

The desktop SHALL pass title and program status of a terminal to its own agent host. It SHALL pass the visible text only while the host asks for a comparison. The host SHALL use the text for that comparison only and SHALL neither store nor log it. A desktop SHALL send the report of an open chat only to a host that announces `shown`. The overview MAY carry titles and states as optional fields, which older hosts ignore.

#### Scenario: The title settles the question
- **WHEN** the title names exactly one session
- **THEN** no visible text is requested

#### Scenario: An older agent host
- **WHEN** the frames of a host carry no `shown`
- **THEN** the desktop sends it no input that it does not know, the connection stays usable and the chat can send

### Requirement: Addressed delivery for older desktops

A host SHALL accept an addressed message or setting only with fresh evidence that the terminal still belongs to that conversation, or after an explicit choice of the user, and SHALL NOT repeat it. A likely conversation SHALL NOT be evidence for either. A desktop that sends no reports SHALL receive it as a suggestion and not as a link.

#### Scenario: The conversation changed before delivery
- **WHEN** an older desktop addresses a conversation that the terminal no longer shows
- **THEN** the host rejects the message

#### Scenario: One thread without a report
- **WHEN** Codex sends no resume report, only one thread is loaded and an older desktop opens its chat
- **THEN** the host suggests the thread, and accepts messages after the user has chosen it

## MODIFIED Requirements

### Requirement: Associate by evidence

The host SHALL select the history of a terminal from what the CLI records about its processes and displayed sessions, together with the title, the program status, the size and, on request, the visible text of the terminal. A directory or a shared service PID SHALL NOT suffice while several sessions are possible. The selection SHALL grant reading only. An explicit choice of the user SHALL outweigh a likely conversation, and certain evidence or the text on the screen SHALL outweigh the choice. When the evidence is insufficient, the chat SHALL say so and offer recent histories of this CLI. The server MAY include a positive shellPid in attached. Ordinary new Linux and macOS terminals SHALL receive a fresh OSC7577_TOKEN at spawn. The token grants no server or delivery permission and advertised commands SHALL NOT be executed.

#### Scenario: No frontend identity
- **WHEN** an older service omits shellPid
- **THEN** no automatic association occurs and the user may select a history explicitly

#### Scenario: Attached worker
- **WHEN** a local foreground client displays a live background conversation
- **THEN** the overview and chat identify that conversation

#### Scenario: Several terminals display background sessions
- **WHEN** several terminals run `claude agents` or `claude attach` at the same time and display different sessions
- **THEN** each chat shows the history of the session on its own screen

#### Scenario: One session in two terminals
- **WHEN** two terminals display the same background session
- **THEN** both chats show its history

#### Scenario: A session moves to the background
- **WHEN** Claude Code sends the running conversation to the background and shows its session list
- **THEN** the chat shows the list, and the earlier history again once the session is reopened, even before its next prompt

#### Scenario: Codex without a resume report
- **WHEN** Codex runs with options that suppress its OSC 7577 report
- **THEN** the chat identifies a named thread by the terminal title and follows `/new` and `/resume`

#### Scenario: Conversation replacement
- **WHEN** a conversation continues or resumes at another address
- **THEN** the chat follows and no draft of the old conversation moves to the new one

#### Scenario: Terminal client changes
- **WHEN** a client with a selected history exits and another agent takes its place
- **THEN** the old choice does not apply to the new client

#### Scenario: Resume in place
- **WHEN** a foreground Codex client supplies a verified OSC 7577 resume notification for another live root thread
- **THEN** Chat and the overview follow the new conversation

#### Scenario: Lost evidence
- **WHEN** a foreground client clears its resume identity, or several sessions are possible and neither records nor terminal tell them apart
- **THEN** no previous thread or directory match is selected, and the chat offers recent histories and keeps taking messages

#### Scenario: A service pauses
- **WHEN** a provider does not answer for a short time
- **THEN** the chat keeps its history and marks the state as not up to date

#### Scenario: A Mac foreground process changes
- **WHEN** an agent moves out of the foreground, loses verified terminal identity or is replaced by a process that reuses its PID
- **THEN** its previous automatic association no longer applies

### Requirement: Discover local agent terminals

The desktop SHALL offer navigation to recognized agent terminals of this
window even when their chat has never been opened. A process name alone
SHALL NOT select a conversation.

#### Scenario: An unlinked CLI is recognized
- **WHEN** a recognized CLI is in the foreground and its conversation is not identified
- **THEN** its row can navigate to the original terminal without selecting a native thread

#### Scenario: A terminal is replaced
- **WHEN** an overview row refers to a superseded terminal route
- **THEN** using the old row cannot select the replacement via that route

#### Scenario: An agent starts in a local terminal
- **WHEN** a recognized agent appears in an attached local terminal before the first visit to the overview
- **THEN** the terminal offers the switch directly without requiring a launcher or prior chat visit

### Requirement: Private Windows agent access

The Windows desktop SHALL use the prepared local WSL target for agent access. An incompatible or disconnected adapter SHALL leave terminal control available and SHALL NOT retry a message.

#### Scenario: Losing contact during a send
- **WHEN** the adapter connection ends while a chat is open or a message is being typed
- **THEN** the history is reported as unavailable, the terminal remains usable and nothing is sent again

### Requirement: Discover local agents without a login shell

The local observer SHALL resolve installed Claude Code and Codex programs using the service launcher search when no explicit adapter override is configured. It SHALL distinguish a missing adapter from a conversation that has no transcript yet.

#### Scenario: The observer has a minimal PATH
- **WHEN** a CLI is installed in the user-local bin directory and a terminal runs that CLI
- **THEN** the observer can discover its native sessions under the same local account

#### Scenario: Fresh session
- **WHEN** a CLI has started and has no readable transcript
- **THEN** the chat takes the first message and shows the history once it exists

#### Scenario: An unbound terminal needs a choice
- **WHEN** a recognized CLI has no identified conversation
- **THEN** the chat names the CLI, offers its recent histories without selecting one and takes messages

#### Scenario: An agent is suspended behind another job
- **WHEN** a terminal has a different foreground process group from a native agent below its shell
- **THEN** the background agent supplies no history for the chat of this terminal

### Requirement: Display pending submissions

The view SHALL show a sent message immediately and replace it with the CLI's record. Each record SHALL stand for at most one message. A message that never appears in the history on display SHALL NOT remain as if it belonged there.

#### Scenario: History is delayed
- **WHEN** a sent message appears later in native history
- **THEN** the pending copy disappears without merging other messages with identical text

#### Scenario: The agent is still working
- **WHEN** a message waits for the end of the current turn
- **THEN** it stays visible and is marked as waiting

### Requirement: Inspect native content

Chat SHALL summarize available tool activity, retain paired input and output and indicate truncation. Image previews SHALL use bounded native user attachments, embedded agent results or explicitly selected draft images associated with that conversation. Records that a CLI marks as context for its model or as its own bookkeeping SHALL NOT appear as messages. An image that a tool returned to the agent SHALL belong to the tool activity and stay folded until the user opens it. The user SHALL be able to enlarge an image to the resolution its CLI recorded, as far as the connection to the host can carry it. An unreadable record SHALL NOT hide the rest of a history.

#### Scenario: The agent reads images during its work
- **WHEN** tools return images between two messages
- **THEN** the activity between these messages names their number and shows them on request

#### Scenario: A step fails and others succeed
- **WHEN** a group of tool activity contains both
- **THEN** the group counts the failed steps without being marked as failed itself

#### Scenario: Enlarging a recorded image
- **WHEN** the user opens a preview
- **THEN** the preview appears at once and the recorded image takes its place when the host delivers it

#### Scenario: A host cannot deliver the image
- **WHEN** the host does not announce this ability or no longer has the image
- **THEN** the preview stays with a notice

#### Scenario: A CLI was interrupted while writing
- **WHEN** a transcript contains a torn or empty record between complete ones
- **THEN** the chat shows the messages before and after it

#### Scenario: Tool result arrives
- **WHEN** a native result matches a call
- **THEN** the user can inspect both available details without exposing reasoning

#### Scenario: A message mentions an image
- **WHEN** text contains a URL, a path or a placeholder without a supported attachment
- **THEN** displaying it does not fetch or open the referenced resource

#### Scenario: A CLI adds context
- **WHEN** a CLI records a reminder, a loaded skill or a placeholder answer with its internal mark
- **THEN** the chat leaves it out, and the same words in an ordinary message remain visible

#### Scenario: A message is queued during a turn
- **WHEN** a message with or without an image was sent while the agent worked
- **THEN** the history shows it as the user's message

### Requirement: Independent discovery

The desktop SHALL surface a complete initial snapshot from one provider while unrelated providers are still loading. A slow or failing command of a provider SHALL NOT hide sessions that its local records identify. Reading a long history SHALL NOT depend on loading all of it.

#### Scenario: An unrelated provider times out
- **WHEN** a terminal agent is ready and another provider stalls
- **THEN** the ready agent can appear in the overview and chat before the other provider times out

#### Scenario: The listing command of Claude Code stalls
- **WHEN** `claude agents --json` answers late or fails
- **THEN** the sessions known from Claude's records stay available and linked

#### Scenario: A very long Codex thread
- **WHEN** the terminal shows a thread too long to be read as a whole in time
- **THEN** the chat shows its recent part

### Requirement: Chat input activation

Entering Chat SHALL direct typing to the active composer once ready unless focus moved elsewhere in the meantime. Text typed while no control of the chat has the keyboard SHALL go to the composer.

#### Scenario: Delayed conversation
- **WHEN** association completes after entering Chat
- **THEN** the active composer can receive typing without an additional click and an inactive pane cannot steal focus

#### Scenario: A click beside the composer
- **WHEN** the user clicks an empty part of the chat and types
- **THEN** the text appears in the composer

### Requirement: Addressed image drafts

The chat SHALL support staging, inspecting and removing supported raster images without transfer until explicit submission. Submission SHALL store the images on the host of the terminal and type their paths into the input line, as an attachment where the CLI supports one, including when there is no accompanying text. A rejected transfer or a changed destination SHALL prevent the message. An uncertain submission SHALL NOT be repeated automatically.

#### Scenario: An image inside a sentence
- **WHEN** a user inserts an image between words and sends the message
- **THEN** the agent receives the image, or its path where the CLI takes no attachment, between the same words

#### Scenario: An image is sent without a caption
- **WHEN** a user submits a staged image and the same connection confirms storage
- **THEN** the agent receives a single message with the stored image and the user can see its preview

#### Scenario: The target changes during transfer
- **WHEN** the connection, the terminal or the draft changes before storage completes
- **THEN** no message is sent

#### Scenario: Unsupported or removed media
- **WHEN** a user removes an image or picks unsupported or oversized media
- **THEN** the discarded media is not transferred

### Requirement: Inspect activity of the selected conversation

The conversation view SHALL distinguish native execution evidence, observed operating system descendants, and related subagent sessions. It SHALL expose available model, effort, permission and context observations with their scope. A recorded change of model or effort SHALL replace an older observation without waiting for the next answer. Unsupported observations SHALL remain unavailable. A setting SHALL change only on an explicit action of the user.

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
- **THEN** the view identifies those as historical, and looking at them changes nothing

### Requirement: Assist native commands safely

The conversation SHALL offer agent-specific completion without executing commands on selection. Skill discovery SHALL be bounded to available metadata on the session host. A command SHALL run only on an explicit action, in the terminal of this pane, under the same rules as a message.

#### Scenario: Complete a native action
- **WHEN** a completion is chosen
- **THEN** the draft can be edited before it is sent, and completion alone never submits text or changes settings

#### Scenario: Run a command that opens a picker
- **WHEN** the user sends a command such as `/model`
- **THEN** the CLI runs it as if typed in the terminal, and its picker appears inside the chat

#### Scenario: A different agent takes the pane
- **WHEN** the original binding changes or an older host omits metadata
- **THEN** old skill suggestions and actions cannot be used for the replacement

### Requirement: Revalidate a retained conversation on return

The desktop MAY retain the last conversation while the terminal is visible. It SHALL resolve the conversation again on return and replace a history that no longer applies.

#### Scenario: An earlier wake arrives late
- **WHEN** a terminal is reopened repeatedly while the selected thread changes
- **THEN** an acknowledgement for a previous wake cannot bring back the previous thread

#### Scenario: A host lacks resume acknowledgements
- **WHEN** the subscription does not support a resume sequence
- **THEN** the desktop reopens without the cached selection

#### Scenario: An explicitly chosen thread has no native identity report
- **WHEN** the user has picked a history and switches the view on the same terminal connection
- **THEN** the choice stays until evidence for another conversation in this terminal supersedes it

### Requirement: Apply settings only to an explicit live target

A capable host MAY advertise available model and reasoning pairs for the selected Codex thread. Such a change SHALL require an explicit action, a current live target and an available pair. Any other setting SHALL be a command that the user starts and the CLI runs in this terminal. A lost acknowledgement SHALL never cause automatic replay.

#### Scenario: Apply a supported choice
- **WHEN** the user applies a selected pair to the displayed thread
- **THEN** the host revalidates the target and pair before requesting a thread-scoped change for subsequent turns

#### Scenario: Unsupported or unconfirmed destination
- **WHEN** model capability is absent, the conversation is not identified or the target has changed
- **THEN** the desktop requests no change from the provider's service

## REMOVED Requirements

### Requirement: Separate observation from control

**Reason**: It forbade typing and required a delivery service of the provider for the displayed address. The displayed history no longer decides the recipient.

**Migration**: "Chat input goes to its terminal" and "Type only into a free input line" define sending. "Associate by evidence" and "Distinguish turn activity from availability" keep the separation of evidence and state. "Addressed delivery for older desktops" keeps the rule for desktops that still address a conversation.

### Requirement: Suggest without granting control

**Reason**: A selection grants reading only, so a preview that must be confirmed before sending has no purpose.

**Migration**: The chat shows a likely history at once and confirms it from the terminal. An unknown conversation offers recent histories.
