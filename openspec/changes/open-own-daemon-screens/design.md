## Context

A host is an `SshTarget`. Everything that the hub does there goes through `Executor::run` with a `CommandLine`, and through the bridge, whose process it starts with the same `Ssh`: the probe, the handshake, the bridge itself, an update. The window keeps several sources of Screens beside its own service, each with a target. So the daemon of the own machine can be one more source, if a target can say that no SSH is needed.

## Goals / Non-Goals

Goals: the Screens of the own daemon without SSH, on Linux, on macOS and in the WSL distribution of the Windows app; no second path through the window's code.

Non-goals: the app does not move its own Screens into the daemon (that is `screen-handoff`), does not start a daemon for this, and does not recognize that an SSH target is the own machine.

## Decisions

- **OWN-1 (provisional, tbd): a reserved target, `@this-computer`.** An SSH target has no empty user, so no name or alias can collide with it, and older versions refuse it. `Ssh::run` and the bridge start `sh -c` with the same line for it. The alternative, a second kind of source through all layers, would repeat the life of a host: loss, retry, restore, update.
- **OWN-2 (provisional, tbd): offered, and opened by a click.** After days of work from elsewhere the daemon can hold many Screens, and the app would start with all of them. Once opened, they come back like those of a host.
- **OWN-3 (provisional, tbd): no forwards for this target.** The address of a link or a port is opened as it stands, and the hub refuses a forward or a share for it. A forward could take the port before the program that is to listen there.
- **OWN-4 (provisional, tbd): only a daemon that runs is used.** Nothing is installed or started for the offer. It is read from the daemon's own record and its list of Screens.
- **OWN-6 (provisional, tbd): the daemon that SSH clients use.** On macOS it has a configuration directory of its own, so a daemon that was started there with `splitty daemon start` is another one and is not offered.
- **OWN-5 (provisional, tbd): SSH to `localhost` is not redirected.** The name says nothing about the machine behind it.

## Risks / Trade-offs

- A client of an older version can be connected to a newer service: a desktop that was left with kept Screens. It refuses a list of hosts with a target that it does not know, as a whole. So the own daemon has a field of its own in the answers (`ownDaemon`, `ownScreens`, `ownWasLost`), and is not in the stored order, among the recent hosts or in the catalog.
- The daemon names its Screens freely. The service cuts them to the limits of the directory, and the client leaves out an own daemon that is not valid instead of refusing the hosts with it.
- An update of the own daemon, which the user confirms, installs the server as on a host. The daemon then runs from where a client that comes over SSH looks for it, and not from the program of the app.
- A typed target is one for SSH. The reserved one is refused there, so a host named `this-computer` cannot be mistaken for it.
- A Screen that this app has handed to the daemon stays in the app's helper. The daemon only leads clients there and does not list it among its own Screens, so it is not offered a second time.
- "Reconnect at start" stores the reserved target in the settings. Only hosts in the directory are connected at start, so nothing fails while no daemon runs, and an older version passes over the entry.
- The environment of the app is not that of a login over SSH. A command for the own machine must not inherit what names another service, such as `SPLITTY_SOCK`, and has to find the same configuration directory as the daemon.
- The limit on SSH workers counts these commands too.
