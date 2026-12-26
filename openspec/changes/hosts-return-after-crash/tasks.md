# Tasks

## 1. The service names the hosts

- [x] 1.1 The hub remembers from the writes which hosts are open, and answers with `lostHosts` after a loss. The file stays as it is. Test (unit, `hub/mod.rs`): open, closed and forgotten hosts, two losses in a row, a quit, and the stored file.
- [x] 1.2 The private helper hands the hosts on after a loss, drops them after a quit or the wait, and waits for them without a Screen. Test (in-process, `lifetime.rs`): each of these.
- [x] 1.3 The list is written under the file lock that all services with one configuration share, and the note of the open hosts waits for no access to the file. Test (unit, `hub/mod.rs`): a write while another service holds the lock, and a read of a file that comes slowly.
- [x] 1.4 The relay takes a helper that ends first for an orderly end. Test (in-process, `handoff.rs`): one that ends while bytes for it are on their way.

## 2. The client connects them

- [x] 2.1 The client writes each host that it opens at least once, and reads `lostHosts`. Test (unit, `crates/splitty-client-core/src/hub/remembered.rs`, with the scripted service): the first write of an unchanged host and no second one, and an answer with a name that is no target.
- [x] 2.2 The worker connects the hosts that the service or its own start names, once, and no others. Test (in-process, `crates/splitty-client-core/src/native_workspace`, with a service whose hosts cannot be reached): hosts of each kind, one that is only remembered, and one that the directory no longer has.
- [x] 2.3 Hosts for which there is no place yet follow the others, and all of them have the order of the list. Test: more hosts than may be opened at once (in-process, with 2.2), one that waits while another is on its way, is forgotten meanwhile, or gets no place, and two of which the second answers first (unit, `remote/tests.rs`). Test (view, `file_transfer.rs`): the notice names Hosts only where the host is listed.

## 3. Starting again

- [x] 3.1 The option `--reconnect-host`, and its use when the application starts again. Test (unit, `startup.rs`): the options of the next launch, with hosts that were open, with none, and before there was a service. Test (unit, `workspace/window/tests.rs`, and in-process, `native_workspace`): the hosts that were open, and lost ones that are not back because the worker had not come to them, they were waiting or being connected, or did not answer. Test (view, `windows_tests.rs`): one start for all windows with the hosts of all of them.

## 4. Documents

- [x] 4.1 `docs/protocol.ts` (`lostHosts`), `docs/architecture.md`, `docs/remote.md`, `docs/desktop-handoff.md`, the help text of the application, `openspec/open-decisions.md` (HRC-1, HRC-2).

## 5. Trials

- [x] 5.1 Linux, real windows on a display of their own, with an SSH server of its own: after a kill of the application the next launch has the host's Screen with the same shell, one that was closed before stays closed, and after a quit nothing connects. Result (2026-12-26): after SIGKILL to the application the next launch had the host about a second after its window, with the same shell and its running program. A host that had been closed stayed closed and was offered. With six hosts and three kills in a row all of them returned, in the same order each time. With the helper gone, "Restart Splitty" passed on exactly the hosts that were open, without one that had been closed after its return. It passed on all five also where the helper ended 0 to 400 ms after the first SSH process, before any of them was back. After a quit nothing connected and no process was left. Quits ended with exit code 0, 31 of 31 without a host and 15 of 15 with connected ones. Before the correction (1.4) it was 1 for 3 of 15.
- [x] 5.2 Windows with WSL, on a desktop of its own: the same after a kill, and "Restart Splitty" with the helper gone. Result (2026-12-26): after a kill the next launch had the same local shell and all six hosts, in the same order. With the helper in WSL gone, "Restart Splitty" passed on all six, and they returned. After a quit no process was left on either side, and the next start connected nothing.

## 6. Review

- [x] 6.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - Reviewer: a fresh session of a model from another family, which did not build the change. Scope: the change up to "take a helper that ends first for an orderly quit", then the corrections in "bring back every host and none that was closed".
  - Probes: five lost hosts at one start, two services with one directory, a write that arrives after the quit, a host that another desktop puts back, a list that is read slowly, a waiting host that the directory loses, and a host's connection that ends before that of the service, besides two mutations of its own (both noticed). Unix sockets were not available to it, so the tests that need them ran outside.
  - 1 (high), a fifth host was dropped without a word: seen in a trial as well, fixed. The others wait for a place.
  - 2 (high), services with one configuration undo each other's writes: older than this change, which made it more likely. Fixed with the file lock.
  - 3 (high), a write that arrives after the quit counts as an open host: unlikely, fixed. It is ignored until the next application is there.
  - 4 (medium), a host that was closed and is opened again is not written: fixed.
  - 5 (medium), the options of the start bring back a host that was closed since: fixed. The list is settled when the service ends.
  - 6 (medium), a slow write of the list keeps a launch away from its desktop: fixed with a lock of its own.
  - 7 (medium), a host that the directory no longer has is skipped without a word: fixed, there is a notice.
  - Recheck: 2 to 4 resolved, the others in part, each with a sequence that it reproduced. A host was given up although another one was about to leave its place, one that the directory lost while it waited vanished, one that was being connected when the service ended was not passed on, and the note was still locked while the list was read. The first three had one cause, since several places decided what becomes of a host by the state of its connection. Now there is one queue with one place that decides, and a host counts as lost until it has Screens again. That is covered by tests and trials, not by a third round of review.
  - Seen in the trials and fixed besides: hosts that return together came in the order in which they answered.
  - Each correction was taken out once (28 places in all), and a test noticed it.

## 7. Completion

- [x] 7.1 Full check as in AGENTS.md, with the view tests, and `openspec validate --specs`. Result (2026-12-26): everything passed, and the type check of the desktop application for macOS as well. The first full run found a test of this change that depended on the order of JSON fields, which another package of the workspace changes. A test that is not part of this change failed once with a busy file and passed in the second run (backlog).
