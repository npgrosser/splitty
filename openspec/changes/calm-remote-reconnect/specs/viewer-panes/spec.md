## MODIFIED Requirements

### Requirement: A Document Comes To The Front
When a screen snapshot brings a viewer pane that the screen did not have, or a higher `revision` of one, and the pane is its slot's active pane, the window that holds the screen SHALL show it as the tab of that slot, also while it shows another screen. The keyboard SHALL move to the document only when it was in the pane that the document covers. The first snapshot of a screen after the window opened it SHALL bring nothing to the front. When a host that was lost is connected again, the window SHALL compare the first snapshot of each of its screens with the last one before the loss.

The document SHALL stay behind the pane in front when that is

- a pane that the user writes in, be it in its terminal, in the chat over it or in the notes of a document,
- a terminal pane other than the document's origin, or
- a viewer pane whose review a process waits for (see `viewer-annotations`, Waiting For A Review),

and its tab SHALL carry a mark until the document was in front, also when it moves to another screen meanwhile. The user writes in a pane for 5 seconds after typing or deleting a character there, and no longer once Enter was pressed. A field that the window has open over its panes SHALL keep the keyboard when a document arrives.

When the server has accepted the user's answer to a waiting review, the window SHALL show the terminal pane that the document was opened from again, if the document covers it as a tab of the same slot. The keyboard SHALL go to that terminal only when it was in the document. When the pane with the keyboard goes, the keyboard SHALL go to the pane that its slot shows then, if the slot is still there.

#### Scenario: An agent shows its plan
- **WHEN** the window shows terminal pane `p1` with the keyboard, nobody has typed for a minute, and an agent in `p1` runs `splitty open PLAN.md`
- **THEN** the window shows the plan in place of `p1`, and the keyboard is in the plan

#### Scenario: A plan in another group
- **WHEN** the plan arrives in a slot beside `p1`, which has the keyboard
- **THEN** the window shows the plan in that slot, and the keyboard stays in `p1`

#### Scenario: While a line is written
- **WHEN** the user is typing a line into `p1` and an agent in `p1` runs `splitty open PLAN.md`
- **THEN** `p1` stays in front with the keyboard, and the tab of the plan has a mark until the user chooses it

#### Scenario: The user runs the command
- **WHEN** the user types `splitty open PLAN.md` into `p1` and presses Enter
- **THEN** the window shows the plan

#### Scenario: An agent behind another terminal
- **WHEN** the terminal panes `p1` and `p2` are tabs of one slot with `p2` in front, and an agent in `p1` runs `splitty open PLAN.md`
- **THEN** `p2` stays in front, and the tab of the plan has a mark

#### Scenario: Shown again
- **WHEN** the plan is a tab behind `p1` and `splitty open PLAN.md` runs in `p1` again
- **THEN** the window shows the plan

#### Scenario: The review is answered
- **WHEN** an agent in `p1` waits for the review of its plan, which covers `p1`, and the user approves the plan
- **THEN** the window shows `p1` again

#### Scenario: The user has gone on
- **WHEN** the user approves the plan that covers `p1` and types into `p2` beside it before the server has answered
- **THEN** the window shows `p1` again, and the keyboard stays in `p2`

#### Scenario: A document beside other terminals is closed
- **WHEN** the plan covers `p2` in the right one of two groups, has the keyboard and is closed
- **THEN** the window shows `p2` with the keyboard

#### Scenario: Shown while the host is away
- **WHEN** an agent in `p1` runs `splitty open PLAN.md` while the window has lost its host, and the host is connected again
- **THEN** the window shows the plan in place of `p1`
