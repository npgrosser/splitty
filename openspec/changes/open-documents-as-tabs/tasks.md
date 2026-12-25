# Tasks

## 1. Where a document goes

- [x] 1.1 `mux/reducer.rs`: an op without `newPaneId` joins the first viewer pane of the terminal that stands in another slot, for every placement. Otherwise `tab` goes to the terminal's slot and a direction splits.
- [x] 1.2 `mux/reducer.rs`: a viewer pane that leaves its slot as the active pane gives way to its origin.
- [x] 1.3 `cli/viewer.rs`, `cli/review.rs`, `main.rs`: `tab` by default, `--split` for `right`, `--tab` still accepted.
- [x] 1.4 Unit, beside the tests of `open_viewer` in `mux/reducer.rs` and extending those of the command in `cli/viewer.rs`, `cli/review.rs` and `main.rs`: a tab in the terminal's own group, a group elsewhere for every placement, a split beside a terminal whose documents are its own tabs, and every way out of a group.

## 2. In front

- [x] 2.1 `workspace/arrivals.rs` (`splitty-client-core`): a viewer pane that is new or has a higher revision, and that its slot has as the active pane, becomes the tab that the window shows, except in front of what is in use.
- [x] 2.2 `presence.rs`: the pane in which somebody writes. The window notes it with each key, the worker reads it when a snapshot arrives.
- [x] 2.3 `catalog/refresh.rs`: the wait for a review comes with a collected state of a host's Screens too.
- [x] 2.4 `splitty-gpui`: the mark of a waiting document on its tab and in the drawer, the way back after a review, and the version that a review is about when it was asked for before the first read.
- [x] 2.5 Unit (`arrivals`, `presence`, `refresh`); in-process (`native_workspace/source.rs` with the embedded service): the whole way of a document, beside a line that is written and after it; view tests: the mark and the click that takes it away, a review that is answered, a review before the first read.

- [x] 2.6 `workspace/shell_profiles.rs`: the menu for a new tab with a shell or an agent starts from the terminal behind a document. Unit (`arrivals`) for the terminal of a group, view test beside the one of the menu.

## 3. Documents

- [x] 3.1 `docs/files-and-editors.md`, `docs/architecture.md`, `docs/guide.md`, `docs/install.md`, `cli/agent_guide.md`, `openspec/open-decisions.md` (ODT-1 to ODT-3), `docs/issues/openspec-baseline-findings.md` (the review before the first read is fixed).
- [x] 3.2 Trial in the real window, recorded here: a document from a terminal and from a chat, a second one, one while a line is written, a dragged group, a review with its answer, on this computer and on a host.
  - Linux window, a host over SSH: `splitty open` in a terminal showed the file at once as a tab in front of it. A second file that came while a line was being typed stayed behind with a dot on its tab and in the drawer, and the line kept every key. Choosing the tab took the dot away; closing it showed the terminal again. `splitty review` brought its document forward, and Approve brought the terminal back. After a document had been dragged beside the terminal, further ones opened there, and the terminal kept the keyboard.
  - Agents shown as chats: a document of the agent on the left covered its chat, while the message being typed on the right kept the keyboard. A document of the agent in use waited while its message was typed, and one of an agent in a hidden tab waited too. With several tabs in the bar their dots were out of view; the bar now scrolls to a document that has come to wait.
  - This computer: `splitty open` showed the file as a tab in front of the terminal.

## 4. Completion

- [x] 4.1 Independent review by a non-builder from a different model family, with the lead's decisions and one recheck of confirmed blockers.
  - Review (2026-12-25): GPT-6.3 Astra, effort high, of another model family than the builder. Revision 552875ce. It read the change against `main` and wrote its own probes for the reducer, the client model and the view. Verdict: changes required, eight findings, six of them reproduced. No change of a message or of stored data, and no document that comes forward only because its Screen has a new revision. Not covered: mixed versions as real processes.
  - Decision of the lead: all eight are corrected in this change, each with a test that failed before.

  | Finding | Severity | Correction |
  | --- | --- | --- |
  | 1. A late answer to a review takes the keyboard from another terminal | high | the worker brings the terminal back, the keyboard follows only from the document |
  | 2. Closing a document gives the keyboard to another group | high | it stays in its group |
  | 3. A remark is written, and another pane counts as written in; the palette loses the keyboard to a document that arrives | high | the fields for remarks select their pane, the palette and panels with a field keep the keyboard |
  | 4. A change of the file during the first read is missing in the review | high | a read that failed for that reason counts |
  | 5. A waiting document loses its mark on another Screen | medium | the mark goes along |
  | 6. A document that is in front only because it is first gives way to the wrong tab | medium | the first tab counts as the active one |
  | 7. Delete does not count as writing | medium | it does |
  | 8. A test of the control router expected the old default | medium | adapted |

  - Not as proposed for 3: a click on the document itself leaves the keyboard with the terminal, because a click on the bar above it has to.
  - Recheck (2026-12-25): the same reviewer, revision 958d98aa. Seven of eight are solved, 4 only in part, and the corrections had caused three new problems, all reproduced.

  | Finding | Severity | Correction |
  | --- | --- | --- |
  | 4. The failed read arrives before the window has looked at the review | high | the failure notes the review itself |
  | 9. An answer that arrives while the Screens of a host are read anew does not bring the terminal back | high | it does |
  | 10. The connection ends when the service cannot be told which tab is in front | high | it goes on |
  | 11. A mark that was cleared comes back on another Screen | medium | marks are noted before each event, not after the last one |
  - Recheck of these four (2026-12-25): the same reviewer, revision 1d21c722. 11 is solved, and what 4, 9 and 10 describe too. Two sequences beside them were wrong, both reproduced: an answer that was kept during a refresh acted later on a document that had been chosen or put under review again (high), and a new review whose first look came together with a failed read lost the version on display (medium).
  - Decision of the lead: an answer is no longer kept. It acts at once, as a tab that the user chooses does, and only for the review it belongs to. That takes away the list and with it both ways to act too late. The version on display counts for a review that was asked for meanwhile. The sequences of the reviewer are tests now, so no further recheck.
  - Accepted: where a connection has no room at the moment of the answer, the window shows the terminal and the service hears of it with the next choice of a tab. The same holds for a tab that the user chooses.
- [x] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
