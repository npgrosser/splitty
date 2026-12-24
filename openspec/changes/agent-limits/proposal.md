# Proposal

## Why

A subscription of Claude Code, Codex or Antigravity limits what its agents may use within some hours and within a week. In the chat nothing shows how much of that is used. Users have to leave it for the CLI's own view, or they learn it when an agent stops in the middle of a task.

## What Changes

- Next to the context size, the chat shows how much of the usage limits is used, for example `5h 12% · Week 6%`. A share has a warning color from 75 % and a critical one from 90 %. The limit of a single model appears there only from 75 % on. A click shows every window with its share and its reset, the plan, the time of the numbers and a way to refresh them.
- The host that runs the agent gets the numbers from the installed CLI: from Claude Code through its usage request, from Codex through its running service and its session records, from Antigravity through `agy usage`. It reads no credentials, calls no provider API and starts no model turn.
- The desktop asks only for a chat that is in sight in an active window: when it comes into sight, after a turn, and when the user refreshes. The host queries a provider again only after five minutes, except when the user asks, a limit has reset or a session has recorded another plan. Time alone starts no query.
- The chat's updates get one optional field, and there is one new request from the desktop to the host. Older hosts and desktops keep working without the numbers.
- A new setting, `agents.showLimits`, is on by default. When it is off, nothing is asked and nothing is shown.

## Out of scope

- Credits, spend limits and amounts of money.
- Notifications about a limit, a history of the numbers, and the numbers outside the chat (drawer, overview, tabs).
- OpenCode, for which no source of such numbers is known.
- Agents that run with another configuration directory than their host. The host does not know their sessions today, so their chat shows no limits.
- Naming the account that the numbers belong to.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `agent-session-view`: new requirements for what the chat shows of usage limits, when it asks for them, how a host gets them and what it passes on. No existing requirement changes.

## Impact

- `vendor/agentctl`: one more optional operation per adapter, a local extension that its README lists.
- `crates/splitty-agent`: the result per provider and the rule for asking on the host, the optional field, the request, and its way to WSL and SSH hosts.
- `crates/splitty-server`: the SSH bridge admits the new request.
- `crates/splitty-gpui`, `crates/splitty-client-core`, `crates/splitty-core`: the display and the setting.
- Documentation: `docs/agent-sessions.md`, `docs/architecture.md`, `docs/protocol.ts`, `architecture/agent.c4`.
- Load: a query to Claude Code starts a process of about 175 MB for two seconds, one to Antigravity about 325 MB for three seconds, at most every five minutes while such a chat is in sight. A query to Codex starts none.
- No new dependency and no roadmap milestone.
