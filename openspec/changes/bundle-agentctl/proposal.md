# Proposal

## Why

An agent can already read the installed Splitty guide offline. Reusing it as a skill requires a hand-written file, and sending a message between different agent tools requires a separate installation even though Splitty already ships the adapters.

## What Changes

- Print a small, reusable skill that loads the installed guide on demand. Mention messaging there only as a fallback for authorized communication between different agent tools.
- Offer the messaging commands of `agentctl` under `splitty agentctl` wherever the Splitty CLI ships. Keep discovery and delivery local to the invoking host and outside scoped job access.
- Recognize those commands in recorded chat activity alongside standalone calls.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `cli` gains offline skill export, guidance on tool choice and addressed messaging.
- `agent-session-view` recognizes both spellings of a message in shell activity.

## Impact

The CLI uses the bundled adapters directly. No additional executable, daemon, Splitty protocol change, shell alias or installer step is needed. General conversation browsing, dashboards, agent startup, automatic delegation, changes to desktop input routing and automatic project or agent configuration are out of scope.
