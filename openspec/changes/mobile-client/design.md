# Design

## Context

See [proposal.md](proposal.md) for motivation and scope. What the code and the prototype show:

- **The desktop app reaches hosts through a service it starts itself.** On Linux and macOS that is the embedded service. Its hub prepares a host, opens the bridge to the host's daemon, and hands the client one stream per host. Agents of a host, forwards, remembered Screens, updates and the host directory all hang on that hub.
- **The hub's way to a host is already an interface** (`hub::Connector`), with the system `ssh` as its only real implementation. What it returns is tied to a child process in two places: `NativeBridge` owns a process, and SSH failures are recognized from the text on its stderr.
- **`splitty-server` compiles for `aarch64-linux-android` without a change** (checked with `--no-default-features`). It has not run there yet.
- **The prototype went around the hub.** It gives the workspace one host's daemon in place of the local service (`LocalBackend::Direct`). That shows the desktop workspace with little code, but the host then counts as "local": agents, a second host, host updates and forwards have no path. Its narrow layout is a second client with a session worker and terminals of its own, so a change of the layout starts over.
- **GPUI has no released Android backend.** The one proposed upstream is carried in `vendor/`, about 7,000 lines with the changes for terminal input.
- **SSH questions already have a way to the user**: the service publishes them, the workspace shows them and sends the answer. Today only an askpass child process can ask.

## Goals / Non-Goals

**Goals:** one path to hosts for desktop and mobile; one workspace model with two presentations; no secret of the device in a file; every step mergeable without a change for the desktop app.

**Non-Goals:** a second client implementation for phones, a general plugin interface for transports, and support for daemons older than the desktop app supports.

## Decisions

### MC-1: The app runs the embedded service with an SSH client of its own

The mobile app starts the same embedded service as the desktop app, with three differences: a connector that opens SSH channels inside the app, a terminal factory that refuses to start anything, and a configuration directory in the app's private storage. Every host, the first one included, is then a host as the desktop app knows it. Agents, several hosts, updates, installation and forwards work through the code that exists.

`NativeBridge` accepts any pair of byte streams together with an owner that ends them; a child process is one such owner, an SSH channel another. Connection failures get a typed cause (host key, authentication, unreachable) next to the classification of OpenSSH's text, so nothing imitates an stderr. The prototype's `LocalBackend::Direct` and its own bridge code are removed.

*Alternatives:* extending the direct path stream by stream (agents, then hosts, then updates) rebuilds the hub inside the client. Using the first host as the hub for others would let one host reach the others with its keys, which `access-control` forbids for good reason.

### MC-2: One SSH connection per host inside the app

The connector keeps one authenticated connection per target and opens a channel for each command and stream. The desktop starts an `ssh` process for each of them, which on a phone network would mean a handshake for each of them before the first terminal appears. The connection closes when its last user is gone. A failed connection fails all its channels at once; the client's existing reconnect opens the next one.

### MC-3: The device key is a P-256 key in the key store

Android's key store creates and holds ECDSA P-256 keys on every version the app supports, in secure hardware where the device has it, and signs without handing out the key. The SSH library accepts an external signer, and OpenSSH accepts `ecdsa-sha2-nistp256` by default. It is also the one key type of the iOS Secure Enclave, so a later iOS app needs no second design.

*Alternative:* an Ed25519 key in a file encrypted with a key-store key. It is the more usual key type, but the key is in the app's memory whenever it signs. Android holds Ed25519 keys in its key store only from version 13 on.

The prototype's `id_ed25519` file is deleted on the first start of the new app; hosts need the new public key.

### MC-4: Passwords are allowed and never stored

Asking for a public key to be copied by hand from a phone to a host is the hardest step of the whole setup. A password or a one-time code is accepted when the host offers it, asked through the existing SSH questions, and kept only in memory for the connection attempt. After a password login the app offers to append its public key to `authorized_keys`, with a constant script that takes the key as a quoted value, creates `~/.ssh` with mode 0700 and the file with mode 0600 if they are missing, and leaves existing lines alone.

*Alternative:* the device key only, as in the prototype. Simpler, but the first login then needs another device.

### MC-5: One workspace with two presentations

The compact layout is a second view of the same workspace entity in `splitty-gpui`, beside the pane layout. It uses the same terminals, the same agent views, the same drafts and the same commands. It keeps its own choice of what is shown and sends that choice nowhere. `splitty-mobile` keeps only what belongs to the app: the entry, the connector, the key store and the start screen.

The desktop workspace needs 840 by 480 logical pixels. Both numbers are limits of Android's window size classes. The width keeps phones in portrait and most tablets in portrait in the compact layout and gives tablets in landscape the desktop. The height is there for phones in landscape, which are often wider than 840 pixels but only about 400 high. The software keyboard does not count, or opening it would switch the layout.

Most 10 and 11 inch tablets are about 800 pixels wide in portrait and therefore change to the compact layout when they are turned; only the largest ones keep the desktop in both directions. On the emulator, a Screen with three columns had about 38 columns of text per terminal at 1280 by 800 pixels. With the desktop workspace at 800 by 1280 every terminal of the Screen went down to 19 columns, at the host as well, where the programs then draw for that width. The compact layout gave the shown terminal 79 columns at a width of only 700 pixels and left the size of the others alone.

*Alternative:* a separate phone client, as in the prototype. It is independent of the desktop's code, but every feature is built twice, and a foldable loses its state with each fold.

### MC-6: No connection in the background, except for forwards

The app holds no foreground service to keep its connections open. The system may end its connections, the sessions live on at the host, and the app reconnects when it is shown. A permanent notification only to keep SSH open costs battery and permission prompts, and it does not survive every vendor's power saving. Notices about a finished agent while the app is closed need a push path and are a change of their own.

A forward is the exception, since the program that uses it is another app, and the system freezes this one soon after the other is shown. As long as there is a forward, a foreground service of the type `specialUse` holds a notification that names the local ports, but no host since the app may be locked, and has an action that stops all forwards. The app starts the service while it is on the screen and ends it with the last forward. The service keeps the connection there is and opens no new one: a login still needs the app on the screen, so a forward whose connection is lost in the background waits for the user's return. Without the permission for notifications the service runs all the same.

### MC-7: Forwards only on request

On Android every app can connect to a loopback port. Automatic forwarding of detected ports is therefore off in the mobile app and cannot be turned on there. A forward the user starts works as on the desktop and ends with the app. It listens on the loopback address only, and it uses the connection that the host's Screens have: the hub starts a lost forward again without end, which must not ask the user for a login each time.

### MC-8: The backend stays vendored until upstream has one

`vendor/gpui_platform_android/SPLITTY-PATCH.md` lists every difference to the upstream proposal. An update of GPUI has to move the backend along, so CI compiles the app for Android on every change. Once a GPUI release has an Android backend, the vendored one is replaced and the terminal-input changes are proposed upstream.

### MC-9: A client without a server for the host uses the newest installed one

The app carries no server archives until task 4.5. The host's `PATH` was the only way out so far, and a host that desktop apps installed Splitty on has none there. The newest version below `~/.local/share/splitty/remote/` with a checksum marker is used instead. It applies to every client without a payload, also to development builds of the desktop app.

*Alternative:* only a version a daemon already runs from. After a restart of the host the app would report Splitty as missing although it is installed.

### MC-10: The key and the app need the user of the device

The key in the key store is bound to the user: it signs for 15 minutes after a strong biometric or the device's PIN, pattern or password, given in the app or to unlock the device. The app itself locks at its start and after 5 minutes in the background. Both are needed. The key alone leaves an open connection usable, and the lock alone is a page that a modified app would not show. Together with the device they are two factors, without anything to set up on a host.

The times differ on purpose. While the app is in use, a change of the network opens new connections, and asking after each would teach people to confirm without looking. The key's time is part of the key: changing it later means a new key on every host. The time in the background is counted with a clock that goes on while the device sleeps.

A login asks before it starts, since a host gives it limited time, and only while the app is open and on the screen. A question the user closed ends the attempt; one the system closed is a lost connection that is tried again.

The lock takes the place of the workspace in the window. Confirmations, dialogs, notices and menus are drawn above every view, so they are hidden with it (`Embedded::cover`) and are there again afterwards.

Before Android 11 the system's prompt cannot fall back to the PIN and still release a key. The system's page for the screen lock is used there.

*Alternatives:* a question for every signature, which breaks the reconnect. A one-time code on the host, which works already where a host asks for one, but has to be set up on every host and is asked for with every connection. A passphrase does not apply, since there is no key file.

## Architecture impact

- `architecture/landscape.c4`, `views.c4`: a new container `splitty-mobile` (`crates/splitty-mobile`) with relationships to `splitty-gpui`, `splitty-client-core`, `splitty-server` (hub connector), `splitty-remote`, `splitty-transport` and the remote host; the descriptions of `remote_host` (not only the system OpenSSH client) and `gpui` (a library with an executable).
- `architecture/remote.c4`: `bridge` no longer depends on a process; `ssh` gains the typed failure causes; `ssh_askpass` gains questions asked inside the process.
- `architecture/server.c4`: `hub` takes its connector from the embedder.
- `architecture/client-core.c4`: `embedded` and `owned_service` start the service with a given connector, without terminals.
- `architecture/gpui.c4`: a component for the library's entry points and one for the compact layout.
- `docs/architecture.md`: Remote Hosts and Remote Screens (the app's own SSH client, one connection per host), Client connections (the embedded service without terminals), Listener and authority inventory (nothing but requested forwards on a mobile system), and a new section on the mobile app.

## Risks / Trade-offs

- **It has never run on a real device.** Speed, heat and hardware keyboards are unknown; the emulator draws in software. → Section 1 of the tasks tries the prototype on a tablet before anything else is built.
- **The vendored backend is unofficial and large.** → It is compiled in CI, its differences are listed, and no desktop build contains it. The desktop app does not depend on its fate.
- **The app has an SSH implementation of its own.** Its flaws are ours to ship fixes for. → A maintained library, no own cryptography, only host key, authentication and exec channels plus requested forwards; every request from the host is refused.
- **A phone makes a shared terminal small.** The smallest active client decides the size, so a desktop beside it shrinks. → The existing size policy, its marker and the takeover apply; an idle phone drops out by itself.
- **Splitting `splitty-gpui` into a library touches the desktop app.** → It lands first and alone, with the full UI tests and no change in behavior.
- **Android ends the app while a question or an upload is open.** → An installation on a host is only moved into place when complete; questions end as cancelled.

## Migration Plan

1. Land the groundwork that changes nothing for the desktop: the library split, the bridge over any stream, the connector from outside. Each is a commit of its own with the full checks.
2. Land the app with its connector and key, then the compact layout.
3. No stored data on hosts changes. To roll back, remove the app; its public key stays in `authorized_keys` until the user deletes the line.

## Provisional decisions

All dated 2026-12-24 and open to the maintainer's feedback:

- **MC-1:** the embedded service with an SSH client inside the app; alternative: extend the prototype's direct path.
- **MC-2:** one SSH connection per host; alternative: one per stream, as on the desktop.
- **MC-3:** a P-256 key in the key store; alternative: an encrypted Ed25519 file.
- **MC-4:** passwords allowed, never stored, with an offer to add the key; alternative: the device key only.
- **MC-5:** the compact layout is part of `splitty-gpui`, for windows below 840 by 480 pixels; alternatives: a separate phone client, or a lower limit so that tablets in portrait get the desktop workspace.
- **MC-6:** no connection in the background, except while a port is forwarded, when a foreground service with a notification keeps the app running; alternatives: never one, so that a forward stops soon after the browser is shown, or one for every connection.
- **MC-7:** forwards only on request; alternative: automatic forwarding as on the desktop, with a warning.
- **MC-8:** the vendored GPUI backend; alternative: wait for an upstream release.
- **MC-9:** without a server to install, the newest installed version; alternative: only one a daemon runs from.
- **MC-10:** the key signs for 15 minutes after the user confirmed who they are, and the app locks after 5 minutes in the background; alternatives: other times, a question per login, or the lock alone.
- **MC-11:** the APK of each release tag goes into one prerelease, `android-preview`, from a workflow of its own, which signs on another machine than it builds on and never replaces a newer version; alternative: a file of the release itself once the app is no longer experimental.

## Open Questions

- Whether the APK carries the server archives for macOS hosts next to the two for Linux. It depends on the size measured in task 4.5; without them the app uses a Splitty that is already installed on a Mac.
- The oldest Android version. The prototype's build says 9 (API 28); a real device may give a reason to raise it.
