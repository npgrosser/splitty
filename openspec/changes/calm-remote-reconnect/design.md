# Design

## Context

Recorded over SSH with a connection that is lost for 2 s, two chats side by side:

| After the loss | On the screen |
| --- | --- |
| 0.4 s | the terminals behind the chats, a strip above the tabs |
| 1.6 s | an empty Screen below the strip |
| 1.6 s | the terminals |
| 2.1 s | the chats |

The causes:

- The client binds a new connection as soon as the transport is there, and clears the layout of every Screen with it. The Screens arrive two round trips later.
- A terminal belongs to one connection. The window drops its view with the old one and creates another.
- A chat is closed when its host accepts no input any more.
- The transport asks its other end every 15 s and gives it 30 s. The window learns about a host only when the connection has ended.

## Goals / Non-Goals

**Goals:** one change on the screen, when everything is there. Nothing that somebody has written gets lost. A word within seconds when nothing arrives any more.

**Non-Goals:** the loss of the local service, and commands on a host that is away.

## Decisions

### The last picture is kept beside the new connection

The worker's model of a host has two parts. `workspace` belongs to the current connection, and every command is checked against it, as before. `last` holds the workspace of the lost connection from the moment that the next one is bound. Only `presented()`, which makes the model for a window, uses it: there the host has its last workspace, which is not ready, and the status Reconnecting. So a window cannot address the new connection before it shows it, and no check of a command knows about the picture.

The Screens that a window has open, and which one it shows, are taken from the current workspace. Closing, moving and choosing a Screen work while the host is away.

`last` goes when the Screens of the new connection are complete, which the client knows already (`CatalogState::Ready`): the list of the host and a layout for each open Screen that still exists. A connection that is lost before that leaves it as it was. Where the Screens cannot be read, the picture stays with the reason and the way to try again that the host has today.

The terminals are attached after that change. A window drops output of a connection that it does not know, and the title of an agent often changes just then, so that the Screens are read twice.

*Alternatives:* keep the old layout in the current workspace until the new one arrives. Then every command would have to tell a remembered layout from a confirmed one. Or let the window ignore models without a layout. It would have to guess which ones are meant.

### A terminal goes over to the new connection

A view whose pane and session are the same on the new connection keeps its terminal. It gets the new route for its commands and reports its size again. The first state that arrives counts as one for a terminal that lacks output: it is built beside the shown one and takes its place when it is complete, or when a selection, a search or a scrolled view in it has ended. Hosts that send their history as plain output get an empty terminal first, as before.

Until then the terminal does not count as up to date. No chat reads its screen, and no key reaches it.

### A chat goes over as after a rest

The panel stays with everything that is written in it. When its host is lost it gives up its subscription (`agent/link.rs`: `Link`), and with the terminal it gets a new one on the new connection. What follows is the return of a chat that has rested: the last page is painted, the host is asked for the conversation, and a waiting message goes out when the ticket still fits (`chat-ready-when-shown`). A conversation that was picked by hand is picked again. A chat out of sight asks its host only when somebody looks or when it has something to send. One that nobody has opened and that holds no draft is dropped and prepared anew.

There is one difference to a rest. The helper at the other end is new and needs a moment to find the conversation and to read it. Its first answers say less than the page. They do not count until the history has been read, and an answer that knows no conversation counts after 2 s only.

- A question or a list that was on display stays there with the last picture of its terminal, and keeps the keyboard. What is entered there reaches nobody until the host has confirmed it: the answer to a question is no message, so it is not kept for the composer either.
- The pictures of a message travel once the host is there and has confirmed the conversation. That time does not count for its minute, as before.
- A message whose connection ends before its Enter goes back to waiting (`typing.rs`: `Left`). After the return it goes on by itself only where nobody has to guess (CRR-6): the input line has to be empty, and the message is typed anew. Another line can hold a part of the message, or somebody's own text that looks like it, a mark for any picture, or rows that are out of sight. So then the message comes back as a draft that needs a click, and nothing is pressed.
- What was typed before the loss can still arrive beside the second attempt. So before its Enter the line has to have the message once, and nothing else, for 300 ms without a break. The whole message has to be in sight for that. One whose beginning has scrolled away comes back as well: above it can be a draft whose cursor moved late, or the message once more. So does a paste that the CLI has folded, since any other paste has such a mark too. The same check holds without a loss where a text behind the cursor can be the message: it can be a hint of the CLI, or a draft whose cursor moves late.
- After its Enter the message can have arrived. The history tells it, if it has the very text, and so does the input line, since it gives way as soon as the CLI has taken a message. It counts as sent where the line is certainly empty for 300 ms, and otherwise comes back as a draft that needs a click. Codex always shows a hint in its empty line, so there only the history can tell. Splitty presses nothing by itself in between. The first Enter can still arrive, and a second one would meet what the CLI shows after the message: a draft that it has put back, or a question.
- The history belongs to several people too. Until a message has gone out, only a record with its very text says that it was sent, and none does for one with pictures. Nor does any while none of its text was typed, for example when the connection ends after the key that puts a draft aside: then somebody else has sent the same words. The chat looks once more right before the Enter of a second attempt.
- The key that puts a draft aside counts as typed. Codex quits when it meets an empty line, and Claude Code has room for one draft. So neither gets it twice for one message.
- After a sleep of the computer nobody knows for some seconds that the connection is dead, and that is when people write. The text of such a message gets no echo. It waits for one longer than it takes to notice the silence, and from then on without a limit: either the host answers, or the connection ends and the message waits for the next one.
- Once a host is given up, waiting messages come back, and Enter leaves the words where they are with a notice.
- A change of the model or the mode that was under way is not repeated.
- The usage limits stay as well. The new helper has none and needs some seconds to ask the CLI, and the shares would go and come back with every loss. A window whose reset has passed goes, which is the host's task otherwise.
- A chat whose terminal has another shell after the return has nothing to go on with and goes.

The strip above a terminal, the mark in its tab and the number of agents use what the host has said last. The strip has a height, so the terminal would get another size without it. The first answers after the return can be about fewer terminals and lack their conversations, so for two seconds they add to what is known and take nothing away. Where a host stays and nobody reads its agents any more, the signs go as well, since nobody could tell that an agent has ended. Only a tab with an open chat keeps the mark of the chat's CLI.

*Alternatives:* go on from what stands of a message in the line, remove it first, or press Enter again. Each of them saves a click in a rare case, and each was built and tried. All have to tell the message from somebody's own text by its looks, and a second Enter can send a draft or answer a question. Or close the chats and keep only what is written in them, as when a Screen moves to another window. The page would go and come back with every loss, and a message that waits would have nobody to send it.

### The helper of the own machine is started again

On Windows a process in WSL reads the conversations (`agent/helper.rs`). When it ends another one follows after 1 s, and the chats go on with it in the same way. One that ends within 10 s counts as a failure. The pauses grow with each failure in a row up to 10 s. After five the chats offer to try again. When the service of the machine ends, its terminals are gone, and no other helper follows. It would start a WSL again that somebody has shut down.

The helper of a host is a thread in the process that carries the connection, so it mostly ends with the connection. Where only the helper ends, the chats say that the history is unavailable until the next connection, as before.

*Alternative:* start the helper of a host again within the connection. That takes a message of its own in the protocol, for a case that has not been seen.

### What programs have shown meanwhile arrives

A document that a program shows comes to the front of its group (`viewer-panes`). The first state of a Screen on a connection has no predecessor, so nothing arrives with it. After a loss there is one: the last picture. The windows compare the two when they change to the new connection, and the usual rules decide what comes to the front and what waits behind with a mark.

### Silence is noticed from what arrives

A connection can be watched (`queue::Context::watched`). When nothing has arrived for 2 s it asks with a ping, and an end that sends nothing at all for 6 s, of which it had at least 3 s to answer, is silent. Bytes count, not frames, so a long frame on a slow link is a sign of life. In the other direction the question can wait behind a long frame. The time to answer it begins when it has left, and until then with the last bytes that did. The connection stays, and the times after which it ends are as before.

Two links are watched: the one from the app to its service and the one from the hub to a host. The app cannot see the second one, since its own link ends in the hub. So the hub sends `remote.silent` in the stream of the host. A window that does not know the message ignores it.

*Alternative:* a ping of the app through all links. The session messages carry no heartbeat of their own, and an old host would not answer.

### One sign

| State | Sign | Terminals | Chats |
| --- | --- | --- | --- |
| reached again | "Reconnecting to vm1…" after 0.5 s, at once with a key | dimmed, no input | "Reconnecting…" in the header, Enter waits |
| silent | "vm1 does not answer" | as before, input arrives later | Enter waits |
| offline | "vm1 is offline", with Reconnect | dimmed, no input | the page and the drafts |
| own service silent | "The terminal service does not answer" | as before | Enter waits |

The sign stands at the top in the middle of the Screen, below the tabs and the bar of a chat, and covers the content instead of moving it. A mouse goes through it, except for its button. Every Screen of the host has it, and the drawer keeps its mark at the host.

### The first attempt follows at once

A connection that has lasted for 10 s is opened again without a delay. One that ends sooner keeps the growing delay, so that a host that accepts and drops connections is not asked without a pause.

## Failure modes

| Case | Result |
| --- | --- |
| The host is lost again before its Screens are there | The same picture, the next attempt |
| A terminal has ended meanwhile | Its tab goes with the change to the new connection |
| Another client has changed the layout | The new layout with the change |
| A session has another program now | The chat says so after its check, a waiting message is not sent |
| The host is not reached within 120 s | Offline, the picture and the drafts stay, waiting messages come back |
| The helper of the chats ends at the other end of a connection that lasts | The chats keep their page and their drafts and say that the history is unavailable |
| The connection ends while a message is typed, and a part of it has arrived | The message is in the composer with a notice. A click puts that part aside like any draft and sends the message, and the CLI brings the part back |
| The Enter of a message is lost with the connection | The same, and the notice says that it can have arrived |
| Somebody else takes the message out of the line after its Enter was lost | It counts as sent. After a minute the chat says that the history has not confirmed it |
| Text of a lost connection arrives after the message has gone out | It stands in the line as a draft, without an Enter |
| It arrives just before the text of the second attempt, which shows more than 300 ms later | Both go out as one message. The first text has to be on its way until the chat has checked everything again, and the terminal has to be that slow |
| A host lets a chat in and drops it at once | The chat asks again after 1 s |
| The host was started anew | Its sessions are others. The views start over, drafts of their chats are gone, as when a terminal ends |
| The app is closed while the host is away | As today |
| A host of the previous release | The picture stays. Its terminals start empty if it sends no states |
| A service of the previous release that was kept | It sends no `remote.silent`. The window notices the end of the connection as before |

## Risks / Trade-offs

- **The picture can be old.** It is dimmed and has the sign, and it accepts nothing.
- **More pings.** An idle watched link asks every 4 s, with about 60 bytes in each direction.
- **A slow start of the new connection is visible for longer** than an empty Screen was. The sign says what the window waits for.

## Architecture impact

None in `architecture/*.c4`. `docs/architecture.md`: the paragraphs about remote Screens and the transport.

## Provisional decisions

All 2026-12-25, provisional, tbd.

- **CRR-1** The picture of a host stays until every open Screen has arrived. Alternative: each Screen changes on its own, which shows some of them earlier and the window in steps.
- **CRR-2** Enter in a chat counts while the host is away and sends for up to 60 s after it. Alternative: the composer is locked, so that nothing goes out later than its user thinks.
- **CRR-3** Terminal input is dropped while a host is away, as before. Alternative: keep it for some seconds.
- **CRR-4** A host counts as silent after 6 to 8 s. Alternatives: earlier, with false alarms on bad links, or later.
- **CRR-5** A key for a question on display is dropped until the host has confirmed the question after its return. Alternative: the composer takes it, as after a rest, where it is mostly in the way.
- **CRR-6** A message whose connection ended while it was typed goes on by itself only in an empty input line, and never after its Enter. Otherwise it needs a click. Alternative: go on from what stands in the line, which saves clicks and has to tell the message from any other text by its looks.
