# Tasks

## 1. The text of an answer

- [x] 1.1 `vendor/agentctl`: `Backend::live_text` for Codex and OpenCode. Codex rejoins loaded threads only and answers nothing. Unit and in-process tests in the library (`live_text_follows_a_loaded_thread_and_answers_nothing`), OpenCode through a local HTTP service in `opencode_streams_the_texts_of_its_messages`.
- [x] 1.2 Host: store, order of the pieces, match with the history, limits. Unit: `pieces_come_in_any_order_and_a_gap_holds_back_what_follows`, `a_message_ends_at_the_first_text_that_does_not_fit`, `a_message_keeps_its_place_whenever_it_arrives`, `an_answer_stays_until_its_record_although_the_next_one_has_begun`, `the_record_takes_the_place_of_the_text`, `a_text_without_a_record_leaves_with_the_next_turn_or_message`, `sessions_without_a_chat_are_let_go`.
- [x] 1.3 Host: a panel shows text only to a desktop that announces it. In-process: `an_adapter_follows_the_text_of_the_session_in_sight`, `an_answer_of_claude_code_grows_in_the_chat_until_it_is_recorded` (with an older desktop, a suspended chat and other hooks).

## 2. Claude Code

- [x] 2.1 `splitty agent-text` and the private sockets. In-process: the test of 1.3 covers modes, wrong data, a missing recipient and the removal of a socket.
- [x] 2.2 The plugin is offered only after a recent yes of the installed Claude Code. In-process: `the_plugin_is_offered_while_the_installed_claude_code_accepts_it`, `a_late_yes_does_not_undo_a_newer_no`, `a_host_that_hangs_does_not_hold_up_another_one`. Unit: `an_offer_needs_a_recent_yes_of_the_installed_program`, `the_folder_is_named_only_as_splitty_wrote_it_and_nothing_else_is_removed`.
- [x] 2.3 The variable of new terminals. Unit: `the_plugin_follows_the_folders_of_the_user`, `the_plugin_for_agents_follows_the_current_settings` (`agents.enabled`), `the_launcher_names_the_plugin_to_the_program_that_accepted_it`. Smoke: the shell in `remote_bridge_relays_native_bytes_and_detaches_without_ending_host_sessions` names the folder, which needs the real daemon and a real shell.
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
- [x] 4.7 After the recheck, with Claude Code 2.1.358 in the desktop window: two installations, of which the launcher's refuses and the shell's accepts (the launcher starts without the plugin, the shell names it), and a chat that joins an answer of two blocks after the first lines (the recorded first block stays unfolded). Through `splitty desktop-agents` again: the cases of 4.5 for Claude Code.
- [x] 4.8 On the state with chats that rest, with Claude Code 2.1.358 in the desktop window: a chat leaves and returns while an answer grows, and it returns after the answer has ended (all lines are there, and the answer stays unfolded). A message that waits stays below the growing text. The mark of a tab appears when the agent is done, not with the text. Tests: `a_growing_answer_goes_on_after_a_rest`, `a_message_that_waits_stays_below_a_growing_answer`, and the first frame of another state in `an_adapter_follows_the_text_of_the_session_in_sight`.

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
  | 5. An interrupted answer of Codex stays after the next prompt | SAT-3: a message is over with the next turn |
  | 6. The first recorded block folds under the reader | SAT-7: the record takes over block by block |
  | 7. The limits of the memory do not hold | SAT-3: pieces are counted, repeated ones once, sessions without readers are let go |
  | 8. A text that does not fit leaves a hole | SAT-3: the message ends there |

  - Of the additional findings, four are fixed as well: an empty value of the variable, a link as folder of the sockets, a host that hangs while another one starts, and a later text of OpenCode that looked like the beginning. Three are in the [backlog](../../../docs/issues/openspec-baseline-findings.md) (native app): the search in growing text, a notification of Codex before the answer to `thread/resume`, and a lost replacement of the same length. Folders that the user names twice stay as they are.
  - Recheck 1 (2026-12-25): GPT-6.3 Astra, scope `dd5e96d0..ff44b032`, again with probes of its own. Verdict: failed, four findings, most of the first eight confirmed as fixed. Not covered: sockets, real CLIs, a real change of the clock, macOS and WSL.
  - Decision of the lead: all four and two smaller ones are fixed in this change. The builder checked each on the reviewed revision. Each fix has a test that fails without it.

  | Finding | Correction |
  | --- | --- |
  | 1. The launcher starts another Claude Code than the one that was asked | SAT-2: a direct start needs the yes of that very program |
  | 2. A clock that goes back revives an offer | SAT-2: the time of the boot instead of the clock |
  | 3. A late message hides the current one | SAT-3: the order is that in which Claude Code has started the hooks |
  | 4. The first recorded block folds if the chat joined late | SAT-3, SAT-7: host and desktop use one function |
  | Without the lock an offer is still published | SAT-2: nothing is offered |
  | The temporary file of an offer follows a link | `write_private_file` creates it anew, for all its callers |

  - The limit of 64 sessions does not count those that a chat reads. That stays, and the code says so.
  - A trial after these corrections showed one more fault: an answer in front of a tool disappeared for about 0.1 s when the answer after the tool began, because Claude Code records the first one only after the tool. SAT-3 now lets it stay until the history has something of the later one. Test: `an_answer_stays_until_its_record_although_the_next_one_has_begun`.
  - Recheck 2 (2026-12-25): GPT-6.3 Astra, scope `ff44b032..73ee74e0`, again with probes of its own. Verdict: failed, three findings. The cases of the first recheck are confirmed as fixed, the findings are variations of them. Not covered: sockets, real CLIs, sleep, a restart, macOS and WSL.
  - Decision of the lead:

  | Finding | Decision |
  | --- | --- |
  | 1. Hooks with the same start time arrive in the wrong order and hide the current message | Rejected. Between two messages of one session lies a request to the model, so their hooks never start within the 10 ms of one step (SAT-3). The probe started stand-ins back to back. |
  | 2. A managed job starts another Claude Code by a relative path or another name | Fixed, SAT-2: only an absolute path to the very program counts. Test: `the_launcher_names_the_plugin_to_the_program_that_accepted_it` |
  | 3. An answer that begins like an earlier one folds when it is recorded | Fixed, SAT-7: the desktop always takes the beginning as possibly missing. Tests: `a_recorded_message_follows_the_text_it_stands_for`, `an_answer_grows_and_its_record_takes_the_same_place` |
  | The lock follows a link and empties its target | Fixed, SAT-2. Test: `the_plugin_is_offered_while_the_installed_claude_code_accepts_it` |
  | Two writers of one private file publish the text of the other | Older than this change, in the [backlog](../../../docs/issues/openspec-baseline-findings.md) |

  - No further review of this change alone. The integrated state is reviewed once after the rebase.
  - Review of the integrated state (2026-12-25): GPT-6.3 Astra, scope `20d035c6..be581e57`, with probes of its own against the host and the views. The corrections and the rebase are confirmed. Verdict: failed, one finding: while a chat of Codex or OpenCode rests, another session makes the host let go of its text, so on return the answer is missing until the adapter sends it again, or for good if it was interrupted. Not covered: sockets, real CLIs, SSH, macOS and WSL.
  - Correction: a chat that rests keeps its hold on the text and releases only the adapter (SAT-3, SAT-4). What the adapter sends on return replaces the text in one step. Tests: `a_chat_that_rests_keeps_what_the_history_lacks` (two sessions, a late replay, an interrupted answer, a record during the rest, a closed chat) and `an_answer_grows_and_its_record_takes_the_same_place` (scroll position and selection). The recheck of this correction is open.
- [ ] 6.2 Full check before merge as listed in AGENTS.md: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
