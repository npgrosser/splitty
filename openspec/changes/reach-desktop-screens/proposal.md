# Proposal

Implements [roadmap item 133](../../../roadmap/README.md) and replaces the retention of item 130 ([`screen-handoff`](../../specs/screen-handoff/spec.md)). Related: [`multi-attach`](../multi-attach/proposal.md), [`workspace-restore`](../workspace-restore/proposal.md), [`native-windows-one-backend`](../native-windows-one-backend/proposal.md), [`mobile-client`](../mobile-client/proposal.md).

## Why

Someone leaves a computer with Splitty open and wants to go on with the same Screens from a laptop or a phone. Connecting over SSH does not lead there. It leads to the daemon of that computer, which has Screens of its own and does not know those of the open app.

Today such a Screen has to be marked with **Keep Running After Quit** before one leaves. Even then the app on the other device does not list it. Only the CLI reaches its terminals, one at a time (`splitty handoff attach`).

Retention also ties two questions together: who owns a Screen, and from where it can be reached. It keeps the whole private backend of the app alive. One kept Screen is enough for the next launch to resume that backend, and new Screens then run on its earlier version too. A kept Screen takes no new panes, viewers or managed jobs.

## What Changes

- **A Screen stays with the service that created it.** Screens made in the app belong to the app and end with it, as in an ordinary terminal. Screens made from another device belong to the background daemon, as today, so that they outlast a lost connection. Nothing moves between the two.
- **A device that connects to a computer also sees the Screens of the Splitty that is open there**, next to those of the daemon. It can do with them what it can do with the Screens of a host. Nothing has to be prepared on the computer.
- **This is on by default, and a setting turns it off.** An option that has to be turned on first is missed exactly when it is needed. Turning it off takes effect at once: the Screens are no longer offered, and devices that use them are disconnected.
- **The app shows it.** A Screen that another device uses has a mark, and afterwards the app still says that a device was there. Quitting asks first while a device uses a Screen.
- **`splitty attach` lists these terminals as well**, for a device without Splitty.
- **Retention goes:** Keep Running After Quit and End on Quit, resuming a desktop because of its kept Screens, `splitty handoff` and the daemon's part as a broker. A launch then starts a backend of the app's own version. Two exceptions: within two minutes a launch takes over the desktop of an application that was lost, as today, and a desktop that an earlier version has left with kept Screens is still resumed.

Both halves come in one release. Until then retention is the only way from outside to a Screen of the app.

Out of scope:

- Moving a running Screen to another service.
- Screens of the app that outlast it. An update of the app ends them, as quitting does. `workspace-restore` is the change for bringing them back.
- Access without SSH, for other accounts, or to a computer that sleeps.
- The connections of the open app to other hosts and its forwards. A client that comes over SSH has no access to those of a service today, and that stays.
- Bringing the Screens of an open app back after a restart of the app on the other device. One click opens them again.

## Security

The way in is SSH to the same account. There is no new network listener, and without an SSH server on the computer no device gets in. Whoever can log in there already has the rights of that user and can type into the terminals of an open app through its control socket. `SECURITY.md` draws the same line: processes of the own user are not isolated from Splitty.

Reading is new. A connected device sees what a terminal shows and has shown, scratchpads and viewer documents. The control socket gives out none of these, only the output of managed jobs and what the user has handed over on viewer panes. The endpoint also admits other programs of the same account, as the daemon's endpoint does today. `access-control` therefore has a MODIFIED delta that states this reason. The CLI keeps its promise to agents: no command returns a scratchpad or a document.

People who share one account would see each other's Screens. The setting is for them. It is a choice and no boundary: whoever can log in to the account can also change its settings file.

## Capabilities

### New Capabilities

- None.

### Modified Capabilities

- `remote-hosts`: the handshake and the bridge name the open desktops of the account and their Screens, and a bridge leads to one of them.
- `remote-screens`: the Screens of an open desktop beside those of its host, and what happens when that desktop ends.
- `server-modes`: the private backend of an app admits further clients of the same account, says which devices they are, and waits while one is connected. Desktop Without Its Application moves here.
- `screen-handoff`: REMOVED as a whole.
- `access-control`: who reaches the private endpoint of a desktop, and what a device may do there.
- `settings`: the new setting.
- `cli`: `splitty attach`, and the end of `splitty handoff`.

## Impact

The basis exists. The private backend of an app and a daemon are the same service, layout changes reach every client (`mux-protocol`, Change Propagation to Other Clients), and a policy decides the size of a terminal that several clients show (`terminal-sessions`).

- `crates/splitty-remote`, `crates/splitty-server`: the target of an open desktop, the handshake, the bridge, the desktop helper and the CLI.
- `crates/splitty-client-core`, `crates/splitty-gpui`: the offer at its host, the marks and the setting. The menu entries, notices and launch options of retention go.
- `crates/splitty-mobile` gets it with the shared workspace.
- Compatibility: the handshake only gains a field, and the bridge sends a message that earlier clients ignore. They show the daemon as before. A computer whose app runs an earlier version names no desktop. Access is asked of each backend, since an app that has not been restarted after an update runs an older one than the daemon or the bridge beside it.
- Screens that an earlier version has kept: the update ends none of them.
- Documentation: `docs/desktop-handoff.md` is replaced. The guide, `docs/remote.md`, `docs/networking.md`, `SECURITY.md` and the architecture model change. The release notes say that the Screens of an open app can be reached over SSH from then on, and how to turn that off.
