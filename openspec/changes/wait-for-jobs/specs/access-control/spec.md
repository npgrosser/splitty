## MODIFIED Requirements

### Requirement: Restricted Local Agent Sockets
Each agent grant SHALL have a distinct Unix socket in the private runtime directory, with the owner socket's directory, mode and peer-user protections. The server SHALL derive the grant from the listener, never from a request-supplied owner ID, pane ID, label or working directory. A grant socket SHALL serve only job creation, listing, inspection, waiting, logs, input, stop and forget; all other paths SHALL return 404.

#### Scenario: Attempt to access an existing user terminal
- **WHEN** an agent socket receives a mux-state query, raw session-send request, WebSocket upgrade or grant-administration request
- **THEN** it returns 404 without reading a terminal, performing an operation or minting authority

#### Scenario: Different OS user
- **WHEN** another user attempts to connect to a grant socket
- **THEN** the same filesystem protection and platform peer checks as the owner socket deny the connection

### Requirement: Own Jobs Only
Every job operation on an agent socket SHALL check that the grant is live and currently owns the job. Lists SHALL contain only owned jobs; unknown and unowned IDs SHALL both return 404. The check SHALL cover output, metadata, waits, input, stop, forget and replayed launch results, and for a wait also its answer. Supplying an owner, creator or starter field in an agent launch SHALL be rejected rather than trusted.

#### Scenario: Agent guesses another job's identifiers
- **WHEN** agent A requests metadata, a wait, logs, input, stop or forget for agent B's or the user's job
- **THEN** each request returns 404 with no job data or effects

#### Scenario: Forged owner
- **WHEN** a launch through an agent socket supplies another agent's owner ID
- **THEN** the server rejects it before creating a job

### Requirement: Revocation Applies To In-Flight Work
Revocation and ownership transfer SHALL be ordered with job actions. Before acknowledging either, the server SHALL prevent further actions and delivery of newly authorized output under the old grant, wake waiting reads and waits for a job, and reject queued operations that have not been authorized to execute. Already accepted process starts SHALL finish with truthful state and remain under trusted administration, not be duplicated or abandoned.

#### Scenario: Revoke during long poll and queued input
- **WHEN** trusted administration revokes a grant while it has a waiting log read and input waiting to execute
- **THEN** the waiting read ends without new output, the input is refused, and existing jobs keep running

#### Scenario: Revoke during a wait for a job
- **WHEN** trusted administration revokes a grant or reclaims a job while that grant waits for the job
- **THEN** the wait ends with 404 and no job data, and the job keeps running
