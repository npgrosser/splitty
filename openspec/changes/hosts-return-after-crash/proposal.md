# Hosts return after a crash

## Why

After a crash of the desktop application, or of its connection to its private helper, the local Screens return with the next launch (`desktop-waits-after-crash`). The Screens of remote hosts do not. A start connects a host only where "Reconnect at start" is on, so the user has to look up every other host under Hosts, although its Screens were open a moment ago.

## What Changes

- A launch that takes over the desktop of a lost application connects the hosts whose Screens that one had open, once, and opens these Screens again. "Reconnect at start" does not have to be on for that.
- "Restart Splitty" does so as well where the helper is gone with the connection, for example after WSL was shut down.
- A desktop that has open hosts but no local Screen waits for the next launch, too.
- After a quit everything stays as it is: a start connects only hosts with "Reconnect at start".
- A start brings back every host that it is to connect, in the order in which they were opened. More than four at once used to be dropped without a word, also those with "Reconnect at start", and the others came in the order in which they answered.
- Two desktops that write the remembered Screens at the same time no longer undo each other's entries.
- A quit no longer ends with a failure now and then. The helper may end while the last bytes of the application are on their way, and the relay took that for a broken connection.

Out of scope: keeping the connection itself, so the new one may ask for a password again; hosts after the end of the machine, or of WSL together with the application; which Screen the window shows after the start; a setting for this.

No roadmap milestone.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `remote-screens`: the service of a desktop names the hosts that a lost application had open, and a client connects them at its start.
- `screen-handoff`: a desktop with open hosts waits for the next launch even without a Screen of its own.
- `server-modes`: starting the application again hands over the hosts that are open.

## Impact

- `crates/splitty-core`: the answer with the remembered Screens has a new optional field.
- `crates/splitty-server`: the hub remembers which hosts the application has open, and the private helper hands them on after a loss. The list is written under the file lock that the other host data has. The relay accepts a helper that ends first.
- `crates/splitty-client-core`: the worker writes each host that it opens at least once, and connects the named hosts at its start, some of them after others. When the service ends it settles which ones the next application is to open.
- `crates/splitty-gpui`: a new option `--reconnect-host`, which the application passes when it starts again.
- No stored format and no capability changes.
