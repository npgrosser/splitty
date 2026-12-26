# Proposal: open several pictures as one gallery

> Draft. Specs, decisions and tasks follow when it is next. The big view that this builds on can already lead
> from one picture to the next in a chat.

## Why

An agent or a script often has several pictures to show: screenshots of a trial, variants of a design, plots.
`splitty open` takes one file, so they become as many commands and tabs, and comparing two of them means
changing tabs.

## What Changes

- `splitty open a.png b.png shots/*.png` opens one viewer pane with all of them. It shows one at a time, with its
  place ("2 / 5") and buttons for the one before and after. The Left and Right keys do the same while the pane has
  the keyboard, and the last picture leads to the first.
- The big view over the window, which a click on the picture opens, leads through the same pictures.
- A folder is not opened as a gallery. The shell names its files.
- Several files that are not all pictures are refused, with a message that names the first other one.
- Comments (`splitty review`) name the picture that they belong to.

## Decisions to confirm

- The viewer pane keeps one `file` source that names the first picture, and an optional list with the others. A
  window of an earlier version shows the first one, and a server of an earlier version is reported as needing an
  update. The alternative is one tab per picture with the arrows across the group: no change of the protocol, but
  twenty pictures are twenty tabs.
- A limit for the list, so that the record of a screen stays small. Proposed: 100 pictures.
- Files are read as they come on display, the next one ahead, and not all at once, since a host can be far away.
- The same command with the same list shows the pane that is there, as for one file.

## Out of scope

- Thumbnails of all pictures in one view, a comparison side by side, and a slide show.
- Movies.

## Architecture impact

None expected: the record of the viewer pane, `open_viewer`, the CLI and the pane's view change in place.
