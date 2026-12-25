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
- [x] 2.4 Unit (`peer.rs`, with paused time): `an_end_that_sends_nothing_is_silent_until_it_does_again`, `only_a_watched_connection_asks_an_idle_end_every_few_seconds`. In-process (`hub/native.rs`): `a_window_learns_that_its_host_does_not_answer` stops the process of a scripted host. In-process (`native_workspace/remote/tests.rs`): `a_window_shows_which_host_does_not_answer`.

## 3. Terminals (`crates/splitty-gpui`)

- [x] 3.1 A view whose pane and session are the same goes over to the new connection: commands, subscriptions, a new report of its size (`workspace.rs`). Any other view starts over. A document goes over the same way and is read again with the version that it has (`workspace/viewer.rs`).
- [x] 3.2 A terminal whose host is away (`terminal/connection.rs`): no input, not up to date, dimmed with the sign. The first state after the return is built beside the shown one and counts as one for a terminal that lacks output. History as plain output starts with an empty terminal.
- [x] 3.3 A command that a window sends by itself leaves no message when its connection has just ended. Input that met such a connection brings the sign (`Update::InputRefused`).
- [x] 3.4 In-process (view tests): `a_terminal_keeps_its_picture_and_takes_no_input_until_its_host_is_back`, `the_state_after_a_reconnect_waits_for_a_reader` and `a_history_sent_as_output_replaces_the_picture_of_the_lost_connection` in `terminal.rs`, `a_terminal_outlasts_the_loss_of_its_host` (in sight and on another Screen, with the keyboard), `a_terminal_that_is_gone_goes_and_another_session_starts_over` and `a_document_outlasts_the_loss_of_its_host` in `workspace/host_sign/tests.rs`. Unit (`workspace/window/tests.rs`): `a_lost_host_is_offline_only_once_it_is_given_up`, `a_tab_that_is_chosen_while_the_host_is_away_stays_chosen`.

## 4. Chats (`crates/splitty-gpui/src/workspace/agent`)

- [ ] 4.1 A panel gives up its subscription with its host and gets a new one with its terminal: the page, drafts, images, unconfirmed messages, the picked conversation, the scroll position and open details stay. The first frame of the new connection replaces what the old one had sent of an answer. The header says that it is reconnecting.
- [ ] 4.2 Enter meanwhile and after the return follows the ticket of `chat-ready-when-shown`. A message under way comes back as a draft that needs a click. A setting is not repeated.
- [ ] 4.3 The helper of this machine and the one of a host are started again after 1 to 10 s. After five failures the chats offer to try again.
- [ ] 4.4 In-process (view tests): Enter while the host is away goes out once after the check, or comes back with a notice (another conversation, another process, a question, a minute). The loss while a message is typed. The page and the drafts through two losses. The helper ends and is there again.

## 5. The sign

- [x] 5.1 One sign for a Screen (`workspace/host_sign.rs`: reached again, silent, offline, Screens that cannot be read, own service), over the content, after 0.5 s or at once with a key, with a button to try again. The marks in the drawer wait as long. The strip above the tabs goes.
- [x] 5.2 In-process (view tests, `workspace/host_sign/tests.rs`): `a_sign_appears_after_a_moment_and_leaves_the_content_in_place`, `a_host_that_does_not_answer_has_a_sign_and_gets_what_is_typed`.

## 6. Documents and trial

- [ ] 6.1 `docs/architecture.md` (remote Screens, transport), `docs/agent-sessions.md`, `openspec/open-decisions.md` (CRR-1 to CRR-4).
- [ ] 6.2 Trial in the real window with an SSH host, recorded here: a loss of 0.3 s, 3 s and 30 s with chats and terminals in sight and hidden, a host that stands still, the end of the chat helper.

## 7. Completion

- [ ] 7.1 Independent review by a non-builder from a different model family, with the lead's decisions and one recheck of confirmed blockers.
- [ ] 7.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
