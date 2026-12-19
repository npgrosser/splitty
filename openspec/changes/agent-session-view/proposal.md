# Proposal

## Why

Reading the last prompt and answer in a busy terminal requires scrolling through tool output. A second view of a running agent can show native session evidence while keeping terminal interaction available. This covers the agent portion of [terminal intelligence](../terminal-intelligence/proposal.md).

## What Changes

Add an Agents overview for local Linux and Windows/WSL terminals and session view, a shell identity hint on attachment, explicit session selection where evidence is incomplete, and tracked native message sends. Allow one-shot starts of installed agents in local terminal tabs with an optional confirmed bypass. Exclude remote agent access, terminal scraping, approval automation, token streaming and automatic retries.

## Capabilities

### New Capabilities

- `agent-session-view` covers binding, monitoring and delivery beside an attached terminal.

### Modified Capabilities

An additive local tab operation is gated on the shell-profile response. The optional attachment hint leaves existing attachment semantics intact.

## Impact

Desktop, native client attachment state, server attachment events and a private agent worker in the Windows WSL payload. An optional session marker distinguishes an agent PTY root during adoption. No agent configuration or restart commands are stored.
