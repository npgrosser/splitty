# Tasks

## 1. An open desktop admits devices

- [x] 1.1 The address `<target>/<instance>` in `SshTarget`, with the host alone as what SSH gets, and the same answers to SSH questions for both. Extend the unit tests of the target and of the command lines.
- [x] 1.2 The setting `remote.reachOpenScreens`, on by default and in settings of an earlier version. Extend the unit tests of the settings.
- [x] 1.3 The rights of a device in the service itself, its entry among the devices, and `desktop.devices` on local main connections. In-process through native connections: what is refused, names with control characters, two devices, sessions that are attached and detached, one that leaves.
- [x] 1.4 The entrance at the private socket: `describe` and `enter`, the setting turned off while a device is connected, and how long a desktop waits. Extend the in-process tests of its lifetime by devices, and by a desktop of an earlier version with kept Screens.
- [x] 1.5 The handshake and the bridge: the open desktops of the account, the way to one of them, `host.desktops`. In-process with sockets of their own. Extend the smoke test of the bridge, since only the binary connects its streams.
- [x] 1.6 The hub: an open desktop as the target of a host stream, without starting, installing or stopping anything there, and `desktop_closed`. In-process with the scripted host.
- [x] 1.7 `splitty attach` with the terminals of the daemon and of the open desktops. Extend the in-process tests of the selection and the smoke test of an attachment.

## 2. The app on both sides

- [x] 2.1 The offer with a host, the source of an open desktop with its retries and its end, nothing that is remembered, and forwards of the host. Extend the unit tests of the workspace.
- [x] 2.2 The group and the offer in the drawer, in the list of hosts and in the panel of a host. In-process view tests: with and without Screens of the daemon, a desktop that has closed, a new one.
- [x] 2.3 The mark at a Screen, the device that was there, the question before quitting, the setting. In-process view tests.
- [x] 2.4 The mobile client reaches them through the connection of the host. Extend its tests of the connector.

## 3. Retention goes

- [x] 3.1 In the service: keeping and taking back, the broker in the daemon, `splitty handoff`, `desktopHandoff.get` and `desktopHandoff.update`. A desktop of an earlier version is still resumed. The tests of retention go or become tests of what has taken its place.
- [x] 3.2 In the app: the menu, the badge, the notices, `--resume-desktop`. View tests of the menu of a Screen.

## 4. Documentation

- [x] 4.1 `docs/desktop-handoff.md` becomes a page on reaching a computer from elsewhere. `docs/guide.md`, `docs/remote.md`, `docs/cli.md`, `docs/architecture.md`, `docs/networking.md`, `docs/development.md`, `docs/native-ui-handoff.md`, `docs/protocol.ts`, `SECURITY.md`.
- [x] 4.2 The architecture model, `openspec/open-decisions.md` and the roadmap.

## 5. Verification

- [x] 5.1 With real processes in directories of their own, and with a real SSH connection between two homes: the app open, a program running in it, the same Screen in a second app, input from both sides, the setting off and on, the app quit, the app killed. An app of the last release on either side.
  - Two homes on one Linux machine, each with its own display, directories and daemon, and an SSH server that logs in to the first one. Debug builds of this change, and the released 0.7.19 on either side.
  - The second app named the open Screen with the host, without starting a daemon there, and opened it with its running program and its history. Input came from both sides, and a tab and a split made from afar appeared at once. The first app marked the Screen with the name of the device.
  - Access turned off: the device was out after two seconds, and the host named nothing any more. Turned on again, the Screen returned by itself. The same with the file beside the settings, while 0.7.19 ran with the same settings. The switch in the app followed.
  - Quitting asked first and named the device. Afterwards the second app said that it is no longer open there, and led to the host. An app that was killed left the device typing, and the restarted one took over the same desktop.
  - A released app connected to the new host as before and did not see the open app. A new one connected to a host with the released version, and that named none. A Screen that the released version had kept was resumed with its program.
  - Seen only there and corrected: the address of an app instead of the name of its host in viewers, in the sign of an offline host and in the bar of a chat. An agent in the app showed its conversation on the second device (after the review's finding about agents).
- [x] 5.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The reviewer is a GPT model and did not build the change, whose builder is a Claude model. It reviewed the whole working tree against `main` with built binaries in disposable homes, through the pipes of real helpers, `remote-handshake`, `remote-bridge --desktop` and `splitty attach`, and with the released 0.7.19.
  - Its own probes. Two apps are open, the access is turned off in one, and 0.7.19 changes another setting. Expected: off. Observed: it was on again in the other app. App and command line of different versions start each other. Expected: a desktop. Observed: both refused the command of the other. A lost desktop beside 65 directories of killed services. Expected: the next launch resumes it. Observed: an empty one.
  - Lead decisions. Fixed: the setting, the name of the internal command (it stays `desktop-handoff`), the abandoned directories, equal terminal IDs in `splitty attach`, agents on a device. Alongside: the names of ports that two services save, and the departure of a device that was connected twice. Intended: another app of the account follows the setting within three seconds. Rejected: an automatic return that fails while four connections are being opened at that moment, since the Screen then offers Reconnect.
  - The first recheck closed the command, `attach`, the agents and the departure, and left the setting open: it stood in `config.toml` and in a file beside it, and the two could disagree after an edit by hand or two writers at once. It stands in the file only since then, and is one setting for all apps of the account. Abandoned directories now go before the newest ones are asked, and a service tells its clients the port names that another one has saved. Backlog: saved forwards of two apps, and two changes of one file in the same moment.
  - The second recheck repeated these sequences with real processes: a rewrite by 0.7.19, 150 changes at once from two apps, an edit by hand, off in one app and on in the other, 65 abandoned directories. The access was never on after it had been turned off. Turning it on could be lost to another setting that a second app saved in the same moment. Only a change of this very setting touches the file since then, which a test shows in both directions.
- [x] 5.3 Full check before the merge as listed in AGENTS.md under Checks.
  - Before the last correction of the setting: format, Clippy for the workspace, 25 valid specs, and all 3484 tests of the workspace with the view tests, the architecture check and the smoke tests over real SSH. After it: the tests of the settings, the helper, the control API and the desktop service, and Clippy for the crates concerned.
