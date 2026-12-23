## Context

An agent CLI is an interactive program in a PTY that Splitty owns. The chat reads the CLI's records and shows them as a conversation. Before this change it also had to prove which conversation the terminal shows before it could send, because the message left through the provider's own service and not through the terminal.

Measured with Claude Code 2.1.356, Codex 0.179, Antigravity 1.6.2 and OpenCode 2.0.29 in isolated homes with a local model server:

- **Claude Code** hosts background sessions in workers. A terminal with `claude agents` or `claude attach` runs a client that connects only to a shared control socket, so neither its PID nor its sockets name the session. The attach journal lists a client only while it displays a session. A worker's record says `unwatched` within about 20 ms when no client displays it, and its private terminal always has the size of the one that shows it. The program status carries the same instant as the worker's status record. `←` moves a running session to the background under a new ID. Its transcript holds a title and settings before the next prompt, and after a compaction it starts there. The job names the origin until the session restarts. The transcript keeps it in `derived-from`.
- **Codex** names the thread in the terminal title, `<name> | <project>`, and sends a resume report (OSC 7577) only with a normal permission setup, never with `--yolo`. The kernel hides its working directory.
- **Antigravity** holds a lock on its conversation and reports a title in its program status after the first answer.
- `claude agents --json` took 5.05 s in some runs, several times in a row, and 0.1 s otherwise.

## Goals / Non-Goals

**Goals:** the chat works in every terminal that shows an agent, however the session was started or resumed. A message cannot reach another conversation than the one on the screen. A wrong or missing identification costs a history, never a message.

**Non-Goals:** steering a session that no terminal shows, replacing the CLI's interface, supporting every CLI version forever without changes.

## Decisions

### The chat types into its terminal

A message becomes keystrokes for the PTY of the same pane, then Enter. This is the one route that every CLI supports for everything: text, commands, skills, images, `←` and Esc. The recipient is what the terminal shows, so the identification of the conversation has no part in delivery.

Rules for typing:

1. The desktop reads the active screen of its own emulator and looks for the CLI's input line: between two horizontal lines for Claude Code and Antigravity, a marker with a visible cursor for Codex, a box with a bar and the name of the agent for OpenCode. A CLI without a known line receives nothing, because a visible cursor alone could be that of the shell after the CLI has ended.
2. Without an input line nothing is typed. The message stays in the composer. A cursor at the start of a line with text can stand before a hint or before a draft. The key for the end of the line decides, because only a draft lets the cursor move.
3. Text that was not sent is put aside with the CLI's own key: Ctrl+S in Claude Code, which restores it later, Ctrl+C in Codex, which keeps it in the history. Other CLIs refuse, and the user decides.
4. Claude Code receives 128-byte writes, because it treats a large single write as a paste and marks pasted text as less trusted. Each write waits until the line shows the one before, so a question that opens meanwhile meets at most one of them. Above 8,000 characters the text goes in as a paste. The other CLIs take a bracketed paste literally. Typed characters can be keys for them: Antigravity runs a command for `ß`, which is Option+S on a Mac. Pictures go in where the draft has their mark. Above 900 characters they go in front, because Codex folds a longer paste and its line would no longer show the whole text. Control characters are removed, so a message cannot close the paste or press a key. A leading `!` is typed alone, because it is the key for a shell command in every CLI. A space follows a final `\`, which would otherwise turn Enter into a new line, and a single `?`, which would open the help.
5. Enter follows only while the line holds this message and nothing else. Every visible sign and the number of attachments count. Only a line that the CLI marks as scrolled, or a tall one in OpenCode, may show the end alone, and a command may have a hint behind it. Letters are compared in their composed form and a group of emoji as one sign, because the CLIs change both.
6. Enter is pressed once. Only a command or the name of a file or skill gets up to two more, because a completion menu can take the first. There is none while Claude Code keeps a text that it will put back, since that text can be the same.
7. A message is typed once. Afterwards it is either sent, or returned to the composer with the terminal in view, in front of what was written meanwhile. The draft then needs a click until it is sent or empty. A command in front of other words becomes part of a message, so it does not take them along.

*Alternatives.* The provider services (before this change) differ in meaning from typing and cover neither dialogs nor all CLIs. Codex's app server is an official interface for several clients, but it lists no clients for a thread, so the terminal question remains. The Agent Client Protocol starts an agent of its own and cannot attach to a running terminal interface.

### The terminal appears inside the chat

A question, a picker and the session list are screens of the CLI. Rebuilding them would need a parser for each screen of each version. The chat instead embeds the live terminal of the same pane while the input line is missing, the program status says `blocked`, or the title names the session list. The PTY keeps the size of the pane, so opening the chat or a dialog redraws nothing, and the lower rows are shown when less room is available. The end of the screen counts, because questions stand there. A hidden cursor moves the visible part only for Claude Code, which leaves it at the current choice. Words in the composer stay there and keep the keyboard, so none of them answers a question. The composer also stays while it has the keyboard and all words are deleted, because the next letter would answer otherwise.

### Identification by observation

The desktop passes on what the terminal reports: title, program status and, only while the host asks, the visible text. The agent host combines this with the CLI's records. For a Claude client the first match decides:

| Evidence | Certainty |
| --- | --- |
| The title is that of the session list | list |
| The title is the name or task of exactly one session | certain |
| Exactly one session changed its status in the same 40 ms | certain |
| No journal entry for this client | list |
| Earlier link whose text was on the screen under the same title | likely |
| The only displayed session whose worker terminal has this size | likely |
| Earlier link under the same title, or a rename within 10 s | likely |
| ID or name of the start command, before the first change | likely |
| The only candidate | likely |
| Otherwise | compare the visible text |

A likely answer is shown at once and confirmed with the visible text. It grants nothing: a choice of the user outweighs it, a Codex setting needs a certain one, and a desktop that sends no reports receives it as a suggestion, because it would send to a link. Three-word sequences that only one candidate contains count. One suffices when every displayed session was readable, because the screen must show one of them. Four are needed otherwise, and sixteen when some candidate could not be read.

For Codex the resume report decides, then the name in the title. A title with only the project means a thread without a name. Of several threads with the same name, the one whose last change falls into the second of the last program status is likely. Antigravity's lock leads to its process. A CLI that hosts its own session is matched by its process, as before.

*Alternatives.*

- **Hooks or a plugin in each CLI.** Hooks of a background session run in its worker, without the pane that displays it, so they do not answer the question for `claude agents`. They would also change the user's CLI configuration and miss sessions that already run.
- **Starting every CLI through Splitty.** It would exclude sessions started by hand in any terminal, which is the common case.
- **Existing tools.** Orca combines managed hooks with typing into the PTY, Ghostex observes records without hooks and also types, herdr reads process names and output, hcom and open-agent-bridge need their own launcher. None offers a library that tells which session an unmodified terminal shows. They confirm the direction: those that work with a running terminal type into it.

### The library reads

`vendor/agentctl` keeps discovery, status, histories, usage and images. Its inbox and queue stay available for older desktops and are no longer used by the chat. Claude sessions come from Claude's records, and names from the command are added when it answers, for at most 400 ms per listing. A Codex history is paged from its end, up to 600 items.

### What the chat leaves out

Reminders, skill texts, image paths, command wrappers and the placeholder after an interrupted turn are records for the model or for the CLI. They are dropped by the flag that the CLI sets, or shown as the command they stand for. Text that merely looks like such a record stays.

## Failure modes

| Case | Result |
| --- | --- |
| The conversation is not identified | The chat says so after 2 s, offers recent histories, and messages arrive |
| A wrong history is shown | The message still reaches the terminal. Its record is not found and the copy disappears after the turn |
| A dialog opens while text is typed | The text does not appear in a line, so no Enter follows. The message returns to the composer and the terminal is shown |
| The CLI changes its layout | The input line is not found and the chat shows the terminal, which stays usable |
| The terminal is lost while typing | Typing ends and nothing is repeated. The chat closes with its connection, as before |
| The agent host is lost or slow | No history. The terminal works, and an earlier link survives a short outage |
| Two sessions with the same name, size and text | The chat may show the other history until one of them changes |

## Compatibility

`shown`, `compare`, the terminal reports of the agent list and `Observe` are optional additions to the private agent messages.

| Desktop | Agent host | Result |
| --- | --- | --- |
| new | new | as described |
| new | older | The host's frames carry no `shown`, so the desktop sends no `Observe`, which would end the stream. The overview's query carries `facts`, which the host ignores. The history follows the host's own link. Without one the chat offers histories. Typing works |
| older | new | The desktop never reports. The host links it only on certain evidence or its explicit choice, suggests a likely conversation, and takes addressed messages after a fresh check |

The Windows app ships with its WSL helper, so both sides match unless an older backend is selected by hand.

## Risks / Trade-offs

- **The input line is read from the screen.** A new CLI version can change it. The failure is visible and safe: the chat shows the terminal. The layouts are in one module with tests from recorded screens.
- **Claude's records are not a public interface.** Every reader treats a missing field as unknown. The title, the program status and the visible text remain.
- **Visible text leaves the desktop process** for the agent host of the same user on the machine that runs the terminal. It is requested only for a comparison and is neither stored nor logged.
- **A slow terminal** can hide an unsent text that equals the message and stands behind the cursor. Both then go out as one.
- **Text put aside in Codex** is found in its history with the arrow key, not restored by itself.

## Architecture impact

No new component. One new relationship in `architecture/gpui.c4`: the workspace reads the active screen of the terminal engine to find an agent's input line. `architecture/agent.c4` and `architecture/landscape.c4`: the descriptions of the agent host and its subscriptions, which now take terminal reports. `docs/architecture.md`: "Agent session view" and "Pasted Images".

## Provisional decisions

All 2026-12-22, provisional, tbd.

- **AFT-1** Messages are typed into the terminal instead of sent through provider services. Supersedes the delivery part of AT1, AR1, C1 and ACI-1. Alternative: provider services where they exist.
- **AFT-2** Unsent text in the CLI's line is put aside (Claude Code, Codex) so that a message can go out. Alternative: refuse and show the terminal.
- **AFT-3** Texts up to 8,000 characters are typed for Claude Code, everything else is pasted. Alternative: always paste, which Claude Code trusts less.
- **AFT-4** A likely conversation is shown before the visible text confirms it. Alternative: wait for the confirmation.
- **AFT-5** The visible text is passed to the agent host on request. Alternative: leave such cases to a choice by the user.
- **AFT-6** A click beside the composer keeps typing in the composer. Alternative: ignore the keys.
- **AFT-7** A CLI without a known input line gets its history and the embedded terminal, and nothing is typed. Alternative: type at a visible cursor, which can be that of a shell.
- **AFT-8** An unnamed Claude session shows the task Claude recorded for it. Alternative: its ID.
- **AFT-9** The Codex setting for the next turn stays a request to its service (C2). All other settings are commands in the terminal, which supersedes A1.
