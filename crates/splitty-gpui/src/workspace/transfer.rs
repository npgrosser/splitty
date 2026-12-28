//! The captured tab's context menu: Close actions over its tab group, its
//! working directory and moving it, or its whole group, to another Screen.
//! Entries, order and keyboard behavior follow the web client's tab menu;
//! the group entry is the native app's own.
use super::*;
use gpui_kit::base::DeferredPopover;
use splitty_client_core::native_workspace::{
    local_editor_uri, remote_editor_uri, HandoffEditor, PathKind,
};

#[cfg(all(test, feature = "ui-test-support"))]
mod view_tests;

/// A main-menu entry, in the web client's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabMenuAction {
    Close,
    CloseOthers,
    CloseRight,
    Minimize,
    CopyDirectory,
    CopySshPath,
    MoveToScreen,
    MoveGroupToScreen,
}

impl TabMenuAction {
    /// The suffix of the entry's element id and test selector.
    fn key(self) -> &'static str {
        match self {
            Self::Close => "close",
            Self::CloseOthers => "close-others",
            Self::CloseRight => "close-right",
            Self::Minimize => "minimize",
            Self::CopyDirectory => "copy-cwd",
            Self::CopySshPath => "copy-ssh",
            Self::MoveToScreen => "move",
            Self::MoveGroupToScreen => "move-group",
        }
    }

    /// Whether the entry opens the Screen submenu, and for the whole group.
    fn transfer(self) -> Option<bool> {
        match self {
            Self::MoveToScreen => Some(false),
            Self::MoveGroupToScreen => Some(true),
            _ => None,
        }
    }

    fn for_transfer(group: bool) -> Self {
        if group {
            Self::MoveGroupToScreen
        } else {
            Self::MoveToScreen
        }
    }
}

struct TabMenuRow {
    action: TabMenuAction,
    label: &'static str,
    detail: Option<SharedString>,
    enabled: bool,
    separator_before: bool,
}

/// A "Move to Screen" destination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TransferChoice {
    Existing(String),
    New,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EditorChoice {
    VsCode,
    Zed,
    Sftp,
}

impl EditorChoice {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::VsCode => "VS Code",
            Self::Zed => "Zed",
            Self::Sftp => "SFTP Client",
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::VsCode => "vscode",
            Self::Zed => "zed",
            Self::Sftp => "sftp",
        }
    }

    fn handoff(self) -> HandoffEditor {
        match self {
            Self::VsCode => HandoffEditor::VsCode,
            Self::Zed => HandoffEditor::Zed,
            Self::Sftp => HandoffEditor::Sftp,
        }
    }
}

#[derive(Default)]
pub(super) struct EditorSubmenu {
    pub(super) focused: Option<EditorChoice>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabCloseScope {
    Others,
    Right,
}

/// The open "Move to Screen" or "Move Group to Screen" submenu.
#[derive(Default)]
pub(super) struct TransferMenu {
    /// The submenu of the group entry: its choice moves the whole group.
    pub(super) group: bool,
    /// The keyboard focus once it moved into the submenu; the parent row keeps
    /// it otherwise.
    pub(super) focused: Option<TransferChoice>,
    pub(super) scroll: ScrollHandle,
}

pub(super) struct TabContextMenu {
    pub(super) source: PaneActionTarget,
    /// The pointer position that opened the menu, in window coordinates.
    position: Point<Pixels>,
    /// The keyboard focus among the main entries. As in the web client it
    /// starts on the first enabled entry and is shown only once the keyboard
    /// moves it.
    selected: Option<TabMenuAction>,
    focus_visible: bool,
    transfer: Option<TransferMenu>,
    scroll: ScrollHandle,
    panel_bounds: menu_style::PlacedBounds,
    move_row_bounds: menu_style::PlacedBounds,
    move_group_row_bounds: menu_style::PlacedBounds,
    /// Popup-aware interactions elsewhere step aside while the menu is open.
    _open: DeferredPopover,
    /// Kit's root binds Tab to focus traversal ahead of raw key handlers;
    /// while the menu is open, Tab closes it instead, as in the web client.
    _tab_closes: Subscription,
}

impl TabContextMenu {
    /// Whether the submenu of `action` is the open one.
    fn transfer_open_for(&self, action: TabMenuAction) -> bool {
        action
            .transfer()
            .is_some_and(|group| self.transfer.as_ref().is_some_and(|t| t.group == group))
    }

    /// Whether the keyboard is in the open Move to Screen submenu.
    pub(super) fn keyboard_in_transfer(&self) -> bool {
        self.transfer
            .as_ref()
            .is_some_and(|transfer| transfer.focused.is_some())
    }
}

fn tab_context_matches(
    model: &SourceWorkspace,
    source: SourceToken,
    screen: &ScreenKey,
    pane: &str,
) -> bool {
    model.source_token() == source
        && model.shown_screen_id() == Some(screen.screen_id())
        && model.screen_key(screen.screen_id()) == *screen
        && model.screen_for(pane) == Some(screen.screen_id())
}

/// The tabs of the canonical group holding `pane`, in tab order, without
/// others that are put aside alone: what is done to the tabs beside `pane` is
/// not meant for one that nobody sees there.
fn tab_group<'a>(model: &'a SourceWorkspace, pane: &str) -> Option<Vec<&'a str>> {
    fn slot_tabs<'a>(node: &'a LayoutNode, pane: &str) -> Option<Vec<&'a str>> {
        match node {
            LayoutNode::Slot { pane_ids, .. } => pane_ids
                .iter()
                .any(|id| id.as_str() == pane)
                .then(|| pane_ids.iter().map(|id| id.as_str()).collect()),
            LayoutNode::Split { children, .. } => {
                children.iter().find_map(|child| slot_tabs(child, pane))
            }
        }
    }
    let screen = model.snapshot()?;
    std::iter::once(&screen.root)
        .chain(screen.floating.iter().map(|entry| &entry.root))
        .find_map(|root| slot_tabs(root, pane))
        .map(|mut tabs| {
            let shown = model.shown();
            let is_alone = |tab: &str| shown.is_some_and(|it| it.is_minimized_alone(tab));
            tabs.retain(|tab| *tab == pane || !is_alone(tab));
            tabs
        })
}

/// The longest working directory the menu copies.
const MAX_CWD_BYTES: usize = 4096;
/// The longest detail text, in characters, as in the web client.
const MAX_DETAIL_CHARS: usize = 120;

/// The working directory the service last reported for the pane's session
/// (or, before that, its pane), when it is plain text that is safe to paste.
pub(super) fn pane_cwd(model: &SourceWorkspace, pane: &str) -> Option<String> {
    let screen = model.snapshot()?;
    let (_, state) = screen.panes.iter().find(|(id, _)| id.as_str() == pane)?;
    state
        .session_id
        .as_ref()
        .and_then(|session| screen.sessions.get(session))
        .and_then(|session| session.cwd.as_deref())
        .filter(|cwd| !cwd.is_empty())
        .or(state.cwd.as_deref())
        .filter(|cwd| {
            !cwd.is_empty() && cwd.len() <= MAX_CWD_BYTES && !cwd.chars().any(char::is_control)
        })
        .map(str::to_owned)
}

/// A remote folder as scp, rsync and sshfs take it: `target:/path`, or
/// `ssh://target/path` when the target carries a port or an IPv6 literal.
pub(super) fn ssh_path(target: &str, cwd: &str) -> Option<String> {
    if target.is_empty()
        || !cwd.starts_with('/')
        || target.chars().chain(cwd.chars()).any(char::is_control)
    {
        return None;
    }
    let port = target
        .rsplit_once(':')
        .is_some_and(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
    Some(if port || target.contains('[') {
        format!("ssh://{target}{cwd}")
    } else {
        format!("{target}:{cwd}")
    })
}

/// The URI that hands `path`, a file or a folder, to `choice`: on the host
/// the window reaches as `remote_target`, else on this computer or the WSL
/// distribution of the local backend. The error says why there is none.
pub(super) fn editor_uri(
    choice: EditorChoice,
    remote_target: Option<&str>,
    path: &str,
    kind: PathKind,
) -> Result<String, String> {
    match remote_target {
        Some(target) => remote_editor_uri(target, path, choice.handoff(), kind),
        None => local_editor_uri(path, crate::startup::wsl_distro(), choice.handoff(), kind),
    }
}

/// Untrusted text as one bounded display line.
pub(super) fn detail_line(text: &str) -> SharedString {
    hosts::display(&text.chars().take(MAX_DETAIL_CHARS).collect::<String>()).into()
}

/// The tab's label as its tab bar shows it.
fn tab_title(model: &SourceWorkspace, pane: &str, index: usize) -> String {
    model
        .snapshot()
        .and_then(|screen| screen.panes.iter().find(|(id, _)| id.as_str() == pane))
        .and_then(|(_, pane)| pane.title.as_deref())
        .filter(|title| !title.is_empty())
        .map(hosts::display)
        .unwrap_or_else(|| {
            let number = model.tab_number(pane).unwrap_or(index + 1);
            format!("Terminal {number}")
        })
}

/// The next keyboard focus among `items`: arrows wrap, Home and End jump.
pub(super) fn step<T: Clone + PartialEq>(items: &[T], current: Option<&T>, key: &str) -> Option<T> {
    let last = items.len().checked_sub(1)?;
    let index = current.and_then(|current| items.iter().position(|item| item == current));
    let next = match key {
        "home" => 0,
        "end" => last,
        "down" => index.map_or(0, |index| if index == last { 0 } else { index + 1 }),
        "up" => index.map_or(last, |index| index.checked_sub(1).unwrap_or(last)),
        _ => return current.cloned(),
    };
    items.get(next).cloned()
}

impl Workspace {
    pub(super) fn open_tab_context_menu_captured(
        &mut self,
        source: SourceToken,
        screen: &ScreenKey,
        pane: &str,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .selected_model()
            .is_some_and(|model| tab_context_matches(model, source, screen, pane))
        {
            return;
        }
        if self.rename.is_some()
            || self
                .pending_close
                .as_ref()
                .is_some_and(|pending| pending.prompting)
        {
            return;
        }
        let Some(model) = self.selected_model() else {
            return;
        };
        match model.capture_pane_action(pane) {
            Ok(source) => {
                self.profile_picker = None;
                let owner = cx.entity().downgrade();
                let menu_window = window.window_handle();
                let tab_closes = cx.intercept_keystrokes(move |event, window, cx| {
                    if window.window_handle() == menu_window && event.keystroke.key == "tab" {
                        cx.stop_propagation();
                        let _ = owner.update(cx, |this, cx| {
                            this.dismiss_tab_context_menu(window, cx);
                        });
                    }
                });
                let mut menu = TabContextMenu {
                    source,
                    position,
                    selected: None,
                    focus_visible: false,
                    transfer: None,
                    scroll: ScrollHandle::new(),
                    panel_bounds: Rc::default(),
                    move_row_bounds: Rc::default(),
                    move_group_row_bounds: Rc::default(),
                    _open: GlobalState::register_deferred_popover(cx),
                    _tab_closes: tab_closes,
                };
                menu.selected = self
                    .tab_menu_rows(&menu)
                    .iter()
                    .find(|row| row.enabled)
                    .map(|row| row.action);
                self.tab_context_menu = Some(menu);
                // Keys reach the workspace's handler while the terminal is
                // not focused; closing returns focus to the terminal.
                self.focus.focus(window, cx);
            }
            Err(error) => self.status = format!("Tab action unavailable: {error}"),
        }
        cx.notify();
    }

    fn dismiss_tab_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_context_menu.take().is_some() {
            self.focus_current(window, cx);
            cx.notify();
        }
    }

    fn tab_menu_can_transfer(&self, menu: &TabContextMenu) -> bool {
        self.selected_model()
            .is_some_and(|model| model.can_transfer_pane(&menu.source))
    }

    /// The tab's group has more tabs than this one and may move as a whole.
    /// Whether its server takes the move is the command layer's to say.
    fn tab_menu_can_transfer_group(&self, menu: &TabContextMenu) -> bool {
        self.selected_model().is_some_and(|model| {
            model
                .capture_group_action(&menu.source.pane_id)
                .is_ok_and(|group| group.tab_count() > 1)
        })
    }

    /// The SSH target of the captured tab's remote source.
    fn tab_menu_remote_target(&self, menu: &TabContextMenu) -> Option<&str> {
        self.model
            .as_ref()?
            .source_target(menu.source.source_token().source_id())
    }

    fn tab_menu_rows(&self, menu: &TabContextMenu) -> Vec<TabMenuRow> {
        let Some(model) = self.selected_model() else {
            return Vec::new();
        };
        let pane = menu.source.pane_id.as_str();
        let group = tab_group(model, pane).unwrap_or_default();
        let index = group.iter().position(|tab| *tab == pane);
        let row = |action, label, enabled| TabMenuRow {
            action,
            label,
            detail: None,
            enabled,
            separator_before: false,
        };
        let mut rows = vec![
            row(TabMenuAction::Close, "Close Tab", true),
            row(
                TabMenuAction::CloseOthers,
                "Close Other Tabs",
                group.len() > 1,
            ),
            row(
                TabMenuAction::CloseRight,
                "Close Tabs to the Right",
                index.is_some_and(|index| index + 1 < group.len()),
            ),
            row(
                TabMenuAction::Minimize,
                "Minimize Tab",
                model
                    .slot_for(pane)
                    .is_some_and(|slot| model.can_minimize_tab(slot, pane)),
            ),
        ];
        if let Some(cwd) = pane_cwd(model, pane) {
            rows.push(TabMenuRow {
                separator_before: true,
                ..row(TabMenuAction::CopyDirectory, "Copy Working Directory", true)
            });
            if let Some(path) = self
                .tab_menu_remote_target(menu)
                .and_then(|target| ssh_path(target, &cwd))
            {
                rows.push(TabMenuRow {
                    detail: Some(detail_line(&path)),
                    ..row(TabMenuAction::CopySshPath, "Copy SSH Path", true)
                });
            }
        }
        let single = self.tab_menu_can_transfer(menu);
        if single {
            rows.push(TabMenuRow {
                separator_before: true,
                ..row(TabMenuAction::MoveToScreen, "Move to Screen", true)
            });
        }
        if self.tab_menu_can_transfer_group(menu) {
            rows.push(TabMenuRow {
                separator_before: !single,
                ..row(
                    TabMenuAction::MoveGroupToScreen,
                    "Move Group to Screen",
                    true,
                )
            });
        }
        rows
    }

    fn tab_menu_enabled(&self, menu: &TabContextMenu) -> Vec<TabMenuAction> {
        self.tab_menu_rows(menu)
            .into_iter()
            .filter(|row| row.enabled)
            .map(|row| row.action)
            .collect()
    }

    /// The other Screens of the tab's source by name, then a new one.
    fn tab_menu_transfer_choices(&self, menu: &TabContextMenu) -> Vec<(TransferChoice, String)> {
        let mut choices: Vec<_> = self
            .selected_model()
            .map(|model| {
                model
                    .screens()
                    .iter()
                    .filter(|screen| screen.id.as_str() != menu.source.screen_id)
                    .map(|screen| {
                        (
                            TransferChoice::Existing(screen.id.to_string()),
                            screen.name.clone().unwrap_or_else(|| "Screen".to_owned()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let busy = self.pending_transfer.is_some()
            || self
                .selected_model()
                .is_some_and(|model| model.transfer_pending() || model.routes_reconciling());
        choices.push((
            TransferChoice::New,
            if busy {
                "Move in progress"
            } else {
                "New Screen"
            }
            .to_owned(),
        ));
        choices
    }

    /// Scrolls a long panel to keep the keyboard focus in view; separators are
    /// children too.
    fn reveal_tab_menu_focus(&self) {
        let Some(menu) = self.tab_context_menu.as_ref() else {
            return;
        };
        if let Some(transfer) = &menu.transfer {
            if let Some(focused) = &transfer.focused {
                let choices = self.tab_menu_transfer_choices(menu);
                if let Some(index) = choices.iter().position(|(choice, _)| choice == focused) {
                    let separator =
                        usize::from(*focused == TransferChoice::New && choices.len() > 1);
                    transfer.scroll.scroll_to_item(index + separator);
                }
                return;
            }
        }
        let rows = self.tab_menu_rows(menu);
        if let Some(index) = rows
            .iter()
            .position(|row| Some(row.action) == menu.selected)
        {
            let separators = rows[..=index]
                .iter()
                .filter(|row| row.separator_before)
                .count();
            menu.scroll.scroll_to_item(index + separators);
        }
    }

    pub(super) fn tab_context_menu_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let Some(menu) = self.tab_context_menu.as_ref() else {
            return;
        };
        let in_transfer = menu.keyboard_in_transfer();
        let key = key.key.to_ascii_lowercase();
        match key.as_str() {
            "tab" => self.dismiss_tab_context_menu(window, cx),
            "escape" | "left" if in_transfer => self.leave_transfer_menu(cx),
            "escape" => self.dismiss_tab_context_menu(window, cx),
            "right"
                if !in_transfer
                    && menu.selected.is_some_and(|action| {
                        action.transfer().is_some() && self.tab_menu_enabled(menu).contains(&action)
                    }) =>
            {
                self.enter_transfer_menu(cx)
            }
            "up" | "down" | "home" | "end" => {
                if in_transfer {
                    let choices: Vec<_> = self
                        .tab_menu_transfer_choices(menu)
                        .into_iter()
                        .map(|(choice, _)| choice)
                        .collect();
                    let menu = self.tab_context_menu.as_mut().expect("open menu");
                    let transfer = menu.transfer.as_mut().expect("open submenu");
                    transfer.focused = step(&choices, transfer.focused.as_ref(), &key);
                    menu.focus_visible = true;
                } else {
                    let enabled = self.tab_menu_enabled(menu);
                    let menu = self.tab_context_menu.as_mut().expect("open menu");
                    menu.selected = step(&enabled, menu.selected.as_ref(), &key);
                    menu.focus_visible = true;
                    if !menu
                        .selected
                        .is_some_and(|action| menu.transfer_open_for(action))
                    {
                        menu.transfer = None;
                    }
                }
                self.reveal_tab_menu_focus();
                cx.notify();
            }
            "enter" | "return" | "space" => {
                let pane = menu.source.pane_id.clone();
                if in_transfer {
                    let choice = menu
                        .transfer
                        .as_ref()
                        .and_then(|transfer| transfer.focused.clone());
                    if let Some(choice) = choice.filter(|choice| {
                        self.tab_menu_transfer_choices(menu)
                            .iter()
                            .any(|(current, _)| current == choice)
                    }) {
                        let existing = match choice {
                            TransferChoice::Existing(screen) => Some(screen),
                            TransferChoice::New => None,
                        };
                        self.choose_transfer(&pane, existing.as_deref(), window, cx);
                    }
                } else if let Some(action) = menu
                    .selected
                    .filter(|action| self.tab_menu_enabled(menu).contains(action))
                {
                    self.choose_tab_menu_action(&pane, action, window, cx);
                }
            }
            _ => {}
        }
    }

    /// Opens the tab menu of `pane` at `position` with its Move to Screen
    /// submenu open and the keyboard focus on its first Screen.
    pub(super) fn open_tab_transfer_menu(
        &mut self,
        source: SourceToken,
        screen: &ScreenKey,
        pane: &str,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tab_context_menu_captured(source, screen, pane, position, window, cx);
        let Some(menu) = self.tab_context_menu.as_ref() else {
            return;
        };
        if !self
            .tab_menu_enabled(menu)
            .contains(&TabMenuAction::MoveToScreen)
        {
            self.dismiss_tab_context_menu(window, cx);
            self.status = "Move unavailable for this terminal".into();
            cx.notify();
            return;
        }
        if let Some(menu) = self.tab_context_menu.as_mut() {
            menu.selected = Some(TabMenuAction::MoveToScreen);
        }
        self.enter_transfer_menu(cx);
    }

    /// Opens the selected entry's submenu with the keyboard focus on its
    /// first entry.
    fn enter_transfer_menu(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.tab_context_menu.as_ref() else {
            return;
        };
        let Some(group) = menu.selected.and_then(TabMenuAction::transfer) else {
            return;
        };
        let first = self
            .tab_menu_transfer_choices(menu)
            .into_iter()
            .next()
            .map(|(choice, _)| choice);
        let menu = self.tab_context_menu.as_mut().expect("open menu");
        if !menu.transfer.as_ref().is_some_and(|t| t.group == group) {
            menu.transfer = Some(TransferMenu {
                group,
                ..TransferMenu::default()
            });
        }
        menu.transfer.as_mut().expect("open submenu").focused = first;
        menu.focus_visible = true;
        self.reveal_tab_menu_focus();
        cx.notify();
    }

    /// Closes the submenu and returns the keyboard focus to its row.
    fn leave_transfer_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.tab_context_menu.as_mut() {
            let group = menu.transfer.take().is_some_and(|transfer| transfer.group);
            menu.selected = Some(TabMenuAction::for_transfer(group));
            menu.focus_visible = true;
            cx.notify();
        }
    }

    /// Pointer movement onto a main row opens the submenu of a row that has
    /// one and closes it on any other row; the keyboard focus stays put.
    fn tab_menu_hover(&mut self, action: Option<TabMenuAction>, cx: &mut Context<Self>) {
        let Some(menu) = self.tab_context_menu.as_mut() else {
            return;
        };
        if let Some(group) = action.and_then(TabMenuAction::transfer) {
            if !menu.transfer.as_ref().is_some_and(|t| t.group == group) {
                menu.transfer = Some(TransferMenu {
                    group,
                    ..TransferMenu::default()
                });
                cx.notify();
            }
        } else if menu.transfer.take().is_some() {
            cx.notify();
        }
    }

    fn tab_menu_click(
        &mut self,
        action: TabMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.tab_context_menu.as_mut() else {
            return;
        };
        menu.selected = Some(action);
        menu.focus_visible = false;
        let pane = menu.source.pane_id.clone();
        let enabled = self
            .tab_context_menu
            .as_ref()
            .is_some_and(|menu| self.tab_menu_enabled(menu).contains(&action));
        if enabled {
            self.choose_tab_menu_action(&pane, action, window, cx);
        }
    }

    fn choose_tab_menu_action(
        &mut self,
        pane: &str,
        action: TabMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            TabMenuAction::Close => self.choose_close_tab(pane, window, cx),
            TabMenuAction::CloseOthers => {
                self.choose_close_tabs(pane, TabCloseScope::Others, window, cx)
            }
            TabMenuAction::CloseRight => {
                self.choose_close_tabs(pane, TabCloseScope::Right, window, cx)
            }
            TabMenuAction::Minimize => {
                let menu = self.take_tab_menu(pane, window, cx);
                let slot = menu.and_then(|menu| {
                    let model = self.selected_model()?;
                    model.validate_pane_action(&menu.source).ok()?;
                    model.slot_for(pane).map(str::to_owned)
                });
                if let Some(slot) = slot {
                    self.put_aside(&slot, pane, true, window, cx);
                }
            }
            TabMenuAction::CopyDirectory | TabMenuAction::CopySshPath => {
                self.choose_copy(pane, action, window, cx)
            }
            TabMenuAction::MoveToScreen | TabMenuAction::MoveGroupToScreen => {
                let group = action == TabMenuAction::MoveGroupToScreen;
                if let Some(menu) = self.tab_context_menu.as_mut() {
                    if !menu.transfer.as_ref().is_some_and(|t| t.group == group) {
                        menu.transfer = Some(TransferMenu {
                            group,
                            ..TransferMenu::default()
                        });
                    }
                    cx.notify();
                }
            }
        }
    }

    /// Takes the open menu when it belongs to `pane` and returns focus to the
    /// terminal; the chosen action continues from the captured target.
    fn take_tab_menu(
        &mut self,
        pane: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabContextMenu> {
        let menu = self.tab_context_menu.take()?;
        if menu.source.pane_id != pane {
            self.tab_context_menu = Some(menu);
            return None;
        }
        self.focus_current(window, cx);
        cx.notify();
        Some(menu)
    }

    fn choose_close_tab(&mut self, pane: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.take_tab_menu(pane, window, cx) else {
            return;
        };
        let Some(model) = self.selected_model() else {
            return;
        };
        if let Err(error) = model.validate_pane_action(&menu.source) {
            self.status = format!("Tab changed: {error}");
            cx.notify();
            return;
        }
        self.request_close_captured(
            menu.source.source_token(),
            CloseTarget::Pane {
                screen: menu.source.screen_id,
                pane: menu.source.pane_id,
            },
            window,
            cx,
        );
    }

    /// Closes the other tabs of the captured tab's group, or those right of
    /// it, through one assessed and, where needed, confirmed close.
    fn choose_close_tabs(
        &mut self,
        pane: &str,
        scope: TabCloseScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.take_tab_menu(pane, window, cx) else {
            return;
        };
        self.close_tabs_captured(menu.source, scope, window, cx);
    }

    /// Closes the other tabs of `source`'s group, as the tab menu's entry
    /// does.
    pub(super) fn close_other_tabs_captured(
        &mut self,
        source: PaneActionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_tabs_captured(source, TabCloseScope::Others, window, cx);
    }

    fn close_tabs_captured(
        &mut self,
        source: PaneActionTarget,
        scope: TabCloseScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self.selected_model() else {
            return;
        };
        if let Err(error) = model.validate_pane_action(&source) {
            self.status = format!("Tab changed: {error}");
            cx.notify();
            return;
        }
        let pane = source.pane_id.as_str();
        let group = tab_group(model, pane).unwrap_or_default();
        let Some(index) = group.iter().position(|tab| *tab == pane) else {
            return;
        };
        let closing: Vec<String> = match scope {
            TabCloseScope::Others => group
                .iter()
                .filter(|tab| **tab != pane)
                .map(|tab| (*tab).to_owned())
                .collect(),
            TabCloseScope::Right => group[index + 1..]
                .iter()
                .map(|tab| (*tab).to_owned())
                .collect(),
        };
        let titles = closing
            .iter()
            .map(|tab| {
                let index = group.iter().position(|current| current == tab).unwrap_or(0);
                (tab.clone(), tab_title(model, tab, index))
            })
            .collect::<HashMap<_, _>>();
        // Right to left, as the web client closes them.
        let closing: Vec<_> = closing.into_iter().rev().collect();
        self.request_close_tabs_captured(
            source.source_token(),
            &source.screen_id,
            closing,
            &titles,
            window,
            cx,
        );
    }

    fn choose_copy(
        &mut self,
        pane: &str,
        action: TabMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.take_tab_menu(pane, window, cx) else {
            return;
        };
        let Some(model) = self.selected_model() else {
            return;
        };
        if let Err(error) = model.validate_pane_action(&menu.source) {
            self.status = format!("Tab changed: {error}");
            cx.notify();
            return;
        }
        let cwd = pane_cwd(model, pane);
        let text = match action {
            TabMenuAction::CopyDirectory => cwd,
            TabMenuAction::CopySshPath => self
                .tab_menu_remote_target(&menu)
                .zip(cwd)
                .and_then(|(target, cwd)| ssh_path(target, &cwd)),
            _ => None,
        };
        match text {
            Some(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            None => self.status = "The working directory is no longer known".into(),
        }
        cx.notify();
    }

    fn choose_transfer(
        &mut self,
        pane: &str,
        existing: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.take_tab_menu(pane, window, cx) else {
            return;
        };
        if menu
            .transfer
            .as_ref()
            .is_some_and(|transfer| transfer.group)
        {
            self.choose_group_transfer_captured(menu.source, existing, cx);
        } else {
            self.choose_transfer_captured(menu.source, existing, cx);
        }
    }

    /// Sends the group of the captured tab to `existing`, or to a new Screen.
    /// The command layer refuses it, with its own message, where the server
    /// cannot take it.
    pub(super) fn choose_group_transfer_captured(
        &mut self,
        source: PaneActionTarget,
        existing: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self.selected_model() else {
            return;
        };
        let group = match model.capture_group_action(&source.pane_id) {
            Ok(group) if group.shown.screen_id == source.screen_id => group,
            Ok(_) => {
                self.status = "Move target changed; open the menu again".into();
                cx.notify();
                return;
            }
            Err(error) => {
                self.status = format!("Move target changed: {error}");
                cx.notify();
                return;
            }
        };
        let Some(target) = self.transfer_target(&source, existing, cx) else {
            return;
        };
        let request_id = Uuid::new_v4();
        let source_token = source.source_token();
        match self.commands.try_send(WorkerCommand::new(
            source_token,
            Command::TransferGroup {
                request_id,
                source: group,
                target,
            },
        )) {
            Ok(()) => {
                self.pending_transfer = Some(PendingTransfer {
                    source: source_token,
                    request_id,
                    group: true,
                });
            }
            Err(error) => self.status = format!("Move not sent: {error}"),
        }
        cx.notify();
    }

    /// The destination of a move from `source`'s Screen, or none, with the
    /// reason as status, while a move is being verified or the chosen
    /// Screen is gone.
    fn transfer_target(
        &mut self,
        source: &PaneActionTarget,
        existing: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<ScreenTransferTarget> {
        let model = self.selected_model()?;
        if model.transfer_pending() || model.routes_reconciling() || self.pending_transfer.is_some()
        {
            self.status = "Screen move is still being verified".into();
            cx.notify();
            return None;
        }
        if let Some(screen_id) = existing {
            if screen_id == source.screen_id
                || !model
                    .screens()
                    .iter()
                    .any(|screen| screen.id.as_str() == screen_id)
            {
                self.status = "Move destination changed; open the menu again".into();
                cx.notify();
                return None;
            }
            Some(ScreenTransferTarget::Existing {
                screen: model.screen_key(screen_id),
            })
        } else {
            Some(ScreenTransferTarget::New {
                screen_id: Uuid::new_v4().to_string(),
            })
        }
    }

    pub(super) fn choose_transfer_captured(
        &mut self,
        source: PaneActionTarget,
        existing: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self.selected_model() else {
            return;
        };
        if let Err(error) = model.validate_pane_action(&source) {
            self.status = format!("Move target changed: {error}");
            cx.notify();
            return;
        }
        if !model.can_transfer_pane(&source) {
            self.status = "Move unavailable for this terminal".into();
            cx.notify();
            return;
        }
        let Some(target) = self.transfer_target(&source, existing, cx) else {
            return;
        };
        let request_id = Uuid::new_v4();
        let source_token = source.source_token();
        match self.commands.try_send(WorkerCommand::new(
            source_token,
            Command::TransferPane {
                request_id,
                source,
                target,
            },
        )) {
            Ok(()) => {
                self.pending_transfer = Some(PendingTransfer {
                    source: source_token,
                    request_id,
                    group: false,
                });
            }
            Err(error) => self.status = format!("Move not sent: {error}"),
        }
        cx.notify();
    }

    /// The open menu as a window overlay: a backdrop that closes it on any
    /// outside press, the panel at the pointer and the open submenu.
    pub(super) fn render_tab_context_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.tab_context_menu.as_ref()?;
        if !self
            .selected_model()
            .is_some_and(|model| model.validate_pane_action(&menu.source).is_ok())
        {
            return None;
        }
        let colors = &self.appearance;
        let pane = menu.source.pane_id.clone();
        let viewport = window.viewport_size();
        let max_height = menu_style::panel_max_height(window);
        let keyboard_in_transfer = menu.keyboard_in_transfer();
        let mut panel = menu_style::scrolling_panel(colors)
            .id(SharedString::from(format!("tab-context-items-{pane}")))
            .debug_selector(|| "tab-context-menu".into())
            .max_w(chrome_rems(300.))
            .max_h(max_height)
            .overflow_y_scroll()
            .track_scroll(&menu.scroll);
        for row in self.tab_menu_rows(menu) {
            if row.separator_before {
                panel = panel.child(menu_style::separator(colors));
            }
            let action = row.action;
            let id = SharedString::from(format!("tab-context-{}-{pane}", action.key()));
            let selector = format!("tab-context-{}", action.key());
            let expanded = menu.transfer_open_for(action);
            let focused =
                menu.focus_visible && !keyboard_in_transfer && menu.selected == Some(action);
            let label = menu_style::label(
                colors,
                row.label,
                row.detail,
                row.enabled && (focused || expanded),
            );
            let element = if row.enabled {
                menu_style::item(colors, focused || expanded, action == TabMenuAction::Close)
                    .id(id)
                    .debug_selector(move || selector)
                    .child(label)
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.tab_menu_hover(Some(action), cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.tab_menu_click(action, window, cx);
                    }))
                    .when(action.transfer().is_some(), |row| {
                        let bounds = if action == TabMenuAction::MoveGroupToScreen {
                            menu.move_group_row_bounds.clone()
                        } else {
                            menu.move_row_bounds.clone()
                        };
                        row.child(menu_style::meta().child(menu_style::chevron()))
                            .child(
                                canvas(move |row, _, _| bounds.set(Some(row)), |_, _, _, _| {})
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full(),
                            )
                    })
                    .into_any_element()
            } else {
                menu_style::disabled_item(colors)
                    .id(id)
                    .debug_selector(move || selector)
                    .child(label)
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.tab_menu_hover(None, cx);
                        }
                    }))
                    .into_any_element()
            };
            panel = panel.child(element);
        }
        let transfer = menu.transfer.as_ref().map(|transfer| {
            let choices = self.tab_menu_transfer_choices(menu);
            let separated = choices.len() > 1;
            let mut submenu = menu_style::scrolling_panel(colors)
                .id(SharedString::from(format!("tab-context-move-menu-{pane}")))
                .debug_selector(|| "tab-context-move-menu".into())
                .max_w(chrome_rems(300.))
                .max_h(max_height)
                .overflow_y_scroll()
                .track_scroll(&transfer.scroll);
            for (choice, label) in choices {
                if choice == TransferChoice::New && separated {
                    submenu = submenu.child(menu_style::separator(colors));
                }
                let focused = menu.focus_visible && transfer.focused.as_ref() == Some(&choice);
                let (id, selector, existing) = match choice {
                    TransferChoice::Existing(screen) => (
                        format!("transfer-existing-{pane}-{screen}"),
                        format!("tab-context-transfer-{screen}"),
                        Some(screen),
                    ),
                    TransferChoice::New => (
                        format!("transfer-new-{pane}"),
                        "tab-context-transfer-new".to_owned(),
                        None,
                    ),
                };
                let pane = pane.clone();
                submenu = submenu.child(
                    menu_style::item(colors, focused, false)
                        .id(SharedString::from(id))
                        .debug_selector(move || selector)
                        .child(menu_style::label(colors, label, None, focused))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.choose_transfer(&pane, existing.as_deref(), window, cx);
                        })),
                );
            }
            menu_style::placed(
                menu_style::Placement::Beside {
                    parent: menu.panel_bounds.clone(),
                    row: if transfer.group {
                        menu.move_group_row_bounds.clone()
                    } else {
                        menu.move_row_bounds.clone()
                    },
                },
                None,
                menu_style::framed(colors, submenu),
            )
        });
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("tab-context-backdrop")
                        .w(viewport.width)
                        .h(viewport.height)
                        .occlude()
                        .on_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.dismiss_tab_context_menu(window, cx);
                        }))
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(menu_style::placed(
                            menu_style::Placement::Pointer(menu.position),
                            Some(menu.panel_bounds.clone()),
                            menu_style::framed(colors, panel),
                        ))
                        .children(transfer),
                ),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod menu_tests {
    use super::{ssh_path, step};

    #[test]
    fn ssh_paths_follow_the_web_client_forms() {
        assert_eq!(
            ssh_path("demo@192.0.2.9", "/srv/app").as_deref(),
            Some("demo@192.0.2.9:/srv/app")
        );
        assert_eq!(
            ssh_path("devbox:2222", "/srv").as_deref(),
            Some("ssh://devbox:2222/srv")
        );
        assert_eq!(
            ssh_path("demo@[2001:db8::1]", "/srv").as_deref(),
            Some("ssh://demo@[2001:db8::1]/srv")
        );
        assert_eq!(ssh_path("devbox", "relative"), None);
        assert_eq!(ssh_path("", "/srv"), None);
        assert_eq!(ssh_path("devbox", "/srv\n; rm -rf /"), None);
    }

    #[test]
    fn keyboard_steps_wrap_and_jump() {
        let items = ["a", "b", "c"];
        assert_eq!(step(&items, Some(&"c"), "down"), Some("a"));
        assert_eq!(step(&items, Some(&"a"), "up"), Some("c"));
        assert_eq!(step(&items, Some(&"b"), "home"), Some("a"));
        assert_eq!(step(&items, Some(&"a"), "end"), Some("c"));
        assert_eq!(step(&items, None, "down"), Some("a"));
        assert_eq!(step(&items, Some(&"gone"), "up"), Some("c"));
        assert_eq!(step::<&str>(&[], None, "down"), None);
    }
}

#[cfg(all(test, not(target_os = "windows")))]
mod tests {
    use super::tab_context_matches;
    use splitty_client_core::{workspace::SourceWorkspace, EmbeddedService};

    #[tokio::test]
    async fn nonselected_tab_context_stays_valid_only_on_its_captured_source_and_screen() {
        let service = EmbeddedService::isolated();
        let mut client = service.connect().await.unwrap();
        let connection = client.connection_id();
        let mut model = SourceWorkspace::new(connection);
        model.set_catalog_supported(true);
        model.mark_catalog_dirty();
        model.flush_catalog(&client).unwrap();
        loop {
            let event = client.next_event().await.unwrap().unwrap();
            if event
                .json()
                .is_some_and(|json| json["type"] == "mux.workspace_snapshot")
            {
                model
                    .apply_catalog(connection, event.json().unwrap())
                    .unwrap();
                break;
            }
        }
        let ids = model.create_screen(&client, "Source").unwrap();
        model.flush_catalog(&client).unwrap();
        loop {
            let event = client.next_event().await.unwrap().unwrap();
            if event
                .json()
                .is_some_and(|json| json["type"] == "mux.workspace_snapshot")
            {
                model
                    .apply_catalog(connection, event.json().unwrap())
                    .unwrap();
                break;
            }
        }
        let inactive = uuid::Uuid::new_v4().to_string();
        let snapshot = serde_json::json!({
            "type":"mux.screen_snapshot",
            "screen":{"id":ids.screen_id,"revision":1,
                "root":{"type":"slot","id":"root","paneIds":[ids.pane_id,inactive],"activePaneId":ids.pane_id},
                "panes":{ids.pane_id.clone():{"id":ids.pane_id},inactive.clone():{"id":inactive}},
                "sessions":{}}
        });
        model.apply_snapshot(connection, &snapshot).unwrap();
        let screen = model.screen_key(&ids.screen_id);
        let source = model.source_token();
        assert!(
            !model.is_displayed_pane(&inactive),
            "the context target is deliberately not the selected terminal"
        );
        assert!(tab_context_matches(&model, source, &screen, &inactive));
        assert!(!tab_context_matches(
            &model,
            source,
            &model.screen_key("other"),
            &inactive
        ));
        assert!(!tab_context_matches(
            &model,
            SourceWorkspace::new(uuid::Uuid::new_v4()).source_token(),
            &screen,
            &inactive
        ));
        assert!(!tab_context_matches(&model, source, &screen, "missing"));
        client.finish().await.unwrap();
        service.close().await.unwrap();
    }
}
