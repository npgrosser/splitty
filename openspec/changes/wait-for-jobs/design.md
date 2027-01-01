# Design

## Context

Agents report their state to the terminal with OSC 7501 (`program-status`). The server keeps the records per session, and the windows show them. A job's record does not have them. Interactive agents do not exit after a turn, so a caller that started one can only read its logs again and again.

Observed with the current command line tools, each as a job with its first prompt as an argument:

| | at the start | at work | needs somebody | finished |
| --- | --- | --- | --- | --- |
| Claude Code 2.1 | `idle` for 0.1 to 0.3 s | `working`, with a message; also while its background commands run | `blocked` with kind and message, also for the trust dialog | `done`; `idle` after a cancelled turn |
| Codex 0.180 | `idle` for 0.3 to 0.9 s | `working` | `blocked`; dialogs before the chat as a child record, without a root record | `done`, which a key press turns into `idle` at once |

`splitty-agent` already finds the conversation that a terminal shows, for the desktop: from Claude Code's process records, from Codex's OSC 7577 report, and from the title of the terminal. Codex runs the commands of all its terminals in one background service. Their environment is that of the terminal that started the service, possibly days ago. Only `CODEX_THREAD_ID` belongs to the calling conversation.

## Goals / Non-Goals

**Goals:** One command to wait for a job, without a loop in the caller and without a race around follow-ups. A record that says what the program does, which agent it is and where it came from. The same for callers under a grant, as far as their scope allows.

**Non-Goals:** Any way of working: worktrees, task lists, gates, schedules, messages that agents send by themselves. Waiting for several jobs or for ordinary panes. A store of past conversations of a job. Showing the starter in the windows.

## Decisions

### D1: The server waits, in bounded requests

`GET /api/jobs/{id}/wait` holds a request for at most 30 s, like log reads do, and the CLI repeats it. The server sees every report in order and knows how long a status has stood. A client that polls the record would miss a short `done` between two turns or take it for the end. An unbounded request would need its own rules for shutdown and transfer.

Waits have their own places (128, 16 per grant). With the 8 places of log readers a grant could not wait for its 16 jobs.

### D2: A status counts once it has stood for a while

`done`, `error` and `blocked` count after one second, `idle` after 15. One rule covers four cases: the `idle` before the first turn, a turn that starts the next queued message at once, a permission that a hook grants by itself, and a tool that reports `done` and exits, where the exit code says more. `idle` has to count at all because a cancelled turn ends in it, and because a key press turns Codex's `done` into it.

Counting `idle` only after the server has seen `working` was the alternative. After a restart of the daemon the beginning of the output is often gone, and such a wait would never end.

The store keeps a *standing* for the program and for each part that waits for an answer: what the record says, since when, and a number. A new one begins when state, kind or message differ. `idle` directly after `done` or `error` continues their standing, because nothing has been worked on in between. Beside an open question a program counts as `idle` only from the answer on: a caller that hears `idle` would type its next prompt into the dialog. A result does not wait for the answer, which may never come.

One standing for the whole program was the first design. A question of a second part then replaced that of the first, whose age and number were gone when it came back.

### D3: A cursor instead of "the next turn"

An agent sends a follow-up in one step and waits in the next, some seconds later. A wait for the next change after the call would miss a turn that was over by then, and hang. The cursor of the previous answer has no such gap. It names the job, the output generation of its session and two numbers, the last that was told of the program and the last of its parts, encoded like log cursors. Each of the two kinds is told in the order of its numbers, so nothing is missed and nothing told twice. A wait that runs out of time has told nothing and leaves them as they are. A cursor of an earlier generation counts as older than everything: after a restart the caller may see a result twice, but never hangs.

### D4: The CLI finds the agent's address

The daemon starts no provider tools and reads none of their files, and that stays so. It tells the root process, the title and the status of a job. The CLI runs on the same machine and asks `splitty-agent`, which decides as it does for the desktop. An answer counts only if it is certain there. Claude's own process record and Codex's report need no call of a provider. Only a terminal without them costs a listing.

Managed jobs get the Codex registration token of ordinary terminals. They were left out when it was introduced, without a recorded reason. The token gives no rights: the report names a thread, and the reader checks the process behind it.

For Codex with full disk access there is no report, because such a session could change the program that the report names. Its thread is found by the name in the title, once Codex has named it.

### D5: The starter is a label

The CLI sends the pane and the agent's address with the launch. Any process of the user can claim anything on the owner socket, so the record is as good as the job's name and is specified like it. It is compared with nothing and stays out of the persisted launch, whose strict format an older version has to read. Peer credentials could prove the process, but not the conversation: for Codex they lead to the shared service.

Under a grant `createdBy` already names the creator, and a second, unchecked name would only invite confusion, so the server refuses it.

### D6: The pane of a Codex caller

The environment is right unless the command runs below a `codex app-server`. Then the CLI asks the server for its running sessions and lets `splitty-agent` find the one that shows `CODEX_THREAD_ID`, or for a subagent its root `CODEX_SESSION_ID`. Without a certain answer `--tab` and `--split` fail with a hint, because the pane from the environment would be a wrong one that still exists.

This covers `run` only. `open`, `review`, `comments` and `download` have the same fault today; it is recorded in the backlog.

### D7: Exit statuses

0, 3 and 4 follow `splitty review`, which uses 3 for an answer that asks for something. 124 is what `timeout` returns. `idle` shares 3 with `blocked`: the program stands at its prompt, and nothing says that there is a result.

## Architecture impact

`architecture/agent.c4`: `agent_host` also answers which conversation a terminal shows for callers without a window; `agent_api` exposes that. `architecture/server.c4`: a relationship from `cli` to `splitty.agent.agent_api`, and the descriptions of `cli` and the job service. `docs/architecture.md`: managed jobs, CLI flow, identification.

## Risks / Trade-offs

- An agent that reports no status is waited for until it exits. The guide says so and names `--timeout`.
- A program can report whatever it likes. A wait tells what was reported and decides nothing.
- Providers change their records without notice. Then `agent` is missing, and nothing else changes.
- The 15 seconds delay the answer after a cancelled turn. They are in no one's way after a finished one.

## Migration Plan

No migration. `startedFrom` is an optional field of the stored job record, which older versions ignore. The CLI checks `job-wait-v1` before it sends either of the new things.

## Provisional decisions

- WFJ-1 (provisional, tbd) 2027-01-01. A status counts after one second, `idle` after 15. Shorter times report turns that go on.
- WFJ-2 (provisional, tbd) 2027-01-01. One job per wait. Several jobs need a cursor each, and a shell can wait for several commands.
- WFJ-3 (provisional, tbd) 2027-01-01. Status 3 for `blocked` and `idle`, 4 for failures, 124 for the timeout.
- WFJ-4 (provisional, tbd) 2027-01-01. The starter is a label from the CLI, shown in the record only. The Agents overview could group by it later.
