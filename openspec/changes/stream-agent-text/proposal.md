# Proposal: live text of agents, and their documented interfaces instead of our own guesses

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

- Second goal: where a CLI documents an interface for something that Splitty works out by itself today,
  sometimes from the screen or from internal files, use the documented one. See "What else the hooks could
  replace".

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
"Documented" means official documentation, "seen" means found in the installed program only, and "tried"
means run with a private home and a dummy model.

### Claude Code: hook `MessageDisplay` (documented, tried)

<https://code.claude.com/docs/en/hooks.md>

- Runs each time a batch of newly completed lines is ready while a message streams. So text comes line
  by line, not token by token.
- Input: `turn_id`, `message_id`, `index`, `final`, `delta` (only the new lines) and the common fields.
- For display only. It cannot block the message or change the record.
- Claude Code waits for the hook before it displays the batch, 10 seconds by default. After a timeout or an
  error it shows the original text.

**No settings file has to change.** The environment variable `CLAUDE_CODE_PLUGIN_DIRS` (documented in
<https://code.claude.com/docs/en/env-vars.md>, from 2.1.280 on, tried) names plugin folders, each loaded as by
`--plugin-dir`. The hooks of a plugin are merged with those of the user. Splitty sets the environment of its
shells, so an agent that the user starts by typing `claude` loads the plugin too.

What the trial showed, with a plain `claude` and nothing but the variable set:

| Question | Result |
|---|---|
| Does the text arrive completely? | Yes. The joined `delta`s were exactly the answer |
| How often? | About ten batches a second |
| What does it cost? | An answer of 30 lines took 2.60 s with a shell command as hook, 2.45 s without, 2.44 s with `async: true`. One run each on a busy machine, so only the magnitude counts |
| Does `message_id` name the message in the history? | No. It is neither the `uuid` nor the `message.id` of the record |
| Several folders? | Yes, separated by `:` (`;` on Windows). A folder that does not exist is ignored |
| An event name that Claude Code does not know? | Ignored, the other hooks of the plugin run |
| Does a hook see the environment of the terminal? | Yes. A variable that Splitty sets per pane reaches it |
| Does the screen show anything about the plugin? | Nothing noticeable |

Rules for the variable: **append to the user's value, never replace it.** The user's shell files can set it
after Splitty did, and the `env` block of the settings can too. Then the plugin is missing, and everything
has to work as without it.

**Older versions.** The documentation says that a build that does not know a hook event can open the session
with a warning dialog, `Unknown hook event "…" was ignored`. 2.1.358 showed none in the trial. No user may get
such a dialog because of Splitty. So find out which events each version knows, and name only those that every
version from 2.1.280 on knows without a complaint, or choose the folder by the version of the installed CLI.

Not a source: `--include-partial-messages` works in print mode only, the status line gets no text, and
the OpenTelemetry event carries the complete answer.

### Codex: app-server notifications (seen in its generated schema)

- `item/agentMessage/delta`, also `item/reasoning/summaryTextDelta`, `item/plan/delta` and
  `item/commandExecution/outputDelta`.
- `agentctl` already holds a read-only WebSocket to this service (`backends/codex.rs`), but uses only
  `thread/started`, `thread/status/changed` and `thread/name/updated`.
- Look for a way through the environment or an argument here as well, for hooks and for the connection.
- Only for threads that run in the service, and possibly only for clients that are subscribed to the
  thread. `thread/resume` may subscribe, but may also change something: check it before use.

### OpenCode: server-sent events (partly seen)

- `agentctl` already reads its event stream (`backends/opencode.rs`, `dispatch_sse_payload`), and handles
  `session.text.ended`. The name and form of the event for a piece of text have to be looked up.
- It has plugins, and the variables `OPENCODE_CONFIG_DIR`, `OPENCODE_CONFIG` and `OPENCODE_CONFIG_CONTENT`
  (seen). Check whether they add to the user's configuration or replace it. Only adding is acceptable.

### Antigravity: nothing usable known

- The program names an internal `StreamAgentStateUpdates` call and has the hooks `PreInvocation` and
  `PostInvocation`. None of them is a documented source of text. It stays block by block unless a
  documented one turns up. The two hooks may still help with the parts below. Look for a variable that adds
  a plugin or hooks.

### Fallback: the screen of the terminal

Splitty has the text of the screen. Reading the answer from it needs no support by the CLI, but lines
are wrapped, Markdown is already rendered, only the visible part is there, and a new version of the CLI
can break it. Consider it only where no source exists, and only if it can tell reliably that it fails.

## What else the hooks could replace

An earlier decision was to leave the agents' configuration alone, and so Splitty works many things out by
itself. With a plugin that only the environment of a Splitty terminal loads, that reason is gone. Check each
row: what do the documentation and a trial say, is it more reliable than today, what remains for sessions
without the plugin?

| What | How Splitty knows it today | Candidate |
|---|---|---|
| Which conversation a pane shows | Process tree, registry files, terminal title, comparing the screen with histories (`host/identity.rs`, `host/index.rs`) | `SessionStart` gives `session_id`, `transcript_path`, `cwd` and `source`, and the hook inherits a variable that names the pane (tried). That is an exact answer. No event for a changed session id is documented, so watch `/clear`, `/resume`, `claude attach` and background sessions |
| An agent has started and is ready | Process name and its arguments, then waiting for the input line on the screen (`agent/live.rs`) | `SessionStart` |
| Working, waiting or done | Terminal title and status sequence, including the text "1 shell still running" (`program_status.rs`) | `UserPromptSubmit`, `Stop`, `StopFailure`, `Notification`, and `Interrupt` (seen) |
| A question or an approval is open | Reading the screen | `PermissionRequest`, `Notification`, and `Elicitation` for MCP only. No event is documented for an ordinary question of the agent |
| Subagents and their state | Their records on disk | `SubagentStart`, `SubagentStop` |
| Output of background shells | Open files of the processes in `/proc`, Linux only (`host/activity.rs`) | Events of tools name the command. No event for background tasks is documented; `claude agents --json` may know them |
| Compaction, goal, model and effort | Text of the history | `PreCompact`, `PostCompact`, fields `model` and `effort` of the hooks |
| How full the context is | Only the used tokens; the size of the window is unknown | Hooks get `context_window` with `context_window_size`, also `model` and `effort` (documented; check which events carry them). The status line is not needed for it |
| Sending a message, taking it back, stopping | Typed into the terminal, checking the input line on the screen (`agent/typing.rs`) | Probably no replacement. Look once more for a documented way into a running session |

Rules for this part:

- Hooks are fine to use. They run beside the session and need not change anything in it. Prefer events that
  only report. Never answer an approval, block a tool or change a prompt.
- If the same can be had without a hook, equally reliable and documented, prefer that.
- Never write into the user's settings, and never replace the user's own hooks or plugins. Add only.
- The present way stays as the fallback for agents outside Splitty's shells, older versions and other
  machines without the plugin. Do not keep two ways where one of them is always enough.
- This is a second step. Live text first, then the rows with the largest gain, one change each. The first
  row is the most promising: it replaces the most guesswork.

## Suggested shape

1. **`agentctl`** gets an optional stream of live text per session: message id, position, text, end. One
   form for all backends; a backend without a source does not offer it.
2. **Claude Code:** a small plugin that ships with Splitty. Its hooks only pass their input on to the agent
   host, through a private socket of the user, and return at once (`async`, with `index` for the order).
   Splitty appends its folder to `CLAUDE_CODE_PLUGIN_DIRS` in the shells it starts, also on other machines.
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

1. **Cost of the hook.** The trial says it is small. Repeat it with long answers, several agents at once and
   the program that will really run, and compare with a hook that starts no process, if one is offered.
2. **Handlers.** `async` is documented for command hooks, but not for `MessageDisplay` by name. It worked in the
   trial. `http` handlers start no process: are they faster, and can they reach a private socket?
3. **Matching.** `message_id` is not in the record. What identifies the message then? The text, or
   `prompt_id` and the order. Check it also with tools between two texts and with subagents?
4. **Versions.** Since when does Claude Code know `MessageDisplay`? What do older ones show? See above.
5. **Codex.** Does an ordinary `codex` in a terminal run its thread in the service, and does a second
   read-only client get the pieces without changing the thread?
6. **Several windows** on one session, a desktop that connects in the middle of an answer, an interrupted
   answer, `/clear` and `/compact` while text streams.
7. **Nested agents.** The variable is inherited. An agent that starts another `claude` in a tool passes it on,
   and the events of the inner one must not appear as those of the pane.
8. **Privacy.** The text goes only to the same user on the same machine: private socket, checked peer,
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
