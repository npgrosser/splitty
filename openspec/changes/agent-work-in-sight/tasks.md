# Tasks

- [x] 1.1 Host: show a chosen subagent of the terminal's conversation, without authority to send or set (`host/tests.rs`, in-process).
- [x] 1.2 Chat: chips, activity entries, the way back and the kept draft (`workspace/command_tests.rs`, in-process).
- [x] 1.3 Context share and bar (`chat/activity.rs`, unit).
- [x] 1.4 Lifetime of a session in the bar of terminal and chat (`agent/chat.rs`, unit; `workspace/command_tests.rs`, in-process).
- [x] 1.5 Links in messages (`workspace/command_tests.rs`, in-process).
- [x] 1.6 Update `docs/agent-sessions.md`.
- [x] 1.7 Check in the real window: Claude Code with two subagents and a background session, Codex with its context bar.
- [x] 1.10 Lay out only the messages in sight while a drag redraws the window (`workspace/command_tests.rs`, in-process).
- [x] 1.8 Independent review by a non-builder from a different model family, with a recheck of confirmed blockers.
- [x] 1.9 Full check before merge as listed in AGENTS.md, including the GPUI UI tests.
- [x] 1.11 Read the summaries of Claude Code (`host/tests.rs`, in-process; checked on a copy of a real transcript).
- [x] 1.12 Open the chat with the agent (`agents.openInChat`) and return to the terminal when it ends (`command_tests.rs`, in-process; window test).
- [x] 1.13 Settings section for the agents with an off switch for the whole integration (`agents.enabled`; `settings.rs`, unit; `command_tests.rs`, in-process).
- [x] 1.14 Picture marks as units of the composer, tiles of one height, and turning signs that can be seen to turn (`command_tests.rs`, `media.rs`, `working.rs`).
- [x] 1.15 Quieter bar, and the text of an active goal above the composer (`host/tests.rs`, `command_tests.rs`, in-process).
- [x] 1.16 Take waiting messages back into the composer (`typing.rs`; `command_tests.rs`, in-process; checked against the real CLI).
- [x] 1.17 A picture opens at the size that it keeps (`picture.rs`; `command_tests.rs`, in-process).
- [x] 1.18 Independent review of 1.11 to 1.17.
- [x] 1.19 Open the chat at once and say that the agent is starting (`host/index.rs`, unit; `command_tests.rs`, in-process; checked against the real CLIs).
- [x] 1.20 Independent review of 1.19.
- [x] 1.21 A shell left running is no work, and its output can be read in the activity (`program_status/tests.rs`, `host/activity.rs`, unit; `host/tests.rs`, `bridge/server.rs`, `command_tests.rs`, in-process).
- [x] 1.22 Messages of other sessions in a gray bubble on the left.
- [x] 1.23 Show a message at once while its pictures are stored (`command_tests.rs`, in-process).
- [x] 1.24 Pictures: final size at once, a clear loading sign, compressed transfer, no second transfer (`host/images.rs`, unit; `command_tests.rs`, in-process).
- [x] 1.25 Send thumbnails and outputs of tools to another machine once instead of with every change (`bridge/server.rs`, in-process).
- [x] 1.26 Enter counts while an earlier message is on its way (`command_tests.rs`, in-process).
- [x] 1.27 Independent review of 1.21 to 1.26.
- [x] 1.28 Copy the code of a block in a message (`command_tests.rs`, in-process).
- [x] 1.29 Independent review of 1.28. The confirmation stood at every block of a message; it now belongs to one block and the code that was copied.
- [x] 1.30 Let the agent take up at once what waits (`typing.rs`; `command_tests.rs`, in-process; checked against the real CLI).
- [x] 1.31 Independent review of 1.30, four rounds. Probe: the terminal holds unsent text with the cursor in front of it, and its redraw is late. Expected: only the waiting message goes out. Observed: the key was pressed with the text in the line. The key now follows only a line that is certainly empty. The last round passed.

## Review record

Scope: the difference to the commit before, in a disposable copy. Reviewer: a model of a different family than the builder, without part in the work, with its own probes against the host and the views.

- **Review.** Probe: a waiting subagent is on display, the user types and presses Enter. Expected: nothing reaches a terminal. Observed: the terminal of the conversation got the text. Six findings, all fixed: subagents without a recorded parent, a subagent that replaced a picked conversation, links opened by a drag, Shift or replaced text, a repeated Back, and a badge that claimed another terminal.
- **Rechecks.** Three rounds closed the remaining sequences and found no defect in the layout during a drag. Accepted: a link whose address is still being parsed while the button is down opens in its final form. It is the same link, and the time is that of one parse.
- **Review of 1.11 to 1.17.** Same rules, with probes against the matcher of the input line and the UI tests. Probe: two messages wait, the first is taken up, and the text is scrolled when they are taken back. Expected: the second message only. Observed: both. Five findings, all fixed: comparing and emptying a line that is not fully in sight, going on while somebody types there, hidden agent choices in the menu for new tabs, and a late move of the keyboard.
- **Rechecks.** Two rounds. The first found emoji that were taken for one another, a picture added while the line was emptied, and drafts lost when the integration is turned off. All fixed, the last round passed.
- **Review of 1.19.** Same rules, with probes against the UI tests. Probe: Enter while the CLI starts, then its session list opens and another conversation is chosen. Expected: nothing is sent. Observed: the message went into that conversation. Four findings fixed: this one, typing lost in a chat that is used again, a question drawn before the chat was there, and the send button. Accepted: a host on macOS cannot read arguments, so the chat opens after a second there, and a single word after the CLI counts as a subcommand.
- **Rechecks.** Two rounds. The first still lost typing while the host had not confirmed the wake of the chat. A start now does not wait for that. The last round passed.
- **Review of 1.21 to 1.26.** Same rules, with probes against the UI tests, the reader of outputs and the bridge. Probe: send a picture from a new conversation, open the session list while it is stored, and choose another conversation. Expected: nothing is typed. Observed: the picture went there. Seven findings, all fixed: this one, the same behind a hidden chat, an output file that could be exchanged between check and open, limits after a failed upload, the bound of the picture store, polling after the end of a shell, and a tail of one long line that appeared empty.
- **Rechecks.** Two rounds. The first found that a conversation without a name passed for a new one, that turning the integration off lost a message on its way, that thumbnails stayed uncompressed until the history changed, and that two tools with one id could swap their details. All fixed, the last round passed. Not covered: a live SSH connection with mixed versions, and hosts on macOS.
