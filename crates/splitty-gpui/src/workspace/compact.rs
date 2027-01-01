//! The compact layout: one terminal or agent chat at a time and a list of
//! everything else, for a window too small for the panes side by side. It is a
//! second presentation of the workspace, with its terminals, chats, drafts,
//! menus and dialogs. Which pane it shows is this window's own choice
//! (`WindowWorkspace::set_compact`); the host's layout stays as it is.
use super::drawer::{drawer_pane_groups, split_title_icon};
use super::drawer_ports::host_indicator;
use super::popover::{MenuEntry, PopoverAnchor, PopoverKind};
use super::*;
use splitty_client_core::workspace::ScreenState;

/// The smallest side of what a finger is meant to hit.
pub(super) const TOUCH: f32 = 44.;
const HEADER_HEIGHT: f32 = 52.;
const TITLE_TEXT: f32 = 15.;
const ROW_TEXT: f32 = 14.;
const NOTE_TEXT: f32 = 12.;
const ICON: f32 = 18.;
const DOT: f32 = 8.;
/// The slot of a pane's mark before its title.
const MARK_SLOT: f32 = 20.;

/// What fills the window below the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Settings,
    Hosts,
    Templates,
    /// The hosts, their Screens and panes.
    List,
    Pane,
}

/// A pane's title as the compact layout shows it, without its icon.
fn pane_label(title: Option<&str>) -> String {
    let title = title.map_or_else(|| "Terminal".into(), hosts::display);
    split_title_icon(&title).1.to_owned()
}

/// Tells the panes of a Screen apart that have the same title: their number
/// among those, in the order of the list.
fn namesakes(screen: &ScreenState) -> HashMap<&str, usize> {
    let mut titles: HashMap<String, Vec<&str>> = HashMap::new();
    for id in drawer_pane_groups(screen).into_iter().flatten() {
        if let Some((_, pane)) = screen.panes.iter().find(|(pane, _)| pane.as_str() == id) {
            let title = pane_label(pane.title.as_deref());
            titles.entry(title).or_default().push(id);
        }
    }
    let same = titles.into_values().filter(|panes| panes.len() > 1);
    same.flat_map(|panes| panes.into_iter().zip(1..)).collect()
}

/// What a step back closes.
#[derive(Clone, Copy)]
enum Back {
    /// Something that Escape answers with no.
    Question,
    Popover,
    TerminalMenu,
    Rename,
    Panel,
    Pane,
}

impl Workspace {
    /// Take the layout the window's size asks for. The panels of the other
    /// layout close; connections, terminals, chats and drafts stay.
    pub(super) fn settle_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let compact = crate::device::compact(window, cx);
        if compact == self.compact {
            return;
        }
        self.compact = compact;
        self.compact_list = false;
        self.drop_drawer_popover(cx);
        self.profile_picker = None;
        self.tab_context_menu = None;
        self.terminal_menu = None;
        self.drag = None;
        self.drop_target = None;
        self.float_gesture = None;
        self.screen_motion.clear();
        if let Some(model) = &mut self.model {
            model.set_compact(compact);
        }
        // The panes shown change; this frame is drawn with the new ones.
        self.visible_pending = true;
        cx.defer_in(window, |this, _, cx| this.sync_visible(cx));
    }

    /// Tell the worker which layout this window has, before it hears which
    /// panes are visible. Returns whether it knows.
    pub(super) fn tell_layout(&mut self) -> bool {
        let Some(owner) = self.lifecycle_token() else {
            return false;
        };
        let told = Some((owner, self.compact));
        if self.compact_told == told || (self.compact_told.is_none() && !self.compact) {
            return true;
        }
        let command = WorkerCommand::new(owner, Command::SetCompact(self.compact));
        let sent = self.commands.try_send(command).is_ok();
        if sent {
            self.compact_told = told;
        }
        sent
    }

    pub(super) fn compact_page(&self) -> Page {
        match self.destination {
            Destination::Settings => Page::Settings,
            Destination::Hosts => Page::Hosts,
            Destination::Screens if self.template_dialog.is_some() => Page::Templates,
            Destination::Screens if self.compact_list => Page::List,
            Destination::Screens => Page::Pane,
        }
    }

    /// What the system's Back action closes: what lies on top, then a panel,
    /// and in the compact layout the pane, which gives way to the list. `None`
    /// leaves the action to the system.
    fn back_step(&self, window: &mut Window, cx: &mut App) -> Option<Back> {
        let panel = !matches!(self.compact_page(), Page::List | Page::Pane);
        let asking = |pending: &PendingClose| pending.prompting;
        if self.pending_close.as_ref().is_some_and(asking) || window.has_active_dialog(cx) {
            Some(Back::Question)
        } else if self.drawer_popover.is_some() {
            Some(Back::Popover)
        } else if self.tab_context_menu.is_some() || self.palette.is_some() {
            Some(Back::Question)
        } else if self.terminal_menu.is_some() {
            Some(Back::TerminalMenu)
        } else if self.rename.is_some() {
            Some(Back::Rename)
        } else if panel {
            Some(Back::Panel)
        } else {
            let pane = self.compact && self.compact_page() == Page::Pane;
            (pane && self.current_screen_key().is_some()).then_some(Back::Pane)
        }
    }

    pub(crate) fn can_go_back(&self, window: &mut Window, cx: &mut App) -> bool {
        self.back_step(window, cx).is_some()
    }

    pub(crate) fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.back_step(window, cx) {
            Some(Back::Question) => window.defer(cx, |window, cx| {
                let escape = Keystroke::parse("escape").expect("a key");
                window.dispatch_keystroke(escape, cx);
            }),
            Some(Back::Popover) => self.close_drawer_popover(window, cx),
            Some(Back::TerminalMenu) => self.cancel_terminal_menu(window, cx),
            Some(Back::Rename) => self.finish_rename(false, window, cx),
            Some(Back::Panel) => self.close_drawer_panel(window, cx),
            Some(Back::Pane) => self.compact_list = true,
            None => {}
        }
        cx.notify();
    }

    /// Show `pane` alone. The host hears nothing of it.
    fn show_compact_pane(
        &mut self,
        screen: ScreenKey,
        pane: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(token) = self.execution_token(screen.source_id()) else {
            return;
        };
        if self.current_screen_key().as_ref() == Some(&screen) {
            self.select(&pane, window, cx);
        } else {
            self.switch_screen_key(screen.clone(), window, cx);
            self.send_captured(token, Command::Select { screen, pane }, cx);
        }
        self.compact_list = false;
        cx.notify();
    }

    fn show_compact_screen(
        &mut self,
        screen: ScreenKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.current_screen_key().as_ref() != Some(&screen) {
            self.switch_screen_key(screen, window, cx);
        }
        self.compact_list = false;
        cx.notify();
    }

    /// What can be done with the shown terminal and its Screen.
    fn open_pane_actions(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let screen = self.current_screen_key();
        let ready = screen
            .as_ref()
            .is_some_and(|key| self.execution_token(key.source_id()).is_some());
        let terminal = self
            .focused_view()
            .and_then(PaneView::visible_terminal)
            .filter(|_| ready);
        let mut entries = Vec::new();
        if let Some(terminal) = terminal {
            entries.push(
                MenuEntry::new("paste", "Paste", move |_, window, cx| {
                    terminal.update(cx, |terminal, cx| {
                        terminal.local_action(terminal::LocalAction::Paste, window, cx)
                    });
                })
                .icon(IconName::Copy),
            );
        }
        entries.push(
            MenuEntry::new("new-terminal", "New Terminal", |this, _, cx| this.tab(cx))
                .icon(IconName::Terminal)
                .enabled(ready)
                .separated(),
        );
        entries.push(
            MenuEntry::new("new-screen", "New Screen", |this, window, cx| {
                this.create_screen_beside_the_shown(window, cx)
            })
            .icon(IconName::Plus)
            .enabled(ready),
        );
        if self.focused_view().is_some() {
            entries.push(
                MenuEntry::new("close-terminal", "Close Terminal…", |this, window, cx| {
                    this.close_focused_pane(window, cx)
                })
                .icon(IconName::X)
                .danger()
                .enabled(ready)
                .separated(),
            );
        }
        self.open_drawer_popover(
            PopoverKind::Actions(entries),
            PopoverAnchor::Pointer(position),
            None,
            window,
            cx,
        );
    }

    fn focused_view(&self) -> Option<&PaneView> {
        let model = self.selected_model()?;
        self.panes.get(&model.pane_key(model.focused_pane()?))
    }

    /// A button a finger can hit, without a frame.
    fn touch_button(&self, id: impl Into<ElementId>, icon: IconName, label: &str) -> Button {
        Button::new(id)
            .ghost()
            .icon(Icon::new(icon).size(chrome_rems(ICON)))
            .accessibility_label(label.to_owned())
            .flex_none()
            .w(chrome_rems(TOUCH))
            .h(chrome_rems(TOUCH))
    }

    fn render_compact_header(&self, page: Page, cx: &mut Context<Self>) -> Div {
        let colors = &self.appearance;
        let shown = self.current_screen_key();
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(chrome_rems(4.))
            .h(chrome_rems(HEADER_HEIGHT))
            .px(chrome_rems(4.))
            .bg(colors.raised_bg())
            // A tap beside its buttons leaves the keyboard with the terminal or
            // chat below.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .edged_subtle(colors, Relief::Etched, Sides::BOTTOM);
        let title = |title: String, note: Option<String>| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .debug_selector(|| "compact-title".into())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(chrome_rems(TITLE_TEXT))
                        .font_weight(FontWeight::MEDIUM)
                        .child(title),
                )
                .when_some(note, |column, note| {
                    column.child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(chrome_rems(NOTE_TEXT))
                            .text_color(rgb(colors.muted))
                            .child(note),
                    )
                })
        };
        if page != Page::Pane {
            let (name, back) = match page {
                Page::Settings => ("Settings", true),
                Page::Hosts => ("Hosts", true),
                Page::Templates => ("Templates", true),
                _ => ("Splitty", shown.is_some()),
            };
            let weak = cx.entity().downgrade();
            return header
                .when(back, |header| {
                    header.child(
                        self.touch_button("compact-back", IconName::ArrowLeft, "Back")
                            .debug_selector(|| "compact-back".into())
                            .on_click(move |_, window, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if this.compact_page() == Page::List {
                                        this.compact_list = false;
                                        this.focus_current(window, cx);
                                        cx.notify();
                                    } else {
                                        this.go_back(window, cx);
                                    }
                                });
                            }),
                    )
                })
                .when(!back, |header| header.pl(chrome_rems(12.)))
                .child(title(name.into(), None));
        }
        let waits = self.model.as_ref().is_some_and(|model| {
            model.opened().iter().any(|entry| {
                shown.as_ref() != Some(entry.key()) && self.screen_blocked(entry.key())
            })
        });
        let list = div()
            .relative()
            .flex_none()
            .child(
                self.touch_button(
                    "compact-list",
                    IconName::List,
                    "Hosts, Screens and terminals",
                )
                .debug_selector(|| "compact-list".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.compact_list = true;
                    cx.notify();
                })),
            )
            .when(waits, |button| {
                button.child(
                    div()
                        .absolute()
                        .top(chrome_rems(8.))
                        .right(chrome_rems(8.))
                        .child(self.render_blocked_mark("compact-waiting".into(), cx)),
                )
            });
        let (name, note) = self.compact_title();
        let view = self.focused_view();
        let chat = view.filter(|view| self.has_chat(view, cx)).map(|view| {
            agent::mode_switch(
                cx.entity().downgrade(),
                &view.route,
                view.show_agent,
                agent::SwitchSize::Touch,
                cx,
            )
        });
        header
            .child(list)
            .child(title(name, note))
            .when_some(chat, |header, chat| header.child(chat))
            .when(shown.is_some(), |header| {
                header.child(
                    self.touch_button("compact-actions", IconName::Ellipsis, "Actions")
                        .debug_selector(|| "compact-actions".into())
                        .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                            this.open_pane_actions(event.position(), window, cx)
                        })),
                )
            })
    }

    /// The shown pane's title, and its Screen and host.
    fn compact_title(&self) -> (String, Option<String>) {
        let Some((window, model)) = self.model.as_ref().zip(self.selected_model()) else {
            return ("Splitty".into(), None);
        };
        let key = window.shown_key();
        let screen = window
            .opened()
            .iter()
            .find(|entry| Some(entry.key()) == key.as_ref())
            .and_then(|entry| entry.name().map(hosts::display));
        let host = model.target().map(|target| self.host_title(target));
        let note = match (screen, host) {
            (Some(screen), Some(host)) => Some(format!("{screen} · {host}")),
            (screen, host) => screen.or(host),
        };
        let Some((screen, focused)) = model.snapshot().zip(model.focused_pane()) else {
            return (pane_label(None), note);
        };
        let pane = screen.panes.iter().find(|(id, _)| id.as_str() == focused);
        let title = pane_label(pane.and_then(|(_, pane)| pane.title.as_deref()));
        let note = match (namesakes(screen).get(focused), note) {
            (Some(number), Some(note)) => Some(format!("#{number} · {note}")),
            (Some(number), None) => Some(format!("#{number}")),
            (None, note) => note,
        };
        (title, note)
    }

    /// The name the user gave a host, or its name without the account.
    fn host_title(&self, target: &str) -> String {
        let alias = self
            .lifecycle_token()
            .and_then(|owner| self.hosts.accepted_alias(owner, target));
        hosts::display(
            alias.unwrap_or_else(|| target.rsplit_once('@').map_or(target, |(_, host)| host)),
        )
    }

    fn render_compact_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = &self.appearance;
        let mut list = div()
            .id("compact-screens")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(chrome_rems(8.));
        if let Some(model) = &self.model {
            let opened = model.opened();
            // The hosts in the order of their Screens, then those without one.
            let mut sources = Vec::new();
            for source in opened
                .iter()
                .map(|entry| entry.key().source_id())
                .chain(model.hosts().map(|host| host.action_target().source_id()))
            {
                if !sources.contains(&source) {
                    sources.push(source);
                }
            }
            for source in sources {
                list = list.children(self.render_compact_host(model, source, cx));
                for entry in opened.iter().filter(|e| e.key().source_id() == source) {
                    list = list.child(self.render_compact_screen(model, entry, cx));
                }
            }
            if opened.is_empty() && model.hosts().next().is_none() {
                list = list.child(
                    div()
                        .p(chrome_rems(12.))
                        .text_color(rgb(colors.muted))
                        .child("No Screens yet"),
                );
            }
        }
        let action = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id)
                .debug_selector(move || id.into())
                .icon(Icon::new(icon))
                .label(label)
                .flex_1()
                .h(chrome_rems(TOUCH))
        };
        let footer = div()
            .flex_none()
            .flex()
            .gap(chrome_rems(8.))
            .p(chrome_rems(8.))
            .edged_subtle(colors, Relief::Etched, Sides::TOP)
            .child(
                action("compact-connect", IconName::Server, "Connect to a Host")
                    .primary()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.refresh_hosts(cx);
                        this.connect_host(window, cx)
                    })),
            )
            .child(
                action("compact-settings", IconName::SlidersHorizontal, "Settings")
                    .on_click(cx.listener(|this, _, window, cx| this.show_settings(window, cx))),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(list)
            .child(footer)
            .into_any_element()
    }

    /// A host's name and state. Its row opens what the desktop's list has for
    /// it: its other Screens, retrying and disconnecting.
    fn render_compact_host(
        &self,
        model: &WindowWorkspace,
        source: SourceId,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let colors = &self.appearance;
        let target = model.source_target(source)?.to_owned();
        let title = self.host_title(&target);
        let ready = self.execution_token(source).is_some();
        let new = target.clone();
        Some(
            div()
                .id(SharedString::from(format!("compact-host-{source}")))
                .debug_selector(move || format!("compact-host-{source}"))
                .flex()
                .items_center()
                .gap(chrome_rems(8.))
                .min_h(chrome_rems(TOUCH))
                .pl(chrome_rems(8.))
                .rounded(chrome_rems(colors.corner(6.)))
                .active(|row| row.bg(rgba(colors.hover_overlay)))
                .child(self.host_dot(host_indicator(model.host(source))))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(chrome_rems(ROW_TEXT))
                        .text_color(rgb(colors.secondary))
                        .child(title),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.open_drawer_popover(
                        PopoverKind::Host(target.clone()),
                        PopoverAnchor::Pointer(event.position()),
                        None,
                        window,
                        cx,
                    )
                }))
                .child(
                    self.touch_button(
                        SharedString::from(format!("compact-new-screen-{source}")),
                        IconName::Plus,
                        &format!("New Screen on {}", hosts::display(&new)),
                    )
                    .debug_selector(move || format!("compact-new-screen-{source}"))
                    .disabled(!ready)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.create_screen_on(source, window, cx);
                        this.compact_list = false;
                    })),
                ),
        )
    }

    fn render_compact_screen(
        &self,
        model: &WindowWorkspace,
        entry: &splitty_client_core::workspace::OpenedScreen<'_>,
        cx: &mut Context<Self>,
    ) -> Div {
        use splitty_client_core::workspace::OpenedScreenState;
        let colors = &self.appearance;
        let key = entry.key().clone();
        let source = model.source(key.source_id());
        let shown = model.shown_key().as_ref() == Some(&key);
        let name = entry
            .name()
            .map_or_else(|| "Unnamed Screen".into(), hosts::display);
        let state = match entry.state() {
            OpenedScreenState::Ready => None,
            OpenedScreenState::Loading => Some("Loading"),
            OpenedScreenState::Missing => Some("Missing"),
            OpenedScreenState::Reconnecting => Some("Reconnecting…"),
            OpenedScreenState::Offline => Some("Offline"),
        };
        let editor = self.rename.as_ref().filter(|editor| editor.screen == key);
        let (open, menu) = (key.clone(), key.clone());
        let label = match editor {
            Some(editor) => div()
                .flex_1()
                .min_w_0()
                .child(Input::new(&editor.input))
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(name)
                .into_any_element(),
        };
        let row = div()
            .id(SharedString::from(format!("compact-screen-{key}")))
            .debug_selector({
                let key = key.clone();
                move || format!("compact-screen-{key}")
            })
            .flex()
            .items_center()
            .gap(chrome_rems(8.))
            .min_h(chrome_rems(TOUCH))
            .pl(chrome_rems(12.))
            .rounded(chrome_rems(colors.corner(6.)))
            .active(|row| row.bg(rgba(colors.hover_overlay)))
            .text_size(chrome_rems(ROW_TEXT))
            .font_weight(FontWeight::SEMIBOLD)
            .child(label)
            .when_some(state, |row, state| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(chrome_rems(NOTE_TEXT))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(colors.muted))
                        .child(state),
                )
            })
            .when(editor.is_none(), |row| {
                row.on_click(cx.listener(move |this, _, window, cx| {
                    this.show_compact_screen(open.clone(), window, cx)
                }))
            })
            .child(
                self.touch_button(
                    SharedString::from(format!("compact-screen-menu-{key}")),
                    IconName::Ellipsis,
                    "Screen actions",
                )
                .debug_selector({
                    let key = key.clone();
                    move || format!("compact-screen-menu-{key}")
                })
                .on_click(cx.listener(
                    move |this, event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_screen_menu(&menu, event.position(), window, cx)
                    },
                )),
            );
        let mut block = div().flex().flex_col().child(row);
        let Some((source, screen)) =
            source.and_then(|source| Some((source, source.screen(key.screen_id())?.snapshot()?)))
        else {
            return block;
        };
        let focused = source
            .screen(key.screen_id())
            .and_then(ScreenModel::focused_pane)
            .filter(|_| shown);
        let numbers = namesakes(screen);
        for pane in drawer_pane_groups(screen).into_iter().flatten() {
            let Some((_, info)) = screen.panes.iter().find(|(id, _)| id.as_str() == pane) else {
                continue;
            };
            block = block.child(self.render_compact_pane_row(
                &source.pane_key(pane),
                &key,
                (info.title.as_deref(), numbers.get(pane).copied()),
                info.viewer.is_some(),
                focused == Some(pane),
                cx,
            ));
        }
        block
    }

    fn render_compact_pane_row(
        &self,
        pane: &PaneKey,
        screen: &ScreenKey,
        (title, number): (Option<&str>, Option<usize>),
        viewer: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = &self.appearance;
        let ready = self.execution_token(pane.source_id()).is_some();
        let title = title.map_or_else(|| "Terminal".into(), hosts::display);
        let (icon, label) = split_title_icon(&title);
        let mark = if viewer && !self.is_unsaved(pane) {
            Icon::new(IconName::FileText).into_any_element()
        } else {
            self.render_tab_mark(pane, icon, cx)
                .unwrap_or_else(|| Icon::new(IconName::Terminal).into_any_element())
        };
        let unread = self.notifications.severity(pane);
        let (screen, id) = (screen.clone(), pane.pane_id().to_owned());
        let selector = format!("compact-pane-{id}");
        let text = if focused {
            colors.active_text
        } else {
            colors.secondary
        };
        div()
            .id(SharedString::from(format!("compact-pane-{pane}")))
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .gap(chrome_rems(8.))
            .min_h(chrome_rems(TOUCH))
            .pl(chrome_rems(20.))
            .pr(chrome_rems(12.))
            .rounded(chrome_rems(colors.corner(6.)))
            .text_size(chrome_rems(ROW_TEXT))
            .text_color(rgb(text))
            .when(focused, |row| row.bg(rgb(colors.active)))
            .when(!focused, |row| {
                row.active(|row| row.bg(rgba(colors.hover_overlay)))
            })
            .child(
                div()
                    .flex_none()
                    .w(chrome_rems(MARK_SLOT))
                    .flex()
                    .justify_center()
                    .child(mark),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(chrome_rems(6.))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(label.to_owned()),
                            )
                            .when_some(number, |line, number| {
                                line.child(
                                    div()
                                        .flex_none()
                                        .text_size(chrome_rems(NOTE_TEXT))
                                        .text_color(rgb(colors.muted))
                                        .child(format!("#{number}")),
                                )
                            }),
                    )
                    .when(viewer, |column| {
                        column.child(
                            div()
                                .text_size(chrome_rems(NOTE_TEXT))
                                .text_color(rgb(colors.muted))
                                .child("Needs a wider window"),
                        )
                    }),
            )
            .when_some(unread, |row, severity| {
                row.child(
                    div()
                        .flex_none()
                        .size(chrome_rems(DOT))
                        .rounded_full()
                        .bg(unread::severity_color(severity, cx)),
                )
            })
            .when(viewer || !ready, |row| row.opacity(0.6))
            .when(!viewer && ready, |row| {
                row.on_click(cx.listener(move |this, _, window, cx| {
                    this.show_compact_pane(screen.clone(), id.clone(), window, cx)
                }))
            })
    }

    /// The shown pane: its terminal or its agent's chat.
    fn render_compact_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let body = div().flex_1().min_h_0().min_w_0().overflow_hidden();
        let Some(model) = self.selected_model() else {
            let ready = self.model.as_ref().is_some_and(|window| {
                window.opened().is_empty() && window.local_source().catalog_initialized()
            });
            return if ready {
                self.render_no_screens_page(cx).into_any_element()
            } else {
                self.render_startup_page(cx).into_any_element()
            };
        };
        if model.screens().is_empty() {
            return self.render_no_screens_page(cx).into_any_element();
        }
        let Some(pane) = model.snapshot().and(model.focused_pane()) else {
            let text = if model.snapshot().is_some() {
                "No terminals in this Screen"
            } else {
                "Loading Screen…"
            };
            return self.compact_note(body, text);
        };
        if let Some(view) = self.panes.get(&model.pane_key(pane)) {
            return match view.agent.as_ref().filter(|_| view.show_agent) {
                Some(panel) => body.child(panel.clone()),
                None => body.child(view.terminal.read(cx).surface()),
            }
            .into_any_element();
        }
        if self.is_viewer_pane(pane) {
            return self.compact_note(body, "This document needs a wider window.");
        }
        match self.missing_terminal(pane) {
            Some(text) => self.compact_note(body, text),
            None => body
                .relative()
                .child(working::Wait(OPENING.into()))
                .into_any_element(),
        }
    }

    fn compact_note(&self, body: Div, text: impl Into<SharedString>) -> AnyElement {
        body.flex()
            .items_center()
            .justify_center()
            .p_4()
            .text_center()
            .text_color(rgb(self.appearance.muted))
            .child(text.into())
            .into_any_element()
    }

    pub(super) fn render_compact(
        &mut self,
        messages: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = self.compact_page();
        let templates = self.template_overlay(window, cx);
        let content = match page {
            Page::Settings => self.settings.clone().into_any_element(),
            Page::Hosts => self.render_hosts(window, cx),
            Page::Templates => templates.unwrap_or_else(|| div().into_any_element()),
            Page::List => self.render_compact_list(cx),
            Page::Pane => self.render_compact_pane(cx),
        };
        let state = self.shown_screen_message().filter(|_| page == Page::Pane);
        div()
            .id("workspace-root")
            .debug_selector(|| "compact-layout".into())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(self.appearance.surface_bg())
            .track_focus(&self.focus)
            .text_color(rgb(self.appearance.text))
            .font(font(self.appearance.font_family.clone()))
            .text_size(chrome_rems(self.appearance.font_size))
            .capture_key_down(cx.listener(Self::key))
            // The user's own interaction, for the servers' PTY size policy.
            .capture_key_down(cx.listener(|this, _: &KeyDownEvent, _, _| this.user_acted()))
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, _| this.user_acted()))
            .when(
                page != Page::Pane || !crate::device::cramped(window),
                |view| view.child(self.render_compact_header(page, cx)),
            )
            .when_some(state, |view, state| {
                view.child(
                    div()
                        .flex_none()
                        .px_4()
                        .py_2()
                        .bg(cx.theme().muted)
                        .text_color(cx.theme().foreground)
                        .child(state),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(content),
            )
            .when(!messages.is_empty(), |view| {
                view.child(
                    div()
                        .id("workspace-status")
                        .flex_none()
                        .px_3()
                        .py_1()
                        .text_size(chrome_rems(NOTE_TEXT))
                        .text_color(rgb(self.appearance.secondary))
                        .children(messages),
                )
            })
            .children(self.render_viewer_picture(window, cx))
            .children(self.render_terminal_menu(window, cx))
            .children(self.render_file_notices(cx))
            .children(self.render_drawer_popover(window, cx))
            .children(self.render_palette(cx))
            .into_any_element()
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod tests;
