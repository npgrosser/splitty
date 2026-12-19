# Design

## Context

The service owns the PTY and the desktop owns the terminal view. Native histories and agent sockets are private to the account running that process.

## Goals / Non-Goals

Keep the attached terminal live, separate observations from actions, make the latest conversation easy to scan. No agent data or new send authority across the network. No changes to notification hooks.

## Decisions

Carry an optional shell PID alongside existing attachment metadata. Older readers ignore it, older servers leave selection manual. Keep the PID scoped to the current attachment. Check Linux process ancestry, start ticks and address before automatic binding and sends. Exclude shared services. A continuing conversation needs new evidence. Keep manual selection visibly distinct. Treat text and envelopes as untrusted display data.

Use lazy shared local watches with bounded publication and selected history reads. The alternative of a server-side agent service would need separate remote authorization, compatibility and resource limits. Keep terminal approvals and streaming accessible with one switch. Capture the target on submission, retain text-free receipts and inspect them read-only. Reconnect invalidates old controls. Failure to observe a result never authorizes another send.

## Architecture impact

Existing core protocol to PTY, client native_workspace to client_workspace and gpui_workspace to client_workspace relationships carry attachment evidence. The desktop workspace subscribes to splitty-agent. Linux embeds the worker.
On Windows the desktop starts one matching desktop-agents child through
wsl.exe with the prepared distribution, backend path and configuration.
This puts process identity checks, native adapters and receipt storage in the
same Linux environment as the PTY. The worker has no listening socket or
access through the public host protocol. It exits with its private pipes.
A version handshake precedes bounded, length-prefixed messages. Window
routes are opaque and the UI checks their current attachment before acting.
A broken or mismatched stream closes subscriptions without replaying sends.
The terminal and any retained Screen have independent lifetimes.

## Risks / Trade-offs

Native history flushes can lag. Process exit and PID reuse invalidate evidence. Explicit manual associations are user assertions. An outage must disable delivery. Exercise failure paths with isolated fake sessions and view tests. The Windows package must ship the matching worker. Older explicit backends can still run terminals without an agent connection.

## Provisional decisions

- ASV-1 (provisional, tbd) Start with local Linux access, including the selected WSL distribution and a vendored library snapshot until a published revision is available. The alternative is a negotiated host service supporting remote terminals.

## Conversation layout

Keep native entry order. Local time and day labels rely on native timestamps.
Activity may be interleaved by time without claiming a causal link. Only a
matching turn ID can establish a turn association. Keep child sessions and
usage at session scope. Provide a prompt index and jump back into context.
Follow updates at the end of the conversation and respect scrollback.
Step between recent prompts by stable entry ID. Keep the destination in
view across page changes until it expires or the user returns to the end.

## Agents navigation

Start the window index at local terminal attachment when shell identity is
available. Also index explicitly linked sessions. Share a status-only watch
and check foreground processes periodically. Show the switch above a
recognized terminal. Keep the picker accessible on an unrecognized tab.
An explicit switch back to chat detects the current agent afresh while
retaining manual choices. An open chat still enforces continuity checks. Keep full conversation observation
scoped to open chats. Read small previews only for linked rows in the open
menu. Avoid opening a chat or creating a terminal just to discover agents.
Group waits ahead of busy and recent sessions. Revalidate terminal identity
against the current local source before dispatching screen and tab actions.

On Linux, foreground process group membership can identify a candidate CLI.
This name is untrusted and only aids terminal navigation. No session data or
delivery permission can be derived from it. Without a verified or manual
link the only action is to show that terminal. Shell wrappers, process
renaming and older services can prevent discovery.

## Local agent launcher (provisional, tbd)

Advertise a fixed list of installed CLI identifiers in the service profile response. Cache absolute executable paths for this service lifetime and recheck availability before spawning. Old services advertise none. Never pass shell text, arbitrary flags or executable paths from the picker. Use a dedicated operation so a version mismatch cannot silently create an ordinary tab. Validate the source session and allocate a unique destination before requesting the tab. Only that attached pane opens Chat. Keep manual selection when native evidence is insufficient.

The launch belongs to the spawn effect alone. Inherit the normal profile for subsequent tabs and restore. Run the CLI as the interactive PTY root so input cannot land in a shell and the program exits with its tab session. Omit observed commands during template extraction. A failed spawn closes only the new session by ID. Keep the inherited shell profile on the PTY handle so subsequent tabs and cold restore can still use it. A modified click opens a separate single-use confirmation, discarded on dismissal, target change or dispatch. The confirmation protects against accidental gestures in the desktop. Authenticated owners already control the PTY. Exclude control socket launches.
