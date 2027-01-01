//! Native terminal presentation. The service owns the PTY; Ghostty owns VT state.
mod armed;
mod connection;
mod draft;
mod follower;
#[cfg(all(test, feature = "ui-test-support"))]
mod keyboard_tests;
mod links;
mod scrollbar;
mod search;
mod snapshot;
pub(crate) mod surface;
pub use armed::ArmedModifiers;
pub(crate) use connection::Refused;
use draft::Draft;
use follower::Follower;
pub(crate) use follower::Progress;
pub(crate) use links::LinkOrigin;
use splitty_client_core::external_links::WebUrl;

#[derive(Clone, Debug)]
pub(crate) enum LinkEvent {
    RemoteLoopback(WebUrl),
}

impl EventEmitter<LinkEvent> for Terminal {}

/// A right-button press already admitted to the terminal's local gesture route.
#[derive(Clone)]
pub(crate) struct ContextMenuRequest {
    position: Point<Pixels>,
    /// What the pressed place links to.
    link: Option<WebUrl>,
    generation: u64,
}

impl ContextMenuRequest {
    pub(crate) fn position(&self) -> Point<Pixels> {
        self.position
    }

    pub(crate) fn link(&self) -> Option<&WebUrl> {
        self.link.as_ref()
    }
}

impl EventEmitter<ContextMenuRequest> for Terminal {}

/// One image or file of a paste that carries no text.
#[derive(Clone, Debug)]
pub(crate) enum PastedFile {
    Image {
        extension: &'static str,
        bytes: Vec<u8>,
    },
    Path(std::path::PathBuf),
}

/// The user pasted images or files; the pane's server stores them and the
/// workspace pastes the paths it names.
#[derive(Clone, Debug)]
pub(crate) struct FilePaste(pub Vec<PastedFile>);

impl EventEmitter<FilePaste> for Terminal {}

/// Files the user dropped onto the terminal; nothing is sent before the
/// workspace has asked.
#[derive(Clone, Debug)]
pub(crate) struct FileDrop(pub Vec<std::path::PathBuf>);

impl EventEmitter<FileDrop> for Terminal {}

/// What the user enters for the program of a terminal inside another view.
/// That view decides in the same step whether the program gets it.
#[derive(Clone)]
pub(crate) enum Entered {
    /// What a key means to the program.
    Key(Vec<u8>),
    Text(String),
    Paste(ClipboardItem),
}

impl EventEmitter<Entered> for Terminal {}

impl Entered {
    /// Files that it pastes. The window knows how the terminal gets them.
    pub(crate) fn files(&self) -> Option<Vec<PastedFile>> {
        let Self::Paste(item) = self else {
            return None;
        };
        match pasted(item) {
            Pasted::Files(files) => Some(files),
            Pasted::Text(_) | Pasted::Nothing => None,
        }
    }
}

/// Another view shows the end of a terminal from now on, and decides what its
/// program gets.
pub(crate) struct Inset;
impl EventEmitter<Inset> for Terminal {}

/// What the user has entered while words were on their way to the program. It
/// is for the program after them.
pub(crate) enum Held {
    Entered(Entered),
    /// It makes the program act on what it has got.
    Enter(Entered),
    Drop(Vec<std::path::PathBuf>),
    Gap(Gap),
}

/// Something that the user has entered and the program does not get, as long as
/// this queue of words is there. Without one it stays.
pub(crate) type Gap = Option<Weak<RefCell<Vec<Held>>>>;

impl Held {
    fn new(entered: Entered, is_enter: bool) -> Self {
        let has_line = match &entered {
            Entered::Key(bytes) => bytes.iter().any(|byte| b"\r\n".contains(byte)),
            Entered::Text(text) => text.contains(['\r', '\n']),
            Entered::Paste(item) => item.text().is_some_and(|text| text.contains(['\r', '\n'])),
        };
        match is_enter || has_line {
            true => Self::Enter(entered),
            false => Self::Entered(entered),
        }
    }

    pub(crate) fn is_enter(&self) -> bool {
        matches!(self, Self::Enter(_))
    }
}

/// The program has put something out, whether or not somebody sees it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Output;
impl EventEmitter<Output> for Terminal {}

pub(crate) enum Pasted {
    Text(String),
    Files(Vec<PastedFile>),
    Nothing,
}

/// What a paste carries. Copied files are files, whatever text names them;
/// otherwise a paste with text stays a text paste.
pub(crate) fn pasted(item: &ClipboardItem) -> Pasted {
    let mut text = String::new();
    let mut files = Vec::new();
    let mut copied_files = false;
    for entry in item.entries() {
        match entry {
            ClipboardEntry::String(string) => text.push_str(string.text()),
            ClipboardEntry::Image(image) => files.push(PastedFile::Image {
                extension: match image.format {
                    ImageFormat::Png => "png",
                    ImageFormat::Jpeg => "jpg",
                    ImageFormat::Webp => "webp",
                    ImageFormat::Gif => "gif",
                    ImageFormat::Svg => "svg",
                    ImageFormat::Bmp => "bmp",
                    ImageFormat::Tiff => "tiff",
                    ImageFormat::Ico => "ico",
                    ImageFormat::Pnm => "pnm",
                },
                bytes: image.bytes.clone(),
            }),
            ClipboardEntry::ExternalPaths(paths) => {
                copied_files |= !paths.paths().is_empty();
                files.extend(paths.paths().iter().cloned().map(PastedFile::Path))
            }
        }
    }
    if copied_files {
        files.retain(|file| matches!(file, PastedFile::Path(_)));
        Pasted::Files(files)
    } else if !text.is_empty() {
        Pasted::Text(text)
    } else if !files.is_empty() {
        Pasted::Files(files)
    } else {
        Pasted::Nothing
    }
}

#[derive(Clone, Copy)]
pub(crate) enum LocalAction {
    Copy,
    Paste,
    Find,
    ClearBuffer,
    Scroll(ScrollStep),
}

/// A move of the viewport through the scrollback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollStep {
    PageUp,
    PageDown,
    Top,
    Bottom,
}

/// The terminal's own action of a keyboard command, which the terminal runs
/// from its key while it has focus.
fn key_action(command: KeyCommand) -> Option<LocalAction> {
    Some(match command {
        KeyCommand::Find => LocalAction::Find,
        KeyCommand::Copy => LocalAction::Copy,
        KeyCommand::Paste => LocalAction::Paste,
        KeyCommand::ScrollPageUp => LocalAction::Scroll(ScrollStep::PageUp),
        KeyCommand::ScrollPageDown => LocalAction::Scroll(ScrollStep::PageDown),
        KeyCommand::ScrollTop => LocalAction::Scroll(ScrollStep::Top),
        KeyCommand::ScrollBottom => LocalAction::Scroll(ScrollStep::Bottom),
        _ => return None,
    })
}

pub use crate::terminal_engine::ColorConfig as TerminalColors;
use crate::terminal_engine::{
    Cursor, CursorShape, Engine, ImagePlacement, LinkRun, MouseAction,
    MouseButton as EngineMouseButton, MouseInput, MouseModifiers, MousePolicy, MouseTracking, Row,
    Scrollback, SearchHighlight, MAX_INPUT,
};
use anyhow::{anyhow, Result};
use gpui_kit::{prelude::*, *};
use splitty_client_core::keymap::Command as KeyCommand;
use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    rc::{Rc, Weak},
    sync::Arc,
    time::{Duration, Instant},
};

/// How long the scrollbar stays after the last scroll or pointer move at the
/// right edge, and how near that edge the pointer brings it up.
const SCROLLBAR_LINGER: Duration = Duration::from_millis(800);
const SCROLLBAR_REVEAL_EDGE: f32 = 30.;
const SCROLLBAR_FADE_IN: Duration = Duration::from_millis(150);
const SCROLL_BOTTOM_IN: Duration = Duration::from_millis(150);
const SCROLL_BOTTOM_OUT: Duration = Duration::from_millis(200);
/// How long after the last zoom step of a burst the PTY learns its size.
const SIZE_REPORT_HOLD: Duration = Duration::from_millis(120);
/// How long after a local pane resize the size marker waits for the server's
/// matching `size` event before showing a multi-client mismatch.
const SIZE_MARKER_GRACE: Duration = Duration::from_millis(200);
/// How long a program's synchronized update (DEC private mode 2026) may keep
/// its output from the screen, counted from the moment it began.
const SYNCHRONIZED_UPDATE_TIMEOUT: Duration = Duration::from_secs(1);
/// The terminal text size of settings that name none; display zoom scales
/// the configured size.
pub(crate) const BASE_FONT_SIZE: f32 =
    splitty_client_core::appearance::DEFAULT_TERMINAL_FONT_SIZE as f32;
/// Provisional row height at the base size until layout measures the face:
/// rows use the font's own ascent and descent, as the web client's line
/// height of 1.0.
const BASE_LINE_HEIGHT: f32 = 18.;
/// Provisional cell width at the base size until layout measures the face.
const BASE_CELL_WIDTH: f32 = 9.;
/// A character Unicode never assigns, which no font has a glyph for.
const NO_CHARACTER: char = '\u{10FFFF}';
/// How many characters a terminal remembers the face of before it starts
/// over; a screen of text holds far fewer distinct ones.
const MAX_REMEMBERED_FACES: usize = 4096;
const DEFAULT_SELECTION_FOREGROUND: u32 = 0xffffff;
const DEFAULT_SELECTION_BACKGROUND: u32 = 0x345778;
const MAX_ALTERNATE_WHEEL_KEYS: i32 = 5;
/// How long a plain click on a link waits for a second click before it opens
/// the link: the common platform default for a double click.
const LINK_CLICK_DELAY: Duration = Duration::from_millis(500);

/// The bundled terminal face, or Kit's monospace family when that font
/// cannot be registered. Terminals draw in it unless a setting or the theme
/// chooses another family, and draw the glyphs that family lacks in it.
struct TerminalFamily(SharedString);
impl Global for TerminalFamily {}

/// The bundled terminal face's family, also used by chrome that shows text
/// in it, whichever family the terminals draw in.
pub(crate) fn terminal_family(cx: &App) -> SharedString {
    cx.try_global::<TerminalFamily>().map_or_else(
        || {
            gpui_kit::base::Theme::global(cx)
                .tokens
                .typography
                .mono
                .clone()
        },
        |family| family.0.clone(),
    )
}

pub(crate) fn init(cx: &mut App) {
    let family = splitty_client_core::appearance::terminal_font_data()
        .filter(|data| cx.text_system().add_fonts(vec![data.clone()]).is_ok())
        .map(|_| SharedString::from(splitty_client_core::appearance::TERMINAL_FONT_FAMILY))
        .unwrap_or_else(|| {
            gpui_kit::base::Theme::global(cx)
                .tokens
                .typography
                .mono
                .clone()
        });
    cx.set_global(TerminalFamily(family));
    // Kit's Root binds these keys before raw key handlers run. Only the
    // focused PTY publishes this context; find fields and overlays retain
    // ordinary focus traversal.
    cx.bind_keys([
        KeyBinding::new("tab", NoAction, Some("TerminalInput")),
        KeyBinding::new("shift-tab", NoAction, Some("TerminalInput")),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PointerRoute {
    Selection,
    Local,
    Link,
    Application,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WheelRoute {
    Application,
    Scrollback,
    AlternateKeys,
}

fn wheel_route(policy: MousePolicy, alternate: bool, shift: bool) -> WheelRoute {
    if shift {
        WheelRoute::Scrollback
    } else if policy.reports_wheel() {
        WheelRoute::Application
    } else if alternate {
        WheelRoute::AlternateKeys
    } else {
        WheelRoute::Scrollback
    }
}

#[derive(Default)]
struct PointerGestures {
    buttons: [Option<PointerRoute>; 5],
    last_position: Option<(f32, f32)>,
}

impl PointerGestures {
    fn index(button: MouseButton) -> Option<usize> {
        match button {
            MouseButton::Left => Some(0),
            MouseButton::Middle => Some(1),
            MouseButton::Right => Some(2),
            MouseButton::Navigate(NavigationDirection::Back) => Some(3),
            MouseButton::Navigate(NavigationDirection::Forward) => Some(4),
        }
    }

    fn begin(&mut self, button: MouseButton, shift: bool, reports_buttons: bool) -> PointerRoute {
        let route = if shift || !reports_buttons {
            if button == MouseButton::Left {
                PointerRoute::Selection
            } else {
                PointerRoute::Local
            }
        } else {
            PointerRoute::Application
        };
        if let Some(index) = Self::index(button) {
            self.buttons[index] = Some(route);
        }
        route
    }

    fn capture_link(&mut self) {
        self.buttons[0] = Some(PointerRoute::Link);
    }

    fn take(&mut self, button: MouseButton) -> Option<PointerRoute> {
        Self::index(button).and_then(|index| self.buttons[index].take())
    }

    fn reject_application(&mut self, button: MouseButton) {
        if let Some(index) = Self::index(button) {
            if self.buttons[index] == Some(PointerRoute::Application) {
                self.buttons[index] = Some(PointerRoute::Local);
            }
        }
    }

    fn route(&self, button: MouseButton) -> Option<PointerRoute> {
        Self::index(button).and_then(|index| self.buttons[index])
    }

    fn first_application_button(&self) -> Option<MouseButton> {
        pointer_buttons()
            .into_iter()
            .find(|button| self.route(*button) == Some(PointerRoute::Application))
    }

    fn any_application_pressed(&self) -> bool {
        self.buttons.contains(&Some(PointerRoute::Application))
    }

    fn any_local_pressed(&self) -> bool {
        self.buttons.iter().any(|route| {
            matches!(
                route,
                Some(PointerRoute::Selection | PointerRoute::Local | PointerRoute::Link)
            )
        })
    }

    fn unadmitted_button_pressed(&self, button: Option<MouseButton>) -> bool {
        button.is_some_and(|button| self.route(button).is_none())
    }
}

#[derive(Clone, Copy)]
struct SelectionColors {
    foreground: u32,
    background: u32,
}

struct SearchPaint<'a> {
    highlights: &'a [&'a SearchHighlight],
    passive: u32,
    active: u32,
}

#[derive(Clone, Copy)]
struct PaintGeometry {
    /// The full unpadded pane bounds: background fill and outer clip.
    pane_bounds: Bounds<Pixels>,
    /// The padded inner grid area: what rows and cells clip to.
    content_bounds: Bounds<Pixels>,
    metrics: TerminalMetrics,
    /// The emulator's grid, the session's PTY size, at the pane's origin.
    grid: Size,
    /// Rows a taller grid is moved up by, so that its cursor row stays in view.
    shift: u16,
    /// The pane's area outside a narrower or shorter grid is marked.
    marked: Marked,
}

impl PaintGeometry {
    /// Where the grid's rows and columns lie, moved up by `shift` rows.
    fn grid_bounds(&self) -> Bounds<Pixels> {
        Bounds::new(
            self.content_bounds.origin
                - point(px(0.), self.metrics.line_height * f32::from(self.shift)),
            size(
                self.metrics.cell_width * f32::from(self.grid.cols),
                self.metrics.line_height * f32::from(self.grid.rows),
            ),
        )
    }
}

/// A session's PTY size as its server set it, when the server decides sizes,
/// and whether this window may take it over (not under `smallest`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PtyGrid {
    pub cols: u16,
    pub rows: u16,
    pub takeover: bool,
}

/// Which parts of the pane lie outside the session's grid and are marked as
/// sized by another client.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Marked {
    right: bool,
    bottom: bool,
}

/// What the pane shows of a PTY size that differs from its own
/// (terminal-sessions, Client Display of the PTY Size).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SizeMarker {
    marked: Marked,
    pub label: String,
    pub takeover: bool,
}

impl SizeMarker {
    /// The marker for `pty` in a pane of `pane`; none while the session has
    /// the pane's size or its PTY size is unknown.
    fn new(pane: Size, pty: Option<PtyGrid>) -> Option<Self> {
        let pty = pty?;
        if (pty.cols, pty.rows) == (pane.cols, pane.rows) {
            return None;
        }
        Some(Self {
            marked: Marked {
                right: pty.cols < pane.cols,
                bottom: pty.rows < pane.rows,
            },
            label: format!("{}×{}", pty.cols, pty.rows),
            takeover: pty.takeover,
        })
    }

    pub(crate) fn tooltip(&self) -> String {
        if self.takeover {
            format!(
                "Another client set this terminal to {}. Click to use this window's size.",
                self.label
            )
        } else {
            format!("Another client shows this terminal at {}.", self.label)
        }
    }
}

/// How many rows a grid of `grid_rows` moves up in a pane of `pane_rows`, so
/// that the cursor on `cursor_row` stays in view, as tmux does.
/// Rows above the part of a screen that is on display. This is the end of what
/// the program has drawn, moved up as far as `follow` needs.
fn inset_shift(screen: &crate::terminal_engine::Screen, rows: u16, follow: bool) -> u16 {
    let used = screen.rows.iter().rposition(|row| !row.is_empty());
    let used = u16::try_from(used.map_or(0, |last| last + 1)).unwrap_or(u16::MAX);
    let shift = used.saturating_sub(rows);
    if follow || screen.cursor_visible {
        shift.min(screen.cursor.1)
    } else {
        shift
    }
}

fn grid_shift(pane_rows: u16, grid_rows: u16, cursor_row: u16) -> u16 {
    (cursor_row.saturating_add(1))
        .saturating_sub(pane_rows)
        .min(grid_rows.saturating_sub(pane_rows))
}

/// A retained terminal's drawing surface, without its input or layout behavior.
/// The workspace owns its lifetime and placement; rebinding or changing the
/// terminal's measured geometry invalidates it even if the entity survives.
#[derive(Clone, IntoElement)]
pub(crate) struct TerminalPresentation {
    terminal: Entity<Terminal>,
    geometry: PaintGeometry,
    epoch: u64,
    display_scale: f32,
}

impl TerminalPresentation {
    pub(crate) fn bounds(&self) -> Bounds<Pixels> {
        self.geometry.pane_bounds
    }

    pub(crate) fn is_valid(&self, cx: &App) -> bool {
        let terminal = self.terminal.read(cx);
        terminal.geometry_ready
            && terminal.engine.is_some()
            && terminal.presentation_epoch == self.epoch
    }
}

impl RenderOnce for TerminalPresentation {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let size = self.geometry.pane_bounds.size;
        canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                if !self.is_valid(cx) || window.scale_factor() != self.display_scale {
                    return;
                }
                let delta = bounds.origin - self.geometry.pane_bounds.origin;
                let geometry = PaintGeometry {
                    // Translation belongs to the outgoing viewport. Its size
                    // and cell metrics remain those of the last live layout.
                    pane_bounds: Bounds::new(bounds.origin, self.geometry.pane_bounds.size),
                    content_bounds: Bounds::new(
                        self.geometry.content_bounds.origin + delta,
                        self.geometry.content_bounds.size,
                    ),
                    ..self.geometry
                };
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: geometry.pane_bounds,
                    }),
                    |window| {
                        self.terminal.update(cx, |terminal, cx| {
                            // A failed passive paint must not replace live status,
                            // request a frame, or claim that current output was shown.
                            let _ = terminal.paint_engine(geometry, false, window, cx);
                        });
                    },
                );
            },
        )
        .w(size.width)
        .h(size.height)
    }
}

/// What a terminal draws text in: a family other than the bundled terminal
/// font, or `None` for that font, and the size in pixels before zoom.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TerminalFont {
    pub family: Option<SharedString>,
    pub size: f32,
}

impl Default for TerminalFont {
    fn default() -> Self {
        Self {
            family: None,
            size: BASE_FONT_SIZE,
        }
    }
}

/// The bundled face where a terminal draws another family, and per character
/// whether it draws that character in it.
struct FallbackFace {
    face: Font,
    chosen: RefCell<HashMap<char, bool>>,
}

impl FallbackFace {
    fn new(face: Font) -> Self {
        Self {
            face,
            chosen: RefCell::default(),
        }
    }
}

/// The face of `font` and, for a family other than the bundled one, the
/// bundled face that draws the glyphs that family lacks.
fn terminal_faces(font: &TerminalFont, bundled: SharedString) -> (Font, Option<FallbackFace>) {
    match &font.family {
        Some(family) if *family != bundled => {
            let mut face = gpui_kit::font(family.clone());
            // The Linux text system takes the bundled font as a fallback
            // family per character, also within a cell; the other platforms
            // look fallback families up only among installed fonts, so
            // `cell_face` chooses the bundled face per cell there.
            face.fallbacks = Some(FontFallbacks::from_fonts(vec![bundled.to_string()]));
            (face, Some(FallbackFace::new(gpui_kit::font(bundled))))
        }
        _ => (gpui_kit::font(bundled), None),
    }
}

/// One desired terminal scale. Cell width becomes authoritative only after a
/// visible layout measures the current font on the current display.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TerminalMetrics {
    scale: f32,
    font_size: Pixels,
    line_height: Pixels,
    cell_width: Pixels,
    line_height_factor: f32,
    underline_inset: Pixels,
}

impl TerminalMetrics {
    /// `size` is the configured text size in pixels, `scale` the zoom's,
    /// within the levels of the local service.
    fn new(size: f32, scale: f32, line_height_factor: f32) -> Self {
        let scale = if scale.is_finite() && scale > 0. {
            scale
        } else {
            1.
        };
        let size = if size.is_finite() && size > 0. {
            size
        } else {
            BASE_FONT_SIZE
        };
        let line_height_factor =
            if line_height_factor.is_finite() && (1. ..=2.).contains(&line_height_factor) {
                line_height_factor
            } else {
                1.
            };
        let relative = size / BASE_FONT_SIZE * scale;
        let natural = px(BASE_LINE_HEIGHT * relative);
        let line_height = px(BASE_LINE_HEIGHT * relative * line_height_factor);
        let underline_inset = ((line_height - natural) / 2.).floor().max(px(0.));
        Self {
            scale,
            font_size: px(size * scale),
            line_height,
            // This value is provisional until layout measures the actual face.
            cell_width: px(BASE_CELL_WIDTH * relative),
            line_height_factor,
            underline_inset,
        }
    }

    fn pixel_cell(self, display_scale: f32) -> (u32, u32) {
        (
            (f32::from(self.cell_width) * display_scale).round().max(1.) as u32,
            (f32::from(self.line_height) * display_scale)
                .round()
                .max(1.) as u32,
        )
    }

    /// `bounds` without the leading half of the space whole cells leave over.
    fn balanced(self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let size = self.grid_size(bounds.size.width, bounds.size.height);
        let spare = |extent: Pixels, cell: Pixels, cells: u16| {
            ((extent - cell * f32::from(cells)) / 2.)
                .floor()
                .max(px(0.))
        };
        let left = spare(bounds.size.width, self.cell_width, size.cols);
        let top = spare(bounds.size.height, self.line_height, size.rows);
        Bounds::new(
            bounds.origin + point(left, top),
            gpui_kit::size(bounds.size.width - left, bounds.size.height - top),
        )
    }

    fn grid_size(self, width: Pixels, height: Pixels) -> Size {
        Size {
            cols: (width / self.cell_width).floor().clamp(2., 400.) as u16,
            rows: (height / self.line_height).floor().clamp(1., 200.) as u16,
        }
    }

    fn hit_cell(self, x: f32, y: f32, size: Size) -> Option<links::Cell> {
        let cell_width = f32::from(self.cell_width);
        let row_height = f32::from(self.line_height);
        if !x.is_finite()
            || !y.is_finite()
            || x < 0.
            || y < 0.
            || x >= cell_width * f32::from(size.cols)
            || y >= row_height * f32::from(size.rows)
        {
            return None;
        }
        Some(links::Cell {
            col: (x / cell_width).floor() as u16,
            row: (y / row_height).floor() as u16,
        })
    }
}

/// GPUI reports positive Y for upward wheel motion. Keep only the fractional
/// part across events; a large gesture must not become a long key backlog.
fn wheel_lines(remainder: &mut f32, delta: f32, alternate: bool) -> i32 {
    let total = *remainder + delta;
    if !total.is_finite() {
        *remainder = 0.;
        return 0;
    }
    let whole = total.trunc();
    *remainder = total - whole;
    let lines = whole as i32;
    if alternate {
        lines.clamp(-MAX_ALTERNATE_WHEEL_KEYS, MAX_ALTERNATE_WHEEL_KEYS)
    } else {
        lines
    }
}

fn alternate_wheel_input(engine: &mut Engine, lines: i32) -> Result<Vec<u8>> {
    let key = if lines > 0 { "up" } else { "down" };
    let mut input = Vec::new();
    for _ in 0..lines.unsigned_abs().min(MAX_ALTERNATE_WHEEL_KEYS as u32) {
        input.extend(
            engine.key(key, false, false, false)?.ok_or_else(|| {
                anyhow!("Ghostty did not encode {key} for alternate-screen wheel")
            })?,
        );
    }
    Ok(input)
}

fn wheel_button(lines: i32, horizontal: bool) -> EngineMouseButton {
    match (horizontal, lines > 0) {
        (false, true) => EngineMouseButton::WheelUp,
        (false, false) => EngineMouseButton::WheelDown,
        (true, true) => EngineMouseButton::WheelLeft,
        (true, false) => EngineMouseButton::WheelRight,
    }
}

fn link_modifier(modifiers: Modifiers, mac: bool) -> bool {
    !modifiers.shift
        && if mac {
            modifiers.platform
        } else {
            modifiers.control
        }
}

/// How a left click may open the link under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinkGesture {
    /// Ctrl/Cmd without Shift: the press stays local and its release opens,
    /// also over a program that takes the mouse.
    Modifier,
    /// No modifier while the program does not take the mouse: the press
    /// selects as usual, and a single click opens once no second click follows.
    Plain,
}

fn link_gesture(modifiers: Modifiers, mac: bool, reports_buttons: bool) -> Option<LinkGesture> {
    if link_modifier(modifiers, mac) {
        Some(LinkGesture::Modifier)
    } else if !reports_buttons && !modifiers.modified() {
        Some(LinkGesture::Plain)
    } else {
        None
    }
}

/// What a completed left release asks of the link opener.
enum LinkRelease {
    Open(WebUrl),
    /// A plain click that opens once the double-click window passes.
    AfterClickWindow,
}

fn append_wheel_reports(
    engine: &mut Engine,
    mut input: MouseInput,
    lines: i32,
    horizontal: bool,
    bytes: &mut Vec<u8>,
) -> Result<()> {
    if lines != 0 {
        input.button = Some(wheel_button(lines, horizontal));
        for _ in 0..lines.unsigned_abs() {
            bytes.extend(engine.mouse(input)?);
        }
    }
    Ok(())
}

fn engine_mouse_button(button: MouseButton) -> EngineMouseButton {
    match button {
        MouseButton::Left => EngineMouseButton::Left,
        MouseButton::Middle => EngineMouseButton::Middle,
        MouseButton::Right => EngineMouseButton::Right,
        MouseButton::Navigate(NavigationDirection::Back) => EngineMouseButton::Back,
        MouseButton::Navigate(NavigationDirection::Forward) => EngineMouseButton::Forward,
    }
}

fn pointer_buttons() -> [MouseButton; 5] {
    [
        MouseButton::Left,
        MouseButton::Middle,
        MouseButton::Right,
        MouseButton::Navigate(NavigationDirection::Back),
        MouseButton::Navigate(NavigationDirection::Forward),
    ]
}

fn mouse_modifiers(modifiers: Modifiers) -> MouseModifiers {
    MouseModifiers {
        shift: modifiers.shift,
        control: modifiers.control,
        alt: modifiers.alt,
        super_key: modifiers.platform,
    }
}

#[derive(Debug)]
pub enum Command {
    Input {
        generation: u64,
        bytes: Vec<u8>,
    },
    Resize(u16, u16),
    /// Make the session's PTY follow this window's sizes.
    TakeOver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Size {
    cols: u16,
    rows: u16,
}

struct BackgroundSpan {
    col: u16,
    width: u16,
    color: u32,
}

struct UnderlineSpan {
    col: u16,
    width: u16,
    color: u32,
}

struct ShapedRun {
    col: u16,
    line: ShapedLine,
}

struct CachedRow {
    last_frame: usize,
    backgrounds: Vec<BackgroundSpan>,
    underlines: Vec<UnderlineSpan>,
    runs: Vec<ShapedRun>,
    selected: Vec<Range<u16>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RunStyle {
    foreground: u32,
    bold: bool,
    italic: bool,
}

struct PendingAscii {
    col: u16,
    text: String,
    style: RunStyle,
}

pub struct Terminal {
    engine: Option<Engine>,
    /// On its way.
    snapshot: Option<Box<snapshot::Staged>>,
    /// Complete, but the user is still busy with what is shown.
    replacement: Option<Box<snapshot::Staged>>,
    commands: Box<dyn Fn(Command) -> std::result::Result<(), String>>,
    link: connection::Link,
    /// How many connections it has lost.
    losses: u64,
    dims: bool,
    silent: bool,
    /// The key that leads an agent's keyboard out of its list of subagents is on
    /// its way. A second one would stop the agent.
    pub(crate) leaves_list: bool,
    command_error: Option<String>,
    /// Somebody's input that the program has not put out anything after.
    asked: bool,
    surface: Entity<surface::Surface>,
    focus: FocusHandle,
    pane_bounds: Bounds<Pixels>,
    bounds: Bounds<Pixels>,
    metrics: TerminalMetrics,
    padding: (f32, f32),
    background_opacity: f32,
    geometry_ready: bool,
    presentation_epoch: u64,
    display_scale: f32,
    size_report_pending: bool,
    /// Zoom steps are arriving: the size is reported when this runs out.
    size_report_hold: Option<Task<()>>,
    /// A local pane resize was reported: the size marker waits for this before
    /// showing a mismatch so normal resize roundtrips do not flash hatching.
    size_marker_hold: Option<Task<()>>,
    resized_pixel_cell: Option<(u32, u32)>,
    /// The engine holds the frame from before a synchronized update: this
    /// releases it when that update, known by its number, takes too long.
    held_frame_release: Option<(u64, Task<()>)>,
    /// The family and size asked for; `face` and `fallback_face` follow it.
    font: TerminalFont,
    face: Font,
    /// The bundled face where `face` is another family: it draws the
    /// characters `face` has no glyph for.
    fallback_face: Option<FallbackFace>,
    /// The emulator's grid: the session's PTY size when its server decides
    /// sizes and told it, else the pane's.
    size: Size,
    /// The grid the pane holds, as last measured; this is what is reported.
    pane_size: Size,
    /// The session's PTY size from its server's latest `size` event.
    pty: Option<PtyGrid>,
    /// Rows the grid was moved up by in the last paint (a taller PTY).
    grid_shift: u16,
    /// While the view is a part of another one: the height of the pane alone
    /// and the rows on display. The program keeps the size of the full pane,
    /// so it does not redraw for a dialog.
    inset: Option<(Pixels, u16)>,
    /// The program leaves its cursor at the current choice, even if hidden.
    marks_choice: bool,
    /// Somebody has typed, clicked or scrolled here.
    used: bool,
    /// The user dictated here and has pressed no key since.
    dictated: bool,
    /// Whoever brings words for the program keeps here what is entered in the
    /// meantime. It is over as soon as they let go of it.
    queue: Weak<RefCell<Vec<Held>>>,
    /// What is missing in the line of the program.
    gaps: Vec<Gap>,
    draft: Draft,
    /// Follows the command that was last typed here for the user.
    follower: Option<Follower>,
    /// The user has cleared what it shows, and with it the prompt. Its program
    /// does not know that and has written nothing since.
    is_cleared: bool,
    generation: u64,
    composition: String,
    pointer: PointerGestures,
    links: links::State,
    link_origin: LinkOrigin,
    /// Opens a held plain click once the double-click window passes.
    link_open: Option<Task<()>>,
    scroll_remainder: f32,
    scroll_remainder_x: f32,
    scroll_route: Option<WheelRoute>,
    /// The scrollbar's thumb is held: where in the thumb, in pixels from its top.
    scrollbar_grab: Option<f32>,
    scrollbar_hovered: bool,
    /// The scrollbar is in view: after scrolling or with the pointer at the
    /// right edge, until `scrollbar_hide` runs out.
    scrollbar_shown: bool,
    scrollbar_hide: Option<Task<()>>,
    scroll_to_bottom: bool,
    /// Whether a program's clipboard write (OSC 52) reaches the system
    /// clipboard: the setting `terminal.allowOsc52Write`. Off until set.
    clipboard_writes: bool,
    /// The rows below the viewport the control last showed.
    scroll_bottom_shown: Option<u64>,
    /// The control on its way out, with the count it had.
    scroll_bottom_leaving: Option<(u64, Task<()>)>,
    focus_out_subscription: Option<Subscription>,
    activation_subscription: Option<Subscription>,
    search: Option<search::SearchUi>,
    search_active: bool,
    row_cache: HashMap<[u64; 2], CachedRow>,
    /// The textures of the images on screen, by image and its pixel generation.
    image_cache: HashMap<u32, (u64, Arc<RenderImage>)>,
    paint_sequence: usize,
    colors: TerminalColors,
    selection_foreground: u32,
    selection_background: u32,
    pub status: String,
    pub bytes: usize,
    pub frames: usize,
    content_revision: u64,
    painted_revision: u64,
    pub saw_smoke: bool,
    smoke_tail: String,
    pub last_paint: Option<Instant>,
    pub shaped_rows: u64,
    pub shaped_runs: u64,
    pub parse_micros: u64,
    pub paint_micros: u64,
}

impl Terminal {
    pub(crate) fn new(
        commands: impl Fn(Command) -> std::result::Result<(), String> + 'static,
        link_origin: LinkOrigin,
        cx: &mut Context<Self>,
    ) -> Self {
        let size = Size { cols: 80, rows: 24 };
        let font = TerminalFont::default();
        // GPUI font lookup takes concrete family names, not CSS generic families.
        let (face, fallback_face) = terminal_faces(&font, terminal_family(cx));
        let (engine, status) = match Engine::new(size.cols, size.rows) {
            Ok(engine) => (Some(engine), "Connecting…".into()),
            Err(error) => (None, format!("Terminal engine: {error:#}")),
        };
        Self {
            engine,
            snapshot: None,
            replacement: None,
            commands: Box::new(commands),
            link: connection::Link::default(),
            losses: 0,
            dims: false,
            silent: false,
            leaves_list: false,
            command_error: None,
            asked: false,
            surface: {
                let terminal = cx.entity();
                cx.new(|cx| surface::Surface::new(&terminal, cx))
            },
            focus: cx.focus_handle(),
            pane_bounds: Bounds::default(),
            bounds: Bounds::default(),
            metrics: TerminalMetrics::new(font.size, 1., 1.),
            padding: (0., 0.),
            background_opacity: 1.,
            geometry_ready: false,
            presentation_epoch: 0,
            display_scale: 1.,
            size_report_pending: false,
            size_report_hold: None,
            size_marker_hold: None,
            resized_pixel_cell: None,
            held_frame_release: None,
            font,
            face,
            fallback_face,
            size,
            pane_size: size,
            pty: None,
            grid_shift: 0,
            inset: None,
            marks_choice: false,
            used: false,
            dictated: false,
            queue: Weak::new(),
            gaps: Vec::new(),
            draft: Draft::default(),
            follower: None,
            is_cleared: false,
            generation: 0,
            composition: String::new(),
            pointer: PointerGestures::default(),
            links: links::State::default(),
            link_origin,
            link_open: None,
            scroll_remainder: 0.,
            scroll_remainder_x: 0.,
            scroll_route: None,
            scrollbar_grab: None,
            scrollbar_hovered: false,
            scrollbar_shown: false,
            scrollbar_hide: None,
            scroll_to_bottom: true,
            clipboard_writes: false,
            scroll_bottom_shown: None,
            scroll_bottom_leaving: None,
            focus_out_subscription: None,
            activation_subscription: None,
            search: None,
            // The standalone probe has no workspace focus coordinator.
            search_active: true,
            row_cache: HashMap::new(),
            image_cache: HashMap::new(),
            paint_sequence: 0,
            colors: TerminalColors::default(),
            selection_foreground: DEFAULT_SELECTION_FOREGROUND,
            selection_background: DEFAULT_SELECTION_BACKGROUND,
            status,
            bytes: 0,
            frames: 0,
            content_revision: 1,
            painted_revision: 0,
            saw_smoke: false,
            smoke_tail: String::new(),
            last_paint: None,
            shaped_rows: 0,
            shaped_runs: 0,
            parse_micros: 0,
            paint_micros: 0,
        }
    }

    /// Rebind the route of a surviving terminal after workspace geometry changes.
    /// Previously retained closures keep their original captured authority.
    pub(crate) fn replace_commands(
        &mut self,
        commands: impl Fn(Command) -> std::result::Result<(), String> + 'static,
    ) {
        self.commands = Box::new(commands);
        self.invalidate_presentation();
    }

    /// The view is shown in another window from now on: what it observed of
    /// the window it was in is observed anew at its next render.
    pub(crate) fn enter_window(&mut self) {
        self.focus_out_subscription = None;
        self.activation_subscription = None;
    }

    /// Capture only already measured geometry; this never lays out the engine
    /// or claims a visible route. The caller must retain at most its outgoing
    /// Screen's presentation and release it when that Screen's owner changes.
    pub(crate) fn presentation(&self, cx: &Context<Self>) -> Option<TerminalPresentation> {
        (self.geometry_ready
            && self.engine.is_some()
            && self.pane_size
                == self
                    .metrics
                    .grid_size(self.bounds.size.width, self.bounds.size.height)
            && self.size == self.target_size()
            && self.resized_pixel_cell == Some(self.metrics.pixel_cell(self.display_scale)))
        .then(|| TerminalPresentation {
            terminal: cx.entity(),
            geometry: self.paint_geometry(),
            epoch: self.presentation_epoch,
            display_scale: self.display_scale,
        })
    }

    fn invalidate_presentation(&mut self) {
        self.presentation_epoch = self.presentation_epoch.wrapping_add(1);
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(search) = self
            .search
            .as_ref()
            .filter(|search| self.search_active && search.open)
        {
            search.input.update(cx, |input, cx| input.focus(window, cx));
        } else {
            self.focus_pty(window, cx);
        }
    }

    pub(crate) fn focus_pty(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    pub fn painted_current(&self) -> bool {
        self.engine.is_some() && self.frames > 0 && self.painted_revision == self.content_revision
    }

    pub fn engine_ready(&self) -> bool {
        self.engine.is_some()
    }

    /// Stage the confirmed scale. The next visible layout measures the font
    /// before any painting, hit testing or PTY size claim uses new geometry.
    pub fn set_zoom(&mut self, scale: f32, cx: &mut Context<Self>) {
        let metrics = TerminalMetrics::new(self.font.size, scale, self.metrics.line_height_factor);
        if self.metrics.scale == metrics.scale {
            return;
        }
        self.restage(metrics, cx);
    }

    /// Stage another family or size, with the zoom's `scale` for that size.
    /// As after `set_zoom`, the next visible layout measures the face before
    /// any painting, hit testing or PTY size claim uses the new geometry,
    /// and the PTY learns a grid size that changed.
    pub(crate) fn set_font(&mut self, font: TerminalFont, scale: f32, cx: &mut Context<Self>) {
        let metrics = TerminalMetrics::new(font.size, scale, self.metrics.line_height_factor);
        if self.font == font && self.metrics.scale == metrics.scale {
            return;
        }
        if self.font != font {
            (self.face, self.fallback_face) = terminal_faces(&font, terminal_family(cx));
            self.font = font;
        }
        self.restage(metrics, cx);
    }

    /// Update theme-driven terminal presentation: default background opacity,
    /// inner padding (pixels before zoom) and line-height multiplier.
    pub(crate) fn apply_presentation_style(
        &mut self,
        opacity: f32,
        padding: (f32, f32),
        line_height: f32,
        cx: &mut Context<Self>,
    ) {
        let opacity = if opacity.is_finite() {
            opacity.clamp(0., 1.)
        } else {
            1.
        };
        let padding = (
            if padding.0.is_finite() {
                padding.0.clamp(0., 32.)
            } else {
                0.
            },
            if padding.1.is_finite() {
                padding.1.clamp(0., 32.)
            } else {
                0.
            },
        );
        let metrics = TerminalMetrics::new(self.font.size, self.metrics.scale, line_height);
        let geometry_changed = self.padding != padding
            || self.metrics.line_height_factor != metrics.line_height_factor;
        let opacity_changed = self.background_opacity != opacity;
        self.background_opacity = opacity;
        self.padding = padding;
        if geometry_changed {
            self.restage(metrics, cx);
        } else if opacity_changed {
            self.content_revision = self.content_revision.wrapping_add(1);
            cx.notify();
        }
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn ui_test_font(&self) -> (&Font, Pixels) {
        (&self.face, self.metrics.font_size)
    }

    /// As after an engine that could not be made.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn ui_test_lose_engine(&mut self) {
        self.engine = None;
        self.geometry_ready = false;
        self.resized_pixel_cell = None;
    }

    /// What it shows, up to date or not.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn ui_test_screen(&mut self) -> Option<crate::terminal_engine::Screen> {
        self.engine.as_mut()?.screen().ok()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn ui_test_colors(&self) -> TerminalColors {
        self.colors
    }

    fn restage(&mut self, metrics: TerminalMetrics, cx: &mut Context<Self>) {
        self.cancel_pointer();
        self.metrics = metrics;
        self.geometry_ready = false;
        self.invalidate_presentation();
        self.row_cache.clear();
        self.scroll_remainder = 0.;
        self.scroll_remainder_x = 0.;
        self.scroll_route = None;
        self.content_revision = self.content_revision.wrapping_add(1);
        cx.notify();
    }

    /// One zoom step of what may be several in a row. The grid follows at
    /// the next layout as after `set_zoom`; the PTY learns its size once no
    /// further step came for a moment, so a burst costs one resize.
    pub fn step_zoom(&mut self, scale: f32, cx: &mut Context<Self>) {
        if self.metrics.scale
            == TerminalMetrics::new(self.font.size, scale, self.metrics.line_height_factor).scale
        {
            return;
        }
        self.set_zoom(scale, cx);
        if self.size_marker_hold.is_some() {
            self.hold_size_marker(cx);
        }
        self.size_report_hold = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SIZE_REPORT_HOLD).await;
            let _ = this.update(cx, |this, cx| {
                this.size_report_hold = None;
                // A pane that is not shown has measured nothing: it reports
                // when it is laid out again.
                if this.size_report_pending {
                    if this.size_marker_hold.is_some() {
                        this.hold_size_marker(cx);
                    }
                    this.report_size();
                    cx.notify();
                }
            });
        }));
    }

    pub fn apply_colors(
        &mut self,
        colors: TerminalColors,
        selection_foreground: u32,
        selection_background: u32,
        cx: &mut Context<Self>,
    ) -> std::result::Result<(), String> {
        if self.colors == colors
            && self.selection_foreground == selection_foreground
            && self.selection_background == selection_background
        {
            return Ok(());
        }
        if let Some(engine) = self.engine.as_mut() {
            if let Err(error) = engine.apply_colors(colors) {
                self.status = format!("Terminal colors: {error:#}");
                return Err(self.status.clone());
            }
        }
        self.colors = colors;
        self.selection_foreground = selection_foreground;
        self.selection_background = selection_background;
        self.row_cache.clear();
        self.content_revision += 1;
        cx.notify();
        Ok(())
    }

    pub fn feed(&mut self, bytes: &[u8], replay: bool, cx: &mut Context<Self>) {
        self.start_over(cx);
        self.is_cleared = false;
        // What comes once more is about earlier commands as well.
        self.follower.take_if(|_| replay);
        if let Some(follower) = &mut self.follower {
            follower.feed(bytes);
        }
        let answered = self.feed_replacement(bytes, replay, cx);
        if self.bytes == 0 {
            // Until then its pane says that it opens.
            cx.notify();
        }
        self.bytes += bytes.len();
        let started = Instant::now();
        let result = self
            .engine
            .as_mut()
            .ok_or_else(|| anyhow!("Terminal engine is unavailable"))
            .and_then(|engine| engine.feed(bytes, replay || answered));
        self.parse_micros = self
            .parse_micros
            .saturating_add(u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX));
        let copied = self.engine.as_mut().and_then(Engine::take_clipboard_write);
        self.apply_effects(result, copied, cx);
        if self.engine.is_none() {
            return;
        }
        self.links.output_changed();
        self.content_revision += 1;
        self.smoke_tail.push_str(&String::from_utf8_lossy(bytes));
        self.saw_smoke |= self.smoke_tail.contains("SPLITTY_GPUI_SMOKE_OK");
        if self.smoke_tail.len() > 4096 {
            let mut start = self.smoke_tail.len() - 2048;
            while !self.smoke_tail.is_char_boundary(start) {
                start += 1;
            }
            self.smoke_tail.drain(..start);
        }
        self.search_wake(cx);
        self.watch_held_frame(cx);
        cx.emit(Output);
        let answers = std::mem::take(&mut self.asked);
        self.surface
            .update(cx, |surface, cx| surface.output(answers, cx));
    }

    /// What live output asks for: an answer to the program, or a text on the
    /// clipboard. An engine yields that text only for live output and only
    /// while writes are allowed; nothing is ever read back to the program.
    fn apply_effects(
        &mut self,
        result: Result<Vec<u8>>,
        copied: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(reply) = self.output(result) {
            self.reply(reply);
        }
        if let Some(text) = copied.filter(|_| self.clipboard_writes) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Keep one timer per synchronized update. A program that never ends its
    /// update, or a session that ends inside one, shows its output when the
    /// timer runs out; an update that ended takes its timer along.
    fn watch_held_frame(&mut self, cx: &mut Context<Self>) {
        // A replacement may be ahead of the visible screen while the
        // user is reading scrollback. Both follow the same live stream.
        let hold = self
            .current()
            .and_then(Engine::pending_update)
            .or_else(|| self.engine.as_ref().and_then(Engine::pending_update));
        let Some(hold) = hold else {
            self.held_frame_release = None;
            return;
        };
        if matches!(self.held_frame_release, Some((watched, _)) if watched == hold) {
            return;
        }
        let release = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(SYNCHRONIZED_UPDATE_TIMEOUT)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.held_frame_release = None;
                if let Some(engine) = this.engine.as_mut() {
                    engine.expire_update();
                }
                if this.replacement.is_some() {
                    if let Some(current) = this.current_mut() {
                        current.expire_update();
                    }
                }
                this.content_revision = this.content_revision.wrapping_add(1);
                cx.notify();
            });
        });
        self.held_frame_release = Some((hold, release));
    }

    pub fn reset(&mut self, generation: u64, cx: &mut Context<Self>) {
        self.snapshot = None;
        self.replacement = None;
        self.cancel_pointer();
        self.geometry_ready = false;
        self.invalidate_presentation();
        self.resized_pixel_cell = None;
        self.generation = generation;
        self.frames = 0;
        self.content_revision += 1;
        self.painted_revision = 0;
        self.row_cache.clear();
        self.composition.clear();
        self.saw_smoke = false;
        self.smoke_tail.clear();
        self.scroll_remainder = 0.;
        self.scroll_remainder_x = 0.;
        self.scroll_route = None;
        self.held_frame_release = None;
        self.size_marker_hold = None;
        (self.follower, self.is_cleared) = (None, false);
        let result = if let Some(engine) = self.engine.as_mut() {
            engine.reset()
        } else {
            Engine::new(self.size.cols, self.size.rows).and_then(|mut engine| {
                engine.set_clipboard_writes(self.clipboard_writes);
                engine.apply_colors(self.colors)?;
                self.engine = Some(engine);
                Ok(())
            })
        };
        if let Err(error) = result {
            self.engine = None;
            self.status = format!("Terminal engine reset: {error:#}");
        }
        self.search_reset(cx);
        cx.notify();
    }

    /// Ownership changed while the terminal entity survived. Its old bounds
    /// cannot claim a size for the new location, even if both grids are equal.
    pub fn invalidate_size_report(&mut self, cx: &mut Context<Self>) {
        self.cancel_pointer();
        self.geometry_ready = false;
        self.invalidate_presentation();
        self.size_report_pending = true;
        self.redraw(cx);
    }

    pub(crate) fn redraw(&mut self, cx: &mut Context<Self>) {
        self.row_cache.clear();
        self.content_revision = self.content_revision.wrapping_add(1);
        cx.notify();
    }

    pub fn report_size(&mut self) {
        if self.geometry_ready
            && self.send(Command::Resize(self.pane_size.cols, self.pane_size.rows))
        {
            self.size_report_pending = false;
        }
    }

    /// The session's PTY size changed, as its server's policy set it. The
    /// emulator takes it now, before the output written at that size.
    pub(crate) fn set_pty_size(&mut self, pty: Option<PtyGrid>, cx: &mut Context<Self>) {
        if pty.is_none_or(|pty| (pty.cols, pty.rows) == (self.pane_size.cols, self.pane_size.rows))
        {
            self.size_marker_hold = None;
        }
        if self.pty == pty {
            return;
        }
        self.pty = pty;
        self.invalidate_presentation();
        let target = self.target_size();
        if target != self.size {
            match self.resized_pixel_cell {
                Some(pixel_cell) => self.resize_engine(target, pixel_cell, cx),
                None => self.resize_before_layout(target),
            }
        }
        cx.notify();
    }

    /// Keep the size marker hidden briefly after a local pane resize so the
    /// normal server resize roundtrip does not flash the multi-client hatching.
    fn hold_size_marker(&mut self, cx: &mut Context<Self>) {
        self.size_marker_hold = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SIZE_MARKER_GRACE).await;
            let _ = this.update(cx, |this, cx| {
                this.size_marker_hold = None;
                cx.notify();
            });
        }));
    }

    /// A view without a layout yet (new, or reset for a reconnect) takes the
    /// PTY's grid at once: the replay that follows was written at that size
    /// and may arrive before the first layout. The layout still resizes the
    /// emulator with the real cell size and reports the pane's size.
    fn resize_before_layout(&mut self, size: Size) {
        let pixel_cell = self.metrics.pixel_cell(self.display_scale);
        self.resize_replacement(size, pixel_cell);
        let resized = self
            .engine
            .as_mut()
            .map(|engine| engine.resize(size.cols, size.rows, pixel_cell.0, pixel_cell.1));
        // The program has this size already: an answer to the resize is not sent.
        if resized.is_some_and(|reply| self.output(reply).is_some()) {
            self.size = size;
            self.grid_shift = self.grid_shift.min(size.rows.saturating_sub(1));
            self.row_cache.clear();
            self.content_revision += 1;
        }
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn ui_test_scrollback(&self) -> Option<crate::terminal_engine::Scrollback> {
        self.scrollback()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn pty_size(&self) -> Option<PtyGrid> {
        self.pty
    }

    /// What the pane shows of a PTY size that differs from its own.
    pub(crate) fn size_marker(&self) -> Option<SizeMarker> {
        if self.size_marker_hold.is_some() {
            return None;
        }
        SizeMarker::new(self.pane_size, self.pty)
    }

    /// Ask the server to use this window's sizes for the session.
    fn take_over_size(&mut self) {
        if self.size_marker().is_some_and(|marker| marker.takeover) {
            self.send(Command::TakeOver);
        }
    }

    /// The grid the emulator should have: the PTY's, else the pane's.
    fn target_size(&self) -> Size {
        self.pty.map_or(self.pane_size, |pty| Size {
            cols: pty.cols,
            rows: pty.rows,
        })
    }

    fn paint_geometry(&self) -> PaintGeometry {
        PaintGeometry {
            pane_bounds: self.pane_bounds,
            content_bounds: self.bounds,
            metrics: self.metrics,
            grid: self.size,
            shift: self.grid_shift,
            marked: self
                .size_marker()
                .map(|marker| marker.marked)
                .unwrap_or_default(),
        }
    }

    /// How far a taller grid is moved up, in pixels.
    fn grid_offset(&self) -> Pixels {
        self.metrics.line_height * f32::from(self.grid_shift)
    }

    /// Resize the emulator's grid; on success it is the current geometry.
    fn resize_engine(&mut self, size: Size, pixel_cell: (u32, u32), cx: &mut Context<Self>) {
        self.resize_replacement(size, pixel_cell);
        self.row_cache.clear();
        let result = self
            .engine
            .as_mut()
            .map(|engine| engine.resize(size.cols, size.rows, pixel_cell.0, pixel_cell.1));
        if result.as_ref().is_some_and(|reply| reply.is_ok()) {
            self.resized_pixel_cell = Some(pixel_cell);
            self.size = size;
            self.grid_shift = self.grid_shift.min(size.rows.saturating_sub(1));
            self.geometry_ready = true;
        }
        if let Some(reply) = result.and_then(|result| self.output(result)) {
            self.reply(reply);
        }
        self.content_revision += 1;
        self.search_wake(cx);
        // The resize ended a hold; its timer must not cut the next short.
        self.watch_held_frame(cx);
    }

    fn send(&mut self, command: Command) -> bool {
        let is_input = matches!(&command, Command::Input { .. });
        // The size goes to the next connection, which has to know it.
        if self.link == connection::Link::Lost || is_input && self.is_away() {
            return false;
        }
        let action = match &command {
            Command::Input { .. } => "Input",
            Command::Resize(..) => "Resize",
            Command::TakeOver => "Size takeover",
        };
        if let Command::Input { bytes, .. } = &command {
            if bytes.len() > MAX_INPUT {
                self.reject_command("Input exceeds the 64 KiB limit".into());
                return false;
            }
        }
        match (self.commands)(command) {
            Ok(()) if is_input => {
                self.asked = true;
                self.command_error = None;
                true
            }
            Ok(()) => true,
            Err(error) => {
                self.reject_command(format!("{action} not sent: {error}"));
                false
            }
        }
    }

    fn reject_command(&mut self, error: String) {
        self.status.clone_from(&error);
        self.command_error = Some(error);
    }

    fn send_bytes(&mut self, bytes: Vec<u8>) -> bool {
        if bytes.is_empty() {
            return false;
        }
        let engine = self.engine.as_ref();
        let is_fullscreen =
            engine.is_some_and(|engine| engine.is_alternate_screen().unwrap_or(false));
        self.draft.follow(&bytes, is_fullscreen);
        self.send(Command::Input {
            generation: self.generation,
            bytes,
        })
    }

    /// What the terminal answers its program by itself. Nobody uses it for that.
    fn reply(&mut self, bytes: Vec<u8>) {
        let asked = self.asked;
        let draft = std::mem::take(&mut self.draft);
        self.send_bytes(bytes);
        (self.asked, self.draft) = (asked, draft);
    }

    fn output(&mut self, result: Result<Vec<u8>>) -> Option<Vec<u8>> {
        match result {
            Ok(bytes) => Some(bytes),
            Err(error) => {
                self.status = format!("Terminal engine: {error:#}");
                None
            }
        }
    }

    /// The viewport's place in the scrollback; none on the alternate screen,
    /// which has no history to move through.
    fn scrollback(&self) -> Option<Scrollback> {
        self.engine.as_ref()?.shown_scrollback().ok().flatten()
    }

    /// Apply `terminal.allowOsc52Write`: off, the engine refuses a program's
    /// clipboard write; on, the text of a write in live output is copied.
    pub(crate) fn set_clipboard_writes(&mut self, allowed: bool) {
        self.clipboard_writes = allowed;
        if let Some(engine) = self.engine.as_mut() {
            engine.set_clipboard_writes(allowed);
        }
    }

    pub(crate) fn set_scroll_to_bottom(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.scroll_to_bottom != shown {
            self.scroll_to_bottom = shown;
            cx.notify();
        }
    }

    /// Bring the scrollbar into view; it leaves again shortly after unless
    /// the pointer is on it or holds its thumb.
    fn reveal_scrollbar(&mut self, cx: &mut Context<Self>) {
        if !self.scrollbar_shown {
            self.scrollbar_shown = true;
            cx.notify();
        }
        self.scrollbar_hide = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SCROLLBAR_LINGER).await;
            let _ = this.update(cx, |this, cx| {
                this.scrollbar_hide = None;
                if this.scrollbar_grab.is_none() && !this.scrollbar_hovered {
                    this.scrollbar_shown = false;
                    cx.notify();
                }
            });
        }));
    }

    /// Move the held thumb so that the grabbed point follows the pointer.
    fn drag_scrollbar(&mut self, pointer_y: Pixels, cx: &mut Context<Self>) {
        let (Some(grab), Some(scrollback)) = (self.scrollbar_grab, self.scrollback()) else {
            return;
        };
        let track = f32::from(self.bounds.size.height);
        let top = f32::from(pointer_y - self.bounds.origin.y) - grab;
        let offset = scrollbar::offset_at(track, scrollback, top);
        if offset == scrollback.offset {
            return;
        }
        let result = self
            .engine
            .as_mut()
            .map(|engine| engine.scroll_to_row(offset));
        self.operation(result);
        self.links.cancel();
        self.search_wake(cx);
        cx.notify();
    }

    /// A press on the scrollbar: on the thumb it takes hold of it, beside it
    /// the thumb comes under the pointer first.
    fn press_scrollbar(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if event.button != MouseButton::Left {
            return;
        }
        let track = f32::from(self.bounds.size.height);
        let Some(thumb) = self
            .scrollback()
            .and_then(|scrollback| scrollbar::thumb(track, scrollback))
        else {
            return;
        };
        let pointer = f32::from(event.position.y - self.bounds.origin.y);
        let inside = pointer - thumb.top;
        self.scrollbar_grab = Some(if (0. ..=thumb.height).contains(&inside) {
            inside
        } else {
            thumb.height / 2.
        });
        self.drag_scrollbar(event.position.y, cx);
        self.reveal_scrollbar(cx);
        cx.notify();
    }

    fn release_scrollbar(&mut self, cx: &mut Context<Self>) {
        if self.scrollbar_grab.take().is_some() {
            self.reveal_scrollbar(cx);
            cx.notify();
        }
    }

    fn scroll_to_newest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_to_end(cx);
        self.focus_pty(window, cx);
    }

    /// Whether the view shows what a key meets now: it is not scrolled back,
    /// and nothing newer waits until the user is done with a search or a
    /// selection.
    pub(crate) fn shows_newest(&self) -> bool {
        self.replacement.is_none() && self.scrollback().is_none_or(|it| it.behind() == 0)
    }

    /// Show that, whatever the user is doing with what was there.
    pub(crate) fn show_newest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(stage) = self.replacement.take() {
            self.cancel_pointer();
            self.show_replacement(stage, window, cx);
        }
        self.scroll_to_end(cx);
    }

    fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        let result = self.engine.as_mut().map(Engine::scroll_bottom);
        self.operation(result);
        self.links.cancel();
        self.search_wake(cx);
        cx.notify();
    }

    fn scrollbar(&self, scrollback: Scrollback, cx: &mut Context<Self>) -> Option<AnyElement> {
        let held = self.scrollbar_grab.is_some();
        if !held && !self.scrollbar_shown {
            return None;
        }
        let thumb = scrollbar::thumb(f32::from(self.bounds.size.height), scrollback)?;
        let lit = held || self.scrollbar_hovered;
        let alpha = if held {
            0xb0
        } else if lit {
            0x80
        } else {
            0x38
        };
        Some(
            div()
                .id("terminal-scrollbar")
                .debug_selector(|| "terminal-scrollbar".into())
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(scrollbar::TRACK_WIDTH))
                .on_any_mouse_down(
                    cx.listener(|this, event, _, cx| this.press_scrollbar(event, cx)),
                )
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.scrollbar_hovered = *hovered;
                    this.reveal_scrollbar(cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .absolute()
                        .top(px(thumb.top))
                        .right(px(2.))
                        .w(px(if lit { 6. } else { 4. }))
                        .h(px(thumb.height))
                        .rounded_full()
                        .bg(rgba((self.colors.foreground << 8) | alpha)),
                )
                .with_animation(
                    "terminal-scrollbar-in",
                    Animation::new(SCROLLBAR_FADE_IN),
                    |scrollbar, shown| scrollbar.opacity(shown),
                )
                .into_any_element(),
        )
    }

    /// The control that returns to the newest rows, with how many rows lie
    /// below the viewport. It comes in from below and leaves the same way;
    /// on its way out it takes no clicks.
    fn scroll_bottom_control(
        &self,
        behind: u64,
        leaving: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors;
        let control = div()
            .absolute()
            .right(px(20.))
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py(px(3.))
            .border_1()
            .border_color(rgb(colors.ansi[8]))
            .rounded_sm()
            .bg(rgb(colors.background))
            .text_color(rgb(colors.foreground))
            .text_size(rems(11. / 16.))
            .child("↓")
            .child(scrollbar::count_label(behind));
        // Rises six pixels into its place while it becomes opaque.
        fn place<E: Styled>(control: E, shown: f32) -> E {
            control.opacity(shown).bottom(px(2. + 6. * shown))
        }
        if leaving {
            return control
                .with_animation(
                    "terminal-scroll-bottom-out",
                    Animation::new(SCROLL_BOTTOM_OUT),
                    |control, gone| place(control, 1. - gone),
                )
                .into_any_element();
        }
        control
            .id("terminal-scroll-bottom")
            .debug_selector(|| "terminal-scroll-bottom".into())
            .cursor_pointer()
            .hover(|control| control.border_color(rgb(colors.foreground)))
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| this.scroll_to_newest(window, cx)))
            .with_animation(
                "terminal-scroll-bottom-in",
                Animation::new(SCROLL_BOTTOM_IN),
                place,
            )
            .into_any_element()
    }

    /// The PTY size another client set, in the pane's top right corner, in
    /// the look of the control above. A click takes the size over unless the
    /// policy is `smallest`.
    fn size_badge(&self, marker: SizeMarker, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.colors;
        let tooltip = SharedString::from(marker.tooltip());
        let badge = div()
            .id("terminal-size-marker")
            .debug_selector(|| "terminal-size-marker".into())
            .absolute()
            .top(px(6.))
            .right(px(20.))
            .px_2()
            .py(px(3.))
            .border_1()
            .border_dashed()
            .border_color(rgb(colors.ansi[8]))
            .rounded_sm()
            .bg(rgb(colors.background))
            .text_color(rgb(colors.ansi[8]))
            .text_size(rems(11. / 16.))
            .font_family(terminal_family(cx))
            .child(marker.label)
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
            })
            // The terminal's own pointer gestures stay out of it.
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation());
        if !marker.takeover {
            return badge.into_any_element();
        }
        badge
            .cursor_pointer()
            .hover(|badge| {
                badge
                    .border_color(rgb(colors.foreground))
                    .text_color(rgb(colors.foreground))
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.take_over_size();
                this.focus_pty(window, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    fn operation(&mut self, result: Option<Result<()>>) {
        if let Some(Err(error)) = result {
            self.status = format!("Terminal engine: {error:#}");
        }
    }

    /// The user has entered this here, or in a view that shows this terminal.
    fn entered(&mut self, entered: Entered, is_enter: bool, cx: &mut Context<Self>) {
        self.used = true;
        if let Some(follower) = &mut self.follower {
            follower.is_touched = true;
        }
        if self.refuses_input(cx) {
            return;
        }
        if self.is_inset() {
            return cx.emit(entered);
        }
        if let Some(queue) = self.queue.upgrade() {
            return queue.borrow_mut().push(Held::new(entered, is_enter));
        }
        // The user has seen the line, and the next one is whole again.
        let is_stop = matches!(&entered, Entered::Key(bytes) if bytes == b"\x03");
        if is_enter || is_stop {
            self.gaps.clear();
        }
        self.enter(entered, cx);
    }

    pub(crate) fn dropped(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let paths = paths.paths().to_vec();
        match self.queue.upgrade() {
            _ if paths.is_empty() => {}
            Some(queue) => queue.borrow_mut().push(Held::Drop(paths)),
            None => cx.emit(FileDrop(paths)),
        }
    }

    /// What is entered from now on waits in this queue.
    pub(crate) fn hold(&mut self, queue: &Rc<RefCell<Vec<Held>>>) {
        self.queue = Rc::downgrade(queue);
    }

    /// No Enter that has waited runs the line without this.
    pub(crate) fn lacks(&mut self, gap: Gap) {
        self.gaps.push(gap);
    }

    pub(crate) fn has_gap(&self) -> bool {
        let is_there = |gap: &Gap| gap.as_ref().is_none_or(|words| words.strong_count() > 0);
        self.gaps.iter().any(is_there)
    }

    /// Whether another view shows the end of it, and decides what it gets.
    pub(crate) fn is_inset(&self) -> bool {
        self.inset.is_some()
    }

    /// The program gets it. False where it does not.
    pub(crate) fn enter(&mut self, entered: Entered, cx: &mut Context<Self>) -> bool {
        self.dictated = false;
        match entered {
            Entered::Key(bytes) => self.send_bytes(bytes),
            Entered::Text(text) => text.is_empty() || self.send_bytes(text.into_bytes()),
            Entered::Paste(item) => match pasted(&item) {
                Pasted::Text(text) => self.paste_text(&text),
                Pasted::Files(files) => {
                    cx.emit(FilePaste(files));
                    true
                }
                Pasted::Nothing => true,
            },
        }
    }

    /// Whether the program enabled bracketed paste; without an engine, no.
    pub(crate) fn bracketed_paste(&self) -> bool {
        self.current()
            .is_some_and(|engine| engine.bracketed_paste().unwrap_or(false))
    }

    /// False where the program does not get it.
    pub(crate) fn paste_text(&mut self, text: &str) -> bool {
        let result = self.current_mut().map(|engine| engine.paste(text));
        let reply = result.and_then(|result| self.output(result));
        // One bounded message keeps bracketed-paste framing intact.
        let is_taken = reply.is_some_and(|reply| self.send_bytes(reply));
        if !is_taken {
            self.lacks(None);
        }
        is_taken
    }

    pub(crate) fn dictated(&self) -> bool {
        self.dictated
    }

    /// Words of a dictation are on their way to the program.
    pub(crate) fn awaits_words(&self) -> bool {
        self.queue.strong_count() > 0
    }

    /// Text without control characters that was not typed, as one paste. False
    /// where it goes nowhere.
    pub(crate) fn take_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if text.len() > MAX_INPUT || self.is_inset() || self.refuses_input(cx) {
            return false;
        }
        self.used = true;
        let result = self.engine.as_mut().map(Engine::scroll_bottom);
        self.operation(result);
        self.dictated = text.is_empty() || self.paste_text(text);
        cx.notify();
        self.dictated
    }

    /// Show the end of the screen in a part of another view. The program keeps
    /// the size it has in the pane alone, whose height is given here.
    pub(crate) fn set_inset(&mut self, full: Option<Pixels>, cx: &mut Context<Self>) {
        if self.inset.map(|(full, _)| full) != full {
            if !self.is_inset() {
                cx.emit(Inset);
            }
            self.inset = full.map(|full| (full, self.pane_size.rows));
            self.cancel_pointer();
            self.invalidate_presentation();
            self.redraw(cx);
        }
    }

    /// Another view covers the pane. The program has its size all the same.
    pub(crate) fn cover(
        &mut self,
        pane: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.layout(pane, window, cx);
    }

    pub(crate) fn set_marks_choice(&mut self, marks: bool) {
        self.marks_choice = marks;
    }

    pub(crate) fn used(&self) -> bool {
        self.used
    }

    /// What happened here so far does not count as use.
    pub(crate) fn unused(&mut self) {
        self.used = false;
    }

    /// The user has begun a line here and not sent it.
    pub(crate) fn has_draft(&self) -> bool {
        !self.draft.is_empty() || self.awaits_words()
    }

    /// A command is about to be typed here. `progress` tells of it from now on.
    pub(crate) fn follow_command(&mut self) {
        self.follower = Some(Follower::new());
    }

    pub(crate) fn progress(&self) -> Progress {
        let follower = self.follower.as_ref();
        follower.map_or(Progress::Unknown, |follower| follower.progress)
    }

    /// Whether the user has typed something here since that command.
    pub(crate) fn is_touched(&self) -> bool {
        self.follower.as_ref().is_some_and(|it| it.is_touched)
    }

    pub(crate) fn is_cleared(&self) -> bool {
        self.is_cleared
    }

    pub(crate) fn row_height(&self) -> Pixels {
        self.metrics.line_height
    }

    pub(crate) fn has_focus(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// The active screen as text, wherever the view is scrolled to. None while
    /// it lacks output, since nobody can tell then what the program shows.
    pub(crate) fn screen(&mut self) -> Option<std::rc::Rc<crate::terminal_engine::Screen>> {
        if !self.up_to_date() {
            return None;
        }
        self.current_mut()?.active_text().ok()
    }

    /// Whether something is written in this part of the window, or nobody can
    /// tell.
    pub(crate) fn is_written_in(&mut self, part: Bounds<Pixels>) -> bool {
        let Some(screen) = self.screen() else {
            return true;
        };
        let (width, height) = (self.metrics.cell_width, self.metrics.line_height);
        let corner = self.bounds.origin - point(px(0.), self.grid_offset());
        screen.rows.iter().enumerate().any(|(n, row)| {
            // Some of them take two cells.
            let cells = |text: &str| -> usize {
                let cells = text.chars().map(|c| if c.is_ascii() { 1 } else { 2 });
                cells.sum()
            };
            let text = row.trim_start();
            let blank = row.chars().count() - text.chars().count();
            let from = corner + point(width * blank as f32, height * n as f32);
            let written = Bounds::new(from, size(width * cells(text) as f32, height));
            !text.is_empty() && written.intersects(&part)
        })
    }

    /// Type a key as the program in the terminal expects it.
    pub(crate) fn press(&mut self, key: &str, control: bool) -> bool {
        self.press_key(key, control, false)
    }

    pub(crate) fn press_key(&mut self, key: &str, control: bool, shift: bool) -> bool {
        self.dictated = false;
        let bytes = self
            .current_mut()
            .map(|engine| engine.key(key, control, false, shift))
            .and_then(|result| result.ok().flatten());
        bytes.is_some_and(|bytes| self.send_bytes(bytes))
    }

    /// Type text without control characters, or paste it as one block.
    pub(crate) fn type_text(&mut self, text: &str, paste: bool) -> bool {
        let mut bytes = text.as_bytes().to_vec();
        if paste && self.bracketed_paste() {
            bytes.splice(0..0, *b"\x1b[200~");
            bytes.extend_from_slice(b"\x1b[201~");
        }
        self.send_bytes(bytes)
    }

    pub(crate) fn context_menu_is_current(&self, request: &ContextMenuRequest) -> bool {
        self.generation == request.generation && self.engine.is_some()
    }

    pub(crate) fn has_selection(&mut self) -> bool {
        self.engine
            .as_mut()
            .and_then(|engine| engine.selection_text().ok().flatten())
            .is_some_and(|text| !text.is_empty())
    }

    /// The selected text, if any.
    pub(crate) fn selection(&mut self) -> Option<String> {
        self.engine
            .as_mut()
            .and_then(|engine| engine.selection_text().ok().flatten())
    }

    pub(crate) fn local_action(
        &mut self,
        action: LocalAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.used = true;
        match action {
            LocalAction::Copy => {
                let result = self.engine.as_mut().map(Engine::selection_text);
                if let Some(Ok(Some(text))) = result.as_ref() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                }
                if let Some(Err(error)) = result {
                    self.status = format!("Terminal selection: {error:#}");
                }
            }
            LocalAction::Paste => {
                if let Some(item) = cx.read_from_clipboard() {
                    self.entered(Entered::Paste(item), false, cx);
                }
                cx.notify();
            }
            LocalAction::Find => self.open_search(window, cx),
            LocalAction::ClearBuffer => {
                let follower = self.follower.take();
                self.feed(b"\x1b[2J\x1b[3J\x1b[H", true, cx);
                (self.follower, self.is_cleared) = (follower, true);
            }
            LocalAction::Scroll(step) => {
                let page = i32::from(self.size.rows.saturating_sub(1).max(1));
                let result = self.engine.as_mut().map(|engine| match step {
                    ScrollStep::PageUp => engine.scroll(page),
                    ScrollStep::PageDown => engine.scroll(-page),
                    ScrollStep::Top => engine.scroll_to_row(0),
                    ScrollStep::Bottom => engine.scroll_bottom(),
                });
                self.operation(result);
                self.links.cancel();
                self.search_wake(cx);
                self.reveal_scrollbar(cx);
                cx.notify();
            }
        }
    }

    /// Whether the program shows the alternate screen, which has no
    /// scrollback of its own: there, scroll keys are the program's.
    fn alternate_screen(&self) -> bool {
        self.engine
            .as_ref()
            .is_some_and(|engine| engine.is_alternate_screen().unwrap_or(false))
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if crate::keys::types_with_alt_gr(event) {
            return;
        }
        let key = &event.keystroke;
        let action =
            crate::keys::command(key, window.modifiers().shift, cx.keyboard_layout().id(), cx)
                .and_then(key_action);
        if let Some(LocalAction::Find) = action {
            self.local_action(LocalAction::Find, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.search_input_focused(window, cx) {
            if key.key == "escape" {
                self.close_search(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        match action {
            Some(LocalAction::Scroll(_)) if self.alternate_screen() => {}
            Some(action) => {
                self.local_action(action, window, cx);
                cx.stop_propagation();
                return;
            }
            None => {}
        }
        // A program's own Ctrl+V reads the clipboard of the machine it runs
        // on. An image or file on this one goes to the pane's server instead;
        // anything else stays the terminal's Ctrl+V.
        if key.key == "v"
            && key.modifiers.control
            && !key.modifiers.shift
            && !key.modifiers.alt
            && !key.modifiers.platform
            && !cx.platform_info().is_mac()
        {
            let files = |item: &ClipboardItem| matches!(pasted(item), Pasted::Files(_));
            if let Some(item) = cx.read_from_clipboard().filter(files) {
                self.entered(Entered::Paste(item), false, cx);
                cx.stop_propagation();
                return;
            }
        }
        if crate::keys::belongs_to_system(key, crate::keys::platform(cx)) {
            return;
        }
        if self.refuses_input(cx) {
            cx.stop_propagation();
            return;
        }
        // After commands, leave Option text and dead keys to macOS unless
        // the current layout and keyboard settings select terminal Alt.
        if key.modifiers.alt
            && cx.platform_info().is_mac()
            && !key.modifiers.control
            && !key.modifiers.platform
            && !key.modifiers.function
            && key
                .key_char
                .as_deref()
                .is_some_and(|text| !text.contains(char::is_control))
            && !crate::keys::keymap(cx)
                .option_as_alt()
                .enabled(cx.keyboard_layout().id())
        {
            return;
        }
        let result = self.current_mut().map(|engine| {
            engine.key(
                &key.key,
                key.modifiers.control,
                key.modifiers.alt,
                key.modifiers.shift,
            )
        });
        match result {
            Some(Ok(Some(bytes))) => {
                let result = self.engine.as_mut().map(Engine::scroll_bottom);
                self.operation(result);
                self.links.cancel();
                self.search_wake(cx);
                self.entered(Entered::Key(bytes), key.key == "enter", cx);
                window.notify_text_input_changed(&self.focus);
                cx.stop_propagation();
                cx.notify();
            }
            Some(Err(error)) => self.status = format!("Terminal key: {error:#}"),
            _ => {}
        }
        // Printable text is delivered by the platform input handler, including IME/dead keys.
    }

    fn cell_at(&self, position: Point<Pixels>) -> (u16, u16) {
        let col = ((position.x - self.bounds.left()) / self.metrics.cell_width)
            .floor()
            .clamp(0., f32::from(self.size.cols - 1)) as u16;
        let row = ((position.y - self.bounds.top() + self.grid_offset()) / self.metrics.line_height)
            .floor()
            .clamp(0., f32::from(self.size.rows - 1)) as u16;
        (col, row)
    }

    fn link_cell_at(&self, position: Point<Pixels>) -> Option<links::Cell> {
        if !self.geometry_ready {
            return None;
        }
        let x = f32::from(position.x - self.bounds.left());
        let y = f32::from(position.y - self.bounds.top());
        if x >= f32::from(self.bounds.size.width) || y >= f32::from(self.bounds.size.height) {
            return None;
        }
        self.metrics
            .hit_cell(x, y + f32::from(self.grid_offset()), self.size)
    }

    fn link_at(&mut self, cell: links::Cell) -> Option<links::Target> {
        match self.engine.as_mut()?.link_at(cell.col, cell.row) {
            Ok(Some(hit)) => links::Target::allowed(hit),
            Ok(None) => None,
            Err(error) => {
                self.status = format!("Terminal link: {error:#}");
                None
            }
        }
    }

    /// Whether a left click with `modifiers` may open a link now.
    fn current_link_gesture(&mut self, modifiers: Modifiers, mac: bool) -> Option<LinkGesture> {
        if link_modifier(modifiers, mac) {
            return Some(LinkGesture::Modifier);
        }
        if modifiers.modified() {
            return None;
        }
        let reports_buttons = self.pointer_policy()?.reports_buttons();
        link_gesture(modifiers, mac, reports_buttons)
    }

    fn hover_link(&mut self, position: Point<Pixels>, modifiers: Modifiers, mac: bool) -> bool {
        if self.current_link_gesture(modifiers, mac).is_none() {
            return self.links.cancel_hover();
        }
        let Some(cell) = self.link_cell_at(position) else {
            return self.links.cancel_hover();
        };
        if self.links.cached_hover(cell).is_some() {
            return false;
        }
        let span = match self
            .engine
            .as_mut()
            .map(|engine| engine.link_span_at(cell.col, cell.row))
        {
            Some(Ok(span)) => span,
            Some(Err(error)) => {
                self.status = format!("Terminal link: {error:#}");
                None
            }
            None => None,
        };
        let (target, runs) = span
            .and_then(|span| links::Target::allowed(span.hit).map(|target| (target, span.runs)))
            .unzip();
        self.links.set_hover(cell, target, runs.unwrap_or_default())
    }

    fn pointer_position(&self, position: Point<Pixels>, window: &Window) -> (f32, f32) {
        let scale = window.scale_factor();
        (
            f32::from(position.x - self.bounds.left()) * scale,
            f32::from(position.y - self.bounds.top() + self.grid_offset()) * scale,
        )
    }

    fn pointer_policy(&mut self) -> Option<MousePolicy> {
        match self.engine.as_mut()?.mouse_policy() {
            Ok(policy) => Some(policy),
            Err(error) => {
                self.status = format!("Terminal mouse policy: {error:#}");
                None
            }
        }
    }

    fn mouse_report(
        &mut self,
        action: MouseAction,
        button: Option<MouseButton>,
        position: (f32, f32),
        modifiers: Modifiers,
    ) -> bool {
        let input = MouseInput {
            action,
            button: button.map(engine_mouse_button),
            x: position.0,
            y: position.1,
            modifiers: mouse_modifiers(modifiers),
            any_button_pressed: self.pointer.any_application_pressed(),
        };
        let result = self.engine.as_mut().map(|engine| engine.mouse(input));
        result
            .and_then(|result| self.output(result))
            .is_some_and(|bytes| self.send_bytes(bytes))
    }

    fn pointer_down(&mut self, event: &MouseDownEvent, window: &Window, mac: bool) {
        if !self.geometry_ready {
            return;
        }
        let position = self.pointer_position(event.position, window);
        self.pointer.last_position = Some(position);
        // Any press revokes a plain click still waiting for a second one.
        self.links.cancel_pending();
        self.link_open = None;
        if event.button == MouseButton::Left
            && link_modifier(event.modifiers, mac)
            && !self.pointer.any_application_pressed()
            && !self.pointer.any_local_pressed()
        {
            if let Some(cell) = self.link_cell_at(event.position) {
                if let Some(target) = self.link_at(cell) {
                    self.pointer.capture_link();
                    self.links.press(cell, target, position, self.generation);
                    return;
                }
            }
        }
        let Some(policy) = self.pointer_policy() else {
            return;
        };
        match self.pointer.begin(
            event.button,
            event.modifiers.shift,
            policy.reports_buttons(),
        ) {
            PointerRoute::Selection => {
                let (col, row) = self.cell_at(event.position);
                let result = self
                    .engine
                    .as_mut()
                    .map(|engine| engine.select_start(col, row, event.click_count >= 2));
                self.operation(result);
                self.row_cache.clear();
                // A single plain press on a link may become a click that opens
                // it; a second press of a double click never does.
                if event.button == MouseButton::Left
                    && event.click_count == 1
                    && link_gesture(event.modifiers, mac, policy.reports_buttons())
                        == Some(LinkGesture::Plain)
                {
                    if let Some(cell) = self.link_cell_at(event.position) {
                        if let Some(target) = self.link_at(cell) {
                            self.links.press(cell, target, position, self.generation);
                        }
                    }
                }
            }
            PointerRoute::Application => {
                if !self.mouse_report(
                    MouseAction::Press,
                    Some(event.button),
                    position,
                    event.modifiers,
                ) {
                    self.pointer.reject_application(event.button);
                    let result = self.engine.as_mut().map(Engine::reset_mouse);
                    self.operation(result);
                }
            }
            PointerRoute::Link => {}
            PointerRoute::Local => {}
        }
    }

    fn pointer_move(&mut self, event: &MouseMoveEvent, window: &Window, mac: bool) -> bool {
        if !self.geometry_ready {
            return self.links.cancel_hover();
        }
        let position = self.pointer_position(event.position, window);
        self.pointer.last_position = Some(position);
        self.links.moving(position);
        if self.pointer.route(MouseButton::Left) == Some(PointerRoute::Link) {
            return false;
        }
        // MouseExit/focus loss may revoke a captured link while the physical
        // button remains held. Reentry cannot turn that same gesture into an
        // application hover or motion report.
        if self.pointer.unadmitted_button_pressed(event.pressed_button) {
            return self.links.cancel_hover();
        }
        let selecting = self.pointer.route(MouseButton::Left) == Some(PointerRoute::Selection);
        let hover_changed = if selecting && event.dragging() {
            self.links.cancel_hover()
        } else {
            self.hover_link(event.position, event.modifiers, mac)
        };
        if selecting {
            if event.dragging() {
                let (col, row) = self.cell_at(event.position);
                let result = self
                    .engine
                    .as_mut()
                    .map(|engine| engine.select_update(col, row));
                self.operation(result);
                self.row_cache.clear();
                return true;
            }
            return hover_changed;
        }
        if self.pointer.any_local_pressed() {
            return hover_changed;
        }
        let button = event
            .pressed_button
            .filter(|button| self.pointer.route(*button) == Some(PointerRoute::Application))
            .or_else(|| self.pointer.first_application_button());
        if button.is_none()
            && self
                .pointer_policy()
                .is_none_or(|policy| policy.tracking != MouseTracking::Any)
        {
            return hover_changed;
        }
        let before = self.status.clone();
        self.mouse_report(MouseAction::Motion, button, position, event.modifiers);
        hover_changed || self.status != before
    }

    fn pointer_up(
        &mut self,
        event: &MouseUpEvent,
        window: &Window,
        outside: bool,
    ) -> Option<LinkRelease> {
        if !self.geometry_ready {
            return None;
        }
        let route = self.pointer.take(event.button)?;
        match route {
            PointerRoute::Selection => {
                let result = self.engine.as_mut().map(Engine::select_end);
                self.operation(result);
                if event.button != MouseButton::Left || !self.links.pressed() {
                    return None;
                }
                // A press that selected text is a selection, not a click.
                let selected = self
                    .engine
                    .as_mut()
                    .map(Engine::selection_text)
                    .is_some_and(|text| text.ok().flatten().is_some_and(|text| !text.is_empty()));
                let cell = (!outside && !selected)
                    .then(|| self.link_cell_at(event.position))
                    .flatten();
                let target = cell.and_then(|cell| self.link_at(cell));
                return self
                    .links
                    .finish_deferred(
                        cell,
                        self.pointer_position(event.position, window),
                        self.generation,
                        target,
                    )
                    .then_some(LinkRelease::AfterClickWindow);
            }
            PointerRoute::Application => {
                let position = if outside {
                    self.pointer.last_position.unwrap_or((0., 0.))
                } else {
                    self.pointer_position(event.position, window)
                };
                self.mouse_report(
                    MouseAction::Release,
                    Some(event.button),
                    position,
                    event.modifiers,
                );
            }
            PointerRoute::Link => {
                let cell = (!outside)
                    .then(|| self.link_cell_at(event.position))
                    .flatten();
                let target = cell.and_then(|cell| self.link_at(cell));
                return self
                    .links
                    .finish(
                        cell,
                        self.pointer_position(event.position, window),
                        self.generation,
                        target,
                    )
                    .map(LinkRelease::Open);
            }
            PointerRoute::Local => {}
        }
        None
    }

    /// End gestures before hiding or replacing this terminal's captured session.
    /// A rejected release is visible but never replayed into another session.
    pub fn cancel_pointer(&mut self) {
        self.links.cancel();
        let position = self.pointer.last_position.unwrap_or((0., 0.));
        for button in pointer_buttons() {
            match self.pointer.take(button) {
                Some(PointerRoute::Selection) => {
                    let result = self.engine.as_mut().map(Engine::select_end);
                    self.operation(result);
                }
                Some(PointerRoute::Application) => {
                    self.mouse_report(
                        MouseAction::Release,
                        Some(button),
                        position,
                        Modifiers::default(),
                    );
                }
                _ => {}
            }
        }
        self.pointer.last_position = None;
        let result = self.engine.as_mut().map(Engine::reset_mouse);
        self.operation(result);
    }

    fn on_pointer_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_pty(window, cx);
        // Focusing a terminal shows the software keyboard. A tap on the focused
        // one brings back a keyboard that was closed.
        #[cfg(target_os = "android")]
        if event.button == MouseButton::Left {
            window.request_virtual_keyboard();
        }
        self.pointer_down(event, window, cx.platform_info().is_mac());
        if event.button == MouseButton::Right
            && self.pointer.route(MouseButton::Right) == Some(PointerRoute::Local)
        {
            let link = self
                .link_cell_at(event.position)
                .and_then(|cell| self.link_at(cell));
            cx.emit(ContextMenuRequest {
                position: event.position,
                link: link.map(|link| link.url),
                generation: self.generation,
            });
        }
        cx.notify();
    }

    fn on_pointer_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pointer_move(event, window, cx.platform_info().is_mac()) {
            cx.notify();
        }
        let edge = self.bounds.right() - px(SCROLLBAR_REVEAL_EDGE);
        if event.position.x >= edge
            && self
                .scrollback()
                .is_some_and(|scrollback| scrollback.total > scrollback.rows)
        {
            self.reveal_scrollbar(cx);
        }
    }

    fn on_pointer_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.pointer_up(event, window, false) {
            Some(LinkRelease::Open(url)) => self.open_link(url, cx),
            Some(LinkRelease::AfterClickWindow) => {
                self.link_open = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(LINK_CLICK_DELAY).await;
                    let _ = this.update(cx, |this, cx| this.open_held_link(cx));
                }));
            }
            None => {}
        }
        cx.notify();
    }

    /// Open a held plain click unless something revoked it meanwhile.
    fn open_held_link(&mut self, cx: &mut Context<Self>) {
        self.link_open = None;
        let Some(pending) = self.links.take_pending() else {
            return;
        };
        if let Some(url) = links::State::complete_pending(pending, self.generation) {
            self.open_link(url, cx);
        }
        cx.notify();
    }

    pub(crate) fn open_link(&mut self, url: WebUrl, cx: &mut Context<Self>) {
        if self.link_origin == LinkOrigin::Remote && url.is_loopback_or_unspecified() {
            cx.emit(LinkEvent::RemoteLoopback(url));
        } else if let Err(reason) = self.link_origin.activate(&url, |url| cx.open_url(url)) {
            // The workspace paints command_error; status alone is only shown by the probe.
            self.reject_command(reason.into());
            cx.notify();
        }
    }

    fn on_pointer_up_out(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer_up(event, window, true);
        cx.notify();
    }

    fn on_pointer_exit(&mut self, _: &MouseExitEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.scrollbar_grab.is_none() {
            self.scrollbar_shown = false;
            self.scrollbar_hide = None;
        }
        // Leaving ends the gestures in progress; a click already completed
        // still opens after the double-click window.
        let held = self.links.take_pending();
        self.cancel_pointer();
        self.links.restore_pending(held);
        cx.notify();
    }

    fn on_link_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .current_link_gesture(event.modifiers, cx.platform_info().is_mac())
            .is_none()
            && self.links.cancel_hover()
        {
            cx.notify();
        }
    }

    fn on_scroll_event(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.used = true;
        if !self.geometry_ready {
            cx.stop_propagation();
            return;
        }
        let alternate = match self.engine.as_ref().map(Engine::is_alternate_screen) {
            Some(Ok(alternate)) => alternate,
            Some(Err(error)) => {
                self.operation(Some(Err(error)));
                cx.notify();
                cx.stop_propagation();
                return;
            }
            None => {
                cx.stop_propagation();
                return;
            }
        };
        let Some(policy) = self.pointer_policy() else {
            cx.notify();
            cx.stop_propagation();
            return;
        };
        let route = wheel_route(policy, alternate, event.modifiers.shift);
        if self.scroll_route != Some(route) {
            self.scroll_remainder = 0.;
            self.scroll_remainder_x = 0.;
            self.scroll_route = Some(route);
        }
        let (delta_x, delta_y) = match event.delta {
            ScrollDelta::Pixels(delta) => (
                f32::from(delta.x) / f32::from(self.metrics.line_height),
                f32::from(delta.y) / f32::from(self.metrics.line_height),
            ),
            ScrollDelta::Lines(delta) => (delta.x, delta.y),
        };
        let lines = wheel_lines(
            &mut self.scroll_remainder,
            delta_y,
            route != WheelRoute::Scrollback,
        );
        let horizontal = if route == WheelRoute::Application {
            wheel_lines(&mut self.scroll_remainder_x, delta_x, true)
        } else {
            self.scroll_remainder_x = 0.;
            0
        };
        if lines != 0 || horizontal != 0 {
            self.links.cancel();
            match route {
                WheelRoute::Scrollback => {
                    let result = self.engine.as_mut().map(|engine| engine.scroll(lines));
                    self.operation(result);
                    self.search_wake(cx);
                    self.reveal_scrollbar(cx);
                }
                WheelRoute::AlternateKeys => {
                    let result = self
                        .engine
                        .as_mut()
                        .map(|engine| alternate_wheel_input(engine, lines));
                    if let Some(bytes) = result.and_then(|result| self.output(result)) {
                        self.send_bytes(bytes);
                    }
                }
                WheelRoute::Application => {
                    let position = self.pointer_position(event.position, window);
                    let input = MouseInput {
                        action: MouseAction::Press,
                        button: None,
                        x: position.0,
                        y: position.1,
                        modifiers: mouse_modifiers(event.modifiers),
                        any_button_pressed: self.pointer.any_application_pressed(),
                    };
                    let result = self.engine.as_mut().map(|engine| {
                        let mut bytes = Vec::new();
                        append_wheel_reports(engine, input, lines, false, &mut bytes)?;
                        append_wheel_reports(engine, input, horizontal, true, &mut bytes)?;
                        Ok(bytes)
                    });
                    if let Some(bytes) = result.and_then(|result| self.output(result)) {
                        self.send_bytes(bytes);
                    }
                }
            }
            cx.notify();
        }
        cx.stop_propagation();
    }

    /// Where the grid is in a pane, and its size in cells.
    fn content(&self, bounds: Bounds<Pixels>) -> (Bounds<Pixels>, Size) {
        // Apply theme inner padding (clamped so small panes keep a usable grid),
        // then balance any sub-cell remainder evenly.
        let inner = if self.padding.0 > 0. || self.padding.1 > 0. {
            let max_x = ((f32::from(bounds.size.width) - f32::from(self.metrics.cell_width) * 2.)
                / 2.)
                .max(0.);
            let max_y = ((f32::from(bounds.size.height) - f32::from(self.metrics.line_height))
                / 2.)
                .max(0.);
            let pad_x = px((self.padding.0 * self.metrics.scale).round().min(max_x));
            let pad_y = px((self.padding.1 * self.metrics.scale).round().min(max_y));
            Bounds::new(
                bounds.origin + point(pad_x, pad_y),
                gpui_kit::size(
                    (bounds.size.width - pad_x * 2.).max(px(0.)),
                    (bounds.size.height - pad_y * 2.).max(px(0.)),
                ),
            )
        } else {
            bounds
        };
        let bounds = self.metrics.balanced(inner);
        // Pixel positions are floats; clamp before converting to protocol cell dimensions.
        let size = self
            .metrics
            .grid_size(bounds.size.width, bounds.size.height);
        (bounds, size)
    }

    fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.measured();
        self.pane_bounds = bounds;
        self.bounds = bounds;
        let font_id = window.text_system().resolve_font(&self.face);
        if let Ok(advance) = window
            .text_system()
            .advance(font_id, self.metrics.font_size, 'M')
        {
            let width = advance.width.max(px(1.));
            let text = window.text_system();
            let natural = (text.ascent(font_id, self.metrics.font_size)
                + text.descent(font_id, self.metrics.font_size).abs())
            .round()
            .max(px(1.));
            let line_height = px((f32::from(natural) * self.metrics.line_height_factor)
                .round()
                .max(1.));
            let underline_inset = ((line_height - natural) / 2.).floor().max(px(0.));
            if width != self.metrics.cell_width
                || line_height != self.metrics.line_height
                || underline_inset != self.metrics.underline_inset
            {
                self.metrics.cell_width = width;
                self.metrics.line_height = line_height;
                self.metrics.underline_inset = underline_inset;
                self.row_cache.clear();
                self.content_revision = self.content_revision.wrapping_add(1);
            }
        }
        let (bounds, size) = self.content(bounds);
        self.bounds = bounds;
        let scale = window.scale_factor();
        self.display_scale = scale;
        if previous != self.measured() {
            self.invalidate_presentation();
        }
        let was_ready = self.geometry_ready;
        let was_matched = !was_ready
            || self.size_marker_hold.is_some()
            || self.pty.is_some_and(|pty| {
                (pty.cols, pty.rows) == (self.pane_size.cols, self.pane_size.rows)
            });
        let size = match self.inset {
            Some((full, _)) => {
                self.inset = Some((full, size.rows));
                let mut pane = self.pane_bounds;
                pane.size.height = full;
                Size {
                    cols: size.cols,
                    // Zero until the other view has been laid out once.
                    rows: if full > px(0.) {
                        self.content(pane).1.rows
                    } else {
                        self.pane_size.rows
                    },
                }
            }
            None => size,
        };
        let pane_changed = self.pane_size != size;
        self.pane_size = size;
        if self
            .pty
            .is_some_and(|pty| (pty.cols, pty.rows) == (self.pane_size.cols, self.pane_size.rows))
        {
            self.size_marker_hold = None;
        } else if (pane_changed || self.size_report_pending) && was_matched && self.pty.is_some() {
            self.hold_size_marker(cx);
        }
        // The emulator keeps the session's PTY size; the pane's own is
        // reported and becomes the PTY's with the server's answer.
        let size = self.target_size();
        self.links.geometry(links::Geometry {
            origin: (f32::from(bounds.origin.x), f32::from(bounds.origin.y)),
            extent: (f32::from(bounds.size.width), f32::from(bounds.size.height)),
            cell_width: f32::from(self.metrics.cell_width),
            scale,
            size: (size.cols, size.rows),
        });
        // Pointer positions count from the grid's origin; a grid larger than
        // the pane takes positions beyond the pane's extent.
        let grid_width = f32::from(self.metrics.cell_width) * f32::from(size.cols);
        let grid_height = f32::from(self.metrics.line_height) * f32::from(size.rows);
        let (mouse_width, mouse_height) = if self.pty.is_some() {
            (grid_width, grid_height)
        } else {
            (
                f32::from(bounds.size.width).min(grid_width),
                f32::from(bounds.size.height).min(grid_height),
            )
        };
        let mouse_width = mouse_width.max(1.) * scale;
        let mouse_height = mouse_height.max(1.) * scale;
        let mouse_cell_width = f32::from(self.metrics.cell_width) * scale;
        let mouse_cell_height = f32::from(self.metrics.line_height) * scale;
        let result = self.engine.as_mut().map(|engine| {
            engine.set_mouse_geometry(
                mouse_width,
                mouse_height,
                mouse_cell_width,
                mouse_cell_height,
            )
        });
        self.operation(result);
        let pixel_cell = self.metrics.pixel_cell(scale);
        if self.size != size || self.resized_pixel_cell != Some(pixel_cell) {
            self.resize_engine(size, pixel_cell, cx);
            cx.notify();
        } else {
            self.geometry_ready = true;
        }
        if pane_changed {
            if self.size_report_hold.is_some() {
                self.size_report_pending = true;
            } else {
                self.report_size();
            }
            cx.notify();
        }
        if self.size_report_pending && self.size_report_hold.is_none() {
            self.report_size();
        }
        // What lies on the grid was placed before this layout, and nothing can
        // ask for a frame while one is drawn. One that never gets ready, for
        // lack of an engine, has nothing to wait for.
        let ready = self.geometry_ready && !was_ready;
        if pane_changed || ready || previous != self.measured() {
            let surface = self.surface.downgrade();
            cx.defer(move |cx| {
                let _ = surface.update(cx, |_, cx| cx.notify());
            });
        }
    }

    /// What a layout can change.
    fn measured(&self) -> (Bounds<Pixels>, Bounds<Pixels>, TerminalMetrics, f32) {
        (
            self.pane_bounds,
            self.bounds,
            self.metrics,
            self.display_scale,
        )
    }

    fn paint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.geometry_ready {
            return;
        }
        // Element move/exit handlers can miss a held pointer while it crosses
        // another view. Observe window capture moves for the admitted link
        // gesture; a later return to the original cell must not reopen it.
        // The held thumb follows the pointer wherever it goes in the window.
        if self.scrollbar_grab.is_some() {
            let held = cx.entity().downgrade();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let _ = held.update(cx, |this, cx| {
                    if event.pressed_button == Some(MouseButton::Left) {
                        this.drag_scrollbar(event.position.y, cx);
                    } else {
                        this.release_scrollbar(cx);
                    }
                });
                cx.stop_propagation();
            });
            let held = cx.entity().downgrade();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                    return;
                }
                let _ = held.update(cx, |this, cx| this.release_scrollbar(cx));
            });
        }
        let terminal = cx.entity().downgrade();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let _ = terminal.update(cx, |this, cx| {
                if this.pointer.route(MouseButton::Left) != Some(PointerRoute::Link) {
                    return;
                }
                if this.link_cell_at(event.position).is_none() {
                    if this.links.cancel() {
                        cx.notify();
                    }
                } else {
                    this.links
                        .moving(this.pointer_position(event.position, window));
                }
            });
        });
        let started = Instant::now();
        self.frames += 1;
        self.last_paint = Some(started);
        // A grid taller than the pane follows its cursor's row.
        self.grid_shift = if let Some((_, rows)) = self.inset {
            let follow = self.marks_choice;
            // The one that is painted, with all its output or not.
            let screen = self.engine.as_mut().and_then(|e| e.screen().ok());
            screen.map_or(0, |screen| inset_shift(&screen, rows, follow))
        } else if self.pty.is_some() {
            let cursor_row = self
                .engine
                .as_mut()
                .and_then(|engine| engine.cursor_row().ok())
                .unwrap_or(0);
            grid_shift(self.pane_size.rows, self.size.rows, cursor_row)
        } else {
            0
        };
        let geometry = self.paint_geometry();
        let painted = window.with_content_mask(
            Some(ContentMask {
                bounds: geometry.pane_bounds,
            }),
            |window| self.paint_engine(geometry, true, window, cx),
        );
        if let Err(error) = painted {
            self.status = format!("Terminal paint: {error:#}");
        } else {
            self.painted_revision = self.content_revision;
        }
        self.paint_micros = self
            .paint_micros
            .saturating_add(u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX));
        window.handle_input(
            &self.focus,
            ElementInputHandler::new(self.bounds, cx.entity()),
            cx,
        );
    }

    fn paint_engine(
        &mut self,
        geometry: PaintGeometry,
        composition: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(engine) = self.engine.as_mut() else {
            return Err(anyhow!("Terminal engine is unavailable"));
        };
        let mut search_rows: HashMap<u16, Vec<&SearchHighlight>> = HashMap::new();
        if let Some(snapshot) = self
            .search
            .as_ref()
            .filter(|search| self.search_active && search.open)
            .and_then(|search| search.snapshot.as_ref())
            .filter(|snapshot| snapshot.revision == engine.search_revision())
        {
            for highlight in &snapshot.highlights {
                search_rows
                    .entry(highlight.row)
                    .or_default()
                    .push(highlight);
            }
        }
        let mut frame = engine.frame()?;
        if frame.full_dirty {
            self.row_cache.clear();
        }
        let full_dirty = frame.full_dirty;
        let base = frame.background;
        let cursor = frame.cursor;
        self.paint_sequence = self.paint_sequence.wrapping_add(1);
        let current_frame = self.paint_sequence;
        let background_fill = terminal_bg_rgba(base, self.background_opacity);
        window.paint_quad(fill(geometry.pane_bounds, background_fill));
        let pane = geometry;
        // Rows, images and the cursor lie on the grid, which can be smaller
        // or larger than the pane and moved up; the padded pane area clips it.
        window.with_content_mask(
            Some(ContentMask {
                bounds: pane.content_bounds,
            }),
            |window| {
                let geometry = PaintGeometry {
                    content_bounds: pane.grid_bounds(),
                    ..pane
                };
                // Images: their pixels are read once per generation and kept as
                // textures while they are on screen.
                let placements = frame.images()?;
                let mut stale = std::mem::take(&mut self.image_cache);
                for placement in &placements {
                    if self.image_cache.contains_key(&placement.image_id) {
                        continue;
                    }
                    let texture = match stale.remove(&placement.image_id) {
                        Some((generation, texture)) if generation == placement.generation => {
                            Some(texture)
                        }
                        replaced => {
                            if let Some((_, texture)) = replaced {
                                let _ = window.drop_image(texture);
                            }
                            frame.image_pixels(placement.image_id)?.and_then(|pixels| {
                                image::RgbaImage::from_raw(pixels.width, pixels.height, pixels.bgra)
                                    .map(|buffer| {
                                        Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
                                    })
                            })
                        }
                    };
                    if let Some(texture) = texture {
                        self.image_cache
                            .insert(placement.image_id, (placement.generation, texture));
                    }
                }
                for (_, texture) in stale.into_values() {
                    let _ = window.drop_image(texture);
                }
                let display_scale = window.scale_factor();
                paint_images(
                    &placements,
                    false,
                    &self.image_cache,
                    geometry,
                    display_scale,
                    window,
                );
                while let Some(mut row) = frame.next_row()? {
                    let index = row.index;
                    let id = row.id;
                    if needs_shape(self.row_cache.get(&id), row.dirty, full_dirty) {
                        let cached = shape_row(
                            &mut row,
                            RowFaces {
                                face: &self.face,
                                fallback: self.fallback_face.as_ref(),
                            },
                            geometry.metrics,
                            base,
                            SelectionColors {
                                foreground: self.selection_foreground,
                                background: self.selection_background,
                            },
                            window,
                            current_frame,
                        )?;
                        self.shaped_rows = self.shaped_rows.saturating_add(1);
                        self.shaped_runs = self
                            .shaped_runs
                            .saturating_add(u64::try_from(cached.runs.len()).unwrap_or(u64::MAX));
                        self.row_cache.insert(id, cached);
                    }
                    if let Some(cached) = self.row_cache.get_mut(&id) {
                        cached.last_frame = current_frame;
                        paint_cached_row(
                            cached,
                            index,
                            geometry.content_bounds,
                            geometry.metrics,
                            SearchPaint {
                                highlights: search_rows
                                    .get(&index)
                                    .map(Vec::as_slice)
                                    .unwrap_or_default(),
                                passive: self.colors.ansi[3],
                                active: self.colors.ansi[4],
                            },
                            window,
                            cx,
                        )?;
                    }
                }
                frame.finish()?;
                self.row_cache
                    .retain(|_, row| row.last_frame == current_frame);
                if composition {
                    paint_link_underline(
                        self.links.underline(),
                        geometry,
                        self.colors.foreground,
                        window,
                    );
                }
                paint_images(
                    &placements,
                    true,
                    &self.image_cache,
                    geometry,
                    display_scale,
                    window,
                );
                // As in the web client, only the focused terminal shows its cursor.
                if self.focus.is_focused(window) {
                    paint_cursor(
                        cursor,
                        if composition { &self.composition } else { "" },
                        SelectionColors {
                            foreground: self.selection_foreground,
                            background: self.selection_background,
                        },
                        &self.face,
                        geometry,
                        window,
                        cx,
                    )?;
                }
                paint_size_marker(pane, self.colors.ansi[8], window);
                Ok(())
            },
        )
    }
}

/// Default terminal background color with the theme's opacity applied.
fn terminal_bg_rgba(color: u32, opacity: f32) -> Rgba {
    if opacity >= 1. {
        rgb(color)
    } else {
        let alpha = (opacity.clamp(0., 1.) * 255.).round() as u32;
        rgba((color << 8) | alpha)
    }
}

/// Hatch the pane's area outside a narrower or shorter grid, with a dashed
/// edge along the grid: that area belongs to a size another client set.
fn paint_size_marker(geometry: PaintGeometry, color: u32, window: &mut Window) {
    let pane = geometry.content_bounds;
    let grid = geometry.grid_bounds();
    let mut areas = Vec::with_capacity(2);
    if geometry.marked.right && grid.right() < pane.right() {
        areas.push((
            Bounds::new(
                point(grid.right(), pane.top()),
                size(pane.right() - grid.right(), pane.size.height),
            ),
            true,
        ));
    }
    if geometry.marked.bottom && grid.bottom() < pane.bottom() {
        let right = if areas.is_empty() {
            pane.right()
        } else {
            grid.right()
        };
        areas.push((
            Bounds::new(
                point(pane.left(), grid.bottom()),
                size(right - pane.left(), pane.bottom() - grid.bottom()),
            ),
            false,
        ));
    }
    // Diagonal lines this far apart, measured across them.
    const HATCH_SPACING: f32 = 8.;
    let step = HATCH_SPACING * std::f32::consts::SQRT_2;
    for (area, vertical_edge) in areas {
        window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
            // Lines x + y = c, rising to the right, across the whole area.
            let mut lines = PathBuilder::stroke(px(1.));
            let (left, top) = (f32::from(area.left()), f32::from(area.top()));
            let (right, bottom) = (f32::from(area.right()), f32::from(area.bottom()));
            let mut c = left + top;
            while c < right + bottom {
                lines.move_to(point(px(c - top), px(top)));
                lines.line_to(point(px(c - bottom), px(bottom)));
                c += step;
            }
            if let Ok(path) = lines.build() {
                window.paint_path(path, rgba((color << 8) | 0x70));
            }
            let mut edge = PathBuilder::stroke(px(1.)).dash_array(&[px(4.), px(3.)]);
            if vertical_edge {
                edge.move_to(point(area.left() + px(0.5), area.top()));
                edge.line_to(point(area.left() + px(0.5), area.bottom()));
            } else {
                edge.move_to(point(area.left(), area.top() + px(0.5)));
                edge.line_to(point(area.right(), area.top() + px(0.5)));
            }
            if let Ok(path) = edge.build() {
                window.paint_path(path, rgb(color));
            }
        });
    }
}

/// Where a placement is drawn and where its whole image would lie, so that
/// the drawn part shows the placement's source rectangle scaled to its size.
fn image_bounds(
    placement: &ImagePlacement,
    image: (u32, u32),
    geometry: PaintGeometry,
    display_scale: f32,
) -> Option<(Bounds<Pixels>, Bounds<Pixels>)> {
    if placement.width == 0
        || placement.height == 0
        || placement.source_width == 0
        || placement.source_height == 0
    {
        return None;
    }
    let scale = display_scale.max(0.1);
    let device = |value: u32| px(value as f32 / scale);
    let origin = geometry.content_bounds.origin
        + point(
            geometry.metrics.cell_width * placement.col as f32 + device(placement.offset_x),
            geometry.metrics.line_height * placement.row as f32 + device(placement.offset_y),
        );
    let shown = Bounds::new(
        origin,
        size(device(placement.width), device(placement.height)),
    );
    // One image pixel on screen, per axis.
    let x = f32::from(shown.size.width) / placement.source_width as f32;
    let y = f32::from(shown.size.height) / placement.source_height as f32;
    let whole = Bounds::new(
        origin
            - point(
                px(placement.source_x as f32 * x),
                px(placement.source_y as f32 * y),
            ),
        size(px(image.0 as f32 * x), px(image.1 as f32 * y)),
    );
    Some((shown, whole))
}

/// Paint the placements of one side of the text, clipped to the terminal.
fn paint_images(
    placements: &[ImagePlacement],
    above_text: bool,
    cache: &HashMap<u32, (u64, Arc<RenderImage>)>,
    geometry: PaintGeometry,
    display_scale: f32,
    window: &mut Window,
) {
    if !placements
        .iter()
        .any(|placement| placement.above_text == above_text)
    {
        return;
    }
    window.with_content_mask(
        Some(ContentMask {
            bounds: geometry.content_bounds,
        }),
        |window| {
            for placement in placements
                .iter()
                .filter(|placement| placement.above_text == above_text)
            {
                let Some((_, texture)) = cache.get(&placement.image_id) else {
                    continue;
                };
                let image = texture.size(0);
                let Some((shown, whole)) = image_bounds(
                    placement,
                    (image.width.0 as u32, image.height.0 as u32),
                    geometry,
                    display_scale,
                ) else {
                    continue;
                };
                let _ =
                    window.paint_image(shown, whole, Corners::default(), texture.clone(), 0, false);
            }
        },
    );
}

fn needs_shape(cached: Option<&CachedRow>, row_dirty: bool, full_dirty: bool) -> bool {
    full_dirty || row_dirty || cached.is_none()
}

fn shape_row(
    row: &mut Row<'_>,
    faces: RowFaces<'_>,
    metrics: TerminalMetrics,
    base_background: u32,
    selection: SelectionColors,
    window: &mut Window,
    frame: usize,
) -> Result<CachedRow> {
    let face = faces.face;
    let mut cached = CachedRow {
        last_frame: frame,
        backgrounds: Vec::new(),
        underlines: Vec::new(),
        runs: Vec::new(),
        selected: Vec::new(),
    };
    let mut pending: Option<PendingAscii> = None;
    while let Some(cell) = row.next_cell()? {
        if cell.skip {
            continue;
        }
        let width = u16::from(cell.width.max(1));
        if cell.selected {
            let end = cell.col.saturating_add(width);
            if let Some(last) = cached
                .selected
                .last_mut()
                .filter(|last| last.end == cell.col)
            {
                last.end = end;
            } else {
                cached.selected.push(cell.col..end);
            }
        }
        let background = if cell.selected {
            selection.background
        } else {
            cell.background
        };
        if background != base_background {
            push_background(&mut cached.backgrounds, cell.col, width, background);
        }
        if cell.underline {
            cached.underlines.push(UnderlineSpan {
                col: cell.col,
                width,
                color: if cell.selected {
                    selection.foreground
                } else {
                    cell.foreground
                },
            });
        }
        let visible = !cell.hidden && cell.text != " " && !cell.text.is_empty();
        let ascii = visible && width == 1 && cell.text.len() == 1 && cell.text.is_ascii();
        let style = RunStyle {
            foreground: if cell.selected {
                selection.foreground
            } else {
                cell.foreground
            },
            bold: cell.bold,
            italic: cell.italic,
        };
        if ascii {
            if let Some(run) = pending.as_mut() {
                if run.style == style
                    && usize::from(run.col) + run.text.len() == usize::from(cell.col)
                {
                    run.text.push_str(cell.text);
                    continue;
                }
            }
            flush_ascii(&mut pending, &mut cached.runs, face, metrics, window);
            pending = Some(PendingAscii {
                col: cell.col,
                text: cell.text.to_owned(),
                style,
            });
        } else {
            flush_ascii(&mut pending, &mut cached.runs, face, metrics, window);
            if visible {
                let face = faces.cell_face(cell.text, window);
                cached.runs.push(ShapedRun {
                    col: cell.col,
                    line: shape_text(cell.text, style, face, metrics.font_size, None, window),
                });
            }
        }
    }
    flush_ascii(&mut pending, &mut cached.runs, face, metrics, window);
    Ok(cached)
}

/// The face a row is shaped in, and the bundled face for the glyphs it lacks.
#[derive(Clone, Copy)]
struct RowFaces<'a> {
    face: &'a Font,
    fallback: Option<&'a FallbackFace>,
}

impl<'a> RowFaces<'a> {
    /// The face a cell of other than ASCII text is drawn in: the bundled
    /// face where the chosen one has no glyph for the cell's character and
    /// the bundled one has, as for the Nerd Font symbols; otherwise the
    /// chosen face, whose platform fallback draws what neither has.
    fn cell_face(self, text: &str, window: &Window) -> &'a Font {
        let (Some(fallback), Some(ch)) = (self.fallback, text.chars().next()) else {
            return self.face;
        };
        let mut chosen = fallback.chosen.borrow_mut();
        if chosen.len() >= MAX_REMEMBERED_FACES && !chosen.contains_key(&ch) {
            chosen.clear();
        }
        let bundled = *chosen.entry(ch).or_insert_with(|| {
            !has_glyph(self.face, ch, window) && has_glyph(&fallback.face, ch, window)
        });
        if bundled {
            &fallback.face
        } else {
            self.face
        }
    }
}

/// Whether `face` itself has a glyph for `ch`.
fn has_glyph(face: &Font, ch: char, window: &Window) -> bool {
    let text = window.text_system();
    let id = text.resolve_font(face);
    let size = px(BASE_FONT_SIZE);
    glyph_present(text.typographic_bounds(id, size, ch).ok(), || {
        text.typographic_bounds(id, size, NO_CHARACTER).ok()
    })
}

/// Whether a lookup that found these bounds found a glyph. The Linux and
/// macOS text systems answer a missing glyph with an error; the Windows one
/// answers with the glyph that stands for missing ones, whose bounds are
/// those of a character no font has.
fn glyph_present(
    bounds: Option<Bounds<Pixels>>,
    missing: impl FnOnce() -> Option<Bounds<Pixels>>,
) -> bool {
    bounds.is_some_and(|bounds| missing() != Some(bounds))
}

fn push_background(spans: &mut Vec<BackgroundSpan>, col: u16, width: u16, color: u32) {
    if let Some(last) = spans.last_mut() {
        if last.color == color && last.col.saturating_add(last.width) == col {
            last.width = last.width.saturating_add(width);
            return;
        }
    }
    spans.push(BackgroundSpan { col, width, color });
}

fn flush_ascii(
    pending: &mut Option<PendingAscii>,
    runs: &mut Vec<ShapedRun>,
    face: &Font,
    metrics: TerminalMetrics,
    window: &mut Window,
) {
    if let Some(run) = pending.take() {
        runs.push(ShapedRun {
            col: run.col,
            // GPUI fixes each glyph advance, not the total shaped line width.
            line: shape_text(
                &run.text,
                run.style,
                face,
                metrics.font_size,
                Some(metrics.cell_width),
                window,
            ),
        });
    }
}

fn shape_text(
    text: &str,
    style: RunStyle,
    base_face: &Font,
    font_size: Pixels,
    glyph_width: Option<Pixels>,
    window: &mut Window,
) -> ShapedLine {
    let mut face = base_face.clone();
    if style.bold {
        face.weight = FontWeight::BOLD;
    }
    if style.italic {
        face.style = FontStyle::Italic;
    }
    let run = TextRun {
        len: text.len(),
        font: face,
        color: rgb(style.foreground).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text.to_owned().into(), font_size, &[run], glyph_width)
}

fn paint_cached_row(
    row: &CachedRow,
    index: u16,
    bounds: Bounds<Pixels>,
    metrics: TerminalMetrics,
    search: SearchPaint<'_>,
    window: &mut Window,
    cx: &mut Context<Terminal>,
) -> Result<()> {
    let y = bounds.top() + metrics.line_height * f32::from(index);
    for span in &row.backgrounds {
        let x = bounds.left() + metrics.cell_width * f32::from(span.col);
        window.paint_quad(fill(
            Bounds::new(
                point(x, y),
                size(
                    metrics.cell_width * f32::from(span.width),
                    metrics.line_height,
                ),
            ),
            rgb(span.color),
        ));
    }
    for highlight in search.highlights {
        let color = if highlight.selected {
            search.active
        } else {
            search.passive
        };
        each_unselected_segment(
            highlight.start_col,
            highlight.end_col,
            &row.selected,
            |segment| {
                let x = bounds.left() + metrics.cell_width * f32::from(segment.start);
                window.paint_quad(fill(
                    Bounds::new(
                        point(x, y),
                        size(
                            metrics.cell_width * f32::from(segment.end - segment.start),
                            metrics.line_height,
                        ),
                    ),
                    rgb(color).opacity(if highlight.selected { 0.55 } else { 0.35 }),
                ));
            },
        );
    }
    for run in &row.runs {
        let x = bounds.left() + metrics.cell_width * f32::from(run.col);
        run.line
            .paint(
                point(x, y),
                metrics.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            )
            .map_err(|error| anyhow!("Text paint: {error}"))?;
    }
    for span in &row.underlines {
        let x = bounds.left() + metrics.cell_width * f32::from(span.col);
        window.paint_quad(fill(
            Bounds::new(
                point(
                    x,
                    y + metrics.line_height - metrics.underline_inset - px(2. * metrics.scale),
                ),
                size(
                    metrics.cell_width * f32::from(span.width),
                    px(metrics.scale),
                ),
            ),
            rgb(span.color),
        ));
    }
    Ok(())
}

/// The hovered link's underline, below the text like a cell underline.
fn paint_link_underline(
    runs: &[LinkRun],
    geometry: PaintGeometry,
    color: u32,
    window: &mut Window,
) {
    let PaintGeometry {
        content_bounds: bounds,
        metrics,
        ..
    } = geometry;
    for run in runs {
        let x = bounds.left() + metrics.cell_width * f32::from(run.cols.start);
        let y = bounds.top() + metrics.line_height * f32::from(run.row);
        window.paint_quad(fill(
            Bounds::new(
                point(
                    x,
                    y + metrics.line_height - metrics.underline_inset - px(2. * metrics.scale),
                ),
                size(
                    metrics.cell_width * f32::from(run.cols.end - run.cols.start),
                    px(metrics.scale),
                ),
            ),
            rgb(color),
        ));
    }
}

fn each_unselected_segment(
    start: u16,
    end: u16,
    selected: &[Range<u16>],
    mut paint: impl FnMut(Range<u16>),
) {
    let mut col = start;
    for selection in selected {
        if selection.end <= col {
            continue;
        }
        if selection.start >= end {
            break;
        }
        if col < selection.start {
            paint(col..selection.start.min(end));
        }
        col = col.max(selection.end);
        if col >= end {
            return;
        }
    }
    if col < end {
        paint(col..end);
    }
}

fn paint_cursor(
    cursor: Cursor,
    composition: &str,
    selection: SelectionColors,
    face: &Font,
    geometry: PaintGeometry,
    window: &mut Window,
    cx: &mut Context<Terminal>,
) -> Result<()> {
    if !cursor.visible {
        return Ok(());
    }
    let metrics = geometry.metrics;
    let hairline = px(metrics.scale.max(1.));
    let bar = px((2. * metrics.scale).max(1.));
    let origin = point(
        geometry.content_bounds.left() + metrics.cell_width * f32::from(cursor.col),
        geometry.content_bounds.top() + metrics.line_height * f32::from(cursor.row),
    );
    let color = rgb(cursor.color);
    match cursor.shape {
        CursorShape::Block => {
            window.paint_quad(fill(
                Bounds::new(origin, size(metrics.cell_width, metrics.line_height)),
                color.opacity(0.35),
            ));
        }
        // One pixel wide, as the web client's bar cursor.
        CursorShape::Bar => {
            window.paint_quad(fill(
                Bounds::new(origin, size(hairline, metrics.line_height)),
                color,
            ));
        }
        CursorShape::Underline => {
            window.paint_quad(fill(
                Bounds::new(
                    origin + point(px(0.), metrics.line_height - bar),
                    size(metrics.cell_width, bar),
                ),
                color,
            ));
        }
        CursorShape::Hollow => {
            window.paint_quad(fill(
                Bounds::new(origin, size(metrics.cell_width, hairline)),
                color,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    origin + point(px(0.), metrics.line_height - hairline),
                    size(metrics.cell_width, hairline),
                ),
                color,
            ));
            window.paint_quad(fill(
                Bounds::new(origin, size(hairline, metrics.line_height)),
                color,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    origin + point(metrics.cell_width - hairline, px(0.)),
                    size(hairline, metrics.line_height),
                ),
                color,
            ));
        }
    }
    if !composition.is_empty() {
        let text: SharedString = composition.to_owned().into();
        let run = TextRun {
            len: text.len(),
            font: face.clone(),
            color: rgb(selection.foreground).into(),
            background_color: Some(rgb(selection.background).into()),
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(text, metrics.font_size, &[run], None)
            .paint(
                origin,
                metrics.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            )
            .map_err(|error| anyhow!("Composition paint: {error}"))?;
    }
    Ok(())
}

impl Terminal {
    /// What [`surface::Surface`] shows.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Whatever kept a replacement waiting ends with a new frame.
        self.settle_replacement(window, cx);
        if self.focus_out_subscription.is_none() {
            self.focus_out_subscription =
                Some(cx.on_focus_out(&self.focus, window, |this, _, _, _| this.cancel_pointer()));
        }
        if self.activation_subscription.is_none() {
            self.activation_subscription =
                Some(cx.observe_window_activation(window, |this, window, _| {
                    if !window.is_window_active() {
                        this.cancel_pointer();
                    }
                }));
        }
        let search_bar = self.search_bar(cx);
        let plain_click = self.links.preview().is_some()
            && self
                .pointer_policy()
                .is_some_and(|policy| !policy.reports_buttons());
        let link_preview = self.links.preview().map(|target| {
            let gesture = if plain_click {
                "Click"
            } else if cx.platform_info().is_mac() {
                "Cmd-click"
            } else {
                "Ctrl-click"
            };
            format!("{}  ·  {gesture} to open", target.url.as_str())
        });
        let scrollback = self.scrollback();
        let scrollbar = scrollback.and_then(|scrollback| self.scrollbar(scrollback, cx));
        let behind = scrollback
            .map(|scrollback| scrollback.behind())
            .filter(|behind| *behind > 0 && self.scroll_to_bottom);
        if let Some(behind) = behind {
            self.scroll_bottom_shown = Some(behind);
            self.scroll_bottom_leaving = None;
        } else if let Some(last) = self.scroll_bottom_shown.take() {
            let leave = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SCROLL_BOTTOM_OUT).await;
                let _ = this.update(cx, |this, cx| {
                    this.scroll_bottom_leaving = None;
                    cx.notify();
                });
            });
            self.scroll_bottom_leaving = Some((last, leave));
        }
        let leaving = self.scroll_bottom_leaving.as_ref().map(|(last, _)| *last);
        let scroll_bottom = behind
            .map(|behind| self.scroll_bottom_control(behind, false, cx))
            .or_else(|| leaving.map(|last| self.scroll_bottom_control(last, true, cx)));
        let size_badge = self
            .size_marker()
            .filter(|_| {
                !self.search_active || self.search.as_ref().is_none_or(|search| !search.open)
            })
            .map(|marker| self.size_badge(marker, cx));
        let layout = cx.entity();
        let paint = layout.clone();
        div()
            .id("terminal")
            .relative()
            .size_full()
            .overflow_hidden()
            .when(
                self.background_opacity >= 1. || self.engine.is_none(),
                |el| {
                    el.bg(terminal_bg_rgba(
                        self.colors.background,
                        self.background_opacity,
                    ))
                },
            )
            .track_focus(&self.focus)
            .when(self.focus.is_focused(window), |terminal| {
                terminal.key_context("TerminalInput")
            })
            .on_key_down(cx.listener(Self::key))
            .drag_over::<ExternalPaths>(|terminal, _, _, _| terminal.opacity(0.7))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.dropped(paths, cx)))
            .when(link_preview.is_some(), |terminal| terminal.cursor_pointer())
            .on_modifiers_changed(cx.listener(Self::on_link_modifiers_changed))
            // Also on the scrollbar.
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.used = true))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_pointer_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_pointer_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_pointer_down))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(Self::on_pointer_down),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(Self::on_pointer_down),
            )
            .on_mouse_move(cx.listener(Self::on_pointer_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_pointer_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_pointer_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_pointer_up))
            .on_mouse_up(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(Self::on_pointer_up),
            )
            .on_mouse_up(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(Self::on_pointer_up),
            )
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_pointer_up_out))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::on_pointer_up_out))
            .on_mouse_up_out(MouseButton::Right, cx.listener(Self::on_pointer_up_out))
            .on_mouse_up_out(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(Self::on_pointer_up_out),
            )
            .on_mouse_up_out(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(Self::on_pointer_up_out),
            )
            .on_mouse_exit(cx.listener(Self::on_pointer_exit))
            .on_scroll(cx.listener(Self::on_scroll_event))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        layout.update(cx, |this, cx| this.layout(bounds, window, cx))
                    },
                    move |_, (), window, cx| paint.update(cx, |this, cx| this.paint(window, cx)),
                )
                .size_full(),
            )
            .when(self.dims && self.is_away(), |terminal| {
                let sheet = Hsla::from(rgb(self.colors.background)).opacity(0.45);
                terminal.child(
                    div()
                        .debug_selector(|| "terminal-dimmed".into())
                        .absolute()
                        .inset_0()
                        .bg(sheet),
                )
            })
            .when_some(scrollbar, |view, scrollbar| view.child(scrollbar))
            .when_some(scroll_bottom, |view, control| view.child(control))
            .when_some(size_badge, |view, badge| view.child(badge))
            .when_some(link_preview, |view, preview| {
                view.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .max_w_full()
                        .px_2()
                        .py_1()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_size(rems(12. / 16.))
                        .bg(rgb(self.colors.background))
                        .text_color(rgb(self.colors.foreground))
                        .child(preview),
                )
            })
            .when_some(search_bar, |view, bar| view.child(bar))
            .when_some(self.command_error.clone(), |view, error| {
                view.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .px_2()
                        .py_1()
                        .text_size(rems(12. / 16.))
                        .bg(rgb(0x612b32))
                        .text_color(rgb(0xffe4e6))
                        .child(error),
                )
            })
    }
}

impl EntityInputHandler for Terminal {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let chars: Vec<u16> = self.composition.encode_utf16().collect();
        let range = range.start.min(chars.len())..range.end.min(chars.len());
        *adjusted = Some(range.clone());
        String::from_utf16(&chars[range]).ok()
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.composition.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.composition.is_empty()).then(|| 0..self.composition.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composition.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.used = true;
        if text.len() > MAX_INPUT {
            self.reject_command("Input exceeds the 64 KiB limit".into());
            cx.notify();
            return;
        }
        self.composition.clear();
        if self.refuses_input(cx) {
            return;
        }
        let result = self.engine.as_mut().map(Engine::scroll_bottom);
        self.operation(result);
        self.links.cancel();
        self.search_wake(cx);
        let text = ArmedModifiers::apply(text.to_owned(), cx);
        self.entered(Entered::Text(text), false, cx);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.used = true;
        if text.len() <= MAX_INPUT {
            self.composition = text.to_owned();
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if !self.geometry_ready {
            return None;
        }
        let cursor = self.engine.as_mut()?.cursor().ok()?;
        if !cursor.visible {
            return None;
        }
        Some(Bounds::new(
            self.bounds.origin
                + point(
                    self.metrics.cell_width * f32::from(cursor.col),
                    self.metrics.line_height * f32::from(cursor.row) - self.grid_offset(),
                ),
            size(self.metrics.cell_width, self.metrics.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(0)
    }

    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        self.entered(Entered::Paste(item), false, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod paste_tests {
    use super::{pasted, Pasted, PastedFile};
    use gpui_kit::{ClipboardEntry, ClipboardItem, ExternalPaths, Image, ImageFormat};

    fn image() -> ClipboardEntry {
        ClipboardEntry::Image(Image::from_bytes(ImageFormat::Png, vec![1, 2, 3]))
    }

    #[test]
    fn a_paste_is_text_unless_it_carries_only_images_or_names_copied_files() {
        let text = ClipboardItem::new_string("ls -la".into());
        assert!(matches!(pasted(&text), Pasted::Text(text) if text == "ls -la"));

        let mut shot = ClipboardItem::new_string(String::new());
        shot.entries.clear();
        shot.entries.push(image());
        assert!(matches!(
            pasted(&shot),
            Pasted::Files(files)
                if matches!(files.as_slice(), [PastedFile::Image { extension: "png", .. }])
        ));

        let mut copied = ClipboardItem::new_string("/tmp/a.pdf".into());
        copied
            .entries
            .push(ClipboardEntry::ExternalPaths(ExternalPaths(
                [std::path::PathBuf::from("/tmp/a.pdf")]
                    .into_iter()
                    .collect(),
            )));
        assert!(matches!(
            pasted(&copied),
            Pasted::Files(files) if matches!(files.as_slice(), [PastedFile::Path(_)])
        ));

        let mut empty = ClipboardItem::new_string(String::new());
        empty.entries.clear();
        assert!(matches!(pasted(&empty), Pasted::Nothing));
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod presentation_tests {
    use super::{
        grid_shift, inset_shift, links, Command, LinkOrigin, Marked, PtyGrid, Refused, Size,
        SizeMarker, Terminal, TerminalPresentation,
    };
    use crate::terminal_engine::{Engine, LinkHit, LinkKind, LinkRun};
    use gpui_kit::{
        div, point, prelude::*, px, size, AppContext, Context, Entity, IntoElement, Modifiers,
        MouseButton, MouseDownEvent, MouseUpEvent, ScrollDelta, ScrollEvent, ScrollSource,
        TestAppContext, TouchPhase, VisualTestContext, Window,
    };
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        time::Duration,
    };

    struct Fixture {
        terminal: Entity<Terminal>,
        presentation: Option<TerminalPresentation>,
    }

    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().overflow_hidden().child(
                if let Some(presentation) = &self.presentation {
                    div()
                        .id("outgoing-terminal")
                        .debug_selector(|| "outgoing-terminal".into())
                        .absolute()
                        .left(px(31.))
                        .top(px(19.))
                        .child(presentation.clone())
                        .into_any_element()
                } else {
                    // Tests change it and draw in one step, where no
                    // change has been reported yet.
                    self.terminal.read(cx).part().into_any_element()
                },
            )
        }
    }

    fn with_view(
        run: impl FnOnce(&mut VisualTestContext, Entity<Fixture>, Rc<RefCell<Vec<Command>>>),
    ) {
        let mut app = TestAppContext::single();
        app.update(gpui_kit::init);
        let commands = Rc::new(RefCell::new(Vec::new()));
        let content = Rc::new(RefCell::new(None));
        let (_, window) = app.add_window_view({
            let content = content.clone();
            let commands = commands.clone();
            move |window, cx| {
                let terminal = cx.new(|cx| {
                    Terminal::new(
                        move |command| {
                            commands.borrow_mut().push(command);
                            Ok(())
                        },
                        LinkOrigin::Local,
                        cx,
                    )
                });
                terminal.update(cx, |terminal, cx| {
                    terminal.feed(b"visible output\x1b[?1003h\x1b[?1006h", false, cx);
                    terminal.focus(window, cx);
                });
                let view = cx.new(|_| Fixture {
                    terminal,
                    presentation: None,
                });
                *content.borrow_mut() = Some(view.clone());
                gpui_kit::base::Root::new(view, window, cx)
            }
        });
        let view = content.borrow_mut().take().unwrap();
        window.update(|window, cx| window.draw(cx).clear(cx));
        run(window, view, commands);
    }

    fn retain(window: &mut VisualTestContext, view: &Entity<Fixture>) -> TerminalPresentation {
        window.update(|window, cx| {
            let terminal = view.read(cx).terminal.clone();
            let presentation = terminal.update(cx, |terminal, cx| {
                terminal.presentation(cx).expect("measured terminal")
            });
            view.update(cx, |fixture, cx| {
                fixture.presentation = Some(presentation.clone());
                cx.notify();
            });
            window.draw(cx).clear(cx);
            presentation
        })
    }

    #[test]
    fn a_part_of_the_screen_shows_the_end_and_a_useful_cursor() {
        let mut screen = crate::terminal_engine::Screen {
            rows: vec!["x".into(); 30],
            cursor: (0, 7),
            cursor_visible: false,
            cursor_faint: false,
        };
        screen.rows.extend(vec![String::new(); 2]);
        assert_eq!(inset_shift(&screen, 14, false), 16);
        assert_eq!(inset_shift(&screen, 14, true), 7);
        screen.cursor_visible = true;
        assert_eq!(inset_shift(&screen, 14, false), 7);
        assert_eq!(inset_shift(&screen, 40, false), 0);
    }

    #[test]
    fn a_part_of_the_screen_stays_in_its_place_while_output_is_missing() {
        with_view(|window, view, _| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            let shift = |window: &mut VisualTestContext| {
                window.update(|window, cx| {
                    terminal.update(cx, |terminal, cx| terminal.redraw(cx));
                    window.draw(cx).clear(cx);
                    terminal.read(cx).grid_shift
                })
            };
            window.update(|window, cx| {
                let pane = window.viewport_size().height * 2.;
                terminal.update(cx, |terminal, cx| terminal.set_inset(Some(pane), cx));
            });
            shift(window);
            window.update(|_, cx| {
                let rows = b"row\r\n".repeat(200);
                terminal.update(cx, |terminal, cx| terminal.feed(&rows, false, cx));
            });
            let before = shift(window);
            assert!(before > 0);
            window.update(|_, cx| {
                terminal.update(cx, |terminal, _| {
                    terminal.begin_snapshot(80, 24, false, true);
                    assert!(terminal.screen().is_none());
                });
            });
            assert_eq!(shift(window), before);
        });
    }

    #[test]
    fn terminal_snapshot_swaps_atomically_and_live_output_completes_the_parser() {
        with_view(|window, view, commands| {
            let sent = commands.borrow().len();
            window.update(|window, cx| {
                let terminal = view.read(cx).terminal.clone();
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("kept".into()));
                terminal.update(cx, |terminal, cx| {
                    terminal.set_clipboard_writes(true);
                    let cursor = |terminal: &mut Terminal| {
                        let cursor = terminal.engine.as_mut().unwrap().cursor().unwrap();
                        (cursor.col, cursor.row)
                    };
                    let before = cursor(terminal);
                    terminal.begin_snapshot(80, 24, false, false);
                    terminal.snapshot_chunk(b"new\x1b[6n\x1b]52;c;b25l\x07");
                    terminal.snapshot_chunk(b"\x1b[3;");
                    assert_eq!(cursor(terminal), before);
                    terminal.finish_snapshot(window, cx);
                    assert_eq!(cursor(terminal), (3, 0));
                    terminal.feed(b"4HX", false, cx);
                    assert_eq!(cursor(terminal), (4, 2));
                });
                assert_eq!(
                    cx.read_from_clipboard()
                        .and_then(|item| item.text())
                        .as_deref(),
                    Some("kept")
                );
                assert_eq!(commands.borrow().len(), sent);
            });
        });
    }

    #[test]
    fn terminal_snapshot_keeps_a_view_scrolled_back_during_reconstruction() {
        with_view(|window, view, _| {
            window.update(|window, cx| {
                let terminal = view.read(cx).terminal.clone();
                terminal.update(cx, |terminal, cx| {
                    terminal.feed(&b"history\r\n".repeat(200), false, cx);
                    terminal.begin_snapshot(80, 24, false, false);
                    terminal.snapshot_chunk(b"new");
                    terminal.engine.as_mut().unwrap().scroll(5).unwrap();
                    assert_eq!(terminal.scrollback().unwrap().behind(), 5);
                    terminal.finish_snapshot(window, cx);
                    assert_eq!(terminal.scrollback().unwrap().behind(), 5);
                    assert!(terminal.snapshot.is_none());
                });
            });
        });
    }

    /// The shown terminal lacks output, but the user reads what it shows.
    #[test]
    fn a_replacement_after_left_out_output_waits_until_the_view_is_back_at_the_end() {
        with_view(|window, view, commands| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            let sent = commands.borrow().len();
            window.update(|window, cx| {
                terminal.update(cx, |terminal, cx| {
                    terminal.feed(&b"history\r\n".repeat(200), false, cx);
                    terminal.engine.as_mut().unwrap().scroll(5).unwrap();
                    terminal.set_clipboard_writes(true);
                    terminal.begin_snapshot(80, 24, false, true);
                    terminal.snapshot_chunk(b"\x1b[?2004hreplaced");
                    terminal.finish_snapshot(window, cx);
                    // Live output reaches both. Only the replacement knows
                    // what the program refers to, so it alone answers.
                    terminal.feed(b" and live\x1b[6n\x1b]52;c;b25l\x07", false, cx);
                    assert!(terminal.bracketed_paste());
                    // Another state is on its way when the user goes on.
                    terminal.begin_snapshot(80, 24, false, false);
                    assert!(terminal.bracketed_paste());
                });
                window.draw(cx).clear(cx);
                terminal.update(cx, |terminal, cx| {
                    assert_eq!(terminal.scrollback().unwrap().behind(), 5);
                    terminal.engine.as_mut().unwrap().scroll(-5).unwrap();
                    terminal.redraw(cx);
                });
                window.draw(cx).clear(cx);
                terminal.update(cx, |terminal, _| {
                    assert!(terminal.replacement.is_none());
                    let cursor = terminal.engine.as_mut().unwrap().cursor().unwrap();
                    assert_eq!((cursor.col, cursor.row), (17, 0));
                });
            });
            let copied = window.update(|_, cx| cx.read_from_clipboard()?.text());
            assert_eq!(copied.as_deref(), Some("one"));
            assert!(matches!(
                &commands.borrow()[sent..],
                [Command::Input { bytes, .. }] if bytes == b"\x1b[1;18R"
            ));
        });
    }

    /// Whoever searches does not see what is new. Where that decides what
    /// happens next, it is shown to them all the same, and they go on searching
    /// in it.
    #[test]
    fn a_replacement_behind_a_search_is_shown_on_demand() {
        with_view(|window, view, _| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            window.update(|window, cx| {
                terminal.update(cx, |terminal, cx| {
                    terminal.feed(b"\x1b[2J\x1b[HDelete one?", false, cx);
                    assert!(terminal.shows_newest());
                    terminal.open_search(window, cx);
                    terminal.begin_snapshot(80, 24, false, true);
                    terminal.snapshot_chunk(b"Delete all?");
                    terminal.finish_snapshot(window, cx);
                });
                window.draw(cx).clear(cx);
                terminal.update(cx, |terminal, cx| {
                    assert!(terminal.up_to_date() && !terminal.shows_newest());
                    terminal.show_newest(window, cx);
                    assert!(terminal.replacement.is_none() && terminal.shows_newest());
                    assert!(terminal.search.as_ref().is_some_and(|search| search.open));
                    let cursor = terminal.engine.as_mut().unwrap().cursor().unwrap();
                    assert_eq!((cursor.col, cursor.row), (11, 0));
                });
            });
        });
    }

    /// The picture of a lost connection stays until the next one has sent the
    /// whole state. Nothing that is typed meanwhile goes anywhere.
    #[test]
    fn a_terminal_keeps_its_picture_and_takes_no_input_until_its_host_is_back() {
        with_view(|window, view, commands| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            let refused = Rc::new(Cell::new(0));
            let count = refused.clone();
            let _refusals = window.update(|_, cx| {
                cx.subscribe(&terminal, move |_, _: &Refused, _| {
                    count.set(count.get() + 1);
                })
            });
            let cursor = |window: &mut VisualTestContext| {
                window.update(|_, cx| {
                    terminal.update(cx, |terminal, _| {
                        let cursor = terminal.engine.as_mut().unwrap().cursor().unwrap();
                        (cursor.col, cursor.row)
                    })
                })
            };
            let last = cursor(window);
            let sent = commands.borrow().len();
            window.update(|_, cx| {
                terminal.update(cx, |terminal, cx| {
                    // A state that was on its way never gets complete.
                    terminal.begin_snapshot(80, 24, false, true);
                    terminal.lose(cx);
                    assert!(!terminal.up_to_date());
                    assert!(!terminal.type_text("typed by a chat", false));
                    terminal.report_size();
                });
            });
            window.simulate_keystrokes("a enter ctrl-c");
            window.simulate_input("text");
            assert_eq!(
                commands.borrow().len(),
                sent,
                "nothing goes to the lost host"
            );
            assert_eq!(cursor(window), last);
            let typed = refused.get();
            assert!(typed >= 4, "the window learns of each attempt: {typed}");

            let next = Rc::new(RefCell::new(Vec::new()));
            let new = next.clone();
            window.update(|window, cx| {
                terminal.update(cx, |terminal, cx| {
                    let commands = move |command| {
                        new.borrow_mut().push(command);
                        Ok(())
                    };
                    terminal.rejoin(commands, cx);
                    assert!(!terminal.up_to_date());
                    assert!(!terminal.type_text("typed by a chat", false));
                });
                window.draw(cx).clear(cx);
            });
            assert!(
                matches!(next.borrow()[..], [Command::Resize(..)]),
                "the new connection learns the size"
            );
            window.simulate_keystrokes("b");
            window.update(|window, cx| {
                terminal.update(cx, |terminal, cx| {
                    terminal.begin_snapshot(80, 24, true, false);
                    terminal.snapshot_chunk(b"the state of now");
                    assert!(!terminal.up_to_date());
                    let shown = terminal.engine.as_mut().unwrap().cursor().unwrap();
                    assert_eq!((shown.col, shown.row), last, "half a state is not shown");
                    terminal.finish_snapshot(window, cx);
                    assert!(terminal.up_to_date());
                });
            });
            assert_eq!(cursor(window), (16, 0));
            assert_eq!(commands.borrow().len(), sent);
            assert_eq!(next.borrow().len(), 1);
            window.simulate_keystrokes("enter");
            assert!(matches!(next.borrow()[1..], [Command::Input { .. }]));
            assert_eq!(refused.get(), typed + 1);
        });
    }

    /// Whoever reads in the history of a terminal keeps the place. What the
    /// host sends after the return is shown at the end of that.
    #[test]
    fn the_state_after_a_reconnect_waits_for_a_reader() {
        with_view(|window, view, _| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            window.update(|window, cx| {
                terminal.update(cx, |terminal, cx| {
                    terminal.feed(&b"history\r\n".repeat(200), false, cx);
                    terminal.engine.as_mut().unwrap().scroll(5).unwrap();
                    terminal.lose(cx);
                    terminal.rejoin(|_| Ok(()), cx);
                    terminal.begin_snapshot(80, 24, true, false);
                    terminal.snapshot_chunk(b"new");
                    terminal.finish_snapshot(window, cx);
                    assert_eq!(terminal.scrollback().unwrap().behind(), 5);
                    // A chat reads the current state all the same.
                    assert!(terminal.up_to_date());
                    assert_eq!(terminal.screen().unwrap().rows[0], "new");
                    assert!(!terminal.shows_newest());
                    terminal.engine.as_mut().unwrap().scroll(-5).unwrap();
                    terminal.redraw(cx);
                });
                window.draw(cx).clear(cx);
                terminal.update(cx, |terminal, _| {
                    assert!(terminal.replacement.is_none());
                    let cursor = terminal.engine.as_mut().unwrap().cursor().unwrap();
                    assert_eq!((cursor.col, cursor.row), (3, 0));
                });
            });
        });
    }

    #[test]
    fn a_replacement_waiting_for_a_reader_releases_an_unfinished_update() {
        with_view(|window, view, _| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            window.update(|window, cx| {
                terminal.update(cx, |t, cx| {
                    t.feed(&b"history\r\n".repeat(200), false, cx);
                    t.engine.as_mut().unwrap().scroll(5).unwrap();
                    t.lose(cx);
                    t.rejoin(|_| Ok(()), cx);
                    t.begin_snapshot(80, 24, true, false);
                    t.snapshot_chunk(b"new\x1b[?2026h");
                    t.finish_snapshot(window, cx);
                    assert!(t.replacement.is_some() && t.screen().is_none());
                });
            });
            window.run_until_parked();
            window
                .executor()
                .advance_clock(super::SYNCHRONIZED_UPDATE_TIMEOUT);
            window.run_until_parked();
            window.update(|_, cx| {
                terminal.update(cx, |t, _| {
                    assert_eq!(t.scrollback().unwrap().behind(), 5);
                    assert_eq!(t.screen().unwrap().rows[0], "new");
                });
            });
        });
    }

    /// An older host repeats its history as output, which must not follow the
    /// last picture.
    #[test]
    fn a_history_sent_as_output_replaces_the_picture_of_the_lost_connection() {
        with_view(|window, view, _| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            window.update(|_, cx| {
                terminal.update(cx, |terminal, cx| {
                    terminal.lose(cx);
                    terminal.rejoin(|_| Ok(()), cx);
                    terminal.feed(b"history ", true, cx);
                    terminal.feed(b"again", true, cx);
                    let screen = terminal.screen().unwrap();
                    assert_eq!(screen.rows[0], "history again");
                    assert!(terminal.up_to_date());
                });
            });
        });
    }

    #[test]
    fn a_program_writes_the_clipboard_only_live_and_while_the_setting_allows_it() {
        with_view(|window, view, commands| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            let clipboard = |window: &mut VisualTestContext| {
                window.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
            };
            let feed = |window: &mut VisualTestContext, bytes: &[u8], replay: bool| {
                window.update(|_, cx| {
                    terminal.update(cx, |terminal, cx| terminal.feed(bytes, replay, cx))
                });
            };
            window.update(|_, cx| {
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("kept".into()))
            });
            let sent = commands.borrow().len();
            // "one", "two" and "three" as OSC 52 writes to the standard clipboard.
            // Off, as a view starts and as the setting can leave it.
            feed(window, b"\x1b]52;c;b25l\x07", false);
            assert_eq!(clipboard(window).as_deref(), Some("kept"));
            window.update(|_, cx| {
                terminal.update(cx, |terminal, _| terminal.set_clipboard_writes(true))
            });
            // Replayed output never copies; a query is not answered.
            feed(window, b"\x1b]52;c;dHdv\x07", true);
            feed(window, b"\x1b]52;c;?\x07", false);
            assert_eq!(clipboard(window).as_deref(), Some("kept"));
            feed(window, b"\x1b]52;c;dHdv\x1b\\", false);
            assert_eq!(clipboard(window).as_deref(), Some("two"));
            window.update(|_, cx| {
                terminal.update(cx, |terminal, _| terminal.set_clipboard_writes(false))
            });
            feed(window, b"\x1b]52;c;dGhyZWU=\x07", false);
            assert_eq!(clipboard(window).as_deref(), Some("two"));
            assert_eq!(commands.borrow().len(), sent, "nothing goes to the program");
        });
    }

    /// In-process (view): a synchronized update is painted when it ends, or
    /// when it lasted too long; a reset leaves neither a hold nor its timer.
    #[test]
    fn a_synchronized_update_is_painted_when_it_ends_or_takes_too_long() {
        with_view(|window, view, _| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            // Rows shaped so far, and whether the painted frame is held.
            let paint = |window: &mut VisualTestContext| {
                window.update(|window, cx| {
                    window.draw(cx).clear(cx);
                    let terminal = terminal.read(cx);
                    assert!(terminal.painted_current());
                    (
                        terminal.shaped_rows,
                        terminal.engine.as_ref().is_some_and(Engine::frame_held),
                    )
                })
            };
            let feed = |window: &mut VisualTestContext, bytes: &[u8]| {
                window.update(|_, cx| {
                    terminal.update(cx, |terminal, cx| terminal.feed(bytes, false, cx))
                });
            };
            let wait = |window: &mut VisualTestContext, time: Duration| {
                window.executor().advance_clock(time);
                window.run_until_parked();
            };
            let (before, held) = paint(window);
            assert!(!held);

            feed(window, b"\x1b[?2026h\x1b[2J\x1b[Hhalf");
            assert_eq!(paint(window), (before, true), "nothing new is drawn");
            let active = |window: &mut VisualTestContext| {
                window.update(|_, cx| terminal.update(cx, |t, _| t.screen()))
            };
            assert!(active(window).is_none(), "a partial redraw is not a prompt");
            feed(window, b" and whole\x1b[?2026l");
            assert_eq!(active(window).unwrap().rows[0], "half and whole");
            let (ended, held) = paint(window);
            assert!(ended > before && !held, "the update is drawn at its end");
            window.update(|_, cx| assert!(terminal.read(cx).held_frame_release.is_none()));

            feed(window, b"\x1b[?2026h\r\nnever ended");
            wait(
                window,
                super::SYNCHRONIZED_UPDATE_TIMEOUT - Duration::from_millis(1),
            );
            assert_eq!(paint(window), (ended, true));
            wait(window, Duration::from_millis(2));
            window.update(|_, cx| assert!(terminal.read(cx).held_frame_release.is_none()));
            let (released, held) = paint(window);
            assert!(active(window).is_some());
            assert!(released > ended && !held, "the timeout shows the output");

            feed(window, b"\x1b[?2026l");
            feed(window, b"\x1b[?2026hagain");
            assert!(paint(window).1);
            window.update(|_, cx| {
                terminal.update(cx, |terminal, cx| terminal.reset(1, cx));
                let terminal = terminal.read(cx);
                assert!(!terminal.engine.as_ref().is_some_and(Engine::frame_held));
                assert!(terminal.held_frame_release.is_none());
            });
        });
    }

    /// A replay can arrive before a view's first layout, and after a reset for
    /// a reconnect: it is parsed at the PTY's grid, not at the initial one.
    #[test]
    fn a_pty_size_reaches_the_emulator_before_the_first_layout() {
        fn column_after_a_far_write(terminal: &mut Terminal, cx: &mut Context<Terminal>) -> u16 {
            terminal.feed(b"\x1b[1;100HX", true, cx);
            let engine = terminal.engine.as_mut().expect("an engine");
            engine.cursor().expect("a cursor").col
        }
        with_view(|window, view, _| {
            let pty = PtyGrid {
                cols: 120,
                rows: 30,
                takeover: false,
            };
            // A new view that was never laid out.
            let fresh = window
                .update(|_, cx| cx.new(|cx| Terminal::new(|_| Ok(()), LinkOrigin::Local, cx)));
            window.update(|_, cx| {
                fresh.update(cx, |terminal, cx| {
                    assert!(!terminal.geometry_ready);
                    terminal.set_pty_size(Some(pty), cx);
                    assert_eq!((terminal.size.cols, terminal.size.rows), (120, 30));
                    assert!(!terminal.geometry_ready, "the layout still sizes the view");
                    assert_eq!(column_after_a_far_write(terminal, cx), 100);
                })
            });

            // A laid-out view that is reset for a reconnect.
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            window.update(|window, cx| window.draw(cx).clear(cx));
            window.update(|_, cx| {
                terminal.update(cx, |terminal, cx| {
                    assert!(terminal.geometry_ready);
                    terminal.reset(1, cx);
                    let wider = PtyGrid {
                        cols: terminal.pane_size.cols + 60,
                        rows: terminal.pane_size.rows,
                        takeover: false,
                    };
                    terminal.set_pty_size(Some(wider), cx);
                    assert_eq!(terminal.size.cols, wider.cols);
                    assert!(!terminal.geometry_ready);
                })
            });
            // The next layout keeps the PTY's grid and reports the pane's size.
            window.update(|window, cx| window.draw(cx).clear(cx));
            window.update(|_, cx| {
                let terminal = terminal.read(cx);
                assert!(terminal.geometry_ready);
                assert_eq!(terminal.size.cols, terminal.pane_size.cols + 60);
            });
        });
    }

    #[test]
    fn a_pty_size_set_by_another_client_is_marked_and_can_be_taken_over() {
        with_view(|window, view, commands| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            let draw = |window: &mut VisualTestContext| {
                window.update(|window, cx| window.draw(cx).clear(cx));
            };
            let set = |window: &mut VisualTestContext, pty: Option<PtyGrid>| {
                window.update(|_, cx| {
                    terminal.update(cx, |terminal, cx| terminal.set_pty_size(pty, cx))
                });
                window.update(|window, cx| window.draw(cx).clear(cx));
            };
            let read = |window: &mut VisualTestContext| {
                window.update(|_, cx| {
                    let terminal = terminal.read(cx);
                    (terminal.size, terminal.pane_size, terminal.size_marker())
                })
            };
            let take_overs = || {
                commands
                    .borrow()
                    .iter()
                    .filter(|command| matches!(command, Command::TakeOver))
                    .count()
            };
            draw(window);
            // Until the server tells, the grid is the pane's and nothing is marked.
            let (grid, pane, marker) = read(window);
            assert_eq!(grid, pane);
            assert_eq!(marker, None);
            assert!(window.debug_bounds("terminal-size-marker").is_none());

            // A narrower and shorter PTY: the emulator takes its size, the
            // rest of the pane is marked and the pane's size is still reported.
            let smaller = PtyGrid {
                cols: pane.cols - 10,
                rows: pane.rows - 4,
                takeover: true,
            };
            set(window, Some(smaller));
            let (grid, unchanged, marker) = read(window);
            assert_eq!((grid.cols, grid.rows), (smaller.cols, smaller.rows));
            assert_eq!(unchanged, pane);
            let marker = marker.expect("a marker");
            assert_eq!(
                marker.marked,
                Marked {
                    right: true,
                    bottom: true
                }
            );
            assert_eq!(marker.label, format!("{}×{}", smaller.cols, smaller.rows));
            assert!(marker.tooltip().contains("Click to use this window's size"));
            commands.borrow_mut().clear();
            window.update(|_, cx| terminal.update(cx, |terminal, _| terminal.report_size()));
            assert!(matches!(
                commands.borrow().last(),
                Some(Command::Resize(cols, rows)) if (*cols, *rows) == (pane.cols, pane.rows)
            ));

            // The badge takes the size over.
            let badge = window
                .debug_bounds("terminal-size-marker")
                .expect("the size badge");
            window.simulate_click(badge.center(), Modifiers::default());
            assert_eq!(take_overs(), 1);

            // Under `smallest` there is nothing to take over.
            set(
                window,
                Some(PtyGrid {
                    takeover: false,
                    ..smaller
                }),
            );
            let (_, _, marker) = read(window);
            assert!(marker
                .expect("a marker")
                .tooltip()
                .starts_with("Another client shows"));
            let badge = window
                .debug_bounds("terminal-size-marker")
                .expect("the size badge");
            window.simulate_click(badge.center(), Modifiers::default());
            assert_eq!(take_overs(), 1);

            // A taller PTY moves up as far as its cursor's row needs.
            let taller = PtyGrid {
                cols: pane.cols,
                rows: pane.rows + 10,
                takeover: true,
            };
            set(window, Some(taller));
            let lines = "\r\n".repeat(usize::from(taller.rows) * 2);
            window.update(|_, cx| {
                terminal.update(cx, |terminal, cx| {
                    terminal.feed(lines.as_bytes(), false, cx)
                })
            });
            draw(window);
            let (grid, _, marker) = read(window);
            assert_eq!(grid.rows, taller.rows);
            assert_eq!(
                marker.expect("a marker").marked,
                Marked::default(),
                "a taller grid leaves no area of the pane to mark"
            );
            let (shift, top_left) = window.update(|_, cx| {
                let terminal = terminal.read(cx);
                let origin = terminal.bounds.origin + point(px(1.), px(1.));
                (terminal.grid_shift, terminal.cell_at(origin))
            });
            assert_eq!(shift, 10);
            assert_eq!(top_left, (0, 10), "the pane's top shows the grid's row 10");

            // At the pane's size again, nothing is marked.
            set(
                window,
                Some(PtyGrid {
                    cols: pane.cols,
                    rows: pane.rows,
                    takeover: true,
                }),
            );
            let (grid, _, marker) = read(window);
            assert_eq!(grid, pane);
            assert_eq!(marker, None);
            assert_eq!(window.update(|_, cx| terminal.read(cx).grid_shift), 0);
            assert!(window.debug_bounds("terminal-size-marker").is_none());
        });
    }

    #[test]
    fn local_pane_resize_holds_size_marker_until_grace_period_passes() {
        with_view(|window, view, commands| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            let draw = |window: &mut VisualTestContext| {
                window.update(|window, cx| window.draw(cx).clear(cx));
            };
            draw(window);
            let initial = window.update(|_, cx| terminal.read(cx).pane_size);
            window.update(|_, cx| {
                terminal.update(cx, |terminal, cx| {
                    terminal.set_pty_size(
                        Some(PtyGrid {
                            cols: initial.cols,
                            rows: initial.rows,
                            takeover: true,
                        }),
                        cx,
                    )
                })
            });
            draw(window);

            // Growing the pane reports the new size and hides the size marker
            // during the roundtrip grace period.
            commands.borrow_mut().clear();
            let (handle, viewport) =
                window.update(|window, _| (window.window_handle(), window.viewport_size()));
            window.simulate_window_resize(
                handle,
                size(viewport.width + px(200.), viewport.height + px(120.)),
            );
            draw(window);
            let grown = window.update(|_, cx| terminal.read(cx).pane_size);
            assert!(grown.cols > initial.cols || grown.rows > initial.rows);
            assert!(matches!(
                commands.borrow().last(),
                Some(Command::Resize(cols, rows)) if (*cols, *rows) == (grown.cols, grown.rows)
            ));
            assert_eq!(
                window.update(|_, cx| terminal.read(cx).size_marker()),
                None,
                "normal local resize must not immediately flash the multi-client marker"
            );
            assert!(window.debug_bounds("terminal-size-marker").is_none());

            // If the server never adopts the larger size (another client holds
            // the PTY), the marker appears once the grace period runs out.
            window
                .executor()
                .advance_clock(super::SIZE_MARKER_GRACE + std::time::Duration::from_millis(1));
            window.run_until_parked();
            draw(window);
            let marker = window
                .update(|_, cx| terminal.read(cx).size_marker())
                .expect("marker appears after grace period when PTY stayed smaller");
            assert_eq!(marker.label, format!("{}×{}", initial.cols, initial.rows));
            assert!(window.debug_bounds("terminal-size-marker").is_some());
        });
    }

    #[test]
    fn a_taller_grid_moves_only_as_far_as_its_cursor_needs() {
        assert_eq!(grid_shift(24, 24, 23), 0);
        assert_eq!(grid_shift(24, 34, 10), 0);
        assert_eq!(grid_shift(24, 34, 24), 1);
        assert_eq!(grid_shift(24, 34, 33), 10);
        assert_eq!(grid_shift(24, 34, 60), 10);
        assert_eq!(grid_shift(30, 24, 23), 0);
        let pane = Size { cols: 80, rows: 24 };
        let marker = |cols, rows| {
            SizeMarker::new(
                pane,
                Some(PtyGrid {
                    cols,
                    rows,
                    takeover: true,
                }),
            )
            .map(|marker| (marker.marked.right, marker.marked.bottom))
        };
        assert_eq!(SizeMarker::new(pane, None), None);
        assert_eq!(marker(80, 24), None);
        assert_eq!(marker(70, 24), Some((true, false)));
        assert_eq!(marker(80, 20), Some((false, true)));
        assert_eq!(marker(100, 30), Some((false, false)));
        assert_eq!(marker(100, 20), Some((false, true)));
    }

    #[test]
    fn scrollbar_and_bottom_control_move_through_the_scrollback() {
        with_view(|window, view, commands| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            let behind = |window: &mut VisualTestContext| {
                window.update(|window, cx| {
                    window.draw(cx).clear(cx);
                    terminal.read(cx).scrollback().expect("scrollback").behind()
                })
            };
            let edge = |window: &mut VisualTestContext| {
                let bounds = window.update(|_, cx| terminal.read(cx).bounds);
                point(bounds.right() - px(20.), bounds.center().y)
            };
            // Without history there is neither a thumb nor the control.
            assert_eq!(behind(window), 0);
            let near = edge(window);
            window.simulate_mouse_move(near, None, Modifiers::default());
            assert_eq!(behind(window), 0);
            assert!(window.debug_bounds("terminal-scrollbar").is_none());
            assert!(window.debug_bounds("terminal-scroll-bottom").is_none());

            let mut output = b"\x1b[?1003l\x1b[?1006l".to_vec();
            for line in 0..400 {
                output.extend_from_slice(format!("line {line}\r\n").as_bytes());
            }
            window.update(|_, cx| {
                terminal.update(cx, |terminal, cx| terminal.feed(&output, false, cx))
            });
            // The scrollbar stays out of the way until the pointer is at the
            // right edge, and leaves again a moment later.
            assert_eq!(behind(window), 0);
            assert!(window.debug_bounds("terminal-scrollbar").is_none());
            window.simulate_mouse_move(near, None, Modifiers::default());
            assert_eq!(behind(window), 0);
            assert!(window.debug_bounds("terminal-scrollbar").is_some());
            window.executor().advance_clock(super::SCROLLBAR_LINGER);
            window.run_until_parked();
            assert_eq!(behind(window), 0);
            assert!(window.debug_bounds("terminal-scrollbar").is_none());
            window.simulate_mouse_move(near, None, Modifiers::default());
            assert_eq!(behind(window), 0);
            let track = window
                .debug_bounds("terminal-scrollbar")
                .expect("scrollbar");
            assert!(window.debug_bounds("terminal-scroll-bottom").is_none());

            // A press at the top of the track brings the oldest rows.
            let sent = commands.borrow().len();
            let top = point(track.center().x, track.top() + px(1.));
            window.simulate_mouse_move(top, None, Modifiers::default());
            window.simulate_mouse_down(top, MouseButton::Left, Modifiers::default());
            window.simulate_mouse_up(top, MouseButton::Left, Modifiers::default());
            let hidden = behind(window);
            assert!(hidden > 300, "{hidden} rows below the viewport");
            assert_eq!(
                window.update(|_, cx| terminal.read(cx).scrollback().expect("scrollback").offset),
                0
            );
            assert!(window.update(|_, cx| terminal.read(cx).scrollbar_grab.is_none()));

            // The held thumb follows the pointer, also outside the track, and
            // stays in view while it is held.
            let middle = point(track.left() - px(80.), track.center().y);
            window.simulate_mouse_down(top, MouseButton::Left, Modifiers::default());
            window.update(|window, cx| window.draw(cx).clear(cx));
            window.simulate_mouse_move(middle, Some(MouseButton::Left), Modifiers::default());
            let halfway = behind(window);
            assert!(
                halfway > 100 && halfway < hidden - 100,
                "{halfway} of {hidden}"
            );
            window.executor().advance_clock(super::SCROLLBAR_LINGER * 2);
            window.run_until_parked();
            assert_eq!(behind(window), halfway);
            assert!(window.debug_bounds("terminal-scrollbar").is_some());
            window.simulate_mouse_up(middle, MouseButton::Left, Modifiers::default());
            window.update(|window, cx| window.draw(cx).clear(cx));
            window.simulate_mouse_move(top, None, Modifiers::default());
            assert_eq!(behind(window), halfway);

            // The setting takes the control away and brings it back.
            assert!(window.debug_bounds("terminal-scroll-bottom").is_some());
            window.update(|_, cx| {
                terminal.update(cx, |terminal, cx| terminal.set_scroll_to_bottom(false, cx))
            });
            assert_eq!(behind(window), halfway);
            assert!(window.debug_bounds("terminal-scroll-bottom").is_none());
            window.update(|_, cx| {
                terminal.update(cx, |terminal, cx| terminal.set_scroll_to_bottom(true, cx))
            });
            assert_eq!(behind(window), halfway);

            // The control returns to the newest rows and goes away.
            let control = window
                .debug_bounds("terminal-scroll-bottom")
                .expect("scroll to bottom control");
            window.simulate_click(control.center(), Modifiers::default());
            assert_eq!(behind(window), 0);
            assert!(window.debug_bounds("terminal-scroll-bottom").is_none());
            // Nothing of this is input for the program.
            assert_eq!(commands.borrow().len(), sent);
        });
    }

    #[test]
    fn outgoing_painter_uses_recorded_geometry_without_input_or_size_claims() {
        with_view(|window, view, commands| {
            // Establish the positive control through the production input path.
            let before_input = commands.borrow().len();
            window.simulate_input("x");
            assert!(commands.borrow().len() > before_input);
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            let baseline = window.update(|_, cx| {
                let terminal = terminal.read(cx);
                assert!(terminal.painted_current());
                (
                    terminal.pane_bounds,
                    terminal.metrics,
                    terminal.size,
                    terminal.resized_pixel_cell,
                    terminal.frames,
                    terminal.painted_revision,
                    terminal.paint_sequence,
                )
            });
            let command_count = commands.borrow().len();
            let presentation = retain(window, &view);
            assert_eq!(presentation.bounds(), baseline.0);
            let translated = window.debug_bounds("outgoing-terminal").unwrap();
            assert_eq!(translated.size, baseline.0.size);
            assert_ne!(translated.origin, baseline.0.origin);
            // Force a different allocation while the retained canvas keeps its
            // recorded extent. No terminal layout runs on this path.
            let handle = window.update(|window, _| window.window_handle());
            window.simulate_window_resize(handle, size(px(420.), px(260.)));
            window.update(|window, cx| {
                terminal.update(cx, |terminal, cx| {
                    terminal.feed(b"\r\nbackground output", false, cx);
                    terminal.focus(window, cx);
                });
                window.draw(cx).clear(cx);
            });
            window.simulate_input("passive");
            window.simulate_keystrokes("enter up");
            let position = point(px(45.), px(30.));
            window.simulate_click(position, Modifiers::default());
            window.simulate_mouse_move(position, None, Modifiers::default());
            window.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Lines(point(0., -2.)),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::Pointer,
            });
            window.simulate_click(
                position,
                Modifiers {
                    control: true,
                    platform: true,
                    ..Modifiers::default()
                },
            );
            // A leftover capture listener would cancel this sentinel gesture
            // even though the passive canvas has no element mouse handlers.
            let cell = links::Cell { col: 0, row: 0 };
            let target = links::Target::allowed(LinkHit {
                uri: "https://example.com/".into(),
                kind: LinkKind::Osc8,
            })
            .unwrap();
            window.update(|_, cx| {
                terminal.update(cx, |terminal, _| {
                    terminal.pointer.capture_link();
                    terminal
                        .links
                        .press(cell, target.clone(), (1., 1.), terminal.generation);
                });
            });
            window.simulate_mouse_move(
                point(px(-20.), px(-20.)),
                MouseButton::Left,
                Modifiers::default(),
            );
            window.update(|window, cx| {
                assert!(presentation.is_valid(cx));
                terminal.update(cx, |terminal, _| {
                    assert!(terminal
                        .links
                        .finish(Some(cell), (1., 1.), terminal.generation, Some(target))
                        .is_some());
                    assert_eq!(terminal.pane_bounds, baseline.0);
                    assert_eq!(terminal.metrics, baseline.1);
                    assert_eq!(terminal.size, baseline.2);
                    assert_eq!(terminal.resized_pixel_cell, baseline.3);
                    assert_eq!(terminal.frames, baseline.4);
                    assert_eq!(terminal.painted_revision, baseline.5);
                    assert!(
                        !terminal.painted_current(),
                        "passive output is not visible activity"
                    );
                    assert!(terminal.paint_sequence > baseline.6, "shared painter ran");
                    assert!(terminal.focus.is_focused(window));
                    assert!(terminal.composition.is_empty());
                });
            });
            assert!(window.opened_url().is_none());
            assert_eq!(commands.borrow().len(), command_count);
        });
    }

    #[test]
    fn presentation_style_insets_grid_scales_line_height_and_tints_background_opacity() {
        with_view(|window, view, _| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            let (base_pane, base_bounds, base_size, base_line_height) = window.update(|_, cx| {
                let t = terminal.read(cx);
                (t.pane_bounds, t.bounds, t.size, t.metrics.line_height)
            });

            window.update(|window, cx| {
                terminal.update(cx, |t, cx| {
                    t.apply_presentation_style(0.77, (16., 12.), 1.25, cx);
                });
                window.draw(cx).clear(cx);
            });

            let (padded_pane, padded_bounds, padded_size, padded_metrics, bg_rgba) =
                window.update(|_, cx| {
                    let t = terminal.read(cx);
                    (
                        t.pane_bounds,
                        t.bounds,
                        t.size,
                        t.metrics,
                        super::terminal_bg_rgba(0x18191c, t.background_opacity),
                    )
                });

            // Outer pane bounds stay edge-to-edge while the cell grid is inset by padding.
            assert_eq!(padded_pane, base_pane);
            assert!(padded_bounds.origin.x >= base_pane.origin.x + px(16.));
            assert!(padded_bounds.origin.y >= base_pane.origin.y + px(12.));
            assert!(padded_bounds.size.width <= base_bounds.size.width - px(24.));
            assert!(padded_size.cols < base_size.cols);
            assert!(padded_size.rows < base_size.rows);
            assert!(padded_metrics.line_height > base_line_height);
            assert!(padded_metrics.underline_inset > px(0.));
            assert!((bg_rgba.a - 0.77).abs() < 0.005);

            // Clamping: generous padding on a tiny window never collapses the grid below 1x1.
            let handle = window.update(|window, _| window.window_handle());
            window.simulate_window_resize(handle, size(px(80.), px(50.)));
            window.update(|window, cx| {
                terminal.update(cx, |t, cx| {
                    t.apply_presentation_style(1.0, (32., 32.), 1.25, cx);
                });
                window.draw(cx).clear(cx);
            });
            window.update(|_, cx| {
                let t = terminal.read(cx);
                assert!(t.size.cols >= 1 && t.size.rows >= 1);
                assert_eq!(
                    super::terminal_bg_rgba(0x18191c, t.background_opacity).a,
                    1.0
                );
            });
        });
    }

    /// In-process (view): a plain click opens a link once the double-click
    /// window passes; drags, double clicks and Shift select instead. Over a
    /// program that takes the mouse the plain click is the program's, and
    /// Ctrl/Cmd-click opens at once.
    #[test]
    fn a_plain_click_opens_a_link_and_selection_gestures_do_not() {
        with_view(|window, view, commands| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            window.update(|_, cx| {
                terminal.update(cx, |terminal, cx| {
                    terminal.feed(
                        b"\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[2J\x1b[H\
                          https://example.com/a\r\nhttps://example.com/b\r\n\
                          https://example.com/c\r\nhttps://example.com/d\r\n\
                          https://example.com/e\r\nhttps://example.com/f",
                        false,
                        cx,
                    )
                })
            });
            window.update(|window, cx| window.draw(cx).clear(cx));
            let at = |window: &mut VisualTestContext, col: u16, row: u16| {
                window.update(|_, cx| {
                    let terminal = terminal.read(cx);
                    terminal.bounds.origin
                        + point(
                            terminal.metrics.cell_width * (f32::from(col) + 0.5),
                            terminal.metrics.line_height * (f32::from(row) + 0.5),
                        )
                })
            };
            let wait = |window: &mut VisualTestContext, time: Duration| {
                window.executor().advance_clock(time);
                window.run_until_parked();
            };
            let selected = |window: &mut VisualTestContext| {
                window.update(|_, cx| {
                    terminal.update(cx, |terminal, _| {
                        terminal
                            .engine
                            .as_mut()
                            .and_then(|engine| engine.selection_text().unwrap())
                            .is_some_and(|text| !text.is_empty())
                    })
                })
            };
            let plain = Modifiers::default();

            // Hover alone underlines the whole link and offers it, opening nothing.
            let a = at(window, 3, 0);
            window.simulate_mouse_move(a, None, plain);
            window.update(|_, cx| {
                let terminal = terminal.read(cx);
                let target = terminal.links.preview().expect("hovered link");
                assert_eq!(target.url.as_str(), "https://example.com/a");
                assert_eq!(
                    terminal.links.underline(),
                    [LinkRun {
                        row: 0,
                        cols: 0..21
                    }]
                );
            });
            window.simulate_click(a, plain);
            wait(window, super::LINK_CLICK_DELAY - Duration::from_millis(1));
            assert!(window.opened_url().is_none(), "waits for a second click");
            wait(window, Duration::from_millis(2));
            assert_eq!(
                window.opened_url().as_deref(),
                Some("https://example.com/a")
            );

            // A double click selects the word and opens nothing.
            let b = at(window, 3, 1);
            window.simulate_click(b, plain);
            wait(window, Duration::from_millis(100));
            window.simulate_event(MouseDownEvent {
                position: b,
                modifiers: plain,
                button: MouseButton::Left,
                click_count: 2,
                first_mouse: false,
            });
            window.simulate_event(MouseUpEvent {
                position: b,
                modifiers: plain,
                button: MouseButton::Left,
                click_count: 2,
            });
            wait(window, super::LINK_CLICK_DELAY * 2);
            assert!(selected(window));
            assert_eq!(
                window.opened_url().as_deref(),
                Some("https://example.com/a")
            );

            // A drag that starts and ends on the link selects text.
            let start = at(window, 3, 2);
            window.simulate_mouse_down(start, MouseButton::Left, plain);
            let c = at(window, 15, 2);
            window.simulate_mouse_move(c, MouseButton::Left, plain);
            window.update(|_, cx| assert!(terminal.read(cx).links.preview().is_none()));
            window.simulate_mouse_up(c, MouseButton::Left, plain);
            wait(window, super::LINK_CLICK_DELAY * 2);
            assert!(selected(window));
            assert_eq!(
                window.opened_url().as_deref(),
                Some("https://example.com/a")
            );

            // Shift selects and never opens; it offers no link either.
            let shift = Modifiers {
                shift: true,
                ..Modifiers::default()
            };
            let d = at(window, 3, 3);
            window.simulate_mouse_move(d, None, shift);
            window.update(|_, cx| assert!(terminal.read(cx).links.preview().is_none()));
            window.simulate_click(d, shift);
            wait(window, super::LINK_CLICK_DELAY * 2);
            assert_eq!(
                window.opened_url().as_deref(),
                Some("https://example.com/a")
            );

            // The click that focuses the terminal opens a link like any other.
            window.update(|window, cx| window.blur(cx));
            let f = at(window, 3, 5);
            window.simulate_click(f, plain);
            wait(window, super::LINK_CLICK_DELAY * 2);
            assert_eq!(
                window.opened_url().as_deref(),
                Some("https://example.com/f")
            );
            window.update(|window, cx| assert!(terminal.read(cx).focus.is_focused(window)));

            // With mouse reporting on, the plain click is the program's.
            window.update(|_, cx| {
                terminal.update(cx, |terminal, cx| {
                    terminal.feed(b"\x1b[?1000h\x1b[?1006h", false, cx)
                })
            });
            let e = at(window, 3, 4);
            window.simulate_mouse_move(e, None, plain);
            window.update(|_, cx| assert!(terminal.read(cx).links.preview().is_none()));
            let sent = commands.borrow().len();
            window.simulate_click(e, plain);
            wait(window, super::LINK_CLICK_DELAY * 2);
            assert!(
                commands.borrow()[sent..].iter().any(|command| matches!(
                    command,
                    Command::Input { bytes, .. } if bytes.starts_with(b"\x1b[<0;")
                )),
                "the program receives the click"
            );
            assert_eq!(
                window.opened_url().as_deref(),
                Some("https://example.com/f")
            );
            // Ctrl/Cmd-click opens at once and sends the program nothing.
            let deliberate = Modifiers {
                control: true,
                platform: true,
                ..Modifiers::default()
            };
            window.simulate_mouse_move(e, None, deliberate);
            window.update(|_, cx| assert!(terminal.read(cx).links.preview().is_some()));
            let sent = commands.borrow().len();
            window.simulate_click(e, deliberate);
            assert_eq!(
                window.opened_url().as_deref(),
                Some("https://example.com/e")
            );
            assert_eq!(commands.borrow().len(), sent);
        });
    }

    #[test]
    fn a_burst_of_zoom_steps_shows_each_grid_and_reports_the_size_once() {
        with_view(|window, view, commands| {
            let terminal = window.update(|window, cx| {
                window.draw(cx).clear(cx);
                view.read(cx).terminal.clone()
            });
            let resizes = || {
                commands
                    .borrow()
                    .iter()
                    .filter_map(|command| match command {
                        Command::Resize(cols, rows) => Some((*cols, *rows)),
                        Command::Input { .. } | Command::TakeOver => None,
                    })
                    .collect::<Vec<_>>()
            };
            let before = resizes();
            let mut grid = window.update(|_, cx| terminal.read(cx).size);
            for scale in [1.25, 1.5, 2.] {
                window.update(|window, cx| {
                    terminal.update(cx, |terminal, cx| terminal.step_zoom(scale, cx));
                    window.draw(cx).clear(cx);
                    let terminal = terminal.read(cx);
                    assert!(terminal.geometry_ready);
                    assert!(
                        terminal.size.cols < grid.cols,
                        "each step is laid out in the next frame"
                    );
                    grid = terminal.size;
                });
            }
            assert_eq!(resizes(), before, "the size waits for the last step");
            window
                .executor()
                .advance_clock(super::SIZE_REPORT_HOLD + std::time::Duration::from_millis(1));
            window.run_until_parked();
            let mut expected = before;
            expected.push((grid.cols, grid.rows));
            assert_eq!(resizes(), expected, "one report, of the final grid");
            // A step outside a burst is reported the same way, once.
            window.update(|window, cx| {
                terminal.update(cx, |terminal, cx| terminal.step_zoom(1., cx));
                window.draw(cx).clear(cx);
            });
            window
                .executor()
                .advance_clock(super::SIZE_REPORT_HOLD + std::time::Duration::from_millis(1));
            window.run_until_parked();
            assert_eq!(resizes().len(), expected.len() + 1);
        });
    }

    /// settings, Native Terminal Font Application, Live change: another
    /// family and size are measured in the next frame and the PTY learns
    /// the grid that fits, without a new session.
    #[test]
    fn a_font_change_is_measured_and_reports_the_grid_that_fits() {
        with_view(|window, view, commands| {
            let terminal = window.update(|window, cx| {
                window.draw(cx).clear(cx);
                view.read(cx).terminal.clone()
            });
            let resizes = || {
                commands
                    .borrow()
                    .iter()
                    .filter_map(|command| match command {
                        Command::Resize(cols, rows) => Some((*cols, *rows)),
                        Command::Input { .. } | Command::TakeOver => None,
                    })
                    .collect::<Vec<_>>()
            };
            let (grid, generation) = window.update(|_, cx| {
                let terminal = terminal.read(cx);
                (terminal.size, terminal.generation)
            });
            let before = resizes();
            let font = super::TerminalFont {
                family: Some("Other Mono".into()),
                size: 28.,
            };
            window.update(|window, cx| {
                terminal.update(cx, |terminal, cx| terminal.set_font(font.clone(), 1., cx));
                window.draw(cx).clear(cx);
                let terminal = terminal.read(cx);
                assert!(terminal.geometry_ready);
                let (face, size) = terminal.ui_test_font();
                assert_eq!((face.family.as_ref(), size), ("Other Mono", px(28.)));
                assert!(terminal.fallback_face.is_some());
                assert!(terminal.size.cols < grid.cols && terminal.size.rows < grid.rows);
                assert_eq!(terminal.generation, generation, "the same session");
                assert!(terminal.engine_ready());
            });
            let fitted = window.update(|_, cx| terminal.read(cx).size);
            let mut expected = before;
            expected.push((fitted.cols, fitted.rows));
            assert_eq!(resizes(), expected, "the PTY learns the new grid at once");
            // The same font again changes nothing; zoom scales the size.
            window.update(|window, cx| {
                terminal.update(cx, |terminal, cx| terminal.set_font(font.clone(), 1., cx));
                window.draw(cx).clear(cx);
            });
            assert_eq!(resizes(), expected);
            window.update(|window, cx| {
                terminal.update(cx, |terminal, cx| terminal.set_zoom(0.5, cx));
                window.draw(cx).clear(cx);
                assert_eq!(terminal.read(cx).ui_test_font().1, px(14.));
                terminal.update(cx, |terminal, cx| {
                    terminal.set_font(super::TerminalFont::default(), 1., cx)
                });
                window.draw(cx).clear(cx);
                let terminal = terminal.read(cx);
                assert_eq!(terminal.size, grid, "back to the bundled face and size");
                assert!(terminal.fallback_face.is_none());
            });
        });
    }

    #[test]
    fn outgoing_painter_rejects_obsolete_geometry_and_rebound_entities() {
        with_view(|window, view, commands| {
            let terminal = window.update(|_, cx| view.read(cx).terminal.clone());
            for change in 0..4 {
                let presentation = retain(window, &view);
                window.update(|window, cx| {
                    terminal.update(cx, |terminal, cx| match change {
                        0 => terminal.set_zoom(1.25, cx),
                        1 => terminal.invalidate_size_report(cx),
                        2 => terminal.reset(terminal.generation, cx),
                        3 => {
                            let commands = commands.clone();
                            terminal.replace_commands(move |command| {
                                commands.borrow_mut().push(command);
                                Ok(())
                            });
                        }
                        _ => unreachable!(),
                    });
                    assert!(!presentation.is_valid(cx));
                    let sequence = terminal.read(cx).paint_sequence;
                    let count = commands.borrow().len();
                    window.draw(cx).clear(cx);
                    assert_eq!(terminal.read(cx).paint_sequence, sequence);
                    assert_eq!(commands.borrow().len(), count);
                    view.update(cx, |fixture, cx| {
                        fixture.presentation = None;
                        cx.notify();
                    });
                    window.draw(cx).clear(cx);
                    assert!(
                        !presentation.is_valid(cx),
                        "remeasuring cannot revive an old capture"
                    );
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        alternate_wheel_input, each_unselected_segment, engine_mouse_button, glyph_present,
        link_gesture, link_modifier, mouse_modifiers, needs_shape, terminal_faces, wheel_button,
        wheel_lines, wheel_route, CachedRow, LinkGesture, PointerGestures, PointerRoute,
        TerminalFont, TerminalMetrics, WheelRoute,
    };
    use crate::terminal_engine::{
        Engine, MouseButton as EngineMouseButton, MouseModifiers, MousePolicy, MouseTracking,
    };
    use gpui_kit::{point, px, size, Bounds, Modifiers, MouseButton, NavigationDirection};

    #[test]
    fn scaled_text_grid_and_hit_cells_share_the_same_metrics() {
        for (scale, font, row) in [(0.5, 7., 9.), (1.25, 17.5, 22.5), (3., 42., 54.)] {
            let mut metrics = TerminalMetrics::new(super::BASE_FONT_SIZE, scale, 1.);
            metrics.cell_width = px(9. * scale);
            assert_eq!(f32::from(metrics.font_size), font);
            assert_eq!(f32::from(metrics.line_height), row);
            let grid = metrics.grid_size(px(90. * scale), px(84. * scale));
            assert_eq!((grid.cols, grid.rows), (10, 4));
            let cell = metrics
                .hit_cell(3.5 * 9. * scale, 2.5 * row, grid)
                .expect("point in scaled grid");
            assert_eq!((cell.col, cell.row), (3, 2));
            assert!(metrics
                .hit_cell(10. * 9. * scale, 2.5 * row, grid)
                .is_none());
        }
    }

    #[test]
    fn leftover_space_is_split_evenly_without_changing_the_grid() {
        let mut metrics = TerminalMetrics::new(super::BASE_FONT_SIZE, 1., 1.);
        metrics.cell_width = px(10.);
        metrics.line_height = px(20.);
        let bounds = Bounds::new(point(px(100.), px(50.)), size(px(105.), px(47.)));
        let balanced = metrics.balanced(bounds);
        // 5 px beside 10 columns and 7 px below 2 rows: the leading halves move in.
        assert_eq!(balanced.origin, point(px(102.), px(53.)));
        assert_eq!(balanced.size, size(px(103.), px(44.)));
        assert_eq!(
            metrics.grid_size(balanced.size.width, balanced.size.height),
            metrics.grid_size(bounds.size.width, bounds.size.height)
        );
        // An exact fit keeps its bounds; the two-column minimum never pads.
        let exact = Bounds::new(point(px(0.), px(0.)), size(px(100.), px(40.)));
        assert_eq!(metrics.balanced(exact), exact);
        let narrow = Bounds::new(point(px(0.), px(0.)), size(px(5.), px(40.)));
        assert_eq!(metrics.balanced(narrow).origin.x, px(0.));
    }

    #[test]
    fn pixel_cell_change_refreshes_vt_even_when_grid_dimensions_match() {
        let new = |scale| TerminalMetrics::new(super::BASE_FONT_SIZE, scale, 1.);
        let baseline = new(1.);
        let enlarged = new(1.25);
        let small_bounds = (px(20.), px(20.));
        assert_eq!(
            baseline.grid_size(small_bounds.0, small_bounds.1),
            enlarged.grid_size(small_bounds.0, small_bounds.1)
        );
        assert_ne!(baseline.pixel_cell(1.), enlarged.pixel_cell(1.));
        assert_ne!(baseline.pixel_cell(1.), baseline.pixel_cell(1.5));
        assert_eq!(new(f32::NAN).scale, 1.);
        // display-zoom, Levels from the server: the levels bound the zoom,
        // not the metrics, so a level beyond 300 % is shown.
        assert_eq!(new(4.).scale, 4.);
        assert_eq!(new(4.).font_size, px(super::BASE_FONT_SIZE * 4.));
        for invalid in [0., -1., f32::INFINITY] {
            assert_eq!(new(invalid).scale, 1.);
        }
    }

    /// settings, Native Terminal Font Application: the configured size is
    /// the size zoom scales, and the provisional cell follows it until the
    /// face is measured.
    #[test]
    fn metrics_scale_the_configured_size() {
        let sized = TerminalMetrics::new(18., 1., 1.);
        assert_eq!(
            (sized.scale, sized.font_size, sized.line_height),
            (1., px(18.), px(18. * 18. / 14.))
        );
        let zoomed = TerminalMetrics::new(20., 1.5, 1.);
        assert_eq!((zoomed.scale, zoomed.font_size), (1.5, px(30.)));
        assert_eq!(zoomed.cell_width, px(9. * 20. / 14. * 1.5));
        // A size no setting holds is the base size.
        for invalid in [0., -3., f32::NAN] {
            assert_eq!(
                TerminalMetrics::new(invalid, 1., 1.),
                TerminalMetrics::new(super::BASE_FONT_SIZE, 1., 1.)
            );
        }
    }

    /// settings, Native Terminal Font Application, Glyph the chosen family
    /// lacks: a missing glyph is an error on Linux and macOS and the
    /// stand-in for missing glyphs on Windows.
    #[test]
    fn a_glyph_counts_as_present_unless_it_is_missing_or_the_stand_in() {
        let bounds = |width: f32| Some(Bounds::new(point(px(0.), px(0.)), size(px(width), px(9.))));
        assert!(!glyph_present(None, || bounds(5.)));
        assert!(!glyph_present(bounds(5.), || bounds(5.)), "the stand-in");
        assert!(glyph_present(bounds(7.), || bounds(5.)));
        assert!(glyph_present(bounds(7.), || None));
    }

    #[test]
    fn a_family_other_than_the_bundled_one_falls_back_to_it() {
        let bundled = gpui_kit::SharedString::from("Bundled Mono");
        let (face, fallback) = terminal_faces(&TerminalFont::default(), bundled.clone());
        assert_eq!(
            (face.family.as_ref(), face.fallbacks),
            ("Bundled Mono", None)
        );
        assert!(fallback.is_none());
        let same = TerminalFont {
            family: Some(bundled.clone()),
            size: 18.,
        };
        assert!(terminal_faces(&same, bundled.clone()).1.is_none());
        let other = TerminalFont {
            family: Some("Fira Code".into()),
            size: 18.,
        };
        let (face, fallback) = terminal_faces(&other, bundled);
        assert_eq!(face.family.as_ref(), "Fira Code");
        assert_eq!(
            face.fallbacks
                .as_ref()
                .map(|fallbacks| fallbacks.fallback_list()),
            Some(&["Bundled Mono".to_owned()][..])
        );
        assert_eq!(fallback.unwrap().face.family.as_ref(), "Bundled Mono");
    }

    #[test]
    fn link_modifier_matches_host_shortcut_without_claiming_shift_selection() {
        let ctrl = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        let command = Modifiers {
            platform: true,
            ..Modifiers::default()
        };
        assert!(link_modifier(ctrl, false));
        assert!(!link_modifier(command, false));
        assert!(link_modifier(command, true));
        assert!(!link_modifier(ctrl, true));
        assert!(!link_modifier(
            Modifiers {
                shift: true,
                ..ctrl
            },
            false
        ));
    }

    #[test]
    fn plain_clicks_open_links_only_while_the_program_leaves_the_mouse_alone() {
        let plain = Modifiers::default();
        let ctrl = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        assert_eq!(link_gesture(plain, false, false), Some(LinkGesture::Plain));
        assert_eq!(link_gesture(plain, false, true), None);
        // The deliberate modifier opens also over a program's mouse reporting.
        for reports in [false, true] {
            assert_eq!(
                link_gesture(ctrl, false, reports),
                Some(LinkGesture::Modifier)
            );
        }
        // Shift selection and other modified clicks never open.
        for modifiers in [
            shift,
            alt,
            Modifiers {
                shift: true,
                ..ctrl
            },
        ] {
            for reports in [false, true] {
                assert_eq!(link_gesture(modifiers, false, reports), None);
            }
        }
        // Ctrl on macOS is not the link modifier and is no plain click either.
        assert_eq!(link_gesture(ctrl, true, false), None);
    }

    #[test]
    fn search_highlights_skip_clipboard_selection_without_changing_glyph_runs() {
        let mut visible = Vec::new();
        each_unselected_segment(2, 12, &[4..6, 8..10], |segment| visible.push(segment));
        assert_eq!(visible, vec![2..4, 6..8, 10..12]);
        visible.clear();
        each_unselected_segment(3, 7, &[0..5, 6..9], |segment| visible.push(segment));
        assert_eq!(visible, vec![5..6]);
    }

    #[test]
    fn pointer_gesture_keeps_its_press_route_and_suppresses_rejected_presses() {
        let mut gestures = PointerGestures::default();
        assert_eq!(
            gestures.begin(MouseButton::Left, true, true),
            PointerRoute::Selection
        );
        assert!(!gestures.any_application_pressed());
        assert_eq!(
            gestures.route(MouseButton::Left),
            Some(PointerRoute::Selection)
        );
        // Releasing Shift does not change the captured selection route.
        assert_eq!(
            gestures.take(MouseButton::Left),
            Some(PointerRoute::Selection)
        );
        assert_eq!(gestures.take(MouseButton::Left), None);

        // Link admission consumes the whole left gesture locally, including a
        // release after the modifier changes; application motion stays silent.
        gestures.capture_link();
        assert_eq!(gestures.route(MouseButton::Left), Some(PointerRoute::Link));
        assert!(gestures.any_local_pressed());
        assert!(!gestures.any_application_pressed());
        assert_eq!(gestures.take(MouseButton::Left), Some(PointerRoute::Link));
        assert_eq!(gestures.take(MouseButton::Left), None);
        assert!(gestures.unadmitted_button_pressed(Some(MouseButton::Left)));
        assert!(!gestures.unadmitted_button_pressed(None));

        assert_eq!(
            gestures.begin(MouseButton::Right, false, true),
            PointerRoute::Application
        );
        assert!(gestures.any_application_pressed());
        // An empty encoding or rejected command keeps a local-only latch so
        // any-motion tracking cannot leak hover reports during the held press.
        gestures.reject_application(MouseButton::Right);
        assert!(!gestures.any_application_pressed());
        assert!(gestures.any_local_pressed());
        assert_eq!(gestures.take(MouseButton::Right), Some(PointerRoute::Local));
        assert_eq!(gestures.take(MouseButton::Right), None);

        assert_eq!(
            gestures.begin(MouseButton::Middle, true, true),
            PointerRoute::Local
        );
        assert!(gestures.any_local_pressed());
        assert!(!gestures.any_application_pressed());

        // A captured application route remains distinct from local gestures,
        // then clearing the terminal drains each button only once.
        assert_eq!(
            gestures.begin(
                MouseButton::Navigate(NavigationDirection::Back),
                false,
                true
            ),
            PointerRoute::Application
        );
        assert_eq!(
            gestures.route(MouseButton::Navigate(NavigationDirection::Back)),
            Some(PointerRoute::Application)
        );
        assert_eq!(
            gestures.take(MouseButton::Middle),
            Some(PointerRoute::Local)
        );
        assert_eq!(
            gestures.take(MouseButton::Navigate(NavigationDirection::Back)),
            Some(PointerRoute::Application)
        );
        assert!(!gestures.any_application_pressed());
    }

    #[test]
    fn mouse_buttons_and_modifiers_keep_native_protocol_meaning() {
        assert_eq!(
            engine_mouse_button(MouseButton::Middle),
            EngineMouseButton::Middle
        );
        assert_eq!(
            engine_mouse_button(MouseButton::Right),
            EngineMouseButton::Right
        );
        assert_eq!(
            engine_mouse_button(MouseButton::Navigate(NavigationDirection::Back)),
            EngineMouseButton::Back
        );
        assert_eq!(
            engine_mouse_button(MouseButton::Navigate(NavigationDirection::Forward)),
            EngineMouseButton::Forward
        );
        assert_eq!(wheel_button(1, false), EngineMouseButton::WheelUp);
        assert_eq!(wheel_button(-1, false), EngineMouseButton::WheelDown);
        assert_eq!(wheel_button(1, true), EngineMouseButton::WheelLeft);
        assert_eq!(wheel_button(-1, true), EngineMouseButton::WheelRight);
        let mut horizontal_remainder = 0.;
        let mut vertical_remainder = 0.;
        assert_eq!(wheel_lines(&mut horizontal_remainder, 0.6, true), 0);
        assert_eq!(wheel_lines(&mut vertical_remainder, -1.2, true), -1);
        assert_eq!(wheel_lines(&mut horizontal_remainder, 0.6, true), 1);
        assert_eq!(wheel_lines(&mut vertical_remainder, 0., true), 0);
        let modifiers = Modifiers {
            shift: true,
            control: true,
            alt: true,
            platform: true,
            ..Modifiers::default()
        };
        assert_eq!(
            mouse_modifiers(modifiers),
            MouseModifiers {
                shift: true,
                control: true,
                alt: true,
                super_key: true,
            }
        );
        assert_eq!(
            mouse_modifiers(Modifiers::default()),
            MouseModifiers::default()
        );
    }

    #[test]
    fn wheel_policy_leaves_x10_and_shift_on_local_paths() {
        for tracking in [MouseTracking::None, MouseTracking::X10] {
            let policy = MousePolicy { tracking };
            assert_eq!(wheel_route(policy, false, false), WheelRoute::Scrollback);
            assert_eq!(wheel_route(policy, true, false), WheelRoute::AlternateKeys);
        }
        for tracking in [
            MouseTracking::Normal,
            MouseTracking::Button,
            MouseTracking::Any,
        ] {
            let policy = MousePolicy { tracking };
            assert_eq!(wheel_route(policy, true, false), WheelRoute::Application);
            assert_eq!(wheel_route(policy, false, false), WheelRoute::Application);
            assert_eq!(wheel_route(policy, true, true), WheelRoute::Scrollback);
        }
    }

    #[test]
    fn alternate_wheel_accumulates_fraction_without_replaying_large_gestures() {
        let mut remainder = 0.;
        assert_eq!(wheel_lines(&mut remainder, 0.4, true), 0);
        assert_eq!(wheel_lines(&mut remainder, 0.7, true), 1);
        assert!((remainder - 0.1).abs() < 0.0001);
        assert_eq!(wheel_lines(&mut remainder, -0.7, true), 0);
        assert_eq!(wheel_lines(&mut remainder, -0.6, true), -1);
        assert_eq!(wheel_lines(&mut remainder, 100., true), 5);
        assert_eq!(
            wheel_lines(&mut remainder, 0., true),
            0,
            "excess lines are dropped"
        );
        remainder = 0.; // The view resets it when the active screen changes.
        assert_eq!(
            wheel_lines(&mut remainder, -9., false),
            -9,
            "normal scrollback retains its line count"
        );
        assert_eq!(wheel_lines(&mut remainder, f32::INFINITY, true), 0);
        assert_eq!(remainder, 0.);
    }

    #[test]
    fn alternate_wheel_uses_ghostty_key_mode_for_bounded_pty_input() {
        let mut engine = Engine::new(40, 8).expect("Ghostty engine");
        engine
            .feed(b"\x1b[?1049h", false)
            .expect("alternate screen");
        assert_eq!(
            alternate_wheel_input(&mut engine, 3).unwrap(),
            b"\x1b[A\x1b[A\x1b[A"
        );
        engine
            .feed(b"\x1b[?1h", false)
            .expect("application cursor keys");
        assert_eq!(
            alternate_wheel_input(&mut engine, -2).unwrap(),
            b"\x1bOB\x1bOB"
        );
    }

    #[test]
    fn row_cache_reuses_clean_snapshot_and_rebuilds_mutated_row() {
        let mut engine = Engine::new(8, 2).expect("native terminal");
        let mut first = engine.frame().expect("first frame");
        let first_full_dirty = first.full_dirty;
        let id = {
            let row = first.next_row().expect("first row").expect("visible row");
            assert!(needs_shape(None, row.dirty, first_full_dirty));
            row.id
        };
        while first.next_row().expect("remaining row").is_some() {}
        first.finish().expect("first frame clean");

        let mut second = engine.frame().expect("second frame");
        let second_full_dirty = second.full_dirty;
        let cached = CachedRow {
            last_frame: 1,
            backgrounds: Vec::new(),
            underlines: Vec::new(),
            runs: Vec::new(),
            selected: Vec::new(),
        };
        {
            let row = second.next_row().expect("first row").expect("visible row");
            assert_eq!(row.id, id);
            assert!(!needs_shape(Some(&cached), row.dirty, second_full_dirty));
        }
        while second.next_row().expect("remaining row").is_some() {}
        second.finish().expect("second frame clean");

        engine.feed(b"X", false).expect("write");
        let mut third = engine.frame().expect("changed frame");
        let row = third.next_row().expect("first row").expect("visible row");
        assert!(needs_shape(Some(&cached), row.dirty, third.full_dirty));
    }
}
