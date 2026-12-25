# Tasks

## 1. Where a document goes

- [x] 1.1 `mux/reducer.rs`: an op without `newPaneId` joins the first viewer pane of the terminal that stands in another slot, for every placement. Otherwise `tab` goes to the terminal's slot and a direction splits.
- [x] 1.2 `mux/reducer.rs`: a viewer pane that leaves its slot as the active pane gives way to its origin.
- [x] 1.3 `cli/viewer.rs`, `cli/review.rs`, `main.rs`: `tab` by default, `--split` for `right`, `--tab` still accepted.
- [ ] 1.4 Unit, beside the tests of `open_viewer` in `mux/reducer.rs` and extending those of the command in `cli/viewer.rs`, `cli/review.rs` and `main.rs`: a tab in the terminal's own group, a group elsewhere for every placement, a split beside a terminal whose documents are its own tabs, and every way out of a group.

## 2. In front

- [x] 2.1 `workspace/arrivals.rs` (`splitty-client-core`): a viewer pane that is new or has a higher revision, and that its slot has as the active pane, becomes the tab that the window shows, except in front of what is in use.
- [x] 2.2 `presence.rs`: the pane in which somebody writes. The window notes it with each key, the worker reads it when a snapshot arrives.
- [x] 2.3 `catalog/refresh.rs`: the wait for a review comes with a collected state of a host's Screens too.
- [x] 2.4 `splitty-gpui`: the mark of a waiting document on its tab and in the drawer, the way back after a review, and the version that a review is about when it was asked for before the first read.
- [ ] 2.5 Unit (`arrivals`, `presence`, `refresh`); in-process (`native_workspace/source.rs` with the embedded service): the whole way of a document, beside a line that is written and after it; view tests: the mark and the click that takes it away, a review that is answered, a review before the first read.

## 3. Documents

- [ ] 3.1 `docs/files-and-editors.md`, `docs/architecture.md`, `docs/guide.md`, `docs/install.md`, `cli/agent_guide.md`, `openspec/open-decisions.md` (ODT-1 to ODT-3), `docs/issues/openspec-baseline-findings.md` (the review before the first read is fixed).
- [ ] 3.2 Trial in the real window, recorded here: a document from a terminal and from a chat, a second one, one while a line is written, a dragged group, a review with its answer, on this computer and on a host.

## 4. Completion

- [ ] 4.1 Independent review by a non-builder from a different model family, with the lead's decisions and one recheck of confirmed blockers.
- [ ] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
