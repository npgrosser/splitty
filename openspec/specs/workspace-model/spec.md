# workspace-model Specification

## Purpose
Defines the multiplexer domain model the server is the source of truth for: the workspace with its screens, each screen's layout tree of splits, slots and panes, floating panes, and the layout operations that change them. Transport of these operations is covered by `mux-protocol` and `control-api`; the terminal processes behind panes are covered by `terminal-sessions`.

## Requirements

### Requirement: Workspace Structure
The server SHALL hold exactly one workspace consisting of a set of screens, an explicit screen order, and at most one active screen. Each screen SHALL carry an ID, an optional name, a revision counter, a root layout tree, a list of floating entries, a pane table, and a session table in which every terminal pane created by a layout operation references exactly one session. A viewer pane references no session (see `viewer-panes`). The workspace SHALL additionally hold managed-job records and deduplication tombstones. A job pane/session SHALL identify its job, including when its process is no longer running; removing a pane SHALL not silently reuse or erase the job's identity.

#### Scenario: Fresh server without prior state
- **WHEN** the server starts with no persisted workspace
- **THEN** the workspace contains no screens, an empty screen order, no active screen and no managed jobs

#### Scenario: Screen listings follow the screen order
- **WHEN** a client or the CLI lists the screens of the workspace
- **THEN** the screens are returned in the workspace's screen order

#### Scenario: A viewer pane next to a terminal
- **WHEN** a screen holds a terminal pane and a viewer pane
- **THEN** its session table holds exactly one session, the terminal pane's

### Requirement: Layout Tree Shape
A screen's layout tree SHALL consist of two node kinds: a `slot`, which holds an ordered stack of panes (shown as tabs) and an optional active pane, and a `split`, which holds an axis, two or more ordered children, and one size per child. A `horizontal` split SHALL lay out its children left to right and a `vertical` split SHALL lay them out top to bottom. Sizes SHALL be fractions of the parent's extent.

#### Scenario: Horizontal split of two panes
- **WHEN** a screen's root is a `horizontal` split with children `[slot A, slot B]` and sizes `[0.5, 0.5]`
- **THEN** slot A occupies the left half and slot B the right half of the screen

#### Scenario: Stacked panes share one slot
- **WHEN** a slot holds panes `[p1, p2]`
- **THEN** both panes occupy the same area and only one of them is shown at a time

### Requirement: Layout Operations
The server SHALL change the workspace only through operations: workspace-level `apply_template`, `create_screen`, `close_screen`, `rename_screen`, `set_active_screen`, `move_screen`, `move_pane_to_screen`, `move_tab_group_to_screen`, and screen-level `split_pane`, `new_tab`, `close_pane`, `resize_split`, `move_pane`, `move_tab`, `arrange_panes`, `select_tab`, `float_pane`, `dock_pane`, `move_float`, `set_scratchpad`, `open_viewer`, `put_annotations`, `remove_annotations`, `put_replies`, `remove_replies`, `mark_sent`, plus `create_job`, `stop_job`, `forget_job`, trusted job lifecycle/ownership operations, and trusted viewer operations the server derives from control API requests: an agent's reply to an annotation, and the start and end of a wait for a review (see `viewer-annotations`). An operation SHALL have the same effect on the model whether it arrives over `mux-protocol` or `control-api`, except `apply_template`, `set_scratchpad`, `put_annotations`, `remove_annotations`, `put_replies`, `remove_replies` and `mark_sent`, which only `mux-protocol` accepts (see `templates`, `session-scratchpad` and `viewer-annotations`). Job operations SHALL preserve the authorization and idempotency rules of `managed-jobs` at every entry point; lifecycle and ownership updates SHALL not be accepted as arbitrary client-authored state, and neither SHALL the trusted viewer operations over any transport.

#### Scenario: Same op from two transports
- **WHEN** an identical `split_pane` op is applied once over a client connection and once via the HTTP control API against identical workspaces
- **THEN** both resulting workspaces have the same layout structure and both spawn one new session

#### Scenario: Screen-level op on an unknown screen
- **WHEN** a screen-level op names a screen ID that does not exist
- **THEN** the server rejects the op with a "screen not found" error

#### Scenario: Job start through two interfaces
- **WHEN** the same authorized `create_job` intent and request ID reach the job API and mux API
- **THEN** both resolve to the same job and layout without a second session

#### Scenario: Scratchpad only through the window
- **WHEN** a `set_scratchpad` op arrives over the control API
- **THEN** the server refuses it, and the workspace stays unchanged

#### Scenario: Viewer from both transports
- **WHEN** an identical `open_viewer` op is applied once over a client connection and once via the HTTP control API against identical workspaces
- **THEN** both resulting workspaces hold the same viewer pane in the same place, and neither spawns a session

#### Scenario: Annotations only through the window
- **WHEN** a `put_annotations`, `remove_annotations`, `put_replies`, `remove_replies` or `mark_sent` op arrives over the control API
- **THEN** the server refuses it, and the workspace stays unchanged

#### Scenario: No client writes an agent's reply
- **WHEN** a client submits an operation that would add an agent's reply or start a wait for a review, over a client connection or the control API
- **THEN** the server refuses it, and the workspace stays unchanged

#### Scenario: Relative Screen placement through either interface
- **WHEN** an identical valid `move_screen` is applied through the session protocol or the control API against identical workspaces
- **THEN** both produce the same Screen order without changing Screen content or sessions

### Requirement: Atomic Rejection
The server MUST validate every operation against the current state and MUST leave the whole workspace unchanged when an operation is rejected. A rejected operation SHALL NOT spawn or end any session.

#### Scenario: Split of an unknown pane
- **WHEN** a client sends `split_pane` for a pane ID the screen does not contain
- **THEN** the op is rejected with a "pane not found" error
- **AND** all screens, panes and sessions remain exactly as before

#### Scenario: Later ops still apply after a rejection
- **WHEN** an op is rejected and a valid op for the same screen follows
- **THEN** the valid op is applied against the unchanged state

### Requirement: Screen Revision
The server SHALL increment a screen's revision by exactly one for every successful screen-level operation and for every successful `rename_screen` on it. A screen created or re-created by `create_screen` SHALL have revision 1.

#### Scenario: Revision after a split
- **WHEN** a successful `split_pane` is applied to a screen with revision 4
- **THEN** the screen's revision is 5

#### Scenario: Rejected op keeps the revision
- **WHEN** a screen-level op on a screen with revision 4 is rejected
- **THEN** the screen's revision stays 4

### Requirement: Identifier Assignment
The server SHALL use a client-supplied `screenId` (on `create_screen`) and `newPaneId` (on `create_screen`, `split_pane`, `new_tab` and `open_viewer`) verbatim as the new screen's or pane's ID. A `newPaneId` that already names a pane anywhere in the workspace, in a layout or a floating entry, SHALL make the op invalid, and it SHALL be rejected atomically (see Atomic Rejection). When those IDs are omitted the server SHALL generate short prefixed IDs (`screen-…`, `pane-…`). Session, layout node and floating entry IDs SHALL always be generated by the server.

#### Scenario: Client-supplied pane ID
- **WHEN** a client sends `split_pane` with `newPaneId` `terminal-5`
- **THEN** the new pane in the model has ID `terminal-5`
- **AND** its session has a server-generated ID of the form `sess-<8 hex chars>`

#### Scenario: Server-generated screen ID
- **WHEN** `create_screen` is applied without a `screenId`
- **THEN** the new screen gets an ID of the form `screen-<8 hex chars>`

#### Scenario: Pane ID already in use
- **WHEN** a client sends `split_pane` with `newPaneId` `terminal-5` while a pane `terminal-5` exists on another screen
- **THEN** the op is rejected, the workspace is unchanged, and no session is spawned

#### Scenario: Client-supplied viewer pane ID
- **WHEN** a client sends `open_viewer` with `newPaneId` `viewer-0123456789abcdef`
- **THEN** the new viewer pane has that ID, and no session is created

### Requirement: Screen Creation
On `create_screen` the server SHALL create a screen whose root layout is a single slot holding one new `terminal` pane backed by one new session. The session SHALL use the shell profile given in the op, or the server's default shell profile when none is given. A new screen SHALL be appended to the end of the screen order, and SHALL become the active screen only if the workspace had no active screen. If `screenId` names an existing screen without any pane, the server SHALL re-create that screen in place: its layout becomes a single slot with the new pane, it keeps its name unless the op gives one, and it keeps its place in the screen order. If `screenId` names an existing screen that has at least one pane, in its root layout or in a floating entry, the server SHALL reject the op with a "screen already exists" error. If no name is supplied or retained, the server SHALL assign the first unused name Screen N within this workspace.

#### Scenario: First screen becomes active
- **WHEN** `create_screen` is applied to a workspace without screens
- **THEN** the workspace contains one screen with one pane and one session
- **AND** that screen is the active screen

#### Scenario: Additional screen does not steal activation
- **WHEN** `create_screen` is applied while another screen is active
- **THEN** the new screen is appended to the screen order
- **AND** the active screen is unchanged

#### Scenario: Re-create a screen that ran empty
- **WHEN** `create_screen` names screen `s1`, which a workspace saved by an earlier version holds without any pane, with `newPaneId` `p9`
- **THEN** `s1` holds the single pane `p9` with a new session
- **AND** `s1` keeps its name and its place in the screen order

#### Scenario: Existing screen with panes is not replaced
- **WHEN** `create_screen` names screen `s1`, which has two panes with running sessions
- **THEN** the op is rejected with a "screen already exists" error
- **AND** `s1`, its panes and its sessions remain exactly as before

#### Scenario: Create under the ID of a removed screen
- **WHEN** `create_screen` names screen `s1`, which was removed with its last pane, with the name "Logs" and `newPaneId` `p9`
- **THEN** a new screen `s1` named "Logs" holds the single pane `p9` at the end of the screen order

### Requirement: Screen Closing
On `close_screen` the server SHALL remove the screen, end every session belonging to it, and remove it from the screen order. If the closed screen was active, the first screen remaining in the order SHALL become active, or no screen when none remains.

#### Scenario: Closing the active screen
- **WHEN** the active screen is closed while screens B and C remain in that order
- **THEN** screen B becomes the active screen
- **AND** every session of the closed screen is ended

#### Scenario: Closing an unknown screen
- **WHEN** `close_screen` names a screen that does not exist
- **THEN** the op is rejected and no session is ended

### Requirement: Splitting a Pane
On `split_pane` the server SHALL require that the source pane exists and lies in the screen's root layout; panes in floating entries cannot be split. The server SHALL add a new `terminal` pane with a new session in a new slot next to the source pane's slot, after it by default or before it when `newPaneIndex` is 0. If the source slot's parent split has the requested axis, the new slot SHALL be inserted as a sibling and the parent's sizes SHALL be set to `resultingSizes` or to equal fractions. Otherwise the source slot SHALL be replaced by a new split of the requested axis containing both slots, with sizes `resultingSizes` or `[0.5, 0.5]`. When given, `resultingSizes` MUST contain exactly one finite, non-negative value per child of the resulting split and sum to 1 within 0.01: one more than the existing parent child count when inserting a sibling, otherwise two. Invalid sizes SHALL leave the complete workspace, its revisions and sessions unchanged.

#### Scenario: Split a lone pane
- **WHEN** `split_pane` with axis `horizontal` is applied to the only pane `p1` of a screen
- **THEN** the root becomes a `horizontal` split with children `[slot(p1), slot(new pane)]` and sizes `[0.5, 0.5]`
- **AND** one new session is spawned for the new pane

#### Scenario: Split along the parent's axis
- **WHEN** `split_pane` with axis `horizontal` is applied to a pane whose slot is a child of a `horizontal` split with two children
- **THEN** the parent split gains a third child directly after the source slot
- **AND** the parent's sizes become three equal fractions when no `resultingSizes` is given

#### Scenario: Invalid resulting sizes
- **WHEN** `split_pane` carries `resultingSizes` `[0.5, 0.3]`
- **THEN** the op is rejected and the layout is unchanged

#### Scenario: Explicit sizes when adding a sibling
- **WHEN** a same-axis split adds a third child with `resultingSizes` `[0.2, 0.3, 0.5]`
- **THEN** the split has three children with those sizes, including when the source is nested or the new pane is inserted before it

#### Scenario: Wrong size count for an existing parent
- **WHEN** a same-axis split would add a third child but supplies `[0.5, 0.5]`
- **THEN** the op is rejected without changing state or starting a session

#### Scenario: Wrapping a slot in another axis
- **WHEN** a split wraps a slot in a new split on a different axis
- **THEN** exactly two explicit sizes are accepted and a three-entry array is rejected

### Requirement: Creating a Tab
On `new_tab` the server SHALL require that `paneId` exists in a slot of the screen's root layout or a floating entry. It SHALL append a new terminal pane to that same slot, mark it as the slot's active pane and spawn exactly one session. Existing split nodes, slot IDs, sizes and floating bounds SHALL remain unchanged. Frontend new-tab actions SHALL send `new_tab`; snapshots SHALL restore panes of one slot as tabs in one group, including floating groups.

#### Scenario: New tab shared by two clients
- **WHEN** client A creates a tab beside `p1` while client B has the same screen open
- **THEN** the server's slot contains `[p1, new pane]`
- **AND** client B's resync restores both panes in one tab group without adding a split
- **AND** a client reconnecting later restores the same tab grouping and order

#### Scenario: New tab in an existing split or floating group
- **WHEN** `new_tab` targets a pane in one group of a split screen or in a floating group
- **THEN** only that group's tab stack gains the new pane
- **AND** all other groups and their sizes remain unchanged

### Requirement: Split Session Inheritance
The session of a pane created by `split_pane` or `new_tab` SHALL start in the op's `cwd` if given, else, beside a terminal, in the folder of the shell in it. That is the innermost shell which the program in the foreground was started from or which is in the foreground itself. A program that changes its own folder, or a Codex that reports another one (see `mux-protocol`, Folder Of A Terminal), SHALL NOT change it. The first process of an ordinary terminal counts as a shell whatever its name. In a terminal without a shell, as of a managed job or an agent tab that runs its program directly, the folder it was started in SHALL take its place. The last known folder SHALL hold while the shell cannot be observed. Where neither is known, and beside a viewer pane, the source pane's known working directory SHALL be used, else the source session's. The session SHALL use the op's shell profile if given, else the source session's shell profile, else, for a source pane without a session such as a viewer pane, the default shell profile. The source session's legacy shell value SHALL be inherited only when the op names no shell profile. On a server advertising serverDerivedPaneState, clients SHALL send cwd and shell profile only when explicitly selected; new tabs and splits use the same server inheritance.

#### Scenario: Inherit profile and directory
- **WHEN** a pane whose session uses profile `zsh` in `/work` is split without `cwd` or profile
- **THEN** the new session uses profile `zsh` and starts in `/work`

#### Scenario: Explicit profile overrides inheritance
- **WHEN** a pane whose session has a legacy shell value is split with an explicit shell profile
- **THEN** the new session uses the explicit profile and carries no legacy shell value

#### Scenario: Split of a viewer pane
- **WHEN** a viewer pane of `/home/me/app/PLAN.md` is split without `cwd` or profile
- **THEN** the new terminal's session starts in `/home/me/app` with the default shell profile

#### Scenario: Split beside an agent in a worktree
- **WHEN** an agent that was started from a shell in `/w/app` has moved to `/w/app/.claude/worktrees/fix`, and its pane is split without `cwd`
- **THEN** the new terminal's session starts in `/w/app`

#### Scenario: Split beside a shell that moved
- **WHEN** the shell of a pane has changed to `/w/app/.claude/worktrees/fix`, with or without a program started there, and the pane is split without `cwd`
- **THEN** the new terminal's session starts in `/w/app/.claude/worktrees/fix`

#### Scenario: Split beside a shell in a shell
- **WHEN** a shell in `/w/app` runs another shell that has changed to `/w/lib`, and the pane is split without `cwd`
- **THEN** the new terminal's session starts in `/w/lib`

#### Scenario: Split beside a job without a shell
- **WHEN** the pane of a managed job started in `/w/app`, whose agent has moved to `/w/app/.claude/worktrees/fix`, is split without `cwd`
- **THEN** the new terminal's session starts in `/w/app`

### Requirement: Closing a Pane
On `close_pane` the server SHALL require that the pane exists in the root layout or in a floating entry, SHALL end the pane's session when it has one, and SHALL remove the pane from the model. If the pane's slot holds other panes, only the pane SHALL be removed from the stack. Otherwise the slot SHALL be removed from its parent split, whose sizes become `resultingSizes` or equal fractions, and a split left with a single child SHALL be replaced by that child. Closing the last pane of a floating entry SHALL remove the floating entry. Closing the last pane of the root layout while a floating entry still holds a pane SHALL leave the screen with an empty root slot. Closing the last pane of a screen, counting terminal, viewer and job panes in the root layout and in floating entries, SHALL remove the screen with the same op, as `close_screen` removes it: it leaves the screen order, and the first screen of the remaining order becomes active when it was the active one. This holds for the last screen of the workspace as well, which then has no screens.

#### Scenario: Close one side of a split
- **WHEN** `close_pane` is applied to one pane of a two-slot split
- **THEN** the split is replaced by the remaining slot
- **AND** the closed pane's session is ended

#### Scenario: Close the last pane of a screen
- **WHEN** `close_pane` is applied to the only pane of screen `s1` while screen `s2` exists
- **THEN** the pane's session is ended and `s1` no longer exists or appears in the screen order
- **AND** `s2` is unchanged and is the active screen if `s1` was

#### Scenario: Close the last pane of the last screen
- **WHEN** `close_pane` is applied to the only pane of the workspace's only screen
- **THEN** the workspace has no screens and no active screen

#### Scenario: A floating or viewer pane keeps its screen
- **WHEN** the last pane of a screen's root layout is closed while a floating entry holds a pane, or the last terminal is closed while a viewer pane remains
- **THEN** the screen still exists with its remaining pane

#### Scenario: Close screen after its last pane
- **WHEN** a client of an earlier version sends `close_screen` for a screen the server already removed with its last pane
- **THEN** the op is rejected as for any unknown screen and the workspace is unchanged

#### Scenario: Close an unknown pane
- **WHEN** `close_pane` names a pane the screen does not contain
- **THEN** the op is rejected and no session is ended

#### Scenario: Close a viewer pane
- **WHEN** `close_pane` is applied to a viewer pane
- **THEN** the pane is removed and no session is ended

#### Scenario: Close within a nested floating entry
- **WHEN** the last tab in one slot of a floating split is closed
- **THEN** only that pane's session ends, its empty slot is removed and surviving sibling slots and sessions remain in the floating entry
- **AND** a parent left with one child collapses without removing the remaining floating content

### Requirement: Resizing a Split
On `resize_split` the server SHALL require that the node exists in the screen's root layout and is a split, and that `sizes` has exactly one non-negative entry per child summing to 1 within 0.01; it SHALL then replace the split's sizes.

#### Scenario: Valid resize
- **WHEN** `resize_split` sets a two-child split to `[0.3, 0.7]`
- **THEN** the split's sizes are `[0.3, 0.7]`

#### Scenario: Resize targets a slot
- **WHEN** `resize_split` names a slot node
- **THEN** the op is rejected with a "not a split" error

#### Scenario: Wrong number of sizes
- **WHEN** `resize_split` sends two sizes for a three-child split
- **THEN** the op is rejected and the sizes are unchanged

### Requirement: Moving a Pane
On `move_pane` the server SHALL require an existing pane in the root layout and either a `targetSlotId` naming a slot of the root layout or a `direction` together with a `targetSplitId`, rejecting the op otherwise. The pane SHALL be removed from its source slot; a source slot left empty SHALL be removed from its parent split (sizes become `sourceResultingSizes` or equal fractions, and a single-child split collapses). With `targetSlotId` the pane SHALL be appended to that slot's stack and become its active pane. With `direction` (`left`, `right`, `above`, `below`) the target node named by `targetSplitId`, a node ID or a pane ID standing for that pane's slot, SHALL be wrapped in a new split whose axis follows the direction, with the pane's new slot placed on the given side and sizes `resultingSizes` or `[0.5, 0.5]`. When the target no longer exists once the pane is removed (the pane's own slot it left empty, or a split that collapsed), the server SHALL reject the op. A rejected move SHALL leave the layout unchanged. Moving a pane SHALL NOT affect its session.

#### Scenario: Move into another tab stack
- **WHEN** pane `p2` is moved with `targetSlotId` naming the slot that holds `p1`
- **THEN** that slot holds `[p1, p2]` with `p2` active
- **AND** `p2`'s former slot is removed if it became empty

#### Scenario: Move to the left of a pane
- **WHEN** pane `p3` is moved with `direction` `left` and `targetSplitId` naming pane `p1`
- **THEN** `p1`'s slot is replaced by a `horizontal` split with children `[slot(p3), slot(p1)]`

#### Scenario: Move without a target
- **WHEN** `move_pane` carries neither `targetSlotId` nor `direction`
- **THEN** the op is rejected and the layout is unchanged

#### Scenario: Move to an unknown slot
- **WHEN** `move_pane` names a `targetSlotId` that is no slot of the root layout
- **THEN** the op is rejected and the pane stays where it was

#### Scenario: Direction without a target node
- **WHEN** `move_pane` carries a `direction` but no `targetSplitId`
- **THEN** the op is rejected and the layout is unchanged

#### Scenario: The move removes its own target
- **WHEN** the root is a `horizontal` split `[slot(p1), slot(p2)]` and `p1` is moved with `direction` `left` and `targetSplitId` naming that split
- **THEN** the op is rejected, and the root is still that split with both panes

### Requirement: Floating Panes
On `float_pane` the server SHALL require a pane in the root layout and SHALL reject the op when that pane is the last pane of the root layout. The pane SHALL be removed from the root layout (a parent split's sizes become equal fractions and a single-child split collapses) and placed in a new floating entry with a server-generated ID, its own single slot, and the given bounds or the default bounds `x=0.25, y=0.25, w=0.5, h=0.5`, all relative to the screen viewport. On `move_float` the server SHALL replace a floating entry's bounds. Both operations SHALL reject any non-finite bounds component or non-positive width or height before changing the workspace. Finite offscreen coordinates and positive dimensions larger than the viewport SHALL remain valid. Floating and moving a floating entry SHALL NOT affect the pane's session.

#### Scenario: Float one of two panes
- **WHEN** `float_pane` is applied without bounds to one pane of a two-slot split
- **THEN** the root layout holds only the other pane's slot
- **AND** the screen gains a floating entry holding the floated pane with bounds `0.25, 0.25, 0.5, 0.5`

#### Scenario: Float the last root pane
- **WHEN** `float_pane` is applied to the only pane of the root layout
- **THEN** the op is rejected with "cannot float the last pane in the grid"

#### Scenario: Move an unknown floating entry
- **WHEN** `move_float` names a floating ID that does not exist
- **THEN** the op is rejected

#### Scenario: Invalid float bounds
- **WHEN** `float_pane` or `move_float` supplies any non-finite bounds component or a zero or negative width or height
- **THEN** the operation is rejected and layout, sessions and effects remain unchanged

#### Scenario: Valid offscreen or oversized bounds
- **WHEN** `float_pane` or `move_float` supplies finite negative coordinates or positive dimensions greater than one
- **THEN** the supplied bounds remain authoritative without a forced viewport clamp

### Requirement: Docking Floating Panes
On `dock_pane` the server SHALL require an existing floating entry, SHALL remove it, and SHALL append all of its panes to the root-layout slot that holds the pane named in the op, or to the first slot of the root layout when that pane is not found there. The first docked pane SHALL become the slot's active pane.

#### Scenario: Dock next to a pane
- **WHEN** a floating entry holding `p4` is docked with `paneId` naming `p1`
- **THEN** the floating entry is gone and `p1`'s slot holds `p4` as its active pane

#### Scenario: Dock an unknown floating entry
- **WHEN** `dock_pane` names a floating ID that does not exist
- **THEN** the op is rejected with "floating entry not found"

### Requirement: Active Pane of a Stack
When the active pane of a slot is removed from that slot, the server SHALL make the pane that takes its place in the order of the slot the active pane, or the last one when it was the last, or, when the removed pane is a viewer pane, the viewer pane it was opened from (`openerPaneId`) when that is in the slot, else its origin pane when that is. A native window whose shown tab leaves its group SHALL show these first too, or else the tab of the group that it showed last before, as far as they are in the group and not put aside; only a window that showed no other tab of the group SHALL follow the server's active pane. It SHALL keep the order in which it showed the tabs for a new connection, but not for its next start; for a shown tab that has gone while the connection was lost, the server's active pane SHALL apply. Operations that place a pane into an existing stack (`move_pane` with `targetSlotId`, cross-slot `move_tab`, `dock_pane`) SHALL make the placed pane active as described in their requirements.

#### Scenario: Close the active tab
- **WHEN** a slot holds `[p1, p2, p3]` with `p2` active and `p2` is closed
- **THEN** the slot holds `[p1, p3]` with `p3` active

#### Scenario: Back to the tab before
- **WHEN** a window shows the tab `p3` of the group `[p1, p2, p3, p4]`, the user goes to `p4` and closes it
- **THEN** the window shows `p3`, with the keyboard if `p4` had it

#### Scenario: Close a document
- **WHEN** a slot holds the terminal panes `p1` and `p2` and the active viewer pane `v1`, which was opened from `p2`, and `v1` is closed or moved to another slot
- **THEN** the slot holds `[p1, p2]` with `p2` active

#### Scenario: Close a document that was opened from another
- **WHEN** a slot holds the terminal pane `p1`, the viewer pane `v1` opened from it and the active viewer pane `v2` opened from `v1`, and `v2` is closed, then `v1`
- **THEN** `v1` is active after the first close, and `p1` after the second

### Requirement: Workspace Outlives Clients
Screens, panes and sessions SHALL belong to the server's workspace, not to individual clients. A client disconnecting SHALL NOT remove or change any screen, pane or session, and every connected client SHALL observe the same workspace. Whether the workspace survives a server restart is defined by `server-modes`.

#### Scenario: Client disconnects
- **WHEN** the only connected client disconnects
- **THEN** all screens, panes and sessions remain in the workspace and their sessions keep running

#### Scenario: Second client sees the same screens
- **WHEN** a second client connects while a first client has created screens A and B
- **THEN** the second client is offered screens A and B in the workspace's screen order

### Requirement: Spatial Neighbor Resolution
The server SHALL resolve the neighbor of a pane in a direction (`left`, `right`, `above`/`up`, `below`/`down`) by projecting the screen's root layout onto relative rectangles using split axes and sizes, then choosing, among panes in other slots whose center lies in the 90-degree cone around the direction (the movement along the direction axis is positive and at least as large as the perpendicular offset), the one whose center is nearest to the source pane's center. Panes in the same slot and panes in floating entries SHALL NOT be neighbors. When no pane qualifies, or the source pane is not in the root layout, the result SHALL be "no neighbor".

#### Scenario: Neighbor to the right
- **WHEN** the root is a `horizontal` split of `left` and `right` and the neighbor of `left` in direction `right` is requested
- **THEN** the result is pane `right`

#### Scenario: No neighbor at the edge
- **WHEN** the neighbor of `left` in direction `left` is requested in the same layout
- **THEN** the result is "no neighbor"

#### Scenario: Stacked panes are not neighbors
- **WHEN** a slot holds `[p1, p2]` and is the only slot of the screen
- **THEN** `p1` has no neighbor in any direction

### Requirement: Managed Job Placement
`create_job` SHALL create a new job pane/session in one atomic layout operation, as a new screen, a tab in an existing root-layout slot, or a directional split of a root-layout pane. Tab/split placement SHALL require a valid screen/pane pair. The op SHALL carry explicit launch data, never inherit a source pane's command, privileges or profile, and use provided new screen/pane IDs or generate them when absent.

#### Scenario: Direct tab creation
- **WHEN** a job is placed as a tab beside `p1` in a slot containing `[p1,p2]`
- **THEN** that slot gains exactly one job pane without an intermediate split or a second process

#### Scenario: Directional job splits
- **WHEN** a job requests left, right, above or below an existing root-layout pane
- **THEN** its new slot is placed on the requested side using the corresponding horizontal or vertical axis and valid sizes

#### Scenario: Unsupported floating anchor or duplicate new ID
- **WHEN** placement names a floating pane or a new pane ID already used anywhere in the workspace
- **THEN** creation is rejected atomically without any process or job allocation

### Requirement: Background Job Activation
Creating a job SHALL preserve existing active screen and active tabs. A new screen SHALL become active only if none existed. A tab in a previously empty slot SHALL become that slot's active pane. Placement SHALL not authorize a global focus or clipboard command to clients.

#### Scenario: Background job beside current work
- **WHEN** a job is added to an active tab stack or as a split while another pane holds keyboard focus
- **THEN** the active screen and existing active tab remain unchanged and no focus command is emitted

### Requirement: Job Lifecycle State Changes
Job starts, failures, exits, stop requests, ownership changes and forget operations SHALL update authoritative job/session state through validated operations. Spawn failure SHALL leave an inspectable failed job, not a running-session claim. Closing a job pane or its screen SHALL initiate its managed stop and retain terminal metadata; pending starts SHALL not publish a late live pane after that close.

#### Scenario: Pane closed while spawn is pending
- **WHEN** a user closes a job pane while its process start is pending
- **THEN** the accepted attempt is cancelled or any process it started is stopped, and a late completion never resurrects that pane

#### Scenario: Job pane moved
- **WHEN** a user moves a running job pane to another slot
- **THEN** the job keeps its session, ownership and cursor generation

### Requirement: Moving a Pane to Another Screen
On `move_pane_to_screen` with the source screen as the envelope's `screenId`, a `paneId` and a `targetScreenId`, the server SHALL move the pane and its session record from the source to the target without starting, ending or signalling the session. An existing target SHALL take the pane as the active tab of the first slot of its grid, or as its only pane when the grid is empty.

#### Scenario: Move to an existing screen
- **WHEN** screen `s1` holds panes `p1` and `p2` and `move_pane_to_screen` moves `p2` to screen `s2`
- **THEN** `p2` and its session are in `s2` as the active tab of its first slot and no longer in `s1`
- **AND** no session is started or ended

### Requirement: New Screen from a Pane Move
With `createScreen: true`, `move_pane_to_screen` SHALL create the target as a new screen with that ID, named `screenName` when given, holding only the pane and placed right after the source in the screen order. When screenName is omitted, the server SHALL assign the first unused name Screen N within this workspace.

#### Scenario: Move to a new screen
- **WHEN** `move_pane_to_screen` moves `p2` from `s1` to `s9` with `createScreen` true and `screenName` "Logs"
- **THEN** a screen `s9` named "Logs" holds only `p2` and follows `s1` in the screen order

### Requirement: Rejected Pane Moves
The server SHALL reject `move_pane_to_screen`, leaving the workspace and every revision unchanged, when the source or an existing target is unknown, a created target already exists, the target is the source, the source does not hold the pane, or the pane belongs to a managed job.

#### Scenario: Rejected move
- **WHEN** `move_pane_to_screen` names a pane its source screen does not hold
- **THEN** the op is rejected and the workspace, including both revisions, is unchanged

#### Scenario: Job pane stays
- **WHEN** `move_pane_to_screen` names a managed job's pane
- **THEN** the op is rejected and the pane stays in its screen

### Requirement: Source Screen Emptied by a Move
A screen that `move_pane_to_screen` leaves without panes SHALL be removed with the same op, as `close_screen` removes it, ending no session; when it was the active screen, the target SHALL become active.

#### Scenario: Last pane moved away
- **WHEN** screen `s1` holds only pane `p1` and `p1` moves to `s2`
- **THEN** `s1` no longer exists, `p1`'s session keeps running in `s2`, and no session is ended

### Requirement: Arranging the Panes of a Screen
On `arrange_panes` the server SHALL replace the screen's root layout with the tree in `root`, made of `split` nodes (an `axis`, two or more `children` and one size per child) and `slot` nodes (`paneIds` in tab order and an optional `activePaneId`), and SHALL assign new node IDs to it. Pane IDs the screen does not hold SHALL be left out, together with a slot or split they leave empty or with a single child. The server SHALL then require that the tree holds every pane of the root layout exactly once and no other pane of the screen, that every slot holds a pane, that every split has at least two children and sizes as `resize_split` requires them, and that an `activePaneId` is one of its slot's panes, rejecting the op otherwise. Only a screen whose root layout holds no panes SHALL accept a root slot without panes. The op SHALL create, end or change no pane, session or floating entry, and SHALL produce no effects.

#### Scenario: Tabs and splits rearranged
- **WHEN** the root is a `vertical` split `[slot(p1), horizontal split [slot(p2), slot(p3)]]` and `arrange_panes` sends a `vertical` split `[slot(p1, p3) with p3 active, slot(p2)]` with sizes `[0.7, 0.3]`
- **THEN** the root layout is that tree, with new node IDs
- **AND** the panes and their sessions are unchanged, and no session is spawned or ended

#### Scenario: A pane is missing
- **WHEN** `arrange_panes` leaves out pane `p3` of the root layout
- **THEN** the op is rejected and the layout is unchanged

#### Scenario: A pane twice
- **WHEN** `arrange_panes` lists pane `p1` in two slots
- **THEN** the op is rejected and the layout is unchanged

#### Scenario: A floating pane in the grid
- **WHEN** pane `p4` is floating and `arrange_panes` lists it in a slot
- **THEN** the op is rejected and `p4` stays floating

#### Scenario: A pane the screen does not hold
- **WHEN** `arrange_panes` lists every pane of the root layout and in addition, in a slot of its own, a pane ID the screen does not hold
- **THEN** the op is applied without that pane and without its slot

#### Scenario: Sizes that do not fit
- **WHEN** `arrange_panes` sends a split with three children and two sizes
- **THEN** the op is rejected and the layout is unchanged

### Requirement: Selecting a Tab
On `select_tab` the server SHALL require that `paneId` exists in a slot of the screen's root layout or of a floating entry, rejecting the op otherwise, and SHALL make it that slot's active pane. The op SHALL change no tab order, split, size, node ID, floating entry, pane or session, and SHALL produce no effects.

#### Scenario: Another tab of a stack
- **WHEN** a slot holds `[p1, p2, p3]` with `p3` active and `select_tab` names `p1`
- **THEN** the slot holds `[p1, p2, p3]` with `p1` active, under the same node ID
- **AND** no session is spawned or ended

#### Scenario: A tab of a floating group
- **WHEN** a floating entry holds `[p4, p5]` with `p5` active and `select_tab` names `p4`
- **THEN** the floating entry holds `p4` as its active pane, with the same bounds

#### Scenario: A pane in no slot
- **WHEN** `select_tab` names a pane ID the screen does not hold
- **THEN** the op is rejected and the layout is unchanged

### Requirement: Applying a Template Layout
The `apply_template` operation SHALL register a complete terminal layout atomically before running lifecycle effects. Replacement SHALL retain the screen name and order and increase its revision; creation SHALL use the supplied screen ID and template name. Every supplied pane ID SHALL be unique throughout the workspace.

#### Scenario: Atomic replacement
- **WHEN** a valid replacement or creation is accepted
- **THEN** every new pane is registered and replaced sessions are ended through the normal lifecycle
- **AND** invalid templates or colliding IDs leave all workspace state unchanged

### Requirement: Server Close On Exit
The owning server SHALL apply its close_on_exit setting to ordinary terminal panes without requiring a client: always closes any exit, graceful only a known zero exit, never retains. Managed job panes SHALL retain their outcome. Automatic closure SHALL use the normal pane closing behavior: a screen whose last pane closes this way is removed with it (see Closing a Pane), and connected clients SHALL receive a `mux.nudge` without a `screenId` for the changed set of screens.

#### Scenario: Unattended exit
- **WHEN** an ordinary pane exits successfully while no client is attached and close_on_exit is graceful
- **THEN** its pane and session are removed
- **AND** its screen is removed with it when that pane was the screen's last, and remains with its other panes otherwise

#### Scenario: Retained outcomes
- **WHEN** an ordinary pane fails under graceful, exits under never, or a managed job exits under any policy
- **THEN** the pane and its output remain available

### Requirement: Native Pane Move Admission
A native workspace pane-move gesture SHALL capture its originating connection, layout structure, pane and session. It SHALL submit `move_pane` or capability-supported `move_tab` only while those identities and the root-layout destination and any insertion anchor remain current. Cancellation or rejected admission SHALL submit no operation and SHALL retain the authoritative layout.

#### Scenario: Gesture becomes stale
- **WHEN** the connection, layout structure or captured pane-session route changes before a drop is admitted
- **THEN** the gesture is rejected without sending a move for the replacement state

#### Scenario: Cancelled or unavailable destination
- **WHEN** a gesture is cancelled, dropped outside a visible destination, or its destination disappears
- **THEN** it sends no layout operation and existing sessions remain attached

### Requirement: Native Pane Move Reconciliation
A native workspace SHALL retain a moved terminal's session and terminal state, preserve the relative sizes of surviving source siblings, and await authoritative placement before selecting and focusing a pane moved between groups. Same-group tab reorder SHALL retain selection and local maximization. Later local navigation SHALL cancel deferred focus. A rejected move SHALL NOT create a local replacement layout or replay the move automatically.

#### Scenario: Move confirms placement
- **WHEN** a native cross-group pane move is admitted and its authoritative snapshot confirms the destination
- **THEN** the moved pane becomes selected there with its original session and terminal state
- **AND** surviving source siblings retain their relative proportions

#### Scenario: Earlier snapshot or rejected move
- **WHEN** an earlier snapshot still places the moving pane at its source, or the server rejects the move
- **THEN** the client does not select a fictitious destination or retry the move

#### Scenario: Reorder without changing selection
- **WHEN** a tab is reordered within its existing group
- **THEN** its original session and terminal state, selected tab and local maximization are retained

#### Scenario: Exact placement is superseded
- **WHEN** authoritative state ordered after an admitted exact tab placement shows another position, or verification fails
- **THEN** the pending placement settles without selecting a fictitious destination or replaying the operation
- **AND** an earlier snapshot alone cannot settle the placement

#### Scenario: Navigation while placement is pending
- **WHEN** a user selects another pane or Screen before an admitted cross-group tab placement is confirmed
- **THEN** confirmation does not steal that later focus choice

### Requirement: Exact Tab Placement
`move_tab` SHALL move one root-layout pane from its named source slot into its named target slot, immediately before a destination pane or at the end when the anchor is omitted, using the payload in docs/protocol.ts. It SHALL preserve pane/session records and surviving layout identities. Same-slot reorder SHALL preserve the effective active pane. Cross-slot placement SHALL activate the moved pane and preserve the relative sizes of surviving source siblings.

#### Scenario: First, middle and last positions
- **WHEN** a tab is placed before the first or a middle tab, or with no anchor
- **THEN** it occupies exactly that position without changing the other tabs' relative order or creating process effects

#### Scenario: Implicit active pane survives reorder
- **WHEN** a slot has no explicit active pane and its first pane is moved within that slot
- **THEN** the same pane remains effectively active after the reorder

#### Scenario: Empty source collapses
- **WHEN** cross-slot placement removes the source slot's last pane
- **THEN** the empty source collapses, surviving siblings retain their current relative weights, and the destination activates the moved pane

### Requirement: Exact Tab Placement Validation
`move_tab` SHALL reject a pane outside its named root source slot, a missing root destination, an anchor outside the destination, or a self-anchor. Rejection SHALL leave the entire workspace and its revisions unchanged. Placement SHALL use the current authoritative layout without replacing unrelated concurrent state.

#### Scenario: Invalid source or insertion anchor
- **WHEN** the pane's source changed, the destination or anchor disappeared, the anchor moved to another slot, or the anchor names the moved pane
- **THEN** the operation is rejected atomically

#### Scenario: Unrelated concurrent edit
- **WHEN** unrelated metadata or split proportions changed while the named source, target and anchor remain valid
- **THEN** placement preserves those changes and uses the current source proportions

### Requirement: Native Screen Transfer Admission
The native client SHALL bind a Screen-transfer action to its captured connection, source Screen, terminal pane and session. It SHALL validate that source and the same-service destination before submitting `move_pane_to_screen` once. A menu for a non-selected tab SHALL target that tab. Stale, managed-job, conflicting or unsupported actions SHALL submit no transfer. Opening or dismissing the menu SHALL submit no operation.

#### Scenario: Transfer a non-selected tab
- **WHEN** a transfer is chosen for a non-selected terminal tab whose captured source still exists in the shown Screen
- **THEN** the submitted operation names that tab and its chosen destination, without first selecting a different source

#### Scenario: Stale or conflicting action
- **WHEN** the captured connection, Screen, pane or session changed, the pane is managed by a job, the destination is invalid, or an incompatible operation is pending
- **THEN** the client rejects the action without submitting a transfer or retargeting it to the focused tab

#### Scenario: Transfer a floating tab
- **WHEN** a captured floating terminal tab is moved to an existing or new Screen
- **THEN** the same source identity checks apply and the unchanged pane/session pair moves to the target's tiled root

### Requirement: Native Cross-Screen Session Retention
The native client SHALL reconcile cross-Screen ownership changes without detaching an unchanged pane/session pair or replacing its retained terminal state merely because catalog and Screen observations arrive separately. This SHALL apply to local transfers and transfers initiated by other clients. Invalid or inconsistent observations SHALL NOT replace the last coherent workspace or authorize duplicate routes.

#### Scenario: Separate observations of a move
- **WHEN** a transfer's source, target and catalog changes arrive in any order, including removal of an emptied source or creation of a new target
- **THEN** the unchanged terminal retains its session, output, history and client state across the ownership change without a transient detach or duplicate attachment

#### Scenario: Unverified observations
- **WHEN** the client cannot verify a coherent bounded workspace after a transfer
- **THEN** it retains the last coherent routes, exposes an unverified outcome and continues terminal output without replaying the mutation
- **AND** later read-only refresh can recover the authoritative workspace

### Requirement: Native Screen Transfer Navigation
A locally initiated transfer SHALL follow and select the moved tab only after authoritative verification and only if later local navigation has not superseded that intent. Unrelated selections and valid maximized groups SHALL remain local choices. The client SHALL restore the target's full layout when needed to reveal a followed tab. An external transfer SHALL NOT create a local follow intent.

#### Scenario: Confirmed transfer reveals its target
- **WHEN** a locally initiated transfer is verified and no later local navigation superseded it
- **THEN** the target Screen and transferred tab are shown, restoring the target's full layout only if its maximized group would hide the tab

#### Scenario: Later navigation wins
- **WHEN** local navigation occurs before transfer verification, or another client initiated the move
- **THEN** the observation does not steal focus from the later valid local choice
- **AND** removal of the shown source uses normal Screen fallback when needed

### Requirement: Native Close During Transfer Reconciliation
While Screen ownership is unsettled, the native client SHALL reject pane and Screen close requests whose scope cannot be verified. Whole-window close SHALL remain available through the existing assessed confirmation and shutdown path, including unresolved reconciliation in its impact. Transfer admission SHALL reject an already pending close.

#### Scenario: Close while transfer is unsettled
- **WHEN** a transfer or cross-Screen observation is still being reconciled
- **THEN** pane and Screen close submit no destructive operation
- **AND** a confirmed whole-window close still joins shutdown of the owned service

### Requirement: Native Floating Layout Projection
The native client SHALL display canonical floating groups alongside the tiled layout and retain their pane/session identity through float, dock and geometry changes. Selection, new tabs, close, search and Screen transfer SHALL use their existing semantics on floating tabs. Operations defined only for the tiled root SHALL remain unavailable on floating surfaces. External floating changes SHALL use the same projection.

#### Scenario: Observe and manipulate floating terminals
- **WHEN** a terminal is floated locally or by another client, receives another tab, moves, resizes or docks
- **THEN** its authoritative group is displayed and its session, retained terminal content and supported tab actions continue without detach or replay

#### Scenario: Dock a floating group
- **WHEN** the native Dock action is confirmed for a floating group
- **THEN** all of its panes move to the first tiled slot in sight without restarting their sessions, including when the tiled root is empty

### Requirement: Native Floating Focus and Visibility
The native client's focus, tab cycling and visible-size reporting SHALL include floating groups. Maximizing any canonical slot SHALL show only that slot without changing the server layout; restoring SHALL reveal the other groups. Hidden groups SHALL retain terminal output without claiming a visible PTY size. Local stacking changes SHALL NOT mutate the workspace.

#### Scenario: Floating tabs and maximization
- **WHEN** a floating tab is selected or cycled, its slot is maximized, and the view is later restored or its Screen is revisited
- **THEN** focus and selection stay consistent with the displayed canonical slots and each displayed terminal reports its measured size
- **AND** hidden terminals continue processing output without visible-size claims

### Requirement: Native Floating Gesture Admission
The native client SHALL bind float, dock and bounds gestures to their captured owner and layout identities. Move/resize release SHALL submit at most one changed operation. Stale or cancelled gestures SHALL submit none. Metadata-only updates SHALL preserve a valid gesture; incompatible layout, viewport or zoom changes SHALL cancel it. Outcomes SHALL be verified against authoritative state without replaying a mutation.

#### Scenario: Valid gesture and metadata update
- **WHEN** a floating group is moved or resized while only its process metadata changes
- **THEN** release submits one changed bounds operation and the authoritative result retains the same terminal sessions

#### Scenario: Cancelled or stale gesture
- **WHEN** Escape, window deactivation, owner/Screen/viewport/zoom change or an incompatible authoritative layout update invalidates a floating gesture
- **THEN** the gesture submits no operation and does not overwrite the later state

#### Scenario: Uncertain floating result
- **WHEN** a floating action is rejected or cannot be verified after submission
- **THEN** the client reports its identified outcome, keeps the authoritative projection and does not automatically submit the mutation again

### Requirement: Native Floating Pointer Isolation
Native floating surfaces SHALL route pointer and wheel input to the topmost hit surface without also delivering it to terminals behind that surface. Header and resize gestures SHALL NOT become terminal input. Reachability adjustments for offscreen or oversized stored bounds SHALL remain local presentation changes until an explicit layout gesture is submitted.

#### Scenario: Overlapping groups and reachable bounds
- **WHEN** floating groups overlap tiled or floating terminals, including after viewport resizing with offscreen or oversized stored bounds
- **THEN** only the topmost hit terminal receives application pointer input, controls remain reachable, and viewport adjustment alone sends no bounds operation

### Requirement: First Screen of an Empty Workspace
A `create_screen` op with `onlyIfEmpty: true` SHALL be applied only to a workspace without screens, as any other `create_screen`. Applied to a workspace that holds at least one screen, it SHALL be rejected with a "workspace already has screens" error, leaving the workspace unchanged and starting no session. Ops are applied one after another, so of several such ops exactly one creates a screen.

#### Scenario: Empty workspace
- **WHEN** `create_screen` with `onlyIfEmpty: true`, `screenId` `s1` and no name is applied to a workspace without screens
- **THEN** the workspace holds screen `s1` named "Screen 1" with one pane and one session, and it is the active screen

#### Scenario: Two first screens
- **WHEN** two `create_screen` ops with `onlyIfEmpty: true` for `s1` and `s2` are applied to an empty workspace one after the other
- **THEN** the workspace holds only `s1`
- **AND** the op for `s2` is rejected and starts no session

#### Scenario: Without the flag
- **WHEN** `create_screen` without `onlyIfEmpty` is applied to a workspace that holds a screen
- **THEN** a second screen is created as before

### Requirement: Native Tab Group Move
In a native workspace window, dragging the empty area of a tiled tab group's tab bar SHALL drag the whole group; a single click there SHALL do nothing (for a double click see Native Local Group Maximization in `client-connections`). A maximized group SHALL NOT be dragged. The group SHALL have a single tab's drop targets: beside another group or the whole layout, or into another group before a tab or last. The window SHALL send the result as one `arrange_panes` of the root layout it shows, with the groups put aside in their places, keeping each group's tab order and shown tab, and nothing for a drop on the group itself or one that changes nothing.

#### Scenario: Group dropped into another group
- **WHEN** the group `[p1, p2]` showing `p2` is dropped into the group `[p3]`
- **THEN** the window sends one `arrange_panes` whose grid holds `[p3, p1, p2]` in one slot with `p2` active, and shows `p2` there
- **AND** no pane or session is created or ended

#### Scenario: Group dropped beside another group
- **WHEN** a group is dropped on the right edge zone of another group
- **THEN** the arrangement puts it right of that group in a split of the two, and the other groups keep their places, tabs and shown tabs

#### Scenario: Drop on itself
- **WHEN** a group is dropped on its own body or tab bar
- **THEN** nothing is sent

### Requirement: Native Tab Group Move Admission
A native group drag SHALL capture its connection, Screen, root layout and the identities of the group's tabs, and the window SHALL send its `arrange_panes` only while all of them are current. Floating groups SHALL NOT be dragged as groups, and the tab lock of the settings SHALL lock group drags too. On `mux.op_failed` for that `arrange_panes` the window SHALL show the service's layout again and SHALL NOT repeat the move.

#### Scenario: Layout changed during the drag
- **WHEN** the root layout or a tab of the dragged group changes before the drop
- **THEN** the drop sends nothing

#### Scenario: Rejected group move
- **WHEN** the server answers the group's `arrange_panes` with `mux.op_failed`
- **THEN** the window shows the service's layout and the rejection as its status, and sends nothing more for the move

### Requirement: Moving a Tab Group to Another Screen
On `move_tab_group_to_screen` with the source screen as the envelope's `screenId`, a `slotId` naming a slot of its root layout or of a floating entry, and a `targetScreenId`, the server SHALL move every pane of that slot and its session record to the target in one operation, without starting, ending or signalling a session. The panes SHALL join the first slot of the target's grid in their tab order, or be its only panes when the grid is empty, and `activePaneId`, else the slot's active pane, else its first, SHALL be that slot's active tab. With `createScreen: true` the target SHALL be created as for `move_pane_to_screen`, named `screenName` or by the server, right after the source. A source left without panes SHALL be removed with the op, ending no session, and when it was active the target SHALL become active.

#### Scenario: Group to an existing screen
- **WHEN** screen `s1` holds `p1` beside the group `[p3, p4]` and `move_tab_group_to_screen` moves that group to `s2`, whose first slot holds `p2`, with `activePaneId` `p3`
- **THEN** `s2`'s first slot holds `[p2, p3, p4]` with `p3` active, `s1` holds only `p1`, and both screens' revisions rose by one
- **AND** no session is started or ended

#### Scenario: Group to a new screen
- **WHEN** the group `[p3, p4]` of `s1` moves to `s9` with `createScreen` true and `screenName` "Logs"
- **THEN** a screen `s9` named "Logs" holds `[p3, p4]` with their sessions and follows `s1` in the screen order

#### Scenario: Last group moved away
- **WHEN** the active screen `s1` holds only the group `[p1, p3]` and it moves to `s2`
- **THEN** `s1` no longer exists, `s2` is active, and both sessions keep running in `s2`

#### Scenario: Floating group
- **WHEN** a floating entry's group `[p3, p5]` moves to `s2`
- **THEN** the entry is gone from the source and `p3` and `p5` are in `s2`'s grid, not floating

### Requirement: Rejected Tab Group Moves
The server SHALL reject `move_tab_group_to_screen`, leaving the workspace and every revision unchanged, when the source or an existing target is unknown, a created target already exists, the target is the source, `slotId` names no node or a split or an empty slot, `activePaneId` is not one of the slot's panes, or any of the slot's panes belongs to a managed job.

#### Scenario: Group with a job's pane
- **WHEN** the group `[p3, p4]` holds the managed job pane `p4` and is moved to `s2`
- **THEN** the op is rejected and both panes stay in their screen

#### Scenario: Unknown group
- **WHEN** `move_tab_group_to_screen` names a slot its source screen does not hold
- **THEN** the op is rejected and the workspace, including both revisions, is unchanged

### Requirement: Native Tab Group Transfer
The native tab menu SHALL offer moving the whole tab group of the tab it was opened on to another Screen of the same server, or to a new Screen, when that group holds more than one tab, tiled or floating. The window SHALL capture the group's slot, its tabs with their sessions in order and the tab it shows in the group, SHALL send one `move_tab_group_to_screen` naming that tab as `activePaneId` only while the slot still holds exactly those tabs with those sessions and none of them belongs to a managed job, and SHALL verify and follow the move as a single tab's transfer: every moved pane on the target with its session before it shows the target with that tab.

#### Scenario: Group moved from a tab's menu
- **WHEN** the menu of tab `p1` in the group `[p0, p1, p2]` showing `p0` moves the group to Screen `other`
- **THEN** the window sends one `move_tab_group_to_screen` with the group's slot, `activePaneId` `p0` and `targetScreenId` `other`
- **AND** once the move is verified it shows `other` with `p0`

#### Scenario: Group changed after the menu opened
- **WHEN** a tab joined or left the group, or a session changed, before the move is chosen
- **THEN** the window sends nothing and says that the group changed

#### Scenario: Single tab
- **WHEN** the tab's group holds only that tab
- **THEN** the menu offers moving the tab, not the group

### Requirement: Native Local Screen Placement
A native local Screen placement SHALL capture its connection, Screen and optional same-source anchor, submit `move_screen` at most once while those identities remain current, and use authoritative catalog order. It SHALL retain selected Screen identity, terminal state and sessions. Cancellation or rejected admission SHALL send no placement. Failed or uncertain submission SHALL NOT be replayed.

#### Scenario: Native order follows the service
- **WHEN** a valid native local placement is admitted
- **THEN** its new order is shown from the authoritative catalog ordered after that operation, and selection and existing terminal bindings stay unchanged
- **AND** an earlier in-flight catalog cannot be mistaken for that operation's result

#### Scenario: Stale or cancelled native placement
- **WHEN** the local connection changed, a captured Screen or anchor disappeared, the destination belongs to another source, or the gesture was cancelled before admission
- **THEN** the client submits no placement and does not retarget the intent to the current selection or a replacement source

#### Scenario: Failed or uncertain native placement
- **WHEN** the service rejects a placement or its result cannot be observed after connection loss
- **THEN** the native client retains or refreshes authoritative order without recreating Screens, claiming an unobserved success, or replaying the placement

### Requirement: Screen Rename, Activation and Placement
The server SHALL apply `rename_screen` and `set_active_screen` only to existing screens and SHALL reject them otherwise.

On `move_screen`, the server SHALL place the named existing ordered Screen immediately before an existing ordered anchor, or at the current end when no anchor is given, using the payload in `docs/protocol.ts`. It SHALL apply the intent to current state, retaining every other order entry and all Screens omitted from the order as omitted. Repeated entries for the moved Screen SHALL become one entry; other duplicates SHALL remain unchanged. Missing or unordered moved/anchor Screens SHALL reject the operation atomically. A valid self-anchor SHALL be a no-op. No accepted placement SHALL change active Screen identity, Screen revisions, layouts, panes or sessions, or produce process effects.

#### Scenario: Activate an unknown screen
- **WHEN** `set_active_screen` names a screen that does not exist
- **THEN** the op is rejected and the active screen is unchanged

#### Scenario: Relative placement preserves a concurrent Screen
- **WHEN** a client observed `[A, B, C]`, another client appended D, and the first client then moves C before A
- **THEN** the order becomes `[C, A, B, D]`, and the active Screen and all Screen content and sessions remain unchanged

#### Scenario: Relative end uses current state
- **WHEN** another client appended D before `move_screen` moves A to the end of `[A, B, C, D]`
- **THEN** the order becomes `[B, C, D, A]` without replacing the other client's addition

#### Scenario: Missing or unlisted placement identity
- **WHEN** the moved Screen or its anchor was deleted or omitted from the current order before `move_screen` applies
- **THEN** the operation is rejected with no workspace change, even if an omitted Screen still exists

#### Scenario: Partial and duplicate order remains bounded to the moved Screen
- **WHEN** X exists but is unlisted, the order is `[B, B, A, A, C]`, and A is moved before B
- **THEN** the order becomes `[A, B, B, C]`, X remains unlisted, and all Screen records remain unchanged

#### Scenario: Placement does not navigate
- **WHEN** an already correctly placed Screen is moved to the same position or names itself as the anchor
- **THEN** the effective order and active Screen stay unchanged and no session effect occurs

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
