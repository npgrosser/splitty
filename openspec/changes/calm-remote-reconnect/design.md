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

The panel stays with everything that is written in it. When its host is lost it gives up its subscription, and with the terminal it gets a new one on the new connection. What follows is the return of a chat that has rested: the last page is painted, the host is asked for the conversation, and a waiting message goes out when the ticket still fits (`chat-ready-when-shown`). A conversation that was picked by hand is picked again. A message that was being typed when the connection was lost comes back as a draft that needs a click, because it can have arrived.

The same way leads back when the helper of the chats has ended. It is started again after 1 s, then after growing times up to 10 s. After five failures in a row the chats offer to try again. A change of the model or the mode that was under way is not repeated.

### Silence is noticed from what arrives

A connection can be watched (`queue::Context::watched`). When nothing has arrived for 2 s it asks with a ping, and an end that sends nothing at all for 6 s, of which it had at least 3 s to answer, is silent. Bytes count, not frames, so a long frame on a slow link is a sign of life. The connection stays, and the times after which it ends are as before.

Two links are watched: the one from the app to its service and the one from the hub to a host. The app cannot see the second one, since its own link ends in the hub. So the hub sends `remote.silent` in the stream of the host. A window that does not know the message ignores it.

*Alternative:* a ping of the app through all links. The session messages carry no heartbeat of their own, and an old host would not answer.

### One sign

| State | Sign | Terminals | Chats |
| --- | --- | --- | --- |
| reached again | "Reconnecting to vm1…" after 0.5 s, at once with a key | dimmed, no input | "Reconnecting…" in the header, Enter waits |
| silent | "vm1 does not answer" | as before, input arrives later | as before |
| offline | "vm1 is offline", with Reconnect | dimmed, no input | the page and the drafts |
| own service silent | "The terminal service does not answer" | as before | as before |

The sign stands at the top in the middle of the Screen and covers the content instead of moving it. A mouse goes through it, except for its button. Every Screen of the host has it, and the drawer keeps its mark at the host.

### The first attempt follows at once

A connection that has lasted for 10 s is opened again without a delay. One that ends sooner keeps the growing delay, so that a host that accepts and drops connections is not asked without a pause.

## Failure modes

| Case | Result |
| --- | --- |
| The host is lost again before its Screens are there | The same picture, the next attempt |
| A terminal has ended meanwhile | Its tab goes with the change to the new connection |
| Another client has changed the layout | The new layout with the change |
| A session has another program now | The chat says so after its check, a waiting message is not sent |
| The host is not reached within 120 s | Offline, the picture and the drafts stay |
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
