# Proposal

## Why

At its start a window opens more streams to its local service than may be pending at once. The fifth was refused at once. If that was the read of the appearance or of the shell profiles, the window kept the defaults until the next start, and the drawer showed "transport byte budget exhausted", although no byte budget was involved.

## What Changes

- An open that is refused only because others are pending is tried again for up to 10 seconds.
- A refusal by the limits on connections has a message of its own.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `client-connections`: the limit of pending opens lets the streams of a window try again.

## Impact

`splitty-transport` (admission), `splitty-remote` (owner), the owner's helper and the embedded connector in `splitty-server`, `splitty-client-core`. No change of the protocol. The limits stay as they are.

## Architecture impact

None.

## Decisions

- The retry stands where a window opens a stream, not in each reader: every stream of the start had the problem, and only one of them had a retry.
- No queue. An open needs a slot on both sides, in one process or in two, and opens that hold one while they wait for the other can block each other. An attempt that is refused has started nothing, so it can simply be repeated. The order of the opens is not kept.
- 10 seconds (provisional, tbd). Local opens take milliseconds. Hosts that ask for a password can hold all four slots for longer. Then the open is refused as before.
