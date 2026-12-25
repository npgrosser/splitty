# Design

## Context

The chat reads the history that a CLI records. A block of text is recorded when it is complete, so a long
answer appears late and at once. Each CLI has a documented source for the text before that. The trials below
used the real programs in private homes with a model that answers slowly.

| CLI | Source | Granularity |
| --- | --- | --- |
| Claude Code 2.1.280, 2.1.300, 2.1.358 | hook `MessageDisplay` with `session_id`, `message_id`, `index`, `final`, `delta` | complete lines |
| Codex 0.179.0 | app server: `item/agentMessage/delta` of a thread that the client has rejoined | a few characters |
| OpenCode 2.0.29 | event stream: `session.text.started`, `.delta`, `.ended` | a few characters |
| Antigravity | none documented | – |

What the trials showed about Claude Code:

- `CLAUDE_CODE_PLUGIN_DIRS` loads a plugin without a question, a trace in the settings or a change to the
  tools and the system prompt that the model receives. Every version that reads the variable knows the hook.
- With the managed policy `disableSideloadFlags` Claude Code exits at its start as soon as the variable has a
  value, even one that names a missing folder. An empty value is harmless.
- The hook follows `/clear`, background sessions and `claude attach`. A `claude` that runs inside another one
  reports a session of its own. Subagents report nothing.
- An answer that the user interrupts has no piece with `final`. The history records what there was.
- The hook program needs about 5 ms of processor time per batch of lines, 5 % of a core for an agent that
  writes without a pause. The length of an answer does not change, with one agent or with four.

About Codex: rejoining a loaded thread with `thread/resume` and `excludeTurns` adds a silent client. Approvals
stay in the terminal, settings stay as they are, and nothing changes when the client leaves. A client that
joins late gets the text so far. The history never records an answer that was interrupted.

## Goals / Non-Goals

**Goals:** text in the chat while it is written, for local agents, WSL and SSH hosts. No double, no gap and no
jump when the record arrives. Nothing on disk, nothing in a log, nothing changed in the agent.

**Non-Goals:** other uses of hooks, reasoning, output of running tools, text of subagents.

## Decisions

### SAT-1 A plugin named by the environment

Splitty's plugin holds one asynchronous command hook, `splitty agent-text`. The server appends its folder to
`CLAUDE_CODE_PLUGIN_DIRS` of a new terminal, after the folders of the user. The hook program reads its input,
writes it to the sockets of the hosts and ends. It prints nothing and cannot fail, because the answer of this
hook could change what Claude Code displays.

*Alternatives:* an entry in the user's settings, which Splitty never touches. A hook of the type `http`, which
needs a TCP listener that cannot check its peer. A hook of the type `mcp_tool`, which adds a tool to the model.
The status line, which belongs to the user. Reading the screen, which guesses. A mod, which sits in the path
of the request to the model.

### SAT-2 Claude Code is asked first

Because of the policy above, a host runs `claude agents --json` with the variable set, once at its start and
then every 30 minutes, the interval at which Claude Code reads its policy. The plugin's folder exists only
after a success, and only then new terminals name it, unless `agents.enabled` is off. A refusal removes the
folder. No answer within 20 s changes nothing.

A policy that arrives after a terminal was opened stops the next `claude` in that terminal. Its message names
the variable. A new terminal works.

*Alternative:* read the policy files. Their places and the ways in which they are combined are not documented
completely, and one missed place would leave the user without Claude Code.

### SAT-3 The host keeps the text until the history has it

`host/writing.rs` keeps pieces by position, in memory only: at most 256 KiB for a message, 8 messages for a
session and 64 sessions. A frame carries what its history lacks (`writing`).

Codex and OpenCode name the message in the history by the same ID. Claude Code records each block of text
under another ID, so there the text decides: entries that are not older than the message, in order, each
consumes its text from the front. The record can be ahead of the pieces or behind them. What is recorded
clearly after the end of a message shows that it is over, so no text can stay for ever.

One exception remains visible: the pieces of two blocks of one message arrive without a mark between them, so
the end of the first and the beginning of the second stand on one line until the record arrives, up to a
second.

### SAT-4 Codex threads are rejoined only while a chat shows them

The adapter first makes sure that the thread is loaded, since `thread/resume` would load another one. It
answers no request on that connection. All chats of a session share it, and it ends with the last one.

*Alternative:* the experimental raw events, which need a flag at the start of the CLI.

### SAT-5 Updates append

`Output::Writing` carries for each message the number of bytes that the desktop has and the text after them.
A repeated update changes nothing. One that does not continue the text ends the subscription, and the desktop
connects anew. Every connection starts with a complete frame, which replaces whatever a chat still shows from
an earlier one. Updates are at least 100 ms apart.

### SAT-6 The daemon keeps the text for the next connection

On an SSH host the agent host lives as long as the connection. The hook reports a piece once, so a new host
would lack the beginning of an answer. The daemon therefore also takes pieces, and a new host asks the other
sockets of the user for what they have before it serves its first chat, for at most 300 ms each. If nobody has the beginning, the chat shows "…" in front of the text.
Codex and OpenCode need this only partly: Codex repeats the text for a late client, OpenCode does not.

### SAT-7 The desktop shows an ordinary message

The growing text is a message at the end of the history, without a time. It is never folded, and its
recorded successor takes over the parsed text and stays unfolded, so selection, scroll position and height
survive the change. Whoever reads the end follows it, and whoever reads further up stays there.

## Compatibility

| Combination | Result |
| --- | --- |
| Older desktop, new host | The desktop does not announce `writing`. The host sends frames as before |
| New desktop, older host | The host ignores the announcement and sends no `writing` |
| Claude Code before 2.1.280, a policy, no `claude` | No text, block by block |
| Terminals from before the update | No text from Claude Code until a new terminal is opened |
| A shell profile that sets the variable itself | No text from Claude Code |
| macOS desktop | Same code as Linux |
| Remote macOS host | No chat, as before |

## Failure modes

| Failure | Result |
| --- | --- |
| No host runs | The hook finds no socket and ends |
| A host hangs | The hook ends after 2 s. It is asynchronous, so the agent does not wait |
| A piece is lost | The text ends at the gap until the record arrives |
| The host crashes | Its socket is dead, and the next host removes it |
| Codex or OpenCode ends the stream | Asked again after 5 s |

## Risks

- Text of all Claude Code sessions in Splitty's terminals reaches each host of the user, whether a chat shows
  it or not. It stays in memory of processes that can read the histories anyway.
- The CLIs can change their interfaces. A field that is missing or renamed means no text, never a wrong one.

## Architecture impact

- New relationships: `splitty.agent.agent_host` to `splitty.core.keeper` (private directory and peer check) and
  to `splitty.core.config` (run directory), `splitty.agent.agent_api` to `agent_host` (command of the hook,
  store of the daemon), and `splitty.core.effect_runner` to `config` (folder of the plugin, `agents.enabled`).
- `docs/architecture.md`: a paragraph in the section on agents and two rows in the listener inventory.

## Provisional decisions

2026-12-25, open to the maintainer's feedback: SAT-2 (ask Claude Code before offering the plugin), SAT-4
(rejoin a loaded Codex thread), SAT-6 (the daemon keeps the text) and SAT-7 (a message that was read while it
was written stays unfolded).
