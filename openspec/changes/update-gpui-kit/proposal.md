# Proposal

## Why

The desktop app pins GPUI Kit 0.9.0 on the GPUI snapshot 0.3.11. GPUI has since been released as 0.3.0, and only from there on can a window show a view of the operating system below its own content, so that menus and dialogs stay above it. Interactive HTML in viewer panes (`viewer-sandboxed-html`) needs that for the system's web view. Updating first keeps that work from being built twice.

## What Changes

- The app moves to GPUI Kit 1.1.0, which uses the published `gpui` 0.3.0 crates in place of the `gpui-pre` snapshots.
- The three vendored packages move to the matching versions and new names: `gpui-component` 1.1.0, `gpui_platform_linux` 0.3.0 (was `gpui-pre-linux`) and `gpui_renderer_wgpu` 0.3.0 (was `gpui-pre-wgpu`). Parts of the patches that upstream has taken over are dropped.
- Windows open in a later turn of the event loop now. The app keeps its order: the worker hears of a window in the step in which it opens, also when the window that asked for it closed in the meantime, a question of the local service that goes in the meantime leaves no dialog, and the first window opens after the toolkit named the system font.
- The app needs Rust 1.100 or later; `rust-version` says so.
- Out of scope: the web view and any new use of the native view interface, GPUI Fast, new Kit components, and changes to the app's look or behavior.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

None: no requirement changes (`skip_specs`).

## Impact

- `Cargo.toml`, `Cargo.lock`, `crates/splitty-gpui` where an interface changed, the opening of a window in `crates/splitty-client-core`, `vendor/gpui*`, and the documents that name the packages or the Rust version.
- A checkout with an older local Rust cannot build the desktop app; the server, the CLI and the other crates are unaffected. CI and the release workflows use the current stable Rust.
- On Linux a translucent window that draws its own frame is no longer darkened by its own shadow: it shows the theme's opacity, as it does maximized and as Windows and macOS do.

## Architecture impact

None: the same components with the same relationships; `docs/architecture.md` names the renamed package.

## Decisions

- **UGK-1 the official GPUI instead of a later snapshot** (provisional, tbd): GPUI Kit 1.1.0 on `gpui` 0.3.0, not 0.11.0 on the snapshot 0.3.14, the first with native views. The snapshots end with 0.3.16, and the vendored patches would have to be carried over a second time.
- **UGK-2 no GPUI Fast** (provisional, tbd): the Kit can run on a fork of GPUI with a window composition of its own. The app stays on the default engine; the fork would replace the patched Linux platform and renderer.
- **UGK-3 a corner radius per window stays patched** (provisional, tbd): the Kit now has a radius in its theme, which all windows share. The app resolves it per window, so the vendored package keeps a small override.
- **UGK-4 no window shadow under the window** (provisional, tbd): the Kit now casts the frame's shadow around the frame only, up to a square in each rounded corner. The renderer patch, which knows the rounded shape, cuts those squares out too, rather than restoring the shadow under the whole window.
