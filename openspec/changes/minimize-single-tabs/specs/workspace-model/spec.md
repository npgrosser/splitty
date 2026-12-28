## MODIFIED Requirements

### Requirement: Native Minimized Groups
A native window SHALL be able to put a tab group of a Screen aside, tiled or floating, and a single tab without its group. A group SHALL leave the layout in sight, whose other groups take its room; a tab SHALL leave its group, which shows the next one. They SHALL wait in a place that the window shows while it holds something and no group is maximized. This SHALL belong to the window: nothing of it is stored or sent to the server, whose layout keeps the group with its place, size and tabs. The programs SHALL run on, and the terminals SHALL claim no visible size. Going to a tab, from the place where it waits, the Drawer, a notification or a command, SHALL bring it back to its place, with its group if that is aside, a floating one before the others. Tabs of the group that were put aside alone SHALL stay so. A document put aside alone that a program shows again SHALL come back where it would come to the front of its group. The answer to an operation that was sent before SHALL NOT bring it back. Where something waits, the window SHALL show that a program in it waits for the user, and SHALL go to that program's tab first. Closing the tabs beside another one SHALL leave a tab of the group that is put aside alone open.

At least one group SHALL stay in sight, and one of the tiled groups where the layout has any: the last one SHALL NOT be put aside, and when it closes, what was put aside last SHALL come back. The last tab in sight of a group SHALL take the group along. A tab put aside alone SHALL stay so when it is moved to another group from elsewhere, and a group SHALL stay aside through a rearrangement that gives it a new ID, over the loss and return of the connection to its host, and when another window takes its Screen over. Resizing a split SHALL leave the shares of its groups put aside as they are, and docking a floating group SHALL use a tiled group in sight.

#### Scenario: Group put aside and back
- **WHEN** the layout holds the groups `[p1]`, `[p2, p3]` and `[p4]` side by side, the user minimizes the middle one and later chooses `p3` in the Drawer
- **THEN** the window shows `p1` and `p4` over the whole width, and afterwards all three groups in their places and sizes with `p3` shown in the middle
- **AND** no operation on the layout is sent, and no session is ended or replayed

#### Scenario: Last group in sight closes
- **WHEN** a Screen shows one group while two others are put aside, and the tabs of that group close
- **THEN** the group that was put aside last is in sight again, and the other one still waits

#### Scenario: Rearranged while a group is aside
- **WHEN** a group is put aside and another one is moved with an `arrange_panes`, which gives every group a new ID
- **THEN** the same group is still aside

#### Scenario: Program in a group put aside waits
- **WHEN** a program in a group put aside reports that it waits for the user, and the user clicks the group where it waits
- **THEN** the window has shown that it waits, and the click shows that program's tab

#### Scenario: Single tab put aside and back
- **WHEN** a group holds the tabs `[p1, p2, p3]`, the user minimizes `p2`, closes the other tabs beside `p1` and then chooses `p2` where it waits
- **THEN** the group shows `p1` and `p3` meanwhile, only `p3` is closed, and `p2` is shown again beside `p1`
- **AND** no operation that moves a tab is sent
