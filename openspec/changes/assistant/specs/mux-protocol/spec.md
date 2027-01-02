# Spec Delta

## MODIFIED Requirements

### Requirement: Welcome Announces Capabilities
Immediately after a completed native service negotiation, without waiting for any client message, the server SHALL send `mux.welcome` carrying its `capabilities` and, for a user with a home folder, each path of the home of the user as whom it runs (shape in `docs/protocol.ts`). The welcome SHALL carry no screen list, no connection identity and no server mode: a client reads the workspace with `mux.workspace_resync` (see Ordered Workspace Catalog) and the mode with `GET /api/mux/status` (see `server-modes`).

#### Scenario: Welcome before any request
- **WHEN** a client completes the native service negotiation and sends nothing
- **THEN** it receives `mux.welcome` with the server's `capabilities`

#### Scenario: Workspace comes from the catalog
- **WHEN** a client connects to a server whose workspace holds screens `C`, `A`, `B` in that order and sends `mux.workspace_resync`
- **THEN** the welcome lists no screens, and the `mux.workspace_snapshot` lists `C`, `A`, `B` in that order

#### Scenario: A home behind a link
- **WHEN** a client connects to a server whose user has the home `/home/anna`, and `/home` is a link to `/var/home`
- **THEN** the welcome names `/home/anna` and `/var/home/anna`, the one without links last
