## ADDED Requirements

### Requirement: Devices At An Open Desktop
The private service of a desktop app admits devices while `remote.reachOpenScreens` is on. This is a deliberate widening: until now only the application itself got the content of its terminals, scratchpads and viewer documents. The reason is that whoever can log in to the account already has the rights of that user and can type into these terminals through the owner control socket, and that a daemon's private endpoint admits the same peers. The check is that of Private Native Client Endpoint. No TCP port is opened, and no device gets in without a login to the account.

A device SHALL have the operations of a client at a host (see Remote Screen Hub Access and No Authority Expansion Through Native Transport), including agents and their conversations in these terminals, without changes of settings, which SHALL be refused. An agent that asks for nothing SHALL be started by the application only. It SHALL NOT reach the hosts, host metadata, forwards, shares, SSH questions or skills of the app, or learn of other devices. The service itself SHALL enforce this, whatever program connects. The control and grant sockets SHALL keep their routes, and no CLI command SHALL return a scratchpad or a viewer document.

The setting is a choice of the user and no boundary between processes of the same account.

#### Scenario: Settings from afar
- **WHEN** a device sends a change of settings to the service of an open desktop
- **THEN** it is refused and no setting changes, while reading them is allowed

#### Scenario: An agent in a Screen of the app
- **WHEN** a coding agent runs in a terminal of an open desktop, and a device has this terminal open
- **THEN** the device shows its conversation and can answer, as at a host

#### Scenario: The hosts of the app
- **WHEN** a device asks an open desktop for its directory of hosts, its forwards or its SSH questions
- **THEN** each request is refused, and no SSH process starts

#### Scenario: Another user
- **WHEN** a process of another user connects to the private endpoint of a desktop
- **THEN** the connection closes without an answer

#### Scenario: Turned off
- **WHEN** the setting is off and a process of the same account asks the private endpoint for the Screens or for admission
- **THEN** it learns neither their names nor their number and is not admitted

## MODIFIED Requirements

### Requirement: Remote Access Through SSH Tunnel
A remote service SHALL be reached through SSH with the system client and validated target, using an exec stream to its private client endpoint. A target MUST match `[user@]host[:port]` (bracketed IPv6 allowed), and the address of an open desktop adds `/` and its instance of 32 lowercase hexadecimal digits, which SHALL NOT become a part of what SSH gets as its destination; option-like targets, Unicode dash lookalikes, whitespace and controls MUST be rejected before SSH starts, by the hub with `remote.error` code `invalid_target`. No terminal-server TCP port or credential SHALL be required on the host. Command/stream connections SHALL disable configured local/remote/dynamic forwards, agent/X11 forwarding and PTYs. Deliberate forwarding connections SHALL retain their configured-forward checks and owned-process lifetime.

#### Scenario: Option-like target
- **WHEN** a client opens a host stream for `-oProxyCommand=x`
- **THEN** the hub answers `remote.error` with code `invalid_target` without running SSH

#### Scenario: Matching origin through the tunnel
- **WHEN** a remote daemon has only a private client endpoint
- **THEN** the hub reaches it through the SSH exec bridge, with no matching remote port and no origin or address to allow

#### Scenario: GatewayPorts in the SSH configuration
- **WHEN** SSH configuration sets `GatewayPorts yes`
- **THEN** desktop service traffic creates no TCP forward

#### Scenario: Port held while the tunnel is rebuilt
- **WHEN** the `ssh` of a hub port forward exits
- **THEN** the hub keeps the forward's local port reserved while it rebuilds the forward to the same validated target, and connects that port to no other destination

#### Scenario: SSH configuration adds network features
- **WHEN** user SSH configuration enables local, remote or dynamic forwarding, agent/X11 forwarding or a PTY
- **THEN** native command/bridge connections create none of those features, while explicitly requested forwarding retains its existing validation

### Requirement: Remote Bridge Carries No Credential
`splitty remote-bridge --transport native-v1` SHALL resolve the daemon on the host, or the open desktop that it is given, and reach its private endpoint using filesystem and peer-user checks. It SHALL read no credential file and obtain no credential. Its stdin/stdout SHALL carry only the negotiated client transport, without any credential. The SSH channel establishes the remote user; no terminal-service TCP connection is made.

#### Scenario: Nothing secret on the wire
- **WHEN** a client relays a session through the remote bridge
- **THEN** bridge traffic contains only transport control, permitted API messages and session/mux data, and no credential

### Requirement: Private Native Client Endpoint
The daemon's client endpoint and the private endpoint of a desktop's service SHALL be distinct from control, grant and keeper sockets, each with a 0700 parent directory and 0600 socket. Both peers SHALL verify the owning user on Linux/macOS. Unsafe owners, symlinks, non-sockets, unsupported filesystems, unreadable credentials and mismatched live instances SHALL be rejected without TCP fallback. No client endpoint path SHALL be injected into pane environments. The presence of group-write permission on an otherwise accepted owned ancestor SHALL NOT alone reject startup or connection. Private-directory identity SHALL bind sensitive filesystem operations so ancestor replacement cannot redirect writes, locks or cleanup. Shared ancestor permissions SHALL remain unchanged; neither a group name nor a current membership list grants an exception to ownership, peer or instance checks.

#### Scenario: Unsafe endpoint
- **WHEN** the endpoint or its private directory is a symlink, has an unsafe owner or cannot provide peer credentials
- **THEN** the connection fails before dispatch and no alternative listener opens

#### Scenario: Existing group-writable ancestors
- **WHEN** a valid private endpoint directory lies below existing owned group-writable ancestors
- **THEN** startup and connection preserve those permissions while binding sensitive operations to the verified private directory

#### Scenario: Ancestor replaced during an operation
- **WHEN** a previously verified path is renamed or replaced during endpoint or daemon publication work
- **THEN** no filesystem mutation follows the replacement and a changed configured identity fails admission rather than granting authority to it

#### Scenario: Another user
- **WHEN** another OS user reaches the endpoint
- **THEN** the connection closes without application data

#### Scenario: Live endpoint exists
- **WHEN** another live daemon already owns the endpoint
- **THEN** startup neither unlinks its socket nor starts a second workspace
