# Tasks

## 1. Service

- [x] 1.1 Write a file with its version: compare, replace in one step or write in place, keep permissions and links. Unit tests over a temporary folder cover a saved file, a changed one, a link, hard links, a folder that takes no new file, a full or failing write, a FIFO and no temporary file left behind.
- [x] 1.2 `viewer.write` on the session connection with its codes, `create`, `browse` and `viewer-write-v1`. In-process tests cover both forms, a wrong pane, a name that leads elsewhere, the size and the control socket.
- [x] 1.3 `docs/protocol.ts` and the lists of operations.

## 2. Client library

- [x] 2.1 The request with its answer and the gate for the capability. Unit tests cover line ends, the byte order mark and an answer to another request.

## 3. Native app

- [x] 3.1 The edit mode: the field, *Save*, *View*, the keys, unsaved marks in pane, tab and drawer. View tests cover a saved change, a file that is no text, and a service without the capability.
- [x] 3.2 The file changes meanwhile, and a refused save. View tests cover both choices.
- [x] 3.3 Ask before unsaved changes are lost: pane, Screen, application. View tests cover each, a save without an answer, and a draft whose pane has gone.
- [x] 3.4 A new file in a folder. A view test covers the name that exists.
- [ ] 3.5 Try it on Windows with a file in WSL and on a host.

## 4. Documents

- [x] 4.1 `docs/files-and-editors.md`, `docs/keyboard.md`, `SECURITY.md`, `docs/architecture.md`, `architecture/server.c4`.

## 5. Completion

- [x] 5.1 Independent review by a non-builder from a different model family.
  A GPT model read the whole change, then the corrections three times, and probed the end of the service while a question is open (expected: the question stays; observed: the application ended). Corrected: that end, a draft that was lost when its file was no text any more, an undo during a save, a choice made for an older version, a save over a name that leads elsewhere by then, access lists of a folder, an answer that reached the wrong window, several saves at once, and text that was written after the question. Kept: who may write a file together with its group can change it at any time, so a save guards against that only in part.
- [ ] 5.2 `scripts/check.py`.
