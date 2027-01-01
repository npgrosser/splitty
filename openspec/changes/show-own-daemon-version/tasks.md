# Tasks

## 1. Version and notice

- [x] 1.1 The directory of hosts names the daemon of the own machine with its version, also without Screens, and an older one that this version cannot use. A connection to it makes the service read it again. Extend the unit test of the directory's JSON and the in-process tests of the hub (`hub/own.rs`): without Screens, older and newer with another protocol, an unusable version text, after an update.
- [x] 1.2 The client takes the version over, leaves out a daemon whose version is not valid and compares it with the app. Extend the unit tests of the directory.
- [x] 1.3 The notice, its way to the update, the list of hosts, About and the words of the confirmation. In-process view tests: older, current and unknown, with and without Screens; one notice while connected; the click connects and selects, and nothing is updated before the confirmation; an update that has ended.
- [x] 1.4 Smoke: extend the test of the own daemon by one without Screens. Only the real binary finds it by its record.
- [x] 1.5 `docs/protocol.ts`, `docs/remote.md`, `docs/architecture.md`, `architecture/client-core.c4`, `openspec/open-decisions.md`.

## 2. Verification

- [x] 2.1 With real processes in a directory of its own: a released older daemon without Screens and with a running shell, the notice in the app, the update, the shell afterwards.
  - Linux, the daemon of 0.7.16 and the app of this change. The notice names 0.7.16 at once, also without a Screen, and nothing connects by itself. A click selects Background and connects it. The confirmation names both versions. The daemon ran the new version four seconds later. The shell kept its process and its variables, and the notice was gone.
- [x] 2.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The reviewer is a GPT model and did not build the change, whose builder is a Claude model. It reviewed the whole uncommitted change on Linux, the window by its view tests and by reading.
  - Its own probes ran the built service over its private pipes, with synthetic discovery records and a copied installation of 0.7.16. An older daemon of protocol 99 without `splitty` on PATH. Expected: an update is offered. Observed: none. A replacement that succeeds and a bridge that fails afterwards. Expected: the new version is read. Observed: the old one. A daemon with transport 2. Expected: an update is offered. Observed: a failure without one.
  - By reading it found three more. A second window that follows the notice loses its connection when the first one leaves the list of hosts. The update in the panel of the host lets go of the connection that it needs. The reserved target, typed as an SSH target, reaches the daemon.
  - Lead decisions. Fixed now: all six, each with a test. The first recheck closed four and found a path left in two: from the settings, and a saved SSH host with the name that the daemon has in the window. Both are fixed. The second recheck closed them, repeated the three probes on the built programs without a finding, and found no regression.
- [x] 2.3 Full check before the merge as listed in AGENTS.md under Checks.
  - `scripts/check.py` on Linux, on the state that the second recheck saw: format, specs, architecture tools and clippy passed, and 3445 of 3446 tests. `owned_native_child_pipes_end_only_their_embedded_sessions` ran into its five seconds at a load of 20. It passed in a run of its whole target and four times alone, and is recorded under flaky tests.
