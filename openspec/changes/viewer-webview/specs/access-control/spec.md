## ADDED Requirements

### Requirement: Pages Get Nothing Of Splitty
A client SHALL load a page of a page pane from its own address, in processes apart from the client's, and SHALL give it no more than a page in the system browser has:

- No route of Splitty SHALL serve or proxy a page. The client SHALL offer the page no objects, messages or scripts of its own and SHALL act on nothing that the page says except its address, its title and its requests to open a window.
- A page SHALL share neither processes nor stores with running documents (see Running Documents Are Isolated), and their rules SHALL stay as they are.
- Cookies, logins and other stored data of the pages of one host SHALL NOT be readable for the pages of another host or of the client's computer.
- A page SHALL navigate to `http` and `https` addresses only. It SHALL open no window in the client; an address for which it asks for one at the user's click SHALL be opened in the system browser. It SHALL start no program and no download.
- A page SHALL get no camera, microphone, location, notification or screen content, and SHALL NOT read the clipboard. It SHALL read only files that the user picks for it in the system's dialog.
- It SHALL NOT take the keyboard from where the user has put it, and while it has the keyboard the client's own shortcuts SHALL keep working.

#### Scenario: A page that looks for Splitty
- **WHEN** the scripts of a page look for objects and message channels of the app and request the addresses of Splitty's service
- **THEN** they find none, and the service answers no request of theirs

#### Scenario: Logins of two hosts
- **WHEN** the page of `vm1` has stored a login in a cookie of `localhost` and a pane shows a page of `vm2`
- **THEN** the page of `vm2` gets no such cookie

#### Scenario: A page asks for more
- **WHEN** a page asks for the camera, starts a download and opens a window without a click
- **THEN** all three are refused, and nothing appears outside its pane

## MODIFIED Requirements

### Requirement: Hub Port Forwards
A forward opened by the hub MUST default to an explicit `127.0.0.1` binding, regardless of SSH configuration. Only an explicit local `bind` preference or action MAY select a numeric LAN/VPN address or wildcard binding. Shared host catalog metadata MUST NOT select a local binding or start a forward. Changing the binding of an active forward MUST require stopping it first. Browser addresses MUST derive from the confirmed binding. The default IPv4 loopback and IPv4 wildcard bindings MUST use `localhost`. Its `ssh` MUST run non-interactively, with no agent forwarding, no remote forwards and no terminal, to a target that passed the target validation of Remote Access Through SSH Tunnel, and remote and explicit local ports MUST be integers from 1 to 65535.

A forward MUST NOT be opened without the user's forward action, remote loopback-link click or opening of a page in a pane, unless the user turned on `remote.autoForwardPorts`, or previously opted to remember an enabled mapping and now connects that host successfully. The user's opening of a page SHALL count for further pages at the same port of that host as `page-panes` says (Pages That Programs Open), and no longer once its forward has been stopped. Saving preferences, starting the local server, connecting a client, reading state and observing ports MUST NOT by themselves authorize saved restoration. A disabled saved rule MUST override automatic forwarding. `/api/remote/forwards` and `/api/remote/forward-preferences` MUST NOT be served on the control socket.

A selected local port MUST be reserved on its selected binding, including explicit and saved ports and automatically chosen candidates. Default IPv4 loopback and IPv4 wildcard bindings MUST additionally be checked on `::1` to ensure localhost browser access cannot reach an unrelated listener. A busy address or an unexplained failure to establish availability MUST NOT be treated as free; an unavailable IPv6 stack alone MUST NOT disable IPv4 forwarding. Rebuilds MUST retain the selected port. Forward URLs MUST contain no Splitty credential. Labels MUST NOT affect SSH arguments, destinations or URLs.

#### Scenario: GatewayPorts in the SSH configuration
- **WHEN** the user's SSH configuration sets `GatewayPorts yes` and the hub forwards port 3000 of a host
- **THEN** the forward listens on `127.0.0.1` only

#### Scenario: Explicit local network access
- **WHEN** a user selects a numeric LAN/VPN address or wildcard binding locally
- **THEN** the listener uses that address, replies expose the confirmed address and local port, and a rebuild retains both
- **AND** another client receiving the shared port name does not inherit network exposure

#### Scenario: Forwards in the SSH configuration
- **WHEN** the user's SSH configuration sets `RemoteForward` for `vm1` and the UI requests a forward of a port of `vm1`
- **THEN** the request is refused with a message naming the configured forward, and no `ssh` connects to `vm1` for it

#### Scenario: Control socket
- **WHEN** a process requests `/api/remote/forwards` or `/api/remote/forward-preferences` over the control socket
- **THEN** the request is not served

#### Scenario: Remembered authorization is limited
- **WHEN** the local server starts, a client connects, or a client reads or edits saved preferences without connecting a host or requesting a forward
- **THEN** no saved forward is opened, and connecting one host later authorizes only that host's enabled rules

#### Scenario: Strict loopback availability
- **WHEN** a selected port is occupied on IPv6 alone or its availability check fails for a reason other than an unavailable address family
- **THEN** it is not used as an available local port
- **AND** a genuinely unavailable IPv6 stack permits a port verified free on IPv4, and a saved-port rebuild never silently changes ports

#### Scenario: Development URL carries no Splitty credential
- **WHEN** the client opens or rewrites a saved forward's URL in the browser
- **THEN** the hostname is localhost, no Splitty credential is added, and the development service receives no cookie the browser holds for 127.0.0.1
- **AND** SSH carries the service's TCP bytes without injecting HTTP authentication or changing TLS or WebSocket traffic

#### Scenario: A page asks for another port
- **WHEN** a page of `vm1` that the user has opened at port 5173 goes to port 9000 of `vm1` by itself
- **THEN** no forward of port 9000 is opened until the user asks for that page
