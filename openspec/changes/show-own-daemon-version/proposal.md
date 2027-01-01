# Proposal

## Why

The daemon that serves SSH clients goes on running when the app is updated, with the version it was started from. The app names it only as an offer of its Screens, without a version, and not at all while it has none. An old one stays unnoticed until something behaves as in an earlier release. `show-backend-updates` covered the app's own service and connected hosts and left this daemon out.

## What Changes

- The app names the daemon of the own computer with its version as long as it runs, also without Screens: in the list of hosts and in **Settings → About**.
- While that version is older than the app, a notice below the workspace says so, as prominent as the one for the app's own service. It needs no connection.
- Choosing the notice opens the list of hosts at that daemon and connects to it, which costs no login. There is its update, with the confirmation every host has. Nothing is installed, started or stopped before.
- A daemon that this version cannot use is named while it is older, since an update helps there. Its Screens are still not offered.
- The confirmation speaks of this computer where it is about its daemon. Until now it named an SSH target.
- The drawer shows nothing for a daemon without Screens, as before.

Out of scope: updating without being asked, a version check over the network, the version of hosts that are not connected, and processes that other builds of Splitty have left behind.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `remote-hosts`: what the app says of the daemon of the own machine, and when.
- `server-modes`: what the app asks of an independent daemon by itself.

## Impact

`splitty-core` (the directory of hosts gains a `version`), `splitty-server` (`hub::own`), `splitty-client-core` (validation and comparison), `splitty-gpui` (notice, list of hosts, About, confirmation), `docs/protocol.ts`, `docs/remote.md`, `docs/architecture.md`. The field is optional both ways: an earlier service names no version, and an earlier app ignores it. Follows [show-backend-updates](../../specs/screen-handoff/spec.md) in the [native desktop](../native-ui-gpui/proposal.md).

**Architecture impact**: `client_hub` compares versions with `splitty.remote.tunnel`, one relationship more in `architecture/client-core.c4`. `docs/architecture.md` describes the version in the directory.

## Decisions

- The version comes with the list of Screens that the app asks for already, so it costs no further process and no connection.
- SOD-1 (provisional, tbd). The notice leads to the list of hosts and not straight to a confirmation. There the connection, its progress and its errors have their place, and the way is the one of every other host. The alternative is a dialog that opens by itself once the daemon has answered.
- SOD-2 (provisional, tbd). A daemon without Screens is in the list of hosts also when it is up to date, and not in the drawer. The alternative is to show it only while it is old, which leaves open whether one runs.
