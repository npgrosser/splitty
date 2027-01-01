# Proposal

## Why

`splitty run` starts an agent or another program in a terminal and returns at once. Nothing tells the caller when that program has finished its work or needs an answer: an interactive agent does not end by itself, so callers read logs in a loop. Splitty already knows the state, because agents report it to their terminal. The record of a job also lacks two things that only Splitty can tell: how to reach the agent that runs in it, and who started it.

## What Changes

- `splitty wait <job-id>` returns when the program of a job has finished its turn, needs an answer, has failed or has ended. It works for plain programs as well, whose end it reports. `--since` takes the cursor of an earlier answer, so that a follow-up is not mistaken for the turn before it, and `--timeout` limits the wait.
- A job's record shows the program's status, its title and its process, and names where the job was started from: the pane and the agent's address.
- `inspect`, `jobs` and `wait` name the conversation of the agent in the job's terminal with the address that `splitty agentctl` takes.
- Codex reports the conversation in its terminal for managed jobs too, as it does in ordinary terminals.
- A job that Codex starts goes beside the terminal that shows the conversation. Codex runs its commands in a service that all its terminals share, whose environment names the pane that started the service.
- The built-in guide describes these tools. It prescribes no way of working.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `managed-jobs`: waiting for a job, cursors of its status, what a record says about its program and its starter, the limit of waits.
- `control-api`: the wait endpoint, its capability, the bounds of the new launch field, the process of a session in the mux state.
- `access-control`: a grant may wait for its own jobs and cannot claim a starter.
- `cli`: `wait`, its exit statuses, the agent of a job, the pane of a Codex caller, the guide.
- `agent-session-view`: a managed job's terminal gets a Codex registration token.
- `mux-protocol`: the title of a job's program.

## Impact

`splitty-core` (status records, job records, PTY registration), `splitty-server` (job service, control routes, operation catalog, CLI), `splitty-agent` (which conversation a terminal shows, for callers other than the desktop), `docs/protocol.ts`, `docs/native-operations.json`, the guides. Older servers lack `job-wait-v1`; the CLI then refuses `wait` and sends no starter. No roadmap milestone covers this.

Out of scope: worktrees, task lists, dependencies between jobs, approval gates, schedules and automatic messages between agents, which are ways of working and stay with the caller. Also waiting for several jobs in one call (start one wait per job), waiting for ordinary panes, and other commands that Codex runs with the pane of its shared service.
