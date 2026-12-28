# Spec Delta

## Purpose

Defines the app on a phone or tablet: a client of remote hosts that shows the desktop workspace in a large window and a compact layout in a smaller one, how terminals are typed into there, and how the app returns after the system suspended it.

## ADDED Requirements

### Requirement: Client Of Remote Hosts Only
The mobile app SHALL show Screens of remote hosts only. It SHALL start no terminal, shell or other program on the device, and SHALL offer no action that would create a local Screen. A new Screen or terminal SHALL be created on the host the user is working on.

#### Scenario: New Screen on the current host
- **WHEN** the user shows a Screen of `vm1` and creates a Screen
- **THEN** the Screen is created on `vm1`

#### Scenario: No host connected
- **WHEN** the app is open without a connected host
- **THEN** it offers to connect to a host, and creating a Screen or a terminal is not available

### Requirement: Layout By Window Size
A window at least 840 logical pixels wide and 480 high SHALL show the desktop workspace, a smaller one the compact layout. The window's size without the software keyboard SHALL decide, not the kind of device, and a change of it SHALL switch the layout at once. The switch SHALL keep the connections, the shown Screen and terminal, and an unsent chat text.

#### Scenario: Tablet in split view
- **WHEN** a window shows the desktop workspace and the system narrows it to 600 pixels
- **THEN** it shows the compact layout with the terminal that had the focus
- **AND** no host sees a new connection

#### Scenario: Phone in landscape
- **WHEN** a phone's window becomes 915 pixels wide and 412 high because the user turned the phone
- **THEN** the compact layout stays

#### Scenario: Software keyboard on a tablet
- **WHEN** a window of 1280 by 800 pixels shows the desktop workspace and the software keyboard covers its lower half
- **THEN** the desktop workspace stays

#### Scenario: Back to the wide window
- **WHEN** the user went to another terminal of the same Screen in the compact layout and the window becomes 1200 pixels wide
- **THEN** the desktop workspace shows that Screen with that terminal focused

### Requirement: Compact Layout Leaves The Host's Layout Alone
The compact layout SHALL show one terminal or one agent chat at a time and SHALL list the hosts, their Screens and all panes of a Screen, floating and hidden ones included. Choosing what to show SHALL send no layout operation to the host. Actions the user takes on a pane or Screen (create, rename, close) SHALL be the same operations as in the desktop workspace.

#### Scenario: Moving through a split Screen
- **WHEN** a Screen has two splits and a floating pane, and the user shows each of the three in turn
- **THEN** the host's layout, its active pane and its active Screen are unchanged

#### Scenario: Pane of a kind the layout cannot show
- **WHEN** a Screen has a viewer pane
- **THEN** the list names it and says that it needs a wider window

#### Scenario: Closing a terminal with a running program
- **WHEN** the user closes a terminal in the compact layout while a program runs in it
- **THEN** the app asks for the same confirmation as the desktop workspace

### Requirement: Agents In Both Layouts
An agent of a connected host that the desktop app shows as a chat SHALL be available as a chat in the desktop workspace and in the compact layout of the mobile app, with the guarantees of `agent-session-view`. The app SHALL look for no agent on the device.

#### Scenario: Agent on a phone
- **WHEN** a terminal of `vm1` runs an agent whose conversation the desktop app can show, and the user opens it in a narrow window
- **THEN** the user can switch between the terminal and the chat, and a message goes to that terminal's agent

#### Scenario: Host without agent support
- **WHEN** a connected host does not offer agent operations
- **THEN** its terminals work and the chat is not offered for them

### Requirement: Terminal Keys Without A Hardware Keyboard
With the software keyboard open, the app SHALL offer Escape, Tab, Control, Alt and the arrow keys. Control and Alt SHALL apply to the next key only, whichever keyboard it comes from. Text of a terminal SHALL reach the program as typed, without corrections or replacements by the keyboard. The message field of the agent chat takes prose, so the keyboard SHALL offer its corrections and suggestions there.

#### Scenario: Control for one key
- **WHEN** the user taps Control and then types `c` and `d` on the software keyboard
- **THEN** the program receives `0x03` and then `d`

#### Scenario: Keyboard closed by the user
- **WHEN** the user has closed the software keyboard and taps the terminal that still has the focus
- **THEN** the software keyboard opens again

### Requirement: Hardware Keyboard
A hardware keyboard SHALL type the characters of the layout chosen in the system, including those of AltGr and of dead keys followed by a letter. The app's key bindings SHALL apply as in the desktop app on Linux. A chord the system keeps for itself SHALL be left to it.

#### Scenario: Dead key
- **WHEN** the layout has `´` as a dead key and the user presses it and then `e`
- **THEN** the terminal receives `é` once

#### Scenario: AltGr
- **WHEN** the layout has `@` on AltGr with Q and the user presses that chord
- **THEN** the terminal receives `@`, and no binding with Alt or Control runs

### Requirement: Return After Suspension
The system may suspend the app or end its connections at any time. Sessions on the hosts SHALL be unaffected. When the app is shown again, it SHALL reconnect the hosts that were connected, with no more than the confirmation of the user that `access-control` asks for where the device key is accepted, and show the Screen and terminal of before. Input typed while a host was not connected SHALL be refused visibly, never kept and sent later. The link between the app and the service inside it SHALL have no deadline for an answer, as that of the desktop app (`mux-protocol`, transport liveness).

#### Scenario: App returns from the background
- **WHEN** the app was in the background long enough for its connection to end, and the user shows it again
- **THEN** the terminal of before shows the program's current screen, and the program was not restarted

#### Scenario: Frozen in the background
- **WHEN** the system freezes the app in the background for ten minutes and lets it go on when the user shows it
- **THEN** the app's own service still answers, and the user can connect to a host without starting the app anew

#### Scenario: Another network
- **WHEN** the device changes from one network to another while a terminal is shown
- **THEN** the app connects again by itself

#### Scenario: Typing without a connection
- **WHEN** the user types `rm notes` while the host is not reachable
- **THEN** the app shows that the input was not sent, and nothing of it reaches the host after the reconnect

#### Scenario: The system ended the app
- **WHEN** the system ended the app while it was in the background, and the user opens it
- **THEN** the app offers the hosts it knew and connects to the last one, and an unsent chat text may be lost

### Requirement: Forwards While Another App Is Shown
While at least one port is forwarded, the app SHALL stay running when another app is shown, and SHALL tell the user with a notification of the system that names the local port of every forward and no host, since it is there also while the app is locked. The user SHALL be able to stop all forwards from the notification, also while the app is locked. The notification SHALL go with the last forward and with the app. A forward SHALL cause no login while the app is not on the screen.

#### Scenario: Page in the browser
- **WHEN** the user forwards port 3000 of `vm1` and uses it for ten minutes in the device's browser
- **THEN** the page keeps loading, and a notification names the port

#### Scenario: Stopped from the notification
- **WHEN** the user stops the forwards from the notification while the app is locked
- **THEN** their loopback ports are closed, the notification is gone, and the app stays locked

#### Scenario: Notifications not allowed
- **WHEN** the user does not let the app show notifications and forwards a port
- **THEN** the forward works, also while another app is shown

### Requirement: One Window
The mobile app SHALL have one window, which holds every open Screen. Actions that open a window or move a Screen to another one SHALL not be offered.

#### Scenario: Command for a new window
- **WHEN** the user opens the list of commands in the desktop workspace of the mobile app
- **THEN** it has no command that opens a window or moves a Screen to one
