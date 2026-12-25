## MODIFIED Requirements

### Requirement: Active Pane of a Stack
When the active pane of a slot is removed from that slot, the server SHALL make the first remaining pane of the slot its active pane, or, when the removed pane is a viewer pane whose origin pane is in the slot, that origin pane. Operations that place a pane into an existing stack (`move_pane` with `targetSlotId`, cross-slot `move_tab`, `dock_pane`) SHALL make the placed pane active as described in their requirements.

#### Scenario: Close the active tab
- **WHEN** a slot holds `[p1, p2, p3]` with `p2` active and `p2` is closed
- **THEN** the slot holds `[p1, p3]` with `p1` active

#### Scenario: Close a document
- **WHEN** a slot holds the terminal panes `p1` and `p2` and the active viewer pane `v1`, which was opened from `p2`, and `v1` is closed or moved to another slot
- **THEN** the slot holds `[p1, p2]` with `p2` active
