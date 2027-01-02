//! The command palette: one centered panel over the window, opened by a
//! shortcut. It filters the window's commands; choosing one runs it as its
//! own control or shortcut would. Every command's keys are listed and
//! changed on the Keyboard page of the settings.
//!
//! The same panel lists the tabs and files that were used last (`recent`), and
//! what a pane can be compared with (`viewer::checkout`).
use super::recent::Recents;
use super::viewer::{Start, Starts};
use super::*;
use splitty_client_core::{external_links::WebUrl, pages};

/// What a palette row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PaletteCommand {
    Run(KeyCommand),
    /// The address that was typed in place of a command.
    OpenPage(WebUrl),
    /// Compare a pane with this, which its service has named over this
    /// connection.
    Start(PaneKey, SourceToken, Start),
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
    let mut entries = entries;
    entries.retain(|entry| {
        let detail = entry.detail.as_deref().unwrap_or_default();
        has_words(&format!("{}\n{detail}", entry.label), query)
    });
    entries
}

/// Whether `text` contains every word of the query, each of them anywhere.
pub(super) fn has_words(text: &str, query: &str) -> bool {
    let (text, query) = (text.to_lowercase(), query.to_lowercase());
    query.split_whitespace().all(|word| text.contains(word))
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

pub(super) enum PaletteList {
    Commands,
    Recent(Recents),
    Starts(Starts),
}

impl PaletteList {
    fn asks_for(&self) -> &'static str {
        match self {
            Self::Commands => "Type a command or a web address…",
            Self::Recent(recents) => recents.asks_for(),
            Self::Starts(starts) => starts.asks_for(),
        }
    }

    /// What it says where there is nothing to choose.
    fn says(&self, has_query: bool) -> &'static str {
        match self {
            Self::Commands => "No matching command",
            Self::Recent(recents) => recents.says(has_query),
            Self::Starts(starts) => starts.says(),
        }
    }
}

pub(super) struct Palette {
    pub(super) list: PaletteList,
    pub(super) input: Entity<InputState>,
    pub(super) selected: usize,
    scroll: ScrollHandle,
    _changes: Subscription,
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
        let list = self.palette.as_ref().map(|palette| &palette.list);
        if matches!(list, Some(PaletteList::Commands)) {
            self.close_palette(window, cx);
            return;
        }
        self.open_palette(PaletteList::Commands, window, cx);
    }

    pub(super) fn palette_list(&mut self) -> Option<&mut PaletteList> {
        self.palette.as_mut().map(|palette| &mut palette.list)
    }

    /// Opens the panel, with the keyboard in its field.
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
                this.restart_palette(cx);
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
        self.restart_palette(cx);
    }

    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            self.focus_current(window, cx);
            cx.notify();
        }
    }

    /// Other rows are listed: begins with the first one there is to go to.
    pub(super) fn restart_palette(&mut self, cx: &mut Context<Self>) {
        let first = match self.palette.as_ref().map(|palette| &palette.list) {
            Some(PaletteList::Recent(_)) => self.recent_start(cx),
            _ => 0,
        };
        self.choose_in_palette(first, cx);
    }

    fn choose_in_palette(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(palette) = &mut self.palette {
            palette.selected = index;
            palette.scroll.scroll_to_item(index);
            self.mark_recent(index, cx);
            cx.notify();
        }
    }

    /// Goes one row down or up, and on at the other end.
    pub(super) fn step_palette(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(palette) = &self.palette else {
            return;
        };
        let (count, selected) = match &palette.list {
            PaletteList::Recent(_) => {
                let rows = self.recent_rows(cx);
                (rows.len(), self.recent_at(&rows, palette.selected))
            }
            _ => (self.palette_matches(cx).len(), palette.selected),
        };
        if count > 0 {
            let current = selected.min(count - 1);
            let step = if down { 1 } else { count - 1 };
            self.choose_in_palette((current + step) % count, cx);
        }
    }

    pub(super) fn palette_matches(&self, cx: &App) -> Vec<PaletteEntry> {
        let Some(palette) = &self.palette else {
            return Vec::new();
        };
        let query = palette.input.read(cx).value();
        match &palette.list {
            PaletteList::Commands => {}
            PaletteList::Recent(_) => return Vec::new(),
            PaletteList::Starts(starts) => return filter_entries(starts.entries(), &query),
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
        if self.recent_key(key, window, cx).is_some() {
            // It was taken before any binding ran.
            return;
        }
        let name = key.key.to_ascii_lowercase();
        match name.as_str() {
            "escape" => {
                cx.stop_propagation();
                self.close_palette(window, cx);
            }
            "up" | "down" => {
                cx.stop_propagation();
                self.step_palette(name == "down", cx);
            }
            "enter" | "return" => {
                cx.stop_propagation();
                if let Some(index) = self.palette.as_ref().map(|palette| palette.selected) {
                    let index = match self.recent_rows(cx).as_slice() {
                        [] => index,
                        rows => self.recent_at(rows, index),
                    };
                    self.run_palette_row(index, window, cx);
                }
            }
            _ => {}
        }
    }

    fn run_palette_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let recent = self.recent_rows(cx);
        if let Some(row) = recent.get(index.min(recent.len().saturating_sub(1))) {
            self.close_palette(window, cx);
            self.choose_recent(row, window, cx);
            return;
        }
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
            PaletteCommand::Start(pane, source, start) => {
                self.start_chosen(&pane, source, start, cx)
            }
        }
    }

    fn render_palette_entries(&self, selected: usize, cx: &App) -> Vec<Div> {
        let colors = &self.appearance;
        let matches = self.palette_matches(cx);
        let active = selected.min(matches.len().saturating_sub(1));
        let row = |(index, entry): (usize, PaletteEntry)| {
            let chosen = index == active;
            menu_style::item(colors, chosen, false)
                .child(menu_style::label(
                    colors,
                    entry.label,
                    entry.detail.map(Into::into),
                    chosen,
                ))
                .when_some(entry.shortcut, |row, text| {
                    let shortcut = menu_style::shortcut(colors, text, chosen);
                    row.child(menu_style::meta().child(shortcut))
                })
        };
        matches.into_iter().enumerate().map(row).collect()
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
        let input = &palette.input;
        let (rows, names) = match &palette.list {
            PaletteList::Recent(recents) => {
                let names = self.render_recent_names(recents, cx);
                (self.render_recent_rows(palette.selected, cx), Some(names))
            }
            _ => (self.render_palette_entries(palette.selected, cx), None),
        };
        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .max_h(chrome_rems(LIST_HEIGHT))
            .overflow_y_scroll()
            .track_scroll(&palette.scroll);
        if rows.is_empty() {
            let has_query = !input.read(cx).value().trim().is_empty();
            let says = palette.list.says(has_query);
            list = list.child(menu_style::disabled_item(colors).child(says));
        }
        for (index, row) in rows.into_iter().enumerate() {
            list = list.child(row.id(("palette-row", index)).on_click(
                cx.listener(move |this, _, window, cx| this.run_palette_row(index, window, cx)),
            ));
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
        let panel = panel.child(search).children(names).child(list);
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
