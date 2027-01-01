## ADDED Requirements

### Requirement: Wait For A Job
`splitty wait <job-id> [--since <cursor>] [--timeout <duration>] [--json]` SHALL wait until the job has an outcome (see `managed-jobs`, Waiting For A Job) and print the job with its `outcome` and `cursor`. Without `--timeout` it SHALL wait as long as that takes. `--since` takes the `cursor` of an earlier answer (see `managed-jobs`, Waiting For What Comes Next). A server without `job-wait-v1` SHALL be reported as needing an update.

#### Scenario: Wait for an agent
- **WHEN** a caller starts an agent with `splitty run` and waits for the returned job
- **THEN** the command returns when the agent's turn is over, with the job, `outcome` `done` and a cursor

#### Scenario: Wait for the answer to a follow-up
- **WHEN** the caller sends that agent another task and runs `splitty wait <job-id> --since <cursor>`
- **THEN** the command returns with the outcome of the new turn, also when that turn was over before it started

#### Scenario: Older server
- **WHEN** the server advertises `managed-jobs-v1` only
- **THEN** the command fails with the code `unsupported` and sends no request that waits

### Requirement: Statuses Of A Wait
`splitty wait` SHALL exit with status 0 for `done` and for a program that ended with exit code 0, with 3 for `blocked` and `idle`, where the program waits for input, with 4 for `error` and every other end of the program, and with 124 when `--timeout` is over. Then it SHALL print the job as it is, with `outcome` `timeout`. Failures of the command itself SHALL keep statuses 1 and 2.

#### Scenario: The agent asks
- **WHEN** the agent asks for a permission
- **THEN** the command exits with status 3 and prints the question's kind and message

#### Scenario: A failing program
- **WHEN** the program of the job exits with code 7 or by a signal
- **THEN** the command exits with status 4 and prints the code or the signal

#### Scenario: Out of time
- **WHEN** an agent still works after `--timeout 2s`
- **THEN** the command exits with status 124, prints `outcome` `timeout` and the cursor, and the agent works on

### Requirement: A Wait Outlasts Interruptions
`splitty wait` SHALL go on after an interruption of its connection to the server of up to 30 seconds, such as a daemon restart, also when it starts during one, and report a longer one as an error. That time counts for `--timeout`. It SHALL end within 30 seconds after the reader of its output has gone.

#### Scenario: Daemon restarted
- **WHEN** the daemon restarts while a command waits for an agent at work, and the agent finishes afterwards
- **THEN** the command returns with `done`

#### Scenario: Started during a restart
- **WHEN** a command starts to wait while the server does not answer, and the server is back within 30 seconds
- **THEN** the command waits for the job as usual

#### Scenario: Nobody reads the answer
- **WHEN** the process that reads the command's output ends while it waits
- **THEN** the command ends as well and the job runs on

### Requirement: The Agent Of A Job
`jobs`, `inspect` and `wait` SHALL name the conversation in a running job's terminal as `agent`, the address that `splitty agentctl` takes, when the records or reports of a supported agent name exactly one for that terminal. Otherwise, and under a job grant, the field SHALL be absent. The CLI SHALL look on the machine it runs on, send the agent nothing and load none of its history, and SHALL print the job without the field when the look takes longer than three seconds.

#### Scenario: Claude Code in a job
- **WHEN** a caller inspects a job in whose terminal Claude Code hosts a conversation
- **THEN** the job carries `agent` with `claude:` and the ID of that conversation, also after the user has started a new one in that terminal

#### Scenario: Codex in a job
- **WHEN** a caller inspects a job whose Codex has reported its thread to the terminal
- **THEN** the job carries `agent` with `codex:` and the ID of that thread

#### Scenario: Codex at its first task
- **WHEN** a caller inspects a job whose Codex reports no thread and whose title shows the first words of a task that only one thread of that directory has
- **THEN** the job carries `agent` with the ID of that thread, before the thread has a name

#### Scenario: No certain conversation
- **WHEN** nothing but a shared name or directory connects the terminal with one of several conversations, or the program is no agent
- **THEN** the job carries no `agent`

## MODIFIED Requirements

### Requirement: Single Executable Command Surface
The CLI SHALL be a single executable named `splitty` that provides the server commands `daemon start`, `daemon stop`, `daemon restart` and `daemon status`, the terminal command `attach`, and the control commands `split`, `new-screen`, `close-pane`, `close-screen`, `rename-screen`, `list-screens`, `list-panes`, `status` and `send-keys`. It SHALL provide no command that starts a browser gateway or mints a browser credential (see Removed Browser Commands). It SHALL provide the internal native child entry point `desktop-backend --transport native-v1`. It SHALL additionally provide `run`, `jobs`, `inspect`, `wait`, `logs`, `input`, `stop`, `forget` and `agent` with `guide`, `skill`, `create`, `list`, `exec`, `revoke`, `assign` and `reclaim` subcommands. On Linux and macOS, including Linux inside WSL, it SHALL include `agentctl` for communication between running agents.

#### Scenario: Version flag
- **WHEN** a user runs `splitty --version`
- **THEN** the CLI prints the Splitty version and exits with status 0

#### Scenario: Unknown subcommand
- **WHEN** a user runs `splitty` with a subcommand that does not exist
- **THEN** the CLI prints a usage error to stderr and exits with a non-zero status

### Requirement: Job Targeting And Retry Identification
For tab/split launches, the CLI SHALL use explicit pane/screen flags, otherwise the grant's configured anchor on a scoped socket, otherwise the caller's pane. That is the pane of the pane environment, except for a command that Codex runs in its shared service, whose environment names the pane that started the service: then it SHALL be the pane of the discovered server that shows the calling conversation, by the evidence of The Agent Of A Job. Missing targets SHALL fail without a global-active-screen fallback. The CLI SHALL resolve omitted cwd to its current directory. It SHALL generate a request ID when omitted and expose it on success and uncertain failures so the caller can retry that attempt. On the owner socket of a server with `job-wait-v1` it SHALL send the caller's pane and the address of the agent that runs it as `startedFrom`, as far as they are known.

#### Scenario: Lost launch response
- **WHEN** a launch transport fails after sending the request
- **THEN** the error reports its request ID and an unknown outcome, rather than claiming nothing started or retrying with a new ID

#### Scenario: No anchor outside a pane
- **WHEN** a user requests `run --tab` without explicit, grant or environment targets
- **THEN** the CLI reports a target error and sends no launch

#### Scenario: Started by an agent
- **WHEN** an agent in pane `p1` runs `splitty run --tab -- npm run dev`
- **THEN** the job opens beside `p1`, and its `startedFrom` names `p1` and the agent's address

#### Scenario: Started by Codex from its shared service
- **WHEN** Codex runs `splitty run --tab -- npm run dev` for the conversation in pane `p2`, in a service that pane `p1` has started
- **THEN** the job opens beside `p2`, and its `startedFrom` names `p2` and that conversation

#### Scenario: A conversation that no pane shows
- **WHEN** Codex runs `splitty run --tab` from its shared service and no pane of the server shows the calling conversation
- **THEN** the CLI sends no launch and its error names `--screen` and `--pane`
- **AND** `splitty run` without a placement starts the job on a new screen, with no pane in `startedFrom`

### Requirement: Structured Job Command Failures
With `--json`, job commands SHALL emit exactly one JSON result on stdout, including errors with a stable code and, when allocated, request/job identifiers. Diagnostics SHALL go to stderr. Usage errors SHALL exit 2, failed control operations 1, and successful operations 0, except that `wait` states the outcome in its status (see Statuses Of A Wait); inspecting an exited job SHALL not copy its process exit code into the CLI's exit status.

#### Scenario: Inspect an unsuccessful job
- **WHEN** `inspect <id> --json` successfully fetches a job that exited 7
- **THEN** the JSON reports `exitCode` 7 and the CLI exits 0

### Requirement: Agent Workflow Guidance Content
The guide SHALL explain listing existing jobs before launch, background placement, literal argv and cwd, stable job/request IDs, inspection, waiting with its outcomes and the cursor for a follow-up, bounded cursor logs, exact input and targeted stop/forget. It SHALL say how a job's `agent` leads to a message for that agent. It SHALL describe these as tools and prescribe no division of work between agents. It SHALL distinguish ordinary terminals from managed programs and owner operations from scoped job access. It SHALL state client/server lifetime limits, sandbox limits and that terminal output is untrusted data. It SHALL mention `splitty agentctl guide` only as an optional fallback for explicitly requested communication across different agent tools when no suitable native or dedicated tool is available.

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

#### Scenario: Learn when a started agent is done
- **WHEN** an agent that was asked to start another one reads the guide
- **THEN** it finds `splitty wait`, what each outcome asks for and how to wait for the answer to a follow-up, instead of a loop over the logs
