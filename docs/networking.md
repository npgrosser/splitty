# Connections, listeners and session lifetime

The app owns its local terminal backend. Remote terminals belong to a
daemon on the SSH host.
These choices determine both the transport and what happens when a client closes.

The diagrams below show runtime connections. The [LikeC4 model](../architecture/README.md)
maps the code that implements them: its containers are crates and its component
arrows are dependencies, not necessarily process or network boundaries.

## At a glance

```mermaid
flowchart LR
  subgraph computer["Your computer"]
    app["Desktop app<br/>native UI and client core"]
    local["App-owned local backend<br/>local PTYs and shells"]
    app -->|"owned pipes / private socket"| local
  end
  subgraph host["SSH host"]
    remote["SSH exec bridge<br/>private socket / daemon<br/>keepers / PTYs"]
  end
  local ==>|"SSH via the existing sshd"| remote
```

The thick edge crosses machines; the thin edge stays local. For remote screens,
the local backend's hub owns the SSH connection. The detailed host-side hops appear in
the sequence diagram below. The SSH service is the host's existing `sshd`; Splitty
starts no terminal-service TCP listener on that host. SSH configuration may route through
a jump host or `ProxyCommand`; the destination and authentication are those of
the selected system SSH client.

| Use | UI / client to backend | TCP listener for Splitty UI | Session lifetime |
| --- | --- | --- | --- |
| Desktop, local | Owned pipes to a relay, then a private socket | None | End when the app quits |
| Separate local daemon | Private Unix client socket, for example with `splitty attach` | None | Keeper-backed sessions outlive clients and ordinary daemon restarts |
| Desktop, Screens of a separate local daemon | The local backend's hub: native stream over the pipes of a child process, then the daemon's private client socket | None | Like those of an SSH host |
| Desktop, app that is [open on another computer](open-screens.md) | Like an SSH host, but to the private socket of that app's backend | None; uses the existing SSH service | End when the app quits there |
| Desktop, SSH host | The local backend's hub: native stream over SSH exec stdin/stdout, then the host's private client socket | None; uses the existing SSH service | Host sessions survive client exit and connection loss |

Closing a pane deliberately can end its session. Closing a remote view or losing
its connection only detaches it. Keeper persistence does not survive a host
shutdown, and `daemon stop --end-sessions` deliberately ends kept sessions.

## The local desktop backend

The app starts a private desktop backend of its own, which ends with it. While it
is open, a client that has logged in to the same account over SSH [reaches its
Screens](open-screens.md) through the backend's private socket, unless the
access is turned off. A separate local daemon
remains independent. The app lists its Screens and opens them on request. See
[Back at the computer](remote.md#back-at-the-computer).

| Platform | Local backend location | Connection |
| --- | --- | --- |
| Linux, macOS | Private helper launched by the sibling CLI | Owned relay pipes and a private Unix socket |
| Windows | Private helper in the selected WSL 2 distribution | Owned `wsl.exe` pipes and a private Unix socket in WSL |

The app assigns each window its backend. Remote screens reach their hosts only through the local backend's hub,
so on Windows they use WSL's `ssh`. The UI is part of the app's executable; a
remote host supplies terminal data and service responses, never UI code.

## Separate daemons

```mermaid
flowchart LR
  cli["splitty attach"] -->|"Private native client socket"| daemon["Separate local daemon"]
  daemon -->|"Private keeper sockets"| keepers["Keepers / PTYs"]
```

`splitty daemon start` opens private Unix endpoints. The owner control socket
uses HTTP framing; the native client socket carries terminal sessions. Neither
opens a terminal-service TCP listener. The app owns a separate embedded service.

The native client socket is distinct from the narrower owner-control, restricted
agent and keeper sockets. They are local surfaces with different operation sets,
not interchangeable UI transports. Their permissions do not isolate hostile
processes already running as the same OS user.

## An SSH connection, from setup to disconnect

```mermaid
sequenceDiagram
  participant Client as Local backend hub
  participant SSH as System SSH
  participant Host as Host commands
  participant Daemon as Daemon
  participant Keeper as Keeper + PTY
  Client->>SSH: Probe, then install payload<br/>if needed
  SSH->>Host: SSH exec, archive on stdin
  Host-->>Client: Checksum-verified installation result
  Client->>SSH: remote-handshake --json<br/>--ensure-daemon
  SSH->>Host: Discover or start<br/>the private daemon
  Host-->>Client: Version, capabilities and daemon instance
  Client->>SSH: remote-bridge<br/>--transport native-v1
  SSH->>Host: Bidirectional exec stdin/stdout
  Host->>Daemon: Private client socket<br/>and identity checks
  Daemon-->>Client: Native service negotiation and welcome
  Client->>Daemon: Attach or create a session<br/>through the established SSH stream
  Daemon->>Keeper: Attach existing session<br/>or create a keeper
  Keeper-->>Client: Terminal output through daemon, bridge and SSH
  Note over Client,Keeper: Client closes or SSH disconnects
  Host->>Daemon: Detach the closing connection
  Note over Daemon,Keeper: Daemon and keeper-backed<br/>sessions continue
```

The diagram groups the system SSH calls: probe, installation, discovery and the
long-lived bridge are separate exec operations, not application messages on an
already admitted terminal stream.
Both sides verify the native transport and expected service instance before
application input is accepted. An incompatible legacy daemon may require an
explicit, verified update confirmation; retries do not replay an ambiguous
migration or an already admitted mutation.

Preparing a host terminal connection has a fixed ten-minute ceiling. Uploading the archive is
limited to eight minutes and fails after sixty seconds without a successful
write to the owned SSH stdin pipe. After stdin finishes, the command has up to
two minutes to complete. Progress messages do not extend these limits. Each
framing/service handshake still has its separate five-second deadline.
Cancellation closes and reaps owned helpers while retaining their capacity
until exit is observed; it does not stop the remote daemon or its keepers.

## Authentication at each boundary

| Boundary | What authorizes it |
| --- | --- |
| App window to local backend | Owned child pipes and a private desktop socket |
| Client to host's SSH service | System OpenSSH host-key verification and the selected user's keys/agent/configuration |
| Host bridge to daemon | Private directory/socket permissions, OS peer UID and verified daemon instance |
| Daemon to keeper | Private keeper endpoint and its ownership/protocol checks |

SSH authenticates the remote OS login. It does not make every path under that
account's home safe to use as a native endpoint. Splitty additionally verifies
the private directories and peers. Owned group-writable ancestors such as
`~/.local` with `0775` are supported for native endpoints without changing the
parents' modes; the final endpoint directory remains `0700`, its socket `0600`.

## The speech service

[Dictation](voice.md) and the [assistant](assistant.md) use a service on the internet. The app
itself opens WebSockets over TLS to `api.openai.com`, never the local backend
or a host. The key comes from the credential store of the computer and goes
nowhere else.

Whoever signs in with ChatGPT does that in their own browser. Until the browser
is back, and for ten minutes at most, the app listens on a free port of
`127.0.0.1` for the answer. It then asks `auth.openai.com` over HTTPS for a token,
and for a new one about every hour while the assistant is in use. Signing out ends
it there.

- A dictation and the check of a new key have one connection each, which ends
  with them.
- The assistant has one to its model from the moment it is opened until five
  minutes after it was closed, so that the user can go on where they were. While
  it listens, a second one writes down what is said. That one gets sound only
  while somebody speaks. With a ChatGPT plan there is one more for the checks.

## The check for a newer release

The desktop app of a release asks GitHub for the last release after it starts and
then once a day, or hourly while that fails. It is one GET over HTTPS to
`api.github.com/repos/npgrosser/splitty/releases/latest`, from the app itself and
never from the local backend or a host. It names the program `Splitty` and
nothing else: no version, no system, no identifier. A prerelease asks for the
last five releases instead (`releases?per_page=5`), so GitHub can tell that one
runs. GitHub sees the address it
comes from, as with any request.

The app compares the versions itself, shows a notice for a newer one and
downloads nothing. **Check for updates** in **Settings → About** turns it off.
Builds of your own make no such request.

## Deliberate development-port forwarding

Forwarding an application port is a separate, opt-in feature. A forward makes a
host service reachable on a local loopback TCP port. A reverse share makes a
local service reachable through the host's loopback relay. These use their own
owned SSH forwarding workers; normal terminal traffic uses exec pipes instead.
See [forwarding and sharing](remote.md#ports) for the user flows.

Reverse shares coordinate through one durable per-user exposure registry
across configuration directories. Live internal-listener claims written by older
processes of the same user remain reserved against sharing. A reservation exists before the forwarding
worker starts and remains until local worker termination is proved. An unknown
process state or damaged registry blocks admission; it is not treated as empty.

This registry deliberately has stricter path requirements than a native client
socket. Non-sticky group/world-writable ancestors are refused, so an existing
`0775` account-home `.local` or `.local/state` blocks reverse
sharing on native Linux. Pinning one process's directory descriptor cannot
prove that another process sees the same registry after an ancestor is renamed.
Splitty neither changes those parent permissions nor admits an
unregistered share. The app's and daemon connections do not
need this registry. See the [registry requirements](remote.md#forwarding-registry-requirements)
for paths and platform restrictions.

## Where the code lives

Run `pnpm --dir architecture dev` from the repository root and select a view:

| LikeC4 view | What to inspect |
| --- | --- |
| `connections` — Connection components | Native and SSH boundaries across the existing modules |
| `gpui` — splitty-gpui components | The app's windows, workspace view, terminal engine and startup |
| `client_core` — splitty-client-core components | The app's UI-free sources, connections and app-owned backends |
| `remote` — splitty-remote components | SSH invocation, payload installation, bridge, owner and supervision |
| `server` — splitty-server components | Native endpoint, control router, shared operations and client sessions |
| `transport` — splitty-transport components | Framing, negotiation, cancellation and bounded delivery |

The view definitions are in [architecture/views.c4](../architecture/views.c4).
The detailed runtime and ownership rules are in [architecture.md](architecture.md),
the threat boundary in [SECURITY.md](../SECURITY.md), and the public contracts in
[client-connections](../openspec/specs/client-connections/spec.md) and
[access-control](../openspec/specs/access-control/spec.md).
