# Tasks

## 1. The service names the hosts

- [ ] 1.1 The hub remembers from the writes which hosts are open, and answers with `lostHosts` after a loss. The file stays as it is. Test (unit, `hub/mod.rs`): open, closed and forgotten hosts, two losses in a row, a quit, and the stored file.
- [ ] 1.2 The private helper hands the hosts on after a loss, drops them after a quit or the wait, and waits for them without a Screen. Test (in-process, `lifetime.rs`): each of these.
- [ ] 1.3 The list is written under the file lock that all services with one configuration share, and the note of the open hosts waits for no access to the file. Test (unit, `hub/mod.rs`): a write while another service holds the lock, and a read of a file that comes slowly.
- [ ] 1.4 The relay takes a helper that ends first for an orderly end. Test (in-process, `handoff.rs`): one that ends while bytes for it are on their way.

## 2. The client connects them

- [ ] 2.1 The client writes each host that it opens at least once, and reads `lostHosts`. Test (unit, `crates/splitty-client-core/src/hub/remembered.rs`, with the scripted service): the first write of an unchanged host and no second one, and an answer with a name that is no target.
- [ ] 2.2 The worker connects the hosts that the service or its own start names, once, and no others. Test (in-process, `crates/splitty-client-core/src/native_workspace`, with a service whose hosts cannot be reached): hosts of each kind, one that is only remembered, and one that the directory no longer has.
- [ ] 2.3 Hosts for which there is no place yet follow the others, and all of them have the order of the list. Test: more hosts than may be opened at once (in-process, with 2.2), one that waits while another is on its way, is forgotten meanwhile, or gets no place, and two of which the second answers first (unit, `remote/tests.rs`). Test (view, `file_transfer.rs`): the notice names Hosts only where the host is listed.

## 3. Starting again

- [ ] 3.1 The option `--reconnect-host`, and its use when the application starts again. Test (unit, `startup.rs`): the options of the next launch, with hosts that were open, with none, and before there was a service. Test (unit, `workspace/window/tests.rs`, and in-process, `native_workspace`): the hosts that were open, and lost ones that are not back because the worker had not come to them, they were waiting or being connected, or did not answer. Test (view, `windows_tests.rs`): one start for all windows with the hosts of all of them.

## 4. Documents

- [ ] 4.1 `docs/protocol.ts` (`lostHosts`), `docs/architecture.md`, `docs/remote.md`, `docs/desktop-handoff.md`, the help text of the application, `openspec/open-decisions.md` (HRC-1, HRC-2).

## 5. Trials

- [ ] 5.1 Linux, real windows on a display of their own, with an SSH server of its own: after a kill of the application the next launch has the host's Screen with the same shell, one that was closed before stays closed, and after a quit nothing connects.
- [ ] 5.2 Windows with WSL, on a desktop of its own: the same after a kill, and "Restart Splitty" with the helper gone.

## 6. Review

- [ ] 6.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.

## 7. Completion

- [ ] 7.1 Full check as in AGENTS.md, with the view tests, and `openspec validate --specs`.
