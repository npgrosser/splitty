# Spec Delta

## MODIFIED Requirements

### Requirement: Native Local Terminal Close Assessment
The experimental native local workspace SHALL use one terminal close policy for pane, Screen and application close requests; the application closes with its last window or with Quit (see `desktop-windows`, Closing The Application). Before it asks or closes, it SHALL obtain the server's close assessment of the target (see `mux-protocol`, Close Assessment) and SHALL require confirmation when that assessment asks, when the server does not assess, or when an affected creation, Screen or reconciliation of the client is still unresolved; known idle targets SHALL not. The application's assessment SHALL include the Screens of every window, hidden ones too, and pending local creations. Closing a window that is not the last ends nothing and SHALL be neither assessed nor asked about. A pane or Screen close that the assistant wants and that its gate has let through or the user has agreed to (see `assistant`, What Waits For The User) SHALL need no second confirmation, unless a text would be lost with it, something is unresolved, or more programs run than were known by then. Cancellation SHALL preserve affected sessions and layout. This policy covers the owned local terminal workspace only.

#### Scenario: Busy pane and Screen close
- **WHEN** a pane button, pane-close shortcut or Screen close would end a session the server's assessment reports running
- **THEN** the native window asks for confirmation before submitting the close
- **AND** cancellation leaves the sessions and authoritative layout intact
- **AND** confirmation uses the existing close operation for the selected scope

#### Scenario: Known idle and unresolved impact
- **WHEN** the server's assessment lists nothing for the affected local sessions
- **THEN** the close can proceed without a prompt
- **WHEN** an affected session is still starting or a local creation is unresolved
- **THEN** the close requires confirmation rather than treating missing state as idle

#### Scenario: Hidden busy session on window close
- **WHEN** the close of the last window is requested while a hidden Screen contains a busy terminal
- **THEN** confirmation describes ending the owned local workspace
- **AND** cancellation leaves the window, hidden session and its output stream usable

#### Scenario: Busy session in another window on Quit
- **WHEN** Quit is requested in one window while a Screen held by another window contains a busy terminal
- **THEN** confirmation describes ending the owned local workspace
- **AND** cancellation leaves every window and that session usable

#### Scenario: One of several windows closed
- **WHEN** a window that is not the last is closed while one of its Screens contains a busy terminal
- **THEN** the window closes without an assessment or a question
- **AND** the terminal keeps running in the window that takes the Screen over

#### Scenario: Service without assessment
- **WHEN** the close target's service does not announce `close-assessment-v1`
- **THEN** the native window asks a generic confirmation, also for an idle target

#### Scenario: Close by the assistant
- **WHEN** the user asks the assistant to close a Screen in which only a monitor runs, and its gate lets that through
- **THEN** the Screen closes without a question
- **WHEN** the same Screen has a scratchpad with text
- **THEN** the native window asks for confirmation before submitting the close
