# Proposal

## Why

When the connection to a host is lost for a few seconds, a window goes through five pictures: the chats vanish and the terminals behind them appear, a strip pushes the page down, the Screen turns empty, the terminals return without content, and at last the chats open again. Drafts in the chats are lost. Where a host stops to answer without closing the connection, the window says nothing for more than 30 s, and typing has no visible effect.

## What Changes

- A host that is reached again keeps its last picture, in every Screen, until all of its Screens have arrived on the new connection. Then the window changes once. The picture accepts no command and no input.
- A terminal that is still there keeps its view, with its scroll position and its selection. The new content replaces the old one when it is complete. A document keeps what it shows, also a page with running scripts.
- A chat keeps its page, its drafts, its messages without a record and its scroll position. It checks the conversation after the reconnect as after a rest. Enter counts meanwhile and sends after the check, within the limits that a waiting message has already. A question that was on display stays there.
- What names the agent of a terminal, the strip above it and the mark in its tab, stays as well.
- A document that a program shows while its host is away comes to the front with the return, as it would have without the loss.
- One sign per host says what is going on, over the content and without moving it: that the host is being reached again, that it does not answer, or that it is offline, with a way to try again. It appears after half a second, and at once when somebody types. Terminals are dimmed with it.
- The window says within about 8 s that a host, or the service of its own machine, does not answer. Nothing ends because of it.
- The first attempt to reach a host again follows at once if the connection has lasted for a while.
- The helper that reads the conversations of the own machine is started again when it has ended, and its chats go on by themselves.
- Correction: a command that a window sends by itself, such as the size of a pane, leaves no message in the status line when its connection has just ended.

## Out of scope

- The loss of the service of the own machine, and a window whose stream to that service ends while the service is still there. Both need a way to start or join a service from a running window, and follow in a change of their own.
- Keeping Screens on a service whose app has crashed.
- Sending terminal input that was typed while the connection was lost.
- Another helper for the chats of a host that stays connected. It is a part of the connection and comes back with the next one.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `remote-screens`: what a window shows from the loss of a host to its return, and when it says that a host is silent.
- `mux-protocol`: a connection that somebody watches asks a quiet end more often.
- `agent-session-view`: a chat while its host is away, and a helper that has ended.
- `viewer-panes`: documents that a program shows while the host is away.

## Impact

- `crates/splitty-client-core`: the model of a window keeps the last picture of a host.
- `crates/splitty-transport`: silence, noticed from the bytes that arrive.
- `crates/splitty-server`: the hub reports a silent host with the message `remote.silent`. Older windows ignore it.
- `crates/splitty-gpui`: terminals and chats go over to the new connection, the sign.
- `docs/protocol.ts`, `docs/architecture.md`.
- No new dependency, no stored data, no roadmap milestone.
