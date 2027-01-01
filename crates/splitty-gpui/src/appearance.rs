//! The native presentation of the selected UI theme and terminal palette.
//!
//! A UI theme is a theme of the component toolkit, applied to its components
//! as it is. The workspace chrome takes its own colors and sizes from the
//! theme's optional `splitty` block and derives the rest from the toolkit
//! colors. The terminal takes its colors from a palette in Ghostty's format
//! and its face from the terminal font setting, else the theme's proposal,
//! else the bundled font. This module never writes settings.
use crate::terminal::TerminalColors;
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::theme::{Theme, ThemeColor, ThemeConfig, ThemeMode};
use gpui_kit::{
    linear_color_stop, linear_gradient, px, rgb, rgba, App, Background, FontWeight, Hsla, Rgba,
    WindowBackgroundAppearance,
};
use splitty_client_core::appearance::{
    terminal_palette_name, ui_theme_name, AppearanceSnapshot, ColorScheme, RememberedAppearance,
    DEFAULT_TERMINAL_FONT_SIZE, TERMINAL_FONT_FAMILY,
};
use splitty_client_core::settings::{SettingsField, SettingsValue};
use splitty_client_core::zoom::{Zoom, ZoomSteps};
use std::collections::BTreeMap;
use std::rc::Rc;

pub mod backdrop_image;
mod catalog;
pub mod edges;
mod palette;
pub mod titlebar;

pub use catalog::{ChromeBlock, FillBlock, Maybe, TerminalPaddingBlock, ThemeCatalog, UiTheme};
pub use palette::TerminalPalette;

/// A solid border of the given width and color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragOverBorder {
    pub width: f32,
    pub color: u32,
}

/// A line along the selected tab of a group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabAccent {
    pub color: u32,
    pub thickness: f32,
    pub bottom: bool,
}

/// The colors of 3D edges, lightest to darkest. A theme with a bevel draws
/// raised controls, sunken fields and frames with them (see `edges`) where a
/// flat theme draws a one-color border.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bevel {
    pub highlight: u32,
    pub light: u32,
    pub shadow: u32,
    pub dark_shadow: u32,
}

/// A solid color, translucent RGBA color, or a gradient from the start to the end of the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarFill {
    Solid(u32),
    Translucent(u32),
    Gradient { from: u32, to: u32 },
}

impl BarFill {
    pub fn background(self) -> Background {
        match self {
            Self::Solid(color) => rgb(color).into(),
            Self::Translucent(color) => rgba(color).into(),
            Self::Gradient { from, to } => linear_gradient(
                90.,
                linear_color_stop(rgb(from), 0.),
                linear_color_stop(rgb(to), 1.),
            ),
        }
    }
}

/// Platform backdrop material requested for the window surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowBackdrop {
    #[default]
    Opaque,
    Transparent,
    Blurred,
    Mica,
    MicaAlt,
    /// Opaque OS window painted over a user-chosen background image inside Splitty.
    Image,
}

impl WindowBackdrop {
    pub fn is_translucent(self) -> bool {
        !matches!(self, Self::Opaque)
    }

    pub fn gpui(self) -> WindowBackgroundAppearance {
        match self {
            Self::Opaque | Self::Image => WindowBackgroundAppearance::Opaque,
            Self::Transparent => WindowBackgroundAppearance::Transparent,
            Self::Blurred => WindowBackgroundAppearance::Blurred,
            #[cfg(target_os = "windows")]
            Self::Mica => WindowBackgroundAppearance::MicaBackdrop,
            #[cfg(target_os = "windows")]
            Self::MicaAlt => WindowBackgroundAppearance::MicaAltBackdrop,
            #[cfg(not(target_os = "windows"))]
            Self::Mica | Self::MicaAlt => WindowBackgroundAppearance::Blurred,
        }
    }
}

/// Blur strength applied to a custom background image behind translucent chrome.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BackgroundBlur {
    None,
    Low,
    #[default]
    Medium,
    High,
}

impl BackgroundBlur {
    pub fn from_setting(value: &str) -> Self {
        match value {
            "none" => Self::None,
            "low" => Self::Low,
            "high" => Self::High,
            _ => Self::Medium,
        }
    }

    /// Blur radius in pixels for a ~1920 px working image.
    pub fn radius(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Low => 6,
            Self::Medium => 16,
            Self::High => 32,
        }
    }
}

/// Silhouette of group tabs in the workspace tab bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabStyle {
    /// Full-height rectangular tabs separated by hairline rules.
    #[default]
    Flat,
    /// Floating rounded pill tabs inset inside the tab strip.
    Pill,
    /// Rounded top-corner tabs rising from the pane surface over a hairline.
    Attached,
}

/// Inner padding around a terminal pane's cell grid, in CSS pixels at zoom 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TerminalPadding {
    pub x: f32,
    pub y: f32,
}

/// Optional `0xRRGGBBAA` overrides retained when a theme supplies translucent colors.
/// Absent entries fall back to the corresponding opaque `0xRRGGBB` fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AlphaOverrides {
    surface: Option<u32>,
    raised: Option<u32>,
    overlay: Option<u32>,
    border: Option<u32>,
    subtle_border: Option<u32>,
    active: Option<u32>,
    hover: Option<u32>,
    menu_hover: Option<u32>,
    danger_hover: Option<u32>,
    field: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TitleAlign {
    #[default]
    Center,
    Start,
}

/// How an application-drawn title bar shows its window buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptionButtons {
    /// Symbols with a hover background.
    #[default]
    Plain,
    /// Small buttons with the theme's raised edge.
    Boxed,
    /// Cells as tall as the bar, the close cell red under the pointer.
    Wide,
}

/// The theme's own title bar: its colors apply while title-bar colors follow
/// the theme, its shape while the decoration is Splitty's. Absent parts keep
/// what the chrome derives.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TitleBarTheme {
    pub background: Option<BarFill>,
    pub foreground: Option<u32>,
    pub inactive_background: Option<BarFill>,
    pub inactive_foreground: Option<u32>,
    /// Optional bottom hairline border as `0xRRGGBBAA`.
    pub border: Option<u32>,
    pub height: Option<f32>,
    pub align: TitleAlign,
    pub weight: Option<FontWeight>,
    pub buttons: CaptionButtons,
}

#[derive(Clone, Debug)]
pub struct NativeAppearance {
    pub system_style: bool,
    pub window_decoration: titlebar::WindowDecoration,
    pub window_buttons: titlebar::WindowButtons,
    pub title_bar_style: titlebar::TitleBarStyle,
    pub window_background: WindowBackdrop,
    /// Local background image path active when `window_background` is [`WindowBackdrop::Image`].
    pub background_image: Option<String>,
    /// Blur strength applied to `background_image`.
    pub background_blur: BackgroundBlur,
    pub surface: u32,
    pub raised: u32,
    pub overlay: u32,
    pub text: u32,
    pub secondary: u32,
    pub muted: u32,
    pub border: u32,
    pub subtle_border: u32,
    /// Optional hairline rim (`0xRRGGBBAA`) drawn on elevated active cards.
    pub card_border: Option<u32>,
    pub active: u32,
    /// Primary text on `active`, readable there.
    pub active_text: u32,
    pub hover: u32,
    /// The row of a menu under the pointer or the keyboard focus, and
    /// primary text readable on it.
    pub menu_hover: u32,
    pub menu_hover_text: u32,
    pub accent: u32,
    pub font_family: String,
    pub font_size: f32,
    /// Group tab bar sizing and silhouette.
    pub tab_height: f32,
    pub tab_font_size: f32,
    pub tab_style: TabStyle,
    /// Optional bottom hairline (`0xRRGGBBAA`) under each group tab bar.
    pub tab_bar_border: Option<u32>,
    /// The selected tab's line; `None` when the theme has none.
    pub tab_accent: Option<TabAccent>,
    /// Menus: destructive entries and the corner radius.
    pub danger: u32,
    pub danger_hover: u32,
    /// Corners of menus, panels and dialogs.
    pub radius: f32,
    /// The largest corner of a control; see `corner`.
    pub control_radius: f32,
    /// 3D edges; `None` for flat borders.
    pub bevel: Option<Bevel>,
    /// The background of fields that hold text; `None` keeps each field's
    /// own background.
    pub field: Option<u32>,
    pub title_bar: TitleBarTheme,
    /// Status colors, as host connection dots use them.
    pub success: u32,
    pub warning: u32,
    /// Translucent `0xRRGGBBAA` colors drawn over content: the drop marker's
    /// fill and menu shadows.
    pub hover_overlay: u32,
    pub shadow: u32,
    /// The drop marker's border, if the theme has one.
    pub drag_over_border: Option<DragOverBorder>,
    pub terminal: TerminalColors,
    /// Opacity of the terminal's default background fill (`0.0` to `1.0`).
    pub terminal_opacity: f32,
    /// Inner padding of terminal panes in pixels before zoom.
    pub terminal_padding: TerminalPadding,
    /// Terminal line height multiplier (`1.0` to `2.0`).
    pub terminal_line_height: f32,
    pub selection_foreground: u32,
    pub selection_background: u32,
    /// The installed family terminals draw text in, chosen by the setting,
    /// else the theme's proposal; `None` for the bundled terminal font.
    pub terminal_font: Option<String>,
    /// The terminal text size in pixels before zoom.
    pub terminal_font_size: f32,
    pub zoom: Zoom,
    /// The levels zoom steps through, the local service's.
    pub zoom_steps: ZoomSteps,
    /// What of the selection could not be shown as asked.
    pub notice: Option<String>,
    /// The mode of the shown UI theme, which can differ from the system's.
    pub scheme: ColorScheme,
    /// Translucent overrides retained for glass/hairline themes.
    alpha: AlphaOverrides,
    /// The toolkit theme the components use; `None` keeps the toolkit default.
    config: Option<Rc<ThemeConfig>>,
}

/// The theme names of the settings and the system's preference.
#[derive(Clone, Copy, Debug)]
pub struct ThemeSelection<'a> {
    pub ui_theme: &'a str,
    pub os_scheme: ColorScheme,
    /// A palette name, or `default` for the pair below.
    pub terminal_theme: &'a str,
    /// The palettes by the UI theme's mode: a name, or `default` to follow
    /// the UI theme.
    pub terminal_theme_dark: &'a str,
    pub terminal_theme_light: &'a str,
    /// 0 for the theme's size.
    pub font_size: i32,
    /// Empty for the theme's family.
    pub font_family: &'a str,
    /// Empty for the theme's proposal, else the bundled terminal font.
    pub terminal_font_family: &'a str,
    /// Pixels before zoom.
    pub terminal_font_size: u32,
    /// Backdrop override (`"theme"` follows the UI theme).
    pub window_backdrop: &'a str,
    /// Opacity override percentage (`0` follows the UI theme, `50..=100` overrides it).
    pub background_opacity: i32,
    /// Local background image path (`""` when unset).
    pub background_image: &'a str,
    /// Blur level for `background_image` (`"none"`, `"low"`, `"medium"`, `"high"`).
    pub background_blur: &'a str,
}

const DEFAULT_FONT_SIZE: f32 = 12.;
/// The terminal text sizes a window draws; a stored size outside them, which
/// no server takes, shows the default size. A server's own limits are
/// narrower and decide what an update may set.
const TERMINAL_FONT_SIZES: std::ops::RangeInclusive<u32> = 4..=128;

/// Values of the settings editor a window shows before the local service
/// confirms them, by field ([`NativeAppearance::from_snapshot`]).
pub type Choices = BTreeMap<SettingsField, SettingsValue>;

/// The text `choices` hold for `field`, else `confirmed`.
fn chosen_text<'a>(choices: &'a Choices, field: SettingsField, confirmed: &'a str) -> &'a str {
    match choices.get(&field) {
        Some(SettingsValue::Text(text)) if NativeAppearance::shows_choice(field) => text,
        _ => confirmed,
    }
}

/// The whole size `choices` hold for `field`.
fn chosen_size(choices: &Choices, field: SettingsField) -> Option<u32> {
    match choices.get(&field) {
        Some(SettingsValue::Number(size))
            if NativeAppearance::shows_choice(field)
                && size.fract() == 0.
                && (0. ..=f64::from(u32::MAX)).contains(size) =>
        {
            // Whole and within the range of `u32`, so exact.
            Some(*size as u32)
        }
        _ => None,
    }
}

impl NativeAppearance {
    /// The corner radius of a control whose own radius is `natural`: the
    /// theme's control radius bounds it, so a square theme is square
    /// throughout. Round marks (dots, pills) do not use this.
    pub fn corner(&self, natural: f32) -> f32 {
        natural.min(self.control_radius)
    }

    pub fn is_translucent(&self) -> bool {
        self.window_background.is_translucent()
    }

    pub fn surface_bg(&self) -> Rgba {
        self.alpha.surface.map_or_else(|| rgb(self.surface), rgba)
    }

    pub fn raised_bg(&self) -> Rgba {
        self.alpha.raised.map_or_else(|| rgb(self.raised), rgba)
    }

    pub fn raised_fill(&self) -> BarFill {
        self.alpha
            .raised
            .map_or(BarFill::Solid(self.raised), BarFill::Translucent)
    }

    pub fn overlay_bg(&self) -> Rgba {
        self.alpha.overlay.map_or_else(|| rgb(self.overlay), rgba)
    }

    /// Popovers paint over live terminal text without clipping the panes below.
    pub fn popover_bg(&self) -> Rgba {
        Rgba {
            a: 1.,
            ..self.overlay_bg()
        }
    }

    pub fn border_rgba(&self) -> Rgba {
        self.alpha.border.map_or_else(|| rgb(self.border), rgba)
    }

    pub fn subtle_border_rgba(&self) -> Rgba {
        self.alpha
            .subtle_border
            .map_or_else(|| rgb(self.subtle_border), rgba)
    }

    pub fn active_bg(&self) -> Rgba {
        self.alpha.active.map_or_else(|| rgb(self.active), rgba)
    }

    pub fn hover_bg(&self) -> Rgba {
        self.alpha.hover.map_or_else(|| rgb(self.hover), rgba)
    }

    pub fn menu_hover_bg(&self) -> Rgba {
        if let Some(color) = self.alpha.menu_hover {
            rgba(color)
        } else if self.menu_hover == self.hover {
            self.hover_bg()
        } else {
            rgb(self.menu_hover)
        }
    }

    pub fn danger_hover_bg(&self) -> Rgba {
        self.alpha
            .danger_hover
            .map_or_else(|| rgb(self.danger_hover), rgba)
    }

    pub fn field_bg(&self) -> Option<Rgba> {
        self.alpha.field.map(rgba).or_else(|| self.field.map(rgb))
    }

    /// Background of a pane's docked scratchpad. Beveled themes keep their
    /// sunken text-field surface, while flat and translucent themes use
    /// `raised` so the scratchpad matches chrome panels and backdrop opacity
    /// overrides instead of painting a low-alpha field tint over raw glass.
    pub fn scratchpad_bg(&self) -> Rgba {
        if self.bevel.is_some() {
            self.field_bg().unwrap_or_else(|| self.raised_bg())
        } else {
            self.raised_bg()
        }
    }

    pub fn card_border_rgba(&self) -> Option<Rgba> {
        self.card_border.map(rgba)
    }

    pub fn tab_bar_border_rgba(&self) -> Option<Rgba> {
        self.tab_bar_border.map(rgba)
    }

    fn subtle_border_packed(&self) -> u32 {
        self.alpha
            .subtle_border
            .unwrap_or((self.subtle_border << 8) | 0xff)
    }

    /// `color` as it reads on `active`, for secondary and muted text of a
    /// selected entry. Where the theme's own text is the text of selected
    /// entries, its subdued colors stay as they are, as on every other
    /// surface; where selection has a text color of its own, a color that
    /// does not stand out there moves toward it.
    pub fn on_active(&self, color: u32) -> u32 {
        Self::on_highlight(color, self.active, self.active_text, self.text)
    }

    /// The color of a mark as it reads on `active`; see `on_active`.
    pub fn mark_on_active(&self, color: Hsla) -> Hsla {
        let plain = solid(color, self.active);
        match self.on_active(plain) {
            reads if reads == plain => color,
            lifted => rgb(lifted).into(),
        }
    }

    /// `color` as it reads on the highlighted row of a menu; see `on_active`.
    pub fn on_menu_hover(&self, color: u32) -> u32 {
        Self::on_highlight(color, self.menu_hover, self.menu_hover_text, self.text)
    }

    fn on_highlight(color: u32, highlight: u32, highlight_text: u32, text: u32) -> u32 {
        if highlight_text == text || contrast(rgb(color).into(), rgb(highlight).into()) >= 3. {
            color
        } else {
            mix(color, highlight_text, 0.65)
        }
    }

    fn system_theme(scheme: ColorScheme) -> &'static str {
        match scheme {
            ColorScheme::Dark => "adwaita-dark",
            ColorScheme::Light => "adwaita-light",
        }
    }

    /// System mode owns its typography and density. Named theme preferences stay saved.
    pub fn apply_desktop(&mut self, cx: &App) {
        // Nothing lies behind the one window of such a device, so a see-through
        // panel shows only what it covers.
        if crate::device::remote_only(cx) && self.window_background != WindowBackdrop::Image {
            self.window_background = WindowBackdrop::Opaque;
            self.solidify();
        }
        if !self.system_style {
            return;
        }
        self.window_background = WindowBackdrop::Opaque;
        self.background_image = None;
        self.background_blur = BackgroundBlur::default();
        self.terminal_opacity = 1.;
        self.tab_style = TabStyle::Flat;
        self.tab_bar_border = None;
        self.card_border = None;
        self.terminal_padding = TerminalPadding::default();
        self.terminal_line_height = 1.;
        self.alpha = AlphaOverrides::default();
        if let Some(desktop) = cx.try_global::<titlebar::DesktopAppearance>() {
            self.font_family = desktop.font.family.clone();
            self.font_size = desktop.font.size;
            self.tab_font_size = desktop.font.size;
            self.tab_height = if desktop.gnome { 38. } else { 34. };
            self.radius = if desktop.gnome { 12. } else { 6. };
            self.control_radius = self.radius;
        }
    }

    pub fn fallback(ui_family: &str) -> Self {
        Self {
            system_style: false,
            window_decoration: titlebar::WindowDecoration::System,
            window_buttons: titlebar::WindowButtons::All,
            title_bar_style: titlebar::TitleBarStyle::Theme,
            window_background: WindowBackdrop::Opaque,
            background_image: None,
            background_blur: BackgroundBlur::default(),
            surface: 0x10151c,
            raised: 0x18232f,
            overlay: 0x293b4d,
            text: 0xd9e2ef,
            secondary: 0x93a6b9,
            muted: 0x8ea3b7,
            border: 0x416783,
            subtle_border: 0x263544,
            card_border: None,
            active: 0x30475b,
            active_text: 0xd9e2ef,
            hover: 0x1f2c3a,
            menu_hover: 0x1f2c3a,
            menu_hover_text: 0xd9e2ef,
            accent: 0x76b8e8,
            font_family: ui_family.into(),
            font_size: 13.,
            tab_height: 32.,
            tab_font_size: 12.,
            tab_style: TabStyle::Flat,
            tab_bar_border: None,
            tab_accent: None,
            danger: 0xe06c75,
            danger_hover: 0x3a2730,
            radius: 8.,
            control_radius: 8.,
            bevel: None,
            field: None,
            title_bar: TitleBarTheme::default(),
            success: 0x98c379,
            warning: 0xe5c07b,
            hover_overlay: 0xffffff0f,
            shadow: 0x00000073,
            drag_over_border: None,
            terminal: TerminalColors::default(),
            terminal_opacity: 1.,
            terminal_padding: TerminalPadding::default(),
            terminal_line_height: 1.,
            selection_foreground: 0xd9e2ef,
            selection_background: 0x345778,
            terminal_font: None,
            terminal_font_size: DEFAULT_TERMINAL_FONT_SIZE as f32,
            zoom: Zoom::default(),
            zoom_steps: ZoomSteps::default(),
            notice: None,
            scheme: ColorScheme::Dark,
            alpha: AlphaOverrides::default(),
            config: None,
        }
    }

    /// Whether a window shows a choice of `field` before the local service
    /// confirms it: the settings its look resolves from, apart from zoom,
    /// which shows its steps itself, the interface style and the window
    /// frame, which take effect at the next start.
    pub fn shows_choice(field: SettingsField) -> bool {
        use SettingsField as F;
        matches!(
            field,
            F::ThemeMode
                | F::Theme
                | F::ThemeDark
                | F::ThemeLight
                | F::WindowBackdrop
                | F::BackgroundOpacity
                | F::BackgroundImage
                | F::BackgroundBlur
                | F::TerminalTheme
                | F::TerminalThemeDark
                | F::TerminalThemeLight
                | F::FontSize
                | F::FontFamily
                | F::TerminalFontFamily
                | F::TerminalFontSize
        )
    }

    /// The presentation of `snapshot`, with the values of `choices` in place
    /// of its own for the fields [`Self::shows_choice`] names; choices of
    /// other fields are not shown.
    pub fn from_snapshot(
        snapshot: &AppearanceSnapshot,
        choices: &Choices,
        catalog: &ThemeCatalog,
        available_fonts: &[String],
        ui_family: &str,
        mono_family: &str,
    ) -> Self {
        use SettingsField as F;
        let settings = snapshot.settings();
        let terminal = snapshot.terminal();
        let text = |field, confirmed| chosen_text(choices, field, confirmed);
        let mut result = Self::resolve(
            &ThemeSelection {
                ui_theme: if settings.interface_style == "system" {
                    Self::system_theme(snapshot.os_scheme())
                } else {
                    ui_theme_name(
                        text(F::ThemeMode, &settings.theme_mode),
                        text(F::Theme, &settings.theme),
                        text(F::ThemeDark, &settings.theme_dark),
                        text(F::ThemeLight, &settings.theme_light),
                        snapshot.os_scheme(),
                    )
                },
                os_scheme: snapshot.os_scheme(),
                terminal_theme: text(F::TerminalTheme, terminal.theme()),
                terminal_theme_dark: text(F::TerminalThemeDark, terminal.theme_dark()),
                terminal_theme_light: text(F::TerminalThemeLight, terminal.theme_light()),
                font_size: chosen_size(choices, F::FontSize)
                    .and_then(|size| i32::try_from(size).ok())
                    .unwrap_or(settings.font_size),
                font_family: text(F::FontFamily, &settings.font_family),
                terminal_font_family: text(F::TerminalFontFamily, terminal.font_family()),
                terminal_font_size: chosen_size(choices, F::TerminalFontSize)
                    .unwrap_or(terminal.font_size()),
                window_backdrop: text(F::WindowBackdrop, &settings.window_backdrop),
                background_opacity: chosen_size(choices, F::BackgroundOpacity)
                    .and_then(|pct| i32::try_from(pct).ok())
                    .unwrap_or(settings.background_opacity),
                background_image: text(F::BackgroundImage, &settings.background_image),
                background_blur: text(F::BackgroundBlur, &settings.background_blur),
            },
            catalog,
            available_fonts,
            ui_family,
            mono_family,
        );
        result.title_bar_style = titlebar::TitleBarStyle::from_setting(&settings.title_bar_style);
        result.system_style = settings.interface_style == "system";
        result.window_decoration =
            titlebar::WindowDecoration::from_setting(&settings.window_decoration);
        result.window_buttons = titlebar::WindowButtons::from_setting(&settings.window_buttons);
        // The levels to step through and show: the service's limits, or the
        // fallback ones of a service without metadata.
        result.zoom_steps = ZoomSteps::from_limits(snapshot.limits(SettingsField::Zoom));
        result.zoom = Zoom::from_values(settings.zoom, &settings.zoom_scope, &result.zoom_steps);
        result
    }

    /// The presentation of the selection a window applied last, for the
    /// start of the next one: resolved as a snapshot of the same settings is,
    /// with the zoom levels of a service that names none.
    pub fn from_remembered(
        remembered: &RememberedAppearance,
        os_scheme: ColorScheme,
        catalog: &ThemeCatalog,
        available_fonts: &[String],
        ui_family: &str,
        mono_family: &str,
    ) -> Self {
        let mut result = Self::resolve(
            &ThemeSelection {
                ui_theme: if remembered.interface_style == "system" {
                    Self::system_theme(os_scheme)
                } else {
                    remembered.ui_theme(os_scheme)
                },
                os_scheme,
                terminal_theme: &remembered.terminal_theme,
                terminal_theme_dark: &remembered.terminal_theme_dark,
                terminal_theme_light: &remembered.terminal_theme_light,
                font_size: remembered.font_size,
                font_family: &remembered.font_family,
                terminal_font_family: &remembered.terminal_font_family,
                terminal_font_size: remembered.terminal_font_size,
                window_backdrop: &remembered.window_backdrop,
                background_opacity: remembered.background_opacity,
                background_image: &remembered.background_image,
                background_blur: &remembered.background_blur,
            },
            catalog,
            available_fonts,
            ui_family,
            mono_family,
        );
        result.title_bar_style = titlebar::TitleBarStyle::from_setting(&remembered.title_bar_style);
        result.system_style = remembered.interface_style == "system";
        result.window_decoration =
            titlebar::WindowDecoration::from_setting(&remembered.window_decoration);
        result.window_buttons = titlebar::WindowButtons::from_setting(&remembered.window_buttons);
        result.zoom =
            Zoom::from_values(remembered.zoom, &remembered.zoom_scope, &result.zoom_steps);
        result
    }

    /// The presentation of a selection. A name the catalog does not have
    /// falls back to a default and is reported in `notice`; the stored
    /// setting is not touched.
    pub fn resolve(
        selection: &ThemeSelection,
        catalog: &ThemeCatalog,
        available_fonts: &[String],
        ui_family: &str,
        mono_family: &str,
    ) -> Self {
        let mut result = Self::fallback(ui_family);
        let mut problems = Vec::new();
        let theme = catalog.ui(selection.ui_theme).or_else(|| {
            problems.push(format!(
                "Theme “{}” is unavailable; the default theme is shown.",
                selection.ui_theme
            ));
            catalog.default_ui(selection.os_scheme)
        });
        let Some(theme) = theme else {
            result.notice = Some(problems.join(" "));
            return result;
        };
        result.scheme = theme.scheme;
        result.config = Some(theme.config.clone());
        let dark = theme.scheme == ColorScheme::Dark;
        let mut kit = Theme::from(&*if dark {
            ThemeColor::dark()
        } else {
            ThemeColor::light()
        });
        kit.apply_config(&theme.config);
        result.derive_chrome(&kit, dark);
        let (theme_font_size, theme_font_family, (active_text, menu_hover), valid) =
            result.apply_block(&theme.chrome);
        if !valid {
            problems.push(format!(
                "Some `splitty` values of theme “{}” are unsupported; derived values are in use.",
                theme.name
            ));
        }
        result.apply_backdrop_overrides(selection);
        // Primary text is kept readable on the surface, while secondary and
        // muted text keep the theme's values: their low contrast is how a
        // theme subdues idle entries against running and selected ones.
        result.text = readable_rgb(result.text, result.surface);
        result.active_text = active_text.unwrap_or_else(|| text_on(result.text, result.active));
        result.menu_hover = menu_hover.unwrap_or(result.hover);
        result.menu_hover_text = if result.menu_hover == result.active {
            result.active_text
        } else {
            text_on(result.text, result.menu_hover)
        };

        result.font_size = if (8..=24).contains(&selection.font_size) {
            selection.font_size as f32
        } else {
            theme_font_size.unwrap_or(DEFAULT_FONT_SIZE)
        };
        let family = if selection.font_family.trim().is_empty() {
            theme_font_family
        } else {
            Some(selection.font_family)
        };
        if let Some(family) = family {
            match choose_font(family, available_fonts, ui_family, mono_family) {
                Some(family) => result.font_family = family,
                None => problems.push("The interface font is not installed.".to_owned()),
            }
        }
        result.terminal_font = terminal_font(
            selection.terminal_font_family,
            theme.chrome.terminal_font_family.as_deref(),
            available_fonts,
            ui_family,
            &mut problems,
        );
        result.terminal_font_size = if TERMINAL_FONT_SIZES.contains(&selection.terminal_font_size) {
            selection.terminal_font_size as f32
        } else {
            DEFAULT_TERMINAL_FONT_SIZE as f32
        };

        match terminal_palette(selection, theme, catalog, &mut problems) {
            Some(palette) => {
                result.terminal = palette.colors;
                result.selection_background = palette.selection_background.unwrap_or_else(|| {
                    mix(palette.colors.background, palette.colors.foreground, 0.25)
                });
                result.selection_foreground = palette
                    .selection_foreground
                    .unwrap_or(palette.colors.foreground);
            }
            None => problems.push("No terminal palette is available.".to_owned()),
        }
        result.notice = (!problems.is_empty()).then(|| problems.join(" "));
        result
    }

    /// The chrome a theme without a `splitty` block gets from its toolkit
    /// colors.
    fn derive_chrome(&mut self, kit: &Theme, dark: bool) {
        let colors = &kit.colors;
        self.surface = solid(colors.background, if dark { 0 } else { 0xffffff });
        self.raised = solid(colors.title_bar, self.surface);
        self.overlay = solid(colors.popover, self.surface);
        self.text = solid(colors.foreground, self.surface);
        self.secondary = solid(colors.muted_foreground, self.surface);
        self.muted = mix(self.secondary, self.surface, 0.35);
        self.border = solid(colors.border, self.surface);
        self.subtle_border = solid(colors.title_bar_border, self.raised);
        self.active = solid(colors.accent, self.raised);
        // A selected entry has to stand out from the surface it lies on.
        if contrast(rgb(self.active).into(), rgb(self.raised).into()) < 1.08 {
            self.active = mix(self.raised, self.text, 0.12);
        }
        self.hover = mix(self.raised, self.active, 0.5);
        self.accent = solid(colors.primary, self.surface);
        self.danger = solid(colors.danger, self.overlay);
        self.danger_hover = mix(self.overlay, self.danger, 0.18);
        self.success = solid(colors.success, self.surface);
        self.warning = solid(colors.warning, self.surface);
        self.radius = f32::from(kit.radius).clamp(0., 24.);
        self.control_radius = self.radius;
        self.bevel = None;
        self.field = None;
        self.title_bar = TitleBarTheme::default();
        self.hover_overlay = (self.text << 8) | 0x0f;
        self.shadow = if dark { 0x00000073 } else { 0x00000033 };
        self.drag_over_border = None;
        self.window_background = WindowBackdrop::Opaque;
        self.background_image = None;
        self.background_blur = BackgroundBlur::default();
        self.card_border = None;
        self.tab_height = 32.;
        self.tab_font_size = 12.;
        self.tab_style = TabStyle::Flat;
        self.tab_bar_border = None;
        self.tab_accent = None;
        self.terminal_opacity = 1.;
        self.terminal_padding = TerminalPadding::default();
        self.terminal_line_height = 1.;
        self.alpha = AlphaOverrides::default();
    }

    /// Lay the theme's `splitty` block over the derived chrome. Returns the
    /// block's font size and family, its text color on `active` and its menu
    /// hover color, and whether every present value was supported; an
    /// unsupported one keeps its derived value.
    #[allow(clippy::type_complexity)]
    fn apply_block<'a>(
        &mut self,
        block: &'a ChromeBlock,
    ) -> (
        Option<f32>,
        Option<&'a str>,
        (Option<u32>, Option<u32>),
        bool,
    ) {
        let mut valid = true;
        if let Some(value) = &block.window_background {
            match value.as_str() {
                "opaque" => self.window_background = WindowBackdrop::Opaque,
                "transparent" => self.window_background = WindowBackdrop::Transparent,
                "blurred" => self.window_background = WindowBackdrop::Blurred,
                "mica" => self.window_background = WindowBackdrop::Mica,
                "mica-alt" => self.window_background = WindowBackdrop::MicaAlt,
                _ => valid = false,
            }
        }
        let allow_surface_alpha = self.window_background.is_translucent();
        let mut color = |target: &mut u32,
                         alpha_slot: Option<(&mut Option<u32>, bool)>,
                         value: &Option<String>,
                         under: u32|
         -> Option<Color> {
            let value = value.as_ref()?;
            match parse_color(value) {
                Some(parsed) => {
                    *target = parsed.over(under);
                    if let Some((slot, keep_alpha)) = alpha_slot {
                        *slot = (keep_alpha && parsed.alpha < 1.).then(|| parsed.rgba());
                    }
                    Some(parsed)
                }
                None => {
                    valid = false;
                    None
                }
            }
        };
        let surface = self.surface;
        let parsed_surface = color(
            &mut self.surface,
            Some((&mut self.alpha.surface, allow_surface_alpha)),
            &block.surface,
            surface,
        );
        let surface = self.surface;
        color(
            &mut self.raised,
            Some((&mut self.alpha.raised, allow_surface_alpha)),
            &block.raised,
            surface,
        );
        let raised = self.raised;
        color(
            &mut self.overlay,
            Some((&mut self.alpha.overlay, allow_surface_alpha)),
            &block.overlay,
            raised,
        );
        let overlay = self.overlay;
        color(&mut self.text, None, &block.text, surface);
        color(&mut self.secondary, None, &block.text_secondary, surface);
        color(&mut self.muted, None, &block.text_muted, surface);
        color(
            &mut self.border,
            Some((&mut self.alpha.border, true)),
            &block.border,
            surface,
        );
        color(
            &mut self.subtle_border,
            Some((&mut self.alpha.subtle_border, true)),
            &block.border_subtle,
            surface,
        );
        color(
            &mut self.active,
            Some((&mut self.alpha.active, true)),
            &block.active,
            raised,
        );
        color(
            &mut self.hover,
            Some((&mut self.alpha.hover, true)),
            &block.hover,
            raised,
        );
        color(&mut self.accent, None, &block.accent, surface);
        color(&mut self.danger, None, &block.danger, overlay);
        color(
            &mut self.danger_hover,
            Some((&mut self.alpha.danger_hover, true)),
            &block.danger_hover,
            overlay,
        );
        color(&mut self.success, None, &block.success, surface);
        color(&mut self.warning, None, &block.warning, surface);
        let mut translucent = |target: &mut u32, value: &Option<String>| {
            if let Some(value) = value {
                match parse_color(value) {
                    Some(color) => *target = color.rgba(),
                    None => valid = false,
                }
            }
        };
        translucent(&mut self.hover_overlay, &block.hover_overlay);
        translucent(&mut self.shadow, &block.shadow);
        if let Some(value) = &block.tab_style {
            match value.as_str() {
                "flat" => self.tab_style = TabStyle::Flat,
                "pill" => self.tab_style = TabStyle::Pill,
                "attached" => self.tab_style = TabStyle::Attached,
                _ => valid = false,
            }
        }
        let mut optional_rgba = |target: &mut Option<u32>, value: &Option<String>| {
            if let Some(value) = value {
                if value == "none" {
                    *target = None;
                } else {
                    match parse_color(value) {
                        Some(color) => *target = (color.alpha > 0.).then(|| color.rgba()),
                        None => valid = false,
                    }
                }
            }
        };
        optional_rgba(&mut self.card_border, &block.card_border);
        if block.tab_bar_border.is_some() {
            optional_rgba(&mut self.tab_bar_border, &block.tab_bar_border);
        } else if self.tab_style != TabStyle::Flat {
            self.tab_bar_border = Some(self.subtle_border_packed());
        }
        let mut length = |target: &mut f32, value: Option<f32>, min: f32, max: f32| {
            if let Some(value) = value {
                if value.is_finite() && (min..=max).contains(&value) {
                    *target = value;
                } else {
                    valid = false;
                }
            }
        };
        length(&mut self.tab_height, block.tab_height, 16., 64.);
        length(&mut self.tab_font_size, block.tab_font_size, 8., 24.);
        length(&mut self.radius, block.radius, 0., 24.);
        self.control_radius = self.radius;
        length(&mut self.control_radius, block.control_radius, 0., 24.);
        length(
            &mut self.terminal_line_height,
            block.terminal_line_height,
            1.,
            2.,
        );
        let mut title_height = 0.;
        let title_block = block.title_bar.as_ref();
        length(
            &mut title_height,
            title_block.and_then(|bar| bar.height),
            20.,
            64.,
        );
        let mut font_size = DEFAULT_FONT_SIZE;
        length(&mut font_size, block.font_size, 8., 24.);
        let font_size = block.font_size.map(|_| font_size);
        if allow_surface_alpha {
            self.terminal_opacity = parsed_surface
                .filter(|color| color.alpha < 1.)
                .map_or(1., |color| color.alpha);
        }
        if let Some(opacity) = block.terminal_opacity {
            if opacity.is_finite() && (0. ..=1.).contains(&opacity) {
                if allow_surface_alpha {
                    self.terminal_opacity = opacity;
                }
            } else {
                valid = false;
            }
        }
        let valid_pad = |value: f32| value.is_finite() && (0. ..=32.).contains(&value);
        match &block.terminal_padding {
            None => {}
            Some(Maybe::Keyword(keyword)) if keyword == "none" => {
                self.terminal_padding = TerminalPadding::default();
            }
            Some(Maybe::Value(TerminalPaddingBlock::Uniform(pad))) if valid_pad(*pad) => {
                self.terminal_padding = TerminalPadding { x: *pad, y: *pad };
            }
            Some(Maybe::Value(TerminalPaddingBlock::Axes { x, y }))
                if valid_pad(*x) && valid_pad(*y) =>
            {
                self.terminal_padding = TerminalPadding { x: *x, y: *y };
            }
            Some(_) => valid = false,
        }
        let bounded = |value: f32| value.is_finite() && (0. ..=8.).contains(&value);
        match &block.drag_over_border {
            None => {}
            Some(Maybe::Keyword(keyword)) if keyword == "none" => self.drag_over_border = None,
            Some(Maybe::Value(border)) if bounded(border.width) => {
                match parse_color(&border.color) {
                    Some(color) => {
                        self.drag_over_border =
                            (border.width > 0. && color.alpha > 0.).then(|| DragOverBorder {
                                width: border.width,
                                color: color.over(0),
                            })
                    }
                    None => valid = false,
                }
            }
            Some(_) => valid = false,
        }
        match &block.tab_accent {
            None => {}
            Some(Maybe::Keyword(keyword)) if keyword == "none" => self.tab_accent = None,
            Some(Maybe::Value(accent))
                if bounded(accent.thickness)
                    && matches!(accent.position.as_str(), "" | "top" | "bottom") =>
            {
                match parse_color(&accent.color) {
                    Some(color) => {
                        self.tab_accent =
                            (accent.thickness > 0. && color.alpha > 0.).then(|| TabAccent {
                                color: color.over(self.raised),
                                thickness: accent.thickness,
                                bottom: accent.position == "bottom",
                            })
                    }
                    None => valid = false,
                }
            }
            Some(_) => valid = false,
        }
        let active_text = block.active_text.as_ref().and_then(|value| {
            let color = parse_color(value).map(|color| color.over(self.active));
            valid &= color.is_some();
            color
        });
        let menu_hover = block.menu_hover.as_ref().and_then(|value| {
            let parsed = parse_color(value);
            valid &= parsed.is_some();
            if let Some(parsed) = parsed {
                self.alpha.menu_hover = (parsed.alpha < 1.).then(|| parsed.rgba());
                Some(parsed.over(self.overlay))
            } else {
                None
            }
        });
        if let Some(value) = &block.field {
            if let Some(parsed) = parse_color(value) {
                self.field = Some(parsed.over(self.surface));
                self.alpha.field = (parsed.alpha < 1.).then(|| parsed.rgba());
            } else {
                valid = false;
            }
        }
        match &block.bevel {
            None => {}
            Some(Maybe::Keyword(keyword)) if keyword == "none" => self.bevel = None,
            Some(Maybe::Value(bevel)) => {
                let color = |value: &str| parse_color(value).map(|color| color.over(self.surface));
                match (
                    color(&bevel.highlight),
                    color(&bevel.light),
                    color(&bevel.shadow),
                    color(&bevel.dark_shadow),
                ) {
                    (Some(highlight), Some(light), Some(shadow), Some(dark_shadow)) => {
                        self.bevel = Some(Bevel {
                            highlight,
                            light,
                            shadow,
                            dark_shadow,
                        })
                    }
                    _ => valid = false,
                }
            }
            Some(_) => valid = false,
        }
        if let Some(bar) = title_block {
            let raised = self.raised;
            let color = |value: &str| parse_color(value).map(|color| color.over(raised));
            let fill = |value: &FillBlock| match value {
                FillBlock::Color(value) => parse_color(value).map(|parsed| {
                    if allow_surface_alpha && parsed.alpha < 1. {
                        BarFill::Translucent(parsed.rgba())
                    } else {
                        BarFill::Solid(parsed.over(raised))
                    }
                }),
                FillBlock::Gradient { from, to } => color(from)
                    .zip(color(to))
                    .map(|(from, to)| BarFill::Gradient { from, to }),
            };
            // Each present value is taken alone, so one unsupported value
            // does not cost the theme the rest of its title bar.
            let mut take = |target: &mut dyn FnMut(), ok: bool| {
                if ok {
                    target()
                } else {
                    valid = false
                }
            };
            let theme = &mut self.title_bar;
            if let Some(value) = &bar.background {
                let fill = fill(value);
                take(&mut || theme.background = fill, fill.is_some());
            }
            if let Some(value) = &bar.inactive_background {
                let fill = fill(value);
                take(&mut || theme.inactive_background = fill, fill.is_some());
            }
            if let Some(value) = &bar.foreground {
                let color = color(value);
                take(&mut || theme.foreground = color, color.is_some());
            }
            if let Some(value) = &bar.inactive_foreground {
                let color = color(value);
                take(&mut || theme.inactive_foreground = color, color.is_some());
            }
            if let Some(value) = &bar.border {
                if value == "none" {
                    theme.border = None;
                } else {
                    let parsed = parse_color(value);
                    take(
                        &mut || {
                            theme.border = parsed.filter(|color| color.alpha > 0.).map(Color::rgba);
                        },
                        parsed.is_some(),
                    );
                }
            }
            if bar.height.is_some() && title_height > 0. {
                theme.height = Some(title_height);
            }
            if let Some(value) = &bar.align {
                let align = match value.as_str() {
                    "center" => Some(TitleAlign::Center),
                    "start" => Some(TitleAlign::Start),
                    _ => None,
                };
                take(
                    &mut || theme.align = align.unwrap_or_default(),
                    align.is_some(),
                );
            }
            if let Some(value) = &bar.weight {
                let weight = match value.as_str() {
                    "normal" => Some(FontWeight::NORMAL),
                    "medium" => Some(FontWeight::MEDIUM),
                    "semibold" => Some(FontWeight::SEMIBOLD),
                    "bold" => Some(FontWeight::BOLD),
                    _ => None,
                };
                take(&mut || theme.weight = weight, weight.is_some());
            }
            if let Some(value) = &bar.buttons {
                let buttons = match value.as_str() {
                    "plain" => Some(CaptionButtons::Plain),
                    "boxed" => Some(CaptionButtons::Boxed),
                    "wide" => Some(CaptionButtons::Wide),
                    _ => None,
                };
                take(
                    &mut || theme.buttons = buttons.unwrap_or_default(),
                    buttons.is_some(),
                );
            }
        }
        (
            font_size,
            block.font_family.as_deref(),
            (active_text, menu_hover),
            valid,
        )
    }

    /// Apply user backdrop, opacity, custom background image and blur overrides
    /// over the theme's own defaults.
    fn apply_backdrop_overrides(&mut self, selection: &ThemeSelection) {
        let requested_backdrop = match selection.window_backdrop {
            "opaque" => Some(WindowBackdrop::Opaque),
            "blurred" => Some(WindowBackdrop::Blurred),
            "mica" => Some(WindowBackdrop::Mica),
            "mica-alt" => Some(WindowBackdrop::MicaAlt),
            "transparent" => Some(WindowBackdrop::Transparent),
            "image" => Some(WindowBackdrop::Image),
            _ => None,
        };
        let explicit_opacity = (50..=100)
            .contains(&selection.background_opacity)
            .then_some(selection.background_opacity);

        if explicit_opacity == Some(100) {
            self.window_background = WindowBackdrop::Opaque;
        } else if let Some(backdrop) = requested_backdrop {
            self.window_background = backdrop;
        } else if explicit_opacity.is_some_and(|pct| pct < 100)
            && !self.window_background.is_translucent()
        {
            // Setting a translucent opacity on an opaque theme activates frosted glass automatically.
            self.window_background = WindowBackdrop::Blurred;
        }

        let translucify_bar = |fill: Option<BarFill>, alpha: f32| {
            fill.map(|fill| match fill {
                BarFill::Solid(color) => BarFill::Translucent(pack_rgba(color, alpha)),
                BarFill::Translucent(color) => BarFill::Translucent(pack_rgba(color >> 8, alpha)),
                gradient @ BarFill::Gradient { .. } => gradient,
            })
        };

        if !self.window_background.is_translucent() || explicit_opacity == Some(100) {
            self.solidify();
        } else {
            let apply_alpha = if let Some(pct) = explicit_opacity {
                Some(pct as f32 / 100.)
            } else if self.terminal_opacity >= 1. && self.alpha.surface.is_none() {
                // Opaque theme given a translucent backdrop with "Theme default" opacity.
                Some(if self.scheme == ColorScheme::Dark {
                    0.85
                } else {
                    0.88
                })
            } else {
                None
            };
            if let Some(base) = apply_alpha {
                let raised_alpha = (base + (1. - base) * 0.25).min(0.97);
                let overlay_alpha = (base + (1. - base) * 0.35).clamp(0.80, 0.96);
                self.terminal_opacity = base;
                self.alpha.surface = Some(pack_rgba(self.surface, base));
                self.alpha.raised = Some(pack_rgba(self.raised, raised_alpha));
                self.alpha.overlay = Some(pack_rgba(self.overlay, overlay_alpha));
                self.title_bar.background =
                    translucify_bar(self.title_bar.background, raised_alpha);
                self.title_bar.inactive_background =
                    translucify_bar(self.title_bar.inactive_background, raised_alpha);
            }
        }

        self.background_blur = BackgroundBlur::from_setting(selection.background_blur);
        let trimmed = selection.background_image.trim();
        self.background_image = (self.window_background == WindowBackdrop::Image
            && !trimmed.is_empty())
        .then(|| trimmed.to_owned());
    }

    /// Fill the window's areas without letting anything behind them through.
    fn solidify(&mut self) {
        let solid = |fill: Option<BarFill>| {
            fill.map(|fill| match fill {
                BarFill::Translucent(color) => BarFill::Solid(color >> 8),
                other => other,
            })
        };
        self.alpha.surface = None;
        self.alpha.raised = None;
        self.alpha.overlay = None;
        self.terminal_opacity = 1.;
        self.title_bar.background = solid(self.title_bar.background);
        self.title_bar.inactive_background = solid(self.title_bar.inactive_background);
    }

    /// Give the components the toolkit theme, with the chrome's font.
    pub fn apply_component_theme(&self, cx: &mut App) {
        Theme::change(
            match self.scheme {
                ColorScheme::Light => ThemeMode::Light,
                ColorScheme::Dark => ThemeMode::Dark,
            },
            None,
            cx,
        );
        Theme::update(cx, |theme| {
            if let Some(config) = &self.config {
                theme.apply_config(config);
                // A theme without highlight colors takes the toolkit's for
                // its mode, not those of the theme shown before.
                if config.highlight.is_none() {
                    theme.highlight_theme = if config.mode.is_dark() {
                        HighlightTheme::default_dark()
                    } else {
                        HighlightTheme::default_light()
                    };
                }
            }
            // A file that is edited looks like one that is shown. Its line numbers
            // stay opaque, since long lines scroll away below them.
            let mut highlight = (*theme.highlight_theme).clone();
            highlight.style.editor_gutter_background = Some(rgb(self.surface).into());
            highlight.style.editor_active_line = Some(rgba(self.hover_overlay).into());
            theme.highlight_theme = highlight.into();
            theme.font_family = self.font_family.clone().into();
            theme.font_size = px(16. * self.zoom.window_scale());
            theme.bevel = self.bevel.map(|bevel| gpui_kit::component::bevel::Bevel {
                highlight: rgb(bevel.highlight).into(),
                light: rgb(bevel.light).into(),
                shadow: rgb(bevel.shadow).into(),
                dark_shadow: rgb(bevel.dark_shadow).into(),
            });
            theme.field = self.field_bg().map(Into::into);
            if self.is_translucent() {
                theme.sidebar = self.raised_bg().into();
                theme.background = self.surface_bg().into();
                theme.popover = self.popover_bg().into();
            } else {
                theme.sidebar.a = 1.;
                theme.background.a = 1.;
                theme.popover.a = 1.;
            }
            // The chrome's corners bound the components' too.
            theme.radius = theme.radius.min(px(self.control_radius));
            theme.radius_lg = theme.radius_lg.min(px(self.radius));
        });
    }
}

/// The installed family terminals draw text in: the first installed family
/// of the setting, else of the theme's proposal; `None` for the bundled
/// terminal font. A set family that is not installed shows the bundled font
/// and is reported; a proposal that is not installed is passed over, as the
/// theme's own fonts are.
fn terminal_font(
    setting: &str,
    proposal: Option<&str>,
    available_fonts: &[String],
    ui_family: &str,
    problems: &mut Vec<String>,
) -> Option<String> {
    let choose = |families: &str| {
        // `monospace` names the bundled font, which the terminal draws
        // without a family of its own.
        choose_font(families, available_fonts, ui_family, TERMINAL_FONT_FAMILY)
    };
    let chosen = if setting.trim().is_empty() {
        proposal.and_then(choose)
    } else {
        let chosen = choose(setting);
        if chosen.is_none() {
            problems.push(
                "The terminal font is not installed; terminals show the bundled font.".to_owned(),
            );
        }
        chosen
    };
    chosen.filter(|family| family != TERMINAL_FONT_FAMILY)
}

/// The terminal palette of a selection: the one the server's rule chooses
/// for the UI theme's mode (the named palette, else the one named for the
/// mode), looked up in the catalog; else the palette with the UI theme's
/// name; else the default palette of that mode.
fn terminal_palette<'a>(
    selection: &ThemeSelection,
    theme: &UiTheme,
    catalog: &'a ThemeCatalog,
    problems: &mut Vec<String>,
) -> Option<&'a TerminalPalette> {
    terminal_palette_name(
        selection.terminal_theme,
        selection.terminal_theme_dark,
        selection.terminal_theme_light,
        theme.scheme,
    )
    .and_then(|name| {
        let palette = catalog.palette(name);
        if palette.is_none() {
            problems.push(format!(
                "Terminal palette “{name}” is unavailable; the theme's palette is shown."
            ));
        }
        palette
    })
    .or_else(|| catalog.palette_for_theme(&theme.id))
    .or_else(|| catalog.default_palette(theme.scheme))
}

/// A toolkit color as `0xRRGGBB`, composed over `under` where it is translucent.
fn solid(color: Hsla, under: u32) -> u32 {
    let color = Rgba::from(color);
    Color {
        rgb: [color.r * 255., color.g * 255., color.b * 255.],
        alpha: color.a,
    }
    .over(under)
}

/// `amount` of the way from `from` to `to`, per channel.
pub(crate) fn mix(from: u32, to: u32, amount: f32) -> u32 {
    let mut packed = 0;
    for shift in [16, 8, 0] {
        let a = ((from >> shift) & 255) as f32;
        let b = ((to >> shift) & 255) as f32;
        packed |= ((a + (b - a) * amount).round() as u32) << shift;
    }
    packed
}

/// Packs `0xRRGGBB` and an alpha in `0.0..=1.0` into `0xRRGGBBAA`.
fn pack_rgba(rgb: u32, alpha: f32) -> u32 {
    let a = (alpha.clamp(0., 1.) * 255.).round() as u32;
    ((rgb & 0x00ff_ffff) << 8) | (a & 0xff)
}

fn blend(background: Hsla, foreground: Hsla, amount: f32) -> Hsla {
    let a = Rgba::from(background);
    let b = Rgba::from(foreground);
    Rgba {
        r: a.r + (b.r - a.r) * amount,
        g: a.g + (b.g - a.g) * amount,
        b: a.b + (b.b - a.b) * amount,
        a: 1.,
    }
    .into()
}

fn luminance(color: Hsla) -> f32 {
    let color = Rgba::from(color);
    let linear = |value: f32| {
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
}

fn contrast(a: Hsla, b: Hsla) -> f32 {
    let a = luminance(a);
    let b = luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn readable_text(requested: Hsla, background: Hsla) -> Hsla {
    if contrast(requested, background) >= 4.5 {
        return requested;
    }
    let black = rgb(0).into();
    let white = rgb(0xffffff).into();
    let target = if contrast(black, background) >= contrast(white, background) {
        black
    } else {
        white
    };
    // Preserve the intended hierarchy and hue: move only as far as needed,
    // rather than turning every subdued label into pure white or black.
    let mut low = 0.;
    let mut high = 1.;
    for _ in 0..12 {
        let middle = (low + high) * 0.5;
        if contrast(blend(requested, target, middle), background) >= 4.6 {
            high = middle;
        } else {
            low = middle;
        }
    }
    blend(requested, target, high)
}

/// The text of a highlighted entry: `text` where it can be read on
/// `background`, else black or white, whichever reads better. A highlight is
/// a statement, so its text does not stop at the first readable grey; a
/// theme whose text is merely soft on its highlight keeps it.
fn text_on(text: u32, background: u32) -> u32 {
    let on = |color: u32| contrast(rgb(color).into(), rgb(background).into());
    if on(text) >= 3. {
        text
    } else if on(0) >= on(0xffffff) {
        0
    } else {
        0xffffff
    }
}

fn readable_rgb(requested: u32, background: u32) -> u32 {
    u32::from(Rgba::from(readable_text(
        rgb(requested).into(),
        rgb(background).into(),
    ))) >> 8
}

#[derive(Clone, Copy, Debug)]
struct Color {
    rgb: [f32; 3],
    alpha: f32,
}

impl Color {
    /// This color as `0xRRGGBBAA`, keeping its alpha.
    fn rgba(self) -> u32 {
        let channel = |value: f32| (value.clamp(0., 255.).round() as u32) & 255;
        let [r, g, b] = self.rgb;
        (channel(r) << 24) | (channel(g) << 16) | (channel(b) << 8) | channel(self.alpha * 255.)
    }

    fn over(self, background: u32) -> u32 {
        let mut packed = 0;
        for (channel, shift) in self.rgb.into_iter().zip([16, 8, 0]) {
            let base = ((background >> shift) & 255) as f32;
            let mixed = (channel * self.alpha + base * (1. - self.alpha)).round() as u32;
            packed |= mixed << shift;
        }
        packed
    }
}

// A deliberately small CSS subset. Reject unsupported expressions rather than
// passing strings into an engine API or pretending to interpret arbitrary CSS.
fn parse_color(value: &str) -> Option<Color> {
    if value.len() > 128 || !value.is_ascii() {
        return None;
    }
    let value = value.trim();
    if value.eq_ignore_ascii_case("transparent") {
        return Some(Color {
            rgb: [0.; 3],
            alpha: 0.,
        });
    }
    if let Some(hex) = value.strip_prefix('#') {
        let mut rgba = [255_u8; 4];
        match hex.len() {
            3 | 4 => {
                for (target, byte) in rgba.iter_mut().zip(hex.bytes()) {
                    *target = char::from(byte).to_digit(16)? as u8 * 17;
                }
            }
            6 | 8 => {
                for (index, target) in rgba.iter_mut().take(hex.len() / 2).enumerate() {
                    *target = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
                }
            }
            _ => return None,
        }
        return Some(Color {
            rgb: [rgba[0] as f32, rgba[1] as f32, rgba[2] as f32],
            alpha: rgba[3] as f32 / 255.,
        });
    }
    let (components, has_alpha) = if let Some(inner) = value.strip_prefix("rgba(") {
        (inner.strip_suffix(')')?, true)
    } else {
        (value.strip_prefix("rgb(")?.strip_suffix(')')?, false)
    };
    let mut components = components.split(',');
    let mut rgb = [0.; 3];
    for target in &mut rgb {
        *target = bounded_number(components.next()?, 255.)?;
    }
    let alpha = if has_alpha {
        bounded_number(components.next()?, 1.)?
    } else {
        1.
    };
    if components.next().is_some() {
        return None;
    }
    Some(Color { rgb, alpha })
}

fn bounded_number(value: &str, max: f32) -> Option<f32> {
    let value: f32 = value.trim().parse().ok()?;
    (value.is_finite() && (0. ..=max).contains(&value)).then_some(value)
}

fn choose_font(
    value: &str,
    available: &[String],
    ui_family: &str,
    mono_family: &str,
) -> Option<String> {
    if value.len() > 4096 {
        return None;
    }
    // Match a bounded CSS family list, including quoted family names. Escapes,
    // embedded commas and CSS expressions are outside this native subset.
    for part in value.split(',').take(32) {
        let part = part.trim();
        let family = if part.starts_with('"') || part.starts_with('\'') {
            let quote = part.as_bytes()[0] as char;
            part.strip_prefix(quote)?.strip_suffix(quote)?
        } else {
            part
        };
        if family.is_empty() || family.len() > 256 || family.contains(['"', '\'', '\\']) {
            continue;
        }
        match family.to_ascii_lowercase().as_str() {
            "system-ui" | "-apple-system" | "sans-serif" => return Some(ui_family.into()),
            "monospace" | "ui-monospace" => return Some(mono_family.into()),
            _ => {
                if let Some(name) = available
                    .iter()
                    .find(|name| name.eq_ignore_ascii_case(family))
                {
                    return Some(name.clone());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(ui_theme: &str) -> ThemeSelection<'_> {
        ThemeSelection {
            ui_theme,
            os_scheme: ColorScheme::Dark,
            terminal_theme: "default",
            terminal_theme_dark: "default",
            terminal_theme_light: "default",
            font_size: 0,
            font_family: "",
            terminal_font_family: "",
            terminal_font_size: 14,
            window_backdrop: "theme",
            background_opacity: 0,
            background_image: "",
            background_blur: "medium",
        }
    }
    fn resolve(selection: &ThemeSelection, catalog: &ThemeCatalog) -> NativeAppearance {
        NativeAppearance::resolve(selection, catalog, &[], "UI", "Mono")
    }

    /// settings, Native Appearance Choices Before Confirmation: choices
    /// resolve in place of the snapshot's values as confirmed ones do, for
    /// the snapshot's OS preference; a choice of another field changes
    /// nothing.
    #[cfg(feature = "ui-test-support")]
    #[test]
    fn choices_resolve_in_place_of_the_snapshots_values() {
        use splitty_client_core::appearance::test_support::settings_snapshot_for_scheme;
        let catalog = ThemeCatalog::load(None);
        let snapshot = settings_snapshot_for_scheme(
            uuid::Uuid::nil(),
            1,
            ColorScheme::Light,
            serde_json::json!({"fontSize": 14}),
            serde_json::json!({}),
        );
        let shown = |choices: &Choices| {
            NativeAppearance::from_snapshot(&snapshot, choices, &catalog, &[], "UI", "Mono")
        };
        let confirmed = shown(&Choices::new());
        assert_eq!(confirmed.scheme, ColorScheme::Dark, "a fixed dark theme");
        let palette = catalog
            .palettes()
            .iter()
            .find(|palette| palette.name == "Campbell")
            .expect("a bundled palette");
        let text = |value: &str| SettingsValue::Text(value.into());
        let chosen = shown(&Choices::from([
            (SettingsField::ThemeMode, text("auto")),
            (SettingsField::ThemeLight, text("splitty-salon-light")),
            (SettingsField::TerminalTheme, text(&palette.id)),
            (SettingsField::FontSize, SettingsValue::Number(16.)),
            (SettingsField::TerminalFontSize, SettingsValue::Number(18.)),
            (SettingsField::Zoom, SettingsValue::Number(2.)),
            (SettingsField::TitleBarStyle, text("system")),
        ]));
        let expected = resolve(
            &ThemeSelection {
                os_scheme: ColorScheme::Light,
                terminal_theme: &palette.id,
                font_size: 16,
                terminal_font_size: 18,
                ..selection("splitty-salon-light")
            },
            &catalog,
        );
        assert_eq!(
            (
                chosen.scheme,
                chosen.surface,
                chosen.terminal,
                chosen.font_size,
                chosen.terminal_font_size
            ),
            (
                ColorScheme::Light,
                expected.surface,
                palette.colors,
                16.,
                18.
            )
        );
        assert_eq!(
            (chosen.zoom, chosen.title_bar_style),
            (confirmed.zoom, confirmed.title_bar_style)
        );
    }

    #[test]
    fn subdued_text_gains_readability_without_overtaking_primary_text() {
        let background = rgb(0x10151c).into();
        let primary = rgb(0xd9e2ef).into();
        let subdued = readable_text(rgb(0x6b6b6b).into(), background);
        assert!(contrast(subdued, background) >= 4.5);
        assert!(luminance(subdued) < luminance(primary));
        assert_eq!(readable_text(primary, background), primary);
        let packed: Hsla = rgb(readable_rgb(0x6b6b6b, 0x10151c)).into();
        assert!(contrast(packed, background) >= 4.5);
    }

    #[test]
    fn supported_colors_compose_alpha_against_the_actual_background() {
        assert_eq!(parse_color("#abc").unwrap().over(0), 0xaabbcc);
        assert_eq!(parse_color("#abcd").unwrap().over(0), 0x93a2b1);
        assert_eq!(parse_color("#123456").unwrap().over(0), 0x123456);
        assert_eq!(parse_color("#ffffff80").unwrap().over(0), 0x808080);
        assert_eq!(
            parse_color("rgba(255, 0, 0, 0.5)").unwrap().over(0x0000ff),
            0x800080
        );
        assert_eq!(parse_color("rgb(12, 34, 56)").unwrap().over(0), 0x0c2238);
        assert_eq!(
            parse_color(" transparent ").unwrap().over(0xabcdef),
            0xabcdef
        );
    }

    #[test]
    fn malformed_or_unbounded_colors_do_not_reach_native_rendering() {
        for value in [
            "#12",
            "#界界",
            "#12345g",
            "red",
            "var(--red)",
            "rgb(256,0,0)",
            "rgb(-1,0,0)",
            "rgb(NaN,0,0)",
            "rgba(0,0,0,inf)",
            "rgba(0,0,0,1.1)",
            "rgb(1,2,3,4)",
            "rgb(1 2 3)",
        ] {
            assert!(parse_color(value).is_none(), "{value}");
        }
        assert!(parse_color(&" ".repeat(129)).is_none());
    }

    #[test]
    fn the_default_theme_keeps_its_chrome_and_terminal_colors() {
        let catalog = ThemeCatalog::load(None);
        let dark = resolve(&selection(catalog::DEFAULT_DARK), &catalog);
        assert_eq!(dark.notice, None);
        assert_eq!(dark.scheme, ColorScheme::Dark);
        assert_eq!(dark.window_background, WindowBackdrop::Blurred);
        assert!(dark.is_translucent());
        assert_eq!(
            (dark.text, dark.secondary, dark.muted, dark.accent),
            (0xeef0f4, 0x9da2ae, 0x6c7280, 0x82aaff)
        );
        assert_eq!((dark.hover_overlay, dark.shadow), (0xffffff14, 0x00000099));
        assert_eq!(
            (
                dark.tab_height,
                dark.tab_font_size,
                dark.radius,
                dark.control_radius
            ),
            (36., 12., 12., 7.)
        );
        assert_eq!((dark.tab_accent, dark.drag_over_border), (None, None));
        assert_eq!((dark.font_size, dark.font_family.as_str()), (12.5, "UI"));
        assert_eq!(dark.terminal.background, 0x18191c);
        assert_eq!(dark.terminal.ansi[4], 0x82aaff);
        assert_eq!(
            (dark.selection_background, dark.selection_foreground),
            (0x3a4252, 0xf4f6fa)
        );
        let light = resolve(&selection(catalog::DEFAULT_LIGHT), &catalog);
        assert_eq!(
            (light.notice.as_deref(), light.scheme),
            (None, ColorScheme::Light)
        );
        assert!(luminance(rgb(light.surface).into()) > luminance(rgb(light.text).into()));
        assert!(luminance(rgb(light.terminal.background).into()) > 0.5);
    }

    /// settings, Native Appearance Before The Local Service Answers.
    #[test]
    fn a_remembered_selection_resolves_as_the_settings_it_was_taken_from() {
        let catalog = ThemeCatalog::load(None);
        let mut remembered = RememberedAppearance {
            interface_style: "theme".into(),
            window_decoration: "system".into(),
            window_buttons: "all".into(),
            title_bar_style: "theme".into(),
            theme_mode: "auto".into(),
            theme: "splitty-glass".into(),
            theme_dark: "splitty-glass".into(),
            theme_light: "splitty-glass-light".into(),
            window_backdrop: "theme".into(),
            background_opacity: 0,
            background_image: String::new(),
            background_blur: "medium".into(),
            font_size: 15,
            font_family: String::new(),
            zoom: 1.25,
            zoom_scope: "window".into(),
            terminal_theme: "default".into(),
            terminal_theme_dark: "default".into(),
            terminal_theme_light: "default".into(),
            terminal_font_family: String::new(),
            terminal_font_size: 14,
        };
        let shown = |remembered: &RememberedAppearance, scheme| {
            NativeAppearance::from_remembered(remembered, scheme, &catalog, &[], "UI", "Mono")
        };
        // The terminal font starts as the settings it was taken from choose it.
        let fonts = ["Fira Code".to_owned()];
        let chosen = RememberedAppearance {
            terminal_font_family: "Fira Code".into(),
            terminal_font_size: 16,
            ..remembered.clone()
        };
        let terminal = NativeAppearance::from_remembered(
            &chosen,
            ColorScheme::Dark,
            &catalog,
            &fonts,
            "UI",
            "Mono",
        );
        assert_eq!(
            (
                terminal.terminal_font.as_deref(),
                terminal.terminal_font_size
            ),
            (Some("Fira Code"), 16.)
        );
        let original = remembered.clone();
        remembered.interface_style = "system".into();
        let system = shown(&remembered, ColorScheme::Light);
        assert!(system.system_style);
        assert_eq!(system.scheme, ColorScheme::Light);
        assert_eq!(
            system.surface,
            resolve(&selection("adwaita-light"), &catalog).surface
        );
        remembered.interface_style = "theme".into();
        assert_eq!(remembered, original);
        let light = shown(&remembered, ColorScheme::Light);
        let expected = resolve(
            &ThemeSelection {
                os_scheme: ColorScheme::Light,
                font_size: 15,
                ..selection("splitty-glass-light")
            },
            &catalog,
        );
        assert_eq!(
            (light.notice.as_deref(), light.scheme),
            (None, ColorScheme::Light)
        );
        assert_eq!(
            (
                light.surface,
                light.text,
                light.font_size,
                light.terminal.background
            ),
            (
                expected.surface,
                expected.text,
                15.,
                expected.terminal.background
            )
        );
        assert_eq!(
            (light.zoom.level(), light.zoom.window_scale()),
            (1.25, 1.25)
        );
        assert_eq!(
            shown(&remembered, ColorScheme::Dark).scheme,
            ColorScheme::Dark
        );

        // A level the built-in steps do not hold waits for the service's.
        remembered.zoom = 40.;
        remembered.zoom_scope = "terminals".into();
        let zoom = shown(&remembered, ColorScheme::Dark).zoom;
        assert_eq!((zoom.level(), zoom.window_scale()), (1., 1.));
        // A theme that is gone shows the default one of the preference.
        remembered.theme_light = "removed-theme".into();
        let missing = shown(&remembered, ColorScheme::Light);
        assert_eq!(missing.scheme, ColorScheme::Light);
        assert!(missing.notice.is_some());
    }

    #[test]
    fn every_bundled_theme_resolves_with_readable_chrome_and_a_palette_of_its_mode() {
        let catalog = ThemeCatalog::load(None);
        for theme in catalog.ui_themes() {
            let shown = resolve(&selection(&theme.id), &catalog);
            assert_eq!(shown.notice, None, "{}", theme.id);
            assert_eq!(shown.scheme, theme.scheme, "{}", theme.id);
            assert!(
                contrast(rgb(shown.text).into(), rgb(shown.surface).into()) >= 4.5,
                "{}",
                theme.id
            );
            let terminal_dark = luminance(rgb(shown.terminal.background).into())
                < luminance(rgb(shown.terminal.foreground).into());
            // The classic theme keeps the black console of its era under a
            // light interface; every other theme's palette has its mode.
            assert_eq!(
                terminal_dark,
                theme.scheme == ColorScheme::Dark || theme.id == "windows-classic",
                "{}",
                theme.id
            );
        }
        // A third-party theme derives its chrome from the toolkit colors and
        // takes the terminal palette of its own name.
        let mocha = resolve(&selection("catppuccin-mocha"), &catalog);
        assert_eq!(mocha.terminal.background, 0x1e1e2e);
        assert_ne!(mocha.surface, NativeAppearance::fallback("UI").surface);
        assert_eq!((mocha.tab_height, mocha.font_size), (32., 12.));
        // Names that differ only in their separators still pair.
        let tokyo = resolve(&selection("tokyo-night"), &catalog);
        assert_eq!(
            tokyo.terminal.background,
            catalog.palette("tokyonight").unwrap().colors.background
        );
        for theme in catalog.ui_themes() {
            let shown = resolve(&selection(&theme.id), &catalog);
            assert!(
                contrast(rgb(shown.active).into(), rgb(shown.raised).into()) >= 1.08,
                "{}",
                theme.id
            );
        }
    }

    #[test]
    fn the_terminal_palette_follows_the_setting_then_the_mode_pair_then_the_theme() {
        let catalog = ThemeCatalog::load(None);
        let background = |selection: &ThemeSelection| {
            let shown = resolve(selection, &catalog);
            (shown.terminal.background, shown.notice)
        };
        let of = |id: &str| catalog.palette(id).unwrap().colors.background;
        let mut chosen = selection("splitty-glass");
        chosen.terminal_theme_dark = "catppuccin-mocha";
        chosen.terminal_theme_light = "catppuccin-latte";
        assert_eq!(background(&chosen), (of("catppuccin-mocha"), None));
        chosen.ui_theme = "splitty-glass-light";
        assert_eq!(background(&chosen), (of("catppuccin-latte"), None));
        chosen.terminal_theme = "nord";
        assert_eq!(background(&chosen), (of("nord"), None));
        // An unavailable palette shows the theme's and says so.
        chosen.terminal_theme = "no-such-palette";
        let (shown, notice) = background(&chosen);
        assert_eq!(shown, of("splitty-glass-light"));
        assert!(notice.unwrap().contains("no-such-palette"));
        // A theme without a palette of its name takes the default of its mode.
        let unpaired = catalog
            .ui_themes()
            .iter()
            .find(|theme| {
                catalog.palette(&theme.id).is_none() && theme.scheme == ColorScheme::Light
            })
            .expect("a bundled light theme without a palette of its name");
        assert_eq!(
            background(&selection(&unpaired.id)),
            (of(catalog::DEFAULT_LIGHT), None)
        );
    }

    #[test]
    fn an_unavailable_theme_shows_the_default_of_the_system_mode_and_says_so() {
        let catalog = ThemeCatalog::load(None);
        let mut missing = selection("no-such-theme");
        missing.os_scheme = ColorScheme::Light;
        let shown = resolve(&missing, &catalog);
        assert_eq!(shown.scheme, ColorScheme::Light);
        assert_eq!(
            shown.surface,
            resolve(&selection(catalog::DEFAULT_LIGHT), &catalog).surface
        );
        assert!(shown.notice.unwrap().contains("no-such-theme"));
    }

    #[test]
    fn the_splitty_block_overrides_derived_chrome_within_bounds() {
        let block: ChromeBlock = serde_json::from_value(serde_json::json!({
            "surface": "#101010", "raised": "#ffffff80", "hover-overlay": "#00000020",
            "tab-height": 28, "tab-font-size": 11, "radius": 0, "font-size": 14,
            "font-family": "monospace",
            "tab-accent": {"color": "#ff0000", "thickness": 2, "position": "bottom"},
            "drag-over-border": {"width": 1, "color": "#00ff00"},
        }))
        .unwrap();
        let mut shown = NativeAppearance::fallback("UI");
        assert_eq!(
            shown.apply_block(&block),
            (Some(14.), Some("monospace"), (None, None), true)
        );
        // Controls follow the panel radius until the theme sets their own.
        assert_eq!((shown.control_radius, shown.corner(6.)), (0., 0.));
        assert_eq!((shown.surface, shown.raised), (0x101010, 0x888888));
        assert_eq!(shown.hover_overlay, 0x00000020);
        assert_eq!(
            (shown.tab_height, shown.tab_font_size, shown.radius),
            (28., 11., 0.)
        );
        assert_eq!(
            shown.tab_accent,
            Some(TabAccent {
                color: 0xff0000,
                thickness: 2.,
                bottom: true
            })
        );
        assert_eq!(
            shown.drag_over_border,
            Some(DragOverBorder {
                width: 1.,
                color: 0x00ff00
            })
        );

        let unsupported: ChromeBlock = serde_json::from_value(serde_json::json!({
            "surface": "var(--red)", "tab-height": 200, "font-size": 2,
            "tab-accent": "dotted", "drag-over-border": {"width": 40, "color": "#fff"},
            "accent": "#123456",
        }))
        .unwrap();
        let derived = NativeAppearance::fallback("UI");
        let mut shown = derived.clone();
        assert_eq!(
            shown.apply_block(&unsupported),
            (Some(DEFAULT_FONT_SIZE), None, (None, None), false)
        );
        assert_eq!(
            (
                shown.surface,
                shown.tab_height,
                shown.tab_accent,
                shown.drag_over_border
            ),
            (derived.surface, derived.tab_height, None, None)
        );
        assert_eq!(shown.accent, 0x123456);
    }

    /// settings, Native Theme Catalog: the shape tokens.
    #[test]
    fn the_splitty_block_gives_a_theme_its_edges_corners_and_title_bar() {
        let block: ChromeBlock = serde_json::from_value(serde_json::json!({
            "surface": "#c0c0c0", "raised": "#c0c0c0", "active": "#000080",
            "active-text": "#ffffff", "menu-hover": "#000080", "field": "#ffffff", "radius": 8,
            "control-radius": 4,
            "bevel": {"highlight": "#ffffff", "light": "#dfdfdf",
                      "shadow": "#808080", "dark-shadow": "#000000"},
            "title-bar": {
                "background": {"from": "#000080", "to": "#1084d0"},
                "foreground": "#ffffff",
                "inactive-background": "#808080",
                "inactive-foreground": "#c0c0c0",
                "height": 22, "align": "start", "weight": "bold", "buttons": "boxed",
            },
        }))
        .unwrap();
        let mut shown = NativeAppearance::fallback("UI");
        assert_eq!(
            shown.apply_block(&block),
            (None, None, (Some(0xffffff), Some(0x000080)), true)
        );
        assert_eq!(
            shown.bevel,
            Some(Bevel {
                highlight: 0xffffff,
                light: 0xdfdfdf,
                shadow: 0x808080,
                dark_shadow: 0x000000
            })
        );
        assert_eq!((shown.radius, shown.control_radius), (8., 4.));
        assert_eq!(shown.field, Some(0xffffff));
        assert_eq!((shown.corner(6.), shown.corner(3.)), (4., 3.));
        assert_eq!(
            shown.title_bar,
            TitleBarTheme {
                background: Some(BarFill::Gradient {
                    from: 0x000080,
                    to: 0x1084d0
                }),
                foreground: Some(0xffffff),
                inactive_background: Some(BarFill::Solid(0x808080)),
                inactive_foreground: Some(0xc0c0c0),
                border: None,
                height: Some(22.),
                align: TitleAlign::Start,
                weight: Some(FontWeight::BOLD),
                buttons: CaptionButtons::Boxed,
            }
        );

        // An unsupported value costs only itself.
        let partly: ChromeBlock = serde_json::from_value(serde_json::json!({
            "control-radius": 99, "active-text": "navy", "bevel": {
                "highlight": "#fff", "light": "#ddd", "shadow": "gray", "dark-shadow": "#000"},
            "title-bar": {"background": {"from": "#000080", "to": "blue"}, "foreground": "#fff",
                          "height": 4, "align": "right", "weight": "black", "buttons": "wide"},
        }))
        .unwrap();
        let mut shown = NativeAppearance::fallback("UI");
        assert_eq!(
            shown.apply_block(&partly),
            (None, None, (None, None), false)
        );
        assert_eq!((shown.bevel, shown.control_radius), (None, 8.));
        assert_eq!(
            shown.title_bar,
            TitleBarTheme {
                foreground: Some(0xffffff),
                buttons: CaptionButtons::Wide,
                ..TitleBarTheme::default()
            }
        );
        let none: ChromeBlock =
            serde_json::from_value(serde_json::json!({"bevel": "none"})).unwrap();
        assert!(shown.apply_block(&none).3);
    }

    /// The bundled themes that take their shape from the tokens: one with
    /// 3D edges and square corners, one with two corner sizes.
    #[test]
    fn the_windows_themes_resolve_with_their_shapes_and_palettes() {
        let catalog = ThemeCatalog::load(None);
        let classic = resolve(&selection("windows-classic"), &catalog);
        assert_eq!(classic.notice, None);
        assert_eq!(classic.scheme, ColorScheme::Light);
        assert_eq!(
            classic.bevel,
            Some(Bevel {
                highlight: 0xffffff,
                light: 0xdfdfdf,
                shadow: 0x808080,
                dark_shadow: 0x000000
            })
        );
        assert_eq!(
            (classic.radius, classic.control_radius, classic.corner(6.)),
            (0., 0., 0.)
        );
        assert_eq!(
            (classic.active, classic.active_text, classic.field),
            (0x000080, 0xffffff, Some(0xffffff))
        );
        assert_eq!(
            (classic.menu_hover, classic.menu_hover_text),
            (0x000080, 0xffffff)
        );
        assert_eq!(
            (classic.title_bar.buttons, classic.title_bar.align),
            (CaptionButtons::Boxed, TitleAlign::Start)
        );
        assert_eq!(
            classic.title_bar.background,
            Some(BarFill::Gradient {
                from: 0x000080,
                to: 0x1084d0
            })
        );
        // The classic console under a light interface.
        assert_eq!(
            (classic.terminal.background, classic.terminal.foreground),
            (0x000000, 0xaaaaaa)
        );
        for (id, scheme) in [
            ("windows-11-dark", ColorScheme::Dark),
            ("windows-11-light", ColorScheme::Light),
        ] {
            let shown = resolve(&selection(id), &catalog);
            assert_eq!(
                (shown.notice.as_deref(), shown.scheme),
                (None, scheme),
                "{id}"
            );
            assert_eq!(
                (shown.bevel, shown.radius, shown.control_radius),
                (None, 8., 4.)
            );
            assert_eq!(
                (shown.title_bar.buttons, shown.title_bar.align),
                (CaptionButtons::Wide, TitleAlign::Center)
            );
            let text: Hsla = rgb(shown.text).into();
            assert!(contrast(text, rgb(shown.surface).into()) >= 7., "{id}");
            assert!(contrast(text, rgb(shown.active).into()) >= 7., "{id}");
        }
        // Windows 11 Dark uses its own dark console palette; the light theme
        // takes the default light palette.
        let dark = resolve(&selection("windows-11-dark"), &catalog).terminal;
        assert_eq!(dark.background, 0x141414);
        assert_eq!(dark.foreground, 0xe8e8e8);
        assert_eq!(dark.ansi[1], 0xe05050);
        assert_eq!(
            resolve(&selection("windows-11-light"), &catalog)
                .terminal
                .background,
            catalog
                .default_palette(ColorScheme::Light)
                .unwrap()
                .colors
                .background
        );
    }

    // In-process: the toolkit's components draw from its own theme, so the
    // shape tokens have to arrive there and leave with the theme.
    #[cfg(feature = "ui-test-support")]
    #[test]
    fn the_component_theme_takes_the_bevel_and_field_and_drops_them_again() {
        use gpui_kit::component::ActiveTheme as _;
        let app = gpui_kit::TestAppContext::single();
        app.update(gpui_kit::init);
        let catalog = ThemeCatalog::load(None);
        app.update(|cx| {
            resolve(&selection("windows-classic"), &catalog).apply_component_theme(cx);
            let theme = cx.theme();
            let bevel = theme.bevel.expect("the classic theme's bevel");
            assert_eq!(bevel.highlight, rgb(0xffffff).into());
            assert_eq!(bevel.dark_shadow, rgb(0x000000).into());
            assert_eq!(theme.field, Some(rgb(0xffffff).into()));
            assert_eq!(theme.input_background(), rgb(0xffffff).into());
            assert_eq!(f32::from(theme.radius), 0.);
            assert_eq!(f32::from(theme.radius_lg), 0.);

            resolve(&selection("windows-11-dark"), &catalog).apply_component_theme(cx);
            let theme = cx.theme();
            assert_eq!(
                (f32::from(theme.radius), f32::from(theme.radius_lg)),
                (4., 8.)
            );

            resolve(&selection("splitty-salon"), &catalog).apply_component_theme(cx);
            let theme = cx.theme();
            assert!(theme.bevel.is_none());
            assert_eq!(theme.field, None);
        });
    }

    #[test]
    fn text_on_a_selected_entry_is_readable_without_a_token() {
        let catalog = ThemeCatalog::load(None);
        let dark = resolve(&selection("splitty-salon"), &catalog);
        // A theme whose text already reads on `active` keeps it.
        assert_eq!(dark.active_text, dark.text);
        assert_eq!(
            (dark.menu_hover, dark.menu_hover_text),
            (dark.hover, dark.text)
        );
        // A theme whose own text is the selection's text keeps its subdued
        // colors on selected entries and highlighted menu rows.
        assert_eq!(dark.on_active(dark.muted), dark.muted);
        assert_eq!(dark.on_menu_hover(dark.muted), dark.muted);
        // Where selection has its own text color, subdued text stays where
        // it reads and is lifted where it does not.
        let mut navy = dark.clone();
        (navy.active, navy.active_text) = (0x000080, 0xffffff);
        (navy.menu_hover, navy.menu_hover_text) = (0x000080, 0xffffff);
        assert_eq!(navy.on_active(0xc0c0c0), 0xc0c0c0);
        let lifted: Hsla = rgb(navy.on_active(0x404040)).into();
        assert!(contrast(lifted, rgb(0x000080).into()) >= 3.);
        assert_eq!(navy.on_menu_hover(0x404040), navy.on_active(0x404040));
        // A mark in the color of the selection itself stays in sight.
        let (mark, yellow): (Hsla, Hsla) = (rgb(0x000080).into(), rgb(0xffff00).into());
        assert!(contrast(navy.mark_on_active(mark), mark) >= 3.);
        assert_eq!(navy.mark_on_active(yellow), yellow);
        // Every theme that shipped before the shape tokens keeps its text on
        // selected entries and highlighted rows.
        for theme in catalog.ui_themes() {
            if theme.id.starts_with("windows-") {
                continue;
            }
            let shown = resolve(&selection(&theme.id), &catalog);
            if theme.id.starts_with("splitty-") || theme.id.starts_with("adwaita-") {
                assert_eq!(shown.active_text, shown.text, "{}", theme.id);
                assert_eq!(shown.menu_hover_text, shown.text, "{}", theme.id);
            }
        }
        // Text that does not read on the highlight turns black or white.
        assert_eq!(text_on(0x000000, 0x000080), 0xffffff);
        assert_eq!(text_on(0xf0f0f0, 0xffe000), 0x000000);
        assert_eq!(text_on(0x101010, 0xd0d0d0), 0x101010);
        // Soft but readable text is kept.
        assert_eq!(text_on(0x82a070, 0x113a11), 0x82a070);
    }

    #[test]
    fn fonts_come_from_the_setting_then_the_theme_and_must_be_installed() {
        let catalog = ThemeCatalog::load(None);
        let fonts = ["Inter".to_owned(), "JetBrains Mono".to_owned()];
        let show = |selection: &ThemeSelection| {
            NativeAppearance::resolve(selection, &catalog, &fonts, "UI", "Mono")
        };
        let mut chosen = selection("splitty-salon");
        chosen.font_size = 16;
        chosen.font_family = "'Missing Font', inter, sans-serif";
        let shown = show(&chosen);
        assert_eq!(
            (shown.font_size, shown.font_family.as_str()),
            (16., "Inter")
        );
        chosen.font_family = "ui-monospace";
        assert_eq!(show(&chosen).font_family, "Mono");
        chosen.font_size = 99;
        chosen.font_family = "Missing Font";
        let shown = show(&chosen);
        assert_eq!((shown.font_size, shown.font_family.as_str()), (12., "UI"));
        assert!(shown.notice.unwrap().contains("font"));
    }

    /// settings, Native Terminal Font Choice: the setting, else the theme's
    /// proposal, else the bundled font; only installed families count.
    #[test]
    fn the_terminal_font_comes_from_the_setting_then_the_theme_then_the_bundled_font() {
        let catalog = ThemeCatalog::load(None);
        let show = |selection: &ThemeSelection, fonts: &[&str]| {
            let fonts: Vec<String> = fonts.iter().map(|font| (*font).to_owned()).collect();
            NativeAppearance::resolve(selection, &catalog, &fonts, "UI", "Mono")
        };
        let terminal = |shown: &NativeAppearance| shown.terminal_font.clone();
        // A theme without a proposal and no setting: the bundled font.
        let plain = selection("splitty-salon");
        assert_eq!(
            catalog
                .ui("splitty-salon")
                .unwrap()
                .chrome
                .terminal_font_family,
            None
        );
        let shown = show(&plain, &["Cascadia Mono", "Fira Code"]);
        assert_eq!((terminal(&shown), shown.terminal_font_size), (None, 14.));
        assert_eq!(shown.notice, None);

        // settings, Windows 11 themes propose Cascadia: the first installed
        // family of the proposal, else the bundled font, without a notice.
        for theme in ["windows-11-dark", "windows-11-light"] {
            let windows = selection(theme);
            assert_eq!(
                terminal(&show(
                    &windows,
                    &["Cascadia Code", "Cascadia Mono", "Fira Code"]
                )),
                Some("Cascadia Mono".to_owned()),
                "{theme}"
            );
            assert_eq!(
                terminal(&show(&windows, &["Cascadia Code", "Fira Code"])),
                Some("Cascadia Code".to_owned())
            );
            let none = show(&windows, &["Fira Code"]);
            assert_eq!((terminal(&none), none.notice), (None, None));
        }
        assert_eq!(
            catalog
                .ui("windows-classic")
                .unwrap()
                .chrome
                .terminal_font_family,
            None
        );

        // Setting before the theme's proposal.
        let mut chosen = selection("windows-11-dark");
        chosen.terminal_font_family = "Fira Code";
        assert_eq!(
            terminal(&show(&chosen, &["Cascadia Mono", "Fira Code"])),
            Some("Fira Code".to_owned())
        );
        // Family not installed: the bundled font and a notice, not the
        // theme's proposal.
        chosen.terminal_font_family = "Missing Mono";
        let missing = show(&chosen, &["Cascadia Mono", "Fira Code"]);
        assert_eq!(terminal(&missing), None);
        assert!(missing
            .notice
            .unwrap()
            .contains("terminal font is not installed"));
        // Names compare without case; the bundled family and `monospace`
        // mean the bundled font.
        chosen.terminal_font_family = "fira code";
        assert_eq!(
            terminal(&show(&chosen, &["Fira Code"])),
            Some("Fira Code".to_owned())
        );
        for bundled in ["monospace", "ui-monospace", TERMINAL_FONT_FAMILY] {
            chosen.terminal_font_family = bundled;
            let shown = show(&chosen, &["Cascadia Mono", TERMINAL_FONT_FAMILY]);
            assert_eq!((terminal(&shown), shown.notice), (None, None), "{bundled}");
        }

        // The size: the setting's within the window's bounds, else the default.
        let mut sized = selection("splitty-salon");
        for (size, shown) in [
            (18, 18.),
            (8, 8.),
            (32, 32.),
            (48, 48.),
            (0, 14.),
            (500, 14.),
        ] {
            sized.terminal_font_size = size;
            assert_eq!(show(&sized, &[]).terminal_font_size, shown, "{size}");
        }
        // The interface font settings do not change the terminal's.
        sized.terminal_font_size = 14;
        sized.font_family = "Fira Code";
        sized.font_size = 20;
        let interface = show(&sized, &["Fira Code"]);
        assert_eq!(
            (
                interface.font_family.as_str(),
                terminal(&interface),
                interface.terminal_font_size
            ),
            ("Fira Code", None, 14.)
        );
    }

    #[test]
    fn window_backdrop_alpha_tabs_borders_and_terminal_spacing_tokens() {
        let block: ChromeBlock = serde_json::from_value(serde_json::json!({
            "window-background": "blurred",
            "surface": "#18191cc4",
            "raised": "#141518d4",
            "overlay": "#1d1f24",
            "border": "#ffffff24",
            "border-subtle": "#ffffff14",
            "card-border": "#ffffff20",
            "active": "#ffffff1e",
            "hover": "#ffffff0f",
            "menu-hover": "#ffffff18",
            "field": "#00000045",
            "tab-style": "attached",
            "terminal-padding": { "x": 16, "y": 12 },
            "terminal-line-height": 1.22,
            "terminal-opacity": 0.77,
            "title-bar": { "border": "#ffffff14", "height": 38, "align": "center" },
        }))
        .unwrap();
        let mut shown = NativeAppearance::fallback("UI");
        let (_, _, _, valid) = shown.apply_block(&block);
        assert!(valid);
        assert_eq!(shown.window_background, WindowBackdrop::Blurred);
        assert!(shown.is_translucent());
        assert_eq!(shown.tab_style, TabStyle::Attached);
        assert_eq!(shown.terminal_padding, TerminalPadding { x: 16., y: 12. });
        assert_eq!(shown.terminal_line_height, 1.22);
        assert!((shown.terminal_opacity - 0.77).abs() < 1e-4);
        assert_eq!(shown.alpha.surface, Some(0x18191cc4));
        assert_eq!(shown.alpha.raised, Some(0x141518d4));
        assert_eq!(shown.alpha.overlay, None);
        assert_eq!(shown.card_border, Some(0xffffff20));
        // Attached and pill tabs default tab_bar_border to subtle_border when unset.
        assert_eq!(shown.tab_bar_border, Some(0xffffff14));
        assert_eq!(shown.title_bar.border, Some(0xffffff14));
        assert_eq!(shown.raised_fill(), BarFill::Translucent(0x141518d4));
        assert!((shown.surface_bg().a - (0xc4 as f32 / 255.)).abs() < 1e-3);
        assert_eq!(shown.overlay_bg().a, 1.);

        // Opaque window-background keeps surface/raised/overlay opaque and terminal_opacity at 1.
        let opaque_block: ChromeBlock = serde_json::from_value(serde_json::json!({
            "window-background": "opaque",
            "surface": "#18191cc4",
            "raised": "#141518d4",
            "tab-style": "pill",
            "tab-bar-border": "none",
            "card-border": "none",
            "terminal-padding": 10,
            "terminal-opacity": 0.5,
        }))
        .unwrap();
        let mut opaque = NativeAppearance::fallback("UI");
        assert!(opaque.apply_block(&opaque_block).3);
        assert_eq!(opaque.window_background, WindowBackdrop::Opaque);
        assert!(!opaque.is_translucent());
        assert_eq!(opaque.alpha.surface, None);
        assert_eq!(opaque.alpha.raised, None);
        assert_eq!(opaque.terminal_opacity, 1.);
        assert_eq!(opaque.tab_style, TabStyle::Pill);
        assert_eq!(opaque.tab_bar_border, None);
        assert_eq!(opaque.card_border, None);
        assert_eq!(opaque.terminal_padding, TerminalPadding { x: 10., y: 10. });

        // Translucent surface without explicit terminal-opacity derives terminal_opacity from surface.
        let derived_opacity: ChromeBlock = serde_json::from_value(serde_json::json!({
            "window-background": "mica-alt",
            "surface": "#10101080",
            "terminal-padding": "none",
        }))
        .unwrap();
        let mut derived = NativeAppearance::fallback("UI");
        assert!(derived.apply_block(&derived_opacity).3);
        assert_eq!(derived.window_background, WindowBackdrop::MicaAlt);
        assert!((derived.terminal_opacity - (0x80 as f32 / 255.)).abs() < 1e-3);
        assert_eq!(derived.terminal_padding, TerminalPadding::default());
        assert_eq!(derived.tab_bar_border, None);

        // Invalid values keep defaults and mark the block invalid.
        let bad_block: ChromeBlock = serde_json::from_value(serde_json::json!({
            "window-background": "acrylic-typo",
            "tab-style": "floating",
            "tab-bar-border": "not-a-color",
            "card-border": "not-a-color",
            "terminal-padding": { "x": 64, "y": -2 },
            "terminal-line-height": 3.5,
            "terminal-opacity": 1.5,
            "title-bar": { "border": "invalid" },
        }))
        .unwrap();
        let mut invalid = NativeAppearance::fallback("UI");
        assert!(!invalid.apply_block(&bad_block).3);
        assert_eq!(invalid.window_background, WindowBackdrop::Opaque);
        assert_eq!(invalid.tab_style, TabStyle::Flat);
        assert_eq!(invalid.terminal_padding, TerminalPadding::default());
        assert_eq!(invalid.terminal_line_height, 1.);
        assert_eq!(invalid.terminal_opacity, 1.);
    }

    #[cfg(feature = "ui-test-support")]
    #[test]
    fn desktop_profile_resets_translucent_and_modern_theme_overrides() {
        let catalog = ThemeCatalog::load(None);
        let mut shown = resolve(&selection("splitty-glass"), &catalog);
        assert!(shown.is_translucent());
        assert_eq!(shown.tab_style, TabStyle::Attached);
        shown.system_style = true;
        let app = gpui_kit::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| shown.apply_desktop(cx));
        assert_eq!(shown.window_background, WindowBackdrop::Opaque);
        assert_eq!(shown.tab_style, TabStyle::Flat);
        assert_eq!(shown.terminal_padding, TerminalPadding::default());
        assert_eq!(shown.terminal_line_height, 1.);
        assert_eq!(shown.terminal_opacity, 1.);
        assert_eq!(shown.card_border, None);
        assert_eq!(shown.tab_bar_border, None);
        assert_eq!(shown.background_image, None);
    }

    /// Such a device draws no blur, so a panel lets nothing through; the rest
    /// of the theme stays.
    #[cfg(feature = "ui-test-support")]
    #[test]
    fn a_device_without_terminals_fills_the_panels_of_a_translucent_theme() {
        let catalog = ThemeCatalog::load(None);
        let mut shown = resolve(&selection("splitty-glass"), &catalog);
        assert!(shown.overlay_bg().a < 1.);
        let app = gpui_kit::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            cx.set_global(crate::device::RemoteOnly {
                device_key: Some("ecdsa-sha2-nistp256 AAAA test".into()),
            });
            shown.apply_desktop(cx);
        });
        assert!(!shown.is_translucent());
        for color in [shown.surface_bg(), shown.raised_bg(), shown.overlay_bg()] {
            assert_eq!(color.a, 1.);
        }
        assert_eq!(shown.terminal_opacity, 1.);
        assert_eq!(shown.tab_style, TabStyle::Attached);
    }

    #[test]
    fn backdrop_and_opacity_overrides_compose_with_theme_defaults() {
        let catalog = ThemeCatalog::load(None);

        let glass_dark = resolve(&selection("splitty-glass"), &catalog);
        assert_eq!(glass_dark.window_background, WindowBackdrop::Blurred);
        assert!((glass_dark.terminal_opacity - 0.85).abs() < 1e-4);

        let glass_light = resolve(&selection("splitty-glass-light"), &catalog);
        assert_eq!(glass_light.window_background, WindowBackdrop::Blurred);
        assert!((glass_light.terminal_opacity - 0.88).abs() < 1e-4);

        // Forcing Opaque on a glass theme strips surface and overlay alpha.
        let mut opaque_override = selection("splitty-glass");
        opaque_override.window_backdrop = "opaque";
        let opaque = resolve(&opaque_override, &catalog);
        assert_eq!(opaque.window_background, WindowBackdrop::Opaque);
        assert!(!opaque.is_translucent());
        assert_eq!(opaque.terminal_opacity, 1.);
        assert_eq!(opaque.surface_bg().a, 1.);
        assert_eq!(opaque.overlay_bg().a, 1.);

        // 100% opacity forces an opaque backdrop even when Image is selected.
        let mut full_opacity = selection("splitty-glass");
        full_opacity.window_backdrop = "image";
        full_opacity.background_image = "/tmp/bg.png";
        full_opacity.background_opacity = 100;
        let full = resolve(&full_opacity, &catalog);
        assert_eq!(full.window_background, WindowBackdrop::Opaque);
        assert!(!full.is_translucent());
        assert_eq!(full.terminal_opacity, 1.);
        assert_eq!(full.background_image, None);

        // Adjusting opacity on a glass theme scales terminal, surface, raised and overlay.
        let mut denser = selection("splitty-glass");
        denser.background_opacity = 90;
        let dense = resolve(&denser, &catalog);
        assert_eq!(dense.window_background, WindowBackdrop::Blurred);
        assert!((dense.terminal_opacity - 0.90).abs() < 1e-4);
        assert!((dense.surface_bg().a - 0.90).abs() < 0.01);
        assert!(dense.raised_bg().a > dense.surface_bg().a);
        assert!(dense.overlay_bg().a > dense.surface_bg().a);

        // Lowering opacity on an opaque theme automatically enables frosted glass.
        let mut frosted_tokyo = selection("tokyo-night");
        frosted_tokyo.background_opacity = 85;
        let tokyo_glass = resolve(&frosted_tokyo, &catalog);
        assert_eq!(tokyo_glass.window_background, WindowBackdrop::Blurred);
        assert!(tokyo_glass.is_translucent());
        assert!((tokyo_glass.terminal_opacity - 0.85).abs() < 1e-4);

        // Choosing Image on an opaque theme with Theme default opacity synthesizes a clean veil.
        let mut image_tokyo = selection("tokyo-night");
        image_tokyo.window_backdrop = "image";
        image_tokyo.background_image = "/tmp/bg.png";
        image_tokyo.background_blur = "high";
        let tokyo_image = resolve(&image_tokyo, &catalog);
        assert_eq!(tokyo_image.window_background, WindowBackdrop::Image);
        assert!(tokyo_image.is_translucent());
        assert_eq!(
            tokyo_image.window_background.gpui(),
            gpui_kit::WindowBackgroundAppearance::Opaque
        );
        assert!((tokyo_image.terminal_opacity - 0.85).abs() < 1e-4);
        assert_eq!(tokyo_image.background_image.as_deref(), Some("/tmp/bg.png"));
        assert_eq!(tokyo_image.background_blur, BackgroundBlur::High);
    }

    #[test]
    fn scratchpad_bg_uses_raised_on_flat_and_glass_themes_and_field_on_bevel_themes() {
        let catalog = ThemeCatalog::load(None);
        for id in [
            "splitty-glass",
            "splitty-glass-light",
            "splitty-mica",
            "splitty-studio",
            "splitty-salon",
            "tokyo-night",
        ] {
            let shown = resolve(&selection(id), &catalog);
            assert_eq!(shown.scratchpad_bg(), shown.raised_bg(), "{id}");
            assert!(
                shown.scratchpad_bg().a >= 0.85,
                "{id} scratchpad should stay opaque/smoked, got alpha {}",
                shown.scratchpad_bg().a
            );
        }

        let classic = resolve(&selection("windows-classic"), &catalog);
        assert!(classic.bevel.is_some());
        assert_eq!(classic.scratchpad_bg(), classic.field_bg().unwrap());
        assert_eq!(classic.scratchpad_bg(), rgb(0xffffff));

        let mut opaque_glass = selection("splitty-glass");
        opaque_glass.window_backdrop = "opaque";
        let opaque = resolve(&opaque_glass, &catalog);
        assert_eq!(opaque.scratchpad_bg(), opaque.raised_bg());
        assert_eq!(opaque.scratchpad_bg().a, 1.);
    }

    #[test]
    fn curated_modern_themes_resolve_with_expected_backdrop_tabs_and_spacing() {
        let catalog = ThemeCatalog::load(None);
        for (id, backdrop, tab_style, translucent) in [
            (
                "splitty-glass",
                WindowBackdrop::Blurred,
                TabStyle::Attached,
                true,
            ),
            (
                "splitty-glass-light",
                WindowBackdrop::Blurred,
                TabStyle::Attached,
                true,
            ),
            (
                "splitty-studio",
                WindowBackdrop::Opaque,
                TabStyle::Pill,
                false,
            ),
            (
                "splitty-studio-light",
                WindowBackdrop::Opaque,
                TabStyle::Pill,
                false,
            ),
            ("splitty-mica", WindowBackdrop::Mica, TabStyle::Pill, true),
            (
                "splitty-mica-light",
                WindowBackdrop::Mica,
                TabStyle::Pill,
                true,
            ),
        ] {
            let shown = resolve(&selection(id), &catalog);
            assert_eq!(shown.notice, None, "{id}: {:?}", shown.notice);
            assert_eq!(shown.window_background, backdrop, "{id}");
            assert_eq!(shown.tab_style, tab_style, "{id}");
            assert_eq!(shown.is_translucent(), translucent, "{id}");
            assert_eq!(
                shown.terminal_padding,
                TerminalPadding { x: 16., y: 12. },
                "{id}"
            );
            assert!(shown.terminal_line_height > 1.1, "{id}");
            assert!(shown.card_border.is_some(), "{id}");
            assert!(shown.tab_bar_border.is_some(), "{id}");
            assert!(shown.title_bar.border.is_some(), "{id}");
            assert_eq!(shown.popover_bg().a, 1., "{id}");
            if translucent {
                assert!(shown.terminal_opacity < 1., "{id}");
                assert!(
                    shown.overlay_bg().a >= 0.70 && shown.overlay_bg().a < 1.,
                    "{id}"
                );
            } else {
                assert_eq!(shown.terminal_opacity, 1., "{id}");
                assert_eq!(shown.overlay_bg().a, 1., "{id}");
            }
        }
    }
}
