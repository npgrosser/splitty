## ADDED Requirements

### Requirement: Screens Of An Open Desktop
Where a connected host has open desktops (see `remote-hosts`, Open Desktops Of A Host), the client SHALL offer their Screens with that host and apart from those of its daemon, also when the daemon has none. Opening one SHALL open a host stream for the address of the desktop. Its Screens SHALL then follow the rules for the Screens of a host: progress, loss and reconnecting, detaching, terminating, and everything that can be done in them. These rules differ:
- The stream SHALL start and update nothing on the host. It uses the answers that the user has given to SSH questions for that host.
- The Screens SHALL form a group of their own that names the host and says that they belong to the app that is open there. It follows the group of its host. It SHALL offer no new Screen: New Screen at the host leads to its daemon, whose Screens outlast a lost connection.
- The client SHALL store nothing about a desktop, neither as a host nor with its Screens. After a restart of the client the Screens are offered again.
- Links and ports SHALL belong to the host: they use its forwards and its saved rules, whichever of the two a program runs in.
- Without the desktop there is nothing to come back to. When it has closed or no longer admits devices, the hub SHALL report `remote.error` with the code `desktop_closed` and `retryable` false. The client SHALL say so over its Screens, keep their last picture until the user closes them, and SHALL NOT lead them to another desktop or to the daemon. It SHALL lead the user to what is open on that host by then. When the host names the same desktop again, its Screens SHALL come back.

#### Scenario: Going on from a laptop
- **WHEN** the user has left a computer with Splitty open, connects to it from a laptop and opens one of the Screens of the app
- **THEN** the laptop shows it with its running programs and its history, beside what the daemon of that computer offers

#### Scenario: The daemon has no Screens
- **WHEN** the daemon of the host has no Screens and Splitty is open there with one
- **THEN** the client offers this one

#### Scenario: A new Screen
- **WHEN** the user creates a Screen at that host from the laptop
- **THEN** it belongs to the daemon and goes on when the app on the computer quits

#### Scenario: The network drops
- **WHEN** the connection is lost and comes back while the app is still open there
- **THEN** the Screens come back as those of a host do

#### Scenario: Splitty is closed there
- **WHEN** the app on the computer quits while the laptop shows one of its Screens
- **THEN** the laptop says that Splitty was closed there, keeps the last picture and does not try again

#### Scenario: Another one is opened there
- **WHEN** Splitty has been closed and opened again on the computer
- **THEN** the laptop offers the Screens of the new one, and the old ones stay closed

#### Scenario: Access is allowed again
- **WHEN** the user turns the access off on the computer and on again while the laptop shows a Screen of the app and is connected to the host
- **THEN** the laptop says that the app lets no device in, and then shows the Screen as before

#### Scenario: Link to a development server
- **WHEN** a program in a Screen of the app listens on port 5173, and the user opens its link on the laptop while the daemon's group has forwarded the same port
- **THEN** the page opens through that forward, and there is no second one

## MODIFIED Requirements

### Requirement: Remote Screen Hub Endpoint
An authorized native main client SHALL be able to open a host stream for a `target` through its assigned local service; no `/ws/remote` endpoint SHALL exist. For each host stream the hub SHALL do the following, where for the address of an open desktop that desktop takes the place of the daemon (see Screens Of An Open Desktop):
1. validate the target (see `access-control`, Remote Access Through SSH Tunnel);
2. make sure the host has a server and a running daemon: install it where needed (see `remote-hosts`), run the format-2 handshake with `--ensure-daemon` and no port hint over the system `ssh`, whose questions reach the user only through the local service (see `remote-hosts`, SSH Questions Of The Local Service), and request no TCP forwarding. A daemon of another version SHALL be used only when its transport and mux protocols are supported; it is replaced only as Host Update allows, and otherwise reported `incompatible` with update guidance and no HTTP fallback;
3. start `splitty remote-bridge --transport native-v1` on the host over SSH, using the installed server's absolute path when it installed one or found one installed;
4. send `remote.ready`;
5. relay every application message between the client stream and the host daemon unchanged, text as text and binary as binary, in order.

Preparation progress SHALL travel once per stream. The steps are `install`, `daemon`, `update`, `started` and `bridge`, in this order. On a native host stream the hub SHALL report them only as transport progress reports during preparation, before the stream is accepted; such reports MAY also carry a phase that is not a step, such as `connecting`. The hub SHALL send no `remote.progress` text.

Before the relay the hub SHALL send only these application text messages, after the host stream's acceptance:
- exactly one `{"type": "remote.ready", "target", "daemon": {"version", "protocol", "keepsSessions", "started"}, "screens": [{"id", "name", "panes"}]}`, where `keepsSessions` is the handshake's (see `remote-hosts`, Remote Handshake);
- or `{"type": "remote.error", "code", "message", "hint"?}`, after which it SHALL close the stream. `code` is one of `invalid_target`, `host_key`, `auth`, `unreachable`, `unsupported_host`, `install`, `daemon`, `incompatible`, `migration_unavailable`, `bridge`, `desktop_closed` and `internal`.

After `remote.ready`, the hub SHALL send no application message of its own but `remote.silent` (see `mux-protocol`, Silent Connections); transport negotiation/liveness is outside this application stream. When the connection to the host ends, it SHALL close the host stream with the host-lost reason. When the stream closes, it SHALL end its `ssh` process. Each host stream SHALL use an SSH connection of its own. Once `remote.ready` is sent, the server SHALL record the target as a recent host (see `remote-hosts`, Known Hosts).

The ready message SHALL include `update: {available, keepsSessions, toVersion?}`, the hub's update plan for the host (see Host Update); `toVersion` is the version the host's daemon gets and SHALL be present whenever `available` is true. Every hub error SHALL include `retryable`; the client SHALL use this classification when present and retain legacy classification only for older hubs. After readiness the hub SHALL validate and persist the handshake directory without interpreting relayed frames. Invalid or unwritable cache data SHALL not fail an otherwise usable connection.

#### Scenario: Connect a host without Splitty
- **WHEN** a native main client opens a host stream for `vm1` and `vm1` has no Splitty
- **THEN** it receives transport progress reports for the install and the daemon start, then `remote.ready` with `started` true, then the host daemon's `mux.welcome`

#### Scenario: Progress on a native host stream
- **WHEN** a native main client opens a host stream for a host without Splitty
- **THEN** it receives transport progress reports for the install and the daemon start during preparation, and after acceptance `remote.ready` is the first application message, followed by the host daemon's `mux.welcome`, without a `remote.progress` text

#### Scenario: Hub of the previous release
- **WHEN** a native client opens a host stream through a hub of the previous release, which repeats its progress as `remote.progress` text after acceptance
- **THEN** the reader ignores every `remote.progress` text before `remote.ready`, so each step is shown once, from the transport progress reports; no capability is involved

#### Scenario: Unknown host key
- **WHEN** `ssh` to the target fails host key verification
- **THEN** the client receives `remote.error` with code `host_key` and a hint to run `ssh <target>` once in a terminal, and the stream closes

#### Scenario: Host connection lost
- **WHEN** the `ssh` process of a relaying host stream ends
- **THEN** the hub closes the stream with the host-lost reason

#### Scenario: Client closes the socket
- **WHEN** the client closes a relaying host stream
- **THEN** the hub ends that stream's `ssh` process, and the host daemon and its sessions keep running

#### Scenario: Ready from a daemon that keeps its sessions
- **WHEN** a client opens a host stream for a host whose daemon keeps its sessions
- **THEN** its `remote.ready` carries `keepsSessions` true in `daemon`

#### Scenario: Ready from an older host that can be updated
- **WHEN** a client opens a host stream for a host whose daemon keeps its sessions and runs an older version that the hub can replace
- **THEN** its `remote.ready` carries `update` with `available` and `keepsSessions` true and `toVersion` the hub's own version

#### Scenario: Authoritative retry classification
- **WHEN** a reconnect fails and the hub reports `retryable: false`
- **THEN** the client stops automatic retrying even if an older client classified that error code as transient

#### Scenario: Host daemon cannot be started
- **WHEN** the host cannot start a daemon
- **THEN** the client receives `remote.error` with code `daemon` and the host's reason, and the hub's `ssh` process ends

#### Scenario: Former browser endpoint
- **WHEN** any process connects to a local service and asks for `/ws/remote?target=vm1`
- **THEN** no listener answers, and no `ssh` process starts

### Requirement: Hosts Of A Lost Application
The service of a desktop SHALL know which hosts its application has open: a host is open from a `remoteScreens.updateHost` with screens that are not `closed` until one that closes or forgets it. When the application is lost (see `server-modes`, Desktop Without Its Application), the service SHALL name these hosts to the one that takes the desktop over, as `lostHosts`, a list of targets, in its answers to `remoteScreens.get` and `remoteScreens.updateHost`. It SHALL name them to every further application as long as each is lost, too, and SHALL leave out a host that one of them has closed or forgotten. After a quit, or once the desktop has waited in vain, it SHALL name none. The field SHALL be absent when there is nothing to name, and SHALL NOT be stored in `remote-screens.json`. Any other service SHALL NOT send it.

At its start a client SHALL connect, once, each host that `lostHosts` or its own start (see `server-modes`, Starting The App Again) names and whose remembered screens are not `closed`, and SHALL open those of them that the host still has, as for a host in `remote.reconnectHosts`. A name without such screens SHALL have no effect. Hosts beyond the number of opens that may be pending (see `client-connections`, Resource Admission) SHALL follow as soon as others have settled. The client SHALL report a host that it could not connect, also one that its directory no longer has, and SHALL keep its screens in the list.

#### Scenario: After a crash
- **WHEN** an application with screens of `vm1` open crashes, the list still holds screens of `vm2` from an earlier run, and another application takes the desktop over
- **THEN** it connects `vm1` and opens its screens again, and `vm2` stays unconnected

#### Scenario: After a quit
- **WHEN** an application with screens of `vm1` open quits, and another one is launched
- **THEN** it connects `vm1` only if `remote.reconnectHosts` lists it

#### Scenario: Closed before the crash
- **WHEN** the user closes `vm1` in the window and the application crashes after that
- **THEN** the next application does not connect `vm1`

#### Scenario: Lost again
- **WHEN** the next application is lost, too, before it has connected `vm1`
- **THEN** the one after it connects `vm1`

#### Scenario: More hosts than may be opened at once
- **WHEN** screens of six hosts were open at the loss
- **THEN** all six are connected again

#### Scenario: The host does not answer
- **WHEN** `vm1` cannot be reached at that start
- **THEN** the client says so once, the local Screens are usable all the time, and `vm1` offers its screens as before

#### Scenario: An older service
- **WHEN** the service does not know `lostHosts`
- **THEN** the client connects the hosts that `remote.reconnectHosts` lists and those that its own start names
