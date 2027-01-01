# Tasks

## 1. Status of a job

- [x] 1.1 Keep what stands of a session's status records: the program and each blocked part, since when, and a number that grows with each new report. `idle` right after `done` or `error` continues it.
- [x] 1.2 Unit tests in the status store: a new standing for another state, kind or message and none for a repeated report; a blocked part without and beside a root record; `done` then `idle`; `working` then `idle`; the end of the program and a full reset.
- [x] 1.3 Cursor of a standing, bound to job and output generation. Unit tests: round trip, another job, malformed text, an earlier generation.

## 2. Waiting

- [x] 2.1 Wait for a job in the job service with its own limits, woken by output, job changes and lost access, and bounded to 30 s.
- [x] 2.2 `GET /api/jobs/{id}/wait` on owner and grant sockets and as the native operation `job.wait`; capability `job-wait-v1` in the job list and the status reply; `docs/native-operations.json` and `docs/protocol.ts`.
- [x] 2.3 In-process tests with real PTYs: done, blocked with kind and message, a blocked part alone, a program without a status that exits with 7, idle before the first turn, idle after a cancelled turn, `done` followed by `working`, `done` followed by the exit, the time is over, `waitMs` 0.
- [x] 2.4 In-process tests for the cursor: a follow-up, a short follow-up, a key press after the result, a cursor of another job and malformed text, a cursor from before a restart.
- [x] 2.5 In-process tests for the scope: a grant waits for its own job only, revocation and transfer end its wait with 404, limits beside log readers, a dropped request frees its place.

## 3. What a record tells

- [x] 3.1 `processId`, `title` and `programStatus` in every job answer; `displayTitle` of a job's session from the title its program sets; `processId` of running sessions in `GET /api/mux/state` and `/api/mux/screen/{id}`.
- [x] 3.2 `startedFrom` in a launch: bounds, kept in the job record, outside the comparison of repeated launches, refused through a grant.
- [x] 3.3 In-process tests for the fields while a program runs and after its exit, the title of a job, a retry from elsewhere, a malformed starter and one through a grant; a unit test that an older persisted record loads and that the stored launch has no new field.
- [x] 3.4 Registration token of Codex for managed jobs. Extend the unit and PTY tests of the registration and of the session environment.

## 4. Command line

- [x] 4.1 `splitty-agent`: the certain conversation of terminals given by root process, title and status, without a provider call where records suffice; the agent that runs the calling process, and whether that is a Codex service. In-process tests with real PTYs and written records, unit tests for the choice between nested agents.
- [x] 4.2 `splitty wait` with `--since`, `--timeout`, statuses, the retry after a lost connection and the end without a reader. In-process tests against a router and a socket; unit tests for the statuses and the durations.
- [x] 4.3 `agent` in `jobs`, `inspect` and `wait`, limited to three seconds and absent under a grant. In-process tests.
- [x] 4.4 `startedFrom` and the pane of a Codex caller in `run`. In-process tests for a caller in a pane, in a Codex service whose conversation is shown or not shown, and for an older server.
- [x] 4.5 The guides, `docs/cli.md`, `docs/cli-jobs.md`, `docs/agent-sessions.md`, `docs/architecture.md`, `architecture/*.c4`, `openspec/open-decisions.md`, and the backlog entry for other commands from a Codex service. Extend the tests of the guide's content.

## 5. Verification

- [x] 5.1 Extend the daemon smoke test for jobs with a wait over a daemon restart: only a real daemon and its session keeper show that the connection, the cursor and the records survive together.
- [x] 5.2 Try it with the real tools in an isolated server: Claude Code and Codex as jobs, a follow-up, a permission, the address.
  Claude Code 2.1.358 and Codex 0.180.0: first turn, follow-up with `--since`, permission prompt, cancelled turn, `/clear`, a daemon restart during a wait, and a job that each agent starts beside itself. Codex with full access reports no thread, and one in its sandbox cannot reach the socket until the command is approved. The trials showed that a Codex thread has no name during its first seconds; the first words of its task identify it until then.
- [x] 5.3 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The reviewer is a GPT model and did not build the change, whose builder is a Claude model. It reviewed all three changes of this branch together (`main...`): the built binary in disposable homes, real terminals, and OpenSSH in a namespace of its own. Each round of corrections had a recheck. The last one, of `fix(jobs): take no answer of a host about another job`, approved the whole branch.
  - Its own probes. Two parts of a program ask for a permission, and the first one gets its answer. Expected: a wait with the cursor of the first request returns the second. Observed: it ran out of time, and a wait without a cursor returned the first. A job that an agent has started is given to a grant. Expected: the grant learns nothing about that agent. Observed: `jobs`, `inspect`, `wait` and `stop` named its pane and its address. A job reports `done`, prints 1.3 MB and lives through a daemon restart. Expected: `done`. Observed: no status.
  - Lead decisions. Fixed now: the second request and what a grant sees. Alongside: the pane of a Codex caller at an older server, a named place while the workspace cannot be read, and a cut title of which only punctuation is left. Backlog: the status behind a megabyte of output, whose limit the spec and the architecture name now.
  - The first recheck left two open. One standing for the whole program lost the age and the number of a question as soon as another one came and went. Each part has a standing of its own since then. A retry of the first request of `splitty wait`, added beside the corrections, delayed lasting failures by 30 seconds and was taken back.
  - Two more of the kind turned up during that redesign: a wait that ran out of time returned a cursor that knew a question it had not told, and `idle` counted beside an open dialog. 60,000 random orders of reports agreed with a second description of the rule.
  - The second recheck closed both. On real terminals with real times it ran overlapping questions, waits that ran out in between, `idle` after two dialogs and a daemon restart, and found no status lost, repeated or late.
- [ ] 5.4 Full check before the merge as listed in AGENTS.md under Checks.
