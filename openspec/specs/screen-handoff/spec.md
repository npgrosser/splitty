# screen-handoff Specification

## Purpose

Carry ordinary terminal Screens across desktop exits by an explicit transfer of responsibility to a local daemon.

## Requirements

### Requirement: Explicit Screen retention
In every ordinary desktop an in-pane keep request SHALL transfer the entire eligible Screen to a compatible local daemon. The command SHALL start that daemon on demand. A repeat SHALL report the current state without creating another process for the Screen. Unsupported Screens and incompatible services SHALL fail without a partial transfer. A local Screen SHALL end when the application quits unless explicitly retained. Explicitly closing a retained Screen SHALL still end it.

#### Scenario: Losing the desktop
- **WHEN** the application quits, or two minutes have passed since it was lost, with one handed Screen and one private Screen
- **THEN** only the handed Screen survives with its layout, terminal identities, shell control endpoint and current virtual terminals

#### Scenario: Admission failure
- **WHEN** a Screen contains a managed job or a viewer, or its target is incompatible
- **THEN** no subset of the Screen changes lifetime

### Requirement: Brokered access and return
Only handed Screens SHALL be available through the handoff broker, also while a desktop waits for an application. A daemon restart SHALL recover their live references without respawning commands. After desktop exit a new desktop SHALL be able to resume the same helper automatically on ordinary launch, or by explicit identity for recovery. An ordinary launch SHALL get a desktop that waits for its lost application (see Desktop without its application) before one that was left with kept Screens. A desktop SHALL NOT displace a connected owner or merge separate live workspaces. Returning a Screen to a live desktop SHALL remove its daemon access before acknowledgement. A stale connection SHALL NOT acquire another Screen with a reused identity.

The native desktop SHALL surface a local service reported by `build.get` with lower SemVer precedence than the app. It SHALL distinguish the running version from the app version and explain the lifetime of existing terminals. An explicit fresh start (`--fresh-desktop`) SHALL bypass automatic resume for that launch only. Starting another desktop this way SHALL leave every current desktop, retained Screen and independent daemon in place. Failure to launch SHALL leave the current application usable. An explicit backend override SHALL NOT be described as the app's bundled backend.

#### Scenario: Reconnect and return
- **WHEN** the daemon restarts, a second desktop resumes the helper and takes back a Screen
- **THEN** the Screen disappears from the daemon catalog and ends with the new desktop

#### Scenario: Ordinary relaunch
- **WHEN** a desktop with two kept Screens exits and the application starts again with the same configuration
- **THEN** both Screens return together with their original terminals without a separate launcher or an instance argument

#### Scenario: Several desktops without an application
- **WHEN** one desktop has been left with a kept Screen and the application of another one has crashed since
- **THEN** the next launch gets the one after the crash, and a further launch the other

#### Scenario: Independent second launch
- **WHEN** all live desktops have connected owners
- **THEN** a new launch has a fresh private workspace and leaves every running desktop alone

#### Scenario: Unknown outcome
- **WHEN** the connection carrying a successful transfer response breaks
- **THEN** a fresh query resolves the decision and retrying the same operation cannot duplicate a process

#### Scenario: Private terminal
- **WHEN** an attachment names an untransferred terminal
- **THEN** the broker refuses access without exposing its contents

#### Scenario: An older desktop after an upgrade
- **WHEN** an app resumes a private desktop running an earlier release and a fresh desktop is requested
- **THEN** the app identifies both versions and opens a separate desktop using the normal installation for this app without closing or moving any existing terminal

#### Scenario: A fresh start fails
- **WHEN** the application cannot start the fresh desktop
- **THEN** it reports the failure and the original desktop remains available

#### Scenario: An ordinary launch after a fresh start
- **WHEN** a private desktop is waiting with a kept Screen and a fresh start is followed by an ordinary start
- **THEN** only the ordinary start resumes the waiting desktop

#### Scenario: No evidence of an older local service
- **WHEN** the reported version is absent, invalid, newer or equal in precedence to the app
- **THEN** the desktop gives no warning that the local service is older

### Requirement: Desktop handoff menu
The desktop SHALL show the confirmed retention state for its local Screens. The desktop SHALL use `desktopHandoff.get` and `desktopHandoff.update` only on its local main connection. A mutation SHALL identify the Screen by ID, revision and a session on it. It SHALL refuse stale selections and SHALL leave the previous lifetime intact on rejection.

#### Scenario: An outdated menu
- **WHEN** a Screen changes or the selected session no longer belongs to it before the action arrives
- **THEN** the helper refuses the update and the view can query the current state

#### Scenario: The two interfaces agree
- **WHEN** a Screen is retained in the desktop menu and then returned via the CLI
- **THEN** the daemon list and desktop both reflect the new state without restarting the shell

#### Scenario: Temporary socket resource pressure
- **WHEN** a helper or daemon temporarily cannot accept a connection
- **THEN** it preserves existing terminals and resumes accepting connections after recovery

### Requirement: Desktop without its application
An application that quits, by a command of its own or because the system ends it in an orderly way, SHALL say so to its desktop with a `closed` control frame of the code `closed` before it ends the connection. It SHALL NOT say so where nobody has asked for its end: after a failure of its connection, of its own work with the desktop, or of the display. A desktop whose connection ends without that word SHALL go on for two minutes as if the application were there, with all Screens, viewers, managed jobs, forwards and shared ports. An application that takes the desktop over in that time SHALL get all of it, and SHALL NOT have to wait for what the lost one had open. After that time the desktop SHALL end as if the application had quit. An application that is lost again within ten seconds SHALL NOT extend the time. A desktop that has neither a Screen nor an open host (see `remote-screens`, Hosts Of A Lost Application) SHALL NOT wait.

#### Scenario: A crash
- **WHEN** the application dies and another one is launched within two minutes
- **THEN** all Screens return with their original processes, kept or not

#### Scenario: A host that does not answer
- **WHEN** the lost application was connected to a host that does not answer, and another one is launched at once
- **THEN** it gets the desktop, although the connection to that host has yet to end

#### Scenario: Nobody comes
- **WHEN** two minutes pass after the loss without another application
- **THEN** the Screens that are not kept and their jobs end, kept Screens stay, and a desktop without kept Screens ends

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
- **THEN** what is not kept ends two minutes later

#### Scenario: Only the Screens of a host
- **WHEN** the application is lost with Screens of `vm1` open and without a local Screen, and another one is launched within two minutes
- **THEN** that one takes the desktop over and connects `vm1`
