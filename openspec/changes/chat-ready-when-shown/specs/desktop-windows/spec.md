## ADDED Requirements

### Requirement: Say Calmly What Is Awaited
A surface of a window that has no content yet (a chat, a terminal, a Screen or a document) SHALL say what it waits for, in the same way everywhere, and only once the wait has lasted 150 ms. It SHALL NOT make a statement about content that has not arrived, such as that there is none.

#### Scenario: Content that is there soon
- **WHEN** the user switches to a Screen whose terminals are attached within 100 ms
- **THEN** no sign of waiting appears in between

## MODIFIED Requirements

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
