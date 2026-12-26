# Design

## Context

The service of the user's machine keeps the list of open remote Screens in `remote-screens.json`. A client writes the entries of a host whenever its Screens in the window change, and leaves them there when it quits. So the list says what was open when a host was last used, which may have been days ago. At its start a client reads the list and connects those of its hosts that `remote.reconnectHosts` names.

After a loss the private helper waits two minutes for the next application. Its connections to hosts belong to the lost application and end with it. Nothing tells the next one which hosts those were.

## Goals / Non-Goals

Goals: after a crash, or after "Restart Splitty", the hosts are back that were open, without a click. After a quit nothing connects that did not before.

Non-Goals: connections that outlive their application, and hosts after the end of the machine.

## Decisions

### The service learns from the client's writes which hosts are open

The client writes exactly what this needs: a host with its open Screens, a closed host as `closed`, and a host without Screens as an empty list. The service keeps in memory which hosts were last written as open. It does not see a host whose entries are the same as before, because the client leaves such a write out. So the client now writes each host once when it opens the first Screen there, and again when it opens a host that was closed or forgotten in between.

What a desktop's application writes last can arrive after that has quit. The service ignores it until the next one is there.

The alternative is to take the streams to hosts that are open at the loss. That would miss a host that is just being reconnected, and count one that is only looked at under Hosts.

### The answer with the list names them

`remoteScreens.get` and `remoteScreens.updateHost` answer with the stored list. For an application that took over after a loss the answer has `lostHosts` as well. The client already waits for this answer before it connects a host at its start. Clients ignore fields they do not know, so no capability is needed. The file does not change.

The alternative is a file of the application. That would have to tell apart several running applications, their configurations and those that are gone, and on Windows it would lie on the other side of WSL than the list.

### They last as long as the desktop waits

The hosts share the rules for Screens that are not kept (`screen-handoff`). They return within the two minutes, and a quit or the end of the wait drops them. If an application is lost before it has connected them, the next one gets them again. Only a host that is closed or forgotten meanwhile is taken out.

A desktop without Screens ends at once after a loss, as there was nothing to come back to. Open hosts are something to come back to, so it now waits for them, too.

### "Restart Splitty" passes them on the command line

If the service is gone, nobody is left who could name the hosts, except the application that is about to start the next one. It passes each as `--reconnect-host TARGET`. The new application connects a host from its command line only if the list still has open Screens of it, so a wrong or outdated name does nothing. If the service is still there, both name the same hosts.

An application may have to start again before it has come to connect its hosts, for example because WSL is still down. So the worker settles the list when the service ends: the hosts with Screens in any window, and those lost before that have had none since. The state of a connection does not decide that. With the service all of them end, in any order, and a host that was just being connected would look like one that did not answer. If there has been no service at all, the options stay as they are. A host from the command line that was back and has been closed is not passed on.

The environment would not reach the new application on macOS, where the system starts it. The name of a host is no secret there: `ssh` has it on its command line, too.

### Hosts wait for a place

An application opens four hosts at once and has at most eight (`client-connections`, `MAX_REMOTE_SOURCES`). A start asked for all of its hosts together and dropped without a word what was refused. Now all of them wait in one queue. Each is connected when there is a place, and reported if none is to become free or if the directory does not have it by then. The alternative, a higher limit, would only move the problem and press on SSH and its questions.

A host used to get its place in the window with its first Screen, so several that return together would be in a new order after each crash, and the numbers of their Screens with them. Now they get it in the order of the list, when they are connected.

### One lock for the list

Each desktop has a service of its own, and all of them write the same list. Each service read, changed and wrote it under a lock of its own, so two at the same time could undo a write of the other, such as the mark of a closed host. One write more for each host makes that more likely. The writes now take the lock between processes that the other files with host data have already. The note of the open hosts has a lock of its own that no access to a file holds up, since the helper asks for it while a launch waits.

## Failure modes

| What happens | Result |
| --- | --- |
| The application crashes, or its bridge does | the next launch within two minutes connects the hosts |
| The service or WSL ends, "Restart Splitty" | the new application connects the hosts from its command line |
| The service or WSL ends, the user closes the window and starts Splitty by hand | hosts as after any launch |
| A host cannot be reached, or the user cancels its password | one notice, its Screens stay offered under Hosts, and the next application tries it again if this one is lost as well |
| The directory no longer has the host, because the user has forgotten it or many others were used since | one notice, and no connection |
| The next application is lost before the hosts are connected | the one after it connects them |
| Several desktops lose their applications | each launch gets the hosts of the desktop that it takes over |

## Compatibility

| Application | Service | Result |
| --- | --- | --- |
| new | old | No `lostHosts`. After a crash hosts return only with "Reconnect at start", as before. "Restart Splitty" works. |
| old | new | The old application ignores `lostHosts`. |
| old, then new | new | The old application writes only what changes, so the new one may miss a host. |

## Risks / Trade-offs

- A start connects to hosts, and may ask for a password, without the setting. → Only after a loss, and only for hosts that were open then.
- What a host shows may be what brings the application down. → The window does not show its Screens by itself, and a quit or two minutes without an application end the attempt.
- The service also counts a host as open whose list a client has only cleaned up while the user looked at it under Hosts. → After a loss it is connected with the Screens it still offers there.

## Architecture impact

No component and no relationship of `architecture/*.c4` changes. `docs/architecture.md` changes where it describes the remembered Screens and the start of a client.

## Provisional decisions

- HRC-1 (2026-12-26, provisional, tbd): after a loss the hosts return without a question and without "Reconnect at start". The alternative is a notice that offers it.
- HRC-2 (2026-12-26, provisional, tbd): after the end of the machine, or of WSL together with the application, they do not return. The alternative is to keep on disk which hosts are open, which would also bring them back days later.
