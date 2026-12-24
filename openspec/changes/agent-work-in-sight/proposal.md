# Proposal

## Why

The chat lists subagents but does not open them, hides how full the context is among other settings, and does not say whether a session goes on without its terminal. A click on a link in a message does nothing.

## What Changes

- Subagents at work stand above the composer. They and the entries of the activity list open the history of the subagent, with a way back.
- The context has its own place. A bar shows how full it is where the agent records the size of its window.
- The bar of an agent says whether its session runs in this terminal or in a service of the agent, as far as that is known.
- A click on a link opens web pages as the terminal does. Other links are copied.
- A shell that an agent left running no longer looks like work of the agent, and its output can be read.
- Pictures open at their final size, load faster over SSH and stay at hand. A message with pictures is in the chat before they are stored.
- Over SSH an update of the chat carries only what is new. Before, each one held all thumbnails and outputs of tools again: 1.5 MiB in a long conversation, several times a second.
- Messages from other sessions stand in a gray bubble on the left.
- Dragging a tab or pane stays smooth beside an open chat. Each move redraws the window without caches, which laid out every message.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `agent-session-view`: reading subagents, the lifetime of a session, shells and their output, pictures, sending and links in messages.

## Impact

`splitty-agent` (which history a panel may show, output of shells, form of the pictures) and the chat of `splitty-gpui`. The messages between desktop and agent host gain optional parts that each side announces. Older hosts and desktops go on as before.

## Architecture impact

None.

## Decisions

- A subagent takes no messages, so its history has no composer. A message typed there would reach the conversation that started it.
- The share of the context is shown only with a recorded window size. Claude Code hands that size only to a status line command, and Splitty does not change how the agent is started.
- Over SSH a picture travels as lossless WebP where that is smaller, and as JPEG only beyond the size limit of an event (provisional, tbd). On screenshots lossless WebP was a third to a half smaller than PNG, and smaller than JPEG at quality 90 in most cases.
- The desktop reports what it has of the last frame, and the host leaves that out. The host never assumes it, because a frame can lose optional parts on its way. The alternative, a log of changes, needs a common state on both sides.
- A pointer that rests on a thumbnail starts loading its picture (provisional, tbd). The alternative, loading all pictures ahead, costs transfer that most users never need.
- Links that are no web pages are copied with a notice (provisional, tbd).
