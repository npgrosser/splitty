# Proposal

## Why

Next to a coding agent, the files a developer edits by hand are often small: an agent instruction file, a configuration, a prompt, a plan before the agent starts. A viewer pane already shows them on any host; editing them means switching to an external editor, which on a remote host needs a remote setup of its own.

## What Changes

- **An edit mode** in a file pane: *Edit* turns the source into a text field with line numbers, colors, search and undo. A file that a folder previews opens in a tab of its own for that. The pane, its tab and the drawer mark unsaved changes.
- **Saving on the user's command**, over the window's connection and only into the file that the pane shows. It is refused when the file has changed since it was loaded, since an agent may be editing it as well. The user then keeps their text and chooses: take the file as it is now, or save theirs over it.
- **New files** in a folder that a pane shows: a name, and the empty file opens for editing. Nothing that exists is replaced by that.
- **Nothing is lost silently.** Closing the pane, its Screen or the application asks while there are unsaved changes. Where a pane goes without a question, closed by a command or handed to another window, the text is back once its file is shown again. The pane does not follow the file while it is edited, but says when that has changed.
- Deliberately without language servers, extensions, project-wide search, renaming or deleting; beyond that, the editor hand-over applies.

## Capabilities

### Modified Capabilities
- `viewer-panes`: the edit mode, saving with a version check, new files, unsaved changes.
- `access-control`: writing a file on behalf of a window. No operation replaces a file of the user today, so this has rules of its own.

## Impact

- Server: `viewer.write` beside `viewer.read`, announced with `viewer-write-v1`.
- Client library: the request with its answer, and the gate for the capability. Native app: the edit mode, the unsaved state, both prompts.
- Hosts: works on each host whose service announces it. Older ones show no *Edit*.
- Architecture impact: no new module of the map besides the write path in the viewer module of the client session.

## Carried-over design notes

- 2026-11-15, `remove-browser-access`: The web client and CodeMirror editor are gone. Editing, unsaved state and conflict prompts belong to the native viewer; server-side version checks, file permissions and connection-scoped writes remain design requirements.
