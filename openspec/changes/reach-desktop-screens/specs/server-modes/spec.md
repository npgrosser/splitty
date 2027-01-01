## ADDED Requirements

### Requirement: Open Desktop On Other Devices
While `remote.reachOpenScreens` is on (see `settings`), the private service of a desktop app SHALL admit further clients of the same account as devices, above all the bridge of a client that has connected over SSH (see `remote-hosts`, Open Desktops Of A Host). A device SHALL get the Screens that the app has and those that it gets later, with the layout, the output and the history that the app shows, and a change of either side SHALL reach the other. Nothing has to be prepared for that in the app. The Screens SHALL stay with this service and end with the app, as before. What a device may do is defined in `access-control`, Devices At An Open Desktop.

While the setting is off, the service SHALL name none of its Screens to others and admit no device. Turning it off SHALL disconnect the devices at once and end nothing in the Screens.

#### Scenario: Going on elsewhere
- **WHEN** a build runs in a Screen of the open app, and a client that has connected to this computer over SSH opens that Screen
- **THEN** it shows the output from before and what follows, what is typed there reaches the program, and the app shows it as well

#### Scenario: A Screen made later
- **WHEN** the app gets another Screen while a device is connected
- **THEN** the device can open that one, too

#### Scenario: Turned off while in use
- **WHEN** the user turns the setting off while a device shows a Screen
- **THEN** the device loses its connection and is not admitted again, and the programs in the Screen go on

#### Scenario: The app quits
- **WHEN** the app quits while a device shows one of its Screens
- **THEN** the terminals of that Screen end, as they would without the device

### Requirement: Devices Shown In The App
The service of a desktop SHALL tell its application with `desktop.devices`, on local main connections only, which devices are connected, each with its name, the time it came and the sessions that it has attached. Of the device that left last after it had attached one, it SHALL tell the name and the times it came and left, until a device of this name is back. It SHALL send this after the welcome when there is something to tell, and after each change.

The app SHALL mark a Screen with the name of each device that has one of its terminals attached. When a device has left, the app SHALL go on saying that it was there until the user puts that away or the app ends. Quitting SHALL ask first while a device has a terminal attached, and name it. Closing a window of several SHALL NOT ask for that reason, since nothing ends.

The name SHALL be what the other side says about itself, or the address that the SSH server has seen. The service SHALL cut it to 64 characters without control and direction characters. It SHALL decide nothing.

#### Scenario: Back at the computer
- **WHEN** a laptop has used a Screen of the app and has left before the user returns
- **THEN** the app says that this laptop was there and until when

#### Scenario: Quitting under a device
- **WHEN** the user quits the app while a laptop has one of its Screens open
- **THEN** the app asks first and names the laptop, and ends nothing if the user stays

#### Scenario: A moved pane
- **WHEN** a pane that a device has attached moves to another Screen
- **THEN** the other Screen has the mark

#### Scenario: A device that only looks at the list
- **WHEN** a device is connected and has no terminal attached
- **THEN** no Screen has a mark, quitting does not ask because of it, and nothing is said when it has left

### Requirement: Desktop Without Its Application
An application that quits, by a command of its own or because the system ends it in an orderly way, SHALL say so to its desktop, the private service that holds its Screens, with a `closed` control frame of the code `closed` before it ends the connection. It SHALL NOT say so where nobody has asked for its end: after a failure of its connection, of its own work with the desktop, or of the display. A desktop whose connection ends without that word SHALL go on for two minutes as if the application were there, with all Screens, viewers, managed jobs, forwards and shared ports. An application that takes the desktop over in that time SHALL get all of it, and SHALL NOT have to wait for what the lost one had open. After that time the desktop SHALL end as if the application had quit. An application that is lost again within ten seconds SHALL NOT extend the time. While a device is connected to the desktop (see Open Desktop On Other Devices), it SHALL go on beyond that time, and the two minutes SHALL begin again when the last one leaves. A desktop that has neither a Screen nor an open host (see `remote-screens`, Hosts Of A Lost Application) SHALL NOT wait.

An ordinary launch SHALL take over a desktop that waits, and otherwise start one with a fresh workspace. It SHALL NOT displace an application that is connected. A desktop that a version with Screens kept beyond a quit has left with such Screens SHALL be resumed as well, after one that waits, until its Screens are closed. This version SHALL keep none beyond a quit.

#### Scenario: A crash
- **WHEN** the application dies and another one is launched within two minutes
- **THEN** all Screens return with their original processes

#### Scenario: A host that does not answer
- **WHEN** the lost application was connected to a host that does not answer, and another one is launched at once
- **THEN** it gets the desktop, although the connection to that host has yet to end

#### Scenario: Nobody comes
- **WHEN** two minutes pass after the loss without another application
- **THEN** the desktop ends with its Screens and jobs, and the next launch has a fresh workspace

#### Scenario: A desktop that brings its application down
- **WHEN** every application that takes the desktop over is lost again within ten seconds
- **THEN** the desktop ends two minutes after the first loss, and the next launch has a fresh workspace

#### Scenario: A failure that the application survives
- **WHEN** the application has lost its service and offers to start again
- **THEN** a desktop that is still there waits for that start

#### Scenario: The display fails
- **WHEN** the display server ends under a running application, and with it the application
- **THEN** the desktop waits as after a crash

#### Scenario: An application of an earlier version
- **WHEN** an application that does not say that it quits leaves the desktop
- **THEN** the desktop ends two minutes later

#### Scenario: Only the Screens of a host
- **WHEN** the application is lost with Screens of `vm1` open and without a local Screen, and another one is launched within two minutes
- **THEN** that one takes the desktop over and connects `vm1`

#### Scenario: Someone works there from afar
- **WHEN** the application is lost while a laptop uses one of its Screens, and the laptop leaves an hour later
- **THEN** the Screens go on all that time, and the desktop ends two minutes after the laptop has left, unless an application has taken it over

#### Scenario: All desktops have their application
- **WHEN** an application is launched while every running desktop has a connected one
- **THEN** it gets a fresh private workspace and leaves every running desktop alone

#### Scenario: Screens kept by an earlier version
- **WHEN** an earlier version has quit with a kept Screen, and this version is launched
- **THEN** the Screen is back with its terminals, and once it is closed there, the next launch starts a backend of its own version

### Requirement: Older Backend Of A Desktop
The native desktop SHALL surface a local service reported by `build.get` with lower SemVer precedence than the app. It SHALL distinguish the running version from the app version and explain the lifetime of existing terminals. An explicit fresh start (`--fresh-desktop`) SHALL start a desktop of the app's own version without taking over one that waits, for that launch only. Starting another desktop this way SHALL leave every current desktop and independent daemon in place. Failure to launch SHALL leave the current application usable. An explicit backend override SHALL NOT be described as the app's bundled backend.

#### Scenario: An older desktop after an upgrade
- **WHEN** an app takes over a private desktop running an earlier release and a fresh desktop is requested
- **THEN** the app identifies both versions and opens a separate desktop using the normal installation for this app without closing or moving any existing terminal

#### Scenario: A fresh start fails
- **WHEN** the application cannot start the fresh desktop
- **THEN** it reports the failure and the original desktop remains available

#### Scenario: An ordinary launch after a fresh start
- **WHEN** a desktop waits for its lost application and a fresh start is followed by an ordinary start
- **THEN** only the ordinary start takes the waiting desktop over

#### Scenario: No evidence of an older local service
- **WHEN** the reported version is absent, invalid, newer or equal in precedence to the app
- **THEN** the desktop gives no warning that the local service is older

### Requirement: Starting The App Again
A window whose service has ended or could not be started SHALL offer to start the application again. That SHALL be an ordinary launch with the options of the running application, and with `--reconnect-host TARGET` for each host that had Screens in one of its windows when the service ended, or that was lost before (see `remote-screens`, Hosts Of A Lost Application) and has had none in a window since. Where these name no WSL target, the new one chooses it as at any launch. The running application SHALL end only once the new one has been started, and SHALL start one for all of its windows.

#### Scenario: Start again
- **WHEN** the user takes the offer
- **THEN** another application starts, the hosts that were open are connected again (see remote-screens, Hosts Of A Lost Application), other remembered hosts return as after any launch, and so do the Screens of a service that is still there (see Desktop Without Its Application), and the old application ends with all of its windows, also when the one that was asked has closed meanwhile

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

## MODIFIED Requirements

### Requirement: Desktop App Hosting On macOS And Linux
On macOS and Linux the desktop app SHALL always start an owned embedded local service without a UI TCP listener. The runtime SHALL be hosted by a private helper. Its Screens and managed jobs SHALL end when the app quits. What happens to them when the app is gone without having quit is defined in Desktop Without Its Application, and who else reaches them in Open Desktop On Other Devices. The app SHALL NOT by itself start, restart, update or stop an independent local daemon, adopt its keepers or modify its discovery/workspace files. By itself it SHALL ask a running one for nothing but its version and its list of Screens, which it names and offers (see `remote-hosts`, Daemon Of The Own Machine); it SHALL connect to that daemon only after the user has chosen its Screens or the notice about its version, or has chosen to have the Screens back at start. Existing, incompatible, unreachable, stale or corrupt daemon discovery SHALL not change desktop startup. Persistent local access remains explicit through `splitty daemon start`.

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
The native Windows app SHALL run its local embedded backend in the selected supported WSL 2 distribution through inherited pipes using `desktop-handoff open` for ordinary startup. It SHALL need no localhost forwarding. A daemon in that distribution SHALL be treated like an independent local daemon on Linux (see Desktop App Hosting On macOS And Linux). On exit it SHALL say that it quits (see Desktop Without Its Application), close input, wait up to 3 seconds, then terminate only its owned bridge if needed, never the distribution. Without a usable WSL distribution it SHALL report that it needs one and start no backend.

#### Scenario: App exit stops the backend
- **WHEN** the Windows app quits
- **THEN** its sessions end, without requiring a TCP connection

#### Scenario: App or bridge dies
- **WHEN** the Windows app or its bridge into WSL dies while WSL goes on
- **THEN** the backend waits with all of its Screens for another launch, as described in Desktop Without Its Application

#### Scenario: Backend does not stop in time
- **WHEN** the owned backend does not stop within 3 seconds
- **THEN** the app terminates its bridge only and leaves unrelated WSL work running

#### Scenario: Repeated start for the same distribution
- **WHEN** the app is started a second time while an instance runs with the same distribution
- **THEN** the second instance starts a backend of its own, or takes one over that waits, and leaves the first instance's backend and sessions running

#### Scenario: Remote only
- **WHEN** the Windows app starts on a machine without WSL
- **THEN** it reports that it needs a WSL distribution and starts neither a backend nor a host connection

#### Scenario: WSL localhost forwarding unavailable
- **WHEN** WSL localhost forwarding is disabled or unavailable
- **THEN** the local desktop's terminal, API and file traffic still works through the owned pipes

### Requirement: Embedded Service Lifetime
An embedded server SHALL keep its workspace and sessions only in memory, for the lifetime of its process. It SHALL NOT read a persisted workspace at startup, SHALL NOT write one, and SHALL NOT register itself in `daemon.json`. When its native child backend reaches end-of-file on its inherited input, or the desktop app that owns it in-process exits, it SHALL close all sessions and stop. The private service of a desktop app follows Desktop Without Its Application instead.

#### Scenario: Embedded service starts empty
- **WHEN** the desktop app's embedded service starts while a `state.json` from a daemon exists in the configuration directory
- **THEN** the embedded server starts with an empty workspace and leaves `state.json` untouched

#### Scenario: Closed input ends sessions
- **WHEN** the launcher of `desktop-backend --transport native-v1 --backend embedded` closes the child's input
- **THEN** every terminal session it hosts is closed before the process exits

## REMOVED Requirements

### Requirement: Starting The Desktop App Again
**Reason**: `--resume-desktop` goes with retention, and with it the scenario about an application that was started with it.
**Migration**: Everything else is in Starting The App Again.
