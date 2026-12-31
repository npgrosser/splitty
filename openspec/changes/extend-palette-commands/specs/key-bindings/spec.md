# Spec Delta

## ADDED Requirements

### Requirement: Group Sizes By Command
The commands `pane.widen`, `pane.narrow`, `pane.heighten` and `pane.shorten` SHALL change the room of the focused group by a tenth of the nearest split around it in that direction. All others in that split SHALL give or take their part, and none SHALL become smaller than a twentieth of it. `pane.equalize` SHALL give the same size to all parts of each split of the shown Screen. A command that is given before the last one has taken effect SHALL build on that one, and one that is given after somebody else has changed the sizes SHALL build on theirs.

#### Scenario: Wider at the cost of all others
- **WHEN** three groups beside each other have 40, 30 and 30 percent of the width and the user runs *Make Group Wider* in the first
- **THEN** they have 50, 25 and 25 percent

#### Scenario: Twice in a row
- **WHEN** the user runs *Make Group Wider* twice before the server has confirmed the first
- **THEN** the group has grown by two steps

#### Scenario: Changed elsewhere
- **WHEN** a group has grown from 50 to 60 percent, another client gives it 50 percent again, and the user runs *Make Group Wider*
- **THEN** it has 60 percent

#### Scenario: Nothing beside it
- **WHEN** the shown Screen holds one group and the user runs *Make Group Wider*
- **THEN** nothing changes and no operation is sent

## MODIFIED Requirements

### Requirement: Window Commands
The native window SHALL name every action a key can start as a command with a stable identifier (lowercase words joined by `.` and `-`, such as `screen.next`, `tab.move-left`, `screen.select.3`). Every command other than the palette's own SHALL be reachable from the command palette whether or not a key is bound to it. The palette SHALL leave out a command that the system or the device cannot carry out. Wherever the window shows the key of a command (the palette, menus, tooltips, hints, the Keyboard page), it SHALL show the key currently bound, and none for an unbound command. The `--help` text SHALL list the default keys.

#### Scenario: Rebound key in a menu
- **WHEN** the user binds `pane.split-right` to another key
- **THEN** the terminal's context menu and the palette show the new key beside Split Right

#### Scenario: Unbound command
- **WHEN** a command has no key
- **THEN** the palette lists it without a key and running it there carries it out

#### Scenario: Command without a use here
- **WHEN** the application runs on a system on which it cannot take a screenshot
- **THEN** the palette lists no command for screenshots
