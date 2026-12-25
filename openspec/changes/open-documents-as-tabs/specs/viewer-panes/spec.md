## ADDED Requirements

### Requirement: A Document Comes To The Front
When a screen snapshot brings a viewer pane that the screen did not have, or a higher `revision` of one, and the pane is its slot's active pane, the window that holds the screen SHALL show it as the tab of that slot, also while it shows another screen. The keyboard SHALL move to the document only when it was in the pane that the document covers. The first snapshot of a screen after the window opened it or its host connected SHALL bring nothing to the front.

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

## MODIFIED Requirements

### Requirement: Opening A Viewer
On the screen operation `open_viewer`, the server SHALL add a viewer pane for the op's `source` without starting a session and without any effect. With `paneId`, the pane SHALL go next to that pane: for `placement` `right` (the default), `left`, `above` or `below` as `split_pane` places a new pane next to a pane of the root layout, with the `horizontal` axis for `left` and `right`, the `vertical` axis for `above` and `below`, and before the anchor for `left` and `above`; for `tab` at the end of the anchor's slot, in the root layout or in a floating entry, as its active pane. A floating entry holds no splits, so every placement next to a pane of a floating entry SHALL add the viewer pane as `tab` does. Without `newPaneId`, every placement next to a terminal pane SHALL add the viewer pane as the active tab of the slot of the first viewer pane in layout order whose origin is that terminal and that stands in another slot than the terminal, when there is one, so that the documents a terminal shows share the group that they were given. Without `paneId`, the pane SHALL become the only pane of a root layout that holds no pane, or else the right child of a new `horizontal` split with sizes `[0.5, 0.5]` around the root layout. The server SHALL set `originPaneId` to `paneId` when that names a terminal pane, to that pane's own `originPaneId` when it names a viewer pane, and leave it out otherwise. A `file` source's `path` MUST be absolute, MUST NOT start with `//` or hold a backslash or a `.` or `..` segment, MUST be at most 4,096 bytes long, and MUST be free of control characters and of the invisible formatting characters U+200B to U+200F, U+202A to U+202E, U+2060 to U+206F and U+FEFF; a `text` source's `text` MUST be at most 262,144 bytes of UTF-8, its `title` 1 to 200 characters without control characters, and its `format`, when given, `markdown`; a `cwd`, when given, MUST be absolute. The server SHALL reject the op atomically when one of these fails or when `paneId` names no pane of the screen. `newPaneId` follows the identifier rules of `workspace-model`.

#### Scenario: To the right of a terminal
- **WHEN** `open_viewer` names pane `p1`, the only pane of its screen, without a placement
- **THEN** the root becomes a `horizontal` split `[slot(p1), slot(viewer pane)]` with sizes `[0.5, 0.5]`, and no session is spawned

#### Scenario: As a tab of a floating group
- **WHEN** `open_viewer` names pane `p4` of a floating entry with `placement` `tab`
- **THEN** the floating entry's slot holds `[p4, viewer pane]` with the viewer pane active, under the same bounds

#### Scenario: A second document of the same terminal
- **WHEN** viewer pane `v1`, opened from terminal pane `p1` through the CLI, shows `PLAN.md` to the right of `p1`, and `open_viewer` without `newPaneId` names `p1` for `notes.md`
- **THEN** the new viewer pane is the active tab of `v1`'s slot, and the root layout gains no split

#### Scenario: A document in a group that the user has made
- **WHEN** the user has dragged viewer pane `v1`, opened from terminal pane `p1`, out of `p1`'s slot to the right, and `open_viewer` without `newPaneId` names `p1` with `placement` `tab`
- **THEN** the new viewer pane is the active tab of `v1`'s slot

#### Scenario: Beside a terminal whose documents are its own tabs
- **WHEN** viewer pane `v1`, opened from terminal pane `p1`, is a tab of `p1`'s slot, and `open_viewer` without `newPaneId` names `p1` with `placement` `right`
- **THEN** the new viewer pane appears to the right of that slot

#### Scenario: Without an anchor
- **WHEN** `open_viewer` carries no `paneId` on a screen whose root is the slot `[p1]`
- **THEN** the root becomes a `horizontal` split `[slot(p1), slot(viewer pane)]`

#### Scenario: A relative path
- **WHEN** `open_viewer` carries the `file` path `docs/plan.md`
- **THEN** the op is rejected and the workspace is unchanged

#### Scenario: A text over the limit
- **WHEN** `open_viewer` carries a `text` of 262,145 bytes
- **THEN** the op is rejected and the workspace is unchanged

#### Scenario: Directional placement in a floating group
- **WHEN** `open_viewer` names floating pane `p4` with `placement` `below`
- **THEN** the floating entry's slot holds `[p4, viewer pane]` with the viewer pane active, as with `tab`

#### Scenario: A path with a dot segment
- **WHEN** `open_viewer` carries the `file` path `/home/me/app/../secrets.txt`
- **THEN** the op is rejected and the workspace is unchanged

#### Scenario: An unknown format
- **WHEN** `open_viewer` carries a `text` source with the `format` `html`
- **THEN** the op is rejected and the workspace is unchanged
