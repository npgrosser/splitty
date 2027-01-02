//! The command palette: one centered panel over the window, opened by a
//! shortcut. It filters the window's commands; choosing one runs it as its
//! own control or shortcut would. Every command's keys are listed and
//! changed on the Keyboard page of the settings. The same panel lists what a
//! pane can be compared with.
use super::viewer::{Start, Starts};
use super::*;
use splitty_client_core::{external_links::WebUrl, pages};

/// What a palette row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PaletteCommand {
    Run(KeyCommand),
    /// The address that was typed in place of a command.
    OpenPage(WebUrl),
    /// Compare a pane with this.
    Start(PaneKey, Start),
}

pub(super) struct PaletteEntry {
    pub(super) label: String,
    /// A line below the label.
    pub(super) detail: Option<String>,
    pub(super) shortcut: Option<String>,
    pub(super) command: PaletteCommand,
}

/// Whether the palette lists `command`: every command but its own, so one
/// without a key can still be run.
fn listed(command: KeyCommand) -> bool {
    command != KeyCommand::CommandPalette
}

/// Opens another window of the application, moves something to one or changes
/// the size of this one.
pub(super) fn needs_windows(command: KeyCommand) -> bool {
    matches!(
        command,
        KeyCommand::NewWindow
            | KeyCommand::MaximizeWindow
            | KeyCommand::MinimizeWindow
            | KeyCommand::RestoreWindow
            | KeyCommand::MoveScreenToNewWindow
            | KeyCommand::MoveScreenToNextWindow
            | KeyCommand::MoveScreenGroupToNewWindow
            | KeyCommand::MoveScreenGroupToNextWindow
    )
}

/// Every command of the window in the registry's order, with its key in
/// `keymap`.
pub(super) fn palette_entries(keymap: &keymap::Keymap) -> Vec<PaletteEntry> {
    KeyCommand::all()
        .into_iter()
        .filter(|command| listed(*command))
        .map(|command| PaletteEntry {
            label: command.title(),
            detail: None,
            shortcut: keymap.label(command),
            command: PaletteCommand::Run(command),
        })
        .collect()
}

/// The entries whose label and detail contain every word of the query.
pub(super) fn filter_entries(entries: Vec<PaletteEntry>, query: &str) -> Vec<PaletteEntry> {
    let query = query.to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    entries
        .into_iter()
        .filter(|entry| {
            let detail = entry.detail.as_deref().unwrap_or_default();
            let text = format!("{}\n{detail}", entry.label).to_lowercase();
            words.iter().all(|word| text.contains(word))
        })
        .collect()
}

/// The address that `query` is, if it is one: whole, of a port of the pane's
/// machine, or a name with a dot as in `example.com/docs`.
fn typed_address(query: &str) -> Option<WebUrl> {
    let query = query.trim();
    if query.contains(char::is_whitespace) {
        return None;
    }
    if query.contains("://") {
        return WebUrl::parse(query);
    }
    let server = query.split(['/', '?', '#']).next()?;
    let is_named = server.contains(['.', ':']) && !server.starts_with('.');
    let is_whole = !server.ends_with([':', '.']);
    (is_named && is_whole).then(|| pages::entered(query, &WebUrl::parse("http://localhost")?))?
}

pub(super) struct Palette {
    list: PaletteList,
    input: Entity<InputState>,
    selected: usize,
    scroll: ScrollHandle,
    _changes: Subscription,
}

pub(super) enum PaletteList {
    Commands,
    Starts(Starts),
}

impl PaletteList {
    fn asks_for(&self) -> &'static str {
        match self {
            Self::Commands => "Type a command or a web address…",
            Self::Starts(_) => "Type the name of a branch or a folder…",
        }
    }

    /// What it says without a match.
    fn says(&self) -> &'static str {
        match self {
            Self::Commands => "No matching command",
            Self::Starts(starts) => starts.says(),
        }
    }
}

const PANEL_WIDTH: f32 = 440.;
pub(super) const PANEL_TOP: f32 = 0.16;
const LIST_HEIGHT: f32 = 320.;

impl Workspace {
    fn palette_admitted(&self, cx: &App) -> bool {
        self.rename.is_none()
            && self.pending_close.is_none()
            && self.pending_template_apply.is_none()
            && !cx.has_active_drag()
    }

    pub(super) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.palette_list(), Some(PaletteList::Commands)) {
            self.close_palette(window, cx);
            return;
        }
        self.open_palette(PaletteList::Commands, window, cx);
    }

    pub(super) fn palette_list(&mut self) -> Option<&mut PaletteList> {
        self.palette.as_mut().map(|palette| &mut palette.list)
    }

    pub(super) fn open_palette(
        &mut self,
        list: PaletteList,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.palette_admitted(cx) {
            return;
        }
        self.drop_drawer_popover(cx);
        self.profile_picker = None;
        self.tab_context_menu = None;
        self.terminal_menu = None;
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(list.asks_for()));
        let changes = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(palette) = &mut this.palette {
                    palette.selected = 0;
                    cx.notify();
                }
            }
        });
        input.read(cx).focus_handle(cx).focus(window, cx);
        self.palette = Some(Palette {
            list,
            input,
            selected: 0,
            scroll: ScrollHandle::new(),
            _changes: changes,
        });
        cx.notify();
    }

    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            self.focus_current(window, cx);
            cx.notify();
        }
    }

    pub(super) fn palette_matches(&self, cx: &App) -> Vec<PaletteEntry> {
        let Some(palette) = &self.palette else {
            return Vec::new();
        };
        let query = palette.input.read(cx).value();
        if let PaletteList::Starts(starts) = &palette.list {
            return filter_entries(starts.entries(), &query);
        }
        let page = typed_address(&query).filter(pages::opens_in_pane);
        let page = page.filter(|_| self.palette_opener().is_some());
        let page = page.map(|address| PaletteEntry {
            label: format!("Open {} in a Pane", super::hosts::display(address.as_str())),
            detail: None,
            shortcut: None,
            command: PaletteCommand::OpenPage(address),
        });
        let mut commands = palette_entries(&crate::keys::keymap(cx));
        commands.retain(|entry| match entry.command {
            PaletteCommand::Run(command) => {
                !crate::keys::is_off(command, cx) && screenshot::lacks(command).is_none()
            }
            _ => true,
        });
        if crate::device::remote_only(cx) {
            commands.retain(|entry| match entry.command {
                PaletteCommand::Run(command) => !needs_windows(command),
                _ => true,
            });
        }
        let commands = filter_entries(commands, &query);
        page.into_iter().chain(commands).collect()
    }

    /// The terminal that a page is opened from by its address.
    fn palette_opener(&self) -> Option<TerminalToken> {
        self.page_opener(self.selected_model()?.source_token().source_id())
    }

    /// The panel owns the keys that move in it; text goes to its field.
    pub(super) fn palette_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.palette_matches(cx).len();
        let name = key.key.to_ascii_lowercase();
        if name == "escape" {
            cx.stop_propagation();
            self.close_palette(window, cx);
            return;
        }
        let Some(Palette {
            selected, scroll, ..
        }) = &mut self.palette
        else {
            return;
        };
        match name.as_str() {
            "up" | "down" if count > 0 => {
                let current = (*selected).min(count - 1);
                *selected = if name == "down" {
                    (current + 1) % count
                } else {
                    (current + count - 1) % count
                };
                scroll.scroll_to_item(*selected);
                cx.stop_propagation();
                cx.notify();
            }
            "up" | "down" => cx.stop_propagation(),
            "enter" | "return" => {
                let index = *selected;
                cx.stop_propagation();
                self.run_palette_row(index, window, cx);
            }
            _ => {}
        }
    }

    fn run_palette_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let matches = self.palette_matches(cx);
        let Some(entry) = matches.get(index.min(matches.len().saturating_sub(1))) else {
            return;
        };
        let command = entry.command.clone();
        self.close_palette(window, cx);
        match command {
            PaletteCommand::Run(command) => self.run_command(command, window, cx),
            PaletteCommand::OpenPage(address) => {
                if let Some(pane) = self.palette_opener() {
                    self.open_page_in_use(&pane, address, cx);
                }
            }
            PaletteCommand::Start(pane, start) => self.start_at(&pane, start, cx),
        }
    }

    pub(super) fn render_palette(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let palette = self.palette.as_ref()?;
        let colors = &self.appearance;
        let panel = menu_style::panel(colors)
            .id("palette-panel")
            .when(cfg!(all(test, feature = "ui-test-support")), |panel| {
                panel.debug_selector(|| "palette-panel".into())
            })
            .w(chrome_rems(PANEL_WIDTH))
            .max_w(relative(0.9))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let Palette {
            list: of,
            input,
            selected,
            scroll,
            ..
        } = palette;
        let matches = self.palette_matches(cx);
        let active = (*selected).min(matches.len().saturating_sub(1));
        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .max_h(chrome_rems(LIST_HEIGHT))
            .overflow_y_scroll()
            .track_scroll(scroll);
        if matches.is_empty() {
            list = list.child(menu_style::disabled_item(colors).child(of.says()));
        }
        for (index, entry) in matches.into_iter().enumerate() {
            list = list.child(
                menu_style::item(colors, index == active, false)
                    .id(("palette-row", index))
                    .child(menu_style::label(
                        colors,
                        entry.label,
                        entry.detail.map(Into::into),
                        index == active,
                    ))
                    .when_some(entry.shortcut, |row, text| {
                        row.child(menu_style::meta().child(menu_style::shortcut(
                            colors,
                            text,
                            index == active,
                        )))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_palette_row(index, window, cx)
                    })),
            );
        }
        let modern = colors.is_translucent() || colors.card_border.is_some();
        let search = if modern {
            div()
                .mx(chrome_rems(2.))
                .mb(chrome_rems(5.))
                .h(chrome_rems(34.))
                .px(chrome_rems(8.))
                .flex()
                .items_center()
                .gap(chrome_rems(8.))
                .border_b_1()
                .border_color(colors.subtle_border_rgba())
                .line_height(relative(1.3))
                .child(
                    Icon::new(IconName::Search)
                        .size(chrome_rems(13.))
                        .text_color(rgb(colors.muted)),
                )
                .child(div().flex_1().min_w_0().child(Input::new(input)))
        } else {
            div()
                .mx(chrome_rems(4.))
                .mt(chrome_rems(2.))
                .mb(chrome_rems(4.))
                .h(chrome_rems(28.))
                .px(chrome_rems(8.))
                .flex()
                .items_center()
                .edged(colors, Relief::Sunken)
                .rounded(chrome_rems(colors.corner(5.)))
                .bg(colors.field_bg().unwrap_or_else(|| colors.surface_bg()))
                .line_height(relative(1.3))
                .child(div().flex_1().min_w_0().child(Input::new(input)))
        };
        let panel = panel.child(search).child(list);
        let backdrop = if colors.is_translucent() {
            rgba(0x0000005c)
        } else {
            rgba(0x00000040)
        };
        Some(
            div()
                .id("palette-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .flex_col()
                .items_center()
                .pt(relative(PANEL_TOP))
                .bg(backdrop)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_palette(window, cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        filter_entries, palette_entries, typed_address, KeyCommand, PaletteCommand, WebUrl,
    };
    use splitty_client_core::keymap::{Keymap, Overrides, Platform};

    #[test]
    fn an_address_is_told_from_the_words_of_a_command() {
        for (typed, address) in [
            ("https://github.com/a/b", "https://github.com/a/b"),
            (" example.com/docs ", "https://example.com/docs"),
            ("localhost:5173", "http://localhost:5173/"),
            ("127.0.0.1:80/a", "http://127.0.0.1/a"),
        ] {
            let found = typed_address(typed);
            assert_eq!(found.as_ref().map(WebUrl::as_str), Some(address), "{typed}");
        }
        for words in [
            "",
            "split",
            "split down",
            "3000",
            "/a",
            ".",
            "a.b c",
            "file:///etc/passwd",
            "https:",
        ] {
            assert_eq!(typed_address(words), None, "{words}");
        }
    }

    #[test]
    fn palette_filters_by_every_word_and_names_platform_keys() {
        let linux = Keymap::defaults(Platform::Linux);
        let all = palette_entries(&linux);
        assert!(all.len() > 10);
        let split: Vec<_> = filter_entries(palette_entries(&linux), "spl do")
            .into_iter()
            .map(|entry| (entry.label, entry.shortcut))
            .collect();
        assert_eq!(split, [("Split Down".into(), Some("Alt+Shift+D".into()))]);
        assert!(filter_entries(palette_entries(&linux), "nothing here").is_empty());
        // The Hosts manager is listed with its key.
        for platform in [Platform::Linux, Platform::Mac] {
            let keymap = Keymap::defaults(platform);
            let hosts = keymap.label(KeyCommand::Hosts).unwrap();
            assert!(palette_entries(&keymap).iter().any(|entry| {
                entry.label == "Hosts and Ports" && entry.shortcut.as_ref() == Some(&hosts)
            }));
        }
        // A command without a key is listed without one.
        let connect = all
            .iter()
            .find(|entry| entry.command == PaletteCommand::Run(KeyCommand::ConnectHost))
            .unwrap();
        assert_eq!(connect.shortcut, None);
        let mut overrides = Overrides::default();
        overrides.set(KeyCommand::SplitDown, Vec::new()).unwrap();
        let unbound = Keymap::new(Platform::Linux, &overrides);
        assert!(palette_entries(&unbound)
            .iter()
            .any(|entry| entry.label == "Split Down" && entry.shortcut.is_none()));
    }
}
