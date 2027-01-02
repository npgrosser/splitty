## ADDED Requirements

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
