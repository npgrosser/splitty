# Managed terminal jobs

`splitty run` starts a program in a terminal owned by the Splitty server. You and an
agent can read the same output, and the program continues when the invoking CLI or
Claude Code exits. It requires a running Splitty server with `managed-jobs-v1` support.

## Start and observe

For a concise, version-matched guide, run `splitty agent guide`. It works offline,
including with an unavailable/revoked scoped socket, and makes no configuration or
credential reads. `splitty agent guide --json` returns `{version, guide}`. It is
local documentation, not proof that a server supports jobs or grants access.
To give an agent a reusable entry point, [export a skill](cli.md#visible-background-jobs-for-agents)
with `splitty agent skill`.

Inside an ordinary Splitty pane:

```sh
splitty run --tab --background --name backend --cwd ./backend --json -- npm run dev
splitty jobs --json
splitty inspect <job-id> --json
splitty wait <job-id> --timeout 10m --json
splitty logs <job-id> --tail 100 --json
splitty logs <job-id> --since <nextCursor> --wait 5s --json
splitty stop <job-id> --json
splitty forget <job-id> --json
```

Use the `jobId` returned by `run`; the response also includes the screen, pane and
session IDs. A successful start means the program was spawned, not that its service
is ready. `inspect` reports `starting`, `running`, `stopping`, `exited`, `failed` or
`interrupted`, with an actual exit code or signal when known. While the program runs, the
record also has its `processId`. `title` is the last title that it set for its window, and
`programStatus` what it reports about its state.

- Placement defaults to a **new screen**. `--tab` adds a tab in the source pane's
  group; `--split left|right|above|below` adds a split. All preserve your focus.
- Tab/split targeting uses explicit `--screen`/`--pane`, an agent grant's anchor,
  or the ordinary pane's environment. It never chooses the globally active pane.
  Floating anchors are not supported yet.
- Codex runs the commands of all its terminals in one background service, whose
  environment is that of the terminal which started it. For Codex the CLI therefore
  looks for the pane that shows the calling conversation. If it finds none,
  `--tab` and `--split` fail and ask for `--screen` and `--pane`.
- Cwd defaults to the CLI's current directory. Relative paths are resolved there;
  `~/x` is below your home directory. The directory must exist on the server. For a job
  on another machine see [Jobs on a host](#jobs-on-a-host).
- Arguments after `--` are literal. There is no implicit login shell or startup
  command injection. Shell syntax is explicit: `-- sh -lc 'your pipeline'`.
  PATH and environment come from the server, not the invoking shell's virtualenv.
  For a program that only your shell finds, pass its `PATH` on:
  `splitty run -- env "PATH=$PATH" npm run dev`.
- `--request-id <UUID>` makes retries refer to one launch attempt. Transport errors
  after sending a launch report that ID and an unknown outcome. Retry with the same
  ID and arguments, or list existing jobs; do not blindly start a new copy.
- `input <job-id>` reads up to 16 KiB of UTF-8 from stdin, unchanged. It neither
  interprets backslash escapes nor appends Enter. For example:
  `printf 'hello\n' | splitty input <job-id> --json`.
  Input is a terminal byte stream: an I/O error can follow a written prefix. A full
  input buffer fails promptly instead of blocking revocation; input is not retried
  automatically. Use `run` for a tracked, idempotent process launch.

## Wait for a program

`splitty wait <job-id>` returns as soon as the program has finished its work, needs
somebody or has ended. It works for agents, which stay open after a turn, as well as for
a build or a test run.

```sh
splitty wait <job-id> --json
splitty wait <job-id> --since <cursor> --timeout 10m --json
```

The answer is the job's record with an `outcome` and a `cursor`. The exit status says
whether somebody has to act:

| `outcome` | Exit status | |
| --- | --- | --- |
| `done` | 0 | The program reports its work as done |
| `ended` | 0 or 4 | It ended. 0 only for exit code 0 |
| `blocked` | 3 | It waits for somebody. `programStatus` has the `kind` and the message |
| `idle` | 3 | It stands at its prompt without a result, for example after a cancelled turn |
| `error` | 4 | It reports a failure and still runs |
| `timeout` | 124 | The time of `--timeout` is over, and the program goes on |

The states come from the program itself, which reports them to its terminal with the
[Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status).
Claude Code and Codex do so without any setup. Of a program that does not, only the end
is known. A state counts once it has stood for a second, `idle` after 15 seconds, so a
short pause at the start or between two queued messages does not end a wait.

Without `--timeout` a wait has no limit. It goes on after a restart of the daemon and ends
when nobody reads its output any more. To wait for the answer to a follow-up, pass the
`cursor` of the last answer with `--since`. The known outcome is skipped then, and a turn
that was over before the wait began is not missed. One call waits for one job. For
several jobs start several, for example in the background of a shell.

## Which agent runs in a job

`jobs`, `inspect` and `wait` name the conversation in a job's terminal as `agent`, such as
`claude:<session-id>` or `codex:<thread-id>`. That is the address that
[`splitty agentctl`](cli.md#messages-between-agent-tools) takes. It follows the terminal,
also when another conversation is opened there. The CLI reads it from the records of the
agents on its own machine and shows it only if it is certain. It can be missing just after
the start, and for a Codex with full access until its conversation has a name.

`startedFrom` names where a job was started from, as far as the CLI knows: the pane as
`paneId` and the calling agent as `agent`. It is a label for you and for other agents.
It gives no access and is not checked. Jobs started under an agent grant have `createdBy`
instead, and a grant that you give a job does not see where it came from.

## Jobs on a host

`run`, `jobs`, `inspect`, `wait`, `logs`, `input`, `stop` and `forget` take
`--host <target>` and then act on the Splitty of that machine. The target is an SSH alias
or `user@host[:port]`, as in a [remote screen](remote.md).

```sh
splitty run --host vm1 --cwd '~/app' --json -- codex 'Fix the export'
splitty wait <job-id> --host vm1 --json
splitty logs <job-id> --host vm1 --tail 100 --json
```

The job belongs to the daemon of the host. It runs on when your computer is switched off,
and its terminal is on a Screen of that host in the window.

- Without `--cwd` it starts in the home directory on the host, and a relative path is
  below it. The folder you are in has no meaning there.
- Arguments arrive unchanged, whatever they hold. One command can have about 120 KiB, so
  put a longer text into a file on the host.
- `run` starts the daemon of the host if none runs. The other commands report that there
  is none.
- Splitty uses your `ssh` with its configuration, without a prompt. The host needs a login
  with a key, and a Splitty: opening it in the window once installs one. `--host` installs
  and updates nothing. Every error names the host and what to do.
- `wait` connects again for 30 seconds after the connection breaks. If that happens during
  a launch, the error has the `requestId` and the code `connection_lost`. Repeat the launch
  with that `--request-id`, which never starts a second job.
- `agent` in the record is the address on the host. `splitty agentctl` reaches only agents
  on the machine where it runs.

It is not available under an agent grant, which covers jobs of this machine only.

## Output and lifetime

Log reads do not consume or resize the terminal. Text mode strips terminal controls
incrementally, preserves printable Unicode and normalizes newlines; it is a log
transcript, not a reconstructed fullscreen TUI. `--format raw --json` returns exact
PTY bytes as base64. Raw and text cursors are not interchangeable.

The default read is the last 100 text lines, capped at 64 KiB. `--limit` allows at
most 256 KiB (text needs at least 4 bytes); `--tail` allows at most 10000 lines and
cannot be combined with `--since`. `--tail 0` obtains an end cursor. `--wait` accepts
seconds or milliseconds, up to 30 seconds. `hasMore` indicates another available
page; `lostBytes` reports output overwritten since a cursor. Each job retains bounded
raw and text rings, 1 MiB each by default, controlled by `SPLITTY_SCROLLBACK_SIZE` on
the server. `outputComplete` is separate from process exit, so keep reading final
bytes even after `state` becomes `exited`.

Stopping leaves the pane and output available. It sends TERM to the owned launch
process group, then KILL after a three-second grace period if needed, and confirms
termination. This does not contain deliberately daemonized/escaped processes.
`forget` removes an ended, fully drained job's pane/output; its request ID remains a
deduplication tombstone until that server incarnation ends.

A Claude restart leaves the job running. Closing Splitty itself leaves jobs running
only when its backend is a **daemon**. An embedded backend ends with its app. A daemon
restart (`daemon stop`, `daemon restart`, an update, a crash) leaves the job's process
running in its session keeper: the next daemon adopts it, the job stays `running` under
your control, and its retained output is readable again (cursors from before the
restart are invalid). Its agent grant does not survive. A job whose process ended with
the daemon (`daemon stop --end-sessions`, a reboot) is never replayed and gets no
replacement shell: it is `interrupted` and reports unavailable old output. Use a new
`run` to deliberately start work again.

## Give Claude access to its own jobs

Provision from your ordinary owner terminal, preferably inside the Splitty pane
beside which you want agent tabs/splits:

```sh
splitty agent create --name claude --json
splitty agent exec <agent-id> -- claude
```

The invoked CLI's directory is included in the client's PATH, so an agent launched
this way can use `splitty agent guide` by name even when you invoked `agent exec`
through an absolute CLI path. The selected grant remains its only control socket.

The grant remembers that pane as a placement anchor. Outside a Splitty pane you can
provide `--screen` and `--pane` explicitly, or leave the grant unanchored and create
new screens. After exiting Claude, run the same `agent exec` command to resume the
grant and find its jobs. Grant IDs and socket paths are not bearer credentials.

The restricted socket can start jobs, list/read/control its own jobs, and place them
beside its approved anchor. It cannot read or type into the anchor, inspect the whole
workspace, administer grants, mint credentials or reach settings/SSH APIs. Knowing a
pane ID, sharing a directory or choosing an owner label grants no authority.

From the ordinary owner terminal:

```sh
splitty agent list --json
splitty agent reclaim --job <job-id> --json
splitty agent assign <other-agent-id> --job <job-id> --json
splitty agent revoke <agent-id> --json
```

Reclaim before using an agent-owned terminal for privileged manual work. Transfer and
revocation invalidate queued access and wake pending log reads; the process keeps
running. All clients using one grant share its jobs. Grants expire with the server,
not with Claude; after a server restart create a new grant and explicitly assign any
retained job records you want it to inspect. An agent under a grant can wait for its jobs
like you, but sees no `agent` addresses.

**Boundary:** these are server-enforced API scopes, not an OS sandbox. Unrestricted
processes of your Unix user can still use the owner socket or read its token file.
Jobs execute as the server user and do not inherit Claude's sandbox. Allowing a
generic `splitty run` is allowing its requested program to execute, not a read-only
permission. See [SECURITY.md](../SECURITY.md).

To request Splitty for a specific task, tell the agent:

> Run this task in Splitty. First read `splitty agent guide`.

You can also name a category in your project instructions, for example development
servers. Routine commands and unrelated tasks keep using the agent's usual tools.

The integration does not automatically redirect Claude's built-in background tools.
MCP and automatic Claude Agent Teams adapters are follow-ups on the same API.

## Limits and platform support

New terminals and managed jobs can find the available CLI beside their backend via
PATH, including a version-specific Windows/WSL backend directory. Supported Bash/Zsh
integration preserves that entry after startup files reset PATH. `agent exec` also
makes its invoked CLI available by name to the launched client. These are child-only
environment changes: no `~/.local/bin` install or shell-config edits are made, and
existing terminals need reopening under the updated backend. The app's packages
carry the `splitty` command beside the app executable, which is not a CLI itself;
a build without it beside the executable needs the command installed separately.
Other shells retain control of their own startup PATH.

There are at most 16 active/draining jobs per grant, 64 globally, 4096 retained job
records/tombstones per server incarnation, 64 live grants, 8 pending readers per
grant/128 globally and 16 waits per grant/128 globally. Limits fail explicitly without evicting live jobs. CLI responses
are bounded to 16 MiB and have a 35-second transport deadline. JSON success/errors
occupy one stdout object; diagnostics go to stderr. Exit codes: 0 for successful
control, 1 for failed operations, 2 for usage errors. `inspect` itself exits 0 even
when the inspected program failed. Only `wait` reports the outcome in its status.

Linux and macOS use their local Unix server. Windows local processes run inside WSL.
An embedded Windows backend ends with the app; the CLI does not change that hosting
policy.
