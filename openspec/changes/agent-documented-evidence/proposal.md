# Proposal: documented interfaces of the agents instead of our own guesses

> Draft. Collected with `stream-agent-text`, which brought the plugin that Splitty's terminals offer to
> Claude Code. Check each row again before building.

## Why

Splitty works out by itself, sometimes from the screen or from internal files, several things that the CLIs
could state. Where a CLI documents an interface for one of them, that interface is more reliable.

## What exists

- Splitty has a plugin for Claude Code with one hook, `MessageDisplay`. Its command hands the input of the hook
  to every agent host of the user over a private socket (`host/writing/claude.rs`). Another event needs
  another entry in the plugin and a reader in the host.
- The host offers the plugin only while Claude Code accepts it. With the policy `disableSideloadFlags`,
  Claude Code does not start while `CLAUDE_CODE_PLUGIN_DIRS` has a value.
- The variable exists from Claude Code 2.1.280 on. Every event in the plugin has to be known to that version,
  because an unknown name in a settings file opens a warning dialog in some versions. The change log names
  the version of each event.
- Hooks name their session, so a nested `claude` is told apart without any variable of the pane.

## What the hooks could replace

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
- Take the rows with the largest gain first, one change each. The first row is the most promising: it
  replaces the most guesswork.

## Architecture impact

Probably none beyond `splitty.agent.agent_host`. To be determined with the design.
