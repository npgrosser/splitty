## 1. Identification

- [x] 1.1 Read Claude Code's records for background sessions, displayed sessions, spare workers, parked jobs and the task of an unnamed session. Read the terminal size of a process on Linux and macOS.
- [x] 1.2 Combine the records with title, program status, size and visible text in one place, with a memory per foreground process.
- [x] 1.3 Pass terminal reports from the desktop to its agent host, locally, through the WSL helper and over an SSH host bridge. Send none to a host without `shown`.
- [x] 1.4 List Claude sessions without waiting for Claude's command, keep links through short outages and page long Codex threads from their end.

## 2. Chat

- [x] 2.1 Read the input line of each CLI from the active screen and type messages, commands, images and Stop there.
- [x] 2.2 Show the live terminal inside the chat for questions, pickers and the session list, without a resize of the PTY.
- [x] 2.3 Match sent messages with records, leave out internal records and offer histories for an unknown conversation.
- [x] 2.4 Remove the preview link, the clipboard handoff and the delivery receipts from the chat.
- [x] 2.5 Keep the pixels of the history while only the composer changes, and let the signs of a working agent move in steps.

## 3. Tests

- [x] 3.1 Unit (`host/identity/tests.rs`, `host/claude.rs`): attached workers, several clients, one session in two terminals, a parked session, the start command, a session on display without a name, a renamed session, equal names compared by text, Codex titles with and without a name, Antigravity titles.
- [x] 3.2 In-process (`host/tests.rs`, real PTYs): a CLI started by its version, its terminal size, Codex title and thread changes, a moved session with its earlier history, a failing Claude command, stale sessions keep their link, internal records and queued messages with images.
- [x] 3.3 In-process (`bridge/server.rs`): reports wait for `shown`, only the newest one crosses, a host without `shown` receives none, a lost connection ends the view without a repetition. Addressed delivery of older desktops keeps its tests in `host/tests.rs`.
- [x] 3.4 Unit (`workspace/agent`): input lines and dialogs of each CLI from recorded screens, what each CLI receives for text, images, tabs and terminal sequences, matching of sent messages with records of the same and of another conversation.
- [x] 3.5 In-process (`workspace/command_tests.rs`, view tests): typing with an unsent text in the line, a CLI that cannot keep it, commands, a shell in place of the CLI, a question in the middle of typing, an uncertain message, a question while the user writes, the session list, the size of the PTY, an unknown conversation with a current and an older host, a click beside the composer, images, a remote terminal and its loss, a chat opened after the terminal's last report.
- [x] 3.6 Unit (`terminal_engine/tests.rs`): the active screen keeps its rows whatever part of the scrollback is in view.
- [x] 3.8 Unit and in-process, after the review: a guess authorizes neither a message nor a setting and a choice outweighs it (`host/tests.rs`), restored and later words around a refused message, a repeated text, shell lines, copied borders and markers in a message, a scrolled line, a composer that keeps the keyboard, threads of the same name.
- [x] 3.7 Real CLIs in isolated homes with a local model server, in the real window: see the verification record. No new smoke test in the suite, because the CLIs cannot be part of it.

## 4. Documentation

- [x] 4.1 `docs/agent-sessions.md`, `docs/architecture.md`, `docs/native-ui-handoff.md`, `docs/protocol.ts`, `architecture/agent.c4` and `vendor/agentctl/README.md`.
- [x] 4.2 `openspec/open-decisions.md` with AFT-1 to AFT-9 and the points they supersede. Backlog entry for the connections that open at startup.

## 5. Completion of the first version

- [x] 5.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [x] 5.2 Full check before merge as listed in AGENTS.md, including the GPUI UI tests.

## Review record

Scope: the complete change against `71306184`, in a disposable copy. Reviewer: a model of a different family than the builder, without part in the work. It used simulated terminals, private PTYs and fake backends, no live CLI.

- **Review.** Probe: a picture without text is sent, and an approval question opens in the middle. Expected: no Enter. Observed: Enter. Ten findings, eight of them blockers. All were confirmed in the code and fixed.
- **First recheck.** Four findings resolved, six open in further cases, six new ones. The common cause was a comparison that ignored signs and accepted parts, and a retry guard bound to an address. Lead decision: rework both instead of single patches. The line is now compared by every visible sign, each part has to change it, Enter is pressed once, and the guard belongs to the draft.
- **Later rechecks of the open points only.** All findings are resolved except one: an unsent text equal to the message, with the cursor in front of it, on a terminal slower than 120 ms. Lead decision: backlog, because the only effect is the user's own text twice in one message. See "A message can go out twice in one over a slow connection" in the [backlog](../../../docs/issues/openspec-baseline-findings.md).
- The real CLIs showed what the simulation could not: dots that Codex draws around its line, its arrows beside a tall text, composed letters and emoji, a hidden cursor that OpenCode leaves behind, and a hint in its shell line. Each has a test from the recorded screen.

## Verification record

Real window in a private X server, real CLIs (Claude Code 2.1.356, Codex 0.179, Antigravity 1.6.2, OpenCode 2.0.29), isolated homes and local model servers, 2026-12-22 and 2026-12-23:

- Sessions of Claude Code: started plainly, sent to the background with `←`, opened from `claude agents` and `claude attach`, several clients at once, the same session in two terminals, `claude -c`, `/clear`, `/exit`.
- Codex with `--yolo` and with approvals, `/new`, `/resume`, two threads with the same first message. Antigravity with `/model`, `/new` and resume. OpenCode with a permission question.
- Messages in each CLI: short, several lines, 700 to 1,500 words, `ß`, emoji and Chinese, code blocks, a final `\`, a single `?`, copied borders and markers, shell commands with `!`. Every message arrived once and unchanged. Claude Code itself answers `/ text` with its hint about commands.
- Unsent text in Claude Code and Codex was put aside and not sent. OpenCode refused with the text intact.
- Pictures with and without text in Claude Code and Codex.
- Constant load of the agent host with an open chat: 3.4 s of processor time in 9 s before, 0.7 to 1.0 s after the buffered read.

Not run: a macOS or Windows device (type-checked for both targets), a real SSH host (covered by the bridge tests), the approval question of Antigravity, vim mode.

## 6. Findings from use

- [x] 6.1 Show the earlier history while a moved session has a transcript without messages, and join the part before a compaction (`host/tests.rs`, in-process).
- [x] 6.2 Skip torn records instead of rejecting the transcript (`host/tests.rs`, in-process).
- [x] 6.3 Take model and effort from the recorded result of their command (`host/tests.rs`, in-process).
- [x] 6.4 Enlarge images over the window from the recorded file. `Frame::pictures` announces it, `Picture` asks for it (`host/images.rs` and `picture.rs`, unit; `bridge/server.rs` and `workspace/command_tests.rs`, in-process).
- [x] 6.5 Fold images the agent looked at into the tool activity and count failed steps in place of an alarm (`workspace/command_tests.rs`, in-process).
- [x] 6.8 Give a picture its place in the text of a message: a mark in the composer, an attachment there in Claude Code and Codex, the path there in the others (`media.rs` and `typing.rs`, unit; `workspace/command_tests.rs`, in-process).
- [x] 6.9 Color the sign of an agent in its tab and drawer row, and give an agent without a sign the one of a resting program (`program_status.rs`, `drawer.rs`; checked in the real window).
- [x] 6.6 Independent review of this part by a non-builder from a different model family, with a recheck of confirmed blockers.
- [x] 6.7 Full check before merge as listed in AGENTS.md, including the GPUI UI tests.

Verified in the real window with Claude Code: a picture between other steps, zoom and drag, `/effort`, `/compact`, then `/background`, `claude agents` and the next message. Verified with the agent host on copies of real transcripts: 80 messages in place of none for a reopened session, 80 in place of 38 after a compaction and a move, both across a record of zeros.

### Review of section 6

Scope: the difference to the first version, in a disposable copy. Reviewer: a model of a different family than the builder, without part in the work, with its own probes against the host, the bridge and the views.

- **Review.** Probe: a session branches off, its origin goes on with a picture. Expected: the branch does not show it. Observed: the full picture could be fetched. Ten findings, nine fixed. Declined: a commentary that reads exactly "Tool image" is hidden.
- **Rechecks.** Two further rounds found remaining sequences in the way back through earlier sessions, a second Enter after a name before a picture, and wrong picture numbers. The two ways back were replaced by one (`Origins`), which shows nothing whose time of separation is unknown. Declined: blank lines between two pictures are dropped, because a line break typed alone could answer a question.
- **Last recheck.** Approved, all remaining findings resolved.
