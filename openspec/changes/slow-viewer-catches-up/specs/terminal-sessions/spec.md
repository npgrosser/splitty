## ADDED Requirements

### Requirement: A viewer that does not keep pace
For an opted-in viewer the server SHALL hold back terminal output and the state on an attach while 512 messages or 2 MiB are on their way to the client, and SHALL go on handling the client's requests. A session SHALL NOT wait for a viewer. Where such a viewer does not take its output in time, the server SHALL leave output out for this viewer alone and keep the connection. As soon as the connection has room again, it SHALL send the current dimensions and state as a snapshot marked `skipped`, and the output after it. Within a synchronized update it SHALL wait for the end of the update for at most 200 ms. Where the state cannot be represented, the snapshot SHALL hold the end of the output as a replay on an attach does: filtered, in the modes it starts in, and with concealed text concealed. While the connection holds so much that a state would leave no allowance for replies, an attach SHALL begin the same way, without a state at first. If the session ends meanwhile, the state after all output captured by then SHALL precede the report of its end.

A native window SHALL show such a replacement at once, unless the user has scrolled back, selected text, searches or presses a pointer button in that terminal. Then it SHALL keep what it shows until the user is done. Meanwhile the replacement SHALL follow the output and answer the program in place of the shown terminal, until a newer one is complete.

#### Scenario: A flood of output
- **WHEN** a program prints for longer than the window can follow
- **THEN** the window keeps its connection and all its terminals, the program runs at its own pace, and the terminal shows the end of the output when the program has ended

#### Scenario: The link stands still
- **WHEN** nothing reaches the window for minutes while programs draw and end
- **THEN** each terminal shows its current state once the link runs again, and those of ended programs show their last one

#### Scenario: Two viewers of one session
- **WHEN** one of two viewers of a session takes no output
- **THEN** the other one receives every byte in order

#### Scenario: An attach to a busy connection
- **WHEN** a client attaches to a terminal while its connection has no room
- **THEN** its input to another terminal arrives at once, and the state follows when there is room

#### Scenario: Many terminals attach at once
- **WHEN** a window attaches to many terminals with a long output over a link that is slow or stands still
- **THEN** the connection stays, and each terminal shows its state once it is its turn

#### Scenario: Reading back during a flood
- **WHEN** the user has scrolled back and output is left out meanwhile
- **THEN** the view stays, and scrolling to the end shows the current state
