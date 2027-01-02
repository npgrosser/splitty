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
  - So far, on Windows, last with `main` of that moment merged: the build, `drag_out` with a folder in WSL among its cases, `web_view`, the unit tests of the app, and a folder with `build/` and `BUILD` from a stand-in for a host, which showed that Windows denies a file the name of a folder. On Linux, in the app: a folder down and up, and every answer to the question. Open: a mouse in the hand, a real host and macOS.

## 4. Documents

- [x] 4.1 `docs/files-and-editors.md`, `SECURITY.md`, `docs/architecture.md`, `architecture/*.c4`, `openspec/open-decisions.md`.

## 5. Completion

- [x] 5.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The same review as in `manage-files-in-explorer`, at `edf55475`.
  - Its own probes. A file is written anew after the first part of its upload. Expected: one version, or a refusal. Observed: a mixture of both, and a success. Another program saves a promised file before its copy breaks off. Expected: that save stays. Observed: it was removed. Two chosen folders `docs` meet a file that is there, and the answer is *Keep Both*. Expected: a folder for each. Observed: one held everything. A folder gets another name during an upload, which is then cancelled. Expected: nothing is left. Observed: the unfinished file.
  - Lead decisions. Fixed now: these four, an upload that outlived its explorer, a question that did not name every file, and saving on a host through a local service that does not pass it on. Alongside: bounds that held only after everything had been read, a look for the download folder in the window's thread, numbers that made a name too long, names like those of unfinished files, orders that contradict each other, buffers of other programs on Windows, and the receiver in the Windows test.
  - Backlog, all in the [baseline findings](../../../docs/issues/openspec-baseline-findings.md): what an upload leaves when its service is killed, the look at very many entries, and copied files under X11.
  - Rejected: a version that also holds the file's number and the time of its last change, since every new permission would count as a change; the design names the risk. Taking back complete files when a later one fails. A promise that outlives its pane, since the service refuses its reads. A wait for a thread that only makes an object. A failure of the receiving program, which tells it itself.
  - The first recheck, at `7d5ad0d5`, left three open: an upload into a folder that cannot be listed still left its file, two folders of one name still came together, and long names in the question were cut alike. Links had begun to take room in the bound of a transfer, which a correction had caused. The second recheck, at `0dc811de`, closed these on Linux. By reading it found that macOS could still not hold a folder that nobody may list, and by a probe that a file which becomes a folder while a tree is read was listed as a file. Both are corrected in `fix(files): list an entry as what it has become, and hold a closed folder on macOS`; the part for macOS compiles and has not run there.
- [x] 5.2 `scripts/check.py`.
  - The same run as in `manage-files-in-explorer`.
