# Proposal

## Why

The desktop app reaches its own service over a pipe on the same machine, on Windows through a process in WSL. When that side stands still for 20 to 45 seconds, both ends take the link for dead. A machine that is out of memory does that, and after sleep 10 seconds are enough. The app then shows a window in which nothing works, and the service closes every Screen that is not kept, with all programs that run in it. Once the machine is responsive again, the work is gone although every process involved was alive.

The deadline exists for connections that can die unnoticed, such as SSH to another machine. A pipe or socket on one machine cannot: when one end goes, the system closes it for the other.

## What Changes

- The link between the desktop app and its own service has no deadline for an answer, neither for pings nor for a frame, a write or a receipt that is under way. It ends when one of its ends goes.
- A single request that the service does not answer no longer ends the link. Until now a list of ports that was opened meanwhile did so after ten seconds.
- An app that ends does not wait for a service that stands still for longer than a few seconds, also when the service has yet to confirm the close of a terminal or Screen.
- Everything that leads to another machine keeps its deadlines, also where it runs through the service: the connection to an SSH host and the clients of a daemon.

## Out of scope

- A sign in the window while the local service does not answer, and a way back when the link has really ended. A later change covers both.
- Terminals that go on printing while only the link stands still. Their output fills a queue, which ends the stream of the window. The change `slow-viewer-catches-up` covers it.
- Keeping Screens for a while after the app has crashed.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `mux-protocol`: connection liveness does not apply to the link between the desktop app and its own service.
- `client-connections`: neither does the deadline for an incomplete frame.

## Impact

`crates/splitty-transport` (a connection knows whether it stays on one machine), `crates/splitty-remote` (the app's end), `crates/splitty-server` (the service's end), `crates/splitty-client-core` and `crates/splitty-gpui` (the end of the app). No change on the wire: an older service still ends such a link after its deadline.

## Architecture impact

None in `architecture/*.c4`. `docs/architecture.md`, "Two Protocol Paths": one sentence on the exception.

## Decisions

- **LLP-1** (provisional, tbd) The link waits without a limit. A longer limit would only move the moment at which work is lost. A window whose service never comes back can be closed by the user, who knows better than a timer whether to wait.
- A relay in WSL that stands still while the app crashes keeps the service until it runs again and sees the closed pipe. A limit there would end the terminals of an app that still runs.
