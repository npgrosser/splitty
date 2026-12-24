## 1. Host (`crates/splitty-agent`)

- [x] 1.1 `Frame::history_read`: false in the early frame unless the page of the same conversation is carried over, true in every complete one. A suspended panel releases its original pictures.
- [x] 1.2 `Row::fresh`: whether the process of the CLI is younger than 5 s, left out where its age is unknown.
- [x] 1.3 In-process (`host/tests.rs`, extend `manual_picker_and_watch_route_only_to_the_displayed_session`): a readable conversation is unread until its page is there, a wake with the same conversation keeps the page as read, no conversation counts as read. In-process (extend a test with a real PTY): the row of a CLI that has just started is fresh.
- [x] 1.4 `Frame::process` and `Frame::age` (`blank`, `own`, earlier, left out where nobody can tell), `Row::process`. The early frame keeps the `problem` of the page that it carries over.
- [x] 1.5 Unit (`a_conversation_is_as_old_as_its_first_record`): the age from the first record or the creation, with a page that does not reach the beginning. In-process (`host/tests.rs`, extend `the_title_of_a_codex_terminal_links_and_follows_its_thread` and `agy_presence_before_history_follows_first_and_later_entries_without_sends`): process and age in the frames, a conversation without a transcript is blank, and a failed read is still known as failed after a wake.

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
- [x] 2.10 What waits belongs to what its user saw (`agent/held.rs`): the conversation on display or the new one of one process, for 60 s, not beyond the switch to the terminal. Text that nobody has sent goes along with a new conversation or stays with a notice. Images wait for the same answer.
- [x] 2.11 In-process (the same file):
  - `a_held_message_goes_to_the_new_conversation_it_was_written_for`: nine answers of the host during a start and after a return, among them an existing conversation that is identified late and a fact that is missing.
  - `a_held_message_waits_a_moment_for_the_title_of_its_terminal`, `a_held_message_does_not_go_out_long_after_its_enter` (the terminal, a minute, the sleep of the machine).
  - `an_enter_before_the_host_is_sure_does_not_reach_another_conversation`, `a_draft_for_a_new_conversation_tells_when_another_one_is_there`, `a_first_message_with_images_goes_to_its_new_conversation_only`.
- [x] 2.12 A chat that rests forgets the screen of its terminal and reads it again on its return, once the terminal has all its output. In-process (`a_question_from_before_a_rest_gets_no_key`, `an_open_question_has_the_keyboard_again_after_a_look`): a question that is gone, one from the session list, a terminal that lacks output, one whose replacement waits, and one that is still open.
- [x] 2.13 Another window (`agent/moved.rs`): the contents of the panel go along with the parked terminal. In-process (`workspace/windows_tests.rs`, `a_chat_changes_windows_with_what_is_written_in_it` and `a_delivered_message_changes_windows_with_its_chat`): a draft with an image, in a new conversation too, a waiting message, one on its way, a chat behind its terminal, a window that closes. In `agent/moved.rs`: the words for every conversation and a choice by hand.
- [x] 2.14 Use of the terminal counts from its attachment, and only a CLI that has just started resets it. Turning the setting off ends a preparation. Title and status with the first request. In-process: `a_terminal_that_was_used_makes_way_only_for_an_agent_that_starts`, a case in 2.7, and both ways of opening in `a_new_agent_chat_knows_what_its_terminal_reported_before`.
- [x] 2.15 The two seconds of 2.1 belong to one conversation and begin after the start. In-process (extend `an_unread_history_is_not_empty_and_its_agent_not_ready`): a second conversation, and a history that could not be read.
- [x] 2.16 A delivered message keeps its chat awake for 60 s and then says that nothing has confirmed it. In-process: `a_chat_rests_although_nothing_confirms_its_message`, `a_message_that_waits_is_there_when_its_chat_returns`.
- [x] 2.17 A resting chat stays where the overview cannot know its agent. It asks for no usage limits, and once after its return. In-process: extend `the_terminal_is_back_when_the_agent_of_a_resting_chat_has_ended` and `a_chat_that_returns_waits_for_its_host` (`agent/chat/limits.rs`).

## 3. Window

- [x] 3.1 `workspace/working.rs`: the sign, used by the chat, a terminal without a picture, a Screen and a document.
- [x] 3.2 A terminal behind its chat is laid out with the size of its pane.
- [x] 3.3 In-process (`workspace/command_tests.rs`, view tests): the sign is there after 150 ms and not before. The covered terminal reports the size of its pane after the pane has changed, and a question sends no other size (`a_terminal_behind_its_chat_has_the_size_of_its_pane`). A Screen with a chat leaves without a drawing of the terminal (`workspace/screen_motion.rs`).

## 4. Client (`crates/splitty-client-core`)

- [x] 4.1 Attach the terminals in sight first, the others in a fixed order.
- [x] 4.2 In-process (`native_workspace/source.rs`, extend a test with the embedded service): the order of the attachments.

## 5. Documentation and trial

- [x] 5.1 `docs/architecture.md` (Agent session view), `docs/agent-sessions.md`, `docs/protocol.ts` (the new fields), `openspec/open-decisions.md` (CRS-1 to CRS-8).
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
  - The focused recheck is open.
- [ ] 6.2 Full check before merge as listed in AGENTS.md: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
