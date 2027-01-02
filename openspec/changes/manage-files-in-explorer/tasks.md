# Tasks

## 1. Protocol and service

- [x] 1.1 A rename that replaces nothing, with a look before it where the file system has no exclusive one. Unit tests over a temporary folder cover a taken name, a folder, a link and a name that differs only in case.
- [x] 1.2 `viewer.files` with its answer and `viewer-files-v1`, in one line with the writes of the connection. In-process tests cover several entries with one refused, a folder into itself, a link, another file system, a pane of a file, a name that leads elsewhere and the control socket.
- [x] 1.3 `docs/protocol.ts` and the lists of operations.

## 2. Client library

- [x] 2.1 The request with its answer on a channel of its own, for a host only where the local service passes it on. In-process tests against a real service, and one over the remote path.

## 3. Native app

- [x] 3.1 Choose several entries, and the context menu. View tests cover what the menu is about and an older service; unit tests cover ranges and a refresh.
- [x] 3.2 Move by dragging, with the folder that opens and *Undo*. View tests cover each, a folder onto itself and an entry that cannot go back.
- [x] 3.3 Another name in the row, and a new folder. A view test covers a taken name.
- [x] 3.4 An entry dropped onto a terminal. A view test covers the quoted path.
- [ ] 3.5 Try it on Windows with a folder in WSL and on a host.

## 4. Documents

- [x] 4.1 `docs/files-and-editors.md`, `docs/keyboard.md`, `SECURITY.md`, `docs/architecture.md`, `architecture/*.c4`, `openspec/open-decisions.md`.

## 5. Completion

- [ ] 5.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 5.2 `scripts/check.py`.
