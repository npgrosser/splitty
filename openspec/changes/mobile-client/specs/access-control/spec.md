# Spec Delta

## MODIFIED Requirements

### Requirement: Remote Access Through SSH Tunnel
A remote service SHALL be reached through SSH with the system client, or on a mobile system with the app's own SSH client, and a validated target, using an exec stream to its private client endpoint. A target MUST match `[user@]host[:port]` (bracketed IPv6 allowed); option-like targets, Unicode dash lookalikes, whitespace and controls MUST be rejected before SSH starts, by the hub with `remote.error` code `invalid_target`. No terminal-server TCP port or credential SHALL be required on the host. Command/stream connections SHALL disable configured local/remote/dynamic forwards, agent/X11 forwarding and PTYs. The app's own client SHALL read no SSH configuration and SHALL refuse every channel, forward and agent request a host opens towards it. Deliberate forwarding connections SHALL retain their configured-forward checks and owned-process lifetime.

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

#### Scenario: Host opens a channel towards the app
- **WHEN** a host asks the app's own SSH client for an agent, X11 or forwarded connection
- **THEN** the client refuses it, and the terminals of that host go on

## ADDED Requirements

### Requirement: Device Key Of The Mobile App
The mobile app SHALL authenticate with a key created on the device and held by the system's key store in a form that no program, the app included, can read out. The private half SHALL appear in no file, log, message or backup. The key store SHALL sign with it only for a limited time after the user confirmed who they are, with a biometric of the system's strong class or the device's PIN, pattern or password. On a device without a screen lock the app SHALL create no key. Deleting the key SHALL need a confirmation that says which hosts will refuse the app afterwards and that a host keeps the public half until it is removed there.

#### Scenario: First start
- **WHEN** the app starts for the first time
- **THEN** it has a key of its own whose public half can be copied and shared, and its private directory holds no private key

#### Scenario: Login long after the last confirmation
- **WHEN** the app has to log in to a host and the key store no longer accepts the last confirmation
- **THEN** the system asks the user, and the host receives a login only after they confirmed

#### Scenario: Declined login
- **WHEN** the user closes that question
- **THEN** the connection ends without a login, and the app does not try again by itself

#### Scenario: Screen lock removed
- **WHEN** the user removes the device's screen lock
- **THEN** the key never signs again, and the app says so and offers to create a new one once there is a screen lock

#### Scenario: Data moved to another device
- **WHEN** the system restores the app's data on another device
- **THEN** the app has a new key there, and hosts that knew the old one refuse it until the new one is added

#### Scenario: Key store without the key
- **WHEN** the key store no longer has the key the app created
- **THEN** the app says so and offers to create a new one, and does not replace it silently

### Requirement: Lock Of The Mobile App
The mobile app SHALL be locked when it starts and when it returns after at least five minutes in the background, the time the device slept included. A locked app SHALL show nothing of its hosts, Screens, terminals, chats, dialogs or questions, and SHALL start no login, and SHALL pass no input to them, until the user confirmed who they are as for the device key. Open connections and what runs on the hosts SHALL go on. A host cannot tell whether an app is locked, so the lock protects the device's access and replaces no rule of the host.

#### Scenario: Return after a while
- **WHEN** the app was in the background for six minutes with a terminal open, and the user shows it again
- **THEN** it shows its lock and the system's question, and the terminal of before only after the confirmation

#### Scenario: Short change to another app
- **WHEN** the user returns to the app after one minute
- **THEN** it shows the terminal of before without a question

#### Scenario: Confirmation open when the app was left
- **WHEN** the app asked whether to close a terminal, and the user returns to it after six minutes
- **THEN** the locked app neither shows the question nor takes an answer, and it is there again after the confirmation

#### Scenario: Connection needed while locked
- **WHEN** a host has to be connected again while the app is locked, also while the device key still accepts the last confirmation
- **THEN** the login waits, and one confirmation serves the lock and the login

### Requirement: Host Keys Pinned By The Mobile App
The app's own SSH client SHALL check the key a host presents before it authenticates. Pins that cannot be read or saved SHALL end the connection as well, and SHALL not make a known host pass for a new one. A host without a pinned key SHALL be presented to the user with the key's SHA-256 fingerprint, and pinned per address and port only on their confirmation. A key that differs from the pinned one SHALL end the connection before any authentication, with both fingerprints shown, and SHALL be accepted only after the user removed the pin in a separate step.

#### Scenario: New host
- **WHEN** the user connects to a host for the first time and confirms its fingerprint
- **THEN** the app connects, and later connections to that address and port ask nothing while the key is the same

#### Scenario: Changed key
- **WHEN** a host presents another key than the pinned one
- **THEN** the connection ends, no user name, key or password reached the host, and reconnecting by itself stops

#### Scenario: Rejected fingerprint
- **WHEN** the user does not confirm the fingerprint of a new host
- **THEN** nothing is pinned, and the host received no authentication

### Requirement: Passwords In The Mobile App
Where a host does not accept the device key but offers a password or keyboard-interactive login, the app SHALL ask the user and send the answer to that host only. It SHALL store no answer. An answer MAY serve further SSH connections of the same connection attempt and SHALL be forgotten with it. After such a login the app MAY offer to add the device key to the user's `~/.ssh/authorized_keys` on that host, and SHALL do so only on confirmation, keeping the file's other lines.

#### Scenario: Password for the first login
- **WHEN** a host refuses the device key, the user enters the password and confirms adding the key
- **THEN** the host's `authorized_keys` has one more line with the device's public key, with every earlier line unchanged, and the next connection asks for no password

#### Scenario: Reconnect without an accepted key
- **WHEN** the connection to a host that took a password is lost
- **THEN** the app asks for the password again instead of using an earlier answer

### Requirement: Mobile App On The Device
The mobile app SHALL open no network listener on the device other than the loopback port of a forward the user asked for. Ports found on a host SHALL not be forwarded without the user's action, since every app on the device can reach a loopback port. The app SHALL export no component to other apps apart from its start, and SHALL keep its data out of the system's backups.

#### Scenario: Port found on a host
- **WHEN** a program on a connected host starts to listen on a port
- **THEN** the app may show it, and no port opens on the device until the user forwards it

#### Scenario: Forward for the network
- **WHEN** a forward is asked for on an address other than loopback
- **THEN** the app refuses it, and nothing listens

#### Scenario: Forward ended
- **WHEN** the user stops a forward, or the app ends
- **THEN** its loopback port is closed
