## 1. Attachment

- [x] 1.1 Carry optional shell identity across attachment and verify compatibility in unit and in-process tests.

## 2. Observation and delivery

- [x] 2.1 Embed native adapters, bind by evidence and observe history, status and activity with unit tests.
- [x] 2.2 Gate explicit messages and track receipts without replay, with isolated in-process tests.

## 3. Desktop

- [x] 3.1 Switch a pane, preserve focus and PTY output, display compact history, copy, search, activity and delivery controls.
- [x] 3.2 Exercise the view, document limits and validate the integrated change.

## 4. Conversation layout

- [x] 4.1 Present chronological messages, local timestamps, prompt navigation and compact tool groups. Keep delivery evidence and terminal handoff accessible.
- [x] 4.2 Cover grouping and navigation in unit and view tests. Exercise real desktop rendering at different widths.

## 5. Agents navigation

- [x] 5.1 Index attached local terminals independent of the chat surface. Separate process-only hints from native links. Bound preview reads to the open menu.
- [x] 5.2 Add the Agents drawer item with status and guarded navigation. Exercise process hints, waiting sessions and terminal jumps in unit and in-process view tests, then verify the desktop.

## 6. Discovery and prompt navigation

- [x] 6.1 Detect local agents before the first menu visit and expose a shared switch on both surfaces. Retain the manual picker when discovery is unavailable.
- [x] 6.2 Navigate prompts in context with controls, shortcuts, position, highlight and return to latest. Exercise input isolation and switching in GPUI view tests, process replacement in unit tests and the terminal experience in the native build.

## 7. Local agent launcher

- [x] 7.1 Discover installed CLIs and launch the selected program once in a new interactive PTY with no stored command. Cover detection, argv and inheritance in unit tests.
- [x] 7.2 Open Chat on attachment and guard the optional bypass with a separate confirmation. Exercise the picker, cancellation and tab routing in view tests and an isolated desktop.

## 8. Local Windows integration

- [x] 8.1 Run the agent worker in the selected WSL distribution through private pipes. Verify route isolation, disconnection and delivery with unit and in-process tests.
- [x] 8.2 Smoke-test launcher, unattended output and recovery after desktop exit. Only separate processes demonstrate independent lifetime.
- [x] 8.3 Independently review the integrated feature across model families, record the probe and decisions and recheck blockers.
- [x] 8.4 Run final workspace, UI, architecture and OpenSpec checks.

## Integrated review

A non-builder from a different model family reviewed the combined changes
from `3063ca36` through `8cf3d11c`. No new blocker was confirmed.
The reviewer inspected local WSL pipe isolation, serial checks, target binding
and the confirmation path. A lost acknowledgement closed delivery without
a retry in the focused test. The independent empty-home discovery probe
also confirmed no implicit broker startup. The lead retained private pipes
and routed the adapter through the client facade after the architecture check.
The desktop exit smoke test preserved one interactive agent and one copy
of its unattended output on both Linux and WSL.

Final formatting, workspace Clippy with warnings denied, workspace tests, GPUI view tests and strict change validation passed.
A real WSL launcher and a temporary foreground fixture verified recognition without a conversation link, route removal, clean pipe closure and version rejection.
