# Spec Delta

## ADDED Requirements

### Requirement: Screenshots Show Only This Window
A screenshot of a window or of a pane SHALL hold only what the application itself draws there. Nothing of other programs or of the desktop SHALL be in it, and it SHALL need no permission of the system. A command for a screenshot SHALL put the picture into the clipboard or into the file that the user chooses, and nowhere else. Where there is no picture, the window SHALL say so and change neither.

#### Scenario: Another program over the window
- **WHEN** another program covers half of the window and the user copies a screenshot of it
- **THEN** the picture shows the whole window and nothing of the other program

#### Scenario: Translucent window
- **WHEN** the desktop shines through the window and the user saves a screenshot
- **THEN** the picture has the color of the window there

#### Scenario: Pane out of view
- **WHEN** the settings are open and the user copies a screenshot of the focused pane
- **THEN** the window says that this pane is not in view, and the clipboard stays as it was
