## MODIFIED Requirements

### Requirement: Native Navigation Input Ownership
Native chrome navigation SHALL leave terminal wheel input with the terminal's existing application/scrollback routing. Editing, confirmation and drag interactions SHALL retain priority over chrome wheel navigation. Ordinary vertical wheel input over the Drawer SHALL scroll its Screen list while Screens lie beyond the list's ends, and SHALL select neighboring Screens while all of them are in sight. Wheel input with Shift over the Drawer SHALL select neighboring Screens in both cases. One touchpad swipe over Screens or tabs SHALL be at most one step, including its momentum, and a swipe that scrolled the list SHALL NOT select a Screen. Horizontal tab-strip scrolling SHALL remain available independently of relative selection.

#### Scenario: Terminal and active editing retain input
- **WHEN** wheel input occurs over terminal content or while an editing, confirmation or drag interaction owns the workspace
- **THEN** chrome wheel navigation changes neither the shown Screen nor the selected tab
- **AND** terminal input retains its existing routing where applicable

#### Scenario: Drawer navigation owns its wheel input
- **WHEN** ordinary vertical wheel input occurs over a Drawer with all its Screens in sight, or wheel input with Shift over any Drawer, without another interaction owning input
- **THEN** the neighboring Screen is selected once in displayed order, without wrapping
- **AND** the event is not delivered to terminal content behind the Drawer

#### Scenario: Overflow browsing
- **WHEN** Screens lie beyond an end of the Drawer's list and a user turns the wheel anywhere over the Drawer, or scrolls horizontally through an overflowing tab strip
- **THEN** the view reveals the overflow without changing the selected Screen or tab, also at its ends

#### Scenario: Screens beyond the ends of the list
- **WHEN** Screens lie beyond an end of the Drawer's list
- **THEN** the Drawer says there how many they are and shows the sign of the most urgent thing among them, first of all a program that waits for the user

#### Scenario: The list follows the selection only
- **WHEN** a Screen beyond an end of the list is selected or created
- **THEN** the list brings it into sight
- **WHEN** the user has scrolled away from the selected Screen and other Screens open, close or move
- **THEN** the list does not go back to the selected one

#### Scenario: A swipe over the tabs
- **WHEN** a user swipes vertically over a tab strip and the momentum goes on after the fingers left
- **THEN** the neighboring tab is selected once
- **AND** a new swipe during that momentum selects the next one
