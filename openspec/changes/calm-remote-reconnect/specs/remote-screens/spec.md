## MODIFIED Requirements

### Requirement: Remote Screen Reconnect
When a host's connection drops after `remote.ready`, the client SHALL mark that host's screens as reconnecting, in the screen list and over the shown screen, keep showing all of them with their last picture, keep them from taking input, and reconnect. The first attempt SHALL follow at once when the connection had lasted for at least 10 seconds, every other one after a delay that grows to 10 seconds, each with a freshly authorized host stream. A failed host-stream open SHALL NOT be reported as an error of the local connection. No queued terminal input or mutation from the lost connection SHALL be replayed.

After a successful reconnect, the client SHALL resync the host's screens and re-attach their sessions. The last picture SHALL stay until the list of screens and the layout of every opened screen that still exists have arrived, and SHALL then be replaced as a whole. Until then no command SHALL reach the new connection from a window. A terminal whose session is still there SHALL keep its view, and its content SHALL be replaced when the new one is complete. Opening, closing, moving and choosing a screen of the window SHALL work meanwhile.

The mark over a shown screen SHALL NOT move its content. It SHALL appear when the host has been away for half a second, or at once when the user types into one of its terminals. When a connected host does not answer (see `mux-protocol`, Silent Connections), or the service of the client's machine does not, the client SHALL say so in the same place, SHALL NOT end the connection and SHALL keep accepting input.

When the connection fails with an error code that retrying cannot fix, the client SHALL stop retrying and show the error with its hint and a retry. When a host cannot be reached again, its screens SHALL be shown as offline with a retry. When the screens of a reconnected host cannot be read, their last picture SHALL stay, with the error and a retry.

#### Scenario: Network drop
- **WHEN** the connection to `vm1` drops and the host is reachable again 20 seconds later
- **THEN** `vm1`'s screens keep their last picture with the mark that they are reconnecting, and then show their content again, with the output written in the meantime
- **AND** no empty screen or terminal appears in between

#### Scenario: A short loss
- **WHEN** the connection is back within half a second
- **THEN** nothing on the screen changes but the output written in the meantime

#### Scenario: Lost again before it is complete
- **WHEN** the new connection drops after the layout of one of two opened screens has arrived
- **THEN** both screens keep the picture from before the first loss

#### Scenario: Another client closed a terminal
- **WHEN** a terminal of a shown screen is closed on the host while its connection to the window is lost
- **THEN** its tab leaves the window together with the return of the other terminals

#### Scenario: A host that does not answer
- **WHEN** a connected host stops to answer without closing the connection
- **THEN** the window says within about 8 seconds that the host does not answer, and what is typed arrives when it goes on
