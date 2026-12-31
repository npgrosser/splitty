# Spec Delta

## ADDED Requirements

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
