## 1. Host (`crates/splitty-agent`)

- [x] 1.1 `Frame::history_read`: false in the early frame unless the page of the same conversation is carried over, true in every complete one. A suspended panel releases its original pictures.
- [x] 1.2 `Row::fresh`: whether the process of the CLI is younger than 5 s, left out where its age is unknown.
- [x] 1.3 In-process (`host/tests.rs`, extend `manual_picker_and_watch_route_only_to_the_displayed_session`): a readable conversation is unread until its page is there, a wake with the same conversation keeps the page as read, no conversation counts as read. In-process (extend a test with a real PTY): the row of a CLI that has just started is fresh.

## 2. Chat (`crates/splitty-gpui/src/workspace/agent`)

- [x] 2.1 What the chat waits for, in one place: no "No messages yet" and no "Ready" before the history was read, with the time limit for older hosts.
- [x] 2.2 Preparation behind the terminal, its end by any use of the terminal or after 15 s, and the bar that is left out meanwhile. "Starting…" follows `Row::fresh`.
- [x] 2.3 One function that lets chats rest and wakes them, preparation out of sight with its bounds (5 s for each chat before the next one has its turn), the end of an agent while its chat rests.
- [x] 2.4 The return: the last page also for a new conversation, the composer open, a held Enter, the header unchanged.
- [x] 2.5 The title from the Screen of the pane.
- [x] 2.6 In-process (`workspace/command_tests.rs`, view tests). First the ones that fail today:
  - A frame of a readable conversation that was not read says neither "No messages yet" nor "Ready". The same frame from an older host says so only after 2 s.
  - The chat of a pane on a Screen that is not shown gets the title of its terminal.
  - An agent that has run for long is never shown as starting, also after an answer of the overview without it.
- [x] 2.7 In-process (the same file, extend `an_agent_that_starts_opens_its_chat_once_where_the_setting_is_on`, and new ones for an agent that was there before): the terminal stays until the first complete frame. A key, a paste, a click, scrolling and 15 s keep it. A chat opened by hand is there at once. A question is there with the switch.
- [x] 2.8 In-process (the same file): two tabs out of sight are loaded one after the other and then rest, no more than twelve, those of the shown Screen first. A chat with a message under way rests only after its record. The agent ends while its chat rests.
- [x] 2.9 In-process (the same file, `a_chat_that_returns_sends_only_after_the_check`): Enter right after the return types nothing before the matching frame, then once, also if the chat was left again. With another conversation it stays a draft.

## 3. Window

- [x] 3.1 `workspace/working.rs`: the sign, used by the chat, a terminal without a picture, a Screen and a document.
- [x] 3.2 A terminal behind its chat is laid out with the size of its pane.
- [x] 3.3 In-process (`workspace/command_tests.rs`, view tests): the sign is there after 150 ms and not before. The covered terminal reports the size of its pane after the pane has changed, and a question sends no other size (`a_terminal_behind_its_chat_has_the_size_of_its_pane`). A Screen with a chat leaves without a drawing of the terminal (`workspace/screen_motion.rs`).

## 4. Client (`crates/splitty-client-core`)

- [x] 4.1 Attach the terminals in sight first, the others in a fixed order.
- [x] 4.2 In-process (`native_workspace/source.rs`, extend a test with the embedded service): the order of the attachments.

## 5. Documentation and trial

- [x] 5.1 `docs/architecture.md` (Agent session view), `docs/agent-sessions.md`, `docs/protocol.ts` (`history_read`), `openspec/open-decisions.md` (CRS-1 to CRS-5).
- [x] 5.2 Processor time of the host for chats out of sight, with stand-in agents in a temporary home. Awake is how a chat stayed before once it had been opened. Release build on Linux, four chats, 20 s each, in % of one core and with the CLIs that the host asks:

  | | 1.8 MB for each history, one short record per second | 10 MB, four records per second |
  | --- | --- | --- |
  | Overview only, quiet / working agents | 2.5 / 2.4 | 2.5 / 2.9 |
  | Four chats awake, quiet / working agents | 6.1 / 8.2 | 8.4 / 10.7 |
  | Four chats at rest, quiet / working agents | 2.4 / 2.9 | 2.6 / 3.1 |
  | Processor time to load all four once | 0.07 s | 0.14 s |
  | All four complete after a wake | 0.01 s | 0.08 s |
- [ ] 5.3 Trial in the real window, recorded here: a start on Windows with a kept Screen, two chats side by side and a hidden tab, and on Linux with an SSH host.

## 6. Completion

- [ ] 6.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 6.2 Full check before merge as listed in AGENTS.md: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
