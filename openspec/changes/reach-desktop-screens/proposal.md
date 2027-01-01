# Proposal

> Draft created on 2027-01-01. Not planned yet. Specs, design and tasks are written when this change is next, which fits best right after 0.8.0. It replaces the retention of [roadmap item 130](../../../roadmap/README.md) ([`screen-handoff`](../../specs/screen-handoff/spec.md)). Related: [`multi-attach`](../multi-attach/proposal.md), [`workspace-restore`](../workspace-restore/proposal.md), [`native-windows-one-backend`](../native-windows-one-backend/proposal.md), [`mobile-client`](../mobile-client/proposal.md).

## Why

Someone leaves a computer with Splitty open and wants to go on with the same Screens from a laptop or a phone. Connecting over SSH does not lead there. It leads to the daemon of that computer, which has Screens of its own and does not know those of the open app.

Today such a Screen has to be marked with **Keep Running After Quit** before one leaves. Even then the app on the other device does not list it. Only the CLI reaches its terminals, one at a time (`splitty handoff attach`).

Retention also ties two questions together: who owns a Screen, and from where it can be reached. It keeps the whole private backend of the app alive. One kept Screen is enough for the next launch to resume that backend, and new Screens then run on its earlier version too. A kept Screen takes no new panes, viewers or managed jobs.

## What Changes

- **A Screen stays with the service that created it.** Screens made in the app belong to the app and end with it, as in an ordinary terminal. Screens made from another device belong to the background daemon, as today, so that they outlast a lost connection. Nothing moves between the two.
- **A device that connects to a computer also sees the Screens of the Splitty that is open there**, next to those of the daemon. It can do with them what it can do with the Screens of a host. Nothing has to be prepared on the computer.
- **This is on by default, and a setting turns it off.** An option that has to be turned on first is missed exactly when it is needed. Turning it off takes effect at once: the Screens are no longer offered, and devices that use them are disconnected.
- **The app shows it.** A Screen that another device uses has a mark, and afterwards the app still says that a device was there.
- **`splitty attach` lists these terminals as well**, for a device without Splitty.
- **Retention goes:** Keep Running After Quit and End on Quit, resuming a desktop because of its kept Screens, `splitty handoff` and the daemon's part as a broker. A launch then starts a backend of the app's own version. One exception stays as it is: within two minutes, a launch takes over the desktop of an application that was lost.

Access comes first and the end of retention second, both in one release. Until then retention is the only way from outside to a Screen of the app.

Out of scope:

- Moving a running Screen to another service.
- Screens of the app that outlast it. An update of the app ends them, as quitting does. `workspace-restore` is the change for bringing them back.
- Access without SSH, for other accounts, or to a computer that sleeps.
- The connections of the open app to other hosts and its forwards. A client that comes over SSH has no access to those of a service today, and that stays.
- The version notice for a daemon of the own machine that has no Screens. That is a fix of its own.

## Security

The way in is SSH to the same account. There is no new network listener, and without an SSH server on the computer no device gets in. Whoever can log in there already has the rights of that user and can type into the terminals of an open app through its control socket. `SECURITY.md` draws the same line: processes of the own user are not isolated from Splitty.

Reading is new. A connected device sees what a terminal shows and has shown, scratchpads and viewer documents. The control socket gives out none of these, only the output of managed jobs and what the user has handed over on viewer panes. The endpoint also admits other programs of the same account, as the daemon's endpoint does today. `access-control` therefore needs a MODIFIED delta that states this reason. The CLI keeps its promise to agents: no command returns a scratchpad or a document.

People who share one account would see each other's Screens. The setting is for them.

## Capabilities

### New Capabilities

- None expected.

### Modified Capabilities

- `remote-hosts`: the handshake names the open desktops of the account and their Screens.
- `remote-screens`: the Screens of an open desktop in the group of their host, and what happens when that desktop ends.
- `server-modes`: the private backend of an app admits further clients of the same account.
- `screen-handoff`: everything about retention is REMOVED. What remains is Desktop Without Its Application, which could move to `server-modes`.
- `access-control`: who reaches the private endpoint of a desktop, and what a device may do there.
- `settings`: the new setting.
- `cli`: `splitty attach`, and the end of `splitty handoff`.

## Impact

The basis exists. The private backend of an app and a daemon are the same service, layout changes reach every client (`mux-protocol`, Change Propagation to Other Clients), and a policy decides the size of a terminal that several clients show (`terminal-sessions`).

- `crates/splitty-remote`, `crates/splitty-server`: the handshake, which names only the daemon's Screens; the bridge, which finds only the daemon's endpoint; the desktop helper, which admits one application and single terminals of kept Screens.
- `crates/splitty-client-core`, `crates/splitty-gpui`: a host with more than one service, the drawer and the compact list for phones, the marks and the setting. The menu entries, notices and launch options of retention go.
- `crates/splitty-mobile` gets it with the shared workspace.
- Compatibility: the handshake only gains fields. A client that does not know them shows the daemon as before, and a computer with an earlier version names no desktop. An app that has not been restarted since an update runs an older backend than the daemon or the bridge beside it, so access is negotiated with each backend.
- Screens that an earlier version has kept: the update ends none of them. For one minor release the app offers to open their desktop or to end them.
- Documentation: `docs/desktop-handoff.md` is replaced. The guide, `docs/remote.md`, `docs/networking.md`, `SECURITY.md` and the architecture model change. The release notes say that the Screens of an open app can be reached over SSH from then on, and how to turn that off.

## Open questions for the design

1. **The route.** The bridge can connect to the private endpoint of the desktop itself. Versions and ownership stay simple, but a client then holds several services under one host, and earlier clients see nothing. Or the daemon passes the Screens on. Then earlier clients work too, but the daemon has to relay operations and terminals of Screens that it does not own, and its version limits them.
2. **Several open desktops** on one computer: one list, or one group for each. `native-windows-one-backend` would leave only one.
3. **A new Screen from the other device** belongs to the daemon. Open is what the group of an open desktop offers for it.
4. **Quitting or updating the app while a device uses a Screen:** whether the app asks and names the device. Also whether a connected device prolongs the two minutes after a crash.
5. **The name of the device** in the mark: who supplies it, since it is untrusted text, and how long the app remembers the visit.
6. **Agent chats** of these Screens on the other device. The bridge serves chats only for shells that the daemon names.
7. **Work that is to outlast the app** once retention is gone: whether the app offers a new Screen in the daemon of the own machine, also while that has none.
8. **Settings.** A client that comes over SSH can read and change the settings of the service it is connected to. Open is whether that also holds for the backend of an app, and for the setting of this change.

## Carried-over design notes

- 2026-11-01, `native-client-transports` NCT-10: local sessions of the app end with it. Retention was the exception. This change returns to the rule and adds access while the app runs.
- 2026-12-19, `desktop-screen-handoff`: its proposal described reaching a running desktop without an earlier handoff as a separate option, off by default, and deferred it. This change takes it up and turns the default around, for the reasons under What Changes and Security.
- 2026-12-19, `desktop-screen-handoff`: on macOS the server that is installed over SSH has another configuration directory than the desktop app. Discovery has to find the run directory of the app from there, without mixing settings or sockets. On Windows, SSH has to reach the WSL distribution of the app.
- 2026-12-21, `unified-desktop-start` DSH-2: each launch resumes one available desktop with all its kept Screens. That brings an earlier backend to new Screens, and it ends with retention.
- 2026-12-28, `open-own-daemon-screens` OWN-1: the daemon of the own machine is a host with a target of its own. On the computer itself, its Screens and those of the app are two groups already.
- 2026-12-30, `show-backend-updates` SBU-2: a fresh desktop is offered beside an older one, because replacing the private service would end its terminals. Without retention that case hardly occurs, and the notice for the local backend can go.
- 2027-01-01, moving a running Screen was weighed and left out. It has to be done before one leaves, which is the case this change is about. Every private terminal would need a keeper, measured at 0.5 to 0.8 MB each on Linux, and the control socket that shells have in their environment would need an address that survives the move. Passing the PTY to another process works on Linux too, but only the parent learns the exit status of the shell.
