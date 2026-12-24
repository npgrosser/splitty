## MODIFIED Requirements

### Requirement: Bounded Delivery
Native frames SHALL be at most 16 MiB. API bodies SHALL be at most 1 MiB or their existing smaller endpoint limit. Each connection SHALL admit at most 64 pending API requests and 32 MiB of application-owned queued/in-flight transport data; all connections together SHALL reserve at most 128 MiB of such transport data per process. Application-owned reassembly and queues SHALL count against these limits. Incomplete negotiation SHALL hold no application state.

These numeric allowances do not bound memory a framework allocates before the application handler validates a request, storage outside the accounted transport buffers, or total process memory. These exclusions SHALL NOT relax application frame/body limits, transport-buffer accounting, request limits, connection/worker admission, or role checks.

#### Scenario: Oversized frame
- **WHEN** a native transport peer announces a frame longer than the limit or exceeds its allowed reassembly budget
- **THEN** the connection ends before the application allocates the declared transport payload or partially applies it
- **AND** this preallocation guarantee does not cover framework ingress allocation that precedes the application handler

#### Scenario: Frozen client
- **WHEN** a client stops consuming output and reaches the delivery limit
- **THEN** it is disconnected without silently dropping part of a terminal message, other clients remain usable and the session keeps capturing bounded output
- **AND** output of terminals with terminal state does not take it to that limit (see `terminal-sessions`, A viewer that does not keep pace)

#### Scenario: Request flood
- **WHEN** a client already has 64 pending API requests
- **THEN** additional requests are refused with a busy result without starting their operations
