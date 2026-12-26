# Tasks

## 1. The application says that it quits

- [ ] 1.1 The application's end of the helper connection writes `closed` before it ends it, within the known limit where the helper stands still. Test (unit, `crates/splitty-remote/src/owner.rs`, with the scripted helper): the word arrives before the end of the input at a quit and not at an ordinary close, and a helper that does not read delays a quit no longer than before.
- [ ] 1.2 The worker says it after a stop or an approved close, and not after a failure of its own. Test (unit, `crates/splitty-client-core`, with a scripted helper): each of these ends, and that of an application that fails.
- [ ] 1.3 The application stops and joins its worker also where the system ends it (Dock, signing out), and says nothing where the display or its window has failed. The view tests cannot end the platform's application, so 4.1 and 4.2 show both.

## 2. The desktop waits

- [ ] 2.1 The owner connection reports whether the application has quit, and the helper keeps everything for two minutes otherwise. Test (unit, `lifetime.rs`): the rules for a quit, a loss, a second loss after a short and after a longer stay, and a take-over that fails.
- [ ] 2.2 Test (in-process, `lifetime.rs`, with real PTYs and a short wait): a loss leaves both Screens, a take-over within the time gets them, the end of the time closes only the one that is not kept, a desktop without Screens does not wait, and hosts that hold up the end of the lost application keep neither the next one away nor its hosts.
- [ ] 2.3 A launch asks the desktops first that wait for a lost application. Test (smoke, `tests/screen_handoff.rs`, since only separate helpers and launchers meet in the private directory): two desktops, the one with the lower identity left with a kept Screen, the other one after a crash.
- [ ] 2.4 Extend the smoke tests of the launcher's death (`tests/screen_handoff.rs`): private shells return with an ordinary launch, the broker does not offer them meanwhile, and a quit ends them at once.

## 3. Documents

- [ ] 3.1 `docs/architecture.md` (Server Modes, desktop helper), `docs/desktop-handoff.md`, `openspec/open-decisions.md` (DWC-1 to DWC-3).

## 4. Trials

- [ ] 4.1 Linux, real windows on a display of their own: the application is killed with two Screens, one with a viewer, and started again. The same shells and the viewer are there. After a quit nothing is left. After the end of the display everything is.
- [ ] 4.2 Windows with WSL, on a desktop of its own: the same through `wsl.exe`, once with the application killed and once with its bridge killed and "Restart Splitty". The end by the system (`WM_ENDSESSION`) leaves nothing that is not kept.
- [ ] 4.3 Mixed versions: the released application with the new helper, and the new application with the released helper.

## 5. Review

- [ ] 5.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.

## 6. Completion

- [ ] 6.1 Full check as in AGENTS.md, with the view tests, and `openspec validate --specs`.
