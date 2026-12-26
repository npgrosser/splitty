## MODIFIED Requirements

### Requirement: Desktop App Hosting On macOS And Linux
On macOS and Linux the desktop app SHALL always start an owned embedded local service without a UI TCP listener. The runtime SHALL be hosted by a private helper. Private Screens and managed jobs SHALL end when the app quits. Retained Screens, and a desktop whose app is gone without having quit, follow screen-handoff. The app SHALL NOT automatically connect to, start, restart or stop an independent local daemon, adopt its keepers or modify its discovery/workspace files. Existing, incompatible, unreachable, stale or corrupt daemon discovery SHALL not change desktop startup. Persistent local access remains explicit through `splitty daemon start`.

#### Scenario: Daemon available
- **WHEN** a compatible local daemon is already running
- **THEN** the app starts its own private embedded workspace and leaves the daemon and its sessions untouched

#### Scenario: No daemon
- **WHEN** there is no daemon and no kept session
- **THEN** the app starts its embedded service without opening a UI TCP listener

#### Scenario: Independent daemon cannot admit clients
- **WHEN** a local daemon is incompatible or unreachable
- **THEN** normal embedded desktop startup still works without connecting to or updating that daemon

#### Scenario: Daemon does not issue a code
- **WHEN** an independent local daemon runs
- **THEN** the desktop app starts its own embedded service through its helper without requesting anything from the daemon or reading a credential file

#### Scenario: Stale daemon file
- **WHEN** local daemon discovery is stale or corrupt
- **THEN** the app starts embedded and leaves the independent daemon files untouched

#### Scenario: Kept sessions after a daemon crash
- **WHEN** keepers remain after a daemon crash and the app starts
- **THEN** the app starts its own embedded workspace without adopting, restarting or ending those kept sessions

#### Scenario: App exit closes only its local sessions
- **WHEN** the desktop app quits while an independent local daemon and a remote daemon have sessions
- **THEN** its private local sessions and jobs end, while the independent daemon and remote sessions keep running

### Requirement: Desktop App Hosting On Windows
The native Windows app SHALL run its local embedded backend in the selected supported WSL 2 distribution through inherited pipes using `desktop-handoff open` for ordinary startup. It SHALL need no localhost forwarding and discover no local daemon. On exit it SHALL say that it quits (see screen-handoff), close input, wait up to 3 seconds, then terminate only its owned bridge if needed, never the distribution. Without a usable WSL distribution it SHALL report that it needs one and start no backend.

#### Scenario: App exit stops the backend
- **WHEN** the Windows app quits
- **THEN** its private sessions end and explicitly retained Screens stay for reuse by a later desktop, without requiring a TCP connection

#### Scenario: App or bridge dies
- **WHEN** the Windows app or its bridge into WSL dies while WSL goes on
- **THEN** the backend waits with all of its Screens for another launch, as described in screen-handoff

#### Scenario: Backend does not stop in time
- **WHEN** the owned backend does not stop within 3 seconds
- **THEN** the app terminates its bridge only and leaves unrelated WSL work running

#### Scenario: Repeated start for the same distribution
- **WHEN** the app is started a second time while an instance runs with the same distribution
- **THEN** the second instance starts or resumes a backend of its own and leaves the first instance's backend and sessions running

#### Scenario: Remote only
- **WHEN** the Windows app starts on a machine without WSL
- **THEN** it reports that it needs a WSL distribution and starts neither a backend nor a host connection

#### Scenario: WSL localhost forwarding unavailable
- **WHEN** WSL localhost forwarding is disabled or unavailable
- **THEN** the local desktop's terminal, API and file traffic still works through the owned pipes

### Requirement: Embedded Service Lifetime
An embedded server SHALL keep its workspace and sessions only in memory, for the lifetime of its process. It SHALL NOT read a persisted workspace at startup, SHALL NOT write one, and SHALL NOT register itself in `daemon.json`. When its native child backend reaches end-of-file on its inherited input, or the desktop app that owns it in-process exits, it SHALL close all sessions and stop. The private helper of a desktop follows screen-handoff instead.

#### Scenario: Embedded service starts empty
- **WHEN** the desktop app's embedded service starts while a `state.json` from a daemon exists in the configuration directory
- **THEN** the embedded server starts with an empty workspace and leaves `state.json` untouched

#### Scenario: Closed input ends sessions
- **WHEN** the launcher of `desktop-backend --transport native-v1 --backend embedded` closes the child's input
- **THEN** every terminal session it hosts is closed before the process exits

### Requirement: Starting The Desktop App Again
A window whose service has ended or could not be started SHALL offer to start the application again. That SHALL be an ordinary launch with the options of the running application. Where these name no WSL target, the new one chooses it as at any launch. The running application SHALL end only once the new one has been started, and SHALL start one for all of its windows.

#### Scenario: Start again
- **WHEN** the user takes the offer
- **THEN** another application starts, remembered hosts return as after any launch, and so do the Screens of a service that is still there (see screen-handoff), and the old application ends with all of its windows, also when the one that was asked has closed meanwhile

#### Scenario: A desktop that was resumed by its identity
- **WHEN** an application that was started with `--resume-desktop` is started again this way
- **THEN** the new one does not ask for that identity, whose service may be gone, and resumes what an ordinary launch finds

#### Scenario: The application cannot be started
- **WHEN** the new application cannot be started
- **THEN** the old one stays open with what it shows, says why, and offers it once more

#### Scenario: A start that failed
- **WHEN** the local service cannot be started, for example because WSL is missing
- **THEN** the window offers the same beside the reason
