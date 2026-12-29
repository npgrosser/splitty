# Pinned window-shape support

`window_border_widths` exposes the current visible layout border separately
from shadow insets, so desktop headers can align controls to the outer frame
at normal, tiled and maximized edges without duplicating the border thickness.

Base: published `gpui-component` **1.1.0**. Original licenses are retained.
Crate archive SHA-256: `fc086c257e6fe82d2b71bcd895ed95fe45439878b3bc4978ed1f5498188c7920`.
`UPSTREAM-SHA256.json` records the original published files.

Local change: `set_window_corner_radius` gives one window a corner radius of its
own, kept in the component's WindowState, in place of the theme's
`window_radius`, which all windows share. `window_corner_radii` returns it, so
upstream's border, shadow and root surface follow it; tiled corners stay square.
The 1 px frame keeps a neutral line where a theme's `window_border` is
transparent, since the layout reserves its space. `set_window_transparent_surface`
leaves out the root surface's background so translucent windows do not
double-composite under their content layers. Without either call upstream's
behavior is unchanged. Returning to server decorations clears the client inset
and radii, including the X11 frame-extents property, so live transitions leave
no shadow padding.

`TitleBar::own_window_controls` replaces the built-in window buttons with an
element beside the drag area. Upstream's `window_controls(false)` only hides the
built-in ones; buttons among the bar's children lie over the drag area, which
wins the native hit test on Windows.

The renderer patch is required: rounding the border alone does not clip opaque
children. Remove this override once upstream provides equivalent per-window
shape support and the real-window checks pass.

# Beveled controls

Local change: `Theme` carries an optional `bevel` (highlight, light, shadow and
dark shadow) and an optional `field` color, both unset by default and cleared
by `apply_config`. `src/bevel.rs` paints the classic two-ring 3D edge in an
element's own border space; with a bevel, `bevel_border` turns the border an
element already has into that edge and leaves the border itself transparent.
Filled and outlined buttons are raised and sink while held, selected or toggled;
text fields, number inputs, input groups, OTP cells, select and combobox
triggers and check boxes are sunken; `popover_style` surfaces, tooltips,
dialogs and sheets take the frame relief; outlined group boxes, separators in
the theme's color and menu separators are etched. A beveled check or radio box
keeps the field color when checked and draws its mark in the text color.
`input_background` returns `field` where it is set; button faces use the
previous rule. Without a bevel every component renders as before.

# Hidden layers

Local change: `set_layers_hidden` (`src/root.rs`, exported from the crate) draws
none of the window's layers above its content, while sheets, dialogs and
notifications stay as they are. The mobile app's lock uses it, since those layers
lie outside the view that the lock replaces.
