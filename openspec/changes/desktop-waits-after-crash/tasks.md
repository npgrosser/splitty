# Tasks

## 1. The application says that it quits

- [x] 1.1 The application's end of the helper connection writes `closed` before it ends it, within the known limit where the helper stands still. Test (unit, `crates/splitty-remote/src/owner.rs`, with the scripted helper): the word arrives before the end of the input at a quit and not at an ordinary close, and a helper that does not read delays a quit no longer than before.
- [x] 1.2 The worker says it after a stop or an approved close, and not after a failure of its own. Test (unit, `crates/splitty-client-core`, with a scripted helper): each of these ends, and that of an application that fails.
- [x] 1.3 The application stops and joins its worker also where the system ends it (Dock, signing out), and says nothing where the display or its window has failed. The view tests cannot end the platform's application, so 4.1 and 4.2 show both. On macOS only the type check has run.

## 2. The desktop waits

- [x] 2.1 The owner connection reports whether the application has quit, and the helper keeps everything for two minutes otherwise. Test (unit, `lifetime.rs`): the rules for a quit, a loss, a second loss after a short and after a longer stay, and a take-over that fails.
- [x] 2.2 Test (in-process, `lifetime.rs`, with real PTYs and a short wait): a loss leaves both Screens, a take-over within the time gets them, the end of the time closes only the one that is not kept, a desktop without Screens does not wait, and hosts that hold up the end of the lost application keep neither the next one away nor its hosts.
- [x] 2.3 A launch asks the desktops first that wait for a lost application. Test (smoke, `tests/screen_handoff.rs`, since only separate helpers and launchers meet in the private directory): two desktops, the one with the lower identity left with a kept Screen, the other one after a crash.
- [x] 2.4 Extend the smoke tests of the launcher's death (`tests/screen_handoff.rs`): private shells return with an ordinary launch, the broker does not offer them meanwhile, and a quit ends them at once.

## 3. Documents

- [x] 3.1 `docs/architecture.md` (Server Modes, desktop helper), `docs/desktop-handoff.md`, `openspec/open-decisions.md` (DWC-1 to DWC-3).

## 4. Trials

- [x] 4.1 Linux, real windows on a display of their own: the application is killed with two Screens, one with a viewer, and started again. The same shells and the viewer are there. After a quit nothing is left. After the end of the display everything is. Result (2026-12-26): after SIGKILL to the application the helper, both shells and a running program went on, and the next start had the same processes, the page in its tab and working input. A quit ended everything within a second, also with a connected host whose link had been frozen. With nobody coming back the private Screen ended after 122 seconds and the kept one stayed. With the X server ended the terminals went on, and the application had them on a new display; before the correction (5.1) they ended after half a second.
- [x] 4.2 Windows with WSL, on a desktop of its own: the same through `wsl.exe`, once with the application killed and once with its bridge killed and "Restart Splitty". The end by the system (`WM_ENDSESSION`) leaves nothing that is not kept. Result (2026-12-26): the same two shells after the application had been killed, and again after its bridge had been killed and "Restart Splitty". Closing the window and `WM_ENDSESSION` ended the private Screen at once and left the kept one, and the next start had that again (three times in a row). A build whose end by the system said nothing left both for the two minutes. One start failed with "native handshake timed out" and offered "Try again", because the kernel of WSL had no contiguous memory for a new connection from Windows at that moment (`hvs_probe`, order 7), which concerns every such start.
- [x] 4.3 Mixed versions: the released application with the new helper, and the new application with the released helper. Result (2026-12-26): both with the released 0.7.4, whose helper refuses the first claim of a launch and takes the second. A private terminal of the new helper outlives the released application by the wait and returns with the new one.

## 5. Review

- [x] 5.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - Reviewer: a fresh session of a model from another family, which did not build the change. Scope: `main..94d6f532`, then the corrections up to `24ce5392`.
  - Probes: the tests of the owner connection, of the worker's end and of the lifetime rules, the loop of the helper over transports in memory, two mutations of its own (both noticed), a failed take-over, four blocked hosts, and a delayed loss. Unix sockets were not available to it, so the tests that need them ran outside.
  - 1 (high), a failure of the display on Linux counted as a quit: reproduced with a real window, fixed. The application now tells a failure from a quit.
  - 2 (high), the two minutes are not the limit for shared ports with kept Screens: known behavior of `remote-screens`, the design said it wrongly. Text corrected.
  - 3 (medium), a take-over that fails and job grants change which desktop a launch gets: fixed. A claim that only waiting desktops accept replaces the time on the directory.
  - 4 (medium), hosts of the lost application take the places for those of the next one: fixed. Each application has its own limits.
  - 5 (medium), the test of the take-over does not know the time that a launch has: fixed for everything that waits for the old hosts, since they are held until the take-over is done, and for delays from 450 ms. A shorter delay of another kind would pass. Accepted, a launch in that moment begins with a fresh desktop by design, and the next one gets the old desktop.
  - 6 (medium), the time was written through an unverified path: gone with 3.
  - 7 (low), a failed smoke test leaves a helper: fixed.
  - Recheck: 1 to 4, 6 and 7 resolved, 5 as above, no new defect. It found a fixture of the view tests that lacked the new field, which has been added.
  - Each correction was taken out once, and a test noticed it.

## 6. Completion

- [x] 6.1 Full check as in AGENTS.md, with the view tests, and `openspec validate --specs`. Result (2026-12-26): everything passed, and the type check of the desktop application for macOS as well.
