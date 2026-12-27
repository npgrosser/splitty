## Why

The chat hides two things that a user of the CLI has at hand: the task list that Claude Code keeps, and who sent a message of another agent. And a picture that Splitty shows cannot leave the app, so a plot on an SSH host needs `scp`.

## What Changes

- The chat says how many tasks of Claude Code's list are done and shows the list on request.
- A message of a subagent names the subagent and leads to its history. A message of another session names that session.
- An open picture, and a picture in the chat or in a viewer pane, can be saved on the user's computer or copied.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `agent-session-view`: the task list, the sender of a message, saving and copying pictures of the history.
- `viewer-panes`: saving and copying pictures.

## Impact

`splitty-agent` (an optional field in the frame, a reader of the task files), `splitty-gpui`, the vendored `libagentctl` (unwrapping messages of peers). Hosts and desktops of other versions leave the field out or ignore it.

## Architecture impact

None: modules inside existing components.

## Decisions

- The task list comes from the files Claude Code writes under `tasks/<session>` in its configuration directory, not from the terminal's text, which shows only a part and cuts the names. The files are not a documented interface: what cannot be read is left out, and without them no list appears.
- A list whose tasks are all done disappears, as it does in the CLI.
- A picture is saved as the desktop has it. The limit for pictures from another machine stays, so a very large one arrives compressed.
- On Linux pictures are not offered for copying, because the UI framework puts only text on the clipboard there.
