## 1. Host (`crates/splitty-agent`)

- [x] 1.1 `Frame::history_read`: false in the early frame unless the page of the same conversation is carried over, true in every complete one. A suspended panel releases its original pictures.
- [x] 1.2 `Row::fresh`: whether the process of the CLI is younger than 5 s, left out where its age is unknown.
- [x] 1.3 In-process (`host/tests.rs`, extend `manual_picker_and_watch_route_only_to_the_displayed_session`): a readable conversation is unread until its page is there, a wake with the same conversation keeps the page as read, no conversation counts as read. In-process (extend a test with a real PTY): the row of a CLI that has just started is fresh.
- [x] 1.4 `Frame::process` and `Frame::age` (`blank`, `own`, earlier, left out where nobody can tell), `Row::process`. The early frame keeps the `problem` of the page that it carries over.
- [x] 1.5 Unit (`a_conversation_is_as_old_as_its_first_record`): the age from the first record or the creation, with a page that does not reach the beginning and a transcript without messages. In-process (`host/tests.rs`, extend `the_title_of_a_codex_terminal_links_and_follows_its_thread` and `agy_presence_before_history_follows_first_and_later_entries_without_sends`): process and age in the frames, a conversation without a transcript is blank, and a failed read is still known as failed after a wake.
- [x] 1.6 A history that cannot be reached is a problem and leaves the age open. The Claude and Antigravity adapters of `vendor/agentctl` tell it from one that does not exist (`Error::is_unrecorded`). What was read counts, whatever the list of sessions says. In-process (`host/tests.rs`, `a_history_out_of_reach_makes_no_conversation_new`): folders and files out of reach, links that lead nowhere, a home without projects, a session that was moved from another one, and a list that is behind.
- [x] 1.7 The state that Claude Code keeps about a background session, which names the session before it, is either not there or cannot be read. The second one is a problem and leaves the age open, and so does an earlier session out of reach. In-process (extend `a_history_out_of_reach_makes_no_conversation_new`): a state out of reach, behind a link or in a folder that leads nowhere, torn, of nobody, torn beside a transcript with settings only, of another session, and moves whose transcripts are out of reach.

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
- [x] 2.9 In-process (the same file, `a_chat_that_returns_sends_only_after_the_check`): Enter right after the return types nothing before the matching frame, then once, also if the chat was left again. With another conversation the text is in the composer again.
- [x] 2.10 What waits belongs to what its user saw (`agent/outgoing.rs`): the conversation on display or the new one of the same process, for 60 s, not beyond the switch to the terminal. Text that nobody has sent goes along with a new conversation or stays with a notice.
- [x] 2.11 In-process (the same file):
  - `a_message_that_waits_goes_to_the_new_conversation_it_was_written_for`: nine answers of the host during a start, with an input line that is there before the answer, and after a return. Among them are an existing conversation that is identified late and a fact that is missing.
  - `a_message_waits_a_moment_for_the_title_of_its_terminal`, `what_speaks_against_a_message_that_waits_does_so_for_good` (the terminal, a minute, the sleep of the machine, and another conversation, no answer or a question for a moment).
  - `an_enter_before_the_host_is_sure_does_not_reach_another_conversation`, `an_enter_while_a_history_is_read_counts_for_its_conversation`, `a_draft_for_a_new_conversation_tells_when_another_one_is_there`.
- [x] 2.12 A chat that rests forgets the screen of its terminal and reads it again on its return, once the terminal has all its output. In-process (`a_question_from_before_a_rest_gets_no_key`, `an_open_question_has_the_keyboard_again_after_a_look`): a question that is gone, one from the session list, a terminal that lacks output, one that was attached again, one whose replacement waits, and one that is still open.
- [x] 2.13 Another window (`agent/moved.rs`): the contents of the panel go along with the parked terminal. In-process (`workspace/windows_tests.rs`, `a_chat_changes_windows_with_what_is_written_in_it` and `a_delivered_message_changes_windows_with_its_chat`): a draft with an image, in a new conversation too, a waiting message, one on its way, a chat behind its terminal, a window that closes. In `agent/moved.rs`: the words for every conversation and a choice by hand.
- [x] 2.14 Use of the terminal counts from its attachment, and only a CLI that has just started resets it. Turning the setting off ends a preparation. Title and status with the first request. In-process: `a_terminal_that_was_used_makes_way_only_for_an_agent_that_starts`, a case in 2.7, and both ways of opening in `a_new_agent_chat_knows_what_its_terminal_reported_before`.
- [x] 2.15 The two seconds of 2.1 belong to one conversation and begin after the start. In-process (extend `an_unread_history_is_not_empty_and_its_agent_not_ready`): a second conversation, and a history that could not be read.
- [x] 2.16 A delivered message keeps its chat awake for 60 s and then says that nothing has confirmed it. In-process: `a_chat_rests_although_nothing_confirms_its_message`, `a_message_that_waits_is_there_when_its_chat_returns`.
- [x] 2.17 A resting chat stays where the overview cannot know its agent. It asks for no usage limits, and once after its return. In-process: extend `the_terminal_is_back_when_the_agent_of_a_resting_chat_has_ended` and `a_chat_that_returns_waits_for_its_host` (`agent/chat/limits.rs`).
- [x] 2.18 One way out for text and images (`agent/outgoing.rs`). Enter takes both out of the composer at once, with a ticket of the conversation, the process and the time. One check says go, wait or stop. A loop asks it, and typing asks it again in the same step as each key until the text has begun. What stops a message does so for good. It comes back with the messages behind it. In-process (`workspace/command_tests.rs`): `nothing_joins_a_message_that_waits`, `messages_that_wait_keep_their_order`, `a_message_is_for_the_same_conversation_until_its_text_begins`, `a_message_goes_out_although_its_agent_was_slow`, `a_redraw_of_the_terminal_stops_no_message`, `a_message_that_may_have_arrived_needs_a_click`, `the_minute_of_a_message_stands_still_while_pictures_before_it_travel` and `a_first_message_with_images_goes_to_its_new_conversation_only` (another process, a conversation that nobody can tell, and a look at the terminal during the storage). While the chat uses the line of the terminal or changes a setting, a message waits: extend `a_message_that_waits_can_go_out_now` and `remote_agent_chat_routes_by_attachment_focuses_delayed_draft_and_expires`.
- [x] 2.19 A question gets the keyboard only after a look at the screen in the same step, and the composer has it back with the change that ends the question. In-process (the same file, `a_question_that_has_just_been_answered_gets_no_key`): on a return, in a chat that stayed awake, out of sight, in sight, and while its host still reports it.
- [x] 2.20 A message that the terminal has received stays in the chat until its record appears. In-process: extend `a_chat_rests_although_nothing_confirms_its_message` with a history that is read and does not have it.
- [x] 2.21 The choice of the terminal goes along to another window, and nothing is sent from there by itself. In-process (`workspace/windows_tests.rs`): `a_chosen_terminal_changes_windows_without_its_chat` (once and twice), and `a_chat_changes_windows_with_what_is_written_in_it` with an image that is being stored and a message whose typing has begun.
- [x] 2.22 A new conversation has one name, the first that its process shows at Enter or during the wait. In-process (`workspace/command_tests.rs`): `a_message_for_a_new_conversation_takes_its_first_name_only` (seven orders of names, each at Enter and during the wait, and a second name right behind Enter), and a second name in `a_draft_for_a_new_conversation_tells_when_another_one_is_there`.
- [x] 2.23 `Terminal::screen` gives nothing while output is missing. A message waits for it, and one that has begun goes on unless that takes longer than 4 s. In-process (the same file): `a_message_outlasts_the_output_that_its_terminal_lacks`, `a_host_gets_the_text_of_a_terminal_that_has_all_its_output`, and a message that is taken back in `text_from_elsewhere_stays_in_the_terminal`. In `terminal.rs`: `a_part_of_the_screen_stays_in_its_place_while_output_is_missing`.
- [x] 2.24 What the user enters into the terminal inside a chat goes to the question that the screen shows in the same step, or into the composer. In-process (the same file): `what_is_entered_for_a_question_that_may_be_over_is_in_the_composer` (Enter, an arrow, composed text, a paste, a picture, a letter that comes with the change itself, a list in the place of the composer, and a terminal that the user has chosen), and two more ways in `a_question_that_has_just_been_answered_gets_no_key`.
- [x] 2.27 An agent that the user starts on an older host opens its chat by itself, as before this change, once the window has seen the terminal without one for two seconds. In-process: `an_agent_of_an_older_host_opens_its_chat_too_when_it_starts`.
- [x] 2.25 Another process, another conversation and a list of sessions stop a waiting message also while its chat is checked. In-process: extend `what_speaks_against_a_message_that_waits_does_so_for_good`.
- [x] 2.26 Drafts of two conversations with a name never mix, and a joined draft stays where it is. In-process (the same file): `drafts_of_two_conversations_never_mix` (words, an image, both, nothing, an image in the place of another), `messages_of_two_conversations_come_back_to_their_own`, `words_for_a_nameless_conversation_stay_where_they_joined_others`.

## 3. Window

- [x] 3.1 `workspace/working.rs`: the sign, used by the chat, a terminal without a picture, a Screen and a document.
- [x] 3.2 A terminal behind its chat is laid out with the size of its pane.
- [x] 3.3 In-process (`workspace/command_tests.rs`, view tests): the sign is there after 150 ms and not before. The covered terminal reports the size of its pane after the pane has changed, and a question sends no other size (`a_terminal_behind_its_chat_has_the_size_of_its_pane`). A Screen with a chat leaves without a drawing of the terminal (`workspace/screen_motion.rs`).
- [x] 3.4 The bar above a chat and its terminal has several forms and shows the one with the most words that fits (`agent/fitting.rs`). Its buttons never shrink. In-process (`workspace/command_tests.rs`, `the_bar_of_an_agent_fits_into_its_pane`): panes of several widths with an SSH host and a session that goes on without its tab, as chat and as terminal.

## 4. Client (`crates/splitty-client-core`)

- [x] 4.1 Attach the terminals in sight first, the others in a fixed order.
- [x] 4.2 In-process (`native_workspace/source.rs`, extend a test with the embedded service): the order of the attachments.

## 5. Documentation and trial

- [x] 5.1 `docs/architecture.md` (Agent session view), `docs/agent-sessions.md`, `docs/protocol.ts` (the new fields), `openspec/open-decisions.md` (CRS-1 to CRS-12).
- [x] 5.2 Processor time of the host for chats out of sight, with stand-in agents in a temporary home. Awake is how a chat stayed before once it had been opened. Release build on Linux, four chats, 20 s each, in % of one core and with the CLIs that the host asks:

  | | 1.8 MB for each history, one short record per second | 10 MB, four records per second |
  | --- | --- | --- |
  | Overview only, quiet / working agents | 2.5 / 2.4 | 2.5 / 2.9 |
  | Four chats awake, quiet / working agents | 6.1 / 8.2 | 8.4 / 10.7 |
  | Four chats at rest, quiet / working agents | 2.4 / 2.9 | 2.6 / 3.1 |
  | Processor time to load all four once | 0.07 s | 0.14 s |
  | All four complete after a wake | 0.01 s | 0.08 s |
- [x] 5.3 Trial in the real window, recorded here: a start on Windows with a kept Screen, two chats side by side and a hidden tab, and on Linux with an SSH host. Release builds, with stand-in agents.
  - Windows with the service in WSL, a kept Screen with four agents: the window appeared with both terminals complete, and 0.6 s later both chats took their places at once. The chat of a hidden tab was complete in the first picture after the click. A question came up in the chat, and the answer reached the agent. A draft went along when its Screen moved to a new window, and was finished and sent there.
  - Linux with an SSH host, seven cases: a message typed on the return with the tab left at once, tabs switched wildly after Enter, a connection that stands still, a question while the chat rests, one that comes and goes meanwhile, and a draft in a resting chat. Each message arrived once and at its agent. The same seven with a host of version 0.7.7.
  - Found on the way and corrected: on a host of 0.7.7 an agent that was started by hand kept its terminal (2.27).

## 6. Completion

- [x] 6.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - Review 1 (2026-12-24): GPT-6.3 Astra, effort high, of another model family than the builder. Revision 44545a81. It read the change and wrote its own view tests with the fixtures of the repository and a simulated CLI. Verdict: changes required, eight findings, each reproduced except for the consequence of the sixth. No findings in the notifications and in the handling of the new fields by an older desktop. Not covered: real Windows and SSH sessions, memory, file watchers.
  - Decision of the lead: all eight are fixed in this change. Each one has a test that failed before.

  | Finding | Severity | Correction |
  | --- | --- | --- |
  | 1. A held Enter can reach another conversation when a new one gets a name | critical | 1.4, 2.10, 2.11 |
  | 2. A question from before the rest gives the first keys to the terminal | critical | 2.12 |
  | 3. A Screen that changes windows loses text and a held Enter without a word | high | 2.13 |
  | 4. After the switch to the terminal an Enter stays armed for ever | high | 2.10, 2.11 |
  | 5. A chat that opens by itself covers a terminal in use, and ignores that the setting is turned off | high | 2.14 |
  | 6. The preparation starts without the title and the status of the terminal | high | 2.14 |
  | 7. A wait that is over, or a failed read, makes a history look empty | medium | 1.4, 1.5, 2.15 |
  | 8. A message in a conversation that nobody can identify keeps its chat awake for ever | medium | 2.16 |

  - Found while correcting: Enter while the host reads the history of a conversation that has just shown up, and images that did not wait for it (2.10, 2.11), and a resting chat that closed where its process is unknown (2.17).
  - Recheck 1 (2026-12-25): the same reviewer, revision da0a496f. All 25 targeted regression tests passed. It wrote twelve more view tests and two for the host, again with a simulated CLI and synthetic histories. Verdict: changes required, six findings, each reproduced except for the consequence of the fifth. Of the eight earlier findings, 5, 6 and 8 are fixed in the reported sequences. The others have gaps that these findings name.

  | Finding | Severity | Correction |
  | --- | --- | --- |
  | 1. A question that has just been answered still gives the first keys to the terminal, on a return and in a chat that stayed awake | critical | 2.12, 2.19 |
  | 2. An image from an earlier draft, no longer in sight, joins a message that waits | critical | 2.18 |
  | 3. A message with images goes out after another process, an unknown conversation or a look at the terminal | critical | 2.18 |
  | 4. Enter before the first answer of the host, or while a history is read with an empty composer, is not checked | critical | 2.11, 2.18 |
  | 5. A history out of reach counts as an empty one, and a list of sessions that is behind discards one that was read | high | 1.6 |
  | 6. A delivered message disappears after 8 s without a record | medium | 2.20 |
  | A page is gone after a change of windows, until it is read again | open point of 3 | accepted, the history is read again |
  | A chat opens in the new window although its user had chosen the terminal | open point of 3 | 2.21 |

  - Decision of the lead: one way out instead of another patch. Text used to wait in the composer and images in the message, with a check each. Now both leave the composer at once with one ticket, and one check decides, also directly before the typing. The keyboard follows only what is on the screen at that moment. An empty history needs proof, a message stays until its record appears, and the choice of the terminal goes along to another window.
  - The trial in the real window (5.3) showed that a narrow pane cuts off the switch between chat and terminal: 3.4.
  - The probes of the recheck are regression tests now, except for the accepted point, together with the cases that they led to. The second recheck covers the delivery, the keyboard, unreadable histories and unconfirmed messages.
  - Recheck 2 (2026-12-25): the same reviewer, revision d5e24476. All 21 targeted regression tests passed. It wrote ten more view tests and one for the host, again with a simulated CLI and synthetic histories. Verdict: changes required, five findings, all reproduced. Of the six earlier findings, 2 is fixed, and 6 in the reported sequence. The others have gaps that these findings name.

  | Finding | Severity | Decision |
  | --- | --- | --- |
  | 1. A message for a new conversation goes to a second one when the first name is gone before its history was read | critical | fixed: 2.22 |
  | 2. A terminal that lacks output takes keys and images, and an image outlasts another process during the check | critical | fixed: 2.23, 2.24, 2.25 |
  | A report of a question that is out of date, above the prompt of a shell | part of 2 | accepted: the user sees the terminal itself and types into it, as without a chat |
  | 3. A message that comes back takes the draft and the image of another conversation along | high | fixed: 2.26 |
  | 4. A state that cannot be read counts as none, so that a moved session looks new | high | fixed: 1.7 |
  | 5. While the agent works, a message without a record says "Waiting for its turn" beyond the minute, and the 33rd one replaces the oldest | medium | accepted: while the agent works this is true, and the minute counts once it rests. The bound of 32 stays. The design and the guide say so |

  - Decision of the lead: the causes and not the sequences. A new conversation has one name. The terminal is asked for its present screen, by every key as well. Drafts of two named conversations never mix. What cannot be read is not taken for what is not there. The one way out with one ticket and one check stays, and so do CRS-9, CRS-10 and **Edit** below a waiting message.
  - Found while correcting: messages of two conversations that come back at once, where the composer is for the one on display. A message whose new conversation nobody has read yet, which would be out of reach in a draft of its own and therefore stays in sight. A list of sessions during the check, which stops a message as well.
  - The probes are regression tests now, except for the accepted points, together with the cases next to them.
  - Recheck 3 (2026-12-25), of these four corrections only: the same reviewer, revision 0b785e04. All 14 targeted regression tests passed. It reproduced three sequences with a simulated CLI. The state that cannot be read is fixed.

  | Finding | Severity | Decision |
  | --- | --- | --- |
  | 1. While an agent starts, its process shows blank conversation A and then blank B. A message goes to B | critical | accepted: nothing has been said in either, and the message begins the conversation that the agent has. The first name binds a message once the agent is there, since something may be under way to it by then |
  | 2. During the check after a return, a nameless conversation or a question comes and goes, and the message still goes out | high | accepted: it goes to the conversation that its user saw, which is looked at again at the moment of typing. The rule that anything stops a message for good was stricter than its purpose |
  | 3. A picture that takes the place of another one, below the same words, moves to the conversation of the first | high | fixed: the draft is compared by its pictures and not by their number (2.26) |

  - Decision of the lead: the guarantee is the recipient at the moment of typing. The design and the spec say that now instead of listing sequences. No further recheck: the remaining correction is one comparison with a regression test that failed before.
- [ ] 6.2 Full check before merge as listed in AGENTS.md: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
