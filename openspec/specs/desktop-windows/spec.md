# desktop-windows Specification

## Purpose
The windows of the desktop application: they are views of one client, each open Screen is held by exactly one of them, a Screen moves between them without its server hearing of it, and a window opens and closes without ending what the others show.

## Requirements

### Requirement: One Client For All Windows
The desktop application SHALL show its workspace in one or more windows of one process. All windows SHALL share one local service and, for each server (the local service and every connected host), one connection, so a server sees one client however many windows there are. Opening a window SHALL start no service and open no connection, and closing one SHALL end none while another window stays open.

#### Scenario: Second window
- **WHEN** the user opens a second window while the first holds a local screen and a screen of `vm1`
- **THEN** neither the local service nor `vm1` sees a new connection

### Requirement: State Shared By All Windows
Settings, appearance, zoom and key bindings SHALL apply to every window of the application. A question of the local service (see `remote-hosts`, SSH Questions Of The Local Service) SHALL be asked once, not once per window.

#### Scenario: Setting changed in one window
- **WHEN** the user changes the theme in one of two windows
- **THEN** both windows show the new theme

#### Scenario: SSH question with two windows
- **WHEN** the local service asks for a passphrase while two windows are open
- **THEN** one dialog asks, and its answer or dismissal goes back once

### Requirement: Screens Held By Windows
Every screen the application has open, a local screen or a reference to a host's screen, SHALL be held by exactly one of its windows. A window's screen list, shortcut numbers and screen navigation SHALL cover only the screens it holds: local screens in the service's order and a host's screens in the order of their references. Each window SHALL have its own shown screen, which no other window's choice changes.

#### Scenario: Independent selection
- **WHEN** window A holds `work` and `logs`, window B holds `notes`, and the user switches A from `work` to `logs`
- **THEN** B keeps showing `notes`
- **AND** the command for the first screen shows `work` in A and `notes` in B

#### Scenario: Order of a window's local screens
- **WHEN** the service's order is `work`, `notes`, `logs` and window A holds `work` and `logs`
- **THEN** A lists `work` before `logs`, and moving `logs` before `work` in A makes the service's order start with `logs`, `work`

### Requirement: Window Of A New Screen
A screen created or opened from a window SHALL be held by that window. A screen that enters the workspace otherwise (through the CLI, the control API or another client) SHALL be held by the window that was active last. Opening a screen that another window holds SHALL activate that window with the screen shown instead of holding the screen a second time.

#### Scenario: Screen created in a window
- **WHEN** the user creates a screen in window B while window A is open
- **THEN** the screen appears in B's screen list and not in A's

#### Scenario: Screen created through the CLI
- **WHEN** a pane's process creates a screen with the CLI while window B was active last
- **THEN** the screen appears in B's screen list and not in A's

#### Scenario: Screen held by another window
- **WHEN** the user opens, from window A, a screen of `vm1` that window B holds
- **THEN** B becomes the active window and shows that screen
- **AND** A's screen list is unchanged

### Requirement: Moving A Screen Between Windows
The user SHALL be able to move a screen to another window of the application or to a new one, with `screen.move-to-next-window`, `screen.move-to-new-window` and the screen's menu in the screen list. The moved screen SHALL be shown in its new window at the place the orders of Screens Held By Windows give it, and the window it left SHALL show a neighboring screen or close as Closing A Window says. What is written in the chats of its terminals SHALL go along: drafts with their images, and messages that the history has not confirmed yet. A chat that was on display SHALL be so in the new window. A terminal that the user has chosen instead of the chat of its agent SHALL stay one there until the agent ends, also with `agents.openInChat` on. A message that has not gone out yet (see `agent-session-view`, Send a message only to what its user saw) SHALL NOT go out from the new window by itself, and one whose typing has begun SHALL come back as a draft that asks for a check.

#### Scenario: Move to another window
- **WHEN** window A shows `logs` and also holds `work`, and the user moves `logs` to window B
- **THEN** B holds and shows `logs`, and A shows `work`

#### Scenario: Move to a new window
- **WHEN** the user runs `screen.move-to-new-window` for one of the two screens of a window
- **THEN** a new window opens that holds and shows that screen
- **AND** the first window shows its other screen

#### Scenario: A chat with a draft
- **WHEN** a screen goes to another window, moved by the user or because its window closes, while a text with an image stands in the composer of a chat
- **THEN** the chat has the text and the image in the new window

#### Scenario: A message that waits
- **WHEN** a screen moves to another window while a message of a chat waits for the check of its terminal
- **THEN** the message is not sent, and its text stands in the composer in the new window with a notice

#### Scenario: A terminal that was chosen
- **WHEN** a screen moves to another window after the user has gone from the chat of a running agent back to its terminal
- **THEN** the new window shows the terminal, and the chat does not open there by itself

### Requirement: A Move Changes No Server State
A move SHALL change only which window holds the screen: the application SHALL send no workspace operation, SHALL neither detach nor attach a session, and SHALL keep each terminal's content, history and modes as they were. The only messages a move causes SHALL be the size reports of the screen's panes at their size in the new window (see `terminal-sessions`, Client Size Reports).

#### Scenario: Running program
- **WHEN** a screen whose pane runs a program and holds 5000 lines of history moves to another window
- **THEN** the program keeps running and its server receives no workspace operation, `detach` or `attach`
- **AND** the pane shows the same content and scrolls back through the same history in the new window

#### Scenario: Remote screen
- **WHEN** a screen of `vm1` moves to another window
- **THEN** `vm1`'s connection stays as it is and the screen appears in `vm1`'s group in its new window

### Requirement: Opening A Window
`window.new` SHALL open another window of the application that holds one new local screen, created as any new local screen is. A window opened for a moved screen (`screen.move-to-new-window`) SHALL hold only that screen. A new window SHALL NOT change the screens or the shown screen of the windows already open.

#### Scenario: New window
- **WHEN** the user runs `window.new` in a window that shows `work`
- **THEN** a second window opens showing a new local screen that only it holds
- **AND** the first window still shows `work`

### Requirement: Closing A Window
Closing a window (its close control or `window.close`) while the application has another one SHALL close what the window holds: its local screens SHALL be closed and the hosts' screens it holds SHALL be detached, their sessions staying on their hosts. The application SHALL ask the local service once what closing the window's local screens ends (see `mux-protocol`, Close Assessment). When nothing ends, the screens SHALL close without a question. Otherwise the window SHALL ask one question that names what ends and offers to keep the window open, to close its screens, or to move them to another window; moving SHALL hand every screen the window holds to the window that was active last among the others, each with its sessions and terminal state, and SHALL end nothing. A window that holds only hosts' screens SHALL close without an assessment and without a question. A window whose last screen was closed, detached or moved away SHALL close unless it is the application's last, which stays open without a screen.

#### Scenario: One of two windows closed
- **WHEN** window B, which holds the local screen `notes` with a running program, is closed while window A is open
- **THEN** B asks whether to close it, naming one running session, and nothing closes before the answer

#### Scenario: Closing confirmed
- **WHEN** the user answers that question with closing
- **THEN** `notes` is closed with its program, and B closes

#### Scenario: Moving instead of closing
- **WHEN** the user answers that question with moving to another window
- **THEN** B closes, `notes` is in A's screen list with its program running, and A still shows the screen it showed

#### Scenario: Nothing ends
- **WHEN** window B holds only a local screen with an idle shell and is closed while window A is open
- **THEN** the screen closes without a question, and B closes

#### Scenario: A window with a host's screens
- **WHEN** window B holds only the screen `api` of the host `vm1` and is closed while window A is open
- **THEN** `api` is detached without a question, its sessions keep running on `vm1`, and B closes

#### Scenario: Last screen of a window
- **WHEN** the only screen of window B is closed or moved to window A
- **THEN** B closes and A stays open

#### Scenario: Last screen of the last window
- **WHEN** the only screen of the application's only window is closed
- **THEN** the window stays open without a screen and offers to create one

### Requirement: Closing The Application
Closing the application's last window, and `window.quit` in any window, SHALL close the application for all windows as `client-connections` (Native Local Terminal Close Assessment, Native Owned Window Close Acceptance) and `remote-screens` (Collapse And Terminate) specify.

#### Scenario: Quit with two windows
- **WHEN** `window.quit` is confirmed while two windows are open
- **THEN** both windows close and the application ends

#### Scenario: Quit declined
- **WHEN** `window.quit` asks because a terminal runs a program and the user declines
- **THEN** every window stays open with its screens

### Requirement: Moving A Group Of Screens
The user SHALL be able to move every screen a window holds of one group, its local screens or those of one host, to another window or to a new one in one step, with `screen.move-group-to-next-window`, `screen.move-group-to-new-window` and a host's panel. The screens SHALL keep their order, the receiving window SHALL show the first, and A Move Changes No Server State SHALL hold for each. A screen of that group opened afterwards SHALL be held by the window that opens it.

#### Scenario: A host's screens to a new window
- **WHEN** a window holds `api` and `infra` of `vm1` and a local screen, and the user moves `vm1`'s screens to a new window
- **THEN** the new window holds `api` and `infra` in that order and shows `api`, `vm1`'s connection stays as it is, and the first window keeps its local screen

#### Scenario: The only group of a window
- **WHEN** a window holds only local screens and the user moves them to another window
- **THEN** that window lists them in their order, and the window they left closes

#### Scenario: A screen that is gone
- **WHEN** one of the group's screens was closed on its server before the move is carried out
- **THEN** the other screens move and nothing else changes

### Requirement: Say Calmly What Is Awaited
A surface of a window that has no content yet (a chat, a terminal, a Screen or a document) SHALL say what it waits for, in the same way everywhere, and only once the wait has lasted 150 ms. It SHALL NOT make a statement about content that has not arrived, such as that there is none.

#### Scenario: Content that is there soon
- **WHEN** the user switches to a Screen whose terminals are attached within 100 ms
- **THEN** no sign of waiting appears in between

### Requirement: Screenshots Show Only This Window
A screenshot of a window or of a pane SHALL hold only what the application itself draws there. Nothing of other programs or of the desktop SHALL be in it, and it SHALL need no permission of the system. A command for a screenshot SHALL put the picture into the clipboard or into the file that the user chooses, and nowhere else. A screenshot of a pane SHALL show that pane alone, also where the window changes meanwhile. Where there is no picture, or the clipboard does not take it, the window SHALL say so.

#### Scenario: Another program over the window
- **WHEN** another program covers half of the window and the user copies a screenshot of it
- **THEN** the picture shows the whole window and nothing of the other program

#### Scenario: Translucent window
- **WHEN** the desktop shines through the window and the user saves a screenshot
- **THEN** the picture has the color of the window there

#### Scenario: Window that changes meanwhile
- **WHEN** the user copies a screenshot of a pane and the window becomes wider before the picture is there
- **THEN** nothing of the pane beside it is in the picture

#### Scenario: Clipboard in use
- **WHEN** another program keeps the clipboard open for longer than a second
- **THEN** the window says that the screenshot failed

#### Scenario: Pane out of view
- **WHEN** the settings are open and the user copies a screenshot of the focused pane
- **THEN** the window says that this pane is not in view, and the clipboard stays as it was

### Requirement: Recent Tabs
A window SHALL list the tabs of all its screens, those of connected hosts included: the tab in use, then the others by their last use in this window, then the unused ones in the order of the drawer. A tab SHALL count as used once it has had the focus for the time after which a pane counts as seen. The list SHALL begin at the tab used before the one in use. Choosing a tab SHALL do what choosing it in the drawer does. The order SHALL last only as long as the application runs.

#### Scenario: Back and forth
- **WHEN** the user has worked in tab A and then in tab B, opens the list and confirms, and does both again at once
- **THEN** A has the focus after the first time and B after the second

#### Scenario: Passing through tabs
- **WHEN** the user leaves tab A, stays on B and C for half a second each and then works in D
- **THEN** the list begins at A

#### Scenario: A tab of a host
- **WHEN** a local screen is shown and the user chooses a tab of a host's screen
- **THEN** the window shows that screen with the focus in that tab

#### Scenario: A host that is away
- **WHEN** the connection to a host is lost
- **THEN** the list leaves out its tabs

#### Scenario: A tab out of sight
- **WHEN** the user chooses a tab that is minimized, or that a maximized group covers
- **THEN** it comes into view with the focus, as from the drawer

#### Scenario: A tab closes
- **WHEN** a tab closes while the list is open
- **THEN** it leaves the list, and the others keep their order
