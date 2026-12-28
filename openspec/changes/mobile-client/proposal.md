# Proposal

## Why

Splitty's sessions live on hosts, but today only a desktop can reach them. A tablet with a keyboard can carry the same workspace, and a phone is enough to look after a running agent. A prototype for Android showed that the desktop app's own workspace runs there, over SSH inside the app.

## What Changes

- **An Android app that is a client of remote hosts.** It connects over SSH from inside the app, since a mobile system has no `ssh` program to start. It has no terminals of its own.
- **The desktop workspace on large windows.** From 840 by 480 px on, the app shows the same workspace as the desktop app: Screens, splits, tabs, viewer panes, settings and key bindings.
- **A layout of its own on smaller windows.** A phone shows one terminal or one agent chat at a time, with a list of the hosts, Screens and panes. Moving through that list changes nothing on the host. Rotating, folding or splitting the display switches between the two layouts without a new connection.
- **Agents and several hosts at once**, as in the desktop app. The prototype has neither.
- **A device key that cannot be read out**, created on the device and kept by its key store. A password or a one-time code works too. It is asked for each time and never stored, and after such a login the app offers to add its key to the host.
- **The app and its key need the user.** The system asks for a fingerprint or the device's PIN when the app starts, after a while in the background, and before a login when the last answer is too old.
- **Host keys are confirmed in the app** and pinned. A changed key ends the connection before anything is sent.
- **Splitty is installed on a host from the app**, as the desktop app does it.
- **Connections come back by themselves** after the app was in the background or the network changed. Input is never sent twice.
- **A build of the app in CI**, a script that packs and signs the APK, and a prerelease that holds the newest one. It is built for each release tag by a workflow of its own, so it cannot hold up a release.

Out of scope:

- iOS. The decisions here keep it open (an SSH client inside the app, no child processes, a key type its key store supports), but the GPUI backend, signing and device tests are a change of their own.
- Terminals on the device itself. The service compiles for Android, but current Android versions refuse to start programs an app has downloaded, so a useful shell needs a package system.
- Staying connected in the background without a forward, and notifications while the app is closed.
- More than one window of the app.
- Importing existing keys, SSH agents, jump hosts and `~/.ssh/config`.
- Sharing a port of the device with a host (reverse forwards).
- Viewer panes, file transfer, ports and the settings pages in the compact layout.
- Publishing in an app store, and publishing the APK as part of a release.

## Capabilities

### New Capabilities

- `mobile-client`: the app on a phone or tablet: which layout a window gets, what the compact layout shows and leaves alone, input with and without a hardware keyboard, and what happens when the system suspends the app.

### Modified Capabilities

- `remote-hosts`: the SSH client is the system's on a desktop and the app's own on a mobile system; its questions take the same way to the user.
- `access-control`: the app's own SSH client keeps the guarantees of the system client. New: the custody of the device key, the pinning of host keys, passwords, and what a mobile app may expose on the device.
- `remote-screens`: with the app's own SSH client, the hub may carry several streams to one host over one SSH connection, and an unknown host key is a question instead of an error.

## Impact

- `crates/splitty-mobile`: from a prototype with its own session worker to the app's entry, its SSH client and its key store.
- `crates/splitty-remote` and the hub in `crates/splitty-server`: the way to a host no longer has to be a child process.
- `crates/splitty-client-core`: the embedded service also starts on Android, without local terminals.
- `crates/splitty-gpui`: a library beside its executable, with the compact layout as a second presentation of the same workspace.
- `vendor/gpui_platform_android`: the GPUI backend proposed upstream, carried until a release has one.
- New dependency: an SSH client library. New build needs for Android only: the NDK, the SDK's build tools and a JDK.
- No change to the wire protocol, to stored data on hosts or to the desktop app's behavior. Hosts need no newer Splitty than the desktop app asks for.
- There is no roadmap milestone for this yet.

Related: [multi-attach](../multi-attach/proposal.md) (a phone and a desktop on the same Screen). The PTY size policy that came out of it already settles which client decides the size of a shared terminal.
