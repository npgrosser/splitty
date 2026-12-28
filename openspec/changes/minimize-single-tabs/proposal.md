## Why

Only a whole tab group can be minimized. A single tab that is not needed for a while, but has to run on, stays in its bar, or has to be moved into a group of its own first, which changes the layout for good.

## What Changes

- A tab can be minimized without its group: it leaves the tab bar and waits on the shelf beside the minimized groups. Going to it brings it back to its place in its group.
- A tab or a whole group is minimized by dropping it on the shelf. While one is dragged there is a shelf also when nothing is minimized yet. The menu of a tab minimizes it too, also in a floating group, whose tabs cannot be dragged.
- "Close Other Tabs" and "Close Tabs to the Right" leave a minimized tab of the group alone.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `workspace-model`: minimized groups, now also single tabs.

## Impact

`splitty-client-core` (what the window has put aside, the command), `splitty-gpui` (shelf, drop targets, tab menu, Drawer rows). No change of the protocol, of stored data or of the server; both work with hosts of any version.

## Architecture impact

None: modules inside existing components.

## Decisions

- MST-1 (provisional, tbd): a minimized tab stays in its group in the server's layout, and only the window leaves it out. The alternative, to move it into a group of its own and minimize that, would need no new state, but the tab would come back beside its old group, and every other window would see the move.
- MST-2 (provisional, tbd): the last tab in sight of a group takes the group along, so tabs opened there meanwhile wait with it. Tabs of the group that were minimized alone keep their own place on the shelf.
- MST-3 (provisional, tbd): the shelf for a drag lies over the lower edge of the layout while nothing is minimized. The alternative, to make room for it, would resize every terminal at the beginning and the end of each drag.
