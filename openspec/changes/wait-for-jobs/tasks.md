# Tasks

## 1. Status of a job

- [ ] 1.1 Keep the standing of a session's status records: the record that counts (the root, or a blocked part), since when it stands, and the number of changes. `idle` right after `done` or `error` continues it.
- [ ] 1.2 Unit tests in the status store: a new standing for another state, kind or message and none for a repeated report; a blocked part without and beside a root record; `done` then `idle`; `working` then `idle`; the end of the program and a full reset.
- [ ] 1.3 Cursor of a standing, bound to job and output generation. Unit tests: round trip, another job, malformed text, an earlier generation.

## 2. Waiting

- [ ] 2.1 Wait for a job in the job service with its own limits, woken by output, job changes and lost access, and bounded to 30 s.
- [ ] 2.2 `GET /api/jobs/{id}/wait` on owner and grant sockets and as the native operation `job.wait`; capability `job-wait-v1` in the job list and the status reply; `docs/native-operations.json` and `docs/protocol.ts`.
- [ ] 2.3 In-process tests with real PTYs: done, blocked with kind and message, a blocked part alone, a program without a status that exits with 7, idle before the first turn, idle after a cancelled turn, `done` followed by `working`, `done` followed by the exit, the time is over, `waitMs` 0.
- [ ] 2.4 In-process tests for the cursor: a follow-up, a short follow-up, a key press after the result, a cursor of another job and malformed text, a cursor from before a restart.
- [ ] 2.5 In-process tests for the scope: a grant waits for its own job only, revocation and transfer end its wait with 404, limits beside log readers, a dropped request frees its place.

## 3. What a record tells

- [ ] 3.1 `processId`, `title` and `programStatus` in every job answer; `displayTitle` of a job's session from the title its program sets; `processId` of running sessions in `GET /api/mux/state` and `/api/mux/screen/{id}`.
- [ ] 3.2 `startedFrom` in a launch: bounds, kept in the job record, outside the comparison of repeated launches, refused through a grant.
- [ ] 3.3 In-process tests for the fields while a program runs and after its exit, the title of a job, a retry from elsewhere, a malformed starter and one through a grant; a unit test that an older persisted record loads and that the stored launch has no new field.
- [ ] 3.4 Registration token of Codex for managed jobs. Extend the unit and PTY tests of the registration and of the session environment.

## 4. Command line

- [ ] 4.1 `splitty-agent`: the certain conversation of terminals given by root process, title and status, without a provider call where records suffice; the agent that runs the calling process, and whether that is a Codex service. In-process tests with real PTYs and written records, unit tests for the choice between nested agents.
- [ ] 4.2 `splitty wait` with `--since`, `--timeout`, statuses, the retry after a lost connection and the end without a reader. In-process tests against a router and a socket; unit tests for the statuses and the durations.
- [ ] 4.3 `agent` in `jobs`, `inspect` and `wait`, limited to three seconds and absent under a grant. In-process tests.
- [ ] 4.4 `startedFrom` and the pane of a Codex caller in `run`. In-process tests for a caller in a pane, in a Codex service whose conversation is shown or not shown, and for an older server.
- [ ] 4.5 The guides, `docs/cli.md`, `docs/cli-jobs.md`, `docs/agent-sessions.md`, `docs/architecture.md`, `architecture/*.c4`, `openspec/open-decisions.md`, and the backlog entry for other commands from a Codex service. Extend the tests of the guide's content.

## 5. Verification

- [ ] 5.1 Extend the daemon smoke test for jobs with a wait over a daemon restart: only a real daemon and its session keeper show that the connection, the cursor and the records survive together.
- [ ] 5.2 Try it with the real tools in an isolated server: Claude Code and Codex as jobs, a follow-up, a permission, the address.
- [ ] 5.3 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 5.4 Full check before the merge as listed in AGENTS.md under Checks.
