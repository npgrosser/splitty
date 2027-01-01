# access-control Delta

## ADDED Requirements

### Requirement: A File Is Written Only By Its Window
The service SHALL write a file of the user only for a `viewer.write` on a session connection of a window whose screen holds a pane that names this file, or a folder for a new one. The control API, the sockets of programs in a pane, agent grants and hosts SHALL have no way to it, and SHALL NOT be able to make a window save. The service SHALL replace only the file that its own record of the pane names. A new file SHALL be named by an absolute folder, as in a listing of that pane, and one plain name that leads nowhere else. It SHALL write only regular files, SHALL NOT run anything because of a write, and SHALL NOT log the text. A temporary file SHALL have the permissions of the file that it replaces from the beginning, and SHALL be gone after a failure.

#### Scenario: A pane of another screen
- **WHEN** a connection names a pane that its service does not have, or one that shows no file
- **THEN** the write fails and nothing is written

#### Scenario: A name that leads elsewhere
- **WHEN** a write names a child such as `../other` or one with a separator
- **THEN** it fails with `invalid` and nothing is written

#### Scenario: A program asks for it
- **WHEN** a program in a terminal sends `viewer.write` through the control socket
- **THEN** it is refused
