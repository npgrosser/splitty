# Places for native views

Base: published `gpui_renderer_d3d11` **0.3.0**, Apache-2.0 (`LICENSE-APACHE`).
Crate archive SHA-256: `45d177a9bb51b2ce8ec40209b89bee463d9571e4cb6844546ee8455512e07447`.
Upstream snapshot: `zed-industries/gpui` revision `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`, as declared by the package metadata.
`UPSTREAM-SHA256.json` records every original published file before the patch.

Local change, in `src/directx_renderer.rs`:

- The place of a native view is drawn as a transparent rectangle that replaces
  what is beneath it. Upstream draws nothing for native views, so the window's
  own background would cover them.
- The window's content becomes the topmost of its two DirectComposition trees.
  `gpui_platform_windows` hangs the views in the other one.
- `read_scene` draws a scene and returns its pixels. Upstream has this only as
  `render_to_image` with the feature `test-support`, which uses it now.

Remove the path override together with the one of `gpui_platform_windows`, whose
patch notes name the checks.
