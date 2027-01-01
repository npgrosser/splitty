## Context

The private backend of an app and a daemon are the same service with the same client protocol. They differ in who may connect. A daemon serves every client of its account at a private socket. The backend of an app serves one connection, that of its application, and its control socket. Its helper also has a private socket in `run/d/<instance>/`, where an application that comes back claims a desktop after a crash, and where retention lives.

A client reaches a host in three steps over SSH: a probe that finds or installs a server, the handshake, which starts a daemon where none runs, and the bridge, which relays one client connection to the daemon's socket. The window keeps one source of Screens for each host, named by its SSH target.

## Goals / Non-Goals

Goals: the Screens of an open desktop on another device with everything that a host's Screens can do there; no preparation on the computer; no second path through the window's code; an end to retention, and with it to launches that resume an earlier backend.

Non-goals: one list for daemon and desktop, moving a Screen between services, a Screen that outlasts its app, and access without SSH.

## Decisions

- **RDS-1: the bridge connects to the desktop itself.** The daemon could pass the Screens on, and earlier clients would see them. It would have to relay every operation and terminal of Screens that it does not own, and its version would limit them. Here each service answers for its own Screens, in its own version.
- **RDS-2: one entrance.** The private socket of the helper also answers `describe` with the version, the protocol and the Screens of the desktop, and turns a connection into that of a client with `enter`. There is no second socket and no file that says a desktop runs: whoever answers is open. A helper of an earlier version refuses both requests, so its desktop is not offered.
- **RDS-3: a target of its own.** The client names an open desktop `<host>/<instance>`. No SSH target has a slash, so an earlier version refuses it and no typed target collides with it. In the window it is one more source beside that of its host, with the life that a host's source has: progress, loss, retry, closing. The instance says which one is meant. An application that starts again is another one, with other Screens.
- **RDS-4: the bridge tells what is open.** While a client is connected to a host, the process that relays it asks the desktops there every three seconds and sends `host.desktops` when something has changed. That costs no login, works beside a daemon of an earlier version, and follows an app that is started or closed later. The handshake carries the same list, so that a desktop can be entered without a connection to the daemon.
- **RDS-5: a device has the rights that a client has at a host, less the settings.** It sees and changes Screens, terminals, files of viewers and jobs. Hosts, forwards, SSH questions and skills of the app stay with the application, as for every connection that is not its own. At a host a client may change the settings of the daemon. Here they are those of a person who sits at the computer, so a device can read them and not change them.
- **RDS-6: what the app shows comes as an event.** The service sends its application the devices that are connected and the sessions that each has attached, and the last one that left. The window finds the Screens of these sessions itself, so a moved pane needs no new event.
- **RDS-7: who waits for whom.** A desktop that has lost its application waits two minutes, as today. While a device is connected it waits longer, and the two minutes begin when the last one leaves. Someone who works there from afar would otherwise lose the Screens to a crash that they cannot see. After a quit nothing waits.
- **RDS-8: a desktop of an earlier version keeps its promise.** An ordinary launch still asks for one that was left with kept Screens, and resumes it. This version keeps none, so the case dies out. The Screens end when they are closed there.

## Provisional decisions

2027-01-01, each open to feedback.

- **RDS-9 (provisional, tbd): the setting is called `remote.reachOpenScreens` and is on.** It is read by the service of the app and takes effect at once, in another app of the account within three seconds. Off stands in one place only, a file of its own beside the settings (`reach-open-screens.off`), and `config.toml` does not name it. An earlier version writes `config.toml` without what it does not know, already when it starts, and two apps can write it at the same time; either would have let devices in again. Whoever writes `reach_open_screens = false` into `config.toml` by hand turns it off with the next start.
- **RDS-10 (provisional, tbd): a device is named by its host name.** The client passes it to the bridge, a phone its model. Without one the address counts that the SSH server has seen. Both are text of somebody else, shown as plain text and cut to 64 characters. The name appears in the process list of the host. The alternative is the address alone, which nobody recognizes.
- **RDS-11 (provisional, tbd): no new Screen in an open desktop from afar.** The offer of a new Screen belongs to the host and leads to its daemon, so that what is begun from afar outlasts the app. Panes and tabs in an open Screen belong to that Screen.
- **RDS-12 (provisional, tbd): each open desktop is an entry of its own.** Two are rare, and a list that mixes them could not say which one ends.
- **RDS-13 (provisional, tbd): nothing is remembered.** After a restart of the app on the other device, the Screens of an open desktop are offered and not opened. The list of remembered Screens is shared with earlier versions, which refuse it as a whole when it holds a target that they do not know.
- **RDS-14 (provisional, tbd): quitting asks while a device uses a Screen**, and names it. Closing a window that is not the last does not ask, since nothing ends.
- **RDS-15 (provisional, tbd): the app offers no Screen in the background by itself.** Whoever wants work to outlast the app starts it in the daemon, with `splitty daemon start` or from the group of the daemon once it runs. The alternative is an entry for a new background Screen that starts the daemon.
- **RDS-16 (provisional, tbd): `splitty attach` shows the panes of the daemon and of the open desktops in one list**, each desktop under its own heading. A prefix counts across all of them.
- **RDS-17 (provisional, tbd): a host with a daemon of an earlier version names its open desktop after that daemon has been updated.** The client uses the server that the daemon runs from, and that one does not know desktops. Installing the client's own server beside it only to ask would cost an upload for each such host, also where no app is open.
- **RDS-18 (provisional, tbd): the voice assistant leaves open desktops out.** It names and opens the Screens of the daemon of a host. A Screen of an open desktop that is in the window counts as one on that host.

## Risks / Trade-offs

- **More can read.** The reason and the line are in the proposal under Security. The entrance keeps the checks of a daemon's endpoint: private directory, owner of the peer, instance. The list of operations is the one for hosts, without changes of settings, and is checked by the service itself and not only by the bridge.
- **Two connections to one computer.** An open desktop takes an SSH connection of its own beside the one to the daemon. Both use the answers that the user has given to SSH questions for that host.
- **A name of somebody else.** It is shown as plain text without control and direction characters, and it decides nothing.
- **macOS.** The server that a client installs has a configuration directory of its own there, apart from that of the app. For this question alone it also looks at the run directory of the app, without reading its settings or its other sockets.
- **Windows.** SSH has to reach the WSL distribution of the app, as for its daemon.
- **Forwards.** A port belongs to the computer and not to a service. Links and ports of an open desktop use the forwards of its host, so that one port is forwarded once.
- **An app of an earlier version that is started while a desktop of this version waits after a crash** takes it over as before. Its menu offers retention, which this desktop no longer knows, and it says so.

## Architecture impact

- `architecture/server.c4`: the relationship `native -> splitty.core.mux` for retention goes; the helper gets one for the Screens that it names. `host -> native` covers the entrance. `architecture/client-core.c4` and `architecture/gpui.c4`: descriptions and relationships that name the retention.
- `docs/architecture.md`: the section on the desktop's helper, the table of lifetimes, the host bridge, and a new paragraph on devices.

## Migration

Nothing to migrate. A desktop that an earlier version has left with kept Screens is resumed by an ordinary launch until its Screens are closed (RDS-8). `splitty handoff` and `--resume-desktop` are refused like any unknown command or option. An earlier installation can still be used for them. The internal command that starts the service keeps its name `desktop-handoff`, so that an app and a `splitty` of different versions start each other.
