## ADDED Requirements

### Requirement: Open Desktops Of A Host
The server on a host SHALL find the desktop apps that are open there for its account and admit devices (see `server-modes`, Open Desktop On Other Devices) by asking their private services, which name their version, protocol, instance and Screens. It SHALL find them also where the app has a configuration directory of its own (see Host Server Apart From The Desktop App), and SHALL use nothing else of that app. It SHALL start nothing for this. One that refuses, does not answer within two seconds or runs a version without this access SHALL be left out.

A bridge to the daemon SHALL tell its client of them with `host.desktops`, once after the daemon's welcome and again within a few seconds after one has opened, has closed or has other Screens. The bridge SHALL send this by itself, so it does not depend on the version of the daemon. A client SHALL leave out entries that are not valid, and everything beyond 8 desktops with 200 Screens each.

The address of an open desktop is `<target>/<instance>`, with the SSH target of its host and 32 lowercase hexadecimal digits. Each open desktop is addressed by itself, and an app that starts again has another address.

#### Scenario: App open beside the daemon
- **WHEN** a client connects to a host whose daemon has two Screens while Splitty is open there with three
- **THEN** the handshake names both lists, and the bridge says the same about the open app

#### Scenario: The app is opened later
- **WHEN** a client is connected to a host, and Splitty is opened there
- **THEN** the client is told of it within a few seconds, without another login

#### Scenario: Open app on a Mac
- **WHEN** a client connects to a Mac on which the desktop app is open
- **THEN** its Screens are offered, although the server that answers and the app have separate configuration directories

#### Scenario: App of an earlier version
- **WHEN** Splitty is open on the host in a version without this access
- **THEN** nothing is offered for it, and the Screens of the daemon are there as before

#### Scenario: A service that hangs
- **WHEN** the service of an open app does not answer
- **THEN** the handshake leaves it out and does not fail

## MODIFIED Requirements

### Requirement: Remote Handshake
`splitty remote-handshake --json` SHALL print one format-2 JSON object and no credential: the answering server's version, mux protocol, absolute path and transport versions; daemon running state, PID, version, protocol, instance, transportVersion, startedAt, keepsSessions and started; its ordered screen summaries; and as `desktops` the open desktops of the account (see Open Desktops Of A Host), each with version, protocol, instance, transportVersion, PID, startedAt and ordered screen summaries. When no daemon is running, the screen list SHALL be empty. `--ensure-daemon` SHALL start a missing private-endpoint daemon without a port hint, never stop/replace a running one. Failure SHALL go to stderr with status 1.

#### Scenario: Handshake without a daemon
- **WHEN** no daemon runs and no ensure option is given
- **THEN** output reports running false and no screens with status 0

#### Scenario: Daemon started by the handshake
- **WHEN** a missing daemon is requested with `--ensure-daemon`
- **THEN** the new daemon has no TCP listener and output reports started true and its native transport/instance

#### Scenario: Daemon of another version
- **WHEN** a different daemon version already runs
- **THEN** it is left running and its actual capabilities are reported separately from the answering binary

#### Scenario: Daemon that keeps its sessions
- **WHEN** discovery says keepsSessions true
- **THEN** the handshake preserves that value, treating a missing legacy field as false

#### Scenario: Legacy daemon
- **WHEN** a format-2 answering binary discovers a live legacy daemon
- **THEN** it reports native transport as unsupported without opening legacy TCP or replacing the daemon; read-only private owner/keeper probes may assess eligibility for confirmed migration

### Requirement: Remote Bridge
`splitty remote-bridge --transport native-v1` SHALL relay the negotiated native client connection between its inherited stdin/stdout and the verified daemon client endpoint on the host. With `--desktop <instance>` it SHALL relay it to that open desktop instead (see Open Desktops Of A Host), with `--device <name>` as the name of the client's computer, and SHALL need no daemon. Frames SHALL retain order and text/binary payloads, with a maximum of 16 MiB and rejection of invalid framing before application dispatch. Stdout SHALL contain only protocol bytes. EOF or a clean daemon close SHALL end with status 0; a missing daemon or desktop, failed ownership check or incompatible transport SHALL produce bounded stderr diagnostics and status 1.

#### Scenario: Welcome through the bridge
- **WHEN** a compatible daemon runs and native bridge negotiation completes
- **THEN** the first application event is that daemon's mux.welcome, after transport negotiation

#### Scenario: No daemon
- **WHEN** no daemon runs
- **THEN** the bridge reports it on stderr and exits with status 1 without opening TCP

#### Scenario: Remote path is not a local destination
- **WHEN** the host reports a path in discovery
- **THEN** only the host-side bridge resolves its configured endpoint and the client opens no local socket at the supplied path

#### Scenario: Bridge to an open desktop
- **WHEN** the bridge starts with the instance of an open desktop
- **THEN** the first application event is the welcome of that desktop's service, also where no daemon runs

#### Scenario: The desktop has closed
- **WHEN** the bridge starts with an instance that is not open any more
- **THEN** it says so on stderr and exits with status 1, without leading to the daemon or to another desktop

### Requirement: Daemon Of The Own Machine

Where the daemon that SSH clients of the same account use runs on the machine of the app's service, the app SHALL name it with its version, also while it has no Screens. Where it has Screens, the app SHALL offer them as Screens of this computer. It SHALL NOT open them by itself, and it SHALL NOT start or install a daemon for the offer. Opened, they SHALL follow the rules for the Screens of a host: detaching or closing the app leaves them running, a lost connection is built again, and other clients of the daemon can show them at the same time. The connection SHALL NOT use SSH and SHALL ask for no login. The Screens of a daemon that this version cannot use SHALL NOT be offered. Such a daemon SHALL be named only while it is older than the app's service, which can replace it.

While its version has lower SemVer precedence than the app, the app SHALL say so without being asked and without a connection, by the rules for a connected host (see `remote-screens`, Host Update). An unknown or unparseable version SHALL give no notice. Choosing the notice SHALL connect to the daemon and lead to its update. The app SHALL install, start and stop nothing before the user has confirmed that update, and afterwards it SHALL NOT go on naming the version that was replaced.

An address on the loopback interface in such a Screen SHALL mean the machine as it is: a link or a port SHALL open directly, and no port SHALL be forwarded or shared. An SSH target SHALL stay one, also when its name is `localhost`, and no text that a user types as a target SHALL lead to the daemon of the own machine.

#### Scenario: Back at the computer
- **WHEN** a user has worked over SSH in three Screens of the daemon of a computer, and then starts the app on that computer
- **THEN** the app offers the three Screens, and a click opens them with their running programs, without a login

#### Scenario: Both at once
- **WHEN** such a Screen is open in the app, and a client that is connected over SSH shows it too
- **THEN** both show the same Screen, and closing the app ends nothing in it

#### Scenario: Link to a development server
- **WHEN** a program in such a Screen listens on port 5173 and the user opens its link
- **THEN** `http://localhost:5173` opens, and no port is forwarded

#### Scenario: SSH through a tunnel
- **WHEN** the user connects to the SSH target `localhost:2222`, behind which another machine answers
- **THEN** it is a host as before, whose ports are forwarded

#### Scenario: No daemon
- **WHEN** no daemon runs
- **THEN** nothing is offered or named and nothing is started

#### Scenario: Daemon without Screens
- **WHEN** a daemon of the app's version runs without Screens
- **THEN** the app names it with its version, offers no Screens and gives no notice

#### Scenario: Old daemon without Screens
- **WHEN** the daemon runs version 0.7.16 without Screens and the app of version 0.8.0 is started
- **THEN** the app says that this daemon is older than the app, and it has connected to nothing, installed nothing and stopped nothing

#### Scenario: Update from the notice
- **WHEN** the user chooses the notice and confirms the update
- **THEN** the daemon runs the version that was offered, its sessions go on, and the notice is gone

#### Scenario: Old daemon that the app cannot use
- **WHEN** the running daemon is older than the app's service and speaks a protocol that this version does not support
- **THEN** the app says that it is older and offers none of its Screens
- **AND** a daemon of such a protocol that is newer is not named
