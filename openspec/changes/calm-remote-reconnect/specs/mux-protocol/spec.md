## ADDED Requirements

### Requirement: Silent Connections
A native connection whose user is told about it SHALL be watched: when nothing has arrived for 2 seconds, it SHALL send a ping unless one is unanswered. Its other end SHALL count as silent when nothing has arrived for 6 seconds although it had at least 3 seconds to answer a ping, counted from when the ping has left or, while it waits behind other data, from when that has last moved on. It SHALL NOT count as silent any longer as soon as anything arrives, also a part of a frame. Silence SHALL NOT end the connection and SHALL NOT change when Connection Liveness ends it. The link between a desktop app and its own service and the link between the hub and a host SHALL be watched.

The hub SHALL send `{"type":"remote.silent","silent":true}` in the stream of a host whose link has fallen silent, and the same with `false` when it no longer is. It SHALL NOT send the message before the first message of the host's daemon.

#### Scenario: A host that stands still
- **WHEN** a connected host sends nothing for 10 seconds because its machine stands still, and then goes on
- **THEN** the window receives `remote.silent` with `true` within 10 seconds of the last message and with `false` after it goes on, over the same stream

#### Scenario: A slow link
- **WHEN** a frame needs 20 seconds to arrive or to leave and its bytes move without a pause
- **THEN** the other end does not count as silent

#### Scenario: A window of the previous release
- **WHEN** the hub sends `remote.silent` to a window that does not know the message
- **THEN** the window ignores it and keeps the stream
