# Tasks

## 1. The model of a window (`crates/splitty-client-core`)

- [x] 1.1 The last picture of a host beside its new connection (`workspace/window.rs`: `last`, `presented`), without any authority, with the Screens that the window has open now. It goes when the Screens of the new connection are complete, and terminals are attached after that.
- [x] 1.2 The first attempt at once after a connection that has lasted for 10 s.
- [x] 1.3 Unit (`workspace/window/tests.rs`): `a_host_that_is_reached_again_keeps_its_last_picture_until_the_new_one_is_complete`, `the_last_picture_of_a_host_follows_what_its_user_opens_closes_and_shows` (also with two windows), `a_host_that_is_lost_again_keeps_the_picture_of_its_last_complete_connection`, `a_host_whose_screens_cannot_be_read_keeps_the_picture_and_offers_to_try_again`, `a_host_without_a_picture_says_that_it_loads`.
- [x] 1.4 In-process (`native_workspace/remote/tests.rs`): `a_lost_host_keeps_its_picture_until_every_screen_is_there_again` with two real connections, one Screen that comes later and one more reading of the Screens, `a_connection_that_has_lasted_is_opened_again_at_once`.

## 2. Silence

- [x] 2.1 Watched connections (`crates/splitty-transport`: `queue::Context::watched`, `peer.rs`), for the link of the app to its service and the one of the hub to a host.
- [x] 2.2 `remote.silent` (`splitty-core` message type, `splitty-server/src/hub/native.rs`, `docs/protocol.ts`).
- [x] 2.3 `WindowWorkspace::silence`: the host or the service of the own machine.
- [x] 2.4 Unit (`peer.rs`, with paused time): `an_end_that_sends_nothing_is_silent_until_it_does_again`, `only_a_watched_connection_asks_an_idle_end_every_few_seconds`, `a_long_frame_that_leaves_slowly_is_no_silence`, `short_frames_that_leave_hide_no_silence`. In-process (`hub/native.rs`): `a_window_learns_that_its_host_does_not_answer` stops the process of a scripted host. In-process (`native_workspace/remote/tests.rs`): `a_window_shows_which_host_does_not_answer`.

## 3. Terminals (`crates/splitty-gpui`)

- [x] 3.1 A view whose pane and session are the same goes over to the new connection: commands, subscriptions, a new report of its size (`workspace.rs`). Any other view starts over. A document goes over the same way and is read again with the version that it has (`workspace/viewer.rs`).
- [x] 3.2 A terminal whose host is away (`terminal/connection.rs`): no input, not up to date, dimmed with the sign. The first state after the return is built beside the shown one and counts as one for a terminal that lacks output. History as plain output starts with an empty terminal.
- [x] 3.3 A command that a window sends by itself leaves no message when its connection has just ended, nor when the service of this machine has. Input that met such a connection brings the sign (`Update::InputRefused`).
- [x] 3.4 In-process (view tests): `a_terminal_keeps_its_picture_and_takes_no_input_until_its_host_is_back`, `the_state_after_a_reconnect_waits_for_a_reader` and `a_history_sent_as_output_replaces_the_picture_of_the_lost_connection` in `terminal.rs`, `a_terminal_outlasts_the_loss_of_its_host` (in sight and on another Screen, with the keyboard), `a_terminal_that_is_gone_goes_and_another_session_starts_over` and `a_document_outlasts_the_loss_of_its_host` in `workspace/host_sign/tests.rs`. Unit (`workspace/window/tests.rs`): `a_lost_host_is_offline_only_once_it_is_given_up`, `a_tab_that_is_chosen_while_the_host_is_away_stays_chosen`.

## 4. Chats (`crates/splitty-gpui/src/workspace/agent`)

- [x] 4.1 A panel gives up its subscription with its host and gets a new one with its terminal (`link.rs`): the page, drafts, images, unconfirmed messages, the picked conversation, the scroll position and open details stay. Answers of the new connection count once they say as much as the page. The header says that it is reconnecting after half a second. A question on display stays there and gets no key before the check. The usage limits on display stay until there are new ones.
- [x] 4.2 Enter meanwhile and after the return follows the ticket of `chat-ready-when-shown`. The pictures of the message are stored after the check. A message whose connection ends on the way (`typing.rs`: `Left`) waits on and is typed anew only into an empty line. Enter follows once the line has had the message alone for a moment. After its Enter a certainly empty line says that it has arrived, and nothing is pressed any more. In any other case it comes back as a draft that needs a click. Until a message has gone out it is confirmed by a record with its very text only. While a host does not answer, no message begins and no time counts. A setting is not repeated.
- [x] 4.3 The helper of this machine is started again after 1 to 10 s (`helper.rs`), as long as the service of this machine is there. After five failures the chats offer to try again. The one of a host comes with its next connection, and until then its chats keep their pages and drafts.
- [x] 4.4 The strip above a terminal, the mark in its tab and the number of agents show what the host has said last, and believe less two seconds after its return (`menu.rs`: `note_agents`). They go where nobody reads the agents of a connected host any more. Chats and terminals change places while the host is away. The buttons of a group stay as they are while nobody is told about the loss, and a click tells.
- [x] 4.5 A document that a program shows while the host is away arrives with the return (`crates/splitty-client-core/src/workspace/arrivals.rs`).
- [x] 4.6 In-process (view tests, `workspace/agent/link/tests.rs`, with a helper that a test plays): `a_chat_keeps_its_page_until_its_host_knows_as_much`, `a_short_loss_shows_nowhere`, `a_page_goes_when_its_host_does_not_find_the_conversation_again`, `a_page_does_not_return_when_its_terminal_has_another_conversation`, `a_chat_asks_the_next_connection_for_what_its_user_has_chosen`, `a_chat_says_that_its_host_reads_no_conversations_any_more`, `a_message_for_an_absent_host_goes_out_once_after_its_return` (also after two losses), `a_message_for_an_absent_host_comes_back_when_something_has_changed` (another conversation, another process, a question, a minute, a host that is given up, each also for a message that had begun), `a_message_for_an_absent_host_goes_out_while_nobody_looks`, `the_pictures_of_a_message_wait_for_its_host` (added while it is away and before the check), `a_message_with_a_picture_begins_anew_in_an_empty_line`, `a_message_whose_connection_ends_before_enter_needs_an_empty_line` (empty in each CLI, hidden at first, a return that comes with the loss; a part of the message, all of it, a draft of somebody, also behind a cursor that moves late), `a_draft_that_was_put_aside_outlasts_the_next_attempt` (Claude Code and Codex), `a_message_that_somebody_else_has_sent_meanwhile_does_not_go_out` (with the same words, also right before the Enter, and with similar ones), `a_message_whose_connection_ends_after_enter_arrives_once` (its Enter has arrived, it has not, it does after one or two returns, it waits in the queue, the cursor stands before the text, a draft is back, the line is hidden or empty at first, somebody types, too late), `a_message_that_a_busy_terminal_gets_twice_does_not_go_out` (after a loss, and a draft with the same words behind a late cursor), `a_message_that_begins_out_of_sight_does_not_go_out_by_itself` (alone, below a draft, below the message itself), `a_question_that_opens_before_enter_gets_no_answer`, `a_message_that_the_terminal_suggests_goes_out_after_a_loss`, `a_message_waits_for_a_host_that_does_not_answer` (on its way, and before that), `a_question_stays_on_display_while_its_host_is_away`, `a_chat_out_of_sight_goes_on_when_somebody_looks`, `a_chat_behind_its_terminal_stays_with_its_draft`, `a_chat_and_its_terminal_change_places_while_their_host_is_away`, `a_chat_ends_with_the_shell_of_its_terminal`, `the_signs_of_an_agent_stay_while_its_host_is_away`, `an_agent_that_ends_leaves_its_terminal_at_once`, `a_terminal_names_no_agent_when_nobody_reads_its_host`, `the_usage_limits_stay_until_the_host_has_new_ones`, `the_chats_of_this_computer_go_on_with_the_next_helper`, `a_chat_without_a_helper_offers_to_try_again`, `no_helper_is_started_for_a_service_that_has_ended`. Unit: `a_line_is_free_only_without_any_text` and `a_line_with_more_than_a_text_does_not_have_it_once` (`prompt.rs`), `the_last_numbers_stay_until_the_next_host_has_some` (`chat/limits.rs`), `documents_arrive_and_wait_across_a_lost_connection` (`workspace/window/tests.rs`).

## 5. The sign

- [x] 5.1 One sign for a Screen (`workspace/host_sign.rs`: reached again, silent, offline, Screens that cannot be read, own service), over the content, after 0.5 s or at once with a key, with a button to try again. The marks in the drawer wait as long. The strip above the tabs goes.
- [x] 5.2 In-process (view tests, `workspace/host_sign/tests.rs`): `a_sign_appears_after_a_moment_and_leaves_the_content_in_place`, `a_host_that_does_not_answer_has_a_sign_and_gets_what_is_typed`, `the_reason_stays_when_the_own_service_has_ended`.

## 6. Documents and trial

- [x] 6.1 `docs/architecture.md` (remote Screens, transport, chats), `docs/agent-sessions.md`, `openspec/open-decisions.md` (CRR-1 to CRR-6).
- [x] 6.2 Trial in the real window with an SSH host, recorded here: a loss of 0.3 s, 3 s and 30 s with chats and terminals in sight and hidden, a host that stands still, the end of the chat helper.
  - Linux app, two agents side by side and one in a hidden tab, a picture every 20 ms:

    | Loss | In sight |
    | --- | --- |
    | the connection is replaced at once | not one pixel changes, with chats as well as with terminals |
    | 3 s | the sign after half a second, dimmed terminals or "Reconnecting…" in the chats, then one change back to the same picture, for chats a second one 0.4 s later when the check is over |
    | 30 s | the same. A message sent after 20 s goes out by itself |
    | more than 2 min | the sign offers to reconnect, a waiting message is back in the composer after a minute, and Enter leaves it there |
    | the host stands still for 25 s | the sign after 8 s. A message from before the sign and one from after it go out by themselves after the return, once |

  - 24 messages whose Enter fell up to 175 ms before or after the beginning of a loss of 0.15 to 3.6 s: all went out by themselves and arrived once.
  - A network that takes everything and delivers nothing for 10, 44 and 50 s, and a message 0.8 s after its beginning: each went out by itself within 3 s after the return and arrived once, also where 366 bytes of a connection that had ended reached the host only then. The input line of the terminal was empty afterwards.
  - The hidden chat shows its page at once when its tab is chosen after the losses.
  - A question of the agent stayed in sight through 3 s, and a key pressed meanwhile did not answer it.
  - Windows app with its service in WSL and two chats side by side. The helper is killed: "Reconnecting…" for a second, the pages stay, a message sent meanwhile arrives once. Five helpers that end at once: "Not up to date" and **Try again** after 25 s, and a click brings the chats back in half a second. All processes of the service end at once, as when WSL is shut down: the app starts none, the chats are offline, and the status line keeps the reason.

## 7. Completion

- [x] 7.1 Independent review by a non-builder from a different model family, with the lead's decisions and one recheck of confirmed blockers.
  - Review (2026-12-25): GPT-6.3 Astra, effort high, of another model family than the builder. Revision e2359b49. It ran the tests of the chats and of the silence and wrote probes with the fixtures of the repository, a simulated CLI and an in-memory transport. Verdict: changes required, eight findings, each reproduced. No finding in the terminals and the sign: no input reaches a connection that replaces a lost one. Not covered: real CLIs, SSH sessions and windows, which 6.2 has tried.

  | Finding | Severity | Decision |
  | --- | --- | --- |
  | 1. An Enter that arrives late sends a message twice | high | fixed: after an Enter that was lost nothing is typed or pressed (4.2) |
  | 2. A helper that fails while its SSH terminal stays takes a chat with its draft along | high | fixed: 4.3 |
  | 3. A similar text of somebody else in the history confirms a message that waits | high | fixed: only the very text does (4.2) |
  | 4. What a second attempt removes or puts aside can be the text of somebody else | high | fixed: it does neither, the line has to be empty (4.2) |
  | 5. A text behind the cursor counts as an empty line, and so as a message that has arrived | high | fixed: the line has to be certainly empty (4.2) |
  | 6. The pictures of a message leave before the conversation is confirmed | high | fixed: 4.2 |
  | 7. A part of a message stays in the line after a loss | medium | accepted: the message is back in the composer and says so, and a click puts that part aside like any draft |
  | 8. A slow upload counts as silence | medium | fixed: 2.1 |

  - Recheck 1 (2026-12-25), revision 627dd062, the same reviewer. 2, 6 and 8 are fixed. The new way went on with what stood in the line after the return, or pressed Enter once more, and had to tell the message from the text of somebody else by its looks. Six problems, each reproduced: a second Enter that sends a draft, a part that is typed twice, similar texts taken for the message, a message that was edited meanwhile, a similar record, a cursor that moves late.
  - Recheck 2 (2026-12-25), revision ca710de9: no second Enter, comparison word for word, 300 ms of rest. The second Enter is gone. Five problems were left, each reproduced and each in the comparison: rows out of sight, two of the same emoji or paste, a record that arrives during the rest, a line that is hidden for a moment, marks for pictures and pastes.
  - Decision of the lead: the cause and not the cases. All of this came from going on by itself with a line that holds something. A message begins anew only in an empty line now, and in any other case its user decides with a click (design, "The chat"). That costs a click after some losses and removes the comparison.
  - Recheck 3 (2026-12-25), revision eab47743. All 28 targeted tests passed. A second Enter, a draft that is put aside twice, similar records and a line that is hidden for a moment are gone in the cases checked. Three findings, each reproduced:

  | Finding | Severity | Decision |
  | --- | --- | --- |
  | 1. A draft above the rows in sight goes out with a second attempt whose beginning has scrolled away | high | fixed: the whole message has to be in sight (4.2) |
  | 2. A late copy of the message above these rows does as well | high | fixed: the same |
  | 3. A record with the same words does not stop a message when the connection ended after the key that puts a draft aside | medium | rejected: nothing of the message had been typed by then, so somebody else has sent these words. The spec says that now |

  - Recheck 4 (2026-12-25), revision 557f706a, of these corrections only: both are gone. All 32 targeted tests passed. Four more sequences, each reproduced with a simulated CLI and controlled times, and rated low to very unlikely:

  | Finding | Decision |
  | --- | --- |
  | The mark of any folded paste counts as the message | fixed: the line has to show the message itself |
  | A lone `!` goes out together with a draft behind the cursor of a shell line | fixed: nothing may stand behind the cursor |
  | The late text shows, and that of the second attempt more than 300 ms later | accepted (design, "Failure modes"). The second attempt waits up to 900 ms for the cursor now, instead of 120 ms |
  | A command with a completion menu gets a second Enter after 900 ms | backlog: every command on `main` does |

  - No further recheck: the last two corrections make one condition stricter, and each has a test that failed before.
  - Each rule of the change was broken on purpose, one at a time, 103 of them, and a test notices each.
- [x] 7.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
