# Proposal

Roadmap [126](../../../roadmap/README.md). Builds on replay-terminal-modes, pty-size-policy and session-keepers.

## Why

A client that attaches to a session gets the newest bytes of the session's output and interprets them from nothing. That is right while the buffer holds everything that shaped the terminal, and wrong without a sign once it does not:

- Modes, screen contents and history set before the oldest retained byte are gone (the replay restores the modes, see "Terminal Modes in the Replay" in `terminal-sessions`).
- A program that repaints fills the buffer with repaints, so the retained output covers minutes of work instead of the history a user scrolls back to.
- Historical output has effects when it is interpreted again: report requests, clipboard writes, notifications. Every client filters them by a list that each new sequence with an effect has to join, and the findings document lists the faults this has produced.
- A full-screen program is correct only after the redraw a client forces once it is attached.
- Nothing on the server knows what a pane shows. The CLI cannot print a pane's screen, an agent cannot read another pane, and job logs are escape sequences stripped from a byte stream instead of text read off a screen.

The server owns sessions so that clients can come and go. What a session's terminal looks like is part of the session.

A hidden Screen can continue receiving output for a long time. A live stream currently forwards sizes and bytes through separate tasks. A display can interpret cursor movement against an obsolete grid and keep that error even after the right size arrives.

## What Changes

- Keep an authoritative virtual text terminal per session, including while no window is watching. Feed the same filtered bytes that the session distributes and apply successful size changes in session order.
- Offer `terminal-state-v1`. An opted-in attachment receives a revisioned VT snapshot and continues at its exact boundary. Keep byte replay for existing clients and for states that cannot be represented safely.
- Let a streaming client request a fresh snapshot after background activity. Restore the native view without replaying effects, disturbing other readers or forcing the running program to resize.
- Confirm daemon resizes in the keeper output stream when the keeper supports it.

### Scope

This increment covers terminal state, ordered delivery and native recovery. The existing byte ring also serves job readers, older clients and keeper adoption. A public `capture-pane` CLI and control API, their access rules, the history setting, cell diffs, and durable snapshots in keepers are separate follow-ups. A future screen read should expose cursor, size, styled or plain content and optional history without joining the size policy. Restricted agents would only read their own jobs.

## Capabilities

### Modified Capabilities

- `terminal-sessions` adds negotiated ordered terminal streams and automatic recovery.
- `session-keepers` adds confirmed resizing.

## Impact

Session capture consumes memory and CPU on each host. The server parses untrusted terminal data and bounds retained history and snapshot delivery. Native clients still use Ghostty. The server and keeper negotiate extensions independently so older deployments can upgrade incrementally. See design.md for architecture and trade-offs.

## Carried-over design notes

- 2026-11-15, `remove-browser-access`: The web client and its terminal adapters are gone. Snapshot delivery must preserve compatibility with released native clients, the native terminal engine and splitty attach. Server emulation, keeper lifetime and bounded connection delivery remain the design boundaries.
