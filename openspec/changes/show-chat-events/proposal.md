# Place recorded activity in chat

## Why

A reply can follow an interrupted turn, a background command, a review or a context change. Messages alone can hide that explanation. A live list cannot say when it happened.

## What Changes

- Add optional compact records for meaningful, dated events in recent history. Keep direct decisions separate from automatic policies and a failed turn separate from an unsuccessful step.
- Combine placement, retention and rendering with the subagent results in `show-subagent-results`. Keep the two visibility preferences independent.
- Leave out activity snapshots, every individual task edit, inferred waits, launch notices, logs and new notifications. No new read, control or permission mechanism.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `agent-session-view` gains recorded activity in the recent conversation.

## Impact

Local adapter extensions, the private frame, agent settings, GPUI chat, architecture descriptions and docs/protocol.ts. No new dependency. This follows `show-subagent-results` and uses its placement and navigation.
