# Tasks

## 1. Files

- [x] 1.1 Which words and targets name a file, and where it is (unit: `external_links.rs`)
- [x] 1.2 The command that shows a file from a pane (in-process: `native_workspace/source.rs`)
- [x] 1.3 Names in code font as links, and the click (unit and view tests: `agent/chat/files.rs`; links: `command_tests.rs`)
- [x] 1.4 Architecture document, open decisions

## 2. Completion

- [x] 2.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - Reviewed: the integrated change by a reviewer of another model family that did not build it, with view tests of its own.
  - Confirmed: links that were inserted into the Markdown of an answer let a panic of the parser end the application, cleared a selection and changed other text; a name with `%2e` or `%20` opened another file than the one shown; messages of other sessions got links too.
  - Decision: the text is not changed any more. Names are colored as ranges, and a click asks for the text below the pointer. Names are taken literally, and only recorded answers of the agent have them. Each case has a test.
  - Recheck with the same probes and a name wrapped over two lines: all fixed, nothing new for this change.
- [x] 2.2 Final checks (AGENTS.md, Checks)
  - Format, Clippy over the workspace and with the view tests, the workspace's tests, 744 view tests, the architecture check, the main specs.
