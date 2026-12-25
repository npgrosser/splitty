# Proposal: the chat shows an answer while it is written

## Why

The chat of a pane shows an answer block by block, because it reads the history that the CLI records, and a CLI records a block when it is complete. The terminal of the same pane shows the text while it is written. With long answers the chat looks as if nothing happened.

## What Changes

- While an agent writes, the chat shows the text it has so far. The recorded message takes its place without a jump, a double or a gap.
- **Claude Code** (2.1.280 or later) hands the text over through its documented hook `MessageDisplay`. A small plugin that ships with Splitty holds the hook. New terminals name the plugin in `CLAUDE_CODE_PLUGIN_DIRS`, after the folders that the user has there. Nothing is written into the user's settings.
- **Codex** and **OpenCode** send the text through the services that Splitty reads already.
- The agent host keeps the text in memory until the history has it. A desktop on another machine gets only what is new, not the whole answer each time.
- An agent, version, host or desktop without this works exactly as before: block by block.

Text reaches the chat about ten times a second, from Claude Code line by line.

## What stays outside

- **Antigravity.** No documented source of the text exists. It stays block by block.
- Text of subagents of Claude Code. Its hook does not report them.
- Reasoning, plans and the output of commands while they run.
- Remote macOS hosts, which have no chat.
- Terminals that run already. They get the text of Codex and OpenCode, and that of Claude Code once a new terminal is opened.
- Other uses of hooks: draft `agent-documented-evidence`.
- Hosting agents without a terminal. Terminal and chat remain two views of one ordinary session.

## Capabilities

### Modified Capabilities

- `agent-session-view`: text of an answer while it is written, its way to other machines, and that following an agent changes nothing in it.
- `terminal-sessions`: the plugin that new terminals offer to Claude Code.
- `access-control`: the private socket that takes the text.

## Impact

- `vendor/agentctl`: an optional stream of live text per session, for Codex and OpenCode.
- `crates/splitty-agent`: `host/writing.rs` and `host/writing/claude.rs` (store, match with the history, socket, question to Claude Code), the frame and the bridge.
- `crates/splitty-core`: the plugin, its offer and the variable for new terminals (`mux/effect_runner/claude_plugin.rs`).
- `crates/splitty-server`: the hidden command `splitty agent-text` that the hook runs.
- `crates/splitty-gpui`: the message that grows in the chat.
- No new dependency. No stored data changes.
