## ADDED Requirements

### Requirement: Jobs On A Host
`run`, `jobs`, `inspect`, `wait`, `logs`, `input`, `stop` and `forget` SHALL accept `--host <target>`, with a target as in Remote Access Through SSH Tunnel (`access-control`). The command SHALL then act on the daemon of that host instead of a local one: it SHALL run the same command with the Splitty of that host and pass on its output, its diagnostics and its exit status. Arguments SHALL reach the host's command unchanged, whatever characters they hold. The pane, the screen and the server of the caller's environment SHALL have no effect on the host.

#### Scenario: Start, wait and read
- **WHEN** a caller runs `splitty run --host vm1 --cwd '~/app' --json -- codex 'Fix the "export" test'`, then `wait` and `logs` with `--host vm1` and the returned job ID
- **THEN** the program runs in a terminal of the daemon on `vm1` with exactly these arguments, and the results are those of that job

#### Scenario: The caller goes away
- **WHEN** the machine that started a job on a host is switched off
- **THEN** the job runs on, and its terminal is on a Screen of that host

#### Scenario: Input
- **WHEN** a caller pipes text into `splitty input <job-id> --host vm1`
- **THEN** the job on `vm1` receives exactly these bytes

#### Scenario: Wait interrupted by the caller
- **WHEN** a caller ends `splitty wait <job-id> --host vm1` with an interrupt
- **THEN** no `ssh` process of it stays behind, and the command on the host ends within 30 seconds

#### Scenario: Connection lost during a wait
- **WHEN** the connection breaks while `splitty wait <job-id> --host vm1` waits, and the host can be reached again within 30 seconds
- **THEN** the command goes on waiting, and a `--timeout` still counts from its start

### Requirement: Folder And Daemon Of A Host
With `--host`, `run` without `--cwd` SHALL start in the home directory of the host's user, never in the path of the caller's folder. `--cwd` SHALL name a folder on the host, where a leading `~/` is that user's home; the same SHALL hold for `--cwd` without `--host`. `run` SHALL start the host's daemon when none runs. The other commands SHALL start none and report that none runs.

#### Scenario: No folder given
- **WHEN** a caller in `/home/me/app` runs `splitty run --host vm1 -- make test`
- **THEN** the job starts in the home directory on `vm1`

#### Scenario: First job on a host
- **WHEN** no daemon runs on a host with an installed Splitty and a caller starts a job there
- **THEN** the daemon starts and runs the job, and both outlast the connection

#### Scenario: Nothing runs there
- **WHEN** a caller lists the jobs of a host without a running daemon
- **THEN** the command fails, names the host and starts no daemon

### Requirement: A Host That Cannot Be Used
A host that cannot be reached, that asks for a password or a confirmation, that has no Splitty, or whose Splitty does not know the command SHALL be reported with the host's name and what to do about it, with status 1, and with `--json` as one error with a stable code. The command SHALL neither install nor update anything there and SHALL ask the user nothing. An answer that is not that of the command SHALL be reported as an error too, never as a success. When the connection is lost or such an answer arrives after a launch may have reached the host, the error SHALL carry the request ID and say that the outcome is unknown. `@this-computer` SHALL be refused as a target.

#### Scenario: No login without a question
- **WHEN** a host asks for a password
- **THEN** the command fails without showing a prompt and says that it needs a login with a key

#### Scenario: No Splitty there
- **WHEN** a host has no Splitty
- **THEN** the command fails and says that opening the host in Splitty installs it

#### Scenario: An older Splitty there
- **WHEN** the Splitty of a host does not know `wait`
- **THEN** the command fails with the code `unsupported` and says that opening the host in Splitty offers the update

#### Scenario: An answer that is none
- **WHEN** the answer to `run --host` is cut off or is other JSON than a job
- **THEN** the command fails with the request ID and an unknown outcome

#### Scenario: Connection lost during a launch
- **WHEN** the connection ends while `run --host` waits for the answer
- **THEN** the error carries the request ID, and a retry with `--request-id` yields the same job instead of a second one
