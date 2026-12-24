# Proposal: show the text of an agent while it is written

> Draft. Written to be picked up without other context. Check the findings again, look for a better
> way before building, then complete it with specs, design and tasks (`spec-driven`: it spans
> `vendor/agentctl`, the agent host, the bridge to other machines and the chat).

## Why

The chat of a pane shows an answer block by block, because it reads the history that the CLI records,
and a CLI records a block when it is complete. The terminal of the same pane shows the text while it is
written. With long answers the chat looks as if nothing happened.

## Goal

- While an agent writes, the chat shows the text it has so far. The recorded message takes its place
  without a jump, a double or a gap.
- The session stays the ordinary interactive one in the terminal. Terminal and chat remain two views of
  it, and the user can switch at any time.
- An agent, version or host without a source of live text works exactly as today.

Not a goal: hosting agents without a terminal through an SDK. That ends the switch between both views.

## How it works today

| Part | Where |
|---|---|
| Sessions, history, status, goal, usage | `vendor/agentctl` (`libagentctl`), read by the agent host |
| Agent host: builds a `Frame` with the whole view and sends it on each change | `crates/splitty-agent/src/host.rs` (`history`, `refresh_history`) |
| Way to another machine, frames without what the desktop already has | `crates/splitty-agent/src/bridge.rs`, `bridge/shared.rs`, `bridge/server.rs`; `crates/splitty-server/src/host/bridge/agents.rs` |
| Chat: messages, pending ones, working sign | `crates/splitty-gpui/src/workspace/agent.rs`, `agent/chat.rs` |
| Sending, stop, commands, questions | typed into the terminal, `agent/typing.rs` |
| Start of an agent from the menu | `crates/splitty-core/src/mux/effect_runner/agents.rs` |

The boundary to keep: what is known by session or service belongs into `agentctl`; what needs the
running terminal belongs into Splitty.

## Sources of live text

Checked on 2026-12-24 with Claude Code 2.1.358, Codex 0.179.0, OpenCode 2.0.29 and Antigravity 1.6.4.
"Documented" means official documentation, "seen" means found in the installed program only.

### Claude Code: hook `MessageDisplay` (documented)

<https://code.claude.com/docs/en/hooks.md>

- Runs each time a batch of newly completed lines is ready while a message streams. So text comes line
  by line, not token by token.
- Input: `turn_id`, `message_id`, `index`, `final`, `delta` (only the new lines) and the common fields.
- For display only. It cannot block the message or change the record.
- **Claude Code waits for the hook before it displays the batch**, 10 seconds by default. After a
  timeout or an error it shows the original text.
- A plugin can carry hooks, and `--plugin-dir` loads a plugin for one session. No change of the user's
  settings is needed for that.

Not a source: `--include-partial-messages` works in print mode only, the status line gets no text, and
the OpenTelemetry event carries the complete answer.

### Codex: app-server notifications (seen in its generated schema)

- `item/agentMessage/delta`, also `item/reasoning/summaryTextDelta`, `item/plan/delta` and
  `item/commandExecution/outputDelta`.
- `agentctl` already holds a read-only WebSocket to this service (`backends/codex.rs`), but uses only
  `thread/started`, `thread/status/changed` and `thread/name/updated`.
- Only for threads that run in the service, and possibly only for clients that are subscribed to the
  thread. `thread/resume` may subscribe, but may also change something: check it before use.

### OpenCode: server-sent events (partly seen)

- `agentctl` already reads its event stream (`backends/opencode.rs`, `dispatch_sse_payload`), and handles
  `session.text.ended`. The name and form of the event for a piece of text have to be looked up.

### Antigravity: nothing usable known

- The program names an internal `StreamAgentStateUpdates` call and has the hooks `PreInvocation` and
  `PostInvocation`. None of them is a documented source of text. It stays block by block unless a
  documented one turns up.

### Fallback: the screen of the terminal

Splitty has the text of the screen. Reading the answer from it needs no support by the CLI, but lines
are wrapped, Markdown is already rendered, only the visible part is there, and a new version of the CLI
can break it. Consider it only where no source exists, and only if it can tell reliably that it fails.

## Suggested shape

1. **`agentctl`** gets an optional stream of live text per session: message id, position, text, end. One
   form for all backends; a backend without a source does not offer it.
2. **Claude Code:** a small plugin whose hook only passes its input on to the agent host, through a
   private socket of the user, and returns at once. Splitty adds `--plugin-dir` when it starts the agent
   itself.
3. **Agent host:** keeps the live text of the shown session in a bounded buffer and announces the ability
   in its frames, so that older hosts and desktops go on as before.
4. **Bridge:** live text travels as small messages of its own, never as whole frames. A frame holds the
   whole view and is far too large for several updates a second.
5. **Chat:** a provisional message at the end that grows. When the history has the message, it replaces
   the provisional one by its id, or by its text where the ids differ. It must not disturb scrolling,
   selection or an open disclosure, and must survive a switch to the terminal and back.

A sensible order: Claude Code as an experiment (step 2 with a log file as receiver), then the common
form with OpenCode or Codex as the second source, then the bridge and the chat.

## To find out first

1. **Delay of the hook.** Measure what a batch costs in a real session, with a hook that starts a process
   and, if the documentation offers it, with one that starts none (for example HTTP). Above a few
   milliseconds the terminal gets slower for everybody. This decides whether the way is usable at all.
2. **Agents started by hand.** `claude` typed into a shell gets no `--plugin-dir`. Possible: such sessions
   stay block by block, or the user installs the plugin once on request. Never change a user's settings
   without being asked.
3. **Matching.** Does `message_id` of the hook appear in the recorded history? If not, what identifies the
   message, also with tools between two texts and with subagents?
4. **Versions.** Since when does Claude Code know the hook, and what do older ones do with a plugin that
   names it?
5. **Codex.** Does an ordinary `codex` in a terminal run its thread in the service, and does a second
   read-only client get the pieces without changing the thread?
6. **Several windows** on one session, a desktop that connects in the middle of an answer, an interrupted
   answer, `/clear` and `/compact` while text streams.
7. **Privacy.** The text goes only to the same user on the same machine: private socket, checked peer,
   nothing on disk, nothing in logs.

Something better is welcome. Worth another look: newer documented interfaces of the four CLIs, and
whether one of them offers a second, read-only client for a running terminal session.

## Rules for the work

- Read `AGENTS.md`, `docs/working-together.md` and `docs/agent-sessions.md` first. The current behavior is
  specified in `openspec/specs/agent-session-view` and in the open change `agent-work-in-sight`.
- Try things with a private home and a dummy model. Never touch running sessions, sockets, settings or
  services of the user.
- `vendor/agentctl` is a snapshot with local extensions, listed in its `README.md`. Add new ones there.
- Building the desktop app needs Rust 1.100 or later. Check Windows and macOS too, Linux alone does not
  show every break.

## Architecture impact

Probably a new channel between the agent host and the desktop, and for Claude Code a plugin that ships
with Splitty. To be determined with the design.
