# Tasks

Levels (unit, in-process, smoke) are those of AGENTS.md. "Device" means a real tablet or phone, "emulator" the x86_64 system image of `packaging/android/README.md`; both are manual checks whose result is recorded beside the task.

## 1. Proof on a device

- [ ] 1.1 Run the prototype's ARM build on a tablet: connect, type for ten minutes, scroll through long output, rotate, and close and open the software keyboard. Record the device, the Android version, the frame rate while scrolling and anything that failed. Stop and revisit the design if scrolling or typing is not usable.
- [ ] 1.2 Type with a hardware keyboard on the same device in a layout with dead keys and AltGr, and record which characters and chords fail. The failures become the test cases of 5.3.

## 2. Groundwork without a change for the desktop

- [x] 2.1 Split `splitty-gpui` into a library with an executable, taking over the prototype's `run`, `init` and `embed`. Verify with the existing UI tests (`cargo test -p splitty-gpui --features ui-test-support`) and a started desktop app; update `architecture/gpui.c4`.
- [x] 2.2 Let `NativeBridge` run over any pair of byte streams with an owner that ends them, the child process being one. Extend the bridge's in-process tests with a stream owner: cancelled during negotiation, ended by the peer, dropped without `finish`. Update `architecture/remote.c4`.
- [x] 2.3 Give SSH failures a typed cause (host key, authentication, unreachable, command not found) and map it to the hub's error codes and `retryable`. Unit tests in `hub/failure.rs` beside those for OpenSSH's text, including `host_key` with `retryable` false for a changed key.
- [x] 2.4 Let code inside the process ask an SSH question and wait for its answer. Unit tests beside the askpass ones: answered, dismissed, abandoned attempt, late answer refused.
- [x] 2.5 Start the embedded service with a connector, a terminal factory and a directory from its embedder. In-process test in `embedded`: a service without terminals refuses to create a local Screen with a clear error, and its hub asks the embedder's connector for a host. Update `architecture/client-core.c4` and `server.c4`.

## 3. The app's SSH client

- [x] 3.1 Implement the hub's connector over SSH channels: one connection per target, a channel per command and stream, ended with its last user. In-process tests against an SSH server inside the test: two streams over one connection, one closed while the other goes on, connection lost with both open, cancelled setup.
- [ ] 3.2 Check and pin host keys before authentication, with the question of 2.4. In-process tests with the same server: new key confirmed, new key rejected, changed key with no authentication received by the server, pin removed.
- [x] 3.3 Refuse agent, X11, forwarded and session channels opened by the host. In-process test: the server asks for each, the client refuses, and a running stream goes on.
- [x] 3.4 Passwords and keyboard-interactive logins through the question flow, kept for one attempt. In-process tests: password after a refused key, one-time code with two prompts, a second connection of the same attempt asks nothing, a reconnect asks again.
- [ ] 3.5 Offer to add the public key after a password login. Unit tests run the script in a temporary home with `sh`: missing directory, existing file without a final newline, key already present, a read-only file. In-process test that nothing runs without the confirmation.
- [ ] 3.6 Forwards that the user starts, over the same connection. In-process tests: data in both directions, stop closes the port, connection lost and restored with the port kept.
- [ ] 3.7 Extend a smoke test of `tests/remote_connect.rs` with the app's connector against the system's `sshd`, skipped where it is missing. An in-process server cannot show that OpenSSH accepts the key type, the exec requests and the end of a channel.
- [x] 3.8 Describe the app's SSH client in `docs/architecture.md` (Remote Hosts, Remote Screens, Listener and authority inventory) and in `SECURITY.md`.

## 4. The app on Android

- [x] 4.1 Create the device key in the Android key store and sign with it. Unit test for the conversion of the signature into SSH's format, with fixed vectors; on the emulator: a login at an OpenSSH server, the key after a restart, and no private key in the app's directory. Remove the prototype's key file on the first start.
- [x] 4.2 Start the embedded service in the app and show the desktop workspace on it; remove the prototype's direct backend and its bridge code. Verify on the emulator: two hosts at once, a Screen on each, one host lost while the other goes on.
- [ ] 4.3 Leave out what needs a local terminal or a second window: creating local Screens, the local group in the Screen list, the shell and window commands, automatic forwarding. In-process UI tests for the command list, for a new Screen going to the shown Screen's host, and for a detected port that opens nothing.
- [ ] 4.4 Agent chat for the agents of every connected host. Extend the UI tests of the remote agent bridge with a workspace without a local agent source; on the emulator with a real agent on a host: open the chat, send a message, interrupt a turn.
- [ ] 4.5 Build the server archives into the APK, measure its size with and without those for macOS, and record the choice. Verify on the emulator: a host without Splitty gets it installed, an older one is updated after the confirmation.
- [ ] 4.6 Start screen: known hosts, a field for a new one, the public key to copy or share, and creating a new key after the confirmation. UI tests for the empty start and the last host after a restart.
- [ ] 4.7 Reconnect after suspension and network changes without a question where the key is accepted. In-process test with a lost and restored connection: the Screen and terminal of before are shown, and input in between is refused and does not arrive later. On the emulator: background for ten minutes, airplane mode, the system ending the app.
  - 2026-12-28: hosts of open Screens connect again on return, after a connection cut in the background was given up. Airplane mode and refused input are open.
- [x] 4.8 Add the container `splitty-mobile` to the architecture model and the section on the mobile app to `docs/architecture.md`; verify with `cargo test -p splitty-architecture`.

- [ ] 4.9 Bind the key to the user (MC-10) and ask before a login that needs them. Unit and in-process tests: one question for everyone who waits, a login in a locked app waits, declined and interrupted questions, a key that is gone. On the emulator: first start, login after the key's time is over, screen lock removed.
  - 2026-12-28, emulator with Android 14 against OpenSSH: no key without a screen lock, made after one was set up; logins with it; one fingerprint opens the app and releases an expired key; no login while the app is locked or away.
- [ ] 4.10 Lock the app at its start and after a while in the background. Unit tests for the times and for a question that takes the screen itself. On the emulator: PIN and fingerprint, a declined question, typing with a hardware keyboard while locked, and Android before 11.
  - 2026-12-28, emulator with Android 14: locked at the start and after five minutes, not after one; PIN, fingerprint and a declined question; nothing typed or tapped meanwhile reached the terminal or an open confirmation. Android before 11 is not tried yet.
- [ ] 4.11 Keep the app running while it forwards a port (MC-6). Unit test for the text of the notification; UI test that the workspace names its forwards and stops all of them. On the emulator: a page through a forward while the app is in the background, stopped from the notification with the app locked, and without the permission for notifications.
  - 2026-12-28, emulator with Android 14: a page through a forward right after leaving the app and more than five minutes later; stopped from the notification with the app locked, which closed the port and left the app locked. Without the permission for notifications is not tried yet.
- [x] 4.12 Keep the link between the app and its own service when the system freezes the app. In-process test in `embedded`: the clock jumps by ten minutes under both ends. On the emulator: `am freeze` for longer than the liveness timeout, then connect to a host.
  - 2026-12-28, emulator with Android 14: frozen for a minute with a terminal open, the app connected again by itself on return and took input. Before the change the service was gone.

## 5. Compact layout and input

- [x] 5.1 Show one terminal or chat of the shared workspace with a list of hosts, Screens and panes; remove the prototype's session worker. UI tests: every kind of pane is listed, showing each one leaves the recorded operations empty, a viewer pane names its limit.
- [x] 5.2 Switch by the window's size and keep connections, focus and the unsent chat text. UI tests in both directions with a draft and with another terminal chosen while narrow, at 915 by 412 pixels. On the emulator with the software keyboard open on a tablet, since GPUI's test window offers no public way to open one.
- [ ] 5.3 Dead keys, AltGr and the cases of 1.2 in the backend's key map. Unit tests for each layout, run on the emulator as `packaging/android/README.md` describes; update `SPLITTY-PATCH.md`.
- [ ] 5.4 Key row for both layouts with modifiers for one key. Extend the unit tests of the armed modifiers with the software and the hardware keyboard; UI test for a tap that opens the keyboard again.
- [x] 5.5 Create, rename and close Screens and terminals from the compact layout, with the desktop's confirmations. UI test for closing a terminal with a running program.
- [x] 5.6 Agent chat in the compact layout. UI test for the switch between terminal and chat and for a message that goes to the shown terminal's agent.
- [x] 5.7 Draw the symbols and emoji that terminal programs use. The backend loads a fixed list of system fonts without the symbol fonts, and it cannot draw the emoji font of Android 13 and later, so characters such as `⏵` appear as empty boxes. Verify with a test on the emulator that `⏵ ✔ ✳ ● ⎿ 🚀` each have a glyph, and with a screenshot.

## 6. Build

- [x] 6.1 Compile the app for Android in CI, with a cached terminal library. Verify that a compile error in Android-only code fails the job.
- [x] 6.2 Sign the APK with a key from the environment in `packaging/android/sign.sh`, apart from the build, and with a debug key only if asked to. Verify with `apksigner verify --print-certs` and that a missing key ends it with a clear message.
- [ ] 6.3 Write the user guide (first connection, password and key, both layouts, known limits) in `docs/guide.md`, and bring `packaging/android/README.md` and `docs/development.md` up to date. Verify by following the build steps in a fresh checkout.
- [ ] 6.4 Publish the APK of a release tag to the prerelease `android-preview` from `.github/workflows/android.yml`. Verify with a run started by hand and with the first tag: an installed preview is updated by the next one, a failed build leaves the release of the same tag alone, and the latest release stays the desktop one.

## 7. Completion

- [ ] 7.1 Go through every scenario of the four specs on a device, tablet and phone width, and record the result per scenario.
- [ ] 7.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - 2026-12-28, scope: the merge onto v0.7.14, the user-bound key, the lock and the workflows. The reviewer did not build the change and is of another model family. Probe: the publication script with a stand-in for `gh`; expected the newer version to stay, observed that an older run replaced it. Findings, all fixed: confirmations and dialogs above the lock; a login with a key still released while locked; forwards on network addresses; a declined login asked for again by a forward; unreadable host key pins taken for none; an answer taken for a later question; the signing key within reach of build dependencies; an older preview over a newer one. The rechecks found and closed: a cancelled login that kept waiting for the user, the same for its end, and a repeated question after a declined login, on Android before 11 and by a reconnect already under way. The last recheck left no blocker. Second scope of the same day: the link to a frozen app's own service and the notification of the forwards. Findings, all fixed: a host's name in the notification of a locked app; forwards left open by a stop the service refused, also while they were opening or when it was asked for twice; saved forwards of another host ended with them; a refused start of the foreground service that was not tried again; a notification that came back after its activity had ended. The correction for a stop asked for twice came after the last recheck and has a view test. No desktop behavior was found lost in the merge. Stays open until the remaining tasks are done and reviewed.
  - Release integration recheck on 2026-12-29. A non-builder from a different model family (Claude) reviewed the merge with desktop daemon support and the viewer changes, including the connector resolutions and the signing workflow. The chosen probes ran three client tests (embedded remote-only service, invalid local daemon entry and remote-only startup) and ten GPUI tests for host navigation, confirmation, reconnection, remote-only UI and opaque popovers. All passed. Local screens remain unavailable in the app, while SSH hosts use the app connector. The desktop offer waits for a click. Declined authentication is not retried. The lead also verified the server's own-daemon tests, the real no-SSH daemon lifecycle case and mobile SSH integration tests. Moved a Unix-only test guard back to the test that requires it and used a readable machine name in handshake errors. The preview remains experimental. Device validation and the remaining mobile tasks stay open.
- [ ] 7.3 Full check before the merge as in AGENTS.md: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, the Linux packages if `packaging/linux/native` was touched, `openspec validate --specs`, and the Android build.
