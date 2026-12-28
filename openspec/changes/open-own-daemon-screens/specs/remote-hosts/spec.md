## ADDED Requirements

### Requirement: Daemon Of The Own Machine

Where the daemon that SSH clients of the same account use runs on the machine of the app's service and has Screens, the app SHALL offer them as Screens of this computer. It SHALL NOT open them by itself, and it SHALL NOT start or install a daemon for the offer. Opened, they SHALL follow the rules for the Screens of a host: detaching or closing the app leaves them running, a lost connection is built again, and other clients of the daemon can show them at the same time. The connection SHALL NOT use SSH and SHALL ask for no login. A Screen that the app has handed to that daemon itself (see `screen-handoff`) SHALL NOT be offered, and neither SHALL a daemon that this version cannot use.

An address on the loopback interface in such a Screen SHALL mean the machine as it is: a link or a port SHALL open directly, and no port SHALL be forwarded or shared. An SSH target SHALL stay one, also when its name is `localhost`, and no text that a user types as a target SHALL lead to the daemon of the own machine.

#### Scenario: Back at the computer
- **WHEN** a user has worked over SSH in three Screens of the daemon of a computer, and then starts the app on that computer
- **THEN** the app offers the three Screens, and a click opens them with their running programs, without a login

#### Scenario: Both at once
- **WHEN** such a Screen is open in the app, and a client that is connected over SSH shows it too
- **THEN** both show the same Screen, and closing the app ends nothing in it

#### Scenario: Link to a development server
- **WHEN** a program in such a Screen listens on port 5173 and the user opens its link
- **THEN** `http://localhost:5173` opens, and no port is forwarded

#### Scenario: SSH through a tunnel
- **WHEN** the user connects to the SSH target `localhost:2222`, behind which another machine answers
- **THEN** it is a host as before, whose ports are forwarded

#### Scenario: No daemon
- **WHEN** no daemon runs, or it has no Screens
- **THEN** nothing is offered and nothing is started
