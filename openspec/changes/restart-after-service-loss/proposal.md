# Proposal

## Why

When the service of the own machine ends, for example because WSL was shut down or ran out of memory, a window goes on looking as if nothing had happened: the terminals show their last picture at full brightness, chats of hosts say "Reconnecting…" for good, and every action answers "channel closed". One small line at the bottom names the end. The only way on is to close the application and to start it again. A start that failed ends in the same way: the page names the reason and offers nothing.

## What Changes

- A window says that the service has ended, and why, with the same sign over its content as for a host that is away. Its terminals are dimmed, its chats say that they are offline, and nothing is typed into them any more. This holds for the Screens of hosts as well, since their connections lead through that service.
- The sign offers to start the application again. That is an ordinary launch with the same options: kept Screens and remembered hosts return.
- Until then the user can go through every Screen and tab of the window, for example to copy something. What ran in terminals that were not kept is gone after the next start.
- The page of a start that failed offers the same.
- What waits for an answer of the service waits no longer: a window that was closing closes, dialogs and questions go, and a web page that came through a forward ends with it. The helper that reads the conversations of the own machine ends as well and is not started again.
- The old application ends only once the new one runs. When it cannot be started, the window stays and says so.
- Correction: the news of the end reaches a window also when that window has not yet read everything from before. So far it was dropped where the queue was full, and the window looked alive.

## Out of scope

- A new service under the windows that are open, which would keep their arrangement and the drafts of their chats.
- A window that loses its stream to a service that is still there. It ends that service, as before (see the backlog).
- Keeping Screens for a while after the application or its link to the service has broken down. Terminals that were not kept end with it, as `screen-handoff` promises.
- Bringing back what ran in the terminals, which is planned as `workspace-restore`.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `server-modes`: what a window does after the end of its service, and how the application starts again.

## Impact

- `crates/splitty-client-core`: the model of a window after the end of the service, the delivery of that news, and the end of the forwards.
- `crates/splitty-gpui`: the sign, the page of a failed start, the start of another instance.
- `crates/splitty-remote`: a plainer reason for a helper that has stopped.
- `docs/native-ui-handoff.md`, `openspec/open-decisions.md`, the backlog.
- No protocol change, no new dependency, no stored data, no roadmap milestone.

## Architecture impact

None: no new crate, top-level module or dependency between components.

## Decisions

- **RSL-1** (provisional, tbd): the whole application starts again. Everything that a window holds belongs to the service that is gone, and an ordinary launch is the one path that brings back kept Screens and hosts. The alternative is a new service under the open windows, which would keep their arrangement and unsent drafts.
- **RSL-2** (provisional, tbd): it takes a click. An application that starts its service again by itself would bring back a WSL that somebody has just shut down. The alternative is an attempt by itself after the loss.
- **RSL-3** (provisional, tbd): the new instance starts while the old one is still there, which two instances may do anyway. So a start that fails is noticed in time. The alternative is the toolkit's own restart, which ends the application first and needs a shell or PowerShell for the rest.
- NSP-1 (a failed start offers no action) is replaced by this change.
