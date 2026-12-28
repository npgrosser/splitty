# Spec Delta

## MODIFIED Requirements

### Requirement: SSH Client
On a desktop system the client SHALL reach hosts with the system's OpenSSH client: on Windows with `%SystemRoot%\System32\OpenSSH\ssh.exe` when that file exists and with `ssh` from `PATH` otherwise, on other systems with `ssh` from `PATH`. On Windows it SHALL start `ssh` without a console window. The user's SSH configuration, keys and agent of that client apply. The mobile app SHALL use an SSH client of its own with the device key, starting no program on the device; hosts, their handshake, installation and update SHALL otherwise behave the same.

#### Scenario: Windows without WSL
- **WHEN** a client on Windows connects to a host and `C:\Windows\System32\OpenSSH\ssh.exe` exists
- **THEN** it runs that `ssh.exe`, and no console window appears

#### Scenario: Mobile app
- **WHEN** the mobile app connects to a host that has no Splitty and is of a supported kind
- **THEN** it installs its own server there as the desktop app does, and starts no `ssh` program on the device

### Requirement: Payload Sources
The client SHALL take the server it installs from the first available of these sources:
1. the archive named by the environment variable `SPLITTY_REMOTE_PAYLOAD`, a gzip-compressed tar archive with the server binary `splitty` and its `shell-integration` directory at the top level;
2. an archive of that layout built into the client for the host's kernel and architecture, with its checksum computed when the client was built. The Linux x86_64 and aarch64 archives and the macOS x86_64 and aarch64 archives are named at build time by `SPLITTY_REMOTE_PAYLOAD_X86_64`, `SPLITTY_REMOTE_PAYLOAD_AARCH64`, `SPLITTY_REMOTE_PAYLOAD_DARWIN_X86_64` and `SPLITTY_REMOTE_PAYLOAD_DARWIN_AARCH64`. The released static server for x86_64 carries the other three, and the released Linux and macOS desktop apps carry all four in the service that opens SSH connections;
3. the client itself, when it is a static Linux build for the host's architecture and the host runs Linux, together with the `shell-integration` directory next to it if there is one.

The checksum the host verifies SHALL be computed by the client over the exact bytes it sends. When no source fits the host, the client SHALL install nothing and run `splitty` from the host's `PATH` instead, or without one there the newest server that a client installed below `~/.local/share/splitty/remote/` with a checksum marker. When both are missing, its error SHALL name both ways out: installing `splitty` on the host, or a client that carries a server for the host's architecture.

#### Scenario: Development payload
- **WHEN** `SPLITTY_REMOTE_PAYLOAD` names an archive built by `packaging/windows/build-wsl-payload.sh` and the host has no Splitty
- **THEN** the hub of a client started with that variable installs the server from that archive

#### Scenario: No payload and no splitty on the host
- **WHEN** the client has no payload for the host, and the host has no `splitty` in its `PATH` and no installed server
- **THEN** the client reports that `splitty` is not installed on the host and that a client with a server for the host's architecture would install it, and installs nothing

#### Scenario: Another version is installed
- **WHEN** a client without a payload connects to a host where no daemon runs, whose `PATH` has no `splitty`, and on which clients of other versions installed their servers
- **THEN** it uses the newest of these servers, whose daemon passes the same protocol checks as any other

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

## ADDED Requirements

### Requirement: Questions Of The App's Own SSH Client
The questions of the app's own SSH client (host key confirmations, passwords and keyboard-interactive prompts) SHALL reach the user as SSH Questions Of The Local Service describes, with `ssh.prompts.changed`, `ssh.prompts.get` and `ssh.prompts.answer`, and with the host target they belong to. A question that is dismissed, or whose connection attempt ended, SHALL count as cancelled and end that attempt without a retry.

#### Scenario: Unknown host key
- **WHEN** the app connects to a host whose key it does not know
- **THEN** a confirmation question with the target and the fingerprint is pending, and the connection goes on only after it was answered with yes

#### Scenario: Attempt ended while the question was open
- **WHEN** the user leaves the connection attempt while its password question is open
- **THEN** the question is gone, and a late answer to it is not accepted
