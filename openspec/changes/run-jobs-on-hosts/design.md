# Design

## Context

The job commands talk to the control socket of a server on the same machine. A host has a server of its own, installed by the desktop, with a daemon that keeps its sessions. Only the hub of a window reaches it, over an SSH exec stream whose requests are limited to what a window may do. The control socket deliberately has no route to a host: a process in a pane gets no access to other machines from Splitty.

A user's process can run `ssh` itself, with the same configuration and keys. So a command line that does it for a job adds convenience, not authority.

## Goals / Non-Goals

**Goals:** The job commands work on a host as they do locally, with the same results, statuses and errors. Nothing has to be quoted by hand. A lost connection never starts a program twice.

**Non-Goals:** Installing, updating or migrating hosts from the command line. A list over several machines. Messages to agents on hosts. Password prompts.

## Decisions

### D1: The host's own CLI does the work

`splitty <command> --host <target> …` finds the host's server as the hub does, without a payload to install, and runs the same command there. Everything that depends on the machine is then right by itself: the control socket, paths, the address of an agent, a daemon of another version.

The alternative was a tunnel to the host's control socket or the native bridge. Both would make this CLI speak to daemons of other versions. The bridge has the hub's catalog of operations, which would have to grow for it, and the address of an agent can only be found on the host.

### D2: The command line is built from the parsed command

The CLI writes the host's command from what it parsed, with every option in its `--name=value` form, instead of passing its own arguments on. So nothing depends on where `--host` stood, the request ID can be chosen before the connection starts, and the folder is resolved against the home directory that the probe reported. A test parses the result again and compares it, so a new option cannot be forgotten.

Each value is quoted like every value that Splitty sends to a host. A login shell of the csh family cannot hold a line break in quotes, and prompts for agents have many. Values are therefore encoded for `printf %b` first, and a constant script decodes them before it runs the command. A command of more than 120 KiB is refused: the host's shell gets it as one argument, which Linux limits to 128 KiB.

### D3: One answer

The output of the host's command is collected, up to 16 MiB like an answer of the local server, and printed once the status is known. A connection that breaks halfway thus leaves one error and no half result. An answer counts only if it belongs to the request: the job or the request ID that it names is the requested one, and the exit status is the one that its outcome has. The answers to `logs` and `input` name no job in any version. A failure counts only with a code and a status other than 0. After anything else nobody knows what the command did, and the error says so. Its error output is passed on afterwards. `ssh` uses status 255 for its own failures, which no job command returns.

`input` reads its text before it connects. A text that is too long or not UTF-8 thus fails as it does without `--host`.

### D4: The daemon of the host

`run` uses the handshake with `--ensure-daemon`, as opening the host does, unless the probe has already seen a daemon. The others change nothing on a host where nothing runs.

### D5: Waiting

`wait` runs on the host and waits there. When its connection breaks, the local command connects again with the same cursor, for 30 seconds, and counts `--timeout` on. All other commands report the loss. A launch names its request ID, and repeating it with that ID is safe.

Ending the local command ends `ssh`. The command on the host notices that nobody reads its output and ends as well.

### D6: No starter

A job started with `--host` has no `startedFrom`. The pane and the agent's address belong to another machine, and nobody on the host could use them.

## Architecture impact

`architecture/server.c4`: relationships from `cli` to `splitty.remote.ssh`, `install` and `handshake`, and the description of `cli`. `docs/architecture.md`: CLI Flow. `docs/remote.md` and the guides describe the option.

## Risks / Trade-offs

- Each command opens two or three SSH connections, because the connections to hosts share none. For a wait this does not matter; a loop over `inspect` would be slow.
- The host needs a Splitty that knows the command. After an update of the local one, `wait` works only once the host has been opened in the window. The error says so.
- A host's shell profile that prints something would spoil a JSON answer. The handshake has the same condition.

## Migration Plan

None. Older versions reject `--host` as an unknown option.

## Provisional decisions

- RJH-1 (provisional, tbd) 2027-01-01. `--host` installs and updates nothing. An update ends a daemon's connections, which the window asks about first.
- RJH-2 (provisional, tbd) 2027-01-01. `run --host` starts the host's daemon without asking, like opening the host.
- RJH-3 (provisional, tbd) 2027-01-01. Without `--cwd` a job starts in the host's home directory. Mapping the local folder to one on the host would be a guess.
