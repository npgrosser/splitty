## ADDED Requirements

### Requirement: Job Wait Responses
`GET /api/jobs/{id}/wait` SHALL accept `waitMs`, 0 through 30000 with 0 by default, and `since`, a cursor of an earlier answer for the same job. It SHALL answer with status 200 and the job as `GET /api/jobs/{id}` gives it, plus `outcome`, which is `ended`, `done`, `error`, `blocked`, `idle` or `null`, and `cursor`. With `blocked`, `programStatus` SHALL be the record that is blocked, also when it is that of a part of the program. Invalid options SHALL return 400 and a wait beyond the limit 429.

#### Scenario: Nothing happened in time
- **WHEN** a caller waits with `waitMs` 1000 for an agent that keeps working
- **THEN** the answer comes after one second with status 200 and `outcome` `null`

#### Scenario: A question without waiting
- **WHEN** a caller sends `waitMs` 0 for a job whose agent has been `done` for a minute
- **THEN** the answer comes at once with `outcome` `done`

#### Scenario: Disconnected caller
- **WHEN** the connection of a waiting caller closes
- **THEN** its place among the waits is free again and the job runs on

## MODIFIED Requirements

### Requirement: Managed Job Capability Discovery
The server SHALL advertise `managed-jobs-v1` in a `capabilities` array in `/api/mux/status`, `mux.welcome` and the job-list response. In `/api/mux/status` and the job-list response it SHALL also advertise `job-wait-v1`, which covers `GET /api/jobs/{id}/wait` and `startedFrom` in a launch. `GET /api/jobs` SHALL return an object with `capabilities` and `jobs`; the list SHALL be scoped before serialization. An absent capability SHALL mean that its functions are unsupported, never permission to fall back to shell creation.

#### Scenario: Older server
- **WHEN** a client connects to a server without `managed-jobs-v1` or with no job endpoint
- **THEN** job commands report unsupported functionality and send no legacy create/send-keys workaround

#### Scenario: Server without waits
- **WHEN** a client finds `managed-jobs-v1` but not `job-wait-v1`
- **THEN** it reports waiting as unsupported and sends no `startedFrom`

### Requirement: Managed Job Endpoints
The API SHALL expose `POST /api/jobs`, `GET /api/jobs`, `GET /api/jobs/{id}`, `GET /api/jobs/{id}/logs`, `GET /api/jobs/{id}/wait`, and `POST /api/jobs/{id}/input`, `/stop`, `/forget`. They SHALL obey `managed-jobs` and `access-control` on the owner socket, the grant sockets and native connections. Request/response shapes SHALL be documented in `docs/protocol.ts`. Grant identity SHALL come from the transport, not JSON.

#### Scenario: Same job through owner and scoped views
- **WHEN** the owner and a job's current grant each inspect that job
- **THEN** both see the same identifiers and lifecycle, while the grant's list excludes unrelated jobs

### Requirement: Job Request Bounds
Launch JSON SHALL be at most 128 KiB, with at most 256 arguments totaling 64 KiB, a name at most 200 characters and cwd at most 4096 UTF-8 bytes. `startedFrom` SHALL hold at least one of `paneId`, at most 256 bytes, and `agent`, a `<tool>:<id>` of at most 512 bytes, both without control characters. IDs and argument strings SHALL reject embedded NULs. Log tails SHALL accept 0 through 10000 lines in text mode only. Invalid limits, conflicting placement fields or partial anchor pairs SHALL fail before effects or output reads.

#### Scenario: Oversized or contradictory launch
- **WHEN** a launch exceeds a bound, includes an embedded NUL or supplies a split direction with screen placement
- **THEN** it fails with a structured 4xx error without allocating a job or process

#### Scenario: Malformed starter
- **WHEN** a launch carries an empty `startedFrom`, or an `agent` without a tool or with a line break
- **THEN** it fails with status 400 without allocating a job or process

### Requirement: Workspace and Screen Queries
`GET /api/mux/state` SHALL return the complete workspace state, and `GET /api/mux/screen/{id}` SHALL return the state of a single screen, with payload shapes as described by `WorkspaceState` and `ScreenState` in `docs/protocol.ts`, except that no session carries its `scratchpad` (see `session-scratchpad`), no viewer pane's `text` document carries its text (see `viewer-panes`), and no viewer pane carries its `annotations` (see `viewer-annotations`). A session that holds a root status record SHALL carry it as `programStatus` (see `program-status`), and a running session SHALL carry the process ID of the program at the root of its terminal as `processId`. A request for an unknown screen id MUST answer status 404 with the JSON body `{"error": "screen not found"}`.

#### Scenario: Existing screen
- **WHEN** a client sends `GET /api/mux/screen/{id}` for an existing screen
- **THEN** the server responds with status 200 and that screen's layout, panes and sessions

#### Scenario: Unknown screen
- **WHEN** a client sends `GET /api/mux/screen/does-not-exist`
- **THEN** the server responds with status 404 and `{"error": "screen not found"}`

#### Scenario: Scratchpad omitted
- **WHEN** a session's scratchpad holds text and a client sends `GET /api/mux/state` or `GET /api/mux/screen/{id}` for its screen
- **THEN** the session appears without `scratchpad`

#### Scenario: Viewer text omitted
- **WHEN** a viewer pane shows a terminal selection and a process in a pane sends `GET /api/mux/state` over the control socket
- **THEN** the viewer pane appears with its `viewer` record but without the selected text

#### Scenario: Annotations omitted
- **WHEN** a viewer pane holds annotations and a client sends `GET /api/mux/state` or `GET /api/mux/screen/{id}` for its screen
- **THEN** the viewer pane appears with its `viewer` record but without `annotations`

#### Scenario: Program status included
- **WHEN** a session's program has reported `working` and a client sends `GET /api/mux/screen/{id}` for its screen
- **THEN** the session appears with `programStatus` holding the state `working`
- **AND** a session without a root status record appears without `programStatus`

#### Scenario: Process included
- **WHEN** a client sends `GET /api/mux/state` for a screen with a running shell and a session that has exited
- **THEN** the shell's session appears with its process ID as `processId` and the other one without
