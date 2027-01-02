# Design

## Context

- `upload` stores a dropped file in chunks of 1 MiB, each acknowledged, up to 512 MiB, in an existing folder where `upload-control-v1` is announced. It makes the name safe for a shell, so `.env` becomes `env` and a space an underscore, and never replaces a file.
- `viewer.read` with `rangeBytes` reads parts of one file of a folder pane at a pinned version (`viewer-ranges-v1`). An answer goes to a channel that the asking task owns and does not pass through the window's thread.
- GPUI accepts files dropped from the system on all platforms. It hands a drag over to the system with paths of files that exist, on macOS and Wayland only.

## Goals / Non-Goals

What is dragged or chosen arrives complete or not at all, under its own name, and nothing that was there is lost without a decision. Small files over a slow connection are bearable. No transfer outlives its pane.

## Decisions

### Download

- `viewer.read` with `browse: { directory }` and `tree: true` answers one JSON document: `{ entries: { path, kind: "folder" | "file", size }[], leftOut: number, incomplete: boolean }`, at most 20,000 entries and 4 MiB, folders before what they hold. Links and special files are counted in `leftOut` and not followed. The capability is `viewer-trees-v1`.
- The client reads the files with ranges, up to three at a time, each at the version of its first part. A file that changes meanwhile is read once more from its beginning and fails the download after that.
- A folder is built under a hidden temporary name beside its destination and gets its name once it is complete. A single file does the same. Names come from a host: each component loses what the local system refuses, reserved names of Windows get a suffix, and two names that become one are told apart by a number. Nothing below the new folder existed before, so no link can lead out of it.
- The destination is the download folder of this computer, with a free name. The notice offers *Show in folder*. **Save a copy…** keeps asking for a place.
- A tree that is `incomplete` is not downloaded. One that left something out is, and the notice says how many.

### Upload

- The first chunk of `upload` takes `exact: true`: the name is one component as it is or refused, and the file gets the permissions that new files of the user have. `conflict` says what to do where something has the name: absent, the upload fails with the code `exists`; `"rename"` takes the first free name of the form `name (2).ext`; `"replace"` takes the place of a regular file in one step and keeps its permissions. Anything else with this name stays and answers `exists`. The capability is `upload-exact-v1`.
- Folders are created with `viewer.files` before what they hold. Links and special files of this computer are left out.
- The client walks the dropped items before it sends anything. Above 500 files or 500 MiB it asks first.
- At the first conflict the upload waits for the user's decision, which then holds for the rest of it. For a folder, replacing means going on inside it.
- The name and the destination are in view while the files are over the target, so the drop itself is the user's decision, on a host too.

### Drag out of the window

| Files of | Windows | macOS | Linux |
| --- | --- | --- | --- |
| this computer | their path, in WSL as `\\wsl.localhost\…` | their path | their path, on Wayland |
| a host | promised: read once something has taken them | promised | no drag out |

- Paths go through GPUI. `gpui_platform_windows` lacks its two functions for that; the vendored copy gets them.
- A promise is a list of entries and a way to read them. On Windows it is a data object with `FileGroupDescriptorW` and `FileContents`, on macOS a file promise. Both are asked from threads that are not the window's, and their reads use the same ranges as a download.
- `DoDragDrop` runs its own message loop. It starts from the message queue, never inside a GPUI callback, because the window's callbacks run while it lasts.
- The system is only offered a copy.

### Ownership

- `splitty_client_core::transfers` is new: walking a local folder, names for the local system, and the two jobs as functions over an interface to the other side. It has no interface to the user and no thread of its own, and its tests run against a folder.
- `viewer/folder/transfer.rs` in the window starts the jobs, shows them and asks.
- `splitty_gpui::drag_out` is new and hides the platforms behind one call.

## Risks / Trade-offs

- A connection with a round trip of 50 ms moves about 60 small files per second. An archive made on the host would be faster, needs room there and nothing moves until it is packed.
- A replaced file is gone, also where an agent wrote it a moment ago. The question names it.
- A program that takes promised files can wait without a word when the host is slow. The explorer shows the transfer.
- Promises on macOS can be compiled but not tried here. They are marked as unproven until somebody has.

## Architecture impact

`architecture/client-core.c4` gains `transfers`, `architecture/gpui.c4` gains `gpui_drag_out`, each with its relationships. Descriptions of core.protocol, server.client_session and gpui_workspace, and Viewer Panes in `docs/architecture.md`.

## Provisional decisions

- TFE-1 (2027-01-02, provisional, tbd). A folder arrives as a folder, file by file. Alternative: an archive, as `splitty download` makes it.
- TFE-2 (2027-01-02, provisional, tbd). A download goes to the download folder without a dialog. Alternative: ask for the place each time.
- TFE-3 (2027-01-02, provisional, tbd). A drop on a host's explorer uploads at once below 500 files and 500 MiB. Alternative: ask each time, as for a drop onto a host's terminal, where neither the place nor the name is in view.
- TFE-4 (2027-01-02, provisional, tbd). One decision about conflicts holds for the whole upload.
