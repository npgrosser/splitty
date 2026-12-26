## MODIFIED Requirements

### Requirement: Desktop without its application
An application that quits, by a command of its own or because the system ends it in an orderly way, SHALL say so to its desktop with a `closed` control frame of the code `closed` before it ends the connection. It SHALL NOT say so where nobody has asked for its end: after a failure of its connection, of its own work with the desktop, or of the display. A desktop whose connection ends without that word SHALL go on for two minutes as if the application were there, with all Screens, viewers, managed jobs, forwards and shared ports. An application that takes the desktop over in that time SHALL get all of it, and SHALL NOT have to wait for what the lost one had open. After that time the desktop SHALL end as if the application had quit. An application that is lost again within ten seconds SHALL NOT extend the time. A desktop that has neither a Screen nor an open host (see `remote-screens`, Hosts Of A Lost Application) SHALL NOT wait.

#### Scenario: A crash
- **WHEN** the application dies and another one is launched within two minutes
- **THEN** all Screens return with their original processes, kept or not

#### Scenario: A host that does not answer
- **WHEN** the lost application was connected to a host that does not answer, and another one is launched at once
- **THEN** it gets the desktop, although the connection to that host has yet to end

#### Scenario: Nobody comes
- **WHEN** two minutes pass after the loss without another application
- **THEN** the Screens that are not kept and their jobs end, kept Screens stay, and a desktop without kept Screens ends

#### Scenario: A desktop that brings its application down
- **WHEN** every application that takes the desktop over is lost again within ten seconds
- **THEN** the desktop ends two minutes after the first loss, and the next launch has a fresh workspace

#### Scenario: A failure that the application survives
- **WHEN** the application has lost its service and offers to start again
- **THEN** a desktop that is still there waits for that start

#### Scenario: The display fails
- **WHEN** the display server ends under a running application, and with it the application
- **THEN** the desktop waits as after a crash

#### Scenario: An application of an earlier version
- **WHEN** an application that does not say that it quits leaves the desktop
- **THEN** what is not kept ends two minutes later

#### Scenario: Only the Screens of a host
- **WHEN** the application is lost with Screens of `vm1` open and without a local Screen, and another one is launched within two minutes
- **THEN** that one takes the desktop over and connects `vm1`
