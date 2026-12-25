# HTML files run by default

## Why

An HTML file in a viewer pane is first shown without its scripts and styles. A report with charts, a mockup or a page that an agent has built then looks broken until the user clicks **Run scripts**, in each pane and after each start. Since `viewer-sandboxed-html` such a document runs in the system's web engine and reaches nothing but itself, so the click protects little and stands in front of what the file is for.

## What Changes

- On Windows and macOS an HTML file runs as soon as its pane is in sight, also a file of a host. The rendered view stays in place until the engine has something to show.
- **Comments** shows the rendered view, where passages can be marked. **Show page** leads back to the page, which has kept its state. A comment there names the lines of the source now. A file whose review a process waits for, or that has open annotations, starts in the rendered view.
- A setting, `viewer.runHtml`, on by default, brings back the rendered view first and the click.
- Only what is in sight starts. At most eight documents run in a window by themselves; the one that has been out of sight for longest makes room.
- A new version of a running file is shown once its writing has come to an end.
- **Security, weakened on purpose:** the user's click was one layer in front of the engine. From now on any program that can write an HTML file and call `splitty open`, on this computer or on a connected host, runs scripts in the isolated engine without the user doing anything. What the document can reach does not change: nothing but itself. A gap in the engine's isolation or in the engine itself no longer needs a click.

Out of scope: Linux, which has no engine and keeps the rendered view; comments on the running page; links in documents; what a running document may do; the pages of hosts, which ask before they are loaded.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `viewer-panes`: "Running A Document" starts by itself, with a limit, a way to the rendered view and back, and whole versions only; "Keeping A Shown Document Current" reads sooner while a version is settling; "Showing A Document" refers to it.
- `access-control`: "Rendered Documents Are Inert" and "Running Documents Are Isolated" no longer ask for the user's click.
- `settings`: the setting, and from when on a change counts.
- `viewer-annotations`: a passage that is selected in the rendered view of an HTML file gets its place in the source, where that is certain. Until now a comment there was always a general one.

## Impact

- `splitty-core` (settings), `splitty-client-core` (settings fields, passages of an HTML source), `splitty-gpui` (viewer panes, Settings). No change of the wire protocol: an older service does not keep the setting, so documents run there.
- Documentation, the agent guide, `SECURITY.md`, VSH-1 of the open decisions.
- Roadmap: extends milestone 118 of [the roadmap](../../../roadmap/README.md).
