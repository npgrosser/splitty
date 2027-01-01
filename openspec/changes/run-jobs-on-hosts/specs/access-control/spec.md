## ADDED Requirements

### Requirement: Jobs On A Host Through The CLI
A job command with `--host` SHALL reach the host as the user who runs it, with the SSH client and the target validation of Remote Access Through SSH Tunnel, without prompts, forwards, agent forwarding or a PTY. It SHALL send the constant scripts of the host preparation and the job command, each dynamic value quoted for a POSIX shell. It SHALL pass on neither a socket nor a token of the caller, nor a variable that names its terminal, pane or conversation, whatever the SSH configuration sends. What the host answers SHALL be data: no character of it that a terminal acts on SHALL reach the caller's terminal, apart from line breaks and tabs, while `--json` keeps it as escaped text. It SHALL refuse to run below an agent grant. No route of the control socket and no operation of a grant SHALL open a connection to a host.

#### Scenario: Hostile arguments
- **WHEN** an argument of the program holds quotes, `$(…)`, backquotes, line breaks or a leading dash
- **THEN** the program on the host receives it unchanged, and the host's shell runs no part of it

#### Scenario: A configuration that sends variables
- **WHEN** an agent in a pane runs a job command with `--host`, and the SSH configuration has `SendEnv SPLITTY_* OSC7577_TOKEN`
- **THEN** the host receives none of these variables, and its command finds the server of the host

#### Scenario: Hostile answers
- **WHEN** logs, an error or a diagnostic of a host hold escape sequences
- **THEN** the caller's terminal shows their text and obeys none of them

#### Scenario: Under a grant
- **WHEN** a process with `SPLITTY_AGENT_SOCK` runs a job command with `--host`
- **THEN** it fails with `scope_denied` before `ssh` starts

#### Scenario: Option-like target
- **WHEN** a caller passes `--host -oProxyCommand=x`
- **THEN** the command fails as a usage error before `ssh` starts
