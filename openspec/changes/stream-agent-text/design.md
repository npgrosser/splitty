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

Because of the policy above, a new terminal names the plugin only after a recent yes from the Claude Code that
is installed now. A host runs `claude agents --json` with the variable set: at its start, every 30 minutes (the
interval at which Claude Code reads its policy) and within a minute after the program has changed.

- Only a yes makes or renews an offer. A refusal, no answer within 20 s, a program that does not start and a
  missing program withdraw it.
- The offer is the file `claude-plugin.json` beside the plugin's folder. It names the time of the question, the
  program and its identity (resolved path, size, time of change). Whoever starts a terminal checks all of it.
  After 65 minutes without a renewal, or once the program has changed, the offer is gone, so a host that has
  ended leaves nothing behind.
- The time is that of the boot, which goes on during sleep (`CLOCK_BOOTTIME`, on macOS `CLOCK_MONOTONIC`), with
  the ID of the boot. No change of the clock revives an offer or puts off a question.
- The offer is for the program that said yes. Two installations can answer differently. Where Splitty starts a
  program in place of a shell, from the launcher or as a managed job, the variable is named only if that is an
  absolute path to this very program. Every other job gets none, whatever its name, so one that starts `claude`
  indirectly shows its answers block by block.
- Hosts ask one after the other, each with a file lock for the whole question. An answer is therefore never
  older than the one before it, and a late yes cannot undo a newer no. Without the lock nothing is offered. A
  link in its place is not followed.
- The folder is named only while it holds exactly the two files of the plugin and no link leads out of it.
  A withdrawal removes these files and then empty folders, never anything else.

A policy that arrives after a terminal was opened stops the next `claude` in that terminal. Its message names
the variable. New terminals leave the plugin out from the next question on, at most 30 minutes later. A shell
that finds another `claude` than the host did is not covered.

*Alternative:* read the policy files. Their places and the ways in which they are combined are not documented
completely, and one missed place would leave the user without Claude Code.

### SAT-3 The host keeps a message until the history has it

`host/writing.rs` keeps pieces by position, in memory only: at most 256 KiB and 10,000 pieces for a message, 8
messages for a session and 64 sessions. A message ends at the first text that does not fit. Sessions without a
chat and without text of Claude Code are let go. A chat that rests still counts: it keeps what the history lacks. A frame carries in `writing` what its history lacks.

Three rules decide, and none of them compares the times of a record and of a piece of the same turn:

1. An agent writes one message at a time, and the records come in the same order. As soon as the history has
   something of a message, every earlier one is over. Not before: Claude Code records an answer in front of a tool
   only after the tool, when the next message can have begun.
   The hooks of Claude Code can arrive in any order, and nothing in their input orders two messages of a turn.
   Claude Code starts them in the order in which it writes, so `splitty agent-text` sends the start time of its
   hook's process along, as the system recorded it. A message keeps this place whenever it arrives and whichever
   host reports it. The streams of Codex and OpenCode are in order. Linux gives the start time in steps of 10 ms.
   That suffices: between two messages of one session lies a request to the model, so their hooks never start
   within one step. The hooks of one message can, but its pieces have a position.
2. A message belongs to a turn. The hook of Claude Code names it in `prompt_id`, which is the `promptId` of the
   history, and Codex in `turnId`. As soon as the history has gone on to another turn, the message is over: the
   history has it or never will. If the turn itself is no longer on the page, a later record shows the same.
3. The history has a message if an entry has its ID (Codex, OpenCode), or if the texts of its turn contain it
   (Claude Code, which records each block of text under an ID of its own). A message can begin with any text of
   its turn, and the place that leaves the least counts, because an earlier message of the turn can have the
   same words. If its beginning is unknown, it begins at a line of the first text.

A doubt is decided for the record: a text can disappear a moment before its record is there, and does not stay
or appear twice. An answer of Codex that was interrupted stays until the next prompt.

One exception remains visible: the pieces of two blocks of one message arrive without a mark between them, so
the end of the first and the beginning of the second stand on one line until the record arrives, up to a
second.

*Alternative:* compare the time of a record with that of the pieces, within tolerances. An earlier version did.
Two prompts within one second and equal words in two turns broke it.

The third rule is one function (`splitty_agent::settle`), which the desktop also uses for SAT-7.

### SAT-4 Codex threads are rejoined only while a chat shows them

The adapter first makes sure that the thread is loaded, since `thread/resume` would load another one. It
answers no request on that connection. All chats of a session share it, and it ends with the last one that is in
sight: a chat that rests releases it. On return the chat shows the text it had until the adapter sends some. That
text takes the place of the old one in one step, because what was written during the rest is unknown. Codex sends
the whole message. The same holds for OpenCode, which sends only what is new: there a chat that comes back in the
middle of an answer then lacks the beginning ("…") until the record arrives.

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

The growing text is a message at the end of the history, without a time. It is never folded. Block by block, its
recorded successors take over the parsed text and stay unfolded, so selection, scroll position and height
survive the change. The desktop finds these successors by the text it shows, and always takes the beginning as
possibly missing, because the host can have left it out. A wrong match only leaves a message unfolded. Whoever reads the end follows it, and whoever reads further up stays there.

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
| A host hangs | The hook ends after 2 s and has reached the others meanwhile. It is asynchronous, so the agent does not wait. The start of another host does not wait either |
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
