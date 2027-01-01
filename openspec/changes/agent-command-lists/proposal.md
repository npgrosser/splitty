# Proposal: agent-command-lists

## Why

The command menu of a chat knows a dozen commands per agent and the skills it finds in a few folders. Commands such as `/exit` and `/background` are missing, and so are skills that come from a plugin, with the agent itself, from an account or by a symbolic link. Two of the agents can say themselves what they offer.

## What Changes

- The host asks Claude Code for its commands and skills in the folder of the conversation. This starts a process for one question, without a model turn, hooks of the user, MCP servers or a session of its own.
- The host asks the running service of OpenCode for its commands and skills. Codex is asked for its skills as before.
- The files remain the source where an agent does not answer, and for Antigravity, which only tells it inside a conversation that it creates for that.
- The built-in commands that an agent does not report are listed in full for all four agents.
- A reported command counts as one even if its name looks like a path, such as `/team/review`.
- Out of scope: changes of the protocol between host and desktop, arguments of commands, other names of a command as entries of their own, and looser rules for the files that the host reads itself.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `agent-session-view`: the source of the commands and skills on offer, and the limits of asking an agent for them.

## Impact

- `vendor/agentctl`: `Backend::skills` for Claude Code and OpenCode, with the process handling of the query for usage limits.
- `crates/splitty-agent`: `host/commands.rs` decides whom to ask and keeps the answers.
- `crates/splitty-gpui`: the lists of built-in commands and the recognition of reported ones.

**Architecture impact**: none in the model (no new component or relationship); `docs/architecture.md` describes the source of the commands.

## Decisions

- **ACL-1** (provisional, tbd): Claude Code is asked by starting it, not by reading its plugin folders. Their layout and the rules for what is enabled belong to Claude Code and change with it. The cost is a process of about a second.
- **ACL-2** (provisional, tbd): an answer counts for ten minutes per folder, or until the files the host can see, the list of installed plugins or the settings of the user change. An update of Claude Code can therefore take ten minutes to show. The alternative is to ask with every look at the files, once a minute.
- **ACL-3** (provisional, tbd): the query follows the telemetry setting of the user, unlike the one for usage limits, since Claude Code leaves out some commands without telemetry.
- Hooks that an administrator has put into every start of Claude Code run for a query too. That policy is not to be bypassed.
- The query runs only in the folder of a live conversation that Claude Code lists itself. It lists one only after the user has trusted the folder, so the settings of the project are already in effect there.
- The answer of OpenCode adds to the files and does not replace them: its service reads a folder after the first question about it and does not say when it is done.
