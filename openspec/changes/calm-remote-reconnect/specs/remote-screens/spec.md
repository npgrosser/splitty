## MODIFIED Requirements

### Requirement: Remote Screen Hub Endpoint
An authorized native main client SHALL be able to open a host stream for a `target` through its assigned local service; no `/ws/remote` endpoint SHALL exist. For each host stream the hub SHALL:
1. validate the target (see `access-control`, Remote Access Through SSH Tunnel);
2. make sure the host has a server and a running daemon: install it where needed (see `remote-hosts`), run the format-2 handshake with `--ensure-daemon` and no port hint over the system `ssh`, whose questions reach the user only through the local service (see `remote-hosts`, SSH Questions Of The Local Service), and request no TCP forwarding. A daemon of another version SHALL be used only when its transport and mux protocols are supported; it is replaced only as Host Update allows, and otherwise reported `incompatible` with update guidance and no HTTP fallback;
3. start `splitty remote-bridge --transport native-v1` on the host over SSH, using the installed server's absolute path when it installed one or found one installed;
4. send `remote.ready`;
5. relay every application message between the client stream and the host daemon unchanged, text as text and binary as binary, in order.

Preparation progress SHALL travel once per stream. The steps are `install`, `daemon`, `update`, `started` and `bridge`, in this order. On a native host stream the hub SHALL report them only as transport progress reports during preparation, before the stream is accepted; such reports MAY also carry a phase that is not a step, such as `connecting`. The hub SHALL send no `remote.progress` text.

Before the relay the hub SHALL send only these application text messages, after the host stream's acceptance:
- exactly one `{"type": "remote.ready", "target", "daemon": {"version", "protocol", "keepsSessions", "started"}, "screens": [{"id", "name", "panes"}]}`, where `keepsSessions` is the handshake's (see `remote-hosts`, Remote Handshake);
- or `{"type": "remote.error", "code", "message", "hint"?}`, after which it SHALL close the stream. `code` is one of `invalid_target`, `host_key`, `auth`, `unreachable`, `unsupported_host`, `install`, `daemon`, `incompatible`, `migration_unavailable`, `bridge` and `internal`.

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
