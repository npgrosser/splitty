# Tasks

## 1. An open desktop admits devices

- [ ] 1.1 The address `<target>/<instance>` in `SshTarget`, with the host alone as what SSH gets, and the same answers to SSH questions for both. Extend the unit tests of the target and of the command lines.
- [ ] 1.2 The setting `remote.reachOpenScreens`, on by default and in settings of an earlier version. Extend the unit tests of the settings.
- [ ] 1.3 The rights of a device in the service itself, its entry among the devices, and `desktop.devices` on local main connections. In-process through native connections: what is refused, names with control characters, two devices, sessions that are attached and detached, one that leaves.
- [ ] 1.4 The entrance at the private socket: `describe` and `enter`, the setting turned off while a device is connected, and how long a desktop waits. Extend the in-process tests of its lifetime by devices, and by a desktop of an earlier version with kept Screens.
- [ ] 1.5 The handshake and the bridge: the open desktops of the account, the way to one of them, `host.desktops`. In-process with sockets of their own. Extend the smoke test of the bridge, since only the binary connects its streams.
- [ ] 1.6 The hub: an open desktop as the target of a host stream, without starting, installing or stopping anything there, and `desktop_closed`. In-process with the scripted host.
- [ ] 1.7 `splitty attach` with the terminals of the daemon and of the open desktops. Extend the in-process tests of the selection and the smoke test of an attachment.

## 2. The app on both sides

- [ ] 2.1 The offer with a host, the source of an open desktop with its retries and its end, nothing that is remembered, and forwards of the host. Extend the unit tests of the workspace.
- [ ] 2.2 The group and the offer in the drawer, in the list of hosts and in the panel of a host. In-process view tests: with and without Screens of the daemon, a desktop that has closed, a new one.
- [ ] 2.3 The mark at a Screen, the device that was there, the question before quitting, the setting. In-process view tests.
- [ ] 2.4 The mobile client reaches them through the connection of the host. Extend its tests of the connector.

## 3. Retention goes

- [ ] 3.1 In the service: keeping and taking back, the broker in the daemon, `splitty handoff`, `desktopHandoff.get` and `desktopHandoff.update`. A desktop of an earlier version is still resumed. The tests of retention go or become tests of what has taken its place.
- [ ] 3.2 In the app: the menu, the badge, the notices, `--resume-desktop`. View tests of the menu of a Screen.

## 4. Documentation

- [ ] 4.1 `docs/desktop-handoff.md` becomes a page on reaching a computer from elsewhere. `docs/guide.md`, `docs/remote.md`, `docs/cli.md`, `docs/architecture.md`, `docs/networking.md`, `docs/development.md`, `docs/native-ui-handoff.md`, `docs/protocol.ts`, `SECURITY.md`.
- [ ] 4.2 The architecture model, `openspec/open-decisions.md` and the roadmap.

## 5. Verification

- [ ] 5.1 With real processes in directories of their own, and with a real SSH connection between two homes: the app open, a program running in it, the same Screen in a second app, input from both sides, the setting off and on, the app quit, the app killed. An app of the last release on either side.
- [ ] 5.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 5.3 Full check before the merge as listed in AGENTS.md under Checks.
