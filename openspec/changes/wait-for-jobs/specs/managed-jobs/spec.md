## ADDED Requirements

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

## MODIFIED Requirements

### Requirement: Bounded Admission
The server SHALL admit at most 16 active jobs per agent grant, 64 globally, 4096 records including tombstones per incarnation, 64 live grants, 128 waiting log requests with at most 8 per grant, and 128 waits for jobs with at most 16 per grant. Starting/running/stopping jobs and exited jobs with incomplete capture count as active. Admission SHALL be atomic; exceeding a limit SHALL return `capacity_exceeded` without spawning or silently evicting a live job or deduplication record.

#### Scenario: Concurrent admission at the limit
- **WHEN** two launches compete for the last job slot or two readers compete for the last wait slot
- **THEN** at most one is admitted and the other receives `capacity_exceeded` without allocated work

#### Scenario: Waits beside log readers
- **WHEN** a grant has 8 waiting log requests and waits for one of its jobs
- **THEN** the wait is admitted
