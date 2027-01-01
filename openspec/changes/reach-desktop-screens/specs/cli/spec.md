## MODIFIED Requirements

### Requirement: Attach Target Selection
`<target>` SHALL name a pane or a session by its id, or by a prefix of at least 4 characters that matches exactly one pane or session id of the daemon and the open desktops of the account together (see Attach Server And Credential); a target that matches none or several SHALL fail with a command error naming the candidates. Without a target, on a terminal, the command SHALL list their panes bound to a session, numbered throughout, with screen name, pane title and working directory, and attach to the one the user picks. Where there are open desktops, their panes SHALL stand under a heading that says so. It SHALL NOT default to `SPLITTY_PANE_ID`. Plain-text pane listings SHALL render control and bidirectional formatting characters in metadata as visible replacement characters rather than terminal instructions or extra lines; JSON output SHALL retain JSON escaping.

#### Scenario: Pane by prefix
- **WHEN** a pane's id starts with `3f9a` and no other pane or session id does, and the user runs `splitty attach 3f9a`
- **THEN** the CLI attaches to that pane's session

#### Scenario: Ambiguous prefix
- **WHEN** two pane ids start with `3f9a` and the user runs `splitty attach 3f9a`
- **THEN** the CLI prints an error listing both panes and exits with status 1 without attaching

#### Scenario: Pick from the list
- **WHEN** the user runs `splitty attach` without a target against a daemon with three terminal panes and answers `2`
- **THEN** the CLI lists the three panes numbered 1 to 3 with screen name, title and working directory, and attaches to the second

#### Scenario: Not the current pane by default
- **WHEN** the user runs `splitty attach` without a target inside a Splitty pane
- **THEN** the CLI shows the list instead of attaching to the pane it runs in

#### Scenario: Own session refused
- **WHEN** the target resolves to the session named by the command's own `SPLITTY_SESSION_ID`
- **THEN** the CLI prints `Error: cannot attach to the session this command runs in` and exits with status 1

#### Scenario: Process metadata contains terminal controls
- **WHEN** a pane title or working directory contains control or bidirectional formatting characters
- **THEN** the attach listing displays visible replacements and does not execute terminal instructions or forge extra rows

### Requirement: Attach Server And Credential
`splitty attach` SHALL use the daemon recorded in the daemon info file and the desktops that are open for the account and admit devices (see `server-modes`, Open Desktop On Other Devices), never `SPLITTY_SOCK`, and SHALL verify and negotiate their private endpoints and use their native session stream, without a credential or TCP. A desktop that does not answer SHALL be left out. `--addr` and `--token` SHALL be usage errors with status 2. It SHALL print no credential. Without a daemon it SHALL use the keepers of this machine as well (Attach Without A Daemon), and where there is none of the three fail with a command error naming these ways.

#### Scenario: Daemon on this machine
- **WHEN** a daemon runs and the user runs `splitty attach <pane-id>` outside any pane
- **THEN** the CLI streams the session over the verified private daemon endpoint without a token or ticket
- **AND** no token or ticket appears in its output

#### Scenario: Inside a pane of an embedded server
- **WHEN** `splitty attach` runs in a pane whose `SPLITTY_SOCK` names an embedded server that admits no devices, while no daemon and no keeper runs
- **THEN** the CLI prints `Error: no Splitty to attach to (splitty attach uses the daemon, the Splitty that is open here, or the keepers of this machine)` and exits with status 1

#### Scenario: Explicit server
- **WHEN** the user runs `splitty attach --addr 127.0.0.1:9900 --token <token> <pane-id>`
- **THEN** the CLI exits with status 2 before contacting a server

#### Scenario: On a host over SSH
- **WHEN** the user runs `ssh -t me@192.0.2.10 splitty attach` and the host's daemon runs
- **THEN** the CLI on the host shows the pick list of that daemon's panes and attaches over its private endpoint

#### Scenario: Terminals of an open app
- **WHEN** a user has logged in over SSH to a computer where Splitty is open with a pane that runs a build, and runs `splitty attach`
- **THEN** the list holds that pane beside those of the daemon, and choosing it shows the build in the terminal and in the app at the same time

### Requirement: Attach Without A Daemon
Without a running daemon, `splitty attach` SHALL list and resolve its targets also among the live keepers of this machine (see `session-keepers`) and control the chosen keeper directly, without taking it over; a keeper another client controls SHALL fail with a command error. When a daemon takes the keeper over, the command SHALL continue through the daemon's session stream without showing the buffered output again.

#### Scenario: Attach while the daemon is stopped
- **WHEN** the daemon was stopped with `splitty daemon stop` and the user runs `splitty attach <pane-id>`
- **THEN** the terminal shows the session's output, and a line typed there reaches the process

#### Scenario: The daemon starts while attached
- **WHEN** a terminal is attached directly to a keeper and `splitty daemon start` runs
- **THEN** the terminal keeps showing the session without repeating its output, and typing keeps reaching the process

#### Scenario: Controlled by another terminal
- **WHEN** no daemon runs and another terminal already controls the target's keeper
- **THEN** the CLI prints an error that another client controls the session and exits with status 1
