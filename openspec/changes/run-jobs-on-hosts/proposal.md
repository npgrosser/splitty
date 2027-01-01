# Proposal

## Why

A job runs in the daemon of a host as well as in the local one, survives the client there and appears in the host's Screens. But only a command typed on that host can start it, wait for it or read its output. A caller on another machine has to log in with `ssh`, find the right `splitty` there and quote the program for a second shell.

## What Changes

- `run`, `jobs`, `inspect`, `wait`, `logs`, `input`, `stop` and `forget` take `--host <[user@]host[:port]>`. The command then runs on that host, against the daemon there, and prints what it would print there.
- `run --host` starts the host's daemon when none is running, as opening a host in the window does. The other commands only ask a daemon that runs.
- The command uses the Splitty that is installed on the host. It installs, updates and ends nothing.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `cli`: the option, what it means for each command, its errors.
- `access-control`: what the CLI sends to a host, and that a grant reaches none.
- `remote-hosts`: the CLI as a second user of the installed server.

## Impact

`splitty-server` (the CLI, and the relationship to `splitty-remote` that the hub already has), `splitty-remote` (a command whose output is not collected in memory), the guides, `docs/remote.md`. Hosts need a Splitty that knows the command; the CLI names the version when it does not. No change of a protocol, and no new route on the control socket.

Out of scope: installing or updating a host from the CLI (the window does that), messages to agents on other machines (`splitty agentctl` stays local), copying files, and showing a host's jobs in the local list. Passwords and questions of SSH are out of scope too: the command needs a login that asks nothing.
