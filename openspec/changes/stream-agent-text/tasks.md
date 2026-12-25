# Tasks

## 1. The text of an answer

- [x] 1.1 `vendor/agentctl`: `Backend::live_text` for Codex and OpenCode. Codex rejoins loaded threads only and answers nothing. Unit and in-process tests in the library (`live_text_follows_a_loaded_thread_and_answers_nothing`), OpenCode through a local HTTP service in `opencode_streams_the_texts_of_its_messages`.
- [x] 1.2 Host: store, order of the pieces, match with the history, limits. Unit: `pieces_come_in_any_order_and_a_gap_holds_back_what_follows`, `a_message_ends_at_the_first_text_that_does_not_fit`, `the_record_takes_the_place_of_the_text`, `a_text_without_a_record_leaves_with_the_next_turn_or_message`, `sessions_without_a_chat_are_let_go`.
- [x] 1.3 Host: a panel shows text only to a desktop that announces it. In-process: `an_adapter_follows_the_text_of_the_session_in_sight`, `an_answer_of_claude_code_grows_in_the_chat_until_it_is_recorded` (with an older desktop, a suspended chat and other hooks).

## 2. Claude Code

- [x] 2.1 `splitty agent-text` and the private sockets. In-process: the test of 1.3 covers modes, wrong data, a missing recipient and the removal of a socket.
- [x] 2.2 The plugin is offered only after a recent yes of the installed Claude Code. In-process: `the_plugin_is_offered_while_the_installed_claude_code_accepts_it`, `a_late_yes_does_not_undo_a_newer_no`, `a_host_that_hangs_does_not_hold_up_another_one`. Unit: `an_offer_needs_a_recent_yes_of_the_installed_program`, `the_folder_is_named_only_as_splitty_wrote_it_and_nothing_else_is_removed`.
- [x] 2.3 The variable of new terminals. Unit: `the_plugin_follows_the_folders_of_the_user`, `the_plugin_for_agents_follows_the_current_settings` (`agents.enabled`). Smoke: the shell in `remote_bridge_relays_native_bytes_and_detaches_without_ending_host_sessions` names the folder, which needs the real daemon and a real shell.
- [x] 2.4 The daemon keeps the text, and a new host asks for it. In-process: the test of 1.3. Smoke: the same test as in 2.3 connects a second time in the middle of an answer. Only real processes show that the text outlives the bridge. Repeated 36 times with a loaded machine.

## 3. The way to the desktop

- [x] 3.1 Updates carry only new text. In-process: `only_new_text_travels_while_an_answer_grows` (a lost and a repeated update, a new connection) and `panel_and_index_share_one_stream_…`.
- [x] 3.2 The chat shows the growing message, and its record takes the same place. Unit: `a_recorded_message_follows_the_text_it_stands_for`. View test: `an_answer_grows_and_its_record_takes_the_same_place` (end of the chat, scroll position, selection, folding).

## 4. Trials with the real programs

Private homes, a local model that answers slowly, Linux.

- [x] 4.1 Through `splitty desktop-agents`: Claude Code 2.1.280, 2.1.300 and 2.1.358, Codex 0.179.0, OpenCode 2.0.29. Every update compared with the final text: no double, no gap apart from the moment between two blocks that SAT-3 names. Updates of at most about 220 bytes.
- [x] 4.2 Policy `disableSideloadFlags`: set from the start, not set, and set later. Repeated after the review with new terminals of a real daemon that start `claude` under the policy: before the first question, after a yes, with an offer that nobody renewed, after a refusal, with the program removed and installed again. No terminal named the folder where `claude` would not start.
- [x] 4.3 Load: answers of 200 lines with one and with four agents last as long as without the plugin. The requests to the model have the same tools and system prompt.
- [x] 4.4 The desktop app with Claude Code, Codex and OpenCode in one window: the text grows in the chat and the record replaces it.
- [x] 4.5 After the review, again with Claude Code 2.1.358, Codex 0.179.0 and OpenCode 2.0.29: two answers that begin alike within a second, two blocks with a tool between them, an interrupted answer followed by another prompt, a prompt that waits for its turn.
- [x] 4.6 Claude Code on a host behind a real SSH server in the lab of `tests/remote_connect.rs`: the connection was killed in the middle of an answer. The next one had the text from its first line, with what was written meanwhile, and the record took its place.

## 5. Documents and model

- [x] 5.1 `docs/protocol.ts`, `docs/architecture.md`, `docs/agent-sessions.md`, `vendor/agentctl/README.md`, `openspec/open-decisions.md`.
- [x] 5.2 `architecture/agent.c4`, checked with `cargo test -p splitty-architecture`.

## 6. Completion

- [ ] 6.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - Review 1 (2026-12-25): GPT-6.3 Astra, of another model family than the builder. Scope `6b1f0c27..dd5e96d0`. It read the change and ran probes of its own against the host, the plugin, the adapters, the bridge and the GPUI views. Verdict: changes required, eight findings, each reproduced. Not covered: sockets and peer checks, which its environment did not permit, real CLIs, SSH, macOS and WSL.
  - Decision of the lead: all eight are fixed in this change. The builder reproduced each on the reviewed revision first. Each fix has a test that fails without it, checked by taking out the fixes one by one.

  | Finding | Correction |
  | --- | --- |
  | 1. A stale offer of the plugin can keep Claude Code from starting, and a late yes undoes a newer no | SAT-2: an offer names time and identity of the program and ends by itself, one question at a time |
  | 2. The folder of the plugin is removed with everything in it, and named whatever it holds | SAT-2: named only as Splitty wrote it, only these files are removed |
  | 3. A chat out of sight goes on to follow the agent | SAT-4: the host releases the subscription with the rest of the chat |
  | 4. Equal words of two turns, or an unknown beginning, lose or repeat text | SAT-3: the turn decides which records can belong to a message |
  | 5. An interrupted answer of Codex stays after the next prompt | SAT-3: only the newest message can be missing, and only until the next turn |
  | 6. The first recorded block folds under the reader | SAT-7: the record takes over block by block |
  | 7. The limits of the memory do not hold | SAT-3: pieces are counted, repeated ones once, sessions without readers are let go |
  | 8. A text that does not fit leaves a hole | SAT-3: the message ends there |

  - Of the additional findings, four are fixed as well: an empty value of the variable, a link as folder of the sockets, a host that hangs while another one starts, and a later text of OpenCode that looked like the beginning. Three are in the [backlog](../../../docs/issues/openspec-baseline-findings.md) (native app): the search in growing text, a notification of Codex before the answer to `thread/resume`, and a lost replacement of the same length. Folders that the user names twice stay as they are.
  - The focused recheck is open.
- [ ] 6.2 Full check before merge as listed in AGENTS.md: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
