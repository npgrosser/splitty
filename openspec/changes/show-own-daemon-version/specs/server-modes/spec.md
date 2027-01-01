## MODIFIED Requirements

### Requirement: Desktop App Hosting On macOS And Linux
On macOS and Linux the desktop app SHALL always start an owned embedded local service without a UI TCP listener. The runtime SHALL be hosted by a private helper. Private Screens and managed jobs SHALL end when the app quits. Retained Screens, and a desktop whose app is gone without having quit, follow screen-handoff. The app SHALL NOT by itself start, restart, update or stop an independent local daemon, adopt its keepers or modify its discovery/workspace files. By itself it SHALL ask a running one for nothing but its version and its list of Screens, which it names and offers (see `remote-hosts`, Daemon Of The Own Machine); it SHALL connect to that daemon only after the user has chosen its Screens or the notice about its version, or has chosen to have the Screens back at start. Existing, incompatible, unreachable, stale or corrupt daemon discovery SHALL not change desktop startup. Persistent local access remains explicit through `splitty daemon start`.

#### Scenario: Daemon available
- **WHEN** a compatible local daemon is already running
- **THEN** the app starts its own private embedded workspace, offers the Screens of the daemon and leaves its sessions untouched

#### Scenario: No daemon
- **WHEN** there is no daemon and no kept session
- **THEN** the app starts its embedded service without opening a UI TCP listener

#### Scenario: Independent daemon cannot admit clients
- **WHEN** a local daemon is incompatible or unreachable
- **THEN** normal embedded desktop startup still works without waiting for or updating that daemon, whose Screens are not offered

#### Scenario: Daemon does not issue a code
- **WHEN** an independent local daemon runs
- **THEN** the desktop app starts its own embedded service through its helper without requesting a credential from the daemon or reading a credential file

#### Scenario: Stale daemon file
- **WHEN** local daemon discovery is stale or corrupt
- **THEN** the app starts embedded and leaves the independent daemon files untouched

#### Scenario: Kept sessions after a daemon crash
- **WHEN** keepers remain after a daemon crash and the app starts
- **THEN** the app starts its own embedded workspace without adopting, restarting or ending those kept sessions

#### Scenario: App exit closes only its local sessions
- **WHEN** the desktop app quits while an independent local daemon and a remote daemon have sessions
- **THEN** its private local sessions and jobs end, while the independent daemon and remote sessions keep running
