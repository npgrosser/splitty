## MODIFIED Requirements

### Requirement: Connection Liveness
Liveness SHALL belong to the carrier of a connection; the session messages SHALL carry no heartbeat of their own.

A native connection SHALL send a transport ping every 15 seconds while none of its pings is unanswered, SHALL answer every ping of its peer with a pong carrying the same nonce, and SHALL end the connection when, at one of its 15-second checks, no pong matching its outstanding ping has arrived for 30 seconds or more since the last matching pong or, before the first, since the connection was accepted. Other frames SHALL NOT count as an answer. A peer that falls silent is therefore ended within 45 seconds.

The timers of a machine that sleeps stand still, so a connection that died meanwhile would pass for alive for another such period. A native connection SHALL therefore compare the wall clock with its timers every 2 seconds; when the wall clock ran ahead by more than 5 seconds, the machine slept, and the connection SHALL send a ping at once unless one is unanswered and SHALL end when no matching pong arrives within 10 seconds. A matching pong SHALL end that wait and keep the connection.

The link between the desktop app and its own service on the same machine, including every stream it carries, SHALL NOT end because the other end is silent: such a link closes when one of its ends goes, so silence means that the other end stands still. Neither a ping, a frame, a write nor a receipt SHALL have a deadline there. An end of a single stream that the service does not confirm SHALL keep the capacity of that stream and leave the link alone. Only an app that ends SHALL give up a service that does not answer, after 5 seconds. A connection to another machine that runs through the service SHALL keep the deadlines above.

When a connection ends by liveness, the server SHALL release it as on any other disconnect (see Disconnect Handling): its client registration, its editor and file registrations and the streams it attached.

#### Scenario: Responsive client
- **WHEN** a native client sends no application message for several minutes but answers transport pings
- **THEN** the server SHALL keep the connection and its registration

#### Scenario: Silent client
- **WHEN** a native client, other than a desktop app on the link to its own service, stops answering transport pings
- **THEN** the server SHALL end the connection within 45 seconds and release its registration

#### Scenario: Peer of the previous release
- **WHEN** a native client or host of the previous release connects
- **THEN** transport pings decide its liveness as before; no capability is involved, since session messages never carried a ping on a native connection

#### Scenario: Peer gone after sleep
- **WHEN** a machine wakes after its host connection died while it slept
- **THEN** the connection is ended within about 12 seconds of waking, and the client reconnects

#### Scenario: Peer still there after sleep
- **WHEN** a machine wakes and its peer answers the ping sent on waking within 10 seconds
- **THEN** the connection stays

#### Scenario: The local service stands still
- **WHEN** the service of the desktop app, or the process that carries its link, does not run for ten minutes and then goes on
- **THEN** the link, its streams and all terminals are still there

#### Scenario: A request while the local service stands still
- **WHEN** the app opens a further stream meanwhile, as for the list of ports, and gives it up after its own deadline
- **THEN** only that request fails

#### Scenario: Quitting while the local service stands still
- **WHEN** the user closes the last window meanwhile, also after a terminal or Screen whose close the service has not confirmed
- **THEN** the app ends within 10 seconds

#### Scenario: The local link closes
- **WHEN** the app or the process that carries the link ends
- **THEN** the other end notices at once
