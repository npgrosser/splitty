# Show subagent results in chat

## Why

An agent can return to an earlier subject as soon as its background work ends. The terminal may explain the change of subject while the chat only shows the next answer. The current list of subagents cannot tell when a result arrived.

## What Changes

- Place a brief record of a finished, failed or interrupted run among the recent messages of the conversation that started it. Show its name and any known duration. Open a readable subagent on request.
- Use explicit outcomes from Claude Code, Codex and OpenCode. Leave out providers and older versions that offer no reliable evidence, including the current Antigravity reader.
- Allow hiding these records in the agent settings. Leave messages and live activity available.

Out of scope are start notices, an archive of task changes, relaying subagent answers, changing agent configuration and new notifications.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `agent-session-view` gains historical outcomes alongside the existing observations of activity.

## Impact

The agent adapters, private desktop frames, settings and chat presentation change. The existing services and terminal input path stay in place. No additional dependency or subscription is needed.
