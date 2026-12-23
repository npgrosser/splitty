## Why

The chat of an agent terminal failed in ordinary use. It was tied to one conversation by a link, and it delivered messages through a side channel of each provider. Both parts broke in common situations:

- **The link was missing.** A Claude Code session outside its own process needed exactly one client and one worker. Several terminals with `claude agents` or `claude attach`, a session sent to the background with `←`, a restarted CLI or a single stale record left the chat without a link. `codex --yolo` never reports its thread. Claude's listing command sometimes answers after five seconds, and then every Claude link was lost for a while.
- **A message was not the same as typing.** Claude Code received it as a message of another session, Codex as a queue entry, Antigravity not at all. Commands went through the clipboard, and a picker, a question or a session list needed a switch to the terminal.
- **A history could be unreadable.** One queued message with an image made a whole Claude history fail, and a long Codex thread timed out.

The terminal already knows which conversation it shows and takes every kind of input. The chat should use it instead of a second route.

## What Changes

- The chat becomes a second view of its terminal. Messages, commands, skills, images and Stop go into the input line of the CLI in this terminal. The history on display never decides who receives a message.
- The chat types only into a free input line, checks that the text arrived before Enter, and never types a message twice.
- While the CLI shows a question, a picker or its session list, the chat shows the live terminal in place.
- The agent host identifies the conversation from what the CLI records about its processes together with what the terminal reports: title, program status, size and, on request, its visible text. It covers sessions in their own process, background sessions, `claude agents`, `claude attach`, several terminals side by side, and Codex without a resume report.
- An unknown conversation no longer blocks the chat. It offers recent histories and takes messages.
- Claude sessions are listed from Claude's own records, independent of its listing command. A short outage keeps the link. Long Codex threads are read from their end.
- Records that a CLI writes for its model or for itself no longer appear as messages.
- **BREAKING (desktop behavior):** the preview with **Link** and **Link & send**, the pinned link as a send target, **Copy & open** and the delivery receipts in the chat are removed.

## Out of scope

- Hooks, plugins or a wrapper that starts the CLI. The design compares them.
- A chat for a CLI on a remote macOS host.
- The text of an answer while the CLI is still writing it. It appears when the CLI records it.
- The vim mode of a CLI's input line.
- The limit of four connections that open at once, which can hide settings at startup. It is recorded in the backlog.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `agent-session-view`: input goes to the terminal, the host identifies the conversation on display, dialogs appear inside the chat, and images and commands use the same route.

## Impact

- `crates/splitty-agent` (identity, process evidence, bridge), `crates/splitty-gpui` (chat, terminal), `crates/splitty-core` (process path on macOS), `crates/splitty-server` (host bridge accepts terminal reports).
- `vendor/agentctl` stays the library for reading: discovery, status, histories, usage and images. Its local extensions grow.
- The private agent messages gain optional fields and one input. Older desktops and hosts keep working, see the design.
- No stored data changes. No new dependency.
