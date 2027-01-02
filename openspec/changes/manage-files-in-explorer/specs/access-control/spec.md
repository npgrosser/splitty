# access-control Delta

## ADDED Requirements

### Requirement: Entries Are Arranged Only By Their Window
The service SHALL move, rename or create an entry of the user only for a `viewer.files` on a session connection of a window whose screen holds a pane that names a folder. The control API, the sockets of programs in a pane, agent grants and hosts SHALL have no way to it, and SHALL NOT be able to make a window ask for it. A window SHALL send it only for the user's own drop, name, choice or command, or for a step of the assistant that has passed its gate (see `assistant`), and only over the connection of the pane that it is about. The service SHALL NOT delete an entry, replace one, follow a link of the destination's name or run anything because of such a request.

#### Scenario: A pane of a file
- **WHEN** a connection sends `viewer.files` for a pane that shows a file, or for one that its service does not have
- **THEN** it fails and nothing has changed

#### Scenario: A name that leads elsewhere
- **WHEN** a request names an entry `../other`, or one with a separator
- **THEN** it fails with `invalid` and nothing has changed

#### Scenario: A program asks for it
- **WHEN** a program in a terminal sends `viewer.files` through the control socket
- **THEN** it is refused
