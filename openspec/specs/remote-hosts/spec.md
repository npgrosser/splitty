# remote-hosts Specification

## Purpose
Defines what a remote host needs for Splitty and how a client installs its own server there over SSH: probing the host, the payload sources, the per-version install directories and their cleanup. How the client then reaches the host's daemon is covered by `cli`; the integrity rules of the install by `access-control`.

## Requirements

### Requirement: Supported Hosts
A remote host SHALL be reachable with the system `ssh` client and SHALL run Linux or macOS (`uname -s` `Linux` or `Darwin`) with a POSIX `sh`, `uname`, `mkdir`, `mktemp`, `cat`, `tar`, `gzip`, `ls`, `rm`, and `sha256sum` or `shasum`; a macOS host, which has no `/proc`, also `ps`. Any user SHALL be allowed, including root. A host with another kernel MUST be reported with a message naming the kernel it runs, before anything is uploaded. The supported architectures are `x86_64` (`uname -m` also `amd64`) and `aarch64` (also `arm64`). The client SHALL install only a server it holds for the host's kernel and architecture (see Payload Sources), and the check that the unpacked server runs guards against a mismatch.

#### Scenario: Unsupported kernel
- **WHEN** the hub probes a host whose `uname -s` is neither `Linux` nor `Darwin`
- **THEN** it reports `remote.error` with code `unsupported_host`, saying that only Linux and macOS hosts are supported and naming the kernel it found, without uploading anything

#### Scenario: Root on the host
- **WHEN** the SSH user on the host is root
- **THEN** the install and the connect proceed as for any other user

#### Scenario: aarch64 host
- **WHEN** the hub of a released static `splitty` for x86_64 opens a Linux host whose `uname -m` is `aarch64` or `arm64` and that has no Splitty
- **THEN** it installs the aarch64 server it carries

#### Scenario: macOS host
- **WHEN** a released client connects to a host whose `uname -s` is `Darwin` and `uname -m` is `arm64`, and that has no Splitty
- **THEN** it installs the macOS arm64 server it carries and connects as to a Linux host

### Requirement: Server Installation
Before it asks the host for its daemon, the hub SHALL probe the host in one SSH call for its kernel, architecture, home directory, and whether the client's own version is installed in `~/.local/share/splitty/remote/<version>/` with a checksum marker that matches the client's payload, and the version of an installed server below `~/.local/share/splitty/remote/` that a daemon runs from.
- When the version is installed and matches, the client SHALL use it without uploading anything.
- Otherwise, when a daemon runs from an installed server of another version and the connection carries no confirmed update, the client SHALL use that server for the handshake and the bridge and SHALL upload nothing. When the daemon it answers for cannot be used as it is (a legacy daemon, one without the native transport, or one of a mux protocol the client does not speak), the client SHALL install its own version as below and ask again, so that what it offers is decided as before.
- In every other case, and for a connection that carries a confirmed update, it SHALL upload the payload over the SSH connection's standard input into a new directory of mode 0700 below `~/.local/share/splitty/remote/`, verify the payload's SHA-256 checksum on the host, unpack it, check that the unpacked server runs on the host (`splitty --version`), record the checksum as the marker, and only then move it to `~/.local/share/splitty/remote/<version>/`, replacing a broken install of the same version.
- A host with neither `sha256sum` nor `shasum` SHALL get nothing installed, and the client SHALL say that the host lacks a SHA-256 tool, not that the upload was corrupted.
- It SHALL report the `install` step, naming the version, the host and the architecture.
- After an install, and whenever the probe found the version installed, the client SHALL run the installed server by its absolute path for every later command on the host.

A `splitty` that the user installed on the host elsewhere SHALL NOT be changed or removed.

#### Scenario: Host without Splitty
- **WHEN** a client with a payload connects to a Linux x86_64 host that has no Splitty
- **THEN** it installs the server to `~/.local/share/splitty/remote/<version>/`, verifying its checksum on the host, and runs the handshake there by that path

#### Scenario: Already installed
- **WHEN** the client's version is installed on the host with a matching marker
- **THEN** the client uploads nothing and uses the installed server

#### Scenario: Corrupted upload
- **WHEN** the bytes that arrive on the host do not match the payload's checksum
- **THEN** nothing is moved to `~/.local/share/splitty/remote/<version>/`, the temporary directory is removed, and the hub reports the checksum failure as `remote.error` with code `install`

#### Scenario: Host without sha256sum
- **WHEN** the host has `shasum` but no `sha256sum`
- **THEN** the checksum is verified with `shasum -a 256` and the server is installed

#### Scenario: Payload does not run on the host
- **WHEN** the unpacked server cannot run on the host, for example because its architecture does not match
- **THEN** nothing is moved into place and the client reports that the server does not run on the host

#### Scenario: A compatible older daemon runs
- **WHEN** a client of version 0.6.0 connects to a host whose daemon runs from `~/.local/share/splitty/remote/0.5.0/splitty` and speaks a mux protocol the client supports
- **THEN** the client uploads nothing, runs the handshake and the bridge with the 0.5.0 server, and connects

#### Scenario: A confirmed update installs
- **WHEN** the user confirms the update of that host
- **THEN** the client installs its 0.6.0 server and replaces the daemon as Host Update describes

#### Scenario: A kept server whose daemon cannot be used
- **WHEN** the daemon that runs from an installed older server speaks a mux protocol the client does not support
- **THEN** the client installs its own version, asks the host again, and reports the host as incompatible with its update plan

### Requirement: Payload Sources
The client SHALL take the server it installs from the first available of these sources:
1. the archive named by the environment variable `SPLITTY_REMOTE_PAYLOAD`, a gzip-compressed tar archive with the server binary `splitty` and its `shell-integration` directory at the top level;
2. an archive of that layout built into the client for the host's kernel and architecture, with its checksum computed when the client was built. The Linux x86_64 and aarch64 archives and the macOS x86_64 and aarch64 archives are named at build time by `SPLITTY_REMOTE_PAYLOAD_X86_64`, `SPLITTY_REMOTE_PAYLOAD_AARCH64`, `SPLITTY_REMOTE_PAYLOAD_DARWIN_X86_64` and `SPLITTY_REMOTE_PAYLOAD_DARWIN_AARCH64`. The released static server for x86_64 carries the other three, and the released Linux and macOS desktop apps carry all four in the service that opens SSH connections;
3. the client itself, when it is a static Linux build for the host's architecture and the host runs Linux, together with the `shell-integration` directory next to it if there is one.

The checksum the host verifies SHALL be computed by the client over the exact bytes it sends. When no source fits the host, the client SHALL install nothing and run `splitty` from the host's `PATH` instead. When that is missing too, its error SHALL name both ways out: installing `splitty` on the host, or a client that carries a server for the host's architecture.

#### Scenario: Development payload
- **WHEN** `SPLITTY_REMOTE_PAYLOAD` names an archive built by `packaging/windows/build-wsl-payload.sh` and the host has no Splitty
- **THEN** the hub of a client started with that variable installs the server from that archive

#### Scenario: No payload and no splitty on the host
- **WHEN** the client has no payload for the host and the host has no `splitty` in its `PATH`
- **THEN** the client reports that `splitty` is not installed on the host and that a client with a server for the host's architecture would install it, and installs nothing

#### Scenario: Desktop app on an aarch64 host
- **WHEN** a released Linux or macOS desktop app opens a host on aarch64 without Splitty
- **THEN** its local service installs the aarch64 server the app carries

#### Scenario: A Linux server is not offered to a Mac
- **WHEN** a client carries only the Linux payloads and connects to a macOS arm64 host without Splitty
- **THEN** it uploads nothing and looks for `splitty` in the host's `PATH`

#### Scenario: An older installed daemon is retained
- **WHEN** a freshly installed macOS desktop connects to a compatible, verified, older keeper-backed daemon running from an installed server on a supported host
- **THEN** the local service can offer its matching replacement while keeping the running version until explicit confirmation
- **AND** opening this connection alone neither uploads the replacement nor stops the daemon

### Requirement: Old Server Versions Removed
After installing a version, the client SHALL remove every other version directory below `~/.local/share/splitty/remote/` whose server binary no process on the host is running. A version that a process runs, such as the daemon, SHALL be kept. On a host without `/proc`, the running executables SHALL be taken from `ps`.

#### Scenario: Daemon of an older version keeps running
- **WHEN** the host's daemon runs from `~/.local/share/splitty/remote/0.1.0/` and a client of version 0.2.0 installs its server
- **THEN** both version directories remain, and the daemon keeps running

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

### Requirement: Protocol Version
The server SHALL have a protocol version, an integer that changes when the mux/session application protocol changes incompatibly; it is 1. A daemon SHALL record its protocol version in `daemon.json` (see `server-modes`). A `daemon.json` without it SHALL count as protocol 1. A client that relays the protocol to a host's daemon SHALL use the daemon's protocol version from the handshake to decide whether it can talk to that daemon; it supports its own protocol version and the one before. Native transport support SHALL be negotiated independently; mux compatibility alone SHALL not authorize a legacy TCP fallback.

#### Scenario: Older info file
- **WHEN** `daemon.json` has no `protocol` field
- **THEN** the handshake reports the daemon's protocol version as 1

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

### Requirement: SSH Client
The client SHALL reach hosts with the system's OpenSSH client: on Windows with `%SystemRoot%\System32\OpenSSH\ssh.exe` when that file exists and with `ssh` from `PATH` otherwise, on other systems with `ssh` from `PATH`. On Windows it SHALL start `ssh` without a console window. The user's SSH configuration, keys and agent of that client apply.

#### Scenario: Windows without WSL
- **WHEN** a client on Windows connects to a host and `C:\Windows\System32\OpenSSH\ssh.exe` exists
- **THEN** it runs that `ssh.exe`, and no console window appears

### Requirement: Known Hosts
A client SHALL know two kinds of hosts:
- **Recent hosts**, recorded in `recent-hosts.json` in the client's configuration directory as `{"version": 1, "hosts": [{"target": "<target>", "lastConnected": <seconds since the Unix epoch>}]}`, most recent first, at most 20 entries. Recording a target moves it to the front, or adds it there. The file SHALL be replaced atomically, with mode 0600 in an owner-only directory. A file that cannot be read or parsed SHALL count as empty and be replaced on the next record.
- **Configured hosts**, the names on the `Host` lines of the user's SSH configuration (`~/.ssh/config`, on Windows `%USERPROFILE%\.ssh\config`) and of the files it includes with `Include`, where `~` is expanded, relative paths are resolved against the `.ssh` directory, and `*` and `?` match file names. Names with `*` or `?`, and names starting with `!`, SHALL be skipped. The client SHALL only read these files.

The list of known hosts SHALL be the recent hosts first, then the configured hosts not already listed, in the order of the files, then hosts with a saved display alias that are not already listed, each target once. Hidden targets SHALL be excluded. Alias-only entries SHALL have source `recent` without a connection timestamp. A name that is not a valid target (see `access-control`, Remote Access Through SSH Tunnel) SHALL be left out of both.

#### Scenario: DevPod workspaces
- **WHEN** DevPod wrote `Host api.devpod` into `~/.ssh/config`
- **THEN** `api.devpod` is a configured host

#### Scenario: Patterns skipped
- **WHEN** `~/.ssh/config` has `Host *.internal !bastion jump`
- **THEN** only `jump` is a configured host

#### Scenario: Included files
- **WHEN** `~/.ssh/config` has `Include config.d/*` and `~/.ssh/config.d/work` names `Host vm2`
- **THEN** `vm2` is a configured host

#### Scenario: Reconnect to a recent host
- **WHEN** `vm1` is the third recent host and the user connects to it again
- **THEN** `vm1` is the first recent host and appears once

#### Scenario: Corrupted file
- **WHEN** `recent-hosts.json` holds something that is not the format above
- **THEN** there are no recent hosts, and the next record replaces the file with one entry

### Requirement: Host Display Preferences And Removal
The client SHALL keep optional display aliases and hidden markers keyed by canonical SSH target in `remote-host-preferences.json` in its private configuration directory, atomically written with mode 0600. An alias SHALL NOT change an SSH target or connection identity. Aliases SHALL be trimmed, contain at most 200 Unicode characters and no controls; null or blank input SHALL clear an alias. Missing or corrupt preference files SHALL read as empty, and invalid saved rows SHALL be discarded individually.

Forgetting a host SHALL remove its recent entry, alias and cached screen directory and persist a hidden marker, including for a configured SSH alias. It SHALL NOT edit SSH configuration, end sessions or port forwards, or remove open-screen references. Automatic hub reconnection and directory observations SHALL NOT reveal a hidden host. Explicit re-addition or a successful explicit CLI/desktop connection SHALL reveal it. Metadata changes SHALL preserve unrelated hosts under concurrent clients.

#### Scenario: Alias is display metadata
- **WHEN** the user assigns Home Lab to `me@192.0.2.44`
- **THEN** that alias survives restart, the real target remains available, and connecting still uses `me@192.0.2.44`

#### Scenario: Forget a configured host
- **WHEN** the user removes a host also present in SSH configuration
- **THEN** it remains absent from saved suggestions after restart and automatic reconnect, and its active sessions and forwards continue

#### Scenario: Re-add a host
- **WHEN** the user explicitly enters a forgotten target again
- **THEN** its hidden marker is cleared and it can appear in the host list again

#### Scenario: Alias survives recent-history eviction
- **WHEN** a host with a saved display alias leaves the 20-entry recent history
- **THEN** it remains discoverable by its target and display alias until forgotten or its alias is cleared

### Requirement: Host Server Apart From The Desktop App
On a macOS host, the client SHALL run every command of the server it installed (the handshake, `daemon stop`, `remote-bridge` and the job commands of the CLI) with the environment variable `SPLITTY_CONFIG_DIR` set to `<home>/.config/splitty`, `<home>` being the home directory the probe reported. That server's daemon, configuration, saved state, templates, known hosts and control sockets thereby live apart from those of a Splitty desktop app or CLI of the same user, which keep `~/Library/Application Support/splitty`. The variable SHALL reach the daemon and its panes, so that the `splitty` installed next to the server reaches the same daemon from a pane. On a Linux host the client SHALL NOT set it.

#### Scenario: Mac with the desktop app
- **WHEN** a hub connects to a Mac whose user runs the Splitty desktop app, and starts a daemon there
- **THEN** the daemon writes `daemon.json` to `~/.config/splitty`, the desktop app keeps its own server and sessions, and neither attaches to the other's daemon

#### Scenario: Update of a macOS host
- **WHEN** the user updates a macOS host from the hub
- **THEN** only the daemon in `~/.config/splitty` is stopped and replaced, and the desktop app on that Mac keeps running with its sessions

#### Scenario: A job on a macOS host
- **WHEN** the CLI starts a job on a Mac on which the hub has installed a server
- **THEN** the job runs in the daemon of `~/.config/splitty`, whose Screens the hub shows

### Requirement: Host Group Order
The client SHALL keep the order in which the user arranged its host groups in `remote-host-order.json` in its private configuration directory, `{"version":1,"order":[target,…]}` with at most 256 canonical SSH targets, each once, atomically written with mode 0600. A missing or corrupt file SHALL read as empty; invalid or repeated saved targets SHALL be discarded individually. Forgetting a host SHALL remove it from the order; reading or changing it SHALL NOT connect to a host.

#### Scenario: Order survives a restart
- **WHEN** the user arranges `vm2` before `vm1` and the client restarts
- **THEN** the order read back lists `vm2` before `vm1`

#### Scenario: Forgotten host leaves the order
- **WHEN** the user forgets `vm1`, which is in the order
- **THEN** the order no longer lists `vm1`, and the other targets keep their order

#### Scenario: Corrupt order file
- **WHEN** `remote-host-order.json` holds something that is not the format above
- **THEN** the order is empty, and the aliases in `remote-host-preferences.json` are unaffected

### Requirement: Remote Relay
`splitty remote-relay` SHALL serve the host side of a reverse forward for a client that reaches the host over SSH, on Linux hosts:
- `splitty remote-relay prepare` SHALL create the directory `relay` in the server's run directory owner-only (or make an existing one owner-only, refusing a symbolic link or a directory of another owner), check that `/proc/net/tcp` is readable, remove socket files there that refuse connections and are older than one minute, print exactly one JSON line `{"version":1,"dir":"<absolute path>"}` and exit with status 0. Without `/proc/net/tcp` it SHALL print the reason to standard error and exit with status 1.
- `splitty remote-relay serve --port <port> --socket <path>` SHALL accept only a socket path directly inside that directory, named by 16 lowercase hex characters and `.sock`. It SHALL wait up to 10 seconds for the socket to exist, refuse it unless it is a socket owned by its own user, make it owner-only, listen on `127.0.0.1:<port>` and, where the host has IPv6 loopback, `[::1]:<port>`, and then print the line `SPLITTY_RELAY_READY_V1` on standard output. When it cannot, it SHALL print one line `SPLITTY_RELAY_FAILED_V1 <code> <message>` with the code `host_port_conflict` (a listener address in use), `listen` (another failure to listen), `socket` or `unsupported`, and exit with status 1.
- For each accepted connection whose client socket belongs to its own user, the relay SHALL connect to the socket and relay bytes both ways until either side closes. Other connections SHALL be closed at once.
- The relay SHALL end when its standard input ends or nothing arrives on it for 45 seconds, and SHALL remove its socket when it ends.

#### Scenario: Prepare
- **WHEN** a client runs `splitty remote-relay prepare` on a Linux host
- **THEN** it prints one JSON line with version 1 and an absolute directory that exists with mode `0700`

#### Scenario: Port in use on the host
- **WHEN** a program on the host listens on `127.0.0.1:11434` and a client starts `remote-relay serve --port 11434` with a valid socket
- **THEN** the relay prints `SPLITTY_RELAY_FAILED_V1 host_port_conflict` and a message, and exits with status 1

#### Scenario: Socket outside the relay directory
- **WHEN** a client starts `remote-relay serve` with a socket path outside the relay directory
- **THEN** the relay refuses it with code `socket` and listens on nothing

#### Scenario: Heartbeat lost
- **WHEN** a relay is serving and nothing arrives on its standard input for 45 seconds
- **THEN** it closes its listeners, removes its socket and exits

### Requirement: Confirmed Legacy Daemon Migration
Handshake discovery of a legacy daemon SHALL report either a bounded migration offer or a blocked reason, without changing that daemon. An offer SHALL require an older keeper-backed daemon, the matching replacement binary, verified owner/process identity and compatible live keepers. A client SHALL expose migration only as an explicitly confirmed action; ordinary connect, Retry and reconnect SHALL NOT migrate a legacy daemon. The confirmation SHALL identify the versions and explain that keeper-managed sessions continue while clients reconnect.

The host SHALL revalidate the conditional proof immediately before signaling only the verified process generation, then start the replacement with keeper adoption and require a fresh native handshake. Changed discovery, unsupported process identity guarantees, incompatible or missing keepers, a newer daemon or a mismatched replacement SHALL refuse before signaling. No legacy TCP connection, session-ending option or forced termination SHALL be introduced. An ambiguous result, cancellation or reconnect SHALL NOT replay a migration request; another migration needs another explicit confirmation.

#### Scenario: Confirm migration of an eligible legacy host
- **WHEN** an eligible legacy host reports a migration offer and the user confirms it
- **THEN** one conditional migration runs, the new native daemon adopts the compatible keeper sessions and the app connects using fresh service identity

#### Scenario: Retry without confirmation
- **WHEN** an ordinary connection or Retry encounters a legacy daemon
- **THEN** it reports the offer or blocked reason and leaves the daemon and its sessions unchanged

#### Scenario: Conditional proof is no longer valid
- **WHEN** the process generation, owner, daemon discovery or keeper eligibility differs at migration time
- **THEN** migration refuses without signaling any process

#### Scenario: Unsupported migration platform
- **WHEN** the host cannot provide the process-identity guarantees required for legacy migration
- **THEN** it reports a blocked reason and manual migration guidance, without a weaker signaling or TCP fallback

#### Scenario: Migration result is lost
- **WHEN** SSH ends after a confirmed migration might have begun
- **THEN** migration is not replayed automatically; an ordinary later connection may discover the result without another migration request

### Requirement: Bounded Host Preparation
Preparing a host terminal connection SHALL have a fixed ten-minute ceiling shared by every client path through the hub. An install payload upload MAY exceed the ordinary two-minute command deadline while writes progress; it SHALL stop after at most eight minutes or sixty seconds without a successful stdin write. After stdin completes, command output/process completion SHALL have at most two minutes. No-input setup commands SHALL retain that two-minute bound. Preparation messages and unrelated stdout/stderr activity SHALL NOT extend upload or overall preparation deadlines. Framing and service negotiation SHALL retain their five-second limits.

Cancellation or a deadline SHALL terminate only the attempt's owned workers and retain admission until their exit is observed. It SHALL NOT repeat admitted mutations or weaken checksum verification before installation publication.

#### Scenario: Slow progressing installation
- **WHEN** an initial payload upload takes more than two minutes but progresses within its idle and total limits
- **THEN** the preparation wrappers allow it to finish and proceed to verified daemon discovery

#### Scenario: Stalled upload with output activity
- **WHEN** the stdin upload makes no write progress for sixty seconds while the process still produces output
- **THEN** setup fails and its owned worker is terminated and reaped before releasing worker capacity

#### Scenario: Continuously progressing upload exceeds total limit
- **WHEN** upload writes keep progressing but the upload takes eight minutes
- **THEN** setup fails without renewing its deadline from progress

#### Scenario: Upload finished but command stalls
- **WHEN** stdin has completed and the command does not finish within two minutes
- **THEN** setup fails rather than consuming the remaining host-preparation allowance indefinitely

#### Scenario: Preparation cancelled during upload
- **WHEN** the owning connection is cancelled while stdin is blocked
- **THEN** setup is cancelled immediately and worker capacity remains reserved until exit is observed

### Requirement: SSH Questions Of The Local Service
A local service that runs `ssh` for its hub SHALL hand the questions OpenSSH asks its askpass program (passwords, key passphrases, host key confirmations) to its local clients, never to the terminal it may have been started from. `ssh.prompts.get` (HTTP `GET /api/remote/ssh-prompts`) SHALL list the pending questions with their identifier, host target, question text and whether it is a confirmation; `ssh.prompts.answer` (HTTP `POST /api/remote/ssh-prompts`, body `{id, answer}`, `answer` `null` to cancel) SHALL settle one question once and report `{accepted}`. Both are local hub operations: remote-window connections and host relays SHALL be refused them.

A service that announces `ssh-prompts-v1` in `mux.welcome` SHALL send `{"type":"ssh.prompts.changed"}` on its local main connections when a question appears or goes, and once after the greeting while questions are pending. The notification SHALL carry neither question text nor answer, MAY coalesce, and SHALL not be sent on remote-window connections or into host relays.

The native client SHALL show the questions of its local service, whether that service is embedded or the WSL backend, read with `ssh.prompts.get` after each notification, and answer through the service; it SHALL not poll a service that announces the capability, and it SHALL not hand the service an askpass program of its own (provisional, tbd). Without the capability it SHALL poll `ssh.prompts.get` at most once a second and stop at the first refused read (provisional, tbd). A question the user dismisses SHALL be answered with a cancel.

#### Scenario: A password question reaches the native window
- **WHEN** `ssh` asks for a password while the local service connects a host for a native window
- **THEN** the service sends `ssh.prompts.changed`, the window reads the question with `ssh.prompts.get` and shows it
- **AND** the answer the user gives reaches the waiting `ssh` through `ssh.prompts.answer`, and the next read no longer lists the question

#### Scenario: Questions of the WSL backend
- **WHEN** the native app on Windows runs its local service in WSL and that service's `ssh` asks a question
- **THEN** the question reaches the app's window over the backend's connection like one of an embedded service, and no further app process or window is started for it

#### Scenario: Dismissed question
- **WHEN** the user cancels or closes a question
- **THEN** the client answers it with `null`, `ssh` gets no answer and the authentication is cancelled

#### Scenario: Pending before the client connected
- **WHEN** a local main client connects while a question is pending
- **THEN** it receives `ssh.prompts.changed` after the greeting and can read and answer the question

#### Scenario: Restricted connections
- **WHEN** a remote-window connection or a host relay is connected while questions appear
- **THEN** it receives no `ssh.prompts.changed`, its welcome lacks `ssh-prompts-v1`, and its `ssh.prompts.get` and `ssh.prompts.answer` are refused

#### Scenario: Older local service
- **WHEN** the native client's local service does not announce `ssh-prompts-v1`
- **THEN** the client polls `ssh.prompts.get` at most once a second and answers as above
- **AND** when the service refuses the read, the client stops polling and shows no question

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
