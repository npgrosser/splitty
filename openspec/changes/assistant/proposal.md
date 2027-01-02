# Proposal

> Builds on [`dictation`](../dictation/proposal.md) (microphone, key, session with the speech service) and is archived after it. Related: `mcp-server` (the same actions for agents), `plugin-system`.

## Why

Directing several agents means finding the right screen and session, switching there and typing. One sentence often says all of it: "ask the Codex session in api why this takes so long". Splitty knows its screens, sessions and their states as data. An assistant inside it needs no picture of the screen and no simulated clicks, so it can act within about a second, and it can look for itself whether that has worked.

## What Changes

- **Off until the user turns it on.** The settings say beforehand that it is experimental, what it can do, and that it is used at the user's own risk. Until then there is no key, no sign and no command of it.
- **An assistant as a mode of the window.** `Alt+S` (`⌥⌘S` on macOS) opens a small panel that stays until the user closes it. While it listens, the user goes on talking as in a conversation: no call and no key before each request, corrections and further requests also while it works. Everything can be typed instead. Whether it listens as soon as it opens is a setting.
- **It works on goals.** Whatever the user wants is a goal in the panel. The assistant sees what has become of each step, puts right what has failed and goes on until the goal is reached or cannot be. It can wait for the end of a program or an agent and go on then.
- **It acts through a fixed set of actions**: show a screen or pane, open a screen with programs, split, run a command, press keys, write to an agent, read a chat or the visible text of a terminal, look at a picture that the window draws of itself, wait, rename, close, connect a host, and the commands of the command palette.
- **It works where the user looks.** Before it types or closes something, the window goes there. Reading may happen elsewhere and leaves a mark.
- **A gate instead of a question each time.** What can be undone begins at once. What could do harm waits for a click, a key or a spoken yes. Fixed rules decide the plain cases, and a model that knows only the user's own words and the action decides the rest. A setting makes everything wait.
- **It says only what the user cannot see**, in text: an answer to a question, a question of its own, or why something has failed.
- **The panel stays out of the way**: a small island that the user can move and that gives way while they type, or in the drawer above its destinations. What it answers stays there as messages. It shows the goals that it makes of the words, and the words themselves only on request. A row in the drawer opens it.
- **`gpt-6.1-terra` as the model** and `gpt-live-transcribe` for what is said, with the key from `dictation`.
- **It knows the tools of the user** from skills: files in their configuration folder that they write, or the assistant after a question.
- **Later stages**, each of its own: other engines, among them models and recognition on the computer.

Out of scope:

- Spoken answers, pictures of other programs, control of other applications.
- Work that goes on after the panel was closed.
- The Android app, and access for other programs to these actions (`mcp-server`).

## Capabilities

### New Capabilities

- `assistant`: that it is off at first, the mode and its ways in, listening, goals, the actions, what waits for the user, where it acts, what it says and keeps to itself, and hosts.

### Modified Capabilities

- `access-control`: the open microphone, what of the workspace goes to the service, who decides about an action, that text of terminals and agents has no authority, and that no program can address the assistant.
- `client-connections`: a close that the assistant wants and that its gate has let through needs no second confirmation, unless more would be lost with it than was known.
- `key-bindings`: Tab in the panel of the assistant. The held meaning of a key comes with `dictation`.
- `mux-protocol`: a service names the home of its user when a connection begins, so that `~` means the same for the assistant as in a shell there.

## Impact

- **`splitty-voice`**: an ear that cuts what is said into pieces, a transcription that stays open, and a conversation with a text model.
- **UI-free part**: the description of the workspace, the actions with their checks, the gate, the goals, and the instructions. It stays testable without a model.
- **Native app**: the mode with its panel, what became of a command in a terminal, a way to send that leaves the composer's draft alone.
- **Cost for the user**: measured at about 1 US cent for a request (0.8 to 2), and about 0.3 US cents for each minute of speech.

## Carried-over design notes

- 2026-12-30, from the measurements and the code read for `dictation`: design.md of this change.
