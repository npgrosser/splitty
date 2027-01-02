# Pinned Linux platform patches

Base: published `gpui_platform_linux` **0.3.0**, Apache-2.0 (`LICENSE-APACHE`).
Crate archive SHA-256: `661f1ddbc3dd778f083f4bdffc931dfc13ad02c6d4c1b6b434c4b85dbcf12f51`.
Upstream snapshot: `zed-industries/gpui` revision `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`, as declared by the package metadata.
`UPSTREAM-SHA256.json` records every original published file before the patch.

Local change: bound each X11 event dispatch pass and explicitly resume buffered
XCB events on the next event-loop turn. Foreground tasks must run during a
continuous input stream. Preserve event order, XIM handling, repeat filtering,
and Expose coalescing; carry trailing release/keymap normalization across a
batch boundary. No application queue or input routing changes.

The native two-host window regression passes with sustained input, delayed
creation confirmation, detach/reopen and normal cleanup; see the acceptance
record in `docs/gpui-spike.md` in the enclosing workspace. Remove the path override
when a reviewed upstream release supplies the same guarantee and passes these checks.

## Released keys on X11

The keys of speech end with their release. Two local changes in
`src/linux/x11/client.rs` make it count:

- The connection asks for detectable auto-repeat, so the server sends no
  release before each repeat. Upstream recognizes such a pair only when it reads
  both at once. Under load it often does not, and a held key looked released.
- In `X11EventBatch::read` a release that waits for a possible repeat is
  reported when the release of another key follows it. Upstream drops it.
  `event_batch_preserves_repeat_and_real_release_at_budget_boundary` covers it.

## Pictures of a window

`src/linux/pictures.rs` is new. `take_picture` offers the next frame of a window to
the application, on X11 and Wayland, drawn once more by the window's own renderer
(`WgpuRenderer::read_scene`) if the application still wants it then. Upstream has
no way to that.

## Copied files on Wayland

Local change in `src/linux/wayland/clipboard.rs`: a clipboard that
offers `text/uri-list` is read as `ClipboardEntry::ExternalPaths` in addition
to its text or image. Upstream reads text or an image only, so files copied in
a file manager arrive as their names. Splitty stores pasted files on the
pane's own server and needs the files themselves. The item's text is
unchanged, so text inputs paste what they pasted before. X11 is unchanged.
`file_list_names_only_local_files` covers the parsing.

## Drags out of a window

Local change in `src/linux/wayland/client.rs`: a drag that leaves the window
offers its files as a copy only. Upstream offers a move as well, which file
managers prefer on the same disk, and the files would be gone from their folder.

## Targeted checks

From the enclosing workspace (test-support comes from its application member):

```sh
cargo test -p splitty-gpui -p gpui_platform_linux --features splitty-gpui/ui-test-support event_
cargo clippy -p splitty-gpui -p gpui_platform_linux --all-targets --features splitty-gpui/ui-test-support -- -D warnings
```

The four added tests cover a perpetually readable event source, repeat/real
release handling at the budget boundary, keymap/client-message ordering, and
actual calloop idle fairness plus explicit wakeup without an fd event. The XIM
filter/dispatch body is unchanged; the unit test checks its ordered message
input, not a real input-method server. Actual X11 application acceptance is
required alongside these tests to establish input/output progress under typing.

## Rounded client frames

Wayland and X11 pass the current scaled client frame and corner radii to the
pinned renderer on each draw, including after resize, tiling and GPU recovery.
Server-decorated windows disable the mask. On X11 the window keeps the radii the
application sets, which upstream does on Wayland only. The component wrapper remains the
owner of frame radius; platform code does not select themes or desktop styles.
