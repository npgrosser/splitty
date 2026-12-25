# Tasks

## 1. The text of an answer

- [x] 1.1 `vendor/agentctl`: `Backend::live_text` for Codex and OpenCode. Codex rejoins loaded threads only and answers nothing. Unit and in-process tests in the library (`live_text_follows_a_loaded_thread_and_answers_nothing`), OpenCode through a local HTTP service in `opencode_streams_the_texts_of_its_messages`.
- [x] 1.2 Host: store, order of the pieces, match with the history, limits. Unit: `pieces_come_in_any_order_and_a_gap_holds_back_what_follows`, `the_record_takes_the_place_of_the_text`, `a_text_without_a_record_leaves_when_something_follows` (an interrupted answer).
- [x] 1.3 Host: a panel shows text only to a desktop that announces it. In-process: `an_adapter_follows_the_text_of_the_session_in_sight`, `an_answer_of_claude_code_grows_in_the_chat_until_it_is_recorded` (with an older desktop, a suspended chat and other hooks).

## 2. Claude Code

- [x] 2.1 `splitty agent-text` and the private sockets. In-process: the test of 1.3 covers modes, wrong data, a missing recipient and the removal of a socket.
- [x] 2.2 The plugin is offered after Claude Code has agreed and withdrawn after a refusal. In-process: `the_plugin_is_there_while_claude_code_accepts_it`.
- [x] 2.3 The variable of new terminals. Unit: `the_plugin_follows_the_folders_of_the_user`, `the_plugin_for_agents_follows_the_current_settings` (`agents.enabled`). Smoke: the shell in `remote_bridge_relays_native_bytes_and_detaches_without_ending_host_sessions` names the folder, which needs the real daemon and a real shell.
- [x] 2.4 The daemon keeps the text, and a new host asks for it. In-process: the test of 1.3. Smoke: the same test as in 2.3 connects a second time in the middle of an answer. Only real processes show that the text outlives the bridge. Repeated 36 times with a loaded machine.

## 3. The way to the desktop

- [x] 3.1 Updates carry only new text. In-process: `only_new_text_travels_while_an_answer_grows` (a lost and a repeated update, a new connection) and `panel_and_index_share_one_stream_…`.
- [x] 3.2 The chat shows the growing message, and its record takes the same place. Unit: `a_recorded_message_follows_the_text_it_stands_for`. View test: `an_answer_grows_and_its_record_takes_the_same_place` (end of the chat, scroll position, selection, folding).

## 4. Trials with the real programs

Private homes, a local model that answers slowly, Linux.

- [x] 4.1 Through `splitty desktop-agents`: Claude Code 2.1.280, 2.1.300 and 2.1.358, Codex 0.179.0, OpenCode 2.0.29. Every update compared with the final text: no double, no gap apart from the moment between two blocks that SAT-3 names. Updates of at most about 220 bytes.
- [x] 4.2 Policy `disableSideloadFlags`: set from the start, not set, and set later.
- [x] 4.3 Load: answers of 200 lines with one and with four agents last as long as without the plugin. The requests to the model have the same tools and system prompt.
- [x] 4.4 The desktop app with Claude Code, Codex and OpenCode in one window: the text grows in the chat and the record replaces it.

## 5. Documents and model

- [x] 5.1 `docs/protocol.ts`, `docs/architecture.md`, `docs/agent-sessions.md`, `vendor/agentctl/README.md`, `openspec/open-decisions.md`.
- [x] 5.2 `architecture/agent.c4`, checked with `cargo test -p splitty-architecture`.

## 6. Completion

- [ ] 6.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 6.2 Full check before merge as listed in AGENTS.md: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
