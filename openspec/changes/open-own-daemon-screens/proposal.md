## Why

Whoever reaches a computer over SSH from elsewhere works in the daemon of that computer. Back at the computer itself, its app starts a service of its own and shows nothing of that daemon. The only way to those Screens is SSH to `localhost`, which needs an SSH server and a login, and forwards the ports of the computer to itself.

## What Changes

- Where a daemon of the same account runs on the computer of the app and has Screens, the app offers them under "This computer". They open after a click, not by themselves.
- They behave like the Screens of a host: detaching leaves them running, and a client that comes over SSH can show them at the same time.
- The connection does not use SSH. The app's service runs the same commands on its own machine that it runs on a host.
- Links and ports of these Screens mean the computer itself, so nothing is forwarded.
- SSH to `localhost` stays as it is, since the name can lead to another machine through a tunnel.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `remote-hosts`: the daemon of the own machine as a source of Screens without SSH.
- `server-modes`: the app asks a running local daemon for its list of Screens, and connects to it when the user chooses them. It still starts, stops and adopts none.

## Impact

`splitty-remote` (a target that is no SSH destination, and running a host command here), `splitty-server` (hub: directory, forwards), `splitty-client-core` (ports and links of that source), `splitty-gpui` (Drawer, Hosts page). One more kind of entry in the directory of hosts that the service gives its own app. No change of the protocol to a daemon, which can be of an older version.

## Architecture impact

The parts stay, since the own machine goes the way of a host. The hub now asks the host commands whether a daemon of its machine has a record, and the terminal layer for the program of its own service (`architecture/server.c4`).
