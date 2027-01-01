# server-modes Specification

## Purpose
Defines how the Splitty server runs and what outlives what: the embedded and daemon server modes, how the desktop app binds a backend's lifetime to its own, how a running daemon advertises itself, and which workspace state survives a daemon restart.

## Requirements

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

### Requirement: Desktop App Hosting On Windows
The native Windows app SHALL run its local embedded backend in the selected supported WSL 2 distribution through inherited pipes using `desktop-handoff open` for ordinary startup. It SHALL need no localhost forwarding. A daemon in that distribution SHALL be treated like an independent local daemon on Linux (see Desktop App Hosting On macOS And Linux). On exit it SHALL say that it quits (see screen-handoff), close input, wait up to 3 seconds, then terminate only its owned bridge if needed, never the distribution. Without a usable WSL distribution it SHALL report that it needs one and start no backend.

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

### Requirement: Single Daemon Instance
At most one daemon SHALL be registered per user configuration directory. If `daemon.json` names a live process, `splitty daemon start` SHALL report the running daemon (see `cli`) and exit successfully without starting another daemon. If the named process is not alive, cleanup SHALL acquire the native instance lock and reread the unchanged record before removing it; startup SHALL proceed only after acquiring the lock and securely binding the endpoint. A held lock SHALL prevent replacement of a live or starting instance even before discovery is published. Embedded servers are not subject to this limit. Daemon mode SHALL be refused with a non-zero exit status on platforms other than Unix.

#### Scenario: Daemon already running
- **WHEN** `splitty daemon start` is run while the daemon recorded in `daemon.json` is alive
- **THEN** it reports the running daemon's pid and private endpoint (or explicit legacy status) and exits with status 0
- **AND** no second daemon process exists

#### Scenario: Stale registration
- **WHEN** `splitty daemon start` finds a `daemon.json` whose pid is not alive
- **THEN** it removes the unchanged stale file only after acquiring the native instance lock and starts a new daemon only when the private endpoint can be securely bound

### Requirement: Daemon Detachment
`splitty daemon start` SHALL detach the daemon from the invoking terminal and session so that it keeps running after the terminal closes. The invoking command SHALL return only once the daemon is serving: its private client endpoint accepts and negotiates connections, its control socket is bound or was deliberately skipped, and format-2 `daemon.json` is written. If the daemon fails before that point, the invoking command SHALL report the failure (see `cli`) and SHALL leave no `daemon.json` that names the failed process. The daemon SHALL append its log output to `daemon.log` in the Splitty configuration directory.

#### Scenario: Terminal closed after start
- **WHEN** a user runs `splitty daemon start` and then closes the terminal it was run from
- **THEN** the daemon keeps running and serving clients

#### Scenario: Ready when the command returns
- **WHEN** `splitty daemon start` exits with status 0
- **THEN** a control command such as `splitty list-screens` run right afterwards reaches the daemon

#### Scenario: Daemon fails during startup
- **WHEN** the daemon process fails after detaching but before it is serving
- **THEN** `splitty daemon start` exits with a non-zero status
- **AND** `splitty daemon status` reports that no daemon is running

### Requirement: Daemon Info File
A running daemon SHALL atomically publish owner-only `daemon.json` with `format:2`, `pid`, `clientSocket`, `socket` (the control socket or empty when unavailable), `instance`, `transportVersion:1`, `startedAt`, `version`, mux `protocol` and `keepsSessions:true` in its configuration directory. It SHALL contain no credential or required TCP port. Publication occurs only after readiness. A missing record means no published discovery; corrupt or unreadable discovery SHALL fail explicitly without inferring absence or deleting the record. A dead process is stale, subject to the instance-lock and unchanged-record checks before cleanup. Legacy records SHALL be recognized for diagnostics without automatically connecting to their port.

#### Scenario: Running daemon advertised
- **WHEN** a new daemon publishes discovery
- **THEN** its client socket and instance can be verified, its permissions are 0600 and no port or credential is advertised

#### Scenario: Legacy record
- **WHEN** discovery finds a live legacy daemon described by a port
- **THEN** the client reports transport compatibility/update guidance without treating the port as a native endpoint

#### Scenario: Control socket unavailable
- **WHEN** the optional control socket could not be created but the client endpoint is ready
- **THEN** discovery contains an empty control socket and the verified private client endpoint

#### Scenario: Corrupt info file
- **WHEN** `daemon.json` contains invalid JSON
- **THEN** `splitty daemon status`, including `--json`, exits nonzero with a diagnostic and leaves the record unchanged
- **AND** neither status nor startup treats corrupt discovery as permission to create another workspace

### Requirement: Daemon Graceful Shutdown
On SIGTERM or SIGINT, the daemon SHALL stop accepting connections, release the keepers of its sessions without ending the sessions (see `session-keepers`), write the final workspace state to `state.json`, remove `daemon.json`, and remove its control and client sockets and release its instance lock before exiting.

#### Scenario: Graceful stop
- **WHEN** the daemon receives SIGTERM
- **THEN** `state.json` reflects the workspace as of shutdown
- **AND** `daemon.json` no longer exists after the process has exited

#### Scenario: Sessions keep running
- **WHEN** the daemon receives SIGTERM while a pane runs a build
- **THEN** the build keeps running after the daemon has exited

### Requirement: Workspace Persistence In Daemon Mode
A daemon SHALL persist the workspace to `state.json` in the Splitty configuration directory after every successfully applied workspace change, replacing the file atomically so that a reader never sees a partially written file. A rejected change SHALL NOT trigger a write. A failed write SHALL be logged and SHALL NOT stop the daemon. The persisted workspace SHALL include the screens with their names, order, and active screen, each screen's layout including floating windows, the panes, for each session the record needed to start it again (command, working directory, shell or shell profile, status) and its scratchpad (see `session-scratchpad`), and for each viewer pane its `viewer` record with the text of a `text` document (see `viewer-panes`) and its annotations with their numbers, statuses and replies (see `viewer-annotations`). It SHALL additionally include managed-job identity, launch metadata, owner/creator identifiers, lifecycle and deduplication records, with an explicit never-auto-respawn marker on job sessions. It SHALL NOT include terminal output or scrollback, the content of files that viewer panes show, running process state, client connections, waits for a review, grant socket paths or live grant authority. File permissions are governed by `access-control`.

#### Scenario: Layout change persisted
- **WHEN** a client splits a pane on a daemon
- **THEN** `state.json` contains the new pane and its session record once the change has been applied

#### Scenario: Rejected change
- **WHEN** a workspace operation is rejected as invalid
- **THEN** `state.json` is not rewritten

#### Scenario: Abrupt termination
- **WHEN** the daemon process is killed without a chance to shut down
- **THEN** `state.json` still holds the workspace as of the last successfully applied change

#### Scenario: Job lifecycle persisted without a reader
- **WHEN** a managed job exits without an attached UI
- **THEN** its terminal result is persisted without waiting for a layout change, and no output or socket authority is written

#### Scenario: Scratchpad persisted
- **WHEN** a client saves text in a session's scratchpad on a daemon
- **THEN** `state.json` holds that text in the session's record once the change has been applied

#### Scenario: Viewer panes persisted
- **WHEN** a client opens a viewer pane for a file and one for a terminal selection on a daemon
- **THEN** `state.json` holds both panes with their `viewer` records and the selection's text, and none of the file's content

#### Scenario: Annotations persisted
- **WHEN** a client adds an annotation to a viewer pane on a daemon and an agent replies to it
- **THEN** `state.json` holds the annotation with its number and the agent's reply in the pane's `viewer` record once the changes have been applied

#### Scenario: A wait is not persisted
- **WHEN** a daemon restarts while a process waits for a review of a viewer pane
- **THEN** the viewer pane comes back without the wait, and the waiting command has ended with an error

### Requirement: Workspace Restore On Daemon Start
When a daemon starts and a readable `state.json` exists, it SHALL restore that workspace, keeping the screen, pane, and session identifiers. If the file is missing or cannot be parsed, the daemon SHALL start with an empty workspace. A pane of the legacy role `webview` SHALL be removed as if it had been closed, keeping the rest of its Screen's layout; a Screen left without panes SHALL be removed.

#### Scenario: Restart restores layout
- **WHEN** a daemon is stopped and started again
- **THEN** clients see the same screens, names, order, and layouts with the same identifiers as before the stop

#### Scenario: Corrupt state file
- **WHEN** `state.json` contains invalid JSON at daemon start
- **THEN** the daemon starts with an empty workspace

#### Scenario: Legacy web pane
- **WHEN** `state.json` holds a Screen with a terminal pane and a `webview` pane split side by side
- **THEN** the daemon restores the Screen with the terminal pane alone in its layout, with its session and identifiers

#### Scenario: Older host's web pane in a window
- **WHEN** a host of an earlier release sends a Screen holding a pane of the role `webview`
- **THEN** the window reads that pane as a terminal pane and keeps the Screen's layout as the host sent it

### Requirement: Session Respawn On Daemon Start
When a daemon restores a workspace, it SHALL start a new process for every ordinary pane that is bound to a session not recorded as exited and whose keeper the daemon has not adopted (see `session-keepers`). The new process SHALL keep that session's identifier, command, and shell or shell profile, and SHALL start in the session's recorded working directory, or the pane's if the session has none. Sessions recorded with neither a shell nor a shell profile SHALL use the current default shell profile. Output from before the restart SHALL NOT be restored for a respawned session. A session that fails to start SHALL be logged and SHALL NOT prevent the daemon from serving or the other sessions from starting. Managed-job sessions SHALL never be respawned, including when their recorded state was `starting` or `running`. An unfinished job whose keeper the daemon does not adopt SHALL become `interrupted` with an unknown exit result and SHALL report its old output unavailable; a job whose keeper it adopts SHALL keep running (see Grant And Client Lifetimes Are Independent). Terminal jobs SHALL retain their recorded outcome.

#### Scenario: Shells respawned with the same identifiers
- **WHEN** a daemon whose workspace had two ordinary terminal panes, whose keepers are gone, restarts
- **THEN** each pane is bound to a running session with its previous session identifier
- **AND** each session's terminal starts without the previous output

#### Scenario: Adopted shell is not respawned
- **WHEN** a daemon restarts while the keeper of a pane's shell is alive
- **THEN** the pane is bound to the adopted session, and no second shell is started for it

#### Scenario: One session fails to respawn
- **WHEN** one recorded ordinary session's command cannot be started during restore
- **THEN** the remaining sessions are started and the daemon accepts clients

#### Scenario: Backend job is not replayed
- **WHEN** a daemon restarts with a previously running backend job whose keeper is gone and an ordinary shell
- **THEN** only the ordinary shell is respawned, the job remains visible as interrupted, and neither a job process nor a replacement shell starts in its pane

### Requirement: Session Lifetime Across Modes
In both modes, sessions SHALL outlive client connections: a client disconnecting SHALL NOT end any session (see `terminal-sessions` and `mux-protocol`). Sessions SHALL end with the server process in embedded mode. In daemon mode, sessions SHALL outlive the daemon process in their keepers (see `session-keepers`); they end when they are closed, when their process exits, or when `splitty daemon stop --end-sessions` ends them (see `cli`). A session whose keeper is gone continues only through the respawn defined above.

#### Scenario: Window closed while connected to a daemon
- **WHEN** the only client of a daemon disconnects and later reconnects
- **THEN** the same sessions are still running and are offered to the reconnecting client

#### Scenario: Embedded server stops
- **WHEN** an embedded server shuts down
- **THEN** none of its sessions are available to any later server

#### Scenario: Daemon restarted
- **WHEN** a daemon is stopped and started again while its panes run shells
- **THEN** the reconnecting client is offered the same, still running sessions

### Requirement: Grant And Client Lifetimes Are Independent
Live agent grants SHALL belong to the server process, not to an invoking CLI process or connection. Client exit SHALL neither revoke a grant nor stop its jobs. Server shutdown SHALL invalidate all grant sockets and wake waiting requests. An embedded server's shutdown SHALL stop its managed processes and retain no job metadata for its next start; a daemon's shutdown SHALL leave job processes running in their keepers. Daemon restoration SHALL not recreate grant authority from owner labels: restored and adopted jobs are under trusted administration.

#### Scenario: Client and server restart differ
- **WHEN** an agent client restarts while the server remains alive
- **THEN** its grant and jobs remain usable
- **AND** after the server itself restarts the old grant no longer works and trusted administration must explicitly grant access to any restored records

#### Scenario: Job outlives a daemon restart
- **WHEN** a daemon restarts while an agent's dev server job runs
- **THEN** the job keeps running with its process, the agent's old grant no longer works, and the owner can inspect, read and stop the job

### Requirement: Legacy Workspaces Remain Readable
Workspace state without managed-job fields SHALL load with no managed jobs and retain ordinary session behavior. A job record lacking a runnable session SHALL never be interpreted as an instruction to create an ordinary shell. Malformed job additions SHALL fail safely rather than cause command replay.

#### Scenario: Upgrade from an older state file
- **WHEN** the server loads a valid state file written before managed jobs existed
- **THEN** its ordinary screens and shells restore as before and no managed job is inferred

### Requirement: Configuration Directory Override
When the environment variable `SPLITTY_CONFIG_DIR` holds an absolute path, a Splitty server, daemon or CLI SHALL use that directory instead of the platform's Splitty configuration directory for every file kept there, among them `config.toml`, `daemon.json`, `daemon.log`, `state.json`, templates and the known hosts. A relative or empty value SHALL be ignored. The directory SHALL be created owner-only like the default one.

#### Scenario: Daemon with its own directory
- **WHEN** a daemon is started with `SPLITTY_CONFIG_DIR=/home/me/.config/splitty-b`
- **THEN** it writes `daemon.json` and `daemon.log` in `/home/me/.config/splitty-b`, and `splitty daemon status` with the same variable finds it while one without it does not

#### Scenario: Relative value
- **WHEN** `SPLITTY_CONFIG_DIR` is `relative/dir`
- **THEN** the platform's configuration directory is used

### Requirement: Windows Startup Progress
The native Windows app started without a WSL target SHALL open its window while it prepares its WSL backend, not after it. Until its workspace is shown, the window SHALL name the current phase as plain text: choosing a distribution, starting it, installing the backend, starting the backend, connecting. A failure before the workspace is shown SHALL stay in the window with its reason and the phase it ended; the app SHALL NOT exit on its own because of it.

#### Scenario: Start while WSL is not running
- **WHEN** the app starts without arguments and the remembered distribution is not running
- **THEN** the window shows that the distribution is being started, then that the backend starts and connects, and then the workspace

#### Scenario: First start of a version
- **WHEN** the distribution lacks the backend of the app's version
- **THEN** the window shows that the backend is being installed in that distribution before it is started

#### Scenario: A phase fails
- **WHEN** the distribution cannot be used or the backend cannot be installed or started
- **THEN** the window shows the reason and the phase that failed, and the app keeps running until the window is closed or the user starts the application again

#### Scenario: Window closed during the preparation
- **WHEN** the window is closed while a `wsl.exe` call of the preparation runs
- **THEN** the app ends that call and exits without starting the backend

### Requirement: Desktop Backend Child Lifetime
A child started with `desktop-backend --transport native-v1 --backend embedded` SHALL own an embedded service; with `--owner` it SHALL keep that service across independent substreams. Inherited stdin/stdout SHALL carry only its negotiated connection, with bounded stderr diagnostics. EOF SHALL stop its embedded sessions and jobs. Protocol bytes SHALL pass unchanged. Other `--backend` values, the former SSH options and the former `serve --desktop-stdio` SHALL be refused before a backend starts.

#### Scenario: Launcher exits
- **WHEN** the launcher closes the child's input pipe
- **THEN** the child stops accepting work and shuts down its embedded sessions

#### Scenario: Binary roundtrip
- **WHEN** terminal output includes NULs, non-UTF-8 bytes or split frame headers
- **THEN** those bytes are delivered unchanged and no log or bootstrap line contaminates stdout

#### Scenario: Legacy launcher
- **WHEN** a caller requests `serve --desktop-stdio`
- **THEN** it gets a usage error pointing to the native child entry point, without opening a listener

#### Scenario: Launcher requests a fresh code
- **WHEN** a launcher writes the old `bootstrap` line to the native child's input
- **THEN** negotiation fails as invalid input without printing a bootstrap line or opening HTTP

#### Scenario: SSH backend form refused
- **WHEN** a caller starts `desktop-backend --transport native-v1 --backend ssh --target vm1`, or adds `--remember-target` or `--update` to the embedded form
- **THEN** it exits with status 2 and writes nothing to stdout, without starting a backend or running `ssh`

#### Scenario: Owner carrier across reloads
- **WHEN** the launcher of `desktop-backend --transport native-v1 --backend embedded --owner` closes one substream and opens another
- **THEN** both reach the same embedded workspace and its jobs, and closing the launcher's pipes ends those sessions and jobs

### Requirement: Daemon And Embedded Modes
The server SHALL run in exactly one of two modes for its whole lifetime: `daemon`, started by `splitty daemon start`, or `embedded`, used by the local service the desktop app starts. Persistence SHALL be a property of the mode, not of individual screens: a daemon persists and restores its workspace, and an embedded server persists nothing.

#### Scenario: Desktop backend runs embedded
- **WHEN** the desktop app starts its local service with `desktop-backend --transport native-v1 --backend embedded`
- **THEN** the server runs in `embedded` mode

#### Scenario: Daemon start runs as daemon
- **WHEN** a user runs `splitty daemon start`
- **THEN** the server runs in `daemon` mode

### Requirement: Embedded Service Lifetime
An embedded server SHALL keep its workspace and sessions only in memory, for the lifetime of its process. It SHALL NOT read a persisted workspace at startup, SHALL NOT write one, and SHALL NOT register itself in `daemon.json`. When its native child backend reaches end-of-file on its inherited input, or the desktop app that owns it in-process exits, it SHALL close all sessions and stop. The private helper of a desktop follows screen-handoff instead.

#### Scenario: Embedded service starts empty
- **WHEN** the desktop app's embedded service starts while a `state.json` from a daemon exists in the configuration directory
- **THEN** the embedded server starts with an empty workspace and leaves `state.json` untouched

#### Scenario: Closed input ends sessions
- **WHEN** the launcher of `desktop-backend --transport native-v1 --backend embedded` closes the child's input
- **THEN** every terminal session it hosts is closed before the process exits

### Requirement: Daemon Binds Before Detach
The daemon launcher SHALL acquire the instance lock before starting its detached child and SHALL wait for that child to bind the mandatory private client endpoint and complete native readiness before reporting success. Failure SHALL be reported in the foreground with no orphan daemon. Native daemon discovery SHALL not invent or require a TCP port.

#### Scenario: Endpoint unavailable
- **WHEN** a daemon cannot securely bind its private client endpoint
- **THEN** startup fails in the foreground without detaching or opening a TCP listener

#### Scenario: Ready before success
- **WHEN** `splitty daemon start` reports `SPLITTY_CLIENT_SOCKET=<path>`
- **THEN** a native client can negotiate with the daemon at that path at once

### Requirement: Server Mode In The Status
The server SHALL report its mode to clients as `serverMode` with the value `"daemon"` or `"embedded"` in the response of `GET /api/mux/status` (see `control-api`). `mux.welcome` SHALL NOT carry it (see `mux-protocol`, Welcome Announces Capabilities).

#### Scenario: Status from a daemon
- **WHEN** a client sends `GET /api/mux/status` to a server started with `splitty daemon start`
- **THEN** the response contains `"serverMode": "daemon"`

#### Scenario: Status from an embedded server
- **WHEN** a pane process of the desktop app's embedded service requests `GET /api/mux/status` through `SPLITTY_SOCK`
- **THEN** the response contains `"serverMode": "embedded"`

### Requirement: End Of The Desktop App's Service
When the local service of a running desktop app ends, the app SHALL count every connection as lost, also those to hosts, which lead through that service. Each window SHALL keep the last picture of what it shows, say that the service has ended and why, and pass no input on. What waits for an answer of the service SHALL wait no longer. The app SHALL NOT start another service by itself, nor a helper of its own in WSL, since whoever ended this one may have meant to.

#### Scenario: The service ends under a window
- **WHEN** the service of a running app ends while a window shows a terminal
- **THEN** the window keeps the last picture of that terminal, says that the service has ended with the reason, and offers to start the application again

#### Scenario: A Screen of a host
- **WHEN** the service ends while a window shows the Screen of a connected host
- **THEN** the window says the same there, and the chats of that Screen keep their pages and say that they are offline

#### Scenario: A page of a host
- **WHEN** the service ends while a pane shows a web page that came through a forward
- **THEN** the page ends as with the end of its forward, and nothing more is requested at its local port

#### Scenario: Another Screen
- **WHEN** the user selects another Screen or tab of the window after the end
- **THEN** the window shows the last picture of that one

#### Scenario: Closing
- **WHEN** the user closes a window or quits after the end, or has done so before and the service has not answered yet
- **THEN** it closes without a question

#### Scenario: A window that is behind
- **WHEN** the service ends while a window has not read all of its updates
- **THEN** the window reads them and then hears of the end

#### Scenario: WSL is shut down
- **WHEN** the user shuts down the WSL distribution of the service
- **THEN** the app starts nothing in it until the user asks for it

### Requirement: Starting The Desktop App Again
A window whose service has ended or could not be started SHALL offer to start the application again. That SHALL be an ordinary launch with the options of the running application, and with `--reconnect-host TARGET` for each host that had Screens in one of its windows when the service ended, or that was lost before (see `remote-screens`, Hosts Of A Lost Application) and has had none in a window since. Where these name no WSL target, the new one chooses it as at any launch. The running application SHALL end only once the new one has been started, and SHALL start one for all of its windows.

#### Scenario: Start again
- **WHEN** the user takes the offer
- **THEN** another application starts, the hosts that were open are connected again (see remote-screens, Hosts Of A Lost Application), other remembered hosts return as after any launch, and so do the Screens of a service that is still there (see screen-handoff), and the old application ends with all of its windows, also when the one that was asked has closed meanwhile

#### Scenario: A desktop that was resumed by its identity
- **WHEN** an application that was started with `--resume-desktop` is started again this way
- **THEN** the new one does not ask for that identity, whose service may be gone, and resumes what an ordinary launch finds

#### Scenario: The application cannot be started
- **WHEN** the new application cannot be started
- **THEN** the old one stays open with what it shows, says why, and offers it once more

#### Scenario: A start that failed
- **WHEN** the local service cannot be started, for example because WSL is missing
- **THEN** the window offers the same beside the reason

#### Scenario: Started again before its hosts are back
- **WHEN** an application that was started with `--reconnect-host vm1` has to start again before the Screens of `vm1` are back, for example because it got no service or `vm1` did not answer
- **THEN** the new one is started with `--reconnect-host vm1` as well

#### Scenario: Started again after a host was closed
- **WHEN** an application that was started with `--reconnect-host vm1` has connected `vm1`, the user has closed that host, and the service ends
- **THEN** the new one is started without it
