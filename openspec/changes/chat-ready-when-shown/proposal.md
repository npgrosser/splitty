# Proposal

## Why

With `agents.openInChat` on, the first seconds after a start are restless. A terminal appears, then an empty chat takes its place, says "No messages yet" and "Ready" about a long conversation, and fills half a second later. A tab that comes into sight for the first time repeats this. Each open chat also keeps its host busy while nobody sees it, with 1 to 2 % of a processor core. The overview of all agents together takes 2.5 %.

## What Changes

- A chat that opens by itself is prepared behind its terminal and takes its place when it is complete: the conversation is identified, its history read, and it is known whether the agent's input line is free. Whoever types, clicks or scrolls in the terminal meanwhile keeps it, and so does a wait of 15 s. A chat that the user opens appears at once.
- The host says whether it has read the history. Until then the chat neither calls the conversation empty nor the agent ready.
- Chats of terminals out of sight are prepared in advance and then rest. A chat that goes out of sight rests as well. A resting chat costs its host nothing, keeps its drafts and shows its last page at once when it returns.
- Enter takes a message out of the composer at once. If it has to wait, because the agent starts or the terminal is checked, it goes out only to the conversation that its user saw, or to the new one of the same process. After a minute, on the way to the terminal or in front of another conversation it returns to the composer, and the chat says that it was not sent. A question gets the keyboard only after a look at the screen in that moment.
- A history that cannot be reached is a problem and never an empty one.
- What is written in a chat goes along when its Screen changes windows: drafts with their images and messages that the history has not confirmed. So does the choice of the terminal.
- Every surface that waits for its content says so in the same way, and only when the wait takes longer than 150 ms: a chat, a terminal, a Screen and a document.
- Only an agent that has just started is shown as starting.
- Corrections: a chat that opens by itself never covers a terminal that somebody has used since it was attached. A message that nothing confirms no longer keeps its host busy. A chat follows the title of its terminal on any Screen, not only on the one in sight. A terminal behind its chat gets the size of its pane. The terminals in sight are attached first. The switch between chat and terminal is in sight in a pane of any width.

## Out of scope

- What happens when a connection or the local service is lost and comes back. A later change builds on this one.
- Remembering which surface a pane showed before a restart. With this change there is one switch on the screen either way.
- The text of an answer while the agent writes it.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `agent-session-view`: when a chat opens by itself, what it says before the history is read, chats out of sight, where a message goes that has to wait, and when a question gets the keyboard.
- `desktop-windows`: how a surface says that it waits, and what a Screen takes along to another window.

## Impact

- `crates/splitty-agent`: three optional fields in a frame, two in a row of the overview. Older hosts and desktops keep working. `vendor/agentctl`: its Claude and Antigravity adapters tell a missing transcript from one out of reach.
- `crates/splitty-gpui`: opening, resting and waking of chats, waiting messages, the way to another window, the sign, the size of a covered terminal.
- `crates/splitty-client-core`: the order of attachments.
- `docs/architecture.md`, `docs/agent-sessions.md`, `docs/protocol.ts`.
- No new dependency, no stored data, no roadmap milestone.
