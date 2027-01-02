# Proposal

## Why

Links often name a place in a file: agents write `src/main.rs:120`, documents link to `plan.md#the-goal`. The file opens, but at its beginning, and the reader has to look for what was meant.

## What Changes

- A file that a link opens is shown at the line or the heading that the link names, in a document as well as in an agent's chat. This also holds for a file that is open already.
- In a source view the named lines are chosen, so that they stand out.
- A link in a chat can name a heading, as in `plan.md#the-goal`. Until now this was taken for the name of a file.
- The voice assistant opens a file at the lines that its name has.
- In a text that is being edited, the cursor goes to the place.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `viewer-panes`: what a window shows of a file that was opened at a place.
- `access-control`: links of a rendered document to a place in a file.
- `agent-session-view`: links of a message to a place in a file.

## Impact

`splitty-client-core` (`external_links`), `splitty-gpui` (viewer panes, the chat), `docs/files-and-editors.md`, `docs/architecture.md`. The protocol stays as it is: the place is known to the window of the click only.

Out of scope: places in a rendered HTML document. The view records no positions for HTML and refuses to scroll to one. A trusted document that runs follows its own anchors.

**Architecture impact**: none in the model; one paragraph in `docs/architecture.md`.

## Decisions

- **OAP-1** (provisional, tbd) A line of a Markdown file is shown in the rendered document, at what that line has become. Alternative: change to the source, where the line has a number.
- **OAP-2** (provisional, tbd) Lines named by a link are chosen in the source view like lines chosen for a comment. Alternative: a mark of its own that fades.
- The window has one place at a time and gives it up after 30 seconds or with the next link. A pane that moves later than that would take the text away from somebody who reads it.
- A name in code font stands for the characters that the reader sees, so only lines are taken off its end. `plan.md#the-goal` in code font stays the name of a file.
