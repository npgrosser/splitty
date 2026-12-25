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

### A history out of reach makes no conversation new

A message may follow a new conversation to its name only if that has no history, so the host needs proof of it. The adapters tell a transcript that does not exist from one that they cannot reach (`Error::is_unrecorded`). It does not exist when every project folder could be searched, or when Claude Code has not created one in a home that is there. A folder without permission, a link that leads nowhere or a file that cannot be read shows "History unavailable" and leaves the age of the conversation open. The same goes for a session that was moved from another one whose transcript is not found, and for one whose state in `jobs`, which would tell of a move, is out of reach, torn or of nobody. A transcript of Claude Code without messages belongs to a session that was moved or reopened, so it proves nothing either. On the way back through earlier sessions one out of reach ends the search, since an older one cannot stand for it. What was read counts in any case, also if the list of sessions did not know the file yet.

One folder that nobody can search therefore keeps every conversation without a record open. A message written during its start comes back then.

*Alternative:* count what cannot be read as empty, as before. That sent messages to conversations with a past.

### A chat that opens by itself is prepared behind the terminal

The panel is created without being shown (`Start::Preparing`). It takes the place of the terminal when it is complete: `history_read`, the conversation identified or given up after 2 s, and the input line found or known to be missing. The last condition keeps a question from opening inside the chat just after the switch. A new conversation is complete without a history.

Whoever uses the terminal keeps it: a key, a paste, a mouse press, a selection or scrolling since the terminal was attached. The discovery of an agent does not reset that, because the first answer of the overview can be from before anybody asked about this terminal. Only an agent that has just started (`fresh`) does, since what was typed has started it. An older host does not tell. There the window has to have seen the terminal without an agent for two seconds, twice as long as its host takes for a new answer. 15 s without a complete chat keep the terminal too, which leaves time for a slow or remote host. Then the user has the last word until the agent ends, as after going back by hand. Turning the setting off ends a preparation. While a chat is on its way the bar above the terminal is left out, so that the pane changes once.

A panel gets the title and the status of its terminal with its creation, in both ways of opening. A quiet terminal does not report them again, and without them the host could identify the wrong conversation.

An agent whose process is younger than 5 s and that was started for its interface opens at once with "Starting…", as before. The host knows the age (`Row::fresh`), so neither an early answer of the overview nor a tab that was hidden for hours can be taken for a start. An agent known to be older needs no second of proof that it stays.

*Alternatives:* open at once and fill, which is the behavior to correct. Remember the surface of each pane in a file: also one switch, but more state that can be wrong.

### A chat out of sight rests

One function decides which chats are awake: those in sight, those in preparation, and those with something under way (a message being typed, stored or not yet recorded, a setting being applied, a CLI starting). A message that the terminal has received counts for 60 s. Some are never confirmed, because the host cannot identify the conversation or read its history, and would keep it busy for ever. After that the message says that the history has not confirmed it, as soon as the agent rests. While the agent works, it says "Waiting for its turn", which is true as well. The message stays until the history shows it, however long that takes, unless 32 messages are there without a record: then a new one takes the place of the oldest that has gone out. All others are suspended with the existing request, after which the host does nothing for them. It runs whenever the window is drawn, which every change of visibility causes. The switch between Terminal and Chat uses it too.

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

What the panel knew about the screen of its terminal ends with the rest. A question can be answered meanwhile, or another program be in front, and a key typed on the return must not reach it. So the keyboard belongs to the composer until the host has answered and the screen was read again, from a terminal that has received all its output. This reading starts with the return, with the host's answer and with every change of the terminal, never by polling.

A question gets the keyboard only after a look at the screen in the same step, on a return as well as in a chat that stayed awake, unless somebody writes already. While it has the keyboard, every change of the terminal is looked at at once. So the composer has it back with the change that ends the question, before the next key. An input line on the screen counts more than a report that the agent waits.

A terminal can lack output that its program has drawn, until its replacement is complete. Nothing tells the chat when that begins, so `Terminal::screen` gives nothing meanwhile, and whoever asks has to wait. Each key is decided in the same way, in one step with a look at the screen: the terminal inside the chat hands over what the user enters (`terminal::Entered`), and the question gets it only if the screen shows it now. Everything else goes into the composer together with the keyboard, typed, composed or pasted. An Enter among it sends nothing. A terminal that the user has opened there takes everything, as without a chat.

*Accepted:* a report that the agent waits can be out of date while a shell shows its prompt. Nothing on the screen tells the prompt from a question, so it gets the keys. Its user sees it and types into it as without a chat.

### A message belongs to what its user saw

Enter takes the words and images out of the composer at once, exactly as they are on display, into a message that stands in the chat (`workspace/agent/outgoing.rs`). Nothing that is written or comes back later can join it. It may have to wait while an agent starts, while a returning chat is checked, while the host still reads the history of a conversation that has just shown up, while its images are stored, and behind an earlier message. The terminal may show something else by then. So each message carries a ticket: the conversation on display, the process that showed it, and the time of Enter. For a new conversation the ticket takes its name as well, the first one that this process shows at Enter or later. There is no second one: whatever comes under another name is another conversation, however new it is.

A new conversation has no name to know it by, and nearly every agent that starts names it during the wait: Claude Code registers 0.6 to 3.6 s after its process has started. So the host tells two more facts. `Frame::process` is the process of the CLI (PID and start time). `Frame::age` compares the conversation with it: `blank` without any record, `own` with records of which none is older than the process, otherwise an earlier one. It is left out while the history is read, where it cannot be reached, and where nobody can tell because the page does not reach the beginning.

One function decides about a ticket: go, wait, or stop with a reason. A loop asks it every 50 ms, for text and images alike. Typing asks it once more in the same step as each key until the text has begun, because putting aside what stands in the terminal's line takes up to a second. A message goes only when all of this holds:

- The chat is the surface of its pane. It ends with the attachment of its terminal.
- The host has answered since the agent has started or the chat has returned, and the screen was read after that. An input line on the screen alone is not enough.
- The history was read.
- Conversation and process are those of the ticket, or the new conversation of this process has got its name.

| What the host finds during the wait | The message | A text that nobody has sent |
| --- | --- | --- |
| The same conversation, or still the new one of the same process | goes out | stays |
| The new one with its name: same process, `blank` | goes out | goes along |
| The same with `own` | comes back | goes along |
| Anything else: an earlier conversation, a second name, another process, a missing fact | comes back | stays in sight with a notice |
| Another conversation than the known one, also after `/clear` or `/resume` | comes back | stays a draft of its own conversation |

A question, a list of sessions and the switch to the terminal stop a message too, and so do 60 s by the clock, which also run while the machine sleeps. Only the storage of images does not count, since a slow connection needs its time. What has stopped a message does so for good, even if it is over a moment later: whoever sent it has not seen that. Another process and another conversation with a name count from the first complete frame on, also while the chat is still checked and the message would have to wait anyway. A question or a nameless conversation that comes and goes within that check has no effect. What the check guarantees is the recipient: at the moment of typing it has to be the conversation that the user saw, whatever was there in between. Leaving the tab does not stop a message.

A start is an exception. The host may still tell of the agent before, so names do not count until the agent is there. Nobody has said anything in the new conversation by then, so the message begins whichever blank one the agent shows once it has started.

A message that comes back stands in the composer in front of newer words, with the reason above. It needs a new Enter. The messages behind it come back with it, so that their order stays. **Edit** below a waiting message does the same without a reason.

Drafts of two conversations with a name never mix. If another one is on display, the composer takes a message only when it is empty, and those of the conversation on display come first. The text goes back to its own conversation when that returns, unless somebody has changed it. Otherwise it is in front of the draft of its own conversation at once, and the notice says so. What was written for a new conversation whose history nobody has read yet joins the draft on display instead, in sight, and stays with it: there may be nothing to go back to.

Some agents name their conversation only in the title of their terminal, a moment after the start. A message waits 2 s for that. Then the chat says that nobody can tell the conversation, and that messages reach it all the same. Only a message that was sent below these words goes out there, as long as the process is the same.

*Alternatives:* keep the text in the composer until it goes out. Then other drafts can join it, and text and images need a check each. End the wait with every name: simpler, and it breaks the first message to an agent that starts, which the chat invites to write. Take the next conversation of the same CLI for the new one, as before: that sent messages to earlier conversations.

### Another window

A Screen changes windows with its terminals, which are handed over as they are. A panel cannot go along: its two input fields, their subscriptions, the reader of the host and the tasks of a delivery belong to the window that created them. So the window that loses the Screen leaves the contents next to the terminal, and the other window builds a panel of its own from them: the drafts of every conversation with their images, the messages without a record, a conversation picked by hand and the notice above the composer. A chat that was on display is on display there. Text without a waiting Enter takes the same way.

A message that has not gone out ends with the notice, since the panel that checks it is gone. One whose typing has begun comes back as a draft that needs a click, because nobody can tell the other window whether it arrives. The history is read again.

The choice of a surface goes along as well, so a terminal that was chosen instead of its chat stays one. The overview of the other window can be older than the terminal there and say that no agent runs in it. The choice therefore holds until that overview has seen the agent, and from then on until the agent ends, as before.

*Alternative:* one panel per terminal for all windows. Input fields are bound to a window by the toolkit.

### The bar above a chat and its terminal

The buttons at the right end never shrink, so the switch between chat and terminal is there at any width. They lose their words before anything beside them is shortened, first those that only a chat has. So the switch keeps its place in most panes when it is used. In the shortest form host, title and state are shortened, the host first, which the drawer names as well.

The bar lays out all its forms and draws the first one that fits (`workspace/agent/fitting.rs`). The width of a text depends on the font of the system, so a limit in pixels is wrong on one of them.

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
| Another conversation was opened in a resting terminal | The old page is not painted. A waiting message comes back |
| An earlier conversation is identified late, behind a new one | The same, with a notice |
| A new conversation has its name, and another new one follows | The same |
| A message comes back while the composer has a draft of another conversation | It is in the draft of its own one, as the notice says |
| The host does not answer while a message waits | It comes back after 60 s |
| A history cannot be reached | The chat says so, and the age of its conversation stays open |
| A question was answered while the chat rested | The keyboard is in the composer until the screen was read again |
| A question ends while it has the keyboard | The composer has it with the next key |
| A terminal lacks output on the return of its chat, or while a question has the keyboard | The same, until its replacement is complete |
| A terminal lacks output while a message is typed | The typing goes on with the replacement. After 4 s the message comes back, and may have arrived |
| A delivered message is never recorded | The chat rests after 60 s, and the message says that it is not confirmed once the agent rests |
| A Screen changes windows during a delivery | The text comes back as a draft to check. It can have arrived |
| A panel goes in and out of sight quickly | The resume sequence tells the frames apart, as before |
| The window is minimized | Nothing is drawn, so nothing changes until it is back |

## Compatibility

| Desktop | Host | Result |
| --- | --- | --- |
| new | new | as described |
| new | older, with a resume sequence | Preparation, rest and return work. An empty history counts as read after 2 s, "Starting…" does not appear, and an agent proves itself for a second. Without `fresh` an agent opens its chat by itself if the window has seen the terminal without one for two seconds. A command that is typed sooner counts as use of the terminal. Without `process` and `age` a waiting message goes out only as long as the new conversation has no name, and a new conversation returns without its page |
| new | older, without a resume sequence | Its open chats stay awake |
| older | new | The desktop ignores the new fields (`history_read`, `process` and `age` of a frame, `fresh` and `process` of a row) |

## Risks / Trade-offs

- **A returning chat is a moment behind.** What the agent wrote meanwhile appears after the check. Before, a hidden chat was always up to date and paid for it.
- **Twelve chats in advance are twelve histories read once** at a start, one after the other per host. Terminals without an agent cost nothing.
- **The terminal stays longer in sight** than before, by the time that the empty chat was shown.
- **A first message can come back** when its new conversation already has a record, for example because somebody has typed into the terminal at the same time. So can the second one of two quick messages, if the agent names its conversation with the first. The user sees the conversation then and presses Enter again.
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

- **CRS-6** A waiting message follows a new conversation to its first name only if the process is the same and no record is there. Everything else gives it back with a notice, on older hosts every name does. Alternative: every name gives it back.
- **CRS-7** A chat changes windows with what is written in it, and a waiting message ends there with a notice. Alternative: the message waits on in the other window.
- **CRS-8** A delivered message that nothing confirms keeps its chat awake for 60 s and says from then on that it is not confirmed, unless the agent works. A chat keeps 32 of them. Alternative: it disappears after that time.
- **CRS-9** A project folder that cannot be searched leaves the age of every conversation without a record open, so a message written during its start comes back. Alternative: such a folder counts as empty.
- **CRS-10** Where nobody can tell the conversation, a message goes out if the chat had said so before its Enter. Alternative: such a chat takes no messages.
- **CRS-11** A message that comes back while the composer has a draft of another conversation goes to the draft of its own one, with a notice. Alternative: it joins the words in sight.
- **CRS-12** What is entered for a question that is over, or that the terminal cannot show at the moment, goes into the composer and is not sent. Alternative: the terminal gets it.
