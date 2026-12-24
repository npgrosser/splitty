# Design

## Context

Recorded in a release build on Windows, two terminals side by side with histories of 2 MB, `agents.openInChat` on:

| After the start | On the screen |
| --- | --- |
| 0.8 s | both terminals |
| 0.94 s | two empty chats, "Looking for this conversation…" |
| 1.38 s | "No messages yet" and "Ready" |
| 1.5 s | the histories, one after the other |

A tab that comes into sight for the first time shows "No messages yet" and "Ready" and has its content 0.1 s later. The causes:

- `watch_agent_starts` opens a chat as soon as the overview names an agent, and only in a pane in sight.
- The host sends the selected conversation before it reads the history, so that its status does not wait. This early frame looks like that of an empty conversation.
- An answer of the overview that was made before a terminal was asked about counts as "no agent there". The agent then looks like one that has just started, and the chat says "Starting…".
- The chat takes the title of its terminal from the Screen in sight. For another Screen it reports no title, and the host has less evidence.
- A terminal behind a chat is not laid out. Its program keeps the size it had before.

A panel in sight or not reads its history again whenever the transcript grows, and checks it every second.

## Goals / Non-Goals

**Goals:** one switch from the terminal to a finished chat. No false statement before the history is read. Hidden chats that cost nothing and are there at once. The rule that nothing is typed before the conversation of the terminal was resolved again.

**Non-Goals:** the loss of a connection or of the local service, and any stored state.

## Decisions

### The host says whether the history is read

`Frame::history_read` is `false` in the early frame and `true` in every complete one, also when there is nothing to read or the reading failed, which `problem` tells. An early frame that carries the page of the same conversation over keeps the value of that page together with its `problem`, so a failed read never looks like an empty history. A host without the field leaves it out. Then a readable conversation without messages, tools and context counts as unread until 2 s have passed, the time after which the chat also stops looking for an unknown conversation. These 2 s start again with every conversation, and not before the agent is up.

*Alternative:* withhold the early frame. It carries questions and status, which must not wait for a long history.

### A chat that opens by itself is prepared behind the terminal

The panel is created without being shown (`Start::Preparing`). It takes the place of the terminal when it is complete: `history_read`, the conversation identified or given up after 2 s, and the input line found or known to be missing. The last condition keeps a question from opening inside the chat just after the switch. A new conversation is complete without a history.

Whoever uses the terminal keeps it: a key, a paste, a mouse press, a selection or scrolling since the terminal was attached. The discovery of an agent does not reset that, because the first answer of the overview can be from before anybody asked about this terminal. Only an agent that has just started (`fresh`) does, since what was typed has started it. 15 s without a complete chat keep the terminal too, which leaves time for a slow or remote host. Then the user has the last word until the agent ends, as after going back by hand. Turning the setting off ends a preparation. While a chat is on its way the bar above the terminal is left out, so that the pane changes once.

A panel gets the title and the status of its terminal with its creation, in both ways of opening. A quiet terminal does not report them again, and without them the host could identify the wrong conversation.

An agent whose process is younger than 5 s and that was started for its interface opens at once with "Starting…", as before. The host knows the age (`Row::fresh`), so neither an early answer of the overview nor a tab that was hidden for hours can be taken for a start. An agent known to be older needs no second of proof that it stays.

*Alternatives:* open at once and fill, which is the behavior to correct. Remember the surface of each pane in a file: also one switch, but more state that can be wrong.

### A chat out of sight rests

One function decides which chats are awake: those in sight, those in preparation, and those with something under way (a message being typed, stored or not yet recorded, a setting being applied, a CLI starting). A message that the terminal has received counts for 60 s. Some are never confirmed, because the host cannot identify the conversation or read its history, and would keep it busy for ever. After that the message says that the history has not confirmed it, until the history does. All others are suspended with the existing request, after which the host does nothing for them. It runs whenever the window is drawn, which every change of visibility causes. The switch between Terminal and Chat uses it too.

Terminals out of sight get their chat in advance: those of the shown Screen first, one at a time per host, no more than twelve chats in a window. A chat that is not complete after 5 s gives way to the next one and is prepared again when its pane comes into sight. A suspended panel on the host releases the original pictures (up to 24 MiB). A click on one reads it from the history again.

What depended on a hidden panel that was awake:

| What | Where it comes from while the chat rests |
| --- | --- |
| Notifications, unread marks, status in tabs and drawer | The program status and the terminal, never the panel |
| The agent's sign in tab and drawer | The overview once the panel does not know it |
| Drafts, pictures in the composer, scroll position | The panel, which stays |
| A message being typed or stored, or waiting for the agent's input line | The panel stays awake |
| A message waiting for its record | The same for 60 s. Later its record appears after the return |
| The end of the agent | The overview: after a second without the agent the pane shows its terminal. It cannot answer for a terminal whose process it does not know. Such a chat stays |

*Alternative:* keep hidden chats awake and poll less. Their cost comes from reading a growing transcript, not from the interval.

### Coming back

The panel paints its last page when the overview names the same conversation, or when both know a new one of the same process, and asks the host as before. The header keeps its state, and the composer says that it checks the terminal only when that takes longer than 150 ms. Nothing is typed before the host has answered.

What the panel knew about the screen of its terminal ends with the rest. A question can be answered meanwhile, or another program be in front, and a key typed on the return must not reach it. So the keyboard belongs to the composer until the screen was read again, from a terminal that has received all its output. This reading starts with the return, with the host's answer and with every change of the terminal, never by polling. A question that is still open gets the keyboard then, unless somebody writes already.

### A waiting message belongs to what its user saw

Enter counts at once while an agent starts, while a returning chat is checked and while the host still reads the history of a conversation that has just shown up. The message goes out later, when the terminal may show something else. A new conversation has no name to know it by, and nearly every agent that starts names it during the wait: Claude Code registers 0.6 to 3.6 s after its process has started. So the host tells two more facts. `Frame::process` is the process of the CLI (PID and start time). `Frame::age` compares the conversation with it: `blank` without any record, `own` with records of which none is older than the process, otherwise an earlier one. It is left out while the history is read, and where nobody can tell because the page does not reach the beginning.

| What the host finds during the wait | The message | A text that nobody has sent |
| --- | --- | --- |
| The same conversation, or still the new one of the same process | goes out | stays |
| The new one with its name: same process, `blank` | goes out | goes along |
| Same process, `own` | is not sent | goes along |
| Anything else: an earlier conversation, another process, a missing fact | is not sent | stays in sight with a notice |
| Another conversation than the known one, also after `/clear` or `/resume` | is not sent | stays a draft of its own conversation |

"Is not sent" means that the text stays in the composer and the chat says so. The wait also ends this way with a question or a list of sessions, with the switch to the terminal, when the Screen goes to another window, and after 60 s by the clock, so that a message does not go out after the sleep of the machine. Leaving the tab does not end it. A message whose images are stored by then waits for the same answer, also for 60 s. The storage itself has no such limit, since a slow connection needs its time. A text that stayed in front of another conversation goes back to its own when that returns.

*Alternatives:* end the wait with every name. That is simpler and breaks the first message to an agent that starts, which the chat invites to write. Or take the next conversation of the same CLI for the new one, as before: that sent messages to earlier conversations.

### Another window

A Screen changes windows with its terminals, which are handed over as they are. A panel cannot go along: its two input fields, their subscriptions, the reader of the host and the tasks of a delivery belong to the window that created them. So the window that loses the Screen leaves the contents next to the terminal, and the other window builds a panel of its own from them: the drafts of every conversation with their images, the messages without a record, a conversation picked by hand and the notice above the composer. A chat that was on display is on display there. Text without a waiting Enter takes the same way.

A waiting message ends with the notice, since its conditions are checked by the panel that is gone. A message that is being typed or stored comes back as a draft that needs a click, because nobody can tell the other window whether it has arrived. The history is read again.

*Alternative:* one panel per terminal for all windows. Input fields are bound to a window by the toolkit.

### One sign

`workspace::working::Wait` stands in the middle of its surface, with the turning mark and a few words. It appears after 150 ms and stays the same element while the reason changes, so a chat does not start over between looking for the agent and reading the history. A terminal waits until it is attached.

### The size of a covered terminal

The chat lays its terminal out with the width of the pane and the height below the header, which is what the embedded terminal of a question uses. So a question neither resizes the program nor redraws it.

The slide from one Screen to the next draws the terminals of the Screen that leaves. Behind a chat that would be the wrong picture, and with the layout there always is one. A Screen that shows a chat changes without the slide.

## Failure modes

| Case | Result |
| --- | --- |
| The host never answers | The terminal stays. After 15 s the bar offers the chat |
| The history takes longer than 15 s | The same. Opened by hand, the chat says that it loads |
| The conversation cannot be identified | The chat opens after 2 s with recent conversations to choose from |
| The agent ends during the preparation | The terminal stays |
| The agent ends while the chat rests | The pane shows its terminal again |
| Another conversation was opened in a resting terminal | The old page is not painted. A waiting message is not sent |
| An earlier conversation is identified late, behind a new one | The same. The text stays in sight with a notice |
| The host does not answer a waiting message | It ends after 60 s with the notice |
| A question was answered while the chat rested | The keyboard is in the composer until the screen was read again |
| A terminal lacks output on the return of its chat | The same, until its replacement is complete |
| A delivered message is never recorded | The chat rests after 60 s, and the message says that it is not confirmed |
| A Screen changes windows during a delivery | The text comes back as a draft to check. It can have arrived |
| A panel goes in and out of sight quickly | The resume sequence tells the frames apart, as before |
| The window is minimized | Nothing is drawn, so nothing changes until it is back |

## Compatibility

| Desktop | Host | Result |
| --- | --- | --- |
| new | new | as described |
| new | older, with a resume sequence | Preparation, rest and return work. An empty history counts as read after 2 s, "Starting…" does not appear, and an agent proves itself for a second. Without `fresh` the command that starts an agent counts as use of the terminal, so its chat does not open by itself. Without `process` and `age` a waiting message goes out only as long as the new conversation has no name, and a new conversation returns without its page |
| new | older, without a resume sequence | Its open chats stay awake |
| older | new | The desktop ignores the new fields (`history_read`, `process` and `age` of a frame, `fresh` and `process` of a row) |

## Risks / Trade-offs

- **A returning chat is a moment behind.** What the agent wrote meanwhile appears after the check. Before, a hidden chat was always up to date and paid for it.
- **Twelve chats in advance are twelve histories read once** at a start, one after the other per host. Terminals without an agent cost nothing.
- **The terminal stays longer in sight** than before, by the time that the empty chat was shown.
- **A first message can come back** when its new conversation already has a record, for example because somebody has typed into the terminal at the same time. The user sees the conversation then and presses Enter again.
- **A covered terminal reports its size.** Its program redraws once when the pane has changed, unseen, instead of later in sight.

## Architecture impact

None in `architecture/*.c4`: no new module or relationship. `docs/architecture.md`, "Agent session view": the paragraphs about histories and the desktop.

## Provisional decisions

All 2026-12-24, provisional, tbd.

- **CRS-1** Whoever types, clicks or scrolls in the terminal before its chat is complete keeps the terminal until the agent ends, and so does a wait of 15 s. Alternative: the chat takes its place whenever it is complete.
- **CRS-2** Enter in a returning chat counts at once and sends after the check, for at most 60 s and only to the conversation its user saw. Alternative: the composer is locked until the host has answered.
- **CRS-3** Up to twelve chats in a window are prepared out of sight, one at a time per host. Alternatives: only on display, or all of them.
- **CRS-4** A chat out of sight rests, so what the agent wrote meanwhile appears a moment after the return. Alternative: keep it awake at the cost of processor time.
- **CRS-5** An empty history of an older host counts as read after 2 s. Alternative: never say that it is empty.

2026-12-25, provisional, tbd.

- **CRS-6** A waiting message follows a new conversation to its name only if the process is the same and no record is there. Everything else gives it back with a notice, on older hosts every name does. Alternative: every name gives it back.
- **CRS-7** A chat changes windows with what is written in it, and a waiting message ends there with a notice. Alternative: the message waits on in the other window.
- **CRS-8** A delivered message that nothing confirms keeps its chat awake for 60 s and says from then on that it is not confirmed. Alternative: it disappears after that time.
