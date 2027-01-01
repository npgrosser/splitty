# Tasks

## 1. Service

- [ ] 1.1 Write a file with its version: compare, replace in one step or write in place, keep permissions and links. Unit tests over a temporary folder cover a saved file, a changed one, a link, hard links, a folder that takes no new file, a full or failing write, a FIFO and no temporary file left behind.
- [ ] 1.2 `viewer.write` on the session connection with its codes, `create`, `browse` and `viewer-write-v1`. In-process tests cover both forms, a wrong pane, a name that leads elsewhere, the size and the control socket.
- [ ] 1.3 `docs/protocol.ts` and the lists of operations.

## 2. Client library

- [ ] 2.1 The request with its answer, one at a time for a pane, and the gate for the capability. Unit tests cover line ends, the byte order mark, a lost connection and an answer to an earlier request.

## 3. Native app

- [ ] 3.1 The edit mode: the field, *Save*, *Done*, the keys, unsaved marks in pane, tab and drawer. View tests cover a saved change, a file that is no text, and a service without the capability.
- [ ] 3.2 The file changes meanwhile, and a refused save. View tests cover both choices.
- [ ] 3.3 Ask before unsaved changes are lost: pane, Screen, window. View tests cover each, and a draft that outlasts a lost connection and another tab.
- [ ] 3.4 A new file in a folder. A view test covers the name that exists.
- [ ] 3.5 Try it on Windows with a file in WSL and on a host.

## 4. Documents

- [ ] 4.1 `docs/guide.md`, `docs/keyboard.md`, `SECURITY.md`, `docs/architecture.md`, `docs/native-ui-handoff.md`, `architecture/*.c4`.

## 5. Completion

- [ ] 5.1 Independent review by a non-builder from a different model family.
- [ ] 5.2 `scripts/check.py`.
