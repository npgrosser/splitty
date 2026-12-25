## MODIFIED Requirements

### Requirement: Port Forwards Through The Hub
The server SHALL offer forwards from a local port to a port of a host:
- `POST /api/remote/forwards` with `{"target", "port"}` opens one and answers `{"id", "target", "remote", "local", "url", "state"}` once the forward is verified;
- `GET /api/remote/forwards` lists all active forwards with their `state`, `up` or `down`; saved inactive entries SHALL NOT appear in this array;
- `DELETE /api/remote/forwards` with `{"target", "port"}` stops one, and disables its saved preference if present.

The `id` SHALL name this forward alone, in the answer and in the list. It SHALL stay the same while the forward is rebuilt, and no other forward SHALL ever have it, also not the next one of the same port, so that a client can tell the two apart although it has seen neither end nor start.

The routes are available only as the equivalent native operations of a local main connection (see `client-connections`, Enumerated Native Requests); no listener serves these paths, and the control socket answers 404 for them. A forward SHALL run as an `ssh -N` of its own to the validated target, from local `127.0.0.1:<local>` to `localhost:<port>` on the host. For a new unsaved forward without an explicit local port, the local port SHALL be the host's port when it is free on `127.0.0.1` and `::1`, and any free loopback port otherwise. The `url` SHALL be `http://localhost:<local>`. A forward SHALL live until it is stopped or the server exits, independently of host-screen connections. When its `ssh` exits, the server SHALL keep the local port reserved and rebuild the forward on it with growing waits up to 10 seconds, reporting it as `down` meanwhile. A second request for the same target and port SHALL return the existing forward, unless it explicitly requests a different local port. More than 32 active or opening forwards for one host SHALL be refused with 409 and code `forward_limit`.

POST SHALL also accept optional `local` and `automatic`. An explicit `local`, and otherwise a saved mapping's `local`, SHALL be used exactly, with 409 `local_port_conflict` if unavailable; neither SHALL silently fall back. An existing forward requested with a different `local` SHALL yield 409 `active_mapping_conflict` without changing it. An explicit successful POST SHALL enable an existing saved rule and save a successfully selected alternate port. POST SHALL NOT create a saved rule by itself. `automatic: true` SHALL neither enable a disabled rule nor select an alternate; it SHALL return 409 `forward_paused` for a disabled rule, and combining it with `local` SHALL be invalid. Existing requests with neither optional field SHALL remain explicit actions.

#### Scenario: Forward a dev server
- **WHEN** the UI requests a forward of port 5173 on `vm1`, and a dev server listens there
- **THEN** the answer names `http://localhost:5173` when that local port is free, and requests to it reach the dev server

#### Scenario: Forward rebuilt
- **WHEN** the `ssh` of a forward is killed
- **THEN** the forward is rebuilt on the same local port and keeps its `id`

#### Scenario: Stopped and opened again
- **WHEN** a forward is stopped and another one of the same port is opened on the same local port
- **THEN** the second one has another `id`

#### Scenario: Legacy caller and active list
- **WHEN** an existing caller posts only target and port for an unsaved mapping whose same-numbered local port is occupied
- **THEN** it receives an active forward on a free alternate port, repeated POST returns that forward, and GET retains its existing array and up/down shape
- **AND** no saved preference is created and inactive preferences never enter that array

#### Scenario: Explicit local port and live mismatch
- **WHEN** POST explicitly requests a local port that is occupied on either loopback family, or a different local port for an already active mapping
- **THEN** it returns 409 with `local_port_conflict` or `active_mapping_conflict` respectively, without moving a forward or changing a preference

#### Scenario: Capacity and detachment
- **WHEN** a host already has 32 active or opening forwards and its last screen is detached
- **THEN** those forwards remain, requesting an existing one succeeds, and opening a 33rd yields 409 `forward_limit`
- **AND** the limit does not prevent a forward for another host
