# Tasks

- [x] 1.1 The wheel scrolls a list that goes on beyond the Drawer and selects with Shift or while all Screens are in sight. A swipe does one of the two (`drawer/overflow.rs`, `drawer.rs`, unit and view tests).
- [x] 1.2 Hints at the ends count the Screens beyond them, carry the most urgent sign and lead there. Rows fade out toward an end (unit and view tests).
- [x] 1.3 A selected or new Screen, one that is renamed and the row with the keyboard focus come into sight. A change of the catalog alone and a click leave the list where it is, and a dragged Screen stays at the pointer while the wheel scrolls (view tests).
- [x] 1.4 Guide, architecture, acceptance script and the settled points of `open-decisions.md`.
- [x] 1.5 Tried in the app on a virtual display with 14 Screens on three machines: wheel, Shift and the wheel, hints, keyboard, menu, rename, drag, open Settings, zoom, a low window, unpinned Drawer; in Splitty Glass dark and light and in Windows Classic.
- [x] 1.6 Independent review of the integrated change by a non-builder from a different model family, against `b608f3bd`.
  - Probe: the socket lookup of the acceptance script against the control socket of the regular desktop. Expected: found. Observed: not found.
  - Fixed, each with a view test: a hint closed an unpinned Drawer under the pointer; a drag kept its old place while the wheel scrolled; a rename by key could leave its editor out of sight; the pointer over a card stood in for a click on it; horizontal touchpad input scrolled; a movement still under way carried the row with the keyboard focus out of sight.
  - Backlog: a swipe over tabs that goes on over the Drawer on X11, and the socket lookup, which eleven acceptance scripts share.
  - The first recheck found that Enter on a row counted as a click with the pointer. Fixed for all callers with a view test. The second recheck passed.
- [x] 1.7 Final checks (`scripts/check.py`).
