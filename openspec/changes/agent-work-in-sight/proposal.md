# Proposal

## Why

The chat lists subagents but does not open them, hides how full the context is among other settings, and does not say whether a session goes on without its terminal. A click on a link in a message does nothing.

## What Changes

- Subagents at work stand above the composer. They and the entries of the activity list open the history of the subagent, with a way back.
- The context has its own place. A bar shows how full it is where the agent records the size of its window.
- The bar of an agent says whether its session runs in this terminal or in a service of the agent, as far as that is known.
- A click on a link opens web pages as the terminal does. Other links are copied.
- Dragging a tab or pane stays smooth beside an open chat. Each move redraws the window without caches, which laid out every message.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `agent-session-view`: reading subagents, the lifetime of a session and links in messages.

## Impact

`splitty-agent` (which history a panel may show) and the chat of `splitty-gpui`. No change of the protocol.

## Architecture impact

None.

## Decisions

- A subagent takes no messages, so its history has no composer. A message typed there would reach the conversation that started it.
- The share of the context is shown only with a recorded window size. Claude Code hands that size only to a status line command, and Splitty does not change how the agent is started.
- Links that are no web pages are copied with a notice (provisional, tbd).
