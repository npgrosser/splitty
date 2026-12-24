# Design

## Context

The reader of a terminal never waits. It records each piece of output, feeds the server's own terminal and hands the piece to every viewer. From there it passes three queues of 1024 entries: that of the terminal, that of the client session and that of the connection, plus 1024 frames that may be unconfirmed. Whichever is full first closes the connection. For a viewer on another machine that was meant: it reconnects and gets the current state.

The desktop app carries all local terminals over one such connection. When it ends, the app ends the service.

Measured on Windows with a release build and `yes` as the first command of a new window: six of nine windows lost their service within two seconds. With a program that prints many small pieces, one second in which the window takes nothing is enough every time.

## Goals / Non-Goals

**Goals:** output costs no connection, whatever its rate and however long the viewer pauses. The program and other viewers are not held up. The terminal shows the right state at the end. No loss of what the user is reading.

**Non-Goals:** every byte of a flood in the scrollback of the window. Clients without terminal state. A new stream to a service that is still there.

## Decisions

### Output waits for room, everything else does not

A connection counts the frames and bytes that are on their way, from their admission to a queue until the receipt of the other end. The count belongs to the lease that already accompanies every frame, so nothing can be forgotten. `queue::Context::room` resolves while fewer than 512 frames and 2 MiB are underway. Terminal output, the state on an attach and both relays to SSH hosts wait for it. Replies, layout and notifications go ahead, and the other half of each queue is theirs.

Whoever waits must not hold up anything else of the connection. So the task that forwards a terminal's output also sends its first state, and an attach is handled without a wait. A stream that is replaced meanwhile leaves out the rest of a snapshot but still ends it, since the client refuses one that begins within another.

A state is up to 4 MiB large. It is taken only while the connection then still holds less than half of its allowance, so that many terminals that attach at once leave the rest to replies. A viewer that attaches later than that starts as one that has fallen behind.

2 MiB are 100 ms at the rate at which the window takes output. A smaller window would limit distant hosts, a larger one would delay Ctrl+C.

*Alternative:* make the queues wait. Every producer would then have to be able to wait, also those under a lock.

### A viewer that falls behind gets the current state

A terminal's queue uses `offer`, which refuses instead of closing: when it is full, when the connection holds half of its allowance, or when it holds more than 8 MiB while all connections together hold half of what the process may. The last condition leaves a viewer that keeps pace alone: a full room, the state of a terminal and some output in front of both are less than that. From then on the viewer is behind and gets no further records, and the forwarding task drops what its queue still holds. Once there is room, it takes a snapshot under the output lock, sends it with `skipped`, and continues with the records after it. The order of output, sizes and snapshots stays as it is today.

*Alternative:* let the program wait for the slowest viewer, as a terminal emulator does. A laptop that went to sleep would then hold up a build on a server. *Alternative:* wait for a limited time. It keeps more scrollback, but adds a second mechanism. It can follow if 1024 lines are not enough.

### No state, no snapshot

A terminal that has shown an image, for example, has no snapshot. Today such a viewer keeps its stream, because nothing was left out. After a gap it gets the end of the raw output, up to the size of a snapshot and in the frame of one. That is what a new viewer of this terminal gets. Where that output starts within concealed text, it starts concealed, for both, and a cursor that was saved with concealment before it brings it back.

### The window keeps what the user reads

A replacement that the window asked for is dropped while the user reads back or selects, because the shown terminal lacks nothing. One after a gap is held instead and shown with the first frame after the user is done. Until then it follows output and sizes unseen, answers the program and takes its clipboard writes, and decides how typed keys are encoded, also while a newer one is on its way. The shown terminal does not have the state that the program refers to.

## Failure modes

| Case | Result |
| --- | --- |
| The viewer takes nothing for minutes | At most 2 MiB are underway. Terminals that are behind keep nothing, the others together at most half of the connection's allowance |
| The program ends while the viewer is behind | Its last state arrives, then the report of its end |
| A program stops within a synchronized update | After 200 ms the incomplete picture is sent |
| No allowance for a snapshot, also on an attach | It is tried again every 10 ms |
| The flood goes on | Output, gap and snapshot alternate. Each round shows a newer state |
| Many terminals catch up at once | Each piece of a snapshot waits for room |
| The terminal is detached or closed meanwhile | The forwarding task ends at once, also while it waits |
| The program has ended, but its last output is not captured within two seconds | The report of its end goes out without it, as before |

## Compatibility

| Client | Host | Result |
| --- | --- | --- |
| new | new | as described |
| older, with terminal state | new | Keeps its connection. It does not know `skipped`, so it drops the replacement while the user reads back, and that terminal is right again after the next return to it. A tab that is hidden and shown again while its state arrives can cost the connection, as with a host of its own version. It reconnects |
| older, without terminal state | new | As before: it loses its connection |
| new | older | As before for that host. The relay waits, so the queues of the host fill instead of its own |

## Risks / Trade-offs

- **Less scrollback after a flood.** The state holds up to 1024 lines of history. Whoever needs all of a long output redirects it to a file.
- **What a program sends in passing is lost for a viewer that is behind**, such as a clipboard write. Titles, bells and the program status come from the service and are not affected.

## Architecture impact

None in `architecture/*.c4`. `docs/architecture.md`: the paragraphs about viewers of a terminal and about queues.

## Provisional decisions

All 2026-12-24, provisional, tbd.

- **SVC-1** A viewer that does not keep pace misses output, and the program does not wait. Alternative: the program waits for a limited time, so that more of its output reaches the scrollback.
- **SVC-2** A terminal in which the user reads back takes the current state only when they are done. Alternative: at once, which loses the position.
