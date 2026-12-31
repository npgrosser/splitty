# Tasks

## 1. Comparison

- [x] 1.1 Define the request, statuses and checked paths. Compare a file and a folder with the last commit through the isolated Git calls, with bounded output and a version that needs no Git to confirm. Unit tests of paths and marks, in-process test of the service over a real repository: staged, unstaged, new, deleted, ignored and conflicted files, literal names, versions, limits and refused requests.
- [x] 1.2 Read changes beside the document in the client, only with the capability. Unit test of the gate, in-process test of three reads of one pane at once and of an unchanged answer.

## 2. Desktop

- [x] 2.1 Mark source lines and offer the changes as a third view with comments on the file. Unit test of the line marks, view tests of a file, its new versions, late answers, a commit and an older service.
- [x] 2.2 Mark the explorer's entries and list the changed files, deleted ones included. View tests of marks, preview, refresh, failures and folders outside a repository.
- [x] 2.3 Update `architecture/*.c4`, `docs/architecture.md`, `docs/protocol.ts` and the user guide.

## 3. Verification

- [x] 3.1 In-process test that filters, diff drivers and monitors stay unused for file and folder changes.
- [x] 3.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [x] 3.3 Before merge run the checks of AGENTS.md: formatting, strict workspace Clippy, workspace tests with the architecture check, GPUI tests with ui-test-support and OpenSpec validation.

## Verification notes

- Independent review of the integrated staged change on `545d9f1f` by a GPT model, a different family from the builder and without a part in building. Its own probes ran the staged comparison on disposable repositories: a conditional read after `chmod +x`, an unresolved conflict after a checkout of ours, a file taken out of the index and ignored, and a deleted child below a replacement file. Expected were a mode change, a conflict, a readable file and a removal patch. Observed were unchanged, unchanged, deleted and `unreadable`. A fifth probe showed that four pending comparisons made a document read `busy`.
- Lead decisions. All findings were fixed now, each with a test that covers it. Comparisons have places of their own per connection and process and charge less. The stamp includes the file mode. A conflict keeps its status without a patch. A file that only left the index is not deleted, and the ordinary listing always opens its files. A path below what is no folder counts as absent. The three window findings failed in new view tests first: numbers of an earlier diff led to lines of the next version, a preview written on before its comparison waited forever, and a stale mark blocked a file.
- Focused rechecks. Five findings passed. A failed reread of a preview still left the window waiting. The cause was that waiting meant only that nothing was known. One condition now decides both asking and waiting. The reviewer found no remaining waiting state and approved.
- The views were rendered headless to images from fixture data, wide and narrow: marks, unified diff, the marked folder and the list of changed files. The app itself was not run against a live service or an SSH host.
- A changed submodule in the list of changed files cannot be entered from there. See [Bugs and gaps](../../../docs/issues/openspec-baseline-findings.md#bugs-and-gaps).
- Formatting, strict Clippy for all workspace targets, all 902 GPUI tests with ui-test-support, the architecture check, this change and all 25 specs passed. The workspace run on a heavily loaded machine failed in `failed_setup_preserves_ssh_diagnostics_after_cleanup` and `remote_bridge_relays_native_bytes_and_detaches_without_ending_host_sessions`, both listed under [Flaky tests](../../../docs/issues/openspec-baseline-findings.md#flaky-tests), and a repetition in two port forwarding tests that had passed before. The complete suites of both crates then passed, the server's with six threads.
