# remote-screens Specification

## Purpose
Defines remote screens: screens of a remote host shown next to local screens in one window, through the local server acting as a transport hub to the host's daemon. Covers the hub endpoint and its messages, the protocol check, remote screens as references, per-host connection state, collapse versus terminate, the reopen offer and the known-hosts API.

## Requirements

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

### Requirement: Remote Screen Protocol Check
Before it starts the bridge, the server SHALL require a supported native transport and compare the host daemon's protocol version from the handshake with its own. It SHALL accept the same version and the one before (see `remote-hosts`, Protocol Version). A missing or unsupported native transport SHALL also be incompatible. Otherwise it SHALL send `remote.error` with code `incompatible`, the daemon's `version`, `protocol` and `keepsSessions`, and its `screens` as in `remote.ready`, and close the socket. Ordinary connection SHALL NOT stop or replace the host's daemon. A positively eligible legacy daemon SHALL additionally report a structured migration offer; a blocked legacy daemon SHALL report `migration_unavailable` with its reason.

#### Scenario: Newer host
- **WHEN** the host daemon's protocol version is higher than the server's
- **THEN** the client receives `remote.error` with code `incompatible` naming the daemon's version, and the daemon keeps running

#### Scenario: What an update would end
- **WHEN** the host daemon is incompatible and runs two screens
- **THEN** the `remote.error` lists both screens with their numbers of panes

### Requirement: Remote Screens In The Window
A client SHALL show local screens and remote screens grouped by their host in the screen list. Local screens SHALL come first; the host groups SHALL follow in the order the user arranged them (see `remote-hosts`, Host Group Order), and hosts the user did not arrange SHALL follow the arranged ones in the order their screens first appear. The user SHALL be able to move a host group, with its screens, above or below another host group by dragging its caption; the local screens SHALL NOT be movable as a group, and a screen SHALL NOT move to another host's group. It SHALL hold one hub connection per host with open screens or an explicit request to browse that host, and SHALL speak the mux and session protocols over it with that host's daemon. A remote screen SHALL be a reference to a screen of a host. Its layout and sessions are the host's, and every op on it SHALL go to that host. Local settings (theme, font, keybindings) SHALL apply to remote screens. A new tab or split in a remote screen SHALL send no local shell profile. A remote screen's group SHALL identify the host and its connection state. Screen switching and shortcut numbering SHALL follow the grouped display order.

A native window SHALL allow rearranging its opened remote Screen references within their existing host group, including offline or missing references. This SHALL change only that window's reference order, retain selected identity and terminal state, and preserve the arrangement through live catalog refresh and host reconnect. It SHALL NOT send a remote workspace-order operation, connect a host, open or recreate a Screen, or change another group's order. A cancelled action or an action naming a removed reference, different source, or obsolete local window owner SHALL leave reference order unchanged.

#### Scenario: New screen on a host
- **WHEN** the user creates a screen on `vm1`
- **THEN** it appears under `vm1`, and shows connection progress until its first pane runs on `vm1`

#### Scenario: Split in a remote pane
- **WHEN** the user runs `splitty split` in a pane of a remote screen
- **THEN** the pane is split on the host, and the local workspace is unchanged

#### Scenario: Grouped navigation
- **WHEN** local screens and screens from multiple hosts are open
- **THEN** screen navigation and shortcut numbers follow the same host-group order shown in the drawer

#### Scenario: Host group moved
- **WHEN** the screen list shows local screens, then `vm1`, then `vm2`, and the user drags the caption of `vm2` above `vm1`
- **THEN** the list shows local screens, then `vm2` with its screens, then `vm1` with its screens
- **AND** the shortcut numbers of the screens follow that order
- **AND** the order is the same after the client restarts

#### Scenario: Native reference order is window-local
- **WHEN** a native window moves an opened remote Screen before another reference of the same host
- **THEN** only that group's reference order changes, navigation follows that order, and the selected Screen and sessions stay unchanged
- **AND** no remote workspace-order operation is sent and other windows and host groups retain their order

#### Scenario: Native offline ordering survives reconnect
- **WHEN** a native window rearranges offline or missing references and the host later supplies a catalog or reconnects
- **THEN** the references retain their window order and normal missing-Screen behavior, without the reorder action connecting, opening or recreating anything

#### Scenario: Native reference placement becomes stale
- **WHEN** a reference placement is cancelled or its local window owner, source or required reference is no longer current
- **THEN** the window changes no reference order and sends no host operation

### Requirement: Remote Screen Reconnect
When a host's connection drops after `remote.ready`, the client SHALL mark that host's screens as reconnecting, in the screen list and over the shown screen, keep showing all of them with their last picture, keep them from taking input, and reconnect. The first attempt SHALL follow at once when the connection had lasted for at least 10 seconds, every other one after a delay that grows to 10 seconds, each with a freshly authorized host stream. A failed host-stream open SHALL NOT be reported as an error of the local connection. No queued terminal input or mutation from the lost connection SHALL be replayed.

After a successful reconnect, the client SHALL resync the host's screens and re-attach their sessions. The last picture SHALL stay until the list of screens and the layout of every opened screen that still exists have arrived, and SHALL then be replaced as a whole. Until then no command SHALL reach the new connection from a window. A terminal whose session is still there SHALL keep its view, and its content SHALL be replaced when the new one is complete; until then it SHALL take no input. A document SHALL keep what it shows, with the state of a running page, and SHALL be read again. The signs of what programs do SHALL stay until the host is given up. Opening, closing, moving and choosing a screen of the window, and choosing one of its tabs, SHALL work meanwhile.

The marks SHALL appear when the host has been away for half a second, or at once when the user types into one of its terminals. The one over a shown screen SHALL NOT move its content. When a connected host does not answer (see `mux-protocol`, Silent Connections), or the service of the client's machine does not, the client SHALL say so in the same place, SHALL NOT end the connection and SHALL keep accepting input.

When the connection fails with an error code that retrying cannot fix, the client SHALL stop retrying and show the error with its hint and a retry. When a host cannot be reached again, its screens SHALL be shown as offline with a retry. When the screens of a reconnected host cannot be read, their last picture SHALL stay, with the error and a retry.

#### Scenario: Network drop
- **WHEN** the connection to `vm1` drops and the host is reachable again 20 seconds later
- **THEN** `vm1`'s screens keep their last picture with the mark that they are reconnecting, and then show their content again, with the output written in the meantime
- **AND** no empty screen or terminal appears in between

#### Scenario: A short loss
- **WHEN** the connection is back within half a second
- **THEN** nothing on the screen changes but the output written in the meantime

#### Scenario: Lost again before it is complete
- **WHEN** the new connection drops after the layout of one of two opened screens has arrived
- **THEN** both screens keep the picture from before the first loss

#### Scenario: Another client closed a terminal
- **WHEN** a terminal of a shown screen is closed on the host while its connection to the window is lost
- **THEN** its tab leaves the window together with the return of the other terminals

#### Scenario: A host that does not answer
- **WHEN** a connected host stops to answer without closing the connection
- **THEN** the window says within about 8 seconds that the host does not answer, and what is typed arrives when it goes on

### Requirement: Collapse And Terminate
Closing a remote screen SHALL detach it without a question: the screen leaves the open list, its panes are detached, and its sessions keep running on the host. Terminating a remote screen SHALL be a separate action that ends its panes and their processes on the host (`close_screen`), and the client SHALL ask for confirmation before the first terminate. Closing the last pane of a remote screen ends that screen on its host as it does for a local one (see `workspace-model`, Closing a Pane): the screen SHALL leave the open list, and where a host of an earlier version keeps it without panes, the native window SHALL end it there with `close_screen` once the close of the pane it requested is confirmed. A remote screen without panes that a window shows SHALL accept a new terminal as a local one does. Quitting the app or closing its last window SHALL only detach remote screens, and remote sessions SHALL NOT count as running processes that block quitting. Closing a window that is not the app's last SHALL detach nothing: its remote screens stay open in another window (see `desktop-windows`, Closing A Window).

#### Scenario: Collapse
- **WHEN** the user closes a remote screen with the default action
- **THEN** the screen leaves the open list, and its processes keep running on the host

#### Scenario: Terminate
- **WHEN** the user terminates a remote screen and confirms
- **THEN** the host ends the screen's panes and their processes

#### Scenario: Last pane of a remote screen
- **WHEN** the user closes the only pane of a remote screen of `vm1`
- **THEN** `vm1` no longer has that screen, it leaves the open list, and the window shows another screen

#### Scenario: New terminal in a remote screen without panes
- **WHEN** a remote screen of a host of an earlier version shows no panes after its last process exited, and the user starts a terminal in it
- **THEN** the host starts the terminal in that screen, which keeps its ID and name

#### Scenario: One of two windows closed
- **WHEN** a window that holds a screen of `vm1` is closed while the app has another window
- **THEN** the screen stays open in the other window with its panes attached, and `vm1`'s connection stays as it is

### Requirement: Reopen Offer
When the user creates a screen on a host whose `remote.ready` lists screens that the window does not show, the client SHALL first offer to open those screens, each with its name and number of panes, or to create a new screen. Choosing New Screen explicitly within a host directory SHALL count as choosing creation and SHALL skip that offer.

#### Scenario: Screens already running
- **WHEN** the user picks `vm1` through the general host picker and `vm1` runs the screens `api` and `infra`, which the window does not show
- **THEN** the client offers to open `api` and `infra`, and opening `api` shows it with its running panes

#### Scenario: Explicit creation in a host directory
- **WHEN** the user chooses New Screen within a host group which also lists unopened screens
- **THEN** a new screen is created on that host, and its existing screens remain unchanged

### Requirement: Remembered Remote Screens
The server SHALL keep the client's list of open remote screens in `remote-screens.json` in its configuration directory, written atomically with mode 0600. The file holds `{"version": 1, "screens": [{"target", "screenId", "name"?, "position"?, "closed"?}]}`, each target valid (see `access-control`, Remote Access Through SSH Tunnel), each (target, screenId) once; `closed` marks the screens of a host that was closed in a window, offered again but not reopened at start. `GET /api/remote/screens` SHALL return the list, empty when the file is missing or unreadable. `PUT /api/remote/screens` SHALL replace it and SHALL reject a body that does not have that shape; it remains for older clients. Both are available only as the equivalent native operations of a local main connection (see `client-connections`, Enumerated Native Requests); no listener serves these paths, and the control socket answers 404 for them.

`PUT /api/remote/screens/host` (native `remoteScreens.updateHost`) SHALL take `{"target", "screens": [{"screenId", "name"?, "position"?}], "closed"?}` and replace only that host's entries, in the place the host's first entry had in the list (a new host at the end), with `closed` on each entry when the body sets it. An empty `screens` SHALL forget the host. The hub SHALL apply the replacement to the stored list under a lock that it shares with every other service of the same configuration, so that writes for different hosts never undo each other, keep at most 200 entries, reject a body that does not have the shape without changing the list, and return the stored list. A local service supporting it SHALL announce `hub-host-state-v1` in `mux.welcome` on local main connections.

A client SHALL write, after every change to its remote screens, the entries of each host whose screens it shows or showed, with `remoteScreens.updateHost`, and SHALL NOT replace the entries of other hosts. It SHALL also write a host when it opens the first screen there and the entries stay the same. A host whose last screen leaves the window SHALL be forgotten, unless the window closed the host, which keeps its screens as `closed`. Without `hub-host-state-v1` a client SHALL NOT write the list; it still reads it and brings its screens back. On start, it SHALL restore the saved references and order, except `closed` entries, displayed within their host groups as described by Remote Screens In The Window. Hosts that it connects at its start SHALL have the order of the list among each other, whichever answers first, as if their screens had appeared in that order. The saved position format SHALL remain compatible with existing mixed lists. It SHALL connect a remembered screen's host only when the screen becomes visible, when that host is connected anyway, or, once at the window's start, when the setting `remote.reconnectHosts` lists the host or a lost application had it open (see Hosts Of A Lost Application). A remembered screen that its host no longer has SHALL be shown as missing, with an action to remove it.

#### Scenario: Restart
- **WHEN** the window shows a remote screen of `vm1` and the app is restarted
- **THEN** the screen is back in its host group in the remembered relative order, and it connects when the user opens it

#### Scenario: Unreachable host at start
- **WHEN** a remembered screen's host is unreachable when the app starts
- **THEN** the local screens are usable at once, and the remote screen shows its host as offline only when it is opened

#### Scenario: Host reconnected at start
- **WHEN** `remote.reconnectHosts` lists `vm1` but not `vm2`, and a window starts with remembered screens of both
- **THEN** the window connects `vm1` at once and brings back its screens, while `vm2` stays unconnected until the user opens one of its screens

#### Scenario: Several hosts at start
- **WHEN** the list holds screens of `vm1` before those of `vm2`, a window connects both at its start, and `vm2` answers first
- **THEN** the group of `vm1` is above that of `vm2`, unless the user has arranged them otherwise

#### Scenario: Two windows with different hosts
- **WHEN** two clients of one local service show screens of `vm1` and of `vm2`, and each writes its screens
- **THEN** the list holds the screens of both hosts, and a `closed` mark the native window wrote for `vm3` stays

#### Scenario: Two desktops of one configuration
- **WHEN** the services of two desktops write at the same time, one the screens of `vm1` and the other `vm2` as `closed`
- **THEN** the list holds the screens of `vm1`, and `vm2` as `closed`

#### Scenario: A closed host is not reopened
- **WHEN** the list holds `closed` screens of `vm1` and a window starts
- **THEN** the window does not bring them back or connect `vm1` for them

#### Scenario: Older local service
- **WHEN** a client's local service does not announce `hub-host-state-v1`
- **THEN** the client brings back the remembered screens and writes no change to the list

### Requirement: Screens On Hosts
The client SHALL retain host groups for recently connected hosts even when they have no open screens and are disconnected. It SHALL show the last observed names and pane counts of unopened screens, marking disconnected observations as last seen rather than live. Expanding a disconnected host SHALL connect and refresh its directory without creating a screen. Opening an existing screen SHALL add a reference to it; it SHALL NOT recreate a screen missing on the host. The group SHALL also offer creation of a new screen. Reading the directory at startup SHALL NOT connect its hosts.

#### Scenario: Find a collapsed screen
- **WHEN** the user detaches a screen on `vm1` while another screen there remains open
- **THEN** the detached screen is listed in `vm1`'s group with its name and pane count, and opening it attaches to its existing panes

#### Scenario: Detach the last screen
- **WHEN** the user detaches the last open screen on `vm1` and its connection is released
- **THEN** `vm1` remains in the host list with its last observed screens, and expanding it refreshes them without creating a screen

#### Scenario: Browse without opening a screen
- **WHEN** the user expands `vm1` with no open screen there
- **THEN** its connection lists the host's screens, opening one attaches to its running panes, and folding the group without opening any screen releases the connection

#### Scenario: Restart without connecting
- **WHEN** the client restarts with saved host directories and no active remote screen
- **THEN** host groups and their last observed screens remain available without opening SSH connections

#### Scenario: A cached screen no longer exists
- **WHEN** the user opens a cached screen which the host has since removed
- **THEN** the client reports the screen as missing and does not recreate it

### Requirement: Host Update
An authorized native main host connection SHALL support an explicit update intent. A client SHALL request it only after the user confirms the versions and keeper-session behavior. An older native daemon may be updated only with verified instance identity, session keepers and the matching installed replacement. An eligible legacy daemon SHALL use Confirmed Legacy Daemon Migration instead. A missing replacement, newer daemon, absent session keepers or blocked legacy migration SHALL stop nothing and return an actionable failure. No update SHALL deliberately end sessions.

The intent SHALL apply to one connection attempt and be consumed before a potentially mutating command; reconnect and ambiguous completion SHALL NOT replay it. Successful replacement SHALL report update progress and require a fresh handshake for the intended native daemon. A daemon already running the intended version SHALL remain running. Migration offers SHALL be structured metadata rather than inferred from message text; blocked legacy migration SHALL use `migration_unavailable` and SHALL NOT offer an ordinary update that cannot succeed.

The hub SHALL report ordinary update availability only when the daemon version has lower SemVer precedence than its own version, accepting one optional `v` prefix, comparing numeric prerelease identifiers numerically and ignoring build metadata; an invalid version SHALL NOT authorize a replacement. Unknown versions SHALL not imply an available update. Availability SHALL also require the verified instance, session preservation and matching replacement required by the shared replacement plan; for a connection that uses the daemon's own server (see `remote-hosts`, Server Installation) the replacement counts as matching when the client carries a server for the host, since a confirmed update installs it before it replaces the daemon. The window SHALL determine update eligibility solely from this metadata, including the keeper behavior. This metadata SHALL never bypass the replacement checks above.

The `update` metadata in `remote.ready` and in an `incompatible` `remote.error` SHALL be the whole plan for an ordinary update: `available`, `keepsSessions`, and `toVersion` when available. An available update SHALL keep every session of the host, so it ends no screen and no pane; the connection drops for a moment. A window SHALL offer an ordinary update only when `available` and `keepsSessions` are both true, SHALL name `toVersion` as the version the host gets, and SHALL NOT count or name screens or panes that end. With a hub that sends no `toVersion` the window SHALL name its local server's version instead.

The native desktop SHALL surface current host update offers outside host management. It SHALL also identify a connected daemon whose reported version has lower SemVer precedence than the app, even without an offer. This comparison SHALL be informational only and SHALL follow the same rules for version syntax and precedence as the hub. A notice SHALL belong to the current connection attempt. Inspecting it SHALL NOT initiate maintenance.

#### Scenario: Update a compatible older host
- **WHEN** a user confirms updating an older native daemon with keepers and a matching replacement
- **THEN** the instance-bound update preserves keeper sessions and connects to the freshly verified replacement

#### Scenario: Nothing to update
- **WHEN** a confirmed update finds the host already running the intended version
- **THEN** it connects without stopping that daemon

#### Scenario: Eligible legacy migration
- **WHEN** a host failure includes a positive migration offer and the user confirms it
- **THEN** the next connection consumes the migration intent once and preserves keeper-managed sessions through the conditional migration

#### Scenario: Migration unavailable
- **WHEN** legacy process identity or keeper compatibility cannot be verified
- **THEN** the UI explains the blocked reason and does not present a working update action or end sessions

#### Scenario: Newer or unparseable host version
- **WHEN** the daemon version is newer, equal in precedence, or unparseable
- **THEN** update availability is false and the window offers no ordinary update

#### Scenario: Confirming an update
- **WHEN** the hub reports `update` with `available` and `keepsSessions` true and `toVersion` `0.4.0` for `vm1`
- **THEN** the window asks to update `vm1` to `0.4.0`, says that its sessions keep running and names no screens or panes that end

#### Scenario: Availability without kept sessions
- **WHEN** a hub reports `available` true with `keepsSessions` false
- **THEN** the window offers no ordinary update

#### Scenario: Prerelease progression
- **WHEN** a host daemon runs `0.2.0-dev.9` and the hub runs `0.2.0-dev.10`, with all other update requirements met
- **THEN** the hub reports an available update

#### Scenario: Stable release follows its prereleases
- **WHEN** a host daemon runs `0.2.0-dev.1` and the hub runs `0.2.0`, with all other update requirements met
- **THEN** the hub reports an available update
- **AND** a hub of `0.2.0-dev.1` reports none for a daemon of `0.2.0`

#### Scenario: Build metadata only
- **WHEN** the hub's and the daemon's versions differ only in build metadata
- **THEN** the hub reports no available update

#### Scenario: Update offered without an install
- **WHEN** a client that carries a server for the host connects to an older compatible daemon with its own server
- **THEN** `remote.ready` reports the update as available with the client's version as `toVersion`, and nothing was uploaded

#### Scenario: The host and the hub are both behind the app
- **WHEN** the connected daemon has the same version as an older local service and no update is offered
- **THEN** the desktop identifies the older host and explains that this connection has no update available

#### Scenario: The replacement trails the app
- **WHEN** an older hub offers a host update to its own version and the user inspects the notice
- **THEN** the desktop offers that replacement version and sends no update intent before confirmation

#### Scenario: The connection changes
- **WHEN** the attempt with the older daemon ends and the replacement attempt reports no version or update
- **THEN** the older daemon notice and the previous offer are gone

### Requirement: Port Forwards Through The Hub
The server SHALL offer forwards from a local port to a port of a host:
- `POST /api/remote/forwards` with `{"target", "port"}` opens one and answers `{"id", "target", "remote", "local", "url", "state"}` once the forward is verified;
- `GET /api/remote/forwards` lists all active forwards with their `state`, `up` or `down`; saved inactive entries SHALL NOT appear in this array;
- `DELETE /api/remote/forwards` with `{"target", "port"}` stops one, and disables its saved preference if present.

The `id` SHALL name this forward alone, in the answer and in the list. It SHALL stay the same while the forward is rebuilt, and no other forward SHALL ever have it, also not the next one of the same port, so that a client can tell the two apart although it has seen neither end nor start.

The routes are available only as the equivalent native operations of a local main connection (see `client-connections`, Enumerated Native Requests); no listener serves these paths, and the control socket answers 404 for them. A forward SHALL run as an `ssh -N` of its own to the validated target, from local `127.0.0.1:<local>` to `localhost:<port>` on the host. For a new unsaved forward without an explicit local port, the local port SHALL be the host's port when it is free on `127.0.0.1` and `::1`, and any free loopback port otherwise. The `url` SHALL be `http://localhost:<local>`. A forward SHALL live until it is stopped or the server exits, independently of host-screen connections. When its `ssh` exits, the server SHALL keep the local port reserved and rebuild the forward on it with growing waits up to 10 seconds, reporting it as `down` meanwhile. A second request for the same target and port SHALL return the existing forward, unless it explicitly requests a different local port. More than 32 active or opening forwards for one host SHALL be refused with 409 and code `forward_limit`.

POST SHALL also accept optional `local` and `automatic`. An explicit `local`, and otherwise a saved mapping's `local`, SHALL be used exactly, with 409 `local_port_conflict` if unavailable; neither SHALL silently fall back. An existing forward requested with a different `local` SHALL yield 409 `active_mapping_conflict` without changing it. An explicit successful POST SHALL enable an existing saved rule and save a successfully selected alternate port. POST SHALL NOT create a saved rule by itself. `automatic: true` SHALL neither enable a disabled rule nor select an alternate; it SHALL return 409 `forward_paused` for a disabled rule, and combining it with `local` SHALL be invalid. Existing requests with neither optional field SHALL remain explicit actions.

#### Scenario: Forward a dev server
- **WHEN** the UI requests a forward of port 5173 on `vm1`, and a dev server listens there
- **THEN** the answer names `http://localhost:5173` when that local port is free, and requests to it reach the dev server

#### Scenario: Forward rebuilt
- **WHEN** the `ssh` of a forward is killed
- **THEN** the forward is rebuilt on the same local port and keeps its `id`

#### Scenario: Stopped and opened again
- **WHEN** a forward is stopped and another one of the same port is opened on the same local port
- **THEN** the second one has another `id`

#### Scenario: Legacy caller and active list
- **WHEN** an existing caller posts only target and port for an unsaved mapping whose same-numbered local port is occupied
- **THEN** it receives an active forward on a free alternate port, repeated POST returns that forward, and GET retains its existing array and up/down shape
- **AND** no saved preference is created and inactive preferences never enter that array

#### Scenario: Explicit local port and live mismatch
- **WHEN** POST explicitly requests a local port that is occupied on either loopback family, or a different local port for an already active mapping
- **THEN** it returns 409 with `local_port_conflict` or `active_mapping_conflict` respectively, without moving a forward or changing a preference

#### Scenario: Capacity and detachment
- **WHEN** a host already has 32 active or opening forwards and its last screen is detached
- **THEN** those forwards remain, requesting an existing one succeeds, and opening a 33rd yields 409 `forward_limit`
- **AND** the limit does not prevent a forward for another host

### Requirement: Detected Ports In The Window
For each connected host, the client SHALL list the ports of its last `ports.changed`. Each port shows its process, and either its local address with "Open in browser" and "Stop" when it is forwarded, or "Forward" when it is not. Saved preferences and active forwards SHALL remain available independently of discovery; an absent discovery entry SHALL NOT imply that a manually entered service is not listening. The client SHALL join entries by target and remote port and distinguish a paused saved rule from a failed restore and from an active forward being rebuilt. A port that appears on a connected host SHALL be offered in the host's port list, not announced in a notice. A URL whose host is `localhost`, `127.0.0.1`, `0.0.0.0` or `[::1]`, opened from a remote pane's output, SHALL open the forwarded local address with the same scheme, path, query and fragment. When that port is not forwarded yet, the client SHALL forward it first, since the click counts as the user's consent, including explicit resumption of a paused saved rule. A saved-port conflict SHALL be shown without opening an unrelated local service or silently remapping the URL. Local panes SHALL keep opening such URLs as they are.

The experimental native workspace SHALL retain observations for the exact current host connection, distinguish not-yet-reported from a reported empty list, and discard live observation authority on disconnect or replacement. Invalid or over-limit replacements SHALL NOT become an empty successful observation. Passive inspection SHALL neither start a forward nor restore a saved rule; existing server-owned restoration on successful host readiness is unchanged.

#### Scenario: Link in a remote pane
- **WHEN** a remote pane on `vm1` prints `http://localhost:5173/app` and the user opens it, with port 5173 not forwarded
- **THEN** the client forwards port 5173 of `vm1` and opens `http://localhost:<local>/app` in the browser

#### Scenario: New port notice
- **WHEN** `vite` on `vm1` starts listening on port 5173 while the window is connected to `vm1`
- **THEN** no notice appears, and `vm1`'s port list offers 5173 with `vite` to forward and open

#### Scenario: Saved ports without discovery
- **WHEN** saved frontend and API mappings exist but the host has sent no discovery list or no longer lists those ports
- **THEN** both mappings remain available with their saved local ports and preferences, joined with any active forwards without duplicates

#### Scenario: First list and explicit paused link
- **WHEN** a reconnected host sends its initial port list containing a paused saved mapping
- **THEN** it is listed without being resumed automatically
- **AND** a later explicit link click resumes using the saved local port, preserving the link's scheme, path, query and fragment, or reports the saved-port conflict without opening that URL

#### Scenario: Native observation belongs to one connection
- **WHEN** a native host reconnects or a delayed `ports.changed` belongs to its previous connection
- **THEN** the replacement has no current observation until its own valid list arrives, and the delayed list cannot populate it
- **AND** a valid empty list clears detected suggestions while active and saved mappings remain available

#### Scenario: Native discovery absent or invalid
- **WHEN** the native workspace has received no valid port list, or receives a malformed or over-limit replacement
- **THEN** it distinguishes missing discovery from a reported empty list, preserves only valid current-connection observations, and still permits deliberate manual mappings
- **AND** inspection and rejected observations submit no forwarding mutation

### Requirement: Automatic Port Forwarding
The setting `remote.autoForwardPorts` SHALL be off by default. When it is on, the hub SHALL forward every port that appears in a host's `ports.changed` on a connection it relays, without a click and without a notice. A connection's first list, including the first after a reconnect, SHALL count as already listening; lists SHALL be followed while the setting is off, so that turning it on forwards only what appears afterwards. A port SHALL NOT be forwarded automatically when it has a forward (opening, up or being rebuilt), when its saved mapping is disabled, or when it was forwarded automatically for the same process while the host stayed connected through at least one relay; several windows connected to one host SHALL cause at most one forward. Automatic forwards SHALL preserve saved local ports and SHALL NOT create saved rules, resume a stopped rule or silently remap a saved-port conflict. They SHALL appear in the active forwards and `hub.changed` like any other. With no client connection to a host there is no discovery, and nothing SHALL be forwarded for it.

A local service that forwards automatically SHALL announce `hub-auto-forward-v1` in `mux.welcome` on its local main connections. Clients SHALL NOT send automatic forward requests of their own; they only show the forwards the hub reports. `POST /api/remote/forwards` SHALL keep accepting `automatic: true` from older clients.

#### Scenario: Default
- **WHEN** a port appears on a connected host and the setting has its default value
- **THEN** no forward is opened until the user asks for one

#### Scenario: A port appears with the setting on
- **WHEN** the setting is on, a window is connected to `vm1` and `vite` starts listening on port 5173 there
- **THEN** the hub forwards 5173 without a notice and the window lists it as forwarded

#### Scenario: Two windows on one host
- **WHEN** two windows are connected to `vm1` and a port appears there with the setting on
- **THEN** exactly one forward of that port is opened

#### Scenario: Stopped by the user
- **WHEN** the user stops an automatic forward and the same program listens on the port again while the host stays connected
- **THEN** it is not forwarded again; another program on that port is

#### Scenario: Automatic forwarding respects a pause
- **WHEN** automatic forwarding is enabled and a port reappears after its saved mapping was stopped, including a request from a window with stale state
- **THEN** the saved mapping remains disabled and no forward is opened for it automatically

#### Scenario: Automatic forwarding uses saved port
- **WHEN** automatic forwarding attempts an enabled saved mapping whose local port is occupied
- **THEN** the attempt reports `local_port_conflict` and preserves the mapping, while an unrelated new unsaved port can still be forwarded without being remembered

#### Scenario: Older local service
- **WHEN** a client's local service does not announce `hub-auto-forward-v1`
- **THEN** no port is forwarded automatically, the setting stays editable, and the client sends no automatic request in its place

### Requirement: Screen Default Names Per Host
A new screen SHALL get its default name `Screen N` from the server that holds it, using the smallest unused positive integer among that server's screens, so local screens and each remote host count independently and a host's screens the window does not show reserve their names. The window SHALL create a host's screen without a name when the host announces `screen-names-v1` (see `mux-protocol`, Server-Chosen Screen Names). Existing server, restored and user-selected names SHALL remain unchanged; names on another host SHALL NOT affect a host's choice.

#### Scenario: Independent numbering
- **WHEN** local screens already use Screen 1 through Screen 3 and a new screen is created on an otherwise empty remote host
- **THEN** the new remote screen is named Screen 1

#### Scenario: Existing unopened screen
- **WHEN** a host already has an unopened Screen 1 and a new screen is created there
- **THEN** the host names the new screen Screen 2

#### Scenario: Existing names survive
- **WHEN** a workspace restores a screen named Default or a user-selected name
- **THEN** that name is preserved

#### Scenario: Older host
- **WHEN** a new screen is created on a host whose `mux.welcome` lacks `screen-names-v1`
- **THEN** the window sends `create_screen` named with the smallest `Screen N` that neither the host's screens it knows nor the window's screens of that host use at that moment, and does not rename the screen later

### Requirement: Host Group Order API
`PUT /api/remote/host-order` SHALL accept `{order:[target,…]}`, replace the stored order and return it as `{version:1,order:[target,…]}`, storing a repeated target once; an invalid target, a value that is not a list of strings, more than 256 targets or an unknown field SHALL be rejected without a change. Windows read the stored order through `remote.directory.get` (see Merged Host Directory). The update is available only as the equivalent native operation of a local main connection (see `client-connections`, Enumerated Native Requests); no listener serves this path, the control socket answers 404 for it, and it SHALL NOT connect to a host.

#### Scenario: Order replaced
- **WHEN** the UI sends `PUT /api/remote/host-order` with `{"order":["vm2","vm1","vm2"]}`
- **THEN** the response is `{"version":1,"order":["vm2","vm1"]}` and a later `remote.directory.get` carries the order `vm2`, `vm1`

#### Scenario: Invalid order
- **WHEN** the UI sends an order containing ` vm1` with surrounding whitespace
- **THEN** the request is rejected with 400 and the stored order is unchanged

### Requirement: Saved Forward Preferences API
`/api/remote/forward-preferences` SHALL provide GET, PUT and DELETE for mappings keyed by validated target and remote port, using the wire shapes in `docs/protocol.ts`. GET SHALL return `{version:1,forwards:[{target,remote,local,label,enabled,lastError?}]}`, ordered by target and remote port. PUT SHALL merge only supplied fields for one mapping; DELETE SHALL forget it. These metadata operations SHALL neither connect a host nor open or rebuild a forward.

#### Scenario: Save a manual mapping
- **WHEN** PUT receives `{target:"vm1",port:5173,local:15173,label:"Frontend"}` without a running forward or discovery
- **THEN** it returns the saved entry with remote 5173, local 15173 and enabled true, and starts no SSH process
- **AND** an omitted local port on creation defaults to the remote port, and an omitted label serializes as an empty string

#### Scenario: Remember an active mapping
- **WHEN** PUT creates a preference for an active forward and omits local
- **THEN** it saves the forward's actual local port and label, and keeps the live tunnel unchanged
- **AND** an explicit local different from that active port is rejected with 409 `active_mapping_conflict`

#### Scenario: Edit without resuming
- **WHEN** PUT supplies only a label for an existing paused saved mapping
- **THEN** the local port and disabled state are preserved and no forward starts
- **AND** omitted label preserves its value, while an empty string clears it

### Requirement: Durable Forward Preferences
The local server SHALL save `{version:1,forwards:[{target,remote,local,bind,autoLocal,label,enabled}]}` in `remote-forwards.json` in its private configuration directory with atomic, owner-only writes. Successful mutations SHALL survive reconstruction and preserve unrelated entries. Missing, unreadable or invalid documents SHALL yield an empty list without starting SSH or rewriting the file. Runtime failures SHALL NOT be persisted.

#### Scenario: Restart and independent updates
- **WHEN** two windows save different mappings, including frontend and API ports on the same host, and the local server is reconstructed
- **THEN** both mappings, labels, local ports and enabled states remain saved, with no forward opened merely by construction or reads

#### Scenario: Missing or corrupt preferences
- **WHEN** the file is absent, unreadable, malformed, has an unsupported version or fails saved-data validation
- **THEN** preferences read as empty, no host connects, and reading does not replace the file

#### Scenario: Write failure
- **WHEN** a preference mutation, durable Stop or successful-open preference update cannot be written
- **THEN** the request returns 500 `storage_failure`, previous saved state remains and the client does not claim the change succeeded
- **AND** an uncommitted newly opened forward is cleaned up, while Stop does not claim a persistent pause or remove the existing forward before saving the disabled state

### Requirement: Lazy Saved Forward Restoration
After successfully sending `remote.ready` for a user-requested host connection, the hub SHALL attempt that target's enabled saved mappings without waiting for discovery or blocking screen relay. Repeated connections SHALL reuse active or opening forwards. Startup, authentication, reads and preference edits SHALL never trigger restoration. Disabled rules SHALL remain stopped across reconnects and server restarts.

#### Scenario: Connect only one saved host
- **WHEN** the user opens a screen or explicitly browses `vm1`, reaching `remote.ready`, and enabled mappings also exist for `vm2`
- **THEN** enabled mappings for `vm1` are restored at their saved ports without waiting for detected listeners
- **AND** `vm2` stays unconnected and disabled mappings stay stopped

#### Scenario: Failed or unauthorized connection
- **WHEN** a host connection is rejected or fails before `remote.ready`
- **THEN** no saved forwards are restored for it and local screens remain usable

#### Scenario: Multiple windows connect
- **WHEN** multiple windows connect the same host and request the same saved mapping concurrently
- **THEN** at most one opening attempt or supervised forward exists for that mapping at a time, and other mappings can progress independently

### Requirement: Saved Port Conflicts And Retry
Saved mappings SHALL retain their local port on restore and retry unless the client explicitly opted into `autoLocal`. Automatic mappings SHALL try the remote port and then an available alternate on initial start or restore; an explicit local port SHALL remain exact. Established tunnels SHALL retain their actual port and binding during rebuilds. A port occupied on `127.0.0.1` or `::1` SHALL yield `local_port_conflict`; uncertain availability SHALL NOT count as free. An initial restore failure SHALL leave the saved rule available with runtime `lastError` in GET preferences. A later successful host connection or explicit Forward/Resume SHALL retry; reads SHALL NOT. Fixed-port rules SHALL change their port only after an explicit successful alternate-port action.

#### Scenario: IPv4 or IPv6 collision
- **WHEN** another listener owns a saved port on either IPv4 or IPv6 loopback during restore
- **THEN** that mapping stays inactive with `lastError.code: "local_port_conflict"`, its saved port stays unchanged, the other listener is untouched and other saved ports can restore

#### Scenario: Choose an alternate or retry the original
- **WHEN** the user requests a different numeric local port explicitly, or retries after the original port becomes free
- **THEN** success opens exactly the selected port and updates the saved local port and enabled state
- **AND** failure preserves the previous saved port and enabled state

#### Scenario: Query failures without hub messages
- **WHEN** an enabled saved mapping fails SSH validation or forwarding after its host is ready
- **THEN** GET preferences exposes the failure's code, message and optional hint, GET active forwards omits the failed initial opening, and the hub sends no extra messages after `remote.ready`
- **AND** polling does not retry, a subsequent successful connection or explicit retry can retry, and successful opening clears the runtime error

### Requirement: Stop And Forget Saved Forwards
Stop SHALL close the forward and persist `enabled:false` when a saved rule exists; an already inactive saved rule SHALL also be stoppable. Only an explicit successful Forward/Resume, including a loopback-link click, SHALL re-enable it. Forget SHALL idempotently remove only the preference and its runtime error, leaving a running forward and its supervisor intact. The client SHALL explain that forgetting does not stop a live tunnel.

#### Scenario: Persistent Stop and explicit Resume
- **WHEN** the user stops an active or inactive saved mapping
- **THEN** DELETE active forwards returns 204, its live forward is gone and the saved rule is disabled even after a reconnect or restart
- **AND** an explicit successful POST resumes at the saved port and enables that rule again

#### Scenario: Forget a running or inactive mapping
- **WHEN** the user forgets a saved mapping, repeating the request if necessary
- **THEN** DELETE preferences returns 204, the preference is absent and any existing live forward continues on its current port
- **AND** the forgotten rule is not restored after restart; a later Stop of an unsaved absent forward retains the existing 404 response

### Requirement: Ordered Forward Mutations
Mutations SHALL have one server-defined order per target and remote port. Completed Stop or Forget SHALL NOT be undone by earlier opening work, queued restoration, stale completion or rollback. Independent mappings SHALL NOT wait for another mapping's SSH operation. Clients SHALL refresh active and saved state across windows and ignore responses superseded by a newer mutation or read.

#### Scenario: Stop races restoration
- **WHEN** Stop overlaps an opening or queued restore and returns successfully
- **THEN** the saved rule is disabled, no earlier work can leave its forward running afterward, and later automatic attempts cannot resume it

#### Scenario: Forget races restoration
- **WHEN** Forget overlaps an opening or queued restore
- **THEN** a forward ordered before Forget may remain live, but after Forget succeeds no earlier completion or rollback recreates the preference and a restore ordered afterward skips the absent rule

#### Scenario: Retry and unrelated windows
- **WHEN** one mapping's SSH attempt is slow while another window edits a different mapping, or repeats a completed save, Stop, Forget or open
- **THEN** the different mapping can progress, repeated requests do not create duplicate entries or forwards, and successful changes become visible in other windows without stale responses resurrecting removed entries

### Requirement: Manual Forwarding And Remember Consent
The client SHALL support entering a target, remote port and optional explicit local port without discovery or a live host screen. Remember SHALL be opt-in, including for manual entries, detected-port actions and terminal-link forwards. Saved labels SHALL be bounded plain text. Multiple mappings per host SHALL remain independent, and service protocol, TLS, WebSockets and application authentication SHALL pass through unchanged.

#### Scenario: Manual frontend and API
- **WHEN** the user manually forwards frontend and API ports that discovery does not list and chooses Remember for them
- **THEN** both mappings work and are saved independently with their actual local ports, ready for lazy restoration after a restart
- **AND** forwarding without Remember creates no preference

#### Scenario: Manual save while disconnected
- **WHEN** the user saves a manual mapping without asking to start its forward
- **THEN** it is listed as saved without any SSH connection and can later be started explicitly or restored when the host connects

### Requirement: Reverse Forwards Through The Hub
The server SHALL offer reverse forwards, from a port of a host to a port of this machine (shapes in `docs/protocol.ts`):
- `POST /api/remote/reverse-forwards` with `{"target", "port", "local"}` opens one, with `port` the host's port and `local` the port here, and answers `{"target", "remote", "local", "state"}` once the host's relay reported that it listens;
- `GET /api/remote/reverse-forwards` lists all active reverse forwards with their `state`, `up` or `down`; saved inactive rules SHALL NOT appear in it;
- `DELETE /api/remote/reverse-forwards` with `{"target", "port"}` stops one, and disables its saved rule if present; it answers 404 only for an absent forward without a saved rule.

A reverse forward SHALL live until it is stopped or the server exits, independently of host-screen connections. When its `ssh` exits, the server SHALL rebuild it with the same ports and growing waits up to 10 seconds, reporting it as `down` meanwhile. A second request for the same target and port SHALL return the existing reverse forward when `local` matches, and 409 `active_mapping_conflict` otherwise. A port in use on the host SHALL yield 409 `host_port_conflict`. More than 32 active or opening reverse forwards for one host SHALL be refused with 409 `forward_limit`; forwards and reverse forwards are counted separately. POST SHALL NOT accept `automatic`, and SHALL NOT create a saved rule; an explicit successful POST SHALL enable an existing saved rule and save its `local`.

#### Scenario: Share a local model server
- **WHEN** the UI requests a reverse forward of local port 11434 to port 11434 on `vm1`, and a service listens on `localhost:11434` here
- **THEN** the answer reports it `up`, and a program of the user on `vm1` reaches that service at `localhost:11434`

#### Scenario: Reverse forward rebuilt
- **WHEN** the `ssh` of a reverse forward is killed
- **THEN** it is reported `down` and rebuilt with the same ports

#### Scenario: Port taken on the host
- **WHEN** port 8080 of `vm1` is in use there and the UI requests a reverse forward to it
- **THEN** the answer is 409 with `host_port_conflict`, and no reverse forward remains

### Requirement: Saved Reverse Forwards
`/api/remote/reverse-forward-preferences` SHALL provide GET, PUT and DELETE for rules keyed by validated target and host port, separate from forward preferences: GET answers `{"version": 1, "forwards": [...]}` with `target`, `remote`, `local`, `enabled` and a runtime `lastError` when the last restore failed; PUT `{"target", "port", "local"?}` creates an enabled rule (with `local` from the request, else the active reverse forward's, else `port`) or changes `local`; DELETE removes a rule and leaves an active reverse forward running. These operations SHALL NOT contact a host or start anything. Rules SHALL persist in `remote-reverse-forwards.json`, at most 32 per host and 256 in total (409 `preference_limit` beyond).

When a host's screen connection reaches `remote.ready`, the server SHALL open the enabled rules of that host that are not active, in the background, recording a failure as `lastError`. Stop SHALL disable a saved rule durably; only an explicit POST enables it again. A restore SHALL never enable a disabled rule.

#### Scenario: Remembered share restored
- **WHEN** a rule for `vm1` port 11434 is saved and enabled, the server restarts and the user opens a screen of `vm1`
- **THEN** the reverse forward is opened after `remote.ready`, without a further request

#### Scenario: Stopped share stays paused
- **WHEN** the user stops a saved reverse forward and later connects its host again
- **THEN** it is not restored until the user resumes it explicitly

### Requirement: Sharing Local Ports In The Window
The window SHALL offer sharing a local port with a host only as the user's own action for a chosen host, with the local port and the host's port (by default the same number), and SHALL list each host's reverse forwards and saved rules with Stop, Resume and Forget, apart from that host's forwarded ports. Wherever the user starts sharing, the window SHALL state that programs running as the user on that host can use the local service, and SHALL warn more strongly for ports of administrative services (22, 2375, 2376, 3389, 5900, 6443 and 10250). Resuming a saved rule and restoring it on connect SHALL NOT ask again. Nothing a host sends, and no link in a pane, SHALL offer or start a reverse forward.

#### Scenario: Share from the Hosts panel
- **WHEN** the user shares local port 11434 with `vm1` and checks Remember
- **THEN** the window posts the reverse forward and then saves the rule, and lists it under `vm1` as shared

#### Scenario: Administrative port
- **WHEN** the user enters local port 2375 to share
- **THEN** the window shows the stronger warning before the user can share it

### Requirement: Native Host Management Surface
An authorized native main client SHALL have equivalents of the existing host, preference, order, catalog, remembered-screen and forwarding API operations through its assigned service. Reads and metadata edits SHALL retain their existing absence of connection side effects. Remote-window and restricted-agent connections SHALL not gain local hub or forwarding authority.

The experimental native workspace SHALL provide passive inspection of the assigned local service's merged host directory. Cached Screens SHALL remain observations rather than open-screen references or evidence of current host reachability. Inspection and refresh SHALL neither contact a remote host nor mutate local or remote state. A failed refresh SHALL preserve the last valid directory from the same local connection and report its failure, distinguishing it from a successfully empty directory. Results superseded by a refresh or local connection replacement SHALL not replace the current directory. Directory reads SHALL not interrupt terminal event delivery, and closing their owner SHALL cancel pending reads and complete owned cleanup.

The experimental native workspace SHALL also provide explicit target entry, display-name editing and removal from its saved host list through its assigned local service. A display name SHALL NOT change the SSH target. Removing host metadata SHALL preserve open Screens, sessions and independently owned forwards. Current connection work MAY remain visible separately from the saved directory.

#### Scenario: Native host metadata
- **WHEN** a native main window reads or edits its saved host metadata without requesting a connection
- **THEN** the same validated metadata is returned or saved and no SSH connection or listener is started

#### Scenario: Native saved forwarding
- **WHEN** a native main window deliberately connects a host
- **THEN** only that host's enabled saved forwards/reverse forwards may restore, with the existing Stop, Forget, ordering and endpoint-exclusion rules

#### Scenario: Inspect cached native hosts
- **WHEN** the experimental native workspace inspects a merged directory containing aliases and previously observed Screens
- **THEN** those observations remain available without connecting, creating or attaching a Screen, restoring a forward, or claiming that a host is currently reachable

#### Scenario: Refresh fails after a successful observation
- **WHEN** a native directory refresh fails or returns an invalid or unadmittable response after a valid result from the same local connection
- **THEN** the last valid directory remains available with a refresh failure and local terminals continue processing their events
- **AND** a first-read failure is not presented as an empty directory, while a later successful empty response replaces the old observations

#### Scenario: Directory invalidated during a read
- **WHEN** `hub.changed` arrives while the native workspace is reading the directory
- **THEN** it performs a subsequent passive refresh and a superseded result does not overwrite the current directory
- **AND** repeated notifications do not require an unbounded queue of reads

#### Scenario: Local directory owner replaced
- **WHEN** the local service connection is replaced while a directory read or its presentation delivery is pending
- **THEN** the old connection's result is ignored, its retained directory is not attributed to the replacement, and the replacement reads its own directory when ready

#### Scenario: Close while a native directory read is pending
- **WHEN** the native workspace completes an accepted owner shutdown while directory setup or a read is pending
- **THEN** the pending directory work is cancelled and its owned stream cleanup completes without publishing a later directory result
- **AND** no remote host or saved forward is started by shutdown

### Requirement: Merged Host Directory
`GET /api/remote/directory` and native `remote.directory.get` SHALL return a deduplicated directory and saved host order using the shapes in `docs/protocol.ts`. It SHALL combine known hosts, aliases, cached screens, and hosts of saved or active forwards and reverse forwards, excluding hidden hosts and applying saved group order. Reads SHALL not connect hosts. Native remote-window and restricted callers SHALL not gain this operation.

#### Scenario: Sources merged without connection
- **WHEN** one host appears in SSH configuration, cached screens and saved forwards and another appears only in reverse forwards
- **THEN** both visible hosts appear once, with aliases and cached screen data preserved, in saved group order, and no SSH process starts

#### Scenario: Forgotten host still has a tunnel
- **WHEN** a hidden host retains an active forward
- **THEN** the passive directory excludes it and the forward keeps running

#### Scenario: Restricted caller
- **WHEN** a remote-window native connection or owner/grant control socket requests the merged local directory
- **THEN** the request is rejected and no metadata is exposed

### Requirement: Hub Changes On The Local Connection
A hub supporting `hub-host-decisions-v1` SHALL notify local clients with `hub.changed` after host metadata, active or saved forwards, restoration errors, or supervised up/down state changes. Notifications MAY coalesce, but a subscribed client SHALL be able to refresh the final state. They SHALL not be injected into host relays. Clients SHALL refresh passively on notification and reconnect, without polling a supporting hub or starting tunnels.

#### Scenario: Another window edits a mapping
- **WHEN** one window saves, pauses or forgets a mapping
- **THEN** other subscribed local windows refresh the resulting state without waiting for a poll

#### Scenario: A forward loses its SSH process
- **WHEN** a forward or reverse forward becomes down and is subsequently rebuilt
- **THEN** local clients are notified of changes and passive reads expose the current state

#### Scenario: Notification during a local mutation
- **WHEN** an invalidation arrives while the window is changing a mapping
- **THEN** a refresh after the mutation reads the latest state and no stale response resurrects removed data

#### Scenario: Reconnect and old hubs
- **WHEN** a client reconnects to the local hub
- **THEN** it refreshes current metadata and forwards; polling is used only if the hub lacks the capability

### Requirement: Native Entered Host Connection
The experimental native workspace SHALL accept a deliberately entered valid SSH target in addition to its known directory entries. It SHALL validate the exact target before effects, reveal a previously hidden target through the local host preferences API, and connect only after a confirmed preparation result while the original browse request remains active. An optional display name SHALL be metadata only. This action SHALL NOT promise an offline bookmark for an unnamed target before successful connection.

#### Scenario: Enter a new target or restore a hidden target
- **WHEN** a user submits a valid SSH target that is absent from the accepted directory or was previously forgotten
- **THEN** the native client deliberately reveals that exact target and starts its browse connection only after the local service confirms preparation
- **AND** existing target validation, source admission, session ownership and saved-forward restoration rules remain in effect

#### Scenario: Leave during preparation
- **WHEN** the user cancels the pending connection request, leaves Hosts, or closes the window before preparation completes
- **THEN** late preparation completion cannot start a new host connection
- **AND** already submitted metadata work is reconciled without repeating it, while existing open Screens retain their connection demand

#### Scenario: Invalid target or preparation failure
- **WHEN** the target or display name is invalid, preparation is rejected, or its completion is uncertain
- **THEN** no host connection starts from that request, its failure remains visible, and a failed unlisted connection is not represented as a saved or reachable host

### Requirement: Native Host Metadata Mutation Ownership
Native host metadata actions SHALL carry their assigned local owner, exact target and request identity, use bounded admission, and submit each admitted action at most once. Directory refresh and mutation outcomes SHALL remain distinct. A rejected, uncertain or stale result SHALL NOT become a claimed success; fresh reads and hub.changed SHALL reconcile effective metadata without replaying a mutation or a connection continuation.

#### Scenario: Rename or clear a display name
- **WHEN** a user changes or clears the display name of a host
- **THEN** the local service receives only that target metadata change, the confirmed directory reflects it, and neither SSH target identity nor open work changes

#### Scenario: Remove metadata while work remains open
- **WHEN** a user removes a host with an open Screen or independent forward from the saved list
- **THEN** its saved metadata is forgotten through host.forget while its running Screen, sessions and forwards continue
- **AND** later cache observations do not silently restore the forgotten directory entry

#### Scenario: Duplicate, uncertain or obsolete mutation
- **WHEN** an action duplicates pending work, loses its reply, or arrives from an obsolete local owner
- **THEN** it cannot create overlapping duplicate effects or alter another owner, uncertainty remains explicit, and a subsequent refresh does not claim the lost request succeeded

#### Scenario: Mutation during directory refresh and shutdown
- **WHEN** hub.changed overlaps a mutation or shutdown starts while API work is pending
- **THEN** stale directory data cannot replace the latest confirmed view, terminal delivery continues, and shutdown joins the owned work without replay or late connection creation

### Requirement: Native Outbound Port Workflow
The experimental native main workspace SHALL offer manual and detected outbound forwards through its assigned local service, with explicit or automatic local-port selection, interface binding, Stop/Resume, client-local restoration, local-settings Save and Forget. Shared service names and manual catalog entries SHALL be managed on the connected host. Legacy local labels MAY be offered for explicit migration without overwriting shared names on connection. Existing mapping, conflict, persistence and restoration rules SHALL apply. Screen detachment and closing the Ports surface SHALL NOT implicitly stop forwards.

#### Scenario: Native manual mapping without a Screen
- **WHEN** a user enters a valid target and port without discovery or an open Screen, and explicitly starts it with Remember
- **THEN** the assigned local service opens that exact mapping and saves its actual local port only after confirmed opening
- **AND** another mapping can progress independently, while starting without Remember creates no saved preference

#### Scenario: Native local settings without connection
- **WHEN** a native user saves local forwarding settings without starting a tunnel
- **THEN** only that mapping's local port, binding, automatic allocation and restoration choices change, with omitted fields preserved and no SSH connection or forward started

#### Scenario: Native shared service names
- **WHEN** a native user saves or removes a service name
- **THEN** the mutation goes to the connected host catalog, is acknowledged after persistence, and is visible on every connected client without starting a tunnel

#### Scenario: Native Stop Forget and alternate port
- **WHEN** a native user stops or forgets a mapping, or explicitly selects an alternate local port after a conflict
- **THEN** Stop durably pauses it, Forget removes only saved metadata and leaves a live forward running, and an alternate updates the saved port only after confirmed success
- **AND** no conflicting listener or open Screen is terminated

#### Scenario: Native Remember partly fails
- **WHEN** opening succeeds but the separately requested Remember operation fails
- **THEN** the live mapping remains visible and usable, the failed save is reported separately, and the client does not claim the preference was saved

### Requirement: Native Forwarding Request Ownership
Native forwarding requests SHALL retain the assigned local owner, exact mapping and request identity with bounded admission. Slow work for one mapping SHALL NOT block terminal delivery, host metadata, passive reads or admitted work for unrelated mappings. Unsubmitted work SHALL be discarded on owner shutdown, submitted work SHALL retain cleanup ownership, and no mutation SHALL be replayed after an uncertain result.

#### Scenario: Native slow mapping and ordered Stop
- **WHEN** one mapping's opening is pending and the user requests Stop for it while another mapping and local terminal remain active
- **THEN** Stop is ordered for the same mapping, older browser-open consent is revoked, and unrelated admitted work continues
- **AND** duplicate pending requests or exhausted admission produce no duplicate side effects

#### Scenario: Native owner or window closes
- **WHEN** the owner changes or its window closes while forwarding setup, a request or cleanup is pending
- **THEN** obsolete results cannot affect the replacement, unsent mutations and browser continuations are discarded, and owned cleanup finishes without resubmitting work
- **AND** the client does not treat loss of a caller as proof that a service-owned forward stopped

### Requirement: Native Forwarding Reconciliation
Native active and saved forwarding reads SHALL preserve their independent last-good values on failure and refresh passively on supported `hub.changed` notifications. Read invalidation SHALL NOT erase a valid mutation acknowledgement. Superseded snapshots SHALL NOT overwrite newer state, and reconciliation after an uncertain mutation SHALL report effective state without claiming that lost request succeeded.

#### Scenario: Native invalidation overlaps acknowledgement
- **WHEN** `hub.changed` arrives before or after a mapping acknowledgement or during its refresh
- **THEN** the valid acknowledgement remains identified, invalidations coalesce into a fresh passive observation, and stale responses do not restore removed or paused state

#### Scenario: Native lost reply and partial read failure
- **WHEN** a mutation's reply is lost and either its active or saved refresh fails
- **THEN** the request remains explicitly uncertain, each successfully read resource updates while the other's last-good state remains distinguishable, and no mutation is replayed

### Requirement: Native Forwarded Browser Activation
Native browser opening for a remote loopback link SHALL require a deliberate captured source action, a validated opening acknowledgement and subsequent passive confirmation of the same up mapping. Only the admitted HTTP(S) scheme, path, query and fragment SHALL survive replacement with `localhost` and the confirmed local port. Browser consent SHALL be separately revocable and SHALL NOT follow a replacement terminal or owner. These checks do not reserve the listener across OS browser dispatch.

#### Scenario: Native exact-source loopback link
- **WHEN** a remote terminal link is deliberately activated while another Screen becomes selected during forwarding
- **THEN** only the original target and mapping can authorize the rewritten URL, and the original scheme, path, query and fragment are preserved
- **AND** a malformed acknowledgement, conflict, down mapping or failed verification opens no browser URL

#### Scenario: Native stale browser continuation
- **WHEN** Stop, a superseding mapping action, explicit cancellation, initiating-surface closure, source detachment or replacement, or owner shutdown revokes a pending open
- **THEN** a late reply cannot open a browser or restart forwarding from that continuation
- **AND** closing only the initiating surface does not imply that an already admitted forward was stopped

#### Scenario: Native cross-window Stop before open
- **WHEN** another client stops a mapping and passive reconciliation observes that stop before browser dispatch
- **THEN** the observed absent or changed mapping prevents browser dispatch from the old request
- **AND** verification does not repeat the opening mutation to undo the Stop

### Requirement: Native Forwarded Browser Endpoint Scope
Native desktop opening SHALL reuse the validated HTTP(S) opener and confirmed localhost mapping contract. A reproduced mismatch between the service's forwarding endpoint and the desktop browser endpoint SHALL be corrected or the affected opening path SHALL be unavailable with an explanation. Backend forwarding success alone SHALL NOT be reported as observed browser reachability, and the client SHALL NOT fall back to the original remote loopback URL.

#### Scenario: Native Windows with a mismatched WSL endpoint
- **WHEN** a Windows/WSL endpoint probe demonstrates that the forwarded localhost URL reaches a competing Windows listener rather than the owned remote fixture
- **THEN** the affected opening path is corrected or explicitly unavailable, without terminating the competing listener or claiming successful browser reachability
- **AND** the authoritative mapping remains visible and an explicit alternate-port action retains the service's conflict semantics

### Requirement: Host Screen Directories
The local server SHALL persist the last observed screen directory per host separately from the remembered open-screen list, as `{version:1,hosts:[{target,lastSeen,screens:[{id,name?,panes}]}]}` with `lastSeen` in Unix seconds. An observation SHALL replace only that host's directory; a successful empty list SHALL replace a previous nonempty one. Clients report observations through `hub.catalog.observe` and read the directory with `remote.directory.get` (see Merged Host Directory); no operation reads or writes the stored directory as such. Neither SHALL connect or send commands to a remote host.

Hidden hosts SHALL be excluded from directory reads. An observation for a hidden host SHALL be refused without storing it.

The file `remote-catalog.json` SHALL be written atomically with mode 0600 in the private configuration directory. It SHALL keep at most 20 host entries, each with at most 200 screens. Targets SHALL be valid and canonical, screen ids unique per host with 1–256 characters, names at most 200 characters, and pane counts nonnegative integers. Invalid observations and unknown fields SHALL be rejected without modifying the saved directory. Missing or corrupt files SHALL read as empty. Observations are accepted only from a local main connection (see `client-connections`, Enumerated Native Requests).

After successful host readiness the hub SHALL store the handshake screen directory through the same validation and hidden-host rules. A local client MAY report later directory observations using `hub.catalog.observe` with `{target,screens}`; admitted observations SHALL be processed in connection order and SHALL never connect a host. Persistence and invalidation SHALL be handled by the hub.

An observation lists the host's screens as they are now. A hub announcing `hub-host-state-v1` SHALL accept a screen without `panes`: it SHALL keep the pane count it has stored for that screen, and SHALL leave a screen it has stored no count for out of the directory until an observation gives one. A client that knows pane counts SHALL send them.

While a host is connected and its live catalog of the current connection is complete, the native workspace SHALL report that catalog, without pane counts, whenever it differs from the last report for the connection: new screens, renames and screens that left the host, such as a screen terminated from the window once the host confirmed it, or one that closed with its last pane. A later connection to the host SHALL therefore not list such a screen while it is being established. A terminate the host has not confirmed or has refused, and a detached screen, SHALL leave the stored directory unchanged. Without `hub-host-state-v1` the native workspace SHALL report nothing.

#### Scenario: Host directories survive a local restart
- **WHEN** directories for `vm1` and `vm2` are observed and `vm1` is observed again with other screens
- **THEN** `remote.directory.get` after server reconstruction returns the updated `vm1` directory and the unchanged `vm2` directory

#### Scenario: Empty directory
- **WHEN** the host reports no screens after previously reporting two
- **THEN** the next saved directory for that host is empty

#### Scenario: Invalid or unauthorized update
- **WHEN** an observation arrives over the control socket or a connection that is not a local main connection, or contains duplicate screen ids
- **THEN** the observation is rejected and no saved directory or remote host is changed

#### Scenario: Late observation after removal
- **WHEN** an already attached host publishes its screen list after that host was forgotten
- **THEN** it remains hidden and no cached directory is recreated

#### Scenario: Catalog without a window writer
- **WHEN** host readiness lists screens and the window sends no observation
- **THEN** the local cache stores those screens, including a successful empty directory

#### Scenario: Ordered observations
- **WHEN** one local connection reports a screen rename and then removal
- **THEN** the final cache reflects the removal and late hidden-host observations cannot recreate a forgotten directory

#### Scenario: A screen that left a connected host
- **WHEN** the native window terminates a screen on `vm1`, the host confirms it, and `vm1` later reconnects
- **THEN** the host's last observed screens do not include it while the connection is being established
- **AND** an unconfirmed or refused terminate and a detach leave the screen listed

#### Scenario: Observation without pane counts
- **WHEN** the hub has stored `s1` with three panes for `vm1` and an observation lists `s1` renamed and a new `s2`, both without `panes`
- **THEN** the stored directory lists `s1` under its new name with three panes and does not list `s2` until an observation gives its pane count

### Requirement: Shared Host Port Catalog
Servers SHALL advertise `port-catalog-v1` and durably store port numbers and names in `port-catalog.json`. All clients SHALL receive the full `ports.catalog` after welcome and after each successful `ports.save` or `ports.remove`. Mutations SHALL be acknowledged by `ports.result` after persistence. Names SHALL be at most 200 characters without control characters, ports 1–65535, and catalogs at most 256 unique ports. Invalid writes SHALL leave the prior catalog intact. Shared metadata SHALL never authorize forwarding.

#### Scenario: A second computer connects
- **WHEN** a client saves a named port on the host and another client connects
- **THEN** both see that port and name, including without a detected listener
- **AND** the second client does not inherit the first client's local forwarding preferences

#### Scenario: Shared rename and removal
- **WHEN** a client renames or removes a catalog entry
- **THEN** all clients receive the new catalog and a restart preserves it
- **AND** active tunnels and local restoration preferences remain unchanged

#### Scenario: Failed storage
- **WHEN** a catalog write fails
- **THEN** the request reports failure and no changed catalog is published

#### Scenario: Older host
- **WHEN** a host lacks `port-catalog-v1`
- **THEN** shared mutations are refused with an update message and local forwarding remains available

### Requirement: Host Metadata API
`PUT /api/remote/host-preferences` SHALL accept `{target,alias?:string|null,hidden?:false}`, require at least one field besides target, preserve omitted fields and return the stored row. `DELETE /api/remote/hosts` SHALL accept `{target}`, forget that host as described in `remote-hosts`, and return 204. Windows read the known hosts with their aliases and hidden state through `remote.directory.get` (see Merged Host Directory). These operations are available only as the equivalent native operations of a local main connection (see `client-connections`, Enumerated Native Requests); no listener serves these paths, and the control socket answers 404 for them. Reading or changing host metadata SHALL NOT connect to a host.

#### Scenario: Invalid preference update
- **WHEN** an update contains an invalid target, overlong alias, controls or unknown fields
- **THEN** it is rejected without modifying saved metadata

#### Scenario: Unauthorized metadata change
- **WHEN** a preference or removal request is made over the control socket, a grant socket or a connection that is not a local main connection
- **THEN** it is rejected without changing host metadata or contacting a host

#### Scenario: Removed host reads
- **WHEN** a native main client requests `host.list`, `hostPreferences.get` or `hostOrder.get`
- **THEN** the request is refused as an unsupported operation and the connection stays open

### Requirement: One Host Connection For All Windows
An app with several windows (see `desktop-windows`) SHALL hold its one hub connection per host for all of them, and each window SHALL show the group of every host of which it holds a screen, with that host's connection state. What Remote Screens In The Window says about a window's screen list and reference order SHALL apply to each window for the screens it holds.

#### Scenario: Host in two windows
- **WHEN** one window holds `api` and another holds `infra`, both screens of `vm1`
- **THEN** the app has one hub connection to `vm1`, and each window shows `vm1`'s group with its own screen

### Requirement: Host Actions And Remembered Screens Across Windows
Connecting, retrying, updating and closing a host SHALL act on the host for the whole app from whichever window they are started: closing a host SHALL take its screens out of every window and keep them remembered as `closed`. The list of remembered remote screens SHALL describe all windows together: a host SHALL be forgotten when its last screen leaves the app's windows, not one of them, and a screen that moves between windows SHALL cause no write.

#### Scenario: Host closed from one window
- **WHEN** the user closes host `vm1` in a window while another window holds a screen of `vm1` too
- **THEN** `vm1`'s screens leave both windows, keep running on the host and stay remembered as `closed`

#### Scenario: Detach in one window
- **WHEN** one window detaches `api` while another still holds `infra` of the same host
- **THEN** `vm1` stays connected and remembered with `infra`

#### Scenario: Remote screen moved
- **WHEN** a screen of `vm1` moves from one window to another
- **THEN** the list of remembered remote screens is not written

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
