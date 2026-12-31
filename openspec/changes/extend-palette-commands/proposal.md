# Proposal

## Why

Some of what the window can do has no command: its size, the size of a group without a mode, a review of changes, and saving a Screen as a template are reached with the mouse, in one menu or only over a detour. A picture of the window needs another program, which sees everything else on the screen as well.

## What Changes

- *Maximize Window*, *Minimize Window* and *Restore Window*.
- *Make Group Wider*, *Narrower*, *Taller* and *Shorter*, and *Make Groups Equal*.
- *Review Changes*, which was only in the menu of a terminal, and *Save Screen as Template…*, which was only in the library.
- *Copy Screenshot* and *Save Screenshot*, of the window and of the focused pane.
- The palette leaves out a command that the system or the device cannot carry out.

None of them has a key by default. Users can bind one to each.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `key-bindings`: commands that cannot be carried out here, sizes of groups by command.
- `desktop-windows`: what a screenshot holds and where it goes.

## Impact

`splitty-client-core` (the registry of commands, steps for the sizes of groups) and `splitty-gpui` (commands, palette, `workspace/arrange.rs`, `workspace/screenshot.rs`). The vendored `gpui_platform_linux`, `gpui_platform_windows`, `gpui_renderer_wgpu` and `gpui_renderer_d3d11` hand out a frame. No change of the protocol, of stored data or of the server.

## Architecture impact

`docs/architecture.md` gets a section on screenshots. The model stays as it is: modules inside existing components.

## Decisions

- EPC-1 (provisional, tbd): A screenshot comes from the renderer of the window and not from the system. Nothing of other programs can be in it, and there is no permission to ask for. Missing are macOS, whose renderer has no way to read a frame back, and pages that the engine of the system draws over the window.
- EPC-2 (provisional, tbd): On Linux a screenshot can be saved but not copied, since the toolkit puts only text into the clipboard there.
- EPC-3 (provisional, tbd): A command changes the size of a group by a tenth of its split, twice as much as an arrow key in Arrange Mode, because it is seldom given several times in a row.
- EPC-4: The worker that owns the layout works out the step. The window knows the sizes only as they were when the worker last told it, so a second command that builds on those would undo the first.
