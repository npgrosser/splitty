# cli Specification

## Purpose
The `splitty` command-line interface starts and manages the Splitty daemon, attaches a terminal to its sessions, and lets scripts and shells inside panes control a running server (split, close, list, send keys, run jobs, open files) without handling credentials.

## Requirements

### Requirement: Single Executable Command Surface
The CLI SHALL be a single executable named `splitty` that provides the server commands `daemon start`, `daemon stop`, `daemon restart` and `daemon status`, the terminal command `attach`, and the control commands `split`, `new-screen`, `close-pane`, `close-screen`, `rename-screen`, `list-screens`, `list-panes`, `status` and `send-keys`. It SHALL provide no command that starts a browser gateway or mints a browser credential (see Removed Browser Commands). It SHALL provide the internal native child entry point `desktop-backend --transport native-v1`. It SHALL additionally provide `run`, `jobs`, `inspect`, `wait`, `logs`, `input`, `stop`, `forget` and `agent` with `guide`, `skill`, `create`, `list`, `exec`, `revoke`, `assign` and `reclaim` subcommands. On Linux and macOS, including Linux inside WSL, it SHALL include `agentctl` for communication between running agents.

#### Scenario: Version flag
- **WHEN** a user runs `splitty --version`
- **THEN** the CLI prints the Splitty version and exits with status 0

#### Scenario: Unknown subcommand
- **WHEN** a user runs `splitty` with a subcommand that does not exist
- **THEN** the CLI prints a usage error to stderr and exits with a non-zero status

### Requirement: Machine-Readable Startup Output
A successful new `splitty daemon start` SHALL write `SPLITTY_CLIENT_SOCKET=<absolute path>` and `SPLITTY_INSTANCE=<instance>` to stdout, one per line and flushed individually, and no port, URL or credential. Native child stdout SHALL contain protocol frames only. Closing a reader of the text startup lines MUST NOT stop the service; a native child's connection closure follows Desktop Backend Child Lifetime.

#### Scenario: Serve handshake lines
- **WHEN** a user runs `splitty serve`
- **THEN** standard output holds no `SPLITTY_PORT`, `SPLITTY_BOOTSTRAP` or `SPLITTY_URL` line, and the command exits with status 2 as Removed Browser Commands specifies

#### Scenario: Daemon handshake line
- **WHEN** `splitty daemon start` has bound its private client endpoint
- **THEN** stdout contains its client socket and instance lines, no port line and no credential

### Requirement: Daemon Start Command
`splitty daemon start` SHALL securely bind its private client endpoint and acquire its instance lock before detaching, then return only once the daemon is serving. Bind/start failures SHALL exit with status 1 and a reason, naming `daemon.log` for detached-start failures. A registered live daemon SHALL be reported without replacement, including an explicit legacy indication when it lacks native transport. Non-Unix platforms SHALL fail with status 1. `--addr` and `--token` SHALL be usage errors with status 2; `SPLITTY_ADDR` SHALL not enable HTTP.

#### Scenario: Already running
- **WHEN** a daemon runs and `daemon start` is invoked
- **THEN** its PID and native endpoint or legacy status are reported and no second daemon starts

#### Scenario: Endpoint in use or unsafe
- **WHEN** the private client endpoint cannot be bound safely
- **THEN** the CLI reports the reason with status 1 without detaching or opening TCP

#### Scenario: Daemon fails to start
- **WHEN** the detached daemon fails before readiness
- **THEN** the CLI reports `Failed to start daemon: <reason>` and exits with status 1

#### Scenario: Old listener flag
- **WHEN** `daemon start --addr 127.0.0.1:9800` is invoked
- **THEN** it exits with usage status 2 without starting a daemon or binding a TCP port

#### Scenario: Port in use
- **WHEN** another process occupies port 9800 and `daemon start` is invoked without listener flags
- **THEN** a daemon can start on its private endpoint without attempting to bind the occupied TCP port

### Requirement: Daemon Stop and Status Commands
`splitty daemon stop` SHALL ask the running daemon to terminate gracefully, which leaves its sessions running in their keepers (see `session-keepers`), and wait up to about two seconds, then report either `Daemon stopped (pid=<pid>)` or that the daemon may still be shutting down. With `--end-sessions` it SHALL then end every kept session of the run directory, also when no daemon runs, wait up to 5 seconds for them and print `Ended <n> kept session(s)`. `splitty daemon status` SHALL print the daemon's PID, private client endpoint, start time and version. With `--json` and verified discovery, `splitty daemon status` SHALL instead print exactly one JSON object and exit with status 0, whether or not a daemon runs:
- `{"running": false}` when no daemon is running;
- otherwise `"running": true` with the daemon's `pid`, `clientSocket`, `socket`, `instance`, `transportVersion`, `startedAt` and `version` as its info file holds them, and no credential.

A running legacy record SHALL instead carry `running:true`, `legacy:true` and its known diagnostic fields, without fabricated native fields or automatic attachment to its recorded port.

When no daemon is running, both commands SHALL print `No daemon running` (`daemon status --json` prints its object instead), and SHALL remove a daemon info file that names a dead process only after taking the native instance lock and rereading the unchanged record. A live instance lock SHALL prevent stale cleanup or startup from unlinking a newer publication. Corrupt or unreadable discovery SHALL produce an explicit diagnostic and nonzero exit without deleting it or inferring absence. Without `--json`, `daemon status` SHALL then add the number of kept sessions, when there are any, and how to reach them.

#### Scenario: Stop a running daemon
- **WHEN** a daemon is running and the user runs `splitty daemon stop`
- **THEN** the daemon receives a termination request and the CLI reports that it stopped

#### Scenario: Stop keeps the sessions
- **WHEN** the user runs `splitty daemon stop` while a pane of the daemon runs a build
- **THEN** the build keeps running after the daemon has exited

#### Scenario: Stop and end the sessions
- **WHEN** the user runs `splitty daemon stop --end-sessions` while two panes of the daemon run shells
- **THEN** the daemon stops, both shells end, and the CLI prints `Ended 2 kept session(s)`

#### Scenario: Kept sessions without a daemon
- **WHEN** no daemon runs, two keepers do, and the user runs `splitty daemon status`
- **THEN** the CLI prints `No daemon running` and that 2 sessions are kept, to be adopted by `splitty daemon start` or shown with `splitty attach`

#### Scenario: Stale info file
- **WHEN** the daemon info file names a process that is no longer running and no live instance holds its lock
- **THEN** `splitty daemon status` prints `No daemon running (stale info file cleaned up)`
- **AND** the info file is removed

#### Scenario: Status races daemon publication
- **WHEN** status or startup observes a dead PID but a running or starting daemon holds the native instance lock
- **THEN** it does not remove or replace that daemon's discovery publication

#### Scenario: Corrupt discovery is not absence
- **WHEN** daemon status, stop or restart encounters corrupt or unreadable discovery
- **THEN** it exits nonzero with a diagnostic and preserves the record instead of inferring that no daemon exists

#### Scenario: Machine-readable status of a running daemon
- **WHEN** a daemon is running and the user runs `splitty daemon status --json`
- **THEN** the CLI prints one JSON object with `running` set to true and the daemon's pid, client and control socket paths, instance, transport version, start time and version, and exits with status 0

#### Scenario: Machine-readable status without a daemon
- **WHEN** no daemon is running and the user runs `splitty daemon status --json`
- **THEN** the CLI prints `{"running":false}` and exits with status 0

#### Scenario: Machine-readable status of a legacy daemon
- **WHEN** a live daemon has only legacy discovery metadata
- **THEN** JSON status marks it as legacy, reports known diagnostic fields and invents no private client endpoint

### Requirement: Server Discovery Order
When a non-empty `SPLITTY_AGENT_SOCK` is set, control commands SHALL use only that socket. Otherwise control commands SHALL locate the server in this order: (1) the control socket named by a non-empty `SPLITTY_SOCK`; (2) the control socket recorded in the daemon info file (`~/.config/splitty/daemon.json` on Linux) of a running daemon. Control commands SHALL reach a server only through these local sockets, never over TCP; `--addr` and `--token` SHALL be usage errors with status 2. The CLI MUST NOT read a credential from the environment. Unreachable or revoked scoped sockets MUST NOT fall back to owner discovery.

#### Scenario: Inside a Splitty pane
- **WHEN** a control command runs in an ordinary shell spawned by Splitty, with no scoped socket
- **THEN** the CLI talks to the server over the control socket named by `SPLITTY_SOCK`

#### Scenario: Outside a pane with a running daemon
- **WHEN** both socket variables are unset and a daemon is running
- **THEN** the CLI talks to the daemon over the control socket recorded in its info file

#### Scenario: Explicit target
- **WHEN** a control command is given `--addr 127.0.0.1:9800` and `--token <token>`
- **THEN** the CLI exits with usage status 2 before contacting a server, whether or not a daemon runs

#### Scenario: Token in the environment
- **WHEN** `SPLITTY_TOKEN` or `SPLITTY_SERVER` is set
- **THEN** the CLI ignores both variables

#### Scenario: Scoped discovery fails closed
- **WHEN** `SPLITTY_AGENT_SOCK` is set but unavailable while a normal daemon is discoverable
- **THEN** the command fails and sends no request to the daemon's owner socket

#### Scenario: Explicit target under a grant
- **WHEN** a scoped invocation supplies `--addr` and `--token`
- **THEN** the CLI exits with usage status 2 without contacting any server

#### Scenario: Incomplete explicit target
- **WHEN** only `--addr` or only `--token` is given
- **THEN** the CLI exits with usage status 2 before contacting a server

### Requirement: No Server Found
When discovery finds no server, a control command SHALL print `Error: no running Splitty server found (tried SPLITTY_SOCK, daemon.json)` to stderr and exit with status 1. An embedded server writes no daemon info file, so it SHALL be reachable by control commands only from its own panes, through `SPLITTY_SOCK`.

#### Scenario: Nothing running
- **WHEN** `SPLITTY_SOCK` is unset and no daemon is running
- **THEN** `splitty list-screens` prints the no-server error and exits with status 1

### Requirement: Implicit Pane and Screen Targeting
Control commands that act on a pane or screen SHALL use `--pane` and `--screen` when given, else `SPLITTY_PANE_ID` and `SPLITTY_SCREEN_ID` from the environment. If neither flag nor variable is present, the command SHALL fail with a command error (see Control Command Error Reporting).

#### Scenario: Current pane by default
- **WHEN** a user runs `splitty split` inside a Splitty pane
- **THEN** the pane and screen the shell runs in are split

#### Scenario: Explicit target overrides environment
- **WHEN** a user runs `splitty close-pane --pane <id> --screen <sid>` inside a pane
- **THEN** the named pane is closed, not the pane the shell runs in

#### Scenario: No target available
- **WHEN** `splitty close-screen` runs with no `--screen` and no `SPLITTY_SCREEN_ID`
- **THEN** the CLI reports the server's error and exits with status 1

### Requirement: Layout and Screen Commands
`split`, `close-pane`, `new-screen [--name <name>]`, `close-screen` and `rename-screen <name>` SHALL each submit one multiplexer operation through the mux operation endpoint (see `control-api`), whose effect is specified in `workspace-model`, and print a one-line confirmation on success. `split` SHALL request a `vertical` split (new pane below, stacked top to bottom; see `workspace-model`, Layout Tree Shape) by default and a `horizontal` split (new pane to the right, side by side) with `-H`/`--horizontal`. Plain-text pane listings SHALL render control and bidirectional formatting characters in metadata as visible replacement characters rather than terminal instructions or extra lines; JSON output SHALL retain JSON escaping.

#### Scenario: Default split
- **WHEN** a user runs `splitty split` inside a pane
- **THEN** the CLI requests a `vertical` split of that pane and prints `Split <pane-id> (vertical)`

#### Scenario: Horizontal split
- **WHEN** a user runs `splitty split -H`
- **THEN** the CLI requests a `horizontal` split and prints `Split <pane-id> (horizontal)`

#### Scenario: Named screen
- **WHEN** a user runs `splitty new-screen --name dev`
- **THEN** the CLI requests a new screen named `dev` and prints `Screen created (dev)`

### Requirement: Query Commands
`list-screens`, `list-panes` and `status` SHALL print human-readable output by default and the server's JSON response, pretty-printed, with `--json`. Human output of `list-screens` and `list-panes` is one tab-separated line per screen or pane, using `-` for missing values. A `list-panes` line SHALL end with `status=` and the state of the pane's program status (see `program-status`), followed by `:` and the kind for `blocked`, or `status=-` without one. With `--json`, a pane whose session holds a root status record SHALL carry it as `programStatus`.

#### Scenario: List screens
- **WHEN** a user runs `splitty list-screens` against a server with two screens
- **THEN** two lines are printed, each with id, name and pane count
- **AND** the active screen's id is followed by ` *`

#### Scenario: JSON output
- **WHEN** a user runs `splitty list-panes --json`
- **THEN** the CLI prints the target screen's panes as pretty-printed JSON

#### Scenario: List panes
- **WHEN** a user runs `splitty list-panes` inside a pane
- **THEN** each pane of that screen is printed as `<id>`, title, cwd, `session=<session-id>` and `status=<state>`, or `status=-` without a status

#### Scenario: Blocked agent in a pane
- **WHEN** the program of a pane has reported `blocked` with the kind `permission` and a user runs `splitty list-panes` for its screen
- **THEN** that pane's line ends with `status=blocked:permission`
- **AND** with `--json` the pane carries `programStatus` with the state `blocked` and the kind `permission`

#### Scenario: Status from inside a pane
- **WHEN** a user runs `splitty status` inside a Splitty pane
- **THEN** the output shows the control socket path as the server and `env` as the discovery source
- **AND** it shows the server mode, version, and the number of screens and sessions

### Requirement: Send Keys Command
`splitty send-keys <keys>` SHALL look up the session of the target pane and send `<keys>` to it as terminal input, after translating the escape sequences `\n`, `\t` and `\r` into newline, tab and carriage return. It SHALL print nothing on success.

#### Scenario: Run a command in the current pane
- **WHEN** a user runs `splitty send-keys "ls -la\n"` inside a pane
- **THEN** `ls -la` followed by a newline is written to that pane's session

#### Scenario: Pane without a session
- **WHEN** the target pane has no session
- **THEN** the CLI prints `Error: API error (404): no session for pane <id>` and exits with status 1

### Requirement: Control Command Error Reporting
Control commands SHALL exit with status 0 on success. On any failure they SHALL print a single `Error: <message>` line to stderr and exit with status 1, where a non-success HTTP response carrying a JSON `error` field is reported as `API error (<status>): <error>` and a transport failure as `request failed: <reason>`.

#### Scenario: Server rejects an operation
- **WHEN** the server answers a control command with status 400 and `{"error": "invalid op: …"}`
- **THEN** the CLI prints `Error: API error (400): invalid op: …` and exits with status 1

#### Scenario: Socket unreachable
- **WHEN** `SPLITTY_SOCK` names a socket that no server listens on
- **THEN** the CLI prints an `Error: request failed: could not reach <socket>: …` line and exits with status 1

### Requirement: Known Hosts Command
The hidden command `splitty remote-hosts --json` SHALL print the known hosts (see `remote-hosts`, Known Hosts) as one JSON array of objects, in the order of that list, each with `target`, `source` (`recent` or `ssh-config`) and, for recent hosts, `lastConnected` in seconds since the Unix epoch. Missing or unreadable files SHALL contribute nothing, and the command SHALL exit with status 0.

#### Scenario: Recent and configured hosts
- **WHEN** `vm1` is a recent host and `~/.ssh/config` names `Host api.devpod`
- **THEN** `splitty remote-hosts --json` prints an array with `vm1` (`recent`) first and `api.devpod` (`ssh-config`) after it

### Requirement: Run A Managed Job
`splitty run [--tab | --split <left|right|above|below> | --new-screen] [--background] [--name <name>] [--cwd <dir>] [--screen <id>] [--pane <id>] [--request-id <id>] [--json] -- <program> [args...]` SHALL start a managed job. The default placement SHALL be a new screen and all placements SHALL preserve existing focus. `--background` SHALL explicitly select that default focus behavior, not shell backgrounding.

#### Scenario: Start backend as an inactive tab
- **WHEN** `splitty run --tab --background --name backend --cwd ./backend --json -- npm run dev` runs with a valid anchor
- **THEN** it sends literal argv `npm`, `run`, `dev`, the absolute caller-resolved directory and a request ID, and prints the accepted job's identifiers and outcome as JSON

#### Scenario: Explicit shell syntax
- **WHEN** the program arguments contain spaces, semicolons, dollar signs or quotes
- **THEN** Splitty passes them literally; shell interpretation happens only when the caller explicitly launches a shell such as `sh -lc`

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

### Requirement: Job Inspection And Logs Commands
`jobs` SHALL list visible jobs and `inspect <job-id>` SHALL return one job's status and launch metadata; both SHALL support `--json`. `logs <job-id>` SHALL support `--tail <lines>`, `--since <cursor>`, `--limit <bytes>`, `--wait <duration>`, `--format text|raw` and `--json`, using the managed-jobs read contract. Defaults SHALL be text, the last 100 lines, 64 KiB and no wait; raw format SHALL require `--json` and return base64.

#### Scenario: Read incremental output
- **WHEN** a client calls `logs <id> --since <cursor> --wait 5s --json`
- **THEN** one bounded JSON result reports the data, next cursor, loss, more-data flag, job state and output completion, without human progress text on stdout

#### Scenario: Mutually exclusive selections
- **WHEN** both `--tail` and `--since` are given, or raw output is requested without JSON
- **THEN** the CLI exits with usage status 2 without reading output

### Requirement: Job Input Stop And Forget Commands
`input <job-id>` SHALL read at most 16 KiB of UTF-8 from stdin and send it unchanged only to that job; it SHALL not translate backslash escapes or append Enter. `stop <job-id>` and `forget <job-id>` SHALL implement the corresponding managed-jobs operations. All three SHALL support `--json` and never infer a target from UI focus.

#### Scenario: Exact input
- **WHEN** stdin contains a literal backslash followed by `n`
- **THEN** `input` sends those two bytes, not a newline, and reports oversized or invalid UTF-8 input before sending anything

### Requirement: Agent Grant Administration
`agent create --name <label> [--screen <id> --pane <id>]` SHALL create a grant, using pane environment targets when no anchor flags are supplied; `agent list` SHALL list grants. `agent revoke <id>`, `agent assign <id> --job <job-id>` and `agent reclaim --job <job-id>` SHALL administer access, with JSON output available. These commands SHALL require owner-socket discovery and SHALL be refused under scoped discovery or TCP targeting.

#### Scenario: Reclaim before privileged manual work
- **WHEN** the user runs `agent reclaim --job <id>` through the owner socket
- **THEN** the job keeps running under user ownership and the previous agent's access is withdrawn

### Requirement: Agent Exec And Resume
`agent exec <grant-id> -- <program> [args...]` SHALL resolve a live grant through the owner socket and launch a local client with `SPLITTY_AGENT_SOCK` set to that grant's socket and `SPLITTY_SOCK` removed. It SHALL make its own CLI available in the child's PATH while preserving the remaining search entries, through the stable CLI directory while its link names that same CLI (see `terminal-sessions`, Host CLI Follows The Daemon). It SHALL not create a new grant, stop jobs on client exit, transfer job ownership, or change the client's permission/sandbox settings. Its exit status SHALL reflect the launched client's result.

#### Scenario: Relaunch Claude
- **WHEN** the user exits `agent exec <id> -- claude` and later runs it again against the same server
- **THEN** Claude uses the same grant and its previous jobs remain accessible without rerunning them

#### Scenario: Client can find the CLI
- **WHEN** `agent exec` is invoked by absolute path and the client's inherited PATH does not contain that CLI's directory
- **THEN** the launched client can invoke `splitty agent guide` by name while retaining the selected grant's scope

#### Scenario: Client keeps finding the daemon's CLI
- **WHEN** a client launched with `agent exec` keeps running while the daemon is updated to another installation
- **THEN** `splitty` in the client runs the other installation's CLI

### Requirement: Structured Job Command Failures
With `--json`, job commands SHALL emit exactly one JSON result on stdout, including errors with a stable code and, when allocated, request/job identifiers. Diagnostics SHALL go to stderr. Usage errors SHALL exit 2, failed control operations 1, and successful operations 0, except that `wait` states the outcome in its status (see Statuses Of A Wait); inspecting an exited job SHALL not copy its process exit code into the CLI's exit status.

#### Scenario: Inspect an unsuccessful job
- **WHEN** `inspect <id> --json` successfully fetches a job that exited 7
- **THEN** the JSON reports `exitCode` 7 and the CLI exits 0

### Requirement: Scoped Administrative Commands Are Refused
With `SPLITTY_AGENT_SOCK` set, the CLI SHALL reject owner administration, terminal attachment and server lifecycle/remote-launch entry points, including `attach`, `daemon`, `remote-handshake`, `remote-bridge` and `desktop-backend`, before file access or process launch. This CLI guard SHALL not be described as an OS sandbox.

#### Scenario: Scoped caller tries credential or daemon commands
- **WHEN** a scoped invocation runs `issue-bootstrap` or `daemon stop`
- **THEN** the CLI fails without reading any file, contacting the owner socket or signalling the daemon

#### Scenario: Scoped caller tries to attach to a terminal
- **WHEN** a scoped invocation runs `splitty attach <pane-id>` while a daemon is running
- **THEN** the CLI fails without contacting any server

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
The guide SHALL explain listing existing jobs before launch, background placement, literal argv and cwd, stable job/request IDs, inspection, waiting with its outcomes and the cursor for a follow-up, bounded cursor logs, exact input and targeted stop/forget. It SHALL say how a job's `agent` leads to a message for that agent. It SHALL say how a web page is kept in view across sessions with one development server and one pane. It SHALL describe these as tools and prescribe no division of work between agents. It SHALL distinguish ordinary terminals from managed programs and owner operations from scoped job access. It SHALL state client/server lifetime limits, sandbox limits and that terminal output is untrusted data. It SHALL mention `splitty agentctl guide` only as an optional fallback for explicitly requested communication across different agent tools when no suitable native or dedicated tool is available.

#### Scenario: Agent follows a simple server example
- **WHEN** an agent reads the guide to start an HTTP demo
- **THEN** it finds a direct `run` example using `python3 -m http.server` and a loopback bind, plus commands for reading and stopping the returned job
- **AND** it is not instructed to create a custom application, type the command into an existing shell, or disable its sandbox

#### Scenario: Keep a web page in view
- **WHEN** the user has asked only that the page of a project stays open in Splitty, and an agent reads the guide
- **THEN** it finds how to use a server that is running already, to start one only if there is none, and to open the page beside its terminal without a second server or pane

#### Scenario: Agent needs an interactive shell
- **WHEN** an owner-authorized agent consults the guide for a normal terminal
- **THEN** it finds the ordinary `split` command, while a scoped reader is told to use only allowed job operations and not bypass its grant

#### Scenario: Choose how to reach another agent
- **WHEN** an agent reads the guide before a task
- **THEN** it finds a brief pointer for cross-tool messaging that gives dedicated tools priority and authorizes no contact by itself

#### Scenario: Learn when a started agent is done
- **WHEN** an agent that was asked to start another one reads the guide
- **THEN** it finds `splitty wait`, what each outcome asks for and how to wait for the answer to a follow-up, instead of a loop over the logs

### Requirement: Open In Client Editor
`splitty open [path] [--with vscode|zed] [--editor]` SHALL request opening an existing folder, or with `--with` or `--editor` an existing file, in the attached client editor; `--editor` uses the client's preferred editor. Omitted path means `.`; relative paths SHALL resolve against the caller's current directory on the originating machine. The command SHALL use `SPLITTY_SESSION_ID` or explicit `--session` and existing control discovery. A file without `--with` and `--editor` goes to a viewer pane instead (see Open In A Viewer Pane). Shell integration SHALL NOT define a `splitty-open` function or any other alias for it.

#### Scenario: Relative file and default folder
- **WHEN** a pane invokes `splitty open --editor src/main.rs`, or invokes `splitty open` without a path
- **THEN** it requests respectively the resolved file or current directory of the caller in the client editor, never a path on the client PC for a remote session

#### Scenario: Invalid input or missing context
- **WHEN** the file is missing, special, unsupported, or the session is absent, or an unknown editor is selected
- **THEN** the command exits unsuccessfully with an explanation without requesting a launch

#### Scenario: Outcome is a handoff
- **WHEN** the UI accepts, rejects, disconnects, expires, or cannot dispatch the request
- **THEN** the CLI reports the corresponding outcome and exits zero only for dispatched handoff, without claiming the editor connected

#### Scenario: No shell wrapper
- **WHEN** an integrated Bash or Zsh started by Splitty runs `splitty-open`
- **THEN** the shell reports that the command is not found, as for any unknown command

### Requirement: Attach Command
`splitty attach [<target>]` SHALL show one terminal session of a server in the invoking terminal: what the user types there SHALL go to the session, the session's output SHALL appear there, and every other client showing the session SHALL keep showing it. The command SHALL run until the user detaches, the session ends or the connection is lost. It SHALL require a terminal on standard input and output, and SHALL be available on Linux and macOS.

#### Scenario: Attach over an SSH login
- **WHEN** a user logged in over SSH to a machine whose daemon runs a pane with `npm run dev` runs `splitty attach <pane-id>`
- **THEN** the terminal shows that session's output, and a line typed there reaches the process

#### Scenario: Shown in a window at the same time
- **WHEN** a session is shown in a Splitty window while a terminal is attached to it and the process prints a line
- **THEN** both the window and the terminal show the line, and the window keeps the session after the terminal detaches

#### Scenario: No terminal
- **WHEN** `splitty attach <pane-id>` runs with standard input or output not a terminal, for example `ssh host splitty attach` without `-t`
- **THEN** the CLI prints `Error: splitty attach needs a terminal` and exits with status 1 without contacting a server

#### Scenario: Native Windows
- **WHEN** `splitty attach` runs on Windows outside WSL
- **THEN** the CLI prints an error that the command is not available on this platform and exits with status 1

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

### Requirement: Attached Terminal
While attached, the command SHALL keep the terminal in raw mode and show the session's buffered output, then its live output. Buffered output SHALL NOT perform clipboard operations or make the terminal answer report requests (see `terminal-sessions`, Client Handling of Session Streams). On ending, it SHALL restore the terminal's settings and turn off the alternate screen, a hidden cursor, mouse reporting, bracketed paste, focus reporting, application cursor and keypad modes and text attributes.

#### Scenario: Replay without replies
- **WHEN** a session's buffered output contains an OSC 11 color query and an OSC 52 clipboard write, and a terminal attaches
- **THEN** the terminal's clipboard is unchanged, and no reply to the query reaches the session
- **AND** an OSC 11 query the program sends after the attach is answered as usual

#### Scenario: Detach out of a full-screen program
- **WHEN** a terminal is attached to a session running `vim` with mouse reporting on, and the user detaches
- **THEN** the terminal is back on its normal screen with a visible cursor, mouse reporting off and its previous line settings, and the shell it was started from works as before

### Requirement: Attach Detach Key
The detach key SHALL be Ctrl+\ unless `--detach-key ctrl-<key>` names another control character, where `<key>` is one of `a` to `z`, `\`, `]`, `^` or `_`; any other value SHALL be a usage error. The detach key SHALL NOT reach the session. On it, the command SHALL send `detach`, restore the terminal, print `[detached]` and exit with status 0; the session SHALL keep running.

#### Scenario: Detach keeps the process running
- **WHEN** a terminal is attached to a session running a build and the user presses Ctrl+\
- **THEN** the CLI prints `[detached]` and exits with status 0
- **AND** the build keeps running and the session can be attached again

#### Scenario: Another detach key
- **WHEN** the user attaches with `--detach-key ctrl-]` and presses Ctrl+\ and then Ctrl+]
- **THEN** the Ctrl+\ reaches the session and the Ctrl+] detaches

#### Scenario: Invalid detach key
- **WHEN** the user runs `splitty attach --detach-key alt-x <pane-id>`
- **THEN** the CLI exits with status 2 before contacting a server

### Requirement: Attach Size Reports
The command SHALL report its terminal like a shown pane (see `terminal-sessions`, PTY Size Policy): before `attach` it SHALL send `activity` with `takeover: true`, once attached a `resize` with its terminal's size and `redraw: true`, then a `resize` whenever the terminal's size changes, and `activity` while the user types, at most once every 5 seconds. It SHALL send no `hide` and no `idle`.

#### Scenario: The terminal takes the size
- **WHEN** a window shows a session at 120×40 under the `active` policy and a terminal of 80×24 attaches to it
- **THEN** the session's PTY size becomes 80 columns and 24 rows and the window marks the size as set by another client

#### Scenario: Terminal window resized
- **WHEN** the user resizes the attached terminal's window from 80×24 to 100×30 while it is the only active client
- **THEN** the session's PTY size becomes 100 columns and 30 rows

#### Scenario: Detach gives the size back
- **WHEN** the terminal of the previous scenario detaches and the window's user types
- **THEN** the session's PTY size becomes 120 columns and 40 rows again

### Requirement: Attach End
When the session's process exits, the command SHALL show the remaining output, restore the terminal, print `[exited with code <n>]`, `[ended by signal <name>]`, or `[session closed]` for a session closed without an exit code, and exit with status 0. When the connection to the server is lost, it SHALL restore the terminal, print `Error: lost the connection to the server` and exit with status 1. When its own terminal hangs up, it SHALL end without sending input to the session or closing it.

#### Scenario: Process exits while attached
- **WHEN** the program of an attached session exits with code 3
- **THEN** the CLI shows the program's last output, prints `[exited with code 3]` and exits with status 0

#### Scenario: Daemon stops while attached
- **WHEN** the daemon is stopped while a terminal is attached to one of its sessions
- **THEN** the terminal's settings are restored, the CLI prints `Error: lost the connection to the server` and exits with status 1

#### Scenario: SSH connection drops
- **WHEN** the SSH connection of a terminal attached to a session drops
- **THEN** the session keeps running with no input added and can be attached again

### Requirement: Daemon Restart Command
`splitty daemon restart` SHALL stop the running daemon as `daemon stop` does, wait until it has exited, and start a daemon of the invoking binary at the stopped daemon's private endpoint, as `daemon start` does; without a running daemon it SHALL start one as `daemon start` would. With `--end-sessions` it SHALL end the kept sessions before the start. A failed start SHALL be reported as `daemon start` reports it.

#### Scenario: Update without ending sessions
- **WHEN** a daemon runs a pane with `sleep 1000` and the user runs `splitty daemon restart`
- **THEN** a new daemon process serves the same private endpoint with a new instance identity, and the pane's session still runs the same `sleep` process

#### Scenario: Restart without a daemon
- **WHEN** no daemon runs and the user runs `splitty daemon restart`
- **THEN** a daemon starts as with `splitty daemon start`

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

### Requirement: Download To The Window
`splitty download <path>` SHALL resolve the path relative to the working directory, following symbolic links, take a regular file as it is and a folder as the archive of Download Folders As Zip, refuse anything else, and post the file with its `SPLITTY_SESSION_ID` (or `--session`) to `POST /api/file/offer` of the server it discovers (see `control-api`). While it waits it SHALL say on stderr that the file waits for Save in Splitty; it SHALL print the outcome and exit with status 0 only when the file was saved. Outside a Splitty terminal without `--session` it SHALL fail with a usage error, and a server without the endpoint SHALL be reported as needing an update.

#### Scenario: Saved
- **WHEN** a user runs `splitty download build/report.pdf` in a pane and chooses Save in the window
- **THEN** the command prints that the file was saved and exits with status 0

#### Scenario: Declined
- **WHEN** the user dismisses the offer in every window that showed it
- **THEN** the command prints that it was declined and exits with a non-zero status

#### Scenario: Neither a file nor a folder
- **WHEN** a user runs `splitty download` on a FIFO, a device or a missing path
- **THEN** the command fails with a usage error and no window is asked

### Requirement: Download Folders As Zip
For a folder, `splitty download` SHALL first pack it into a zip archive named `<folder name>.zip` in a new directory below `splitty/download/` of the user's cache directory that only the owner can read, report on stderr what it packed, and then offer the archive. The command SHALL remove the archive when it ends, whatever the outcome, also when it is interrupted or its terminal closes; the next folder download SHALL remove archives older than 24 hours that a killed command left behind.

#### Scenario: A folder saved as a zip
- **WHEN** a user runs `splitty download build` in a pane, `build` being a folder, and chooses Save in the window
- **THEN** the window saves `build.zip`, which unpacks to a folder `build` with the folder's files, the command exits with status 0, and no archive remains in the cache

#### Scenario: Interrupted while waiting
- **WHEN** the user presses Ctrl+C while the command waits for Save of a folder's archive
- **THEN** the command removes the archive and exits with a non-zero status

### Requirement: What A Folder Archive Holds
A folder's archive SHALL hold one top-level folder of the folder's name with every file and folder below it, hidden ones included, with their Unix permissions and modification times. Symbolic links and special files below the folder SHALL be left out and their number reported on stderr. An entry that cannot be read or whose name is not valid UTF-8 SHALL fail the command, and packing SHALL stop with a usage error once the archive exceeds 512 MiB; neither offers anything.

#### Scenario: Links left out
- **WHEN** a folder holds a file, an empty folder, an executable script and a symbolic link, and the user downloads it
- **THEN** the archive holds the file, the empty folder and the script with its executable bit, not the link, and stderr says one entry was skipped

#### Scenario: Too large
- **WHEN** a folder packs to more than 512 MiB
- **THEN** the command fails with a usage error naming the limit, no window is asked, and no archive remains in the cache

### Requirement: Open In A Viewer Pane
`splitty open <path>` SHALL show an existing regular file in a viewer pane when neither `--with` nor `--editor` is given (see `viewer-panes`). The CLI SHALL resolve the path against its current directory, following symbolic links, refuse anything but a regular file and a file over 8 MiB (96 MiB for supported audio and video file names) with a usage error, and submit `open_viewer` without `newPaneId` through the mux operation endpoint (see `control-api`) for the pane and screen given by `--pane` and `--screen`, else by `SPLITTY_PANE_ID` and `SPLITTY_SCREEN_ID`, with `placement` `tab`, or `right` with `--split`. It SHALL accept `--tab`, which names the default, and refuse it together with `--split`. It SHALL ask for no confirmation and wait for no window, print `Opened <path> in pane <pane-id>`, or `Showing <path> in pane <pane-id>` when an existing viewer pane shows the file again, and exit with status 0. A server that does not know `open_viewer` SHALL be reported as needing an update. With several paths the command SHALL open their files as the pictures of one pane, in the order given and each once, and print the first path with the number of the others in place of `<path>`; it SHALL refuse them with a usage error that names the first path that is no picture, more than 100 pictures, and `--with` and `--editor`. A server that knows no panes of several pictures SHALL be reported as needing an update. Under `SPLITTY_AGENT_SOCK` the command SHALL stay refused (see Scoped Administrative Commands Are Refused).

#### Scenario: A plan next to the agent
- **WHEN** a process in pane `p1` runs `splitty open PLAN.md`
- **THEN** a viewer pane showing the resolved file becomes the active tab of `p1`'s slot, and the command prints `Opened /home/me/app/PLAN.md in pane <id>` and exits 0

#### Scenario: Opened again after an edit
- **WHEN** the same process runs `splitty open PLAN.md` again while that viewer pane exists
- **THEN** no further pane appears, the existing one shows the file again, and the command prints `Showing /home/me/app/PLAN.md in pane <id>`

#### Scenario: As a tab
- **WHEN** a process in pane `p1` runs `splitty open --tab notes.txt`
- **THEN** the viewer pane becomes the active tab of `p1`'s slot, as without `--tab`

#### Scenario: Beside the terminal
- **WHEN** a process in pane `p1` runs `splitty open --split notes.txt` and no document of `p1` stands in another slot
- **THEN** the viewer pane appears to the right of `p1`

#### Scenario: A folder still goes to the editor
- **WHEN** a pane runs `splitty open src`
- **THEN** the CLI requests the folder in the client editor as before

#### Scenario: Too large
- **WHEN** a pane runs `splitty open build/app.log` for a file of 20 MiB
- **THEN** the command fails with a usage error naming the limit, and no pane appears

#### Scenario: Several pictures
- **WHEN** a process in pane `p1` runs `splitty open a.png b.png a.png` in `/w`
- **THEN** one viewer pane with both pictures becomes the active tab of `p1`'s slot, and the command prints `Opened /w/a.png and 1 more in pane <id>`

#### Scenario: Pictures and a text
- **WHEN** a process runs `splitty open a.png notes.md`
- **THEN** the command fails with a usage error that names `notes.md`, and no pane appears

### Requirement: Comments Command
`splitty comments [<document>] [--all] [--json]` SHALL print what an agent may read of the annotations on the viewer panes of the caller's screen (see `viewer-annotations`, Agents Read And Reply To Handed-Over Threads), or of one document. A document is a path, resolved against the current directory and following symbolic links, of a file that a viewer pane of the screen shows, or the ID of a viewer pane of the screen. The command SHALL print each document with its path or title and its viewer pane's ID, and under it each annotation with its number, lines, kind, quote, remark, replacement and replies, as Markdown in the form of the review, the open ones only unless `--all` is given; with `--json` it SHALL print the response of the comment endpoint (see `control-api`, Viewer Comment Requests). It SHALL exit with status 0, also when there is nothing to print, which it SHALL say. `splitty comments reply <document> <number> <text>` SHALL add `<text>`, or standard input when `<text>` is `-`, as an agent's reply to the annotation with that number, print `Replied to #<number> in <document>` and exit with status 0. The caller's pane and screen SHALL come from `--pane` and `--screen`, else from `SPLITTY_PANE_ID` and `SPLITTY_SCREEN_ID`. A document that no viewer pane of the screen shows, a path that several viewer panes of the screen show, an unknown number, an annotation the user has not handed over and a reply that breaks the limits SHALL fail with a message that names the cause, and exit status 1. A server that does not know the endpoints SHALL be reported as needing an update. Under `SPLITTY_AGENT_SOCK` both commands SHALL be refused (see Scoped Administrative Commands Are Refused).

#### Scenario: Read a sent review
- **WHEN** the user has sent a review of `/home/me/app/PLAN.md` to an agent's terminal and the agent runs `splitty comments PLAN.md` in `/home/me/app`
- **THEN** the command prints the handed-over annotations with their numbers, quotes, remarks and replies, and exits 0

#### Scenario: Reply
- **WHEN** the agent runs `splitty comments reply PLAN.md 2 "Switched to on-demand computation."`
- **THEN** annotation #2 holds that text as an agent's reply, and the command prints `Replied to #2 in /home/me/app/PLAN.md`

#### Scenario: Nothing sent yet
- **WHEN** the agent runs `splitty comments PLAN.md` before the user has handed anything over
- **THEN** the command says that there are no comments and exits 0

#### Scenario: Two viewers of one file
- **WHEN** two viewer panes of the screen show `PLAN.md` and the agent replies naming the path
- **THEN** the command fails with a message that names both viewer panes' IDs, and nothing changes

#### Scenario: Under a grant
- **WHEN** a process with `SPLITTY_AGENT_SOCK` set runs `splitty comments`
- **THEN** the command is refused

### Requirement: Review Command
`splitty review <path>` SHALL show a file as `splitty open <path>` does (see Open In A Viewer Pane), and `splitty review --text [--title <title>] [--format markdown|text]` SHALL show the text read from standard input, at most 256 KiB, as a text document titled `<title>`, `Review` by default, with `replace` set (see `viewer-panes`, Reopening A File), and with the `format` `markdown` unless `--format text` asks for plain text. The command SHALL then wait until the user answers in a window (see `viewer-annotations`, Waiting For A Review), and print to standard error which viewer pane it waits for. When the user approves, the command SHALL print the review to standard output when the approval carries one, nothing otherwise, and exit with status 0. When the user requests changes, it SHALL print the review to standard output and exit with status 3. With `--json` it SHALL print `{"outcome":"approved"}`, `{"outcome":"approved","review":<review>}` or `{"outcome":"changes_requested","review":<review>}` instead, with the same exit status. The wait SHALL be for the revision of the document the command showed. When the viewer pane closes before an answer, when a process already waits for that pane, which leaves the pane's document as it was, when another command's document took the pane before the wait began, or when the connection to the server ends, the command SHALL say so and exit with status 1. Interrupting the command SHALL end its wait. The caller's pane and screen SHALL come from `--pane` and `--screen`, else from `SPLITTY_PANE_ID` and `SPLITTY_SCREEN_ID`. Under `SPLITTY_AGENT_SOCK` the command SHALL be refused.

#### Scenario: A plan reviewed
- **WHEN** an agent pipes its plan into `splitty review --text --title Plan` and the user comments on two passages and requests changes
- **THEN** the command prints the review with its verdict and both comments and exits 3

#### Scenario: A plan rendered
- **WHEN** an agent pipes a Markdown plan into `splitty review --text --title Plan`
- **THEN** the viewer pane renders it as Markdown; with `--format text` it shows the plan as plain text

#### Scenario: The next revision of the plan
- **WHEN** the agent pipes a revised plan into the same command from the same pane
- **THEN** the viewer pane of the first plan shows the revised text with its annotations, and the command waits again

#### Scenario: Approved
- **WHEN** the user approves the document without notes
- **THEN** the command prints nothing to standard output and exits 0

#### Scenario: Approved with notes
- **WHEN** the user approves the document with a new comment
- **THEN** the command prints the review with the comment and exits 0

#### Scenario: Outcome as JSON
- **WHEN** the command runs with `--json` and the user approves without notes, or requests changes
- **THEN** it prints `{"outcome":"approved"}` and exits 0, or prints `{"outcome":"changes_requested","review":…}` and exits 3

#### Scenario: Two reviews at once
- **WHEN** two `splitty review --text --title Plan` commands run at once in one pane, and the second's text replaces the first's before the first command waits
- **THEN** the first command says that another document took the pane and exits 1, and the second waits for the review of its own text

#### Scenario: The pane closed
- **WHEN** the user closes the viewer pane while the command waits
- **THEN** the command says that the review was closed without an answer and exits 1

### Requirement: Review Hook For Claude Code
`splitty review --hook claude-code` SHALL serve as a command hook of Claude Code for the hook events `PermissionRequest` and `PreToolUse` of the tool `ExitPlanMode`. It SHALL read the event, at most 1 MiB of JSON, from standard input, and take the plan from the event's `tool_input.plan`, or else from the file that `tool_input.planFilePath` names when that is an absolute path of a regular file of at most 256 KiB. It SHALL show the plan and wait for the user's verdict as `splitty review --text --title Plan` does (see Review Command), and then print one JSON object for Claude Code and exit with status 0:
- on an approval without notes, a decision that allows the tool call;
- on an approval with notes, a decision that allows the tool call with the tool's input, whose `plan` is followed by a rule and the review;
- on a request for changes, a decision that denies the tool call with the review as its message.

The decision SHALL have the form the event asks for: for `PermissionRequest` a `hookSpecificOutput` with a `decision` of `behavior` `allow` or `deny`, the latter with a `message`; for `PreToolUse` a `hookSpecificOutput` with `permissionDecision` `allow`, carrying the tool's input as `updatedInput`, or `deny` with a `permissionDecisionReason`. The review in a decision SHALL have control characters other than tab and line feed, characters that change the direction of text, and invisible format characters replaced by U+FFFD. When the command cannot review, because it runs outside a Splitty terminal, the event is for another event or tool or holds no plan, the server cannot be reached or waits for no reviews, the viewer pane closes before an answer, or the connection ends, it SHALL print nothing to standard output, say why on standard error and exit with status 0, so that Claude Code asks the user itself. It SHALL NOT decide without the user's verdict.

#### Scenario: A plan approved
- **WHEN** Claude Code, running in a Splitty pane, calls `ExitPlanMode` with a plan and the hook `splitty review --hook claude-code` for `PermissionRequest`, and the user approves the plan in the viewer pane
- **THEN** the command prints `{"hookSpecificOutput":{"decision":{"behavior":"allow"},"hookEventName":"PermissionRequest"}}` and exits 0

#### Scenario: Changes requested
- **WHEN** the user comments on a step of the plan and requests changes
- **THEN** the command prints a decision with `behavior` `deny` and the review, which starts with its heading and `Verdict: changes requested`, as its `message`, and exits 0

#### Scenario: Approved with notes
- **WHEN** the user comments on a step and approves
- **THEN** the decision allows the call, and its `updatedInput` holds the event's tool input with the plan followed by a rule and the review

#### Scenario: Before the tool runs
- **WHEN** the hook runs for `PreToolUse` and the user approves without notes
- **THEN** the command prints a `hookSpecificOutput` with `permissionDecision` `allow` and the event's tool input as `updatedInput`

#### Scenario: Outside Splitty
- **WHEN** the hook runs in a terminal that is not a Splitty pane
- **THEN** the command prints nothing to standard output, says why on standard error and exits 0, and Claude Code shows its own dialog

#### Scenario: The plan in a file
- **WHEN** the event's `tool_input` holds no `plan` but a `planFilePath` of a Markdown file
- **THEN** the viewer pane shows that file's text as the plan

### Requirement: Removed Browser Commands
The former commands `serve`, `connect` and `issue-bootstrap` SHALL NOT start a server, a browser gateway or an SSH connection, read or write a credential, or create a workspace, socket or listener. Until the next minor release after the one that removes them, each SHALL remain a hidden command that accepts any arguments, prints one line naming `splitty daemon start`, the desktop app and `splitty attach` (also `ssh -t <host> splitty attach`), and exits with status 2; with `--json` that line SHALL be `{"code":"removed","error":<text>}` (provisional, tbd). `serve --desktop-stdio` SHALL instead name `desktop-backend --transport native-v1 --backend embedded`, as `server-modes`, Desktop Backend Child Lifetime, specifies.

#### Scenario: Former serve
- **WHEN** a user runs `splitty serve --addr 127.0.0.1:9800 --open`
- **THEN** the CLI prints the line naming the remaining ways and exits with status 2
- **AND** no listener, socket, workspace or browser is opened

#### Scenario: Former connect with JSON
- **WHEN** a user runs `splitty connect me@192.0.2.10 --json`
- **THEN** standard output holds exactly one JSON object with `code` `removed`, the CLI exits with status 2, and no `ssh` process starts

#### Scenario: Former issue-bootstrap
- **WHEN** a user runs `splitty issue-bootstrap`
- **THEN** the CLI exits with status 2 without reading or creating `auth-token` and without contacting a server

### Requirement: Open A Page In A Pane
`splitty open <url>` SHALL open a page pane (see `page-panes`) when its argument starts with `http://` or `https://`, or names a port of this machine without them as in `localhost:5173/admin`, and neither `--with` nor `--editor` is given, for the pane and screen and with the placement as for a file (see Open In A Viewer Pane). The CLI SHALL write a loopback address and the unspecified address as `localhost`, and SHALL keep a name below it such as `shop.localhost` and every address elsewhere. It SHALL refuse an address that a page pane must not have (see `page-panes`, Page Panes) with a usage error. The CLI SHALL request no address itself. It SHALL print `Opened <url> in pane <pane-id>`, or `Showing <url> in pane <pane-id>` when a page pane of the screen names the address already, and exit with status 0. A server that knows no pages SHALL be reported as needing an update.

#### Scenario: A development server
- **WHEN** a process in pane `p1` runs `splitty open http://127.0.0.1:5173/admin` or `splitty open localhost:5173/admin`
- **THEN** the page pane for `http://localhost:5173/admin` becomes the active tab of `p1`'s slot, whether or not anything listens there yet, and the command exits 0

#### Scenario: An address elsewhere
- **WHEN** a process in pane `p1` runs `splitty open https://example.com/docs`
- **THEN** the page pane for that address becomes the active tab of `p1`'s slot, and the command exits 0

#### Scenario: An address with a password
- **WHEN** a process runs `splitty open https://me:secret@example.com/`
- **THEN** the command fails with a usage error, and no pane appears

### Requirement: Open Git changes
`splitty diff [--staged | <commit>] [--split] [--pane <id>] [--screen <id>]` SHALL open the comparison in the current directory with the placement, output and authority of `splitty open`. It SHALL report an unsupported server as needing an update and refuse option-like revisions.

#### Scenario: Review the index
- **WHEN** a terminal runs `splitty diff --staged --split`
- **THEN** it asks for the staged comparison to its right

#### Scenario: Named base
- **WHEN** a terminal runs `splitty diff HEAD~1`
- **THEN** it asks for the working tree against HEAD~1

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
A waiting `splitty wait` SHALL go on after an interruption of its connection to the server of up to 30 seconds, such as a daemon restart, and report a longer one as an error. That time counts for `--timeout`. A server that does not answer when the command starts SHALL be reported at once, as by the other job commands. It SHALL end within 30 seconds after the reader of its output has gone.

#### Scenario: Daemon restarted
- **WHEN** the daemon restarts while a command waits for an agent at work, and the agent finishes afterwards
- **THEN** the command returns with `done`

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
