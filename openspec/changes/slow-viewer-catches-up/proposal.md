# Proposal

## Why

A program that prints faster than a viewer takes it ends the connection of that viewer as soon as one of its queues is full. A window that is busy for a few hundredths of a second while `yes` or a large `cat` runs is enough, and so is a link that stands still while agents go on drawing.

- For the desktop app this is the connection to its own service. It takes the end of the connection for the end of the service and closes every Screen that is not kept, with all programs in it.
- For an SSH host all of its terminals go away and come back, again and again while the output lasts.

One terminal must not cost the others, and output that nobody could follow anyway must not cost a connection.

## What Changes

- Terminal output waits while the connection still has much to deliver. Half of every queue stays free for what cannot wait.
- A viewer that does not keep pace misses output and then continues with the current state of the terminal. The app already restores terminals from such snapshots. The program, other viewers and the server's own record are not slowed down and miss nothing.
- Relays to SSH hosts leave what a busy window has no room for with the host.
- A window in which the user has scrolled back, selected text or searches keeps showing that. It takes the current state as soon as they are done.

## Out of scope

- Clients without terminal state, such as `splitty attach` and older releases. They still lose their connection when they do not keep pace.
- Input to a service that stands still, and events other than terminal output. Both can still fill a queue, though it takes minutes instead of moments. A later change opens a new stream to a service that is still there.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `terminal-sessions`: what a viewer gets that does not keep pace with the output.
- `client-connections`: terminal output alone no longer takes a client to its delivery limit.

## Impact

- `crates/splitty-transport`: a connection counts what is on its way, and a queue can refuse something without closing.
- `crates/splitty-core`: terminal records and their forwarding. `crates/splitty-server`: both relays to SSH hosts.
- `crates/splitty-client-core`, `crates/splitty-gpui`: the replacement of a terminal.
- `docs/protocol.ts`: one optional field in `terminal.snapshot`. Older clients and hosts keep working.
- No new dependency, no stored data, no roadmap milestone.
