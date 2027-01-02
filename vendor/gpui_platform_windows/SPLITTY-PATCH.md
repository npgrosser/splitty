# Views of the system inside a window

Base: published `gpui_platform_windows` **0.3.0**, Apache-2.0 (`LICENSE-APACHE`).
Crate archive SHA-256: `95287a8a84146797f782a341fabb59650cb433cb24c5b02711406c3a5b30b700`.
Upstream snapshot: `zed-industries/gpui` revision `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`, as declared by the package metadata.
`UPSTREAM-SHA256.json` records every original published file before the patch.

Local change: implement `PlatformWindow`'s native views, which upstream does on
macOS only. `src/native_views.rs` is new and holds nearly all of it.

- `gpui::NativeView::new` takes a pointer to an `Rc<dyn CompositedView>`. Such a
  view draws into a DirectComposition visual, as WebView2 does in visual hosting,
  and is no window of its own.
- A window has two visual trees. Its content is the topmost one
  (`gpui_renderer_d3d11` is patched for that), the views hang in the other, each
  clipped to its element and above a color of its own.
- The window receives all mouse input and hands on what GPUI's hit test gives to
  a view. A drag stays with the view it began in until the release, or until
  another window takes the mouse, of which the view is told. The view can ask
  whether the pointer still reaches it. The cursor over a view is the view's.
- The keyboard focus follows GPUI's. A view that takes it unasked loses it
  again. Keys are offered to GPUI first, which uses the bindings that the view
  has reserved. GPUI hears of modifier keys while a view has the focus.
- Placing, hovering and focusing wait until the app's update has ended, because a
  view can call back into the window. One function alone changes the tree of the
  views. What fails there is repeated with the next frame.

Changes to other files: `handle_msg` asks the views first, `dispatch_mouse_down`
is split from the handler of a press, the touchpad's direct manipulation is left
alone over a view, `parse_normal_key` is visible to the module, and `Cargo.toml`
enables the system interfaces used.

During an interactive move, `src/events.rs` updates the origin and informs
native views on every `WM_MOVE`. GPUI's moved callback forces a fresh layout
of the entire window, so the per-window `WindowMoves` in `src/window.rs`
reports the latest origin on each change of display and at the end of the move.
Resizes, menu loops, ordinary frame requests and moves outside this loop keep
their normal timing.

`PlatformWindow::zoom` restores a window that is maximized, as on the other
platforms. Upstream maximizes it once more.

`src/pictures.rs` is new. `take_picture` offers the next frame of a window to the
application, drawn once more by the window's own renderer if the application still
wants it then. Upstream does that only with its feature for tests. `gpui_renderer_d3d11` is patched for it, and
`gpui_platform_linux` has the same.

A picture in the clipboard is there as `CF_DIB` as well. Upstream writes only the
registered format `PNG`, which programs such as Paint do not know.
Writing waits a tenth of a second for a program that has the clipboard open, and
`try_write_to_clipboard` says whether it worked. Upstream gives up at once, with a
line in the log.

Remove the path override when upstream shows native views on Windows, moves
windows without relaying out an unchanged scene, restores a maximized window,
hands out what a window draws, copies pictures as bitmaps, reports a clipboard
that is in use, lets drags leave a window and passes the checks below.

## Drags out of a window

`src/drag_out.rs` is new: what upstream does of `start_external_drag` on macOS
and Wayland only. `DoDragDrop` carries the drag, and a copy is its only effect.

- It begins with a message of its own. GPUI hands a drag over within an update of
  the application, and `DoDragDrop` runs a message loop in which the window's
  callbacks need the application. A foreground task would not do either, because
  all others wait for its end.
- `offer_drag` lets the application offer something else than paths. It hands
  GPUI an empty list of paths then.
- `drag_data` makes the data object. Explorer copies in the background for it.
  For the system's own object it copies within the drop, and the drag lasts as
  long as that.
- Over the window that it came from, a drag is again what it was before: the
  window reports it without paths, and GPUI goes on with what it still has.
  Another window of the application gets the paths of files as from any program,
  and refuses a drag without paths.
- A program that copies within its drop keeps the thread waiting. A COM message
  filter runs the foreground tasks meanwhile, because COM leaves their message
  in the queue. What the program reads can depend on a task.
- `carry_drags_with` replaces `DoDragDrop` in a test, which has no hand on the
  mouse.

Changes to other files: the window and its drop target ask the module first,
`handle_msg` knows its message, and `Cargo.toml` enables `Win32_Media_Audio`, where
the message filter is.

## Targeted checks

On Windows, from the enclosing workspace (test-support comes from its
application member):

```sh
cargo test -p splitty-gpui -p gpui_platform_windows --features splitty-gpui/ui-test-support --lib
cargo test -p splitty-gpui --test web_view
cargo test -p splitty-gpui --test drag_out
```

The unit tests cover what a scene shows of a view and which view a held button
belongs to. The second command embeds the system's web engine in a real window.
Menus over a view, dragging, focus and shortcuts need the window itself:
`docs/gpui-spike.md` in the enclosing workspace has the acceptance record.

The third command drags files out of a real window into Explorer and into a
program that reads them within its drop, all on a desktop that nobody sees. It
plays the mouse. What `DoDragDrop` makes of a real one, with Escape and the way
back into the window, needs a hand.
