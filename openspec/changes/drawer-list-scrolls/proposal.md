# Proposal

## Why

The wheel over the Drawer selects the neighboring Screen. With more Screens than fit, the rest of the list can only be reached by selecting one Screen after the other. Shift and the wheel scroll the list, but nothing says so, and nothing says that there are Screens beyond its ends.

## What Changes

- While the list goes on beyond the Drawer, the wheel scrolls it and selects nothing. While all Screens are in sight, the wheel selects the neighboring one as before.
- Shift and the wheel select the neighboring Screen, whether the list goes on or not. They no longer scroll it.
- Toward an end where the list goes on its rows fade out. A hint there says how many more Screens there are and carries the sign of the most urgent thing among them. A click on it scrolls by what is in sight.
- A Screen that is selected comes into sight, also a new one, and clear of the hints. So do one that gets a new name and the row with the keyboard focus. The list stays where it was scrolled to when other Screens open, close or move.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `client-connections`: what the wheel over the Drawer does, and what the Drawer says about Screens beyond its ends.

## Impact

`crates/splitty-gpui/src/workspace/drawer.rs` and its new module `drawer/overflow.rs`.

## Architecture impact

`docs/architecture.md`: the paragraphs about the wheel over the Drawer. No model change.

## Decisions

- The wheel has two meanings, and the hints at the ends tell them apart. A list that goes on is expected to scroll under the wheel, and a short one has nothing to scroll. Selecting only when the wheel rests would still leave the selected Screen behind for a look at the list.
- A swipe keeps what it began with. Its momentum neither selects a Screen after it scrolled the list nor scrolls the list after it selected one.
- A card under the pointer does not move when a click selects it, so that a double click meets the same card.
