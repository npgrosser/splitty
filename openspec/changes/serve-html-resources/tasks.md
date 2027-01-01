# Tasks

## 1. Protocol and service

- [x] 1.1 `htmlAssets.file` and `viewer-html-assets-v2`. Resolve references in one place for the service and the client. Unit: references and addresses, also encoded ones and ones that leave the grant.
- [x] 1.2 The service reads a single resource in versioned chunks. Extend the in-process test of the supplement: types, escapes, links, sizes, `maxBytes`, `ifVersion`, a changed document, several chunks, and the earlier request unchanged.
- [x] 1.3 The client sends the read and hands over bytes, version or "unchanged". Extend the unit tests of viewer reads and of the capability gate.

## 2. Desktop app

- [x] 2.1 The engines answer for the document's files. Unit: which address gets what, and the policy. Real engine (`tests/web_view.rs`): a document in a subfolder with a policy of its own, a script, a stylesheet with a font and an image beside its folder, a missing file, no fetching.
- [x] 2.2 The window reads file by file and hands them over with the unchanged text. In-process view tests: a report with 13 images, stylesheet resources, the limits, a refused file, a late answer after revoking, a new version that transfers nothing again, an older host.
- [x] 2.3 The pane names what is missing and why. In-process view test.
- [x] 2.4 `docs/protocol.ts`, `docs/files-and-editors.md`, `docs/architecture.md`, `architecture/*.c4`, `openspec/open-decisions.md` and the backlog entry that this resolves.

## 3. Verification

- [x] 3.1 The report of the first scenario in the real engine on Windows.
  - 2027-01-01, WebView2: a report with 13 PNG files of 8 MB in all, used 16 times, and a policy of its own that admits `'self'` for images. All appeared. `tests/web_view.rs` passed with the new document and the hostile one. The macOS code was type-checked against its target; its engine was not available.
- [x] 3.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - Independent review by a model of another family (Codex) without a role in the implementation, of the uncommitted change on base 22bd8cb5, 2027-01-01.
  - The reviewer chose four probes and reproduced four blockers, all corrected: a folder named like `normal.js#1` decided the type of a file below it, so that a text file was returned; files of interrupted versions added up beyond 32 MiB; a finished transfer left the connection's accounting before the window had taken it; a transfer that had begun asked for further chunks after revocation.
  - Fixed alongside: files of hidden documents that do not run are released, all missing files are listed, the macOS handler sends nothing for a cancelled task. To the backlog: rare named entities in filenames, and a document that moves its address to another folder before an edit.
  - Focused recheck by the same reviewer: all four fixed, 28 focused tests passed, no new blocker.
- [x] 3.3 Full check before the merge as listed in AGENTS.md under Checks.
  - 2027-01-01, rebased on main: format, specs, Clippy and 3474 tests passed. The architecture check missed the new relationship, which was added, and passed then. Two tests listed as flaky under load (`hub_tests::pending_failed_…`, `hub_tests::passive_directory_…`) ran out of time and passed when repeated alone.
