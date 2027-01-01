# managed-jobs Specification

## Purpose

Managed jobs let users and coding agents run independently lived processes in visible terminal panes, inspect bounded output, and recover control after the initiating client exits. Ordinary interactive terminal sessions remain distinct from managed jobs.

## Requirements

### Requirement: Stable Job Identity
An accepted job SHALL have a server-assigned `jobId`, a pane and session identity, creation time, immutable launch description and creator, and a current owner. These identities SHALL survive client disconnects and pane moves. Names and working directories SHALL be labels, never ownership proofs. A job ID SHALL never be reused for a later process.

#### Scenario: Backend outlives the agent
- **WHEN** a client launches a backend, exits, and a fresh client with the same authorization lists jobs
- **THEN** it finds the same job and running session with the same identifiers and can read subsequent output

#### Scenario: Two similarly named jobs
- **WHEN** two authorized agents launch jobs named `backend` in the same directory
- **THEN** the jobs have different identifiers and neither agent gains access to the other's job

### Requirement: Launch Validation
A launch SHALL name a nonempty program-and-arguments array and an existing absolute working directory on the server. Invalid arguments, a missing directory, a stale placement target or exceeded capacity SHALL fail before a process starts. An accepted launch SHALL create exactly one job terminal, without borrowing an existing terminal's input stream.

#### Scenario: Invalid directory
- **WHEN** the requested working directory does not exist
- **THEN** the launch fails without a pane, job or process, rather than running in the home directory

#### Scenario: Backend in a background tab
- **WHEN** a valid launch requests a tab next to the granted anchor
- **THEN** one new job pane runs the program and the existing terminal receives no input
- **AND** the user's selected tab, screen and keyboard focus are preserved

### Requirement: Truthful Launch Outcome
Launch success SHALL mean the program was spawned, not that it became ready or remains running. Spawn failure SHALL produce a failed job with an actionable error and no running session. After acceptance, the returned identifiers SHALL identify the same attempt on success, failure, or retry. A job that exits immediately SHALL retain its real result.

#### Scenario: Missing executable
- **WHEN** an accepted launch cannot execute its program
- **THEN** the result is a spawn error with the failed job's identifiers, no successful spawn event is emitted, and the pane never starts a fallback shell

#### Scenario: Immediate failure after spawn
- **WHEN** the program starts successfully and immediately exits with code 7
- **THEN** the job reports `exited` with `exitCode` 7 rather than a spawn failure or a fabricated running state

### Requirement: Idempotent Launch Requests
Launches SHALL carry a `requestId`. Within one owner and server incarnation, simultaneous or repeated requests with the same ID and normalized launch SHALL resolve to the same job attempt. Reusing it with different launch data SHALL conflict. Accepted work SHALL survive HTTP cancellation. A forgotten attempt SHALL remain a tombstone for deduplication until that incarnation ends.

#### Scenario: Response lost after spawn
- **WHEN** a launch response is lost and the caller retries with the same request ID and launch data
- **THEN** the original identifiers and outcome are returned and no second process starts

#### Scenario: Concurrent duplicate and conflicting requests
- **WHEN** concurrent requests use one request ID, two with identical data and one with a different command
- **THEN** the identical requests share one attempt and the conflicting request fails without effects

#### Scenario: Retry a forgotten attempt
- **WHEN** a client reuses the request ID of a forgotten job
- **THEN** the server reports that the attempt is gone and starts nothing

### Requirement: Job Lifecycle
Jobs SHALL report `starting`, `running`, `stopping`, `exited`, `failed` or `interrupted`. A process result SHALL distinguish an actual exit code, signal termination when available, and an unknown result. Lifecycle tracking SHALL run without UI subscribers. Ownership transfer or a pane move SHALL NOT restart a job or alter its result.

#### Scenario: Unwatched process exits
- **WHEN** a job exits while no UI or CLI reads it
- **THEN** a later inspection reports its exit result and its retained output remains readable

### Requirement: Independent Output Cursors
Job output SHALL be read non-destructively with versioned cursors bound to the job's output generation and representation. Each response SHALL identify the next unread position and whether more data is currently available. Cursor reads SHALL neither subscribe a UI, resize the terminal nor change any other reader's position. Malformed, foreign or future cursors SHALL be rejected.

#### Scenario: UI and two agents read together
- **WHEN** a UI streams a job and two authorized readers fetch output using independent cursors
- **THEN** each receives its own complete sequence of retained output without stealing, duplicating or resizing the UI stream

#### Scenario: Wrong cursor
- **WHEN** a cursor belongs to another job, representation or server incarnation, or lies beyond the output produced
- **THEN** the read fails with `invalid_cursor` and never silently restarts from a different position

### Requirement: Bounded Log Reads
Logs SHALL support an initial last-N-lines text read or a cursor read, with a default 64 KiB and maximum 256 KiB returned-data limit. Cursor and tail selection SHALL be mutually exclusive. Overwritten data SHALL be reported using `lostBytes` and the oldest available cursor. Output limits SHALL advance only over the data actually returned.

#### Scenario: Busy backend exceeds retention
- **WHEN** output overwrites bytes after a reader's last cursor
- **THEN** the next read reports the lost byte count and starts at the oldest available position

#### Scenario: Pagination with concurrent writes
- **WHEN** a response reaches its byte limit while more output is available and the process keeps writing
- **THEN** `hasMore` is true and the next cursor resumes after the returned data, with any later overflow reported explicitly

### Requirement: Text And Raw Log Representations
Logs SHALL offer raw PTY bytes as base64 and a separate incremental UTF-8 text representation that removes terminal escape/control sequences except newlines and tabs. Text parsing SHALL handle split escape sequences and UTF-8 characters across output chunks. Text is a log transcript, not a reconstructed TUI screen. Raw and text cursors SHALL not be interchangeable.

#### Scenario: Split terminal controls
- **WHEN** a job emits a color sequence, an OSC clipboard payload and a multibyte character across several writes
- **THEN** raw reads preserve those bytes and text reads retain the printable character without the control sequences or clipboard payload

### Requirement: Bounded Waiting And Output Completion
A log read SHALL wait only when no requested output is available and output is not complete, for at most the requested `waitMs` capped at 30000. Output, completion or revoked access SHALL wake it. `outputComplete` SHALL describe capture ending, separately from process exit; no final bytes SHALL be discarded merely because the child exited. Disconnecting a reader SHALL release its wait resources.

#### Scenario: Last output after exit observation
- **WHEN** process exit is observed before its last bytes have been captured
- **THEN** reads can report an exited job with `outputComplete` false and later return the remaining bytes before reporting completion

#### Scenario: Quiet process and cancelled reader
- **WHEN** a reader waits on a quiet job and its deadline expires or its connection closes
- **THEN** the deadline returns an empty bounded response, or cancellation releases the reader, without affecting the job

### Requirement: Stop And Retention
Stopping SHALL terminate the managed process as specified in `terminal-sessions`, leave its pane and buffered output inspectable, and be idempotent. It SHALL not close unrelated panes or signal processes by a name supplied by the caller. Forgetting SHALL be permitted only after a job has reached a terminal state and capture ended, and SHALL release its pane/output while retaining its deduplication tombstone.

#### Scenario: Stop twice then inspect
- **WHEN** a caller stops a running job twice
- **THEN** both requests address the same stop and subsequent inspection and log reads still show its final result and retained output

#### Scenario: Forget a running job
- **WHEN** a caller tries to forget a running or still-draining job
- **THEN** the request conflicts and neither the process nor its output is removed

### Requirement: Bounded Admission
The server SHALL admit at most 16 active jobs per agent grant, 64 globally, 4096 records including tombstones per incarnation, 64 live grants, 128 waiting log requests with at most 8 per grant, and 128 waits for jobs with at most 16 per grant. Starting/running/stopping jobs and exited jobs with incomplete capture count as active. Admission SHALL be atomic; exceeding a limit SHALL return `capacity_exceeded` without spawning or silently evicting a live job or deduplication record.

#### Scenario: Concurrent admission at the limit
- **WHEN** two launches compete for the last job slot or two readers compete for the last wait slot
- **THEN** at most one is admitted and the other receives `capacity_exceeded` without allocated work

#### Scenario: Waits beside log readers
- **WHEN** a grant has 8 waiting log requests and waits for one of its jobs
- **THEN** the wait is admitted

### Requirement: Explicit Job Ownership Transfer
Only trusted administration SHALL change a job's current owner or reclaim it for the user. Transfer SHALL preserve its creator, process and output, revoke the previous grant's access before acknowledgement, and grant access only to the selected new owner. Revoking a grant SHALL leave its jobs running and available to trusted administration.

#### Scenario: Resume after a Claude restart
- **WHEN** Claude is launched again under the same live grant
- **THEN** it can list and control that grant's existing jobs without restarting them

#### Scenario: User takes over a job
- **WHEN** trusted administration reclaims an agent-owned terminal for manual use
- **THEN** the process keeps running but the old agent can no longer read, write or stop it, including through an already waiting request

### Requirement: Waiting For A Job
A caller that may inspect a job SHALL be able to wait for it, for at most the requested `waitMs` capped at 30000. A wait SHALL end with an outcome: `ended` once the job has ended; otherwise, by the status that the program reports (see `program-status`), `done`, `error` or `blocked` once that status has stood for one second, and `idle` once it has stood for 15 seconds. A part of the program that reports `blocked` SHALL end a wait like the program itself, and the program SHALL NOT count as `idle` while anything in it waits for an answer. A wait whose time is over SHALL end without an outcome. Waiting SHALL change neither the job nor its output.

#### Scenario: An agent finishes its turn
- **WHEN** a caller waits for a job whose agent reports `working` and then `done`
- **THEN** the wait ends with `done` within two seconds of that report

#### Scenario: An agent needs permission
- **WHEN** the agent of a job reports `blocked` with the kind `permission` and a message while a caller waits
- **THEN** the wait ends with `blocked`, and the answer carries the kind and the message

#### Scenario: A dialog before the first prompt
- **WHEN** a program has reported no status of its own and a part of it reports `blocked`, as Codex does when it asks whether to trust a folder
- **THEN** the wait ends with `blocked`

#### Scenario: A program without a status
- **WHEN** a caller waits for a job whose program reports no status and exits with code 7
- **THEN** the wait ends with `ended`, and the job reports `exited` with `exitCode` 7

#### Scenario: Idle before the first turn
- **WHEN** an agent reports `idle` at its start and `working` a moment later
- **THEN** a waiting caller gets no outcome before the turn is over

#### Scenario: The user interrupts the agent
- **WHEN** an agent at work reports `idle` because its turn was cancelled, and stays idle
- **THEN** the wait ends with `idle` after 15 seconds

#### Scenario: Idle behind a dialog
- **WHEN** a program reports `idle`, and a part of it asks whether to trust the folder and gets no answer
- **THEN** a wait ends with `blocked`, and a wait with the cursor of that answer goes on until somebody has answered the question

#### Scenario: The next message was queued
- **WHEN** an agent reports `done` and within a second `working` again
- **THEN** the wait goes on

#### Scenario: A tool reports its result and exits
- **WHEN** a program reports `done` and exits with code 0 right after it
- **THEN** the wait ends with `ended` and the exit code

### Requirement: Waiting For What Comes Next
The answer to a wait SHALL carry a `cursor`, which knows the status that this answer gives as its outcome and every one that the cursor of this wait knew. A wait that is given a cursor SHALL end only for a status that it does not know, or for the end of the job. Each part of a program that waits for an answer SHALL have a status of its own, which keeps its age whatever other parts report. Of several that count and that the cursor does not know, the oldest question SHALL end the wait first and the status of the program itself last. A `done` or `error` that turns into `idle` without work in between SHALL still count as the same status. A wait that runs out of time SHALL add nothing to the cursor, so that a status that is about to count is not lost. A cursor from before a restart of the server SHALL know nothing. A malformed cursor and one of another job SHALL be refused with `invalid_cursor`.

#### Scenario: A follow-up
- **WHEN** a wait ended with `done`, the caller sends the agent another task and waits with the cursor of that answer
- **THEN** the old `done` does not end the wait, and the `done` of the new turn does

#### Scenario: A short follow-up
- **WHEN** the agent has finished the second turn before the caller waits with the cursor of the first
- **THEN** the wait ends at once with `done`

#### Scenario: Somebody looks at the result
- **WHEN** a finished agent reports `idle` after a key press, and a caller waits with the cursor of the finished turn
- **THEN** the wait goes on until the agent has worked again
- **AND** a wait without a cursor ends with `done` at once

#### Scenario: Two parts ask one after the other
- **WHEN** two parts of a program wait for a permission and the first one gets its answer
- **THEN** a wait with the cursor of the first request ends with the second

#### Scenario: A question that comes and goes
- **WHEN** a part of a program waits for a permission, and another part asks for one and gets it meanwhile
- **THEN** the first request ends a wait once, as if the other part had not asked

#### Scenario: A result behind a question
- **WHEN** a program is `done` while a part of it still waits for a permission, and a caller waits with the cursor of that request
- **THEN** the wait ends with `done`

#### Scenario: Out of time beside a question
- **WHEN** a wait runs out of time half a second after the program has asked, and the caller waits again with the cursor of that answer
- **THEN** the wait ends with `blocked`

#### Scenario: The server restarted
- **WHEN** a caller waits with a cursor from before a daemon restart for a job whose agent is `done`, and that report is among the output that the terminal still keeps
- **THEN** the wait ends with `done`

#### Scenario: Cursor of another job
- **WHEN** a caller waits with a cursor of another job or with text that is no cursor
- **THEN** the wait is refused with `invalid_cursor`

### Requirement: What A Job Record Tells About Its Program
A job's record SHALL carry what its terminal knows about the program: `processId` while it runs, `title`, the last title that it set, and `programStatus`, its root status record, each `null` when there is none. They SHALL be observations of the moment and change nothing about the identity or the lifecycle of the job.

#### Scenario: An agent at work
- **WHEN** a caller inspects a job whose agent has set the title `Fix the export` and reported `working`
- **THEN** the record carries that title, the state `working` and the process of the program

#### Scenario: After the exit
- **WHEN** a job has exited
- **THEN** its record carries `processId` `null` and keeps a `done` or `error` that the program left

### Requirement: Where A Job Was Started From
A launch by the user MAY name where it comes from in `startedFrom`: the caller's pane as `paneId` and the address of an agent as `agent`. The job's record SHALL keep it across restarts of the server. It SHALL be a label like the job's name: it proves no ownership, grants no access, addresses nothing by itself and SHALL NOT count when launches with one `requestId` are compared. A launch through an agent grant SHALL NOT carry it, because `createdBy` names the grant. What a grant gets to see of a job SHALL have `null` there, also for a job that the user started and gave to the grant.

#### Scenario: An agent starts another one
- **WHEN** an agent launches a job with its own pane and address in `startedFrom`
- **THEN** every later record of the job that the user gets names that pane and address

#### Scenario: Retry from elsewhere
- **WHEN** a launch is repeated with the same `requestId` and the same launch data from another pane
- **THEN** it resolves to the same job, which keeps its first starter

#### Scenario: A job given to a grant
- **WHEN** the user gives a grant a job that an agent in another pane has started
- **THEN** nothing that the grant reads, waits for or stops names that pane or that agent

#### Scenario: Claimed through a grant
- **WHEN** a launch through a grant socket carries `startedFrom`
- **THEN** it fails with status 400 and starts nothing
