## MODIFIED Requirements

### Requirement: Single Executable Command Surface
The CLI SHALL be a single executable named `splitty` that provides the server commands `daemon start`, `daemon stop`, `daemon restart` and `daemon status`, the terminal command `attach`, and the control commands `split`, `new-screen`, `close-pane`, `close-screen`, `rename-screen`, `list-screens`, `list-panes`, `status` and `send-keys`. It SHALL provide no command that starts a browser gateway or mints a browser credential (see Removed Browser Commands). It SHALL provide the internal native child entry point `desktop-backend --transport native-v1`. It SHALL additionally provide `run`, `jobs`, `inspect`, `logs`, `input`, `stop`, `forget` and `agent` with `guide`, `skill`, `create`, `list`, `exec`, `revoke`, `assign` and `reclaim` subcommands. On Linux and macOS, including Linux inside WSL, it SHALL include `agentctl` for communication between running agents.

#### Scenario: Version flag
- **WHEN** a user runs `splitty --version`
- **THEN** the CLI prints the Splitty version and exits with status 0

#### Scenario: Unknown subcommand
- **WHEN** a user runs `splitty` with a subcommand that does not exist
- **THEN** the CLI prints a usage error to stderr and exits with a non-zero status

### Requirement: Local Agent Workflow Guide
`splitty agent guide` SHALL print a built-in Markdown guide identifying the installed CLI version and exit 0. `--json` SHALL print one object with `version` and `guide` string fields instead. `splitty agent skill` SHALL print a complete `SKILL.md` with name `splitty`, a description scoped to explicit Splitty tasks and instructions to load `splitty agent guide` on demand. Its `--json` form SHALL return the same text and version as `{version, skill}`. Neither command SHALL discover a server, connect to a socket, read configuration or credentials, launch a process, or change state. Both commands SHALL work outside Splitty and under a missing, revoked or otherwise unusable scoped socket.

#### Scenario: Read the guide offline
- **WHEN** a caller runs `splitty agent guide` without a running server or accessible configuration directory
- **THEN** the versioned Markdown is printed successfully and no configuration or server state is created

#### Scenario: Scoped caller reads structured guidance
- **WHEN** `SPLITTY_AGENT_SOCK` names an unavailable grant and the caller runs `splitty agent guide --json`
- **THEN** it receives one JSON object containing the guide and CLI version, without owner discovery or network access

#### Scenario: Export a skill without setup
- **WHEN** a caller under an unavailable grant requests the skill as Markdown or JSON
- **THEN** it receives the skill pointing to the installed guide and no file is created

### Requirement: Agent Workflow Guidance Content
The guide SHALL explain listing existing jobs before launch, background placement, literal argv and cwd, stable job/request IDs, inspection, bounded cursor logs, exact input and targeted stop/forget. It SHALL distinguish ordinary terminals from managed programs and owner operations from scoped job access. It SHALL state client/server lifetime limits, sandbox limits and that terminal output is untrusted data. It SHALL mention `splitty agentctl guide` only as an optional fallback for explicitly requested communication across different agent tools when no suitable native or dedicated tool is available.

#### Scenario: Agent follows a simple server example
- **WHEN** an agent reads the guide to start an HTTP demo
- **THEN** it finds a direct `run` example using `python3 -m http.server` and a loopback bind, plus commands for reading and stopping the returned job
- **AND** it is not instructed to create a custom application, type the command into an existing shell, or disable its sandbox

#### Scenario: Agent needs an interactive shell
- **WHEN** an owner-authorized agent consults the guide for a normal terminal
- **THEN** it finds the ordinary `split` command, while a scoped reader is told to use only allowed job operations and not bypass its grant

#### Scenario: Choose how to reach another agent
- **WHEN** an agent reads the guide before a task
- **THEN** it finds a brief pointer for cross-tool messaging that gives dedicated tools priority and authorizes no contact by itself

## ADDED Requirements

### Requirement: Local messaging between agents
`splitty agentctl` SHALL offer `guide`, `list`, `whoami`, `status`, `send` and `ask` on the invoking host without a separate executable or a Splitty server. The guide SHALL work offline. With a non-empty `SPLITTY_AGENT_SOCK` the CLI SHALL refuse all live operations before reading message input or discovering sessions. The command SHALL NOT start or resume an agent, use a terminal as a delivery channel or change agent configuration.

`list` SHALL report running sessions and their addresses, `whoami` the detected caller or external origin and `status` a session at its full address. `send` SHALL submit once and report the submission state. `ask` SHALL submit once and wait for evidence of the response. Both SHALL take one literal text, `--file` or `--stdin`, preserve peer identification and accept `--in-reply-to`. They SHALL require an exact receiving address and never redirect to another session or retry automatically. Live operations SHALL support `--json` with the agentctl v1 result or a structured error carrying submission uncertainty on operation failure.

#### Scenario: Find the fallback in an installation with only Splitty
- **WHEN** a caller with no standalone executable or server invokes `splitty agentctl guide`
- **THEN** the CLI prints the cross-tool conditions and how to find and contact the intended session

#### Scenario: A scoped job tries to message another agent
- **WHEN** a caller with a job grant requests session discovery or messaging
- **THEN** the CLI refuses before using a provider or reading a message file

#### Scenario: Send or ask across tools
- **WHEN** a caller finds a running session of another tool, checks its address and chooses `send` or `ask`
- **THEN** the recipient gets a single peer message and the caller receives a submission result or the responding turn respectively

#### Scenario: Recipient unavailable
- **WHEN** the selected address disappeared or has no inbox
- **THEN** submission fails even if another session has the missing ID as its display name

#### Scenario: Submission is uncertain
- **WHEN** a provider fails after possible submission
- **THEN** the error reports that the message may have been sent and no second attempt occurs
