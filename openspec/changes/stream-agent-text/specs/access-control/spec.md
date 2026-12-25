## ADDED Requirements

### Requirement: Private Sockets For Text Of Agents
The processes that take the text of answers from `splitty agent-text` SHALL each serve one Unix socket in the `agent-text` directory below the run directory, under the owner control socket's rules: directory mode 0700, socket mode 0600, and on Linux and macOS a dropped connection for a peer of another or unreadable user id. `splitty agent-text` SHALL check the socket's owner likewise before it writes. A socket SHALL accept text of an answer and SHALL give out the recent text of answers to a process of the same user, and nothing else. It SHALL grant no access to a terminal and no operation. The text SHALL not be written to disk or to a log. No environment variable of a session SHALL name such a socket.

#### Scenario: Socket permissions
- **WHEN** a process starts to take text
- **THEN** its socket lies in a directory of mode 0700 and has mode 0600

#### Scenario: Something else than a text
- **WHEN** a process of the same user writes other data to the socket
- **THEN** the data is ignored, and the socket goes on working

#### Scenario: The process ends
- **WHEN** a process that takes text ends or has crashed
- **THEN** its socket is removed, at the latest when the next such process starts
