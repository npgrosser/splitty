# Tasks

## 1. Protocol and service

- [x] 1.1 `viewer.read` with `tree` and `viewer-trees-v1`. In-process tests cover links, special files, folders that cannot be read, both bounds and several chunks.
- [x] 1.2 `exact` and `code` of an upload, and `upload-exact-v1`. Unit tests cover a name as it is, a free one, a replaced version, one that has changed, the permissions and what an interruption leaves. An in-process test covers the codes.
- [x] 1.3 `docs/protocol.ts`.

## 2. Client library

- [x] 2.1 `splitty_client_core::transfers`: names for this computer, the walk, the look at what is there, both jobs. Unit tests cover names and links; in-process tests against a real service cover a folder both ways, every decision, a file that changes meanwhile and a cancelled job on both sides.

## 3. Native app

- [x] 3.1 Download from the menu. A view test covers a folder with what was left out.
- [x] 3.2 Upload by a drop, the clipboard and a dialog, with the question about files that are there, the progress and *Cancel*. View tests cover the folder under the pointer, every answer, a lost connection and an older service.
- [x] 3.3 Drag entries out of the window. Unit tests cover what a promise keeps and a copy that the user gives up. `tests/drag_out.rs` drags files out of a real window into Explorer and into a program that reads them within its drop, on a desktop that nobody sees, in place of an in-process test because the other side is another process.
- [ ] 3.4 Try it on Windows with a folder in WSL and on a host, and the drag out on macOS. With a mouse in the hand: out of the window, back into it, Escape, and how the pointer looks.

## 4. Documents

- [x] 4.1 `docs/files-and-editors.md`, `SECURITY.md`, `docs/architecture.md`, `architecture/*.c4`, `openspec/open-decisions.md`.

## 5. Completion

- [ ] 5.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 5.2 `scripts/check.py`.
