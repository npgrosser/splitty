## MODIFIED Requirements

### Requirement: Pane State From Session Snapshots
Session snapshots SHALL carry `displayTitle` and `busy`, and an ordinary terminal pane's title SHALL match its session's display title. `busy` denotes a known foreground process other than the session's original shell or the program of its managed job, not agent thinking; exited sessions are not busy. `displayTitle` SHALL use the last title a program other than the original shell set with OSC 0 or OSC 2 when there is one, else the foreground process name; the program of a managed job SHALL count as such a program unless it is a shell itself; for known shell names it SHALL include the working directory, shortened under the server user's home. Display titles SHALL be plain text bounded to 500 characters. Process name and working directory SHALL be known on Linux and macOS; on other platforms they MAY be empty. The server SHALL refresh these values while no client is attached and SHALL close panes on exit itself (see `terminal-sessions`, Process Exit); clients SHALL use these values and leave automatic exit closure to the server.

#### Scenario: Reconnect to an unattended pane
- **WHEN** a process changes while no window shows its pane and a client later resynchronizes
- **THEN** the snapshot gives its current `displayTitle` and `busy` state and the pane title matches

#### Scenario: Foreground program changes
- **WHEN** the user starts `vim` in a pane's shell
- **THEN** within about a second the session's next snapshot gives `busy` true and `displayTitle` `vim`

#### Scenario: Program sets a window title
- **WHEN** a program other than the shell in a pane's session sets the OSC 2 title `build`
- **THEN** the session's next snapshot gives `displayTitle` `build`

#### Scenario: The program of a job sets a title
- **WHEN** the program of a managed job sets the OSC 2 title `Fix the export`
- **THEN** the job session's next snapshot gives that `displayTitle` and `busy` false
