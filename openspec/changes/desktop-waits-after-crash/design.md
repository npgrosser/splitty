# Design

## Context

The private helper (`desktop-handoff worker`) owns the terminals of a desktop. The application holds one connection to it through a relay process, on Windows through `wsl.exe` as well. The helper takes the end of that connection for the end of the application: it closes every Screen that is not kept, and stays only if one is. It cannot tell a crash from a quit, since the application closes the connection without a word in both cases.

The transport has a closing control frame with a code, which either side may send. So far only the server side does, with the code `backendLost`, on a host stream that has failed. A peer that receives the frame keeps the reason and ends the connection.

## Goals / Non-Goals

Goals: no terminal is lost by a crash of the application or of its connection if the user starts it again soon. A quit ends as much, and as fast, as before. Any mix of versions stays safe.

Non-Goals: terminals that outlive their helper, the end of WSL or a restart of the machine.

## Decisions

### The application says that it quits, everything else is a loss

The application writes `closed` with the code `closed` before it closes the connection. A helper that has not read it assumes a loss. So a quit whose word gets lost only means terminals that run two minutes longer, while the reverse would end terminals that somebody needs.

Alternatives: an operation on a stream of the local service would have to be negotiated, and those streams have ended by then. The exit status of the relay says nothing about the application.

The writer drops what is queued once a connection closes. The word therefore waits until it is written, within the five seconds that the worker already gives to its whole clean-up.

### A failure in the worker is no quit

The worker closes its connection also when its own loop has failed. The windows then offer to start again, so the helper has to wait for that. The worker says the word only where it has been told to stop or a close was approved.

### The system can end the application as well

The Dock of macOS and signing out of Windows end the application without its own way of closing. The toolkit announces such an end, and the application then stops its worker and waits for it, as it does after any other end. The time for that is the known one of a clean-up. An end that the toolkit does not announce, such as a signal, is a loss.

The toolkit comes to its end in the same way when something fails: on Linux after an error of the display, which it does not tell from a quit, and everywhere after a window that could not be opened. So an end counts as a quit only if the application had been told to quit, or on macOS and Windows if its window was open. Otherwise the worker still ends in an orderly way, but does not say the word.

### Everything goes on during the wait

The helper changes nothing during the wait: Screens with viewers and jobs, restarts of jobs, grants, forwards and shared ports go on. After the wait the present departure follows: no new sessions, jobs and grants end, private Screens close.

The alternative is the departure without the closing, so that nothing new can start. A job that a policy restarts would then fail for good if it ends in those two minutes, and a program in a terminal would get errors for no reason that it could know.

### Until an application has stayed for ten seconds the first loss counts

A Screen may be what brings the application down. If each loss started the time anew, trying again would keep such a desktop alive for as long as somebody tries. The time of the first loss counts until an application has stayed for ten seconds. Nothing ends early by that. The alternative, giving the desktop up at the second loss, would end terminals after two unrelated failures in a row.

### A desktop that waits comes before one that was left

A launch asks the helpers that are there one by one, in the order of their random identities. A desktop with kept Screens can stay for days, one after a crash only for minutes. So a launch asks twice: first with a claim that only a waiting helper accepts, then as before. Helpers of earlier versions do not know the first claim and refuse it at once. One that does not answer in time is not asked again, so the two seconds that a launch has for this last as far as before.

The alternative, a mark with the time of the loss on the helper's directory, needs one round. But the time changes also with the sockets of job grants, and a take-over that fails would have to leave it alone.

### The next application does not wait for what the last one had open

The end of a lost application takes a moment: each of its streams ends on its own, and one to a host that does not answer takes half a second, at most five. A claim in that time was refused as if somebody were there, and the launch then began with an empty desktop. The helper now counts the application as gone as soon as its connection is, and joins the rest beside it. The alternative, a launch that asks again for a while, would delay every second window that is opened on purpose.

The limits of `client-connections` for hosts count per window, and an application that takes over is another window. So it gets its own, and what is still coming to its end takes no place from it.

## States of the helper

| State | Not kept | An application may take over |
| --- | --- | --- |
| connected | goes on | no |
| waiting, up to two minutes after a loss | goes on | yes |
| left, after a quit or the wait | has ended | yes, if a Screen is kept |

A desktop without Screens does not wait. The time only runs while no application is connected or connecting.

## Failure modes

| What happens | What the helper hears | Result |
| --- | --- | --- |
| The application crashes or is killed | the end of the connection | waits |
| `wsl.exe` or the relay is killed | the end of the connection | waits |
| The worker of the application fails | the end of the connection | waits, the windows offer the restart |
| The display fails (Linux), or a window cannot be opened | the end of the connection | waits |
| The user quits, also through the Dock, or signs out | `closed`, then the end | ends what is not kept |
| The user quits while the helper stands still | nothing until it goes on, then what has been written | ends or waits, the application is gone after its known limits |
| A take-over fails, or is cancelled while it connects | the end of the connection at most | the time of the loss still counts |
| WSL ends | nothing | the helper is gone, as before |

## Compatibility

| Application | Helper | Result |
| --- | --- | --- |
| new | old | An old helper ends the connection at `closed`, as at its end. What is not kept ends at once in every case, as before. |
| old | new | The old application does not say that it quits. What is not kept ends after two minutes, or returns if it is started before. |
| new | new | As described. |

A launch of the new version asks an old helper twice. That refuses the claim with the field that it does not know, and takes the other one, which is the present one. The transport version and the format of the frame stay as they are.

## Risks / Trade-offs

- Processes run for up to two minutes without a window after a crash. → The time is short, and a launch takes the desktop over with all of it.
- Forwards and ports that are shared with a host belong to the helper (`remote-screens`). They end with it: two minutes after a crash, or, as after a quit, with the last kept Screen. → No change for kept Screens. Without them the exposure lasts two minutes longer than before.
- A desktop whose Screen brings the application down returns to it. → The time of the first loss counts, see above.
- A terminated launcher in tests and scripts leaves its helper for two minutes. → The tests quit, or end what they started.

## Migration Plan

Nothing to migrate. After a downgrade the row "old application, new helper" holds until the helper is gone.

## Architecture impact

No component and no relationship of `architecture/*.c4` changes. `docs/architecture.md` changes under Server Modes and where it describes the desktop's helper.

## Provisional decisions

- DWC-1 (2026-12-26, provisional, tbd): the wait lasts two minutes. The alternative is a longer one, for a loss that nobody sees at once.
- DWC-2 (2026-12-26, provisional, tbd): during the wait everything goes on, also jobs, forwards and ports that are shared with a host. The alternative is to end what reaches beyond the machine at once.
- DWC-3 (2026-12-26, provisional, tbd): an application that is lost again within ten seconds does not extend the wait. The alternative is to give the desktop up at the second loss.
