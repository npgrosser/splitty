## ADDED Requirements

### Requirement: Hosts Of A Lost Application
The service of a desktop SHALL know which hosts its application has open: a host is open from a `remoteScreens.updateHost` with screens that are not `closed` until one that closes or forgets it. When the application is lost (see `screen-handoff`, Desktop without its application), the service SHALL name these hosts to the one that takes the desktop over, as `lostHosts`, a list of targets, in its answers to `remoteScreens.get` and `remoteScreens.updateHost`. It SHALL name them to every further application as long as each is lost, too, and SHALL leave out a host that one of them has closed or forgotten. After a quit, or once the desktop has waited in vain, it SHALL name none. The field SHALL be absent when there is nothing to name, and SHALL NOT be stored in `remote-screens.json`. Any other service SHALL NOT send it.

At its start a client SHALL connect, once, each host that `lostHosts` or its own start (see `server-modes`, Starting The Desktop App Again) names and whose remembered screens are not `closed`, and SHALL open those of them that the host still has, as for a host in `remote.reconnectHosts`. A name without such screens SHALL have no effect. Hosts beyond the number of opens that may be pending (see `client-connections`, Resource Admission) SHALL follow as soon as others have settled. The client SHALL report a host that it could not connect, also one that its directory no longer has, and SHALL keep its screens in the list.

#### Scenario: After a crash
- **WHEN** an application with screens of `vm1` open crashes, the list still holds screens of `vm2` from an earlier run, and another application takes the desktop over
- **THEN** it connects `vm1` and opens its screens again, and `vm2` stays unconnected

#### Scenario: After a quit
- **WHEN** an application with screens of `vm1` open quits while a local Screen is kept, and another one takes the desktop over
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

## MODIFIED Requirements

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
