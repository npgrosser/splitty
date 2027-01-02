//! The tabs and the files that a window had last: two lists in the panel of the
//! command palette (`palette`).
//!
//! A tab counts as used once it has had the focus for the moment after which
//! what a pane holds counts as seen (`unread`), so that passing through tabs
//! leaves the order alone. A file counts when its content comes into view, in a
//! pane of its own or in the preview of the file explorer. The window remembers
//! both only while the application runs.
#[cfg(all(test, feature = "ui-test-support"))]
mod tests;

use super::drawer::{drawer_pane_groups, split_title_icon, TabShows, PANE_BADGE};
use super::palette::{has_words, Palette, PaletteList};
use super::*;
use splitty_client_core::notifications::Severity;
use splitty_client_core::workspace::{ScreenState, ViewerSource};

/// The tabs whose use is remembered: more than a window has open.
const TABS: usize = 200;
/// The files that are remembered of one machine.
const FILES: usize = 50;
/// The place of the sign before a title.
const SIGN: f32 = 14.;
const ICON: f32 = 11.;

/// What a window had last, the latest first.
#[derive(Default)]
pub(super) struct Recent {
    tabs: Vec<PaneKey>,
    /// The tab with the focus, and what counts it as used after a moment.
    in_use: Option<(PaneKey, Task<()>)>,
    files: HashMap<Machine, Vec<String>>,
    in_view: Vec<Seen>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Machine {
    ThisComputer,
    /// As SSH reaches it.
    Host(String),
}

/// A file in view.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seen {
    pane: PaneKey,
    path: String,
    /// Its pane has the focus.
    is_in_use: bool,
}

/// Puts `item` before what was used earlier, and keeps the `most` latest.
fn note<T: PartialEq>(latest: &mut Vec<T>, item: T, most: usize) {
    latest.retain(|known| *known != item);
    latest.insert(0, item);
    latest.truncate(most);
}

impl Recent {
    /// Takes the files that are in view now. What was not in view before, or not
    /// in use, was shown just now. An open file that is read again keeps its
    /// place.
    fn see(&mut self, machine: Machine, in_view: Vec<Seen>) {
        if in_view == self.in_view {
            return;
        }
        let before = std::mem::replace(&mut self.in_view, in_view);
        let files = self.files.entry(machine).or_default();
        let is_new = |seen: &&Seen| {
            !before.iter().any(|old| {
                (&old.pane, &old.path) == (&seen.pane, &seen.path)
                    && (old.is_in_use || !seen.is_in_use)
            })
        };
        // Several can come at once, with their Screen or from the settings. The
        // one in use counts as the latest. Those that were never seen come
        // next, as they stand in the layout, and the others keep their order.
        let mut shown: Vec<_> = self.in_view.iter().rev().filter(is_new).collect();
        shown.sort_by_key(|seen| {
            let at = files.iter().position(|path| *path == seen.path);
            (seen.is_in_use, std::cmp::Reverse(at))
        });
        for seen in shown {
            note(files, seen.path.clone(), FILES);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum List {
    Tabs,
    Files,
}

impl List {
    fn other(self) -> Self {
        match self {
            Self::Tabs => Self::Files,
            Self::Files => Self::Tabs,
        }
    }
}

/// Both lists while their panel is open. Their order is the one of the moment
/// in which it was opened, so that no row moves away under the user.
pub(super) struct Recents {
    list: List,
    /// As they were used, the one in use first.
    tabs: Vec<PaneKey>,
    tab: Option<PaneKey>,
    /// Those of the machine whose Screen is shown, likewise.
    files: Vec<String>,
    file: Option<String>,
    machine: Option<Machine>,
    /// What is chosen, since rows above it can go.
    chosen: Option<GoesTo>,
    /// Takes the keys that the field and the window use otherwise.
    _keys: Subscription,
}

impl Recents {
    pub(super) fn asks_for(&self) -> &'static str {
        match self.list {
            List::Tabs => "Find a tab, a Screen or a host…",
            List::Files => "Find a file or a folder…",
        }
    }

    pub(super) fn says(&self, has_query: bool) -> &'static str {
        match self.list {
            List::Tabs if has_query => "No matching tab",
            List::Tabs => "No tabs yet",
            List::Files if has_query => "No matching file",
            List::Files => "No files yet",
        }
    }
}

/// A tab or a file as its list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    title: String,
    /// The Screen of a tab with its host, or the folder of a file.
    place: String,
    goes_to: GoesTo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum GoesTo {
    Tab {
        screen: ScreenKey,
        pane: PaneKey,
        icon: Option<char>,
        shows: TabShows,
        is_minimized: bool,
    },
    File {
        machine: Machine,
        path: String,
    },
}

impl GoesTo {
    fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Tab { pane, .. }, Self::Tab { pane: other, .. }) => pane == other,
            (one, other) => one == other,
        }
    }
}

impl Row {
    fn file(machine: &Machine, path: &str) -> Self {
        let (folder, name) = path.rsplit_once('/').unwrap_or_default();
        Self {
            title: hosts::display(name),
            place: hosts::display(if folder.is_empty() { "/" } else { folder }),
            goes_to: GoesTo::File {
                machine: machine.clone(),
                path: path.to_owned(),
            },
        }
    }

    fn pane(&self) -> Option<&PaneKey> {
        match &self.goes_to {
            GoesTo::Tab { pane, .. } => Some(pane),
            GoesTo::File { .. } => None,
        }
    }
}

/// `tabs` as they were used, and behind them those that never were, as they
/// come.
fn in_order(mut tabs: Vec<Row>, used: &[PaneKey]) -> Vec<Row> {
    tabs.sort_by_cached_key(|row| {
        let at = used.iter().position(|tab| row.pane() == Some(tab));
        at.unwrap_or(used.len())
    });
    tabs
}

/// The rows that have every word of the query in their title or their place.
fn matching(mut rows: Vec<Row>, query: &str) -> Vec<Row> {
    rows.retain(|row| has_words(&format!("{} {}", row.title, row.place), query));
    rows
}

/// The key of other editors for their recent files.
fn asks_for_files(key: &Keystroke) -> bool {
    key.key.eq_ignore_ascii_case("e") && key.modifiers == Modifiers::control()
}

fn document<'a>(screen: &'a ScreenState, pane: &str) -> Option<&'a ViewerSource> {
    let mut panes = screen.panes.values();
    let pane = panes.find(|it| it.id.as_str() == pane)?;
    let source = &pane.viewer.as_ref()?.source;
    source.page_address().is_none().then_some(source)
}

impl Workspace {
    /// The tab with the focus on the shown Screen.
    fn focused_tab(&self) -> Option<PaneKey> {
        let model = self.selected_model()?;
        Some(model.pane_key(model.focused_pane()?))
    }

    /// Counts the tab with the focus as used once it has had it for a moment.
    pub(super) fn watch_tab_in_use(&mut self, cx: &mut Context<Self>) {
        let is_in_sight = self.notification_window_active
            && self.notification_window_visible
            && self.destination == Destination::Screens;
        let tab = self.focused_tab().filter(|_| is_in_sight);
        if self.recent.in_use.as_ref().map(|(tab, _)| tab) == tab.as_ref() {
            return;
        }
        self.recent.in_use = tab.map(|tab| {
            let used = tab.clone();
            let moment = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(unread::VIEW_DWELL).await;
                let _ = this.update(cx, |this, _| note(&mut this.recent.tabs, used, TABS));
            });
            (tab, moment)
        });
    }

    fn machine_in_use(&self) -> Option<Machine> {
        self.machine_of(self.model.as_ref()?.shown_key()?.source_id())
    }

    /// None for a host that has gone meanwhile.
    pub(super) fn machine_of(&self, source: SourceId) -> Option<Machine> {
        let model = self.model.as_ref()?;
        match model.is_on_this_computer(source) {
            true => Some(Machine::ThisComputer),
            false => Some(Machine::Host(model.ssh_target(source)?.to_owned())),
        }
    }

    /// Files have got other paths. `now` has the one of each that has.
    pub(super) fn follow_files(&mut self, source: SourceId, now: impl Fn(&str) -> Option<String>) {
        let machine = self.machine_of(source);
        let files = machine.and_then(|machine| self.recent.files.get_mut(&machine));
        for path in files.into_iter().flatten() {
            if let Some(now) = now(path) {
                *path = now;
            }
        }
    }

    /// The files whose content the user can see.
    fn files_in_view(&self) -> Vec<Seen> {
        let is_in_sight =
            self.notification_window_visible && self.destination == Destination::Screens;
        let model = self.selected_model();
        let Some((model, screen)) = model
            .filter(|_| is_in_sight && !self.viewers.is_empty())
            .and_then(|model| Some((model, model.snapshot()?)))
        else {
            return Vec::new();
        };
        let file = |pane: String| {
            let key = model.pane_key(&pane);
            let path = self.viewers.get(&key)?.shown_name()?;
            let is_file = matches!(document(screen, &pane)?, ViewerSource::File { .. });
            is_file.then(|| Seen {
                path: path.to_owned(),
                is_in_use: model.focused_pane() == Some(pane.as_str()),
                pane: key,
            })
        };
        model
            .displayed_panes()
            .into_iter()
            .filter_map(file)
            .collect()
    }

    /// Notes the files that have come into view.
    pub(super) fn note_files(&mut self) {
        if let Some(machine) = self.machine_in_use() {
            let in_view = self.files_in_view();
            self.recent.see(machine, in_view);
        }
    }

    /// Opens the panel with one of the lists. In the open panel it goes one
    /// further down in the same list, or shows the other one.
    pub(super) fn show_recent(&mut self, list: List, window: &mut Window, cx: &mut Context<Self>) {
        match self.open_recents().map(|(recents, _)| recents.list) {
            Some(shown) if shown == list => self.step_palette(true, cx),
            Some(_) => self.list_recent(list, window, cx),
            None => {
                let recents = self.gather_recents(list, window, cx);
                self.open_palette(PaletteList::Recent(recents), window, cx);
            }
        }
    }

    fn gather_recents(
        &mut self,
        list: List,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Recents {
        self.note_files();
        let tab = self.focused_tab();
        let mut tabs = self.recent.tabs.clone();
        if let Some(tab) = &tab {
            // Whatever the moment that it has had so far.
            note(&mut tabs, tab.clone(), TABS);
        }
        let machine = self.machine_in_use();
        let files = machine.as_ref().and_then(|it| self.recent.files.get(it));
        let mut files = files.cloned().unwrap_or_default();
        let in_view = self.files_in_view().into_iter();
        let file = in_view
            .filter(|seen| seen.is_in_use)
            .map(|it| it.path)
            .next();
        if let Some(file) = &file {
            note(&mut files, file.clone(), FILES);
        }
        let (owner, own) = (cx.weak_entity(), window.window_handle());
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let types = event.input_preference == InputPreference::CharacterInput;
            if types || window.window_handle() != own {
                return;
            }
            let _ = owner.update(cx, |this, cx| {
                if let Some(list) = this.recent_key(&event.keystroke, window, cx) {
                    cx.stop_propagation();
                    this.show_recent(list, window, cx);
                }
            });
        });
        Recents {
            list,
            tabs,
            tab,
            files,
            file,
            machine,
            chosen: None,
            _keys: keys,
        }
    }

    /// Shows one of the lists in the open panel, for the words that are typed.
    fn list_recent(&mut self, list: List, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Palette {
            list: PaletteList::Recent(recents),
            input,
            ..
        }) = &mut self.palette
        else {
            return;
        };
        if recents.list != list {
            recents.list = list;
            let asks_for = recents.asks_for();
            input.update(cx, |input, cx| input.set_placeholder(asks_for, window, cx));
            self.restart_palette(cx);
        }
    }

    fn open_recents(&self) -> Option<(&Recents, &Entity<InputState>)> {
        let palette = self.palette.as_ref()?;
        match &palette.list {
            PaletteList::Recent(recents) => Some((recents, &palette.input)),
            _ => None,
        }
    }

    /// The list that a key asks for in the open panel. They are taken before
    /// any binding runs: the Tab key leads through the controls of a window
    /// otherwise, and the field has Ctrl+E on macOS.
    pub(super) fn recent_key(&self, key: &Keystroke, window: &Window, cx: &App) -> Option<List> {
        let (recents, input) = self.open_recents()?;
        if input.read(cx).is_composing() {
            return None;
        }
        if key.key == "tab" && key.modifiers.is_subset_of(&Modifiers::shift()) {
            return Some(recents.list.other());
        }
        match self.key_command(key, window, cx) {
            Some(KeyCommand::RecentTabs) => Some(List::Tabs),
            Some(KeyCommand::RecentFiles) => Some(List::Files),
            None if asks_for_files(key) => Some(List::Files),
            _ => None,
        }
    }

    /// Ctrl+E opens the recent files where a document has the keyboard, which
    /// has no other use for it: programs, chats and text fields do. Command+E is
    /// for the tabs, so it is this key on macOS as well.
    pub(super) fn recent_files_key(
        &mut self,
        pane: &PaneKey,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let screen = self.selected_model().and_then(SourceWorkspace::snapshot);
        let is_document = screen.is_some_and(|it| document(it, pane.pane_id()).is_some());
        if !is_document || !asks_for_files(key) {
            return false;
        }
        let fields = window.context_stack();
        if fields.iter().any(|context| context.contains("Input")) {
            return false;
        }
        self.show_recent(List::Files, window, cx);
        true
    }

    /// The tabs of all Screens that can be gone to, in the Drawer's order.
    fn open_tabs(&self, cx: &App) -> Vec<Row> {
        let Some(window) = &self.model else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for entry in window.opened() {
            let key = entry.key();
            let source = window.source(key.source_id());
            let source = source.filter(|_| self.execution_token(key.source_id()).is_some());
            let Some((source, screen)) =
                source.and_then(|source| Some((source, source.screen(key.screen_id())?)))
            else {
                continue;
            };
            let Some(state) = screen.snapshot() else {
                continue;
            };
            let name = entry.name();
            let name = name.map_or_else(|| "Unnamed Screen".to_owned(), hosts::display);
            let place = match window.source_target(key.source_id()) {
                Some(host) => format!("{name} · {}", self.host_title(host)),
                None => name,
            };
            for pane in drawer_pane_groups(state).into_iter().flatten() {
                let Some(shows) = TabShows::of(state, pane) else {
                    continue;
                };
                let info = state.panes.values().find(|it| it.id.as_str() == pane);
                let title = info.and_then(|info| info.title.as_deref());
                let tab = source.pane_key(pane);
                let title = self.tab_title(&tab, title, cx);
                let (icon, title) = split_title_icon(&title);
                rows.push(Row {
                    title: title.to_owned(),
                    place: place.clone(),
                    goes_to: GoesTo::Tab {
                        screen: key.clone(),
                        pane: tab,
                        icon,
                        shows,
                        is_minimized: screen.is_minimized_tab(pane),
                    },
                });
            }
        }
        rows
    }

    /// The rows of the open panel, where it has one of these lists.
    pub(super) fn recent_rows(&self, cx: &App) -> Vec<Row> {
        let Some((recents, input)) = self.open_recents() else {
            return Vec::new();
        };
        let rows = match (recents.list, &recents.machine) {
            (List::Tabs, _) => in_order(self.open_tabs(cx), &recents.tabs),
            (List::Files, Some(machine)) => {
                let files = recents.files.iter();
                files.map(|path| Row::file(machine, path)).collect()
            }
            (List::Files, None) => Vec::new(),
        };
        matching(rows, &input.read(cx).value())
    }

    /// The row at `index` is chosen.
    pub(super) fn mark_recent(&mut self, index: usize, cx: &App) {
        let chosen = self.recent_rows(cx).into_iter().nth(index);
        if let Some(PaletteList::Recent(recents)) = self.palette_list() {
            recents.chosen = chosen.map(|row| row.goes_to);
        }
    }

    /// Where the chosen row is now. Once it has gone its neighbour is chosen.
    pub(super) fn recent_at(&self, rows: &[Row], index: usize) -> usize {
        let chosen = self.open_recents().and_then(|(it, _)| it.chosen.as_ref());
        let at = chosen.and_then(|chosen| rows.iter().position(|row| row.goes_to.is(chosen)));
        at.unwrap_or(index).min(rows.len().saturating_sub(1))
    }

    /// The row to begin with: the first one that is not in use already, so that
    /// the key and Enter go back and forth.
    pub(super) fn recent_start(&self, cx: &App) -> usize {
        let recents = self.open_recents().map(|(recents, _)| recents);
        let is_in_use = |row: &Row| {
            recents.is_some_and(|recents| match &row.goes_to {
                GoesTo::Tab { pane, .. } => recents.tab.as_ref() == Some(pane),
                GoesTo::File { path, .. } => recents.file.as_ref() == Some(path),
            })
        };
        let rows = self.recent_rows(cx);
        rows.iter().position(|row| !is_in_use(row)).unwrap_or(0)
    }

    pub(super) fn choose_recent(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        match &row.goes_to {
            GoesTo::Tab { screen, pane, .. } => {
                if let Some(source) = self.execution_token(screen.source_id()) {
                    self.go_to_tab(source, screen, pane.pane_id(), None, window, cx);
                }
            }
            GoesTo::File { machine, path } => self.go_to_file(machine, path, window, cx),
        }
        // A small window shows the pane in place of its list.
        self.compact_list = false;
    }

    /// Shows a file in the explorer that is in use, or else in a pane of its
    /// own, as a file that a chat names.
    fn go_to_file(
        &mut self,
        machine: &Machine,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_drawer_panel(window, cx);
        // Another Screen may have come up since the list was opened.
        let is_there = self.destination == Destination::Screens
            && self.machine_in_use().as_ref() == Some(machine);
        let Some((screen, pane)) = self
            .current_screen_key()
            .zip(self.focused_tab())
            .filter(|_| is_there)
        else {
            return;
        };
        if self.reveal_in_folder(&pane, path, window, cx) {
            return;
        }
        // The user has asked for it: what was typed before does not hold it back.
        self.presence.wrote();
        let command = Command::OpenFile {
            tab: FileTab::Shown,
            screen: screen.screen_id().to_owned(),
            pane: pane.pane_id().to_owned(),
            path: path.to_owned(),
        };
        self.send(command, cx);
    }

    /// The names of both lists. A click shows the other one, as the Tab key does.
    pub(super) fn render_recent_names(&self, recents: &Recents, cx: &mut Context<Self>) -> Div {
        let colors = &self.appearance;
        let files = match &recents.machine {
            Some(Machine::Host(host)) => format!("Files on {}", self.host_title(host)),
            _ => "Files".to_owned(),
        };
        let names = [(List::Tabs, "Tabs".to_owned()), (List::Files, files)];
        let names = names.map(|(list, name)| {
            let is_shown = list == recents.list;
            div()
                .id(SharedString::from(format!("recent-{list:?}")))
                .debug_selector(move || format!("recent-{list:?}"))
                .min_w_0()
                .px(chrome_rems(8.))
                .py(chrome_rems(3.))
                .rounded(chrome_rems(colors.corner(5.)))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .map(|name| match is_shown {
                    true => name
                        .bg(colors.active_bg())
                        .text_color(rgb(colors.active_text)),
                    false => name
                        .cursor_pointer()
                        .text_color(rgb(colors.muted))
                        .hover(|name| name.text_color(rgb(colors.text))),
                })
                .child(name)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.list_recent(list, window, cx);
                }))
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(chrome_rems(4.))
            .mx(chrome_rems(4.))
            .mb(chrome_rems(4.))
            .children(names)
            .child(div().flex_1())
            .child(menu_style::shortcut(colors, "Tab", false).mr(chrome_rems(6.)))
    }

    pub(super) fn render_recent_rows(&self, selected: usize, cx: &App) -> Vec<Div> {
        let colors = &self.appearance;
        let rows = self.recent_rows(cx);
        let active = self.recent_at(&rows, selected);
        let render = |(index, row): (usize, Row)| {
            let chosen = index == active;
            let ink = |color: u32| -> Hsla {
                let lit = menu_style::on_highlight(colors, color);
                rgb(if chosen { lit } else { color }).into()
            };
            let (mut sign, mut marks) = (None, div().flex().flex_none().items_center());
            let mut place = menu_style::detail(colors, row.place, chosen)
                .flex_none()
                .max_w(relative(0.5));
            match &row.goes_to {
                GoesTo::Tab {
                    pane,
                    icon,
                    shows,
                    is_minimized,
                    ..
                } => {
                    let inks = (ink(colors.secondary), ink(colors.muted));
                    sign = Some(self.render_tab_sign("recent", pane, *shows, *icon, inks, cx));
                    let is_new = self.document_waits(pane).then_some(Severity::Info);
                    let unread = self.notifications.severity(pane).or(is_new);
                    marks = marks
                        .gap(chrome_rems(6.))
                        .when(*is_minimized, |marks| {
                            marks.child(Icon::new(IconName::Minus).size(chrome_rems(ICON)))
                        })
                        .children(unread.map(|severity| {
                            div()
                                .size(chrome_rems(PANE_BADGE))
                                .rounded_full()
                                .bg(unread::severity_color(severity, cx))
                        }));
                }
                // The end of a path tells more than its beginning.
                GoesTo::File { .. } => place = place.text_ellipsis_start(),
            }
            let sign = sign.unwrap_or_else(|| {
                let icon = Icon::new(IconName::FileText);
                icon.size(chrome_rems(ICON)).into_any_element()
            });
            let slot = div()
                .flex()
                .flex_none()
                .justify_center()
                .w(chrome_rems(SIGN))
                .child(sign);
            let title = div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(row.title.clone());
            let heading = div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(chrome_rems(8.))
                .child(menu_style::secondary(slot, colors, colors.muted, chosen))
                .child(title)
                .child(marks);
            menu_style::item(colors, chosen, false)
                .debug_selector(move || format!("recent-row-{index}-{}", row.title))
                .child(heading)
                .child(place)
        };
        rows.into_iter().enumerate().map(render).collect()
    }
}

#[cfg(test)]
mod order_tests {
    use super::{in_order, matching, Machine, PaneKey, Recent, Row, Seen, TabShows, FILES};
    use super::{GoesTo, WindowWorkspace};
    use uuid::Uuid;

    fn tabs<const N: usize>(ids: [&str; N]) -> [PaneKey; N] {
        let window = WindowWorkspace::new(Uuid::new_v4());
        ids.map(|id| window.local_source().pane_key(id))
    }

    fn row(pane: &PaneKey, title: &str, place: &str) -> Row {
        let window = WindowWorkspace::new(Uuid::new_v4());
        Row {
            title: title.into(),
            place: place.into(),
            goes_to: GoesTo::Tab {
                screen: window.local_source().screen_key("work"),
                pane: pane.clone(),
                icon: None,
                shows: TabShows::Terminal { busy: false },
                is_minimized: false,
            },
        }
    }

    fn titles(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.title.as_str()).collect()
    }

    #[test]
    fn used_tabs_come_first_and_the_others_as_the_drawer_has_them() {
        let [a, b, c, d, gone] = tabs(["a", "b", "c", "d", "gone"]);
        let rows = [(&a, "A"), (&b, "B"), (&c, "C"), (&d, "D")];
        let rows = rows.map(|(pane, title)| row(pane, title, "Work")).to_vec();
        assert_eq!(titles(&in_order(rows.clone(), &[])), ["A", "B", "C", "D"]);
        // A closed tab is in the memory, but not in the list.
        let used = [c, gone, b];
        assert_eq!(titles(&in_order(rows, &used)), ["C", "B", "A", "D"]);
    }

    #[test]
    fn every_word_is_looked_for_in_the_title_the_screen_and_the_host() {
        let [a, b] = tabs(["a", "b"]);
        let rows = vec![
            row(&a, "cargo test", "Work"),
            row(&b, "Logs", "Work · build.test"),
        ];
        for (query, found) in [
            ("", &["cargo test", "Logs"][..]),
            ("WORK", &["cargo test", "Logs"]),
            ("test", &["cargo test", "Logs"]),
            ("test car", &["cargo test"]),
            ("build lo work", &["Logs"]),
            ("logs cargo", &[]),
        ] {
            assert_eq!(titles(&matching(rows.clone(), query)), found, "{query}");
        }
        let machine = Machine::ThisComputer;
        let files = ["/srv/app/main.rs", "/srv/web/main.ts", "/hosts"];
        let files: Vec<_> = files.map(|path| Row::file(&machine, path)).to_vec();
        assert_eq!(titles(&matching(files.clone(), "web main")), ["main.ts"]);
        let places: Vec<_> = files.iter().map(|row| row.place.as_str()).collect();
        assert_eq!(places, ["/srv/app", "/srv/web", "/"]);
    }

    #[test]
    fn a_file_counts_when_it_comes_into_view_or_into_use() {
        let [left, right] = tabs(["left", "right"]);
        let seen = |pane: &PaneKey, path: &str, is_in_use| Seen {
            pane: pane.clone(),
            path: path.into(),
            is_in_use,
        };
        let mut recent = Recent::default();
        let mut files = |in_view: &[&Seen]| {
            let in_view = in_view.iter().copied().cloned().collect();
            recent.see(Machine::ThisComputer, in_view);
            recent.files[&Machine::ThisComputer].clone()
        };
        let (a, a_in_use) = (seen(&left, "/a", false), seen(&left, "/a", true));
        let (b, b_in_use) = (seen(&right, "/b", false), seen(&right, "/b", true));
        // The one in use is the latest of those that come together.
        assert_eq!(files(&[&a, &b_in_use]), ["/b", "/a"]);
        // Nothing moves while the same files stay, though they are read again.
        assert_eq!(files(&[&a, &b_in_use]), ["/b", "/a"]);
        assert_eq!(files(&[&a_in_use, &b]), ["/a", "/b"]);
        // The focus goes to a terminal: no file was shown by that.
        assert_eq!(files(&[&a, &b]), ["/a", "/b"]);
        // Both leave the view and come back with their Screen.
        assert_eq!(files(&[]), ["/a", "/b"]);
        assert_eq!(files(&[&a, &b]), ["/a", "/b"]);
        assert_eq!(files(&[&a]), ["/a", "/b"]);
        // Two that nobody has seen yet come as they stand in the layout.
        let (x, y) = (seen(&left, "/x", false), seen(&right, "/y", false));
        assert_eq!(files(&[&x, &y]), ["/x", "/y", "/a", "/b"]);
        assert_eq!(files(&[&a]), ["/a", "/x", "/y", "/b"]);
        // An agent shows another one beside it, and then an earlier one.
        let c = seen(&right, "/c", false);
        assert_eq!(files(&[&a, &c])[0], "/c");
        let listed_once = ["/b", "/c", "/a", "/x", "/y"];
        assert_eq!(files(&[&a, &b]), listed_once);
    }

    #[test]
    fn the_latest_fifty_files_of_each_machine_are_kept() {
        let [pane] = tabs(["pane"]);
        let mut recent = Recent::default();
        let mut show = |machine: &Machine, path: String| {
            let is_in_use = true;
            let pane = pane.clone();
            let seen = Seen {
                pane,
                path,
                is_in_use,
            };
            recent.see(machine.clone(), vec![seen]);
            recent.files[machine].len()
        };
        let host = Machine::Host("me@192.0.2.1".into());
        for number in 0..FILES + 5 {
            show(&Machine::ThisComputer, format!("/{number}"));
        }
        assert_eq!(show(&host, "/host".into()), 1);
        assert_eq!(show(&Machine::ThisComputer, "/last".into()), FILES);
        assert_eq!(recent.files[&Machine::ThisComputer][0], "/last");
        assert!(!recent.files[&Machine::ThisComputer].contains(&"/0".to_owned()));
        assert_eq!(recent.files[&host], ["/host"]);
    }
}
