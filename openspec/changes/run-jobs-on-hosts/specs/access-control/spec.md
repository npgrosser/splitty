## ADDED Requirements

### Requirement: Jobs On A Host Through The CLI
A job command with `--host` SHALL reach the host as the user who runs it, with the SSH client and the target validation of Remote Access Through SSH Tunnel, without prompts, forwards, agent forwarding or a PTY. It SHALL send the constant scripts of the host preparation and the job command, each dynamic value quoted for a POSIX shell. It SHALL pass on neither an environment variable nor a socket or token of the caller. It SHALL refuse to run below an agent grant. No route of the control socket and no operation of a grant SHALL open a connection to a host.

#### Scenario: Hostile arguments
- **WHEN** an argument of the program holds quotes, `$(…)`, backquotes, line breaks or a leading dash
- **THEN** the program on the host receives it unchanged, and the host's shell runs no part of it

#### Scenario: Under a grant
- **WHEN** a process with `SPLITTY_AGENT_SOCK` runs a job command with `--host`
- **THEN** it fails with `scope_denied` before `ssh` starts

#### Scenario: Option-like target
- **WHEN** a caller passes `--host -oProxyCommand=x`
- **THEN** the command fails as a usage error before `ssh` starts
