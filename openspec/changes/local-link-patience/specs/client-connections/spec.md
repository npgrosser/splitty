## MODIFIED Requirements

### Requirement: Resource Admission
Admission SHALL precede application-owned per-client state allocation, backend dialing and worker spawn, with no unbounded wait queue. Framework ingress allocation before the application handler is outside this admission guarantee. Initial ceilings SHALL be:

- 256 accepted transport connections per process, including incomplete handshakes;
- 128 live application streams/native handles and 16 pending connection establishments per process;
- 64 live streams per assigned backend;
- 32 live streams and 4 pending opens per native window/shared trust domain;
- 32 owned SSH/transport-helper workers per process, including setup and deliberate forwarding workers.

Anonymous work SHALL consume process quotas. An open of the window's own streams that is refused only because others are pending SHALL be tried again for at most 10 seconds. In between it SHALL hold no slot and no work, the number of such opens SHALL be bounded, and it SHALL end when its caller gives up. Other excess admitted work, and an open that stays refused, SHALL receive a busy result that names the limit; excess before negotiation SHALL close before upstream work. Slots SHALL release exactly once after cleanup; worker slots only after observed exit. Cancellation and liveness of admitted clients SHALL remain usable. Handshakes SHALL time out in 5 seconds and incomplete native frames in 60 seconds, except for frames on the link between the desktop app and its own service (see `mux-protocol`, Connection Liveness).

#### Scenario: Idle stream flood
- **WHEN** a client opens many idle streams that remain below the queued-byte budget
- **THEN** stream/handle/worker counts stay within all applicable quotas, excess work causes no extra dial/spawn, and existing clients retain cancellation and liveness

#### Scenario: Incomplete handshake and frame flood
- **WHEN** callers hold connections with incomplete handshakes or frames
- **THEN** process admission remains bounded before negotiation and the specified deadlines release those connections without upstream work

#### Scenario: Quota recovery
- **WHEN** an admitted open is cancelled, times out, fails, or its owned worker exits
- **THEN** its capacity returns exactly once after cleanup and can serve another caller without leaking or prematurely reusing a worker slot

#### Scenario: A window opens its streams together
- **WHEN** a window opens more streams at once than may be pending, as at its start
- **THEN** all of them open, and none is reported as refused

#### Scenario: Pending opens do not end
- **WHEN** the pending opens stay taken, for example by hosts that ask for a password
- **THEN** a further open is refused after that time, and the message does not blame the byte budget
