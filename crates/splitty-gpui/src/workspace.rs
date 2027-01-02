//! Native projection of one authoritative local screen; no independent dock tree.
use gpui_kit::base::FocusTrapElement as _;
mod agent;
mod appearance_choices;
mod arrange;
mod autoscroll;
mod backend_updates;
mod chrome;
#[cfg(all(test, feature = "ui-test-support"))]
mod command_tests;
mod commands;
mod compact;
mod devices;
mod drawer;
mod drawer_ports;
mod empty_page;
mod file_transfer;
mod floating;
mod group_motion;
mod host_drag;
mod host_sign;
mod host_update;
mod hosts;
mod html_off;
#[cfg(all(test, feature = "ui-test-support"))]
mod key_tests;
mod keyboard;
mod maximize;
mod menu_style;
mod minimize;
mod open_desktops;
mod own_daemon;
mod palette;
mod pane_command;
mod picture;
mod popover;
mod ports;
mod program_status;
mod prompt;
pub(crate) use prompt::cover;
mod pty_size;
mod recent;
mod remote_screen_create;
mod restart;
mod scratchpad;
mod screen_drag;
mod screen_motion;
mod screenshot;
mod settings;
mod shell_profiles;
#[cfg(test)]
mod source_routing_tests;
mod startup_page;
#[cfg(all(test, feature = "ui-test-support"))]
mod surface_tests;
mod templates;
mod terminal_menu;
mod title;
mod transfer;
mod unread;
mod viewer;
mod voice;
#[cfg(all(test, feature = "ui-test-support"))]
mod windows_tests;
mod working;

use crate::appearance::edges::{Edged as _, Relief, Sides};
use crate::appearance::{NativeAppearance, ThemeCatalog};
use crate::terminal::{self, Terminal};
use gpui_kit::assets::IconName;
use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::base::{
    transition, Easing, FocusableExt as _, GlobalState, Popover, Theme, Transition,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    ActiveTheme as _, Disableable, Icon, Sizable, WindowExt as _,
};
use gpui_kit::{prelude::*, *};
use splitty_client_core::appearance::{
    AppearanceMemory, AppearanceSnapshot, ColorScheme, DrawerVisibilityOutcome,
    DrawerVisibilityResult, RememberedAppearance,
};
use splitty_client_core::keymap::{self, Command as KeyCommand, Direction};
use splitty_client_core::native_workspace::{
    Command as WorkerCommand, CommandKind as Command, FileTab, PtySize, SnapshotPart, Update,
    WindowPresenceCell, Worker,
};
use splitty_client_core::notifications::NotificationCenter;
use splitty_client_core::shell_profiles::ShellProfilesSnapshot;
use splitty_client_core::workspace::{
    close_scope, tabs_close_scope, Axis, CloseAssessment, CloseIdentity, CloseImpact, ClosePlan,
    CloseScope, CloseTarget, FloatingActionOutcome, GroupDrag, LayoutKey, LayoutNode,
    MaximizeTarget, MovePlacement, PaneActionTarget, PaneDrag, PaneKey, ProgramStatusSeen,
    RemoteScreenCreateRequest, ScreenKey, ScreenModel, ScreenTransferOutcome, ScreenTransferTarget,
    SourceId, SourceToken, SourceWorkspace, TabStep, TerminalToken, WindowId, WindowWorkspace,
};
use splitty_client_core::zoom::{PresentedZoom, Zoom, ZoomAction, ZoomOutcome, ZoomResult};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use uuid::Uuid;

pub(crate) use self::agent::Moved as MovedChat;
use self::drawer::{ScreenDrag, WheelNavigation, WheelTarget};
use self::floating::{FloatGesture, FloatGestureKind};
use self::group_motion::GroupMotion;
use self::hosts::{HostKey, HostsView};
pub(crate) use self::html_off::answer as settings_answered;
use self::maximize::look;
use self::maximize::HeaderClick;
use self::ports::PortsView;
use self::screen_drag::{RowSlot, ScreenDragSession};
use self::screen_motion::{ScreenMotion, ScreenProjection};
use self::settings::{SettingsEvent, SettingsView};
use self::shell_profiles::ProfilePicker;
use self::templates::TemplateDialog;
use self::terminal_menu::TerminalMenu;
use self::transfer::TabContextMenu;

/// The worker's command queue as one window writes to it: every command
/// carries that window's ID, so the worker acts on what the window shows.
#[derive(Clone)]
pub(crate) struct Commands {
    sender: mpsc::Sender<WorkerCommand>,
    window: WindowId,
}
impl Commands {
    pub(crate) fn new(sender: mpsc::Sender<WorkerCommand>, window: WindowId) -> Self {
        Self { sender, window }
    }
    pub(crate) fn try_send(&self, command: WorkerCommand) -> Result<(), NotSent> {
        self.sender
            .try_send(command.in_window(self.window))
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => NotSent::Full,
                mpsc::error::TrySendError::Closed(_) => NotSent::Closed,
            })
    }
    /// Waits until the queue takes the command.
    pub(crate) async fn send(&self, command: WorkerCommand) -> Result<(), NotSent> {
        let sent = self.sender.send(command.in_window(self.window)).await;
        sent.map_err(|_| NotSent::Closed)
    }
    /// The same queue, as another window writes to it.
    pub(crate) fn for_window(&self, window: WindowId) -> Self {
        Self {
            sender: self.sender.clone(),
            window,
        }
    }
}
/// Why the worker's queue did not take a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotSent {
    Full,
    Closed,
}
impl std::fmt::Display for NotSent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Full => "no available capacity",
            Self::Closed => "channel closed",
        })
    }
}
impl std::error::Error for NotSent {}

impl From<mpsc::Sender<WorkerCommand>> for Commands {
    fn from(sender: mpsc::Sender<WorkerCommand>) -> Self {
        Self::new(sender, WindowId::FIRST)
    }
}

/// Where a window reads its updates: a queue of its own, or its part of the
/// one stream the worker writes for every window of the application.
pub(crate) trait UpdateSource {
    fn next_update(&mut self) -> Option<Update>;
    /// Whether the worker ended and nothing more will come.
    fn ended(&self) -> bool;
}
impl UpdateSource for mpsc::Receiver<Update> {
    fn next_update(&mut self) -> Option<Update> {
        self.try_recv().ok()
    }
    fn ended(&self) -> bool {
        self.is_closed()
    }
}

/// The user's key bindings as the application applied them last, which the
/// next change in any window starts from.
pub(crate) struct AppliedKeyOverrides(pub(crate) keymap::Overrides);
impl Global for AppliedKeyOverrides {}

/// What a window shares with the worker that serves it.
pub(crate) struct WorkerLink {
    pub(crate) window: WindowId,
    pub(crate) commands: Commands,
    pub(crate) presence: WindowPresenceCell,
    pub(crate) stopping: Arc<AtomicBool>,
    pub(crate) cleanup_complete: Arc<AtomicBool>,
    pub(crate) service_lost: Arc<AtomicBool>,
    pub(crate) worker_finished: Arc<AtomicBool>,
}
impl WorkerLink {
    /// The link of another window on the same worker.
    pub(crate) fn for_window(&self, window: WindowId, presence: WindowPresenceCell) -> Self {
        Self {
            window,
            commands: self.commands.for_window(window),
            presence,
            stopping: self.stopping.clone(),
            cleanup_complete: self.cleanup_complete.clone(),
            service_lost: self.service_lost.clone(),
            worker_finished: self.worker_finished.clone(),
        }
    }
}

/// The local appearance read has produced either a usable theme or a visible
/// failure. The window shell may now reveal its first painted frame.
pub(crate) struct AppearanceSettled;

impl EventEmitter<AppearanceSettled> for Workspace {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination {
    Screens,
    Hosts,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Tiled,
    Floating,
}

struct PendingFloat {
    source: SourceToken,
    request_id: Uuid,
    restore_focus: bool,
}

/// The resize handle across a 1 px group boundary (the web client's sash).
const SPLIT_HANDLE: f32 = 4.;
/// Drop zones, as the web client's dockview defaults: a group's edge zones
/// span 20% of its content, and the whole layout's edges react within 10 px
/// and are marked 20 px wide.
const CONTENT_EDGE_ZONE: f32 = 0.2;
const LAYOUT_EDGE_ACTIVATION: f32 = 10.;
const LAYOUT_EDGE_MARKER: f32 = 20.;

fn chrome_rems(base_px: f32) -> Rems {
    rems(base_px / 16.)
}

/// Paint-only left clip mask so a translucent side panel (`drawer-panel` or an
/// unpinned drawer) composites directly over the OS backdrop blur without
/// terminal content bleeding behind it or resizing PTY grids.
struct ClipLeft {
    inset: Rems,
    child: AnyElement,
}

impl ClipLeft {
    fn new(inset: Rems, child: impl IntoElement) -> Self {
        Self {
            inset,
            child: child.into_any_element(),
        }
    }
}

impl Element for ClipLeft {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let inset = self.inset.to_pixels(window.rem_size()).max(px(0.));
        if inset <= px(0.) {
            self.child.paint(window, cx);
            return;
        }
        let clipped = Bounds::new(
            point(bounds.origin.x + inset, bounds.origin.y),
            size((bounds.size.width - inset).max(px(0.)), bounds.size.height),
        );
        window.with_content_mask(Some(ContentMask { bounds: clipped }), |window| {
            self.child.paint(window, cx);
        });
    }
}

/// What the native tab bars show (`nativeTabs` of the settings).
#[derive(Clone, Copy, Debug)]
pub(crate) struct TabPrefs {
    show_split: bool,
    show_float: bool,
    show_maximize: bool,
    /// Only the selected tab of a group has a close button.
    close_selected_only: bool,
    /// Tabs keep their place: no drag and drop.
    locked: bool,
    /// Look for agents and offer their chat.
    agents: bool,
    /// An agent that starts in a terminal shows its chat. `None` until the
    /// settings are there.
    agent_chat: Option<bool>,
    /// Ask for usage limits and show them in the chat. Not before the settings
    /// are there.
    agent_limits: bool,
    show_subagent_results: bool,
    show_chat_events: bool,
}
impl Default for TabPrefs {
    fn default() -> Self {
        Self {
            show_split: true,
            show_float: true,
            show_maximize: true,
            close_selected_only: false,
            locked: false,
            agents: true,
            agent_chat: None,
            agent_limits: false,
            show_subagent_results: true,
            show_chat_events: true,
        }
    }
}
impl TabPrefs {
    fn read(snapshot: &AppearanceSnapshot) -> Self {
        let on = |field, default| match snapshot.value(field) {
            Some(splitty_client_core::settings::SettingsValue::Bool(value)) => value,
            _ => default,
        };
        Self {
            show_split: on(
                splitty_client_core::settings::SettingsField::TabsShowSplit,
                true,
            ),
            show_float: on(
                splitty_client_core::settings::SettingsField::TabsShowFloat,
                true,
            ),
            show_maximize: on(
                splitty_client_core::settings::SettingsField::TabsShowMaximize,
                true,
            ),
            close_selected_only: snapshot
                .value(splitty_client_core::settings::SettingsField::TabsCloseButton)
                == Some(splitty_client_core::settings::SettingsValue::Text(
                    "active".into(),
                )),
            locked: on(
                splitty_client_core::settings::SettingsField::TabsLocked,
                false,
            ),
            agents: on(
                splitty_client_core::settings::SettingsField::AgentsEnabled,
                true,
            ),
            agent_chat: Some(on(
                splitty_client_core::settings::SettingsField::AgentsOpenInChat,
                false,
            )),
            show_chat_events: on(
                splitty_client_core::settings::SettingsField::AgentsShowChatEvents,
                true,
            ),
            show_subagent_results: on(
                splitty_client_core::settings::SettingsField::AgentsShowSubagentResults,
                true,
            ),
            agent_limits: on(
                splitty_client_core::settings::SettingsField::AgentsShowLimits,
                true,
            ),
        }
    }
}

/// Whether focus last moved by keyboard traversal and the keyboard is still
/// in use. A control shows a focus ring only then: one that was clicked
/// keeps none after its work is done.
struct FocusVisible(bool);
impl Global for FocusVisible {}

/// Which program the private service of the app is. All windows share it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnService {
    Bundled,
    /// The one that the WSL options of the launch name.
    ExplicitWsl,
}
impl Global for OwnService {}

fn focus_visible(cx: &App) -> bool {
    cx.try_global::<FocusVisible>()
        .is_some_and(|visible| visible.0)
}

fn set_focus_visible(visible: bool, cx: &mut App) {
    if focus_visible(cx) != visible {
        cx.set_global(FocusVisible(visible));
        cx.refresh_windows();
    }
}

fn drawer_transition() -> Transition {
    Transition::new(Duration::from_millis(220)).easing(Easing::CubicBezier {
        x1: 0.25,
        y1: 0.1,
        x2: 0.25,
        y2: 1.,
    })
}

/// A group's tab bar height on screen: the theme's `tab-height` at window zoom.
fn tab_header_pixels(tab_height: f32, window_scale: f32) -> Pixels {
    px(tab_height * window_scale)
}

/// Commands that work off the Screens as well: the Drawer's destinations
/// and the other view and window commands. The Screen's own commands do not.
fn works_off_screens(command: KeyCommand) -> bool {
    matches!(
        command,
        KeyCommand::Templates
            | KeyCommand::Settings
            | KeyCommand::Hosts
            | KeyCommand::KeyboardShortcuts
            | KeyCommand::ConnectHost
            | KeyCommand::FocusDrawer
            | KeyCommand::ToggleFullScreen
            | KeyCommand::MaximizeWindow
            | KeyCommand::MinimizeWindow
            | KeyCommand::RestoreWindow
            | KeyCommand::CopyWindowScreenshot
            | KeyCommand::SaveWindowScreenshot
            | KeyCommand::AskWhenRisky
            | KeyCommand::ReviewMessages
            | KeyCommand::AskEveryTime
            | KeyCommand::Quit
    )
}

/// Commands the focused terminal runs from its own key, so that a text
/// field with focus keeps these keys.
fn terminal_key_command(command: KeyCommand) -> bool {
    matches!(
        command,
        KeyCommand::Find
            | KeyCommand::Copy
            | KeyCommand::Paste
            | KeyCommand::ScrollPageUp
            | KeyCommand::ScrollPageDown
            | KeyCommand::ScrollTop
            | KeyCommand::ScrollBottom
    )
}

fn zoom_action(command: KeyCommand) -> Option<ZoomAction> {
    match command {
        KeyCommand::ZoomIn => Some(ZoomAction::In),
        KeyCommand::ZoomOut => Some(ZoomAction::Out),
        KeyCommand::ZoomReset => Some(ZoomAction::Reset),
        _ => None,
    }
}

struct VisibleSlot {
    id: String,
    pane: String,
    bounds: Bounds<Pixels>,
}

#[derive(Clone, Default)]
struct TabScroll {
    handle: ScrollHandle,
    last_width: Rc<Cell<Option<Pixels>>>,
}

fn nearest_slot<'a>(
    slots: &'a [VisibleSlot],
    current: &str,
    direction: Direction,
) -> Option<&'a VisibleSlot> {
    let source = slots
        .iter()
        .find(|slot| slot.id == current)?
        .bounds
        .center();
    let mut best: Option<(f32, &VisibleSlot)> = None;
    for slot in slots.iter().filter(|slot| slot.id != current) {
        let center = slot.bounds.center();
        let dx = f32::from(center.x - source.x);
        let dy = f32::from(center.y - source.y);
        let matching = match direction {
            Direction::Right => dx > 0. && dy.abs() <= dx,
            Direction::Left => dx < 0. && dy.abs() <= -dx,
            Direction::Down => dy > 0. && dx.abs() <= dy,
            Direction::Up => dy < 0. && dx.abs() <= -dy,
        };
        if matching {
            let distance = dx * dx + dy * dy;
            if best.is_none_or(|(best_distance, _)| distance < best_distance) {
                best = Some((distance, slot));
            }
        }
    }
    best.map(|(_, slot)| slot)
}

#[derive(Clone)]
struct TabDrag {
    origin: PaneDrag,
    owner: EntityId,
}
/// A whole tab group dragged by the empty area of its tab bar.
#[derive(Clone)]
struct GroupTabsDrag {
    origin: GroupDrag,
    owner: EntityId,
}
/// What is being dragged over the groups: one tab or a whole group. Both
/// have the same drop targets.
#[derive(Clone, Copy)]
enum Dragged<'a> {
    Tab(&'a PaneDrag),
    Group(&'a GroupDrag),
}
impl<'a> Dragged<'a> {
    fn check_move(
        self,
        model: &SourceWorkspace,
        target: &str,
        placement: MovePlacement,
    ) -> std::io::Result<bool> {
        match self {
            Self::Tab(drag) => model.check_move(drag, target, placement),
            Self::Group(drag) => model.check_group_move(drag, target, placement, None),
        }
    }
    fn can_place(self, model: &SourceWorkspace, slot: &str, before: Option<&str>) -> bool {
        match self {
            Self::Tab(drag) => model.can_place_tab(drag, slot, before),
            Self::Group(drag) => model.can_move_group(drag, slot, MovePlacement::Tab, before),
        }
    }
    fn can_minimize(self, model: &SourceWorkspace) -> bool {
        match self {
            Self::Tab(drag) => {
                let pane = drag.pane_id();
                let slot = model.slot_for(pane);
                slot.is_some_and(|slot| model.can_minimize_tab(slot, pane))
            }
            Self::Group(drag) => model.can_minimize(drag.slot_id()),
        }
    }
    /// The dragged tab, which a drop next to it does not place before; a
    /// group's tabs are in another group than the one dropped on.
    fn pane_id(self) -> &'a str {
        match self {
            Self::Tab(drag) => drag.pane_id(),
            Self::Group(_) => "",
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
enum DropTarget {
    Body {
        slot: LayoutKey,
        placement: MovePlacement,
    },
    /// A tab bar: placing the tab before `before`, or last. `marker` is the
    /// marked area relative to the group.
    Header {
        slot: LayoutKey,
        before: Option<String>,
        marker: Bounds<Pixels>,
    },
    /// An edge of the whole layout: the pane goes beside all groups.
    Layout { placement: MovePlacement },
    /// The shelf: the tab or the group is put aside.
    Shelf,
}

fn slot_by_id<'a>(node: &'a LayoutNode, id: &str) -> Option<&'a LayoutNode> {
    match node {
        LayoutNode::Slot { id: slot, .. } => (slot.as_str() == id).then_some(node),
        LayoutNode::Split { children, .. } => {
            children.iter().find_map(|child| slot_by_id(child, id))
        }
    }
}
fn layout_node_by_id<'a>(node: &'a LayoutNode, id: &str) -> Option<&'a LayoutNode> {
    if node.id().as_str() == id {
        return Some(node);
    }
    match node {
        LayoutNode::Split { children, .. } => children
            .iter()
            .find_map(|child| layout_node_by_id(child, id)),
        LayoutNode::Slot { .. } => None,
    }
}

/// The index a tab dropped at `position` is inserted at, in a tab strip whose
/// visible part is `viewport`, and the area to mark: the half toward the
/// pointer of the tab under it, whatever its width, clipped to the strip. The
/// left half inserts before that tab, the right half after it.
fn tab_drop(
    viewport: Bounds<Pixels>,
    position: Point<Pixels>,
    count: usize,
    offset_x: Pixels,
    mut bounds_for: impl FnMut(usize) -> Option<Bounds<Pixels>>,
) -> Option<(usize, Bounds<Pixels>)> {
    if !viewport.contains(&position) {
        return None;
    }
    (0..count).find_map(|index| {
        let tab = bounds_for(index)?;
        let left = tab.left() + offset_x;
        let right = left + tab.size.width;
        if position.x < left || position.x >= right {
            return None;
        }
        let middle = left + tab.size.width / 2.;
        let (insert, left, right) = if position.x < middle {
            (index, left, middle)
        } else {
            (index + 1, middle, right)
        };
        let left = left.max(viewport.left());
        let right = right.min(viewport.right());
        Some((
            insert,
            Bounds::new(
                point(left, viewport.top()),
                size(right - left, viewport.size.height),
            ),
        ))
    })
}

/// The tab a dropped tab is placed before when inserted at index `insert` of
/// its target group: the tab at that index, skipping the dragged tab itself,
/// or none when it lands last.
fn tab_drop_before<'a>(
    pane_ids: &'a [impl AsRef<str>],
    insert: usize,
    dragged: &str,
) -> Option<&'a str> {
    pane_ids
        .iter()
        .skip(insert)
        .map(AsRef::as_ref)
        .find(|pane| *pane != dragged)
}

/// A group's content area below its tab bar.
fn slot_body(slot: Bounds<Pixels>, header_height: Pixels) -> Option<Bounds<Pixels>> {
    (slot.size.height > header_height).then(|| {
        Bounds::new(
            point(slot.left(), slot.top() + header_height),
            size(slot.size.width, slot.size.height - header_height),
        )
    })
}

fn body_drop_zone(
    slot: Bounds<Pixels>,
    header_height: Pixels,
    position: Point<Pixels>,
) -> Option<MovePlacement> {
    if !slot.contains(&position) {
        return None;
    }
    drop_zone(slot_body(slot, header_height)?, position)
}
struct DragPreview {
    title: String,
    active: bool,
    appearance: NativeAppearance,
    /// Where the pointer grabbed the tab; GPUI keeps that point under it.
    grab: Point<Pixels>,
}

/// The dragged tab starts just below the pointer's tip and extends right of
/// and below it, so a marked drop target stays visible under the pointer even
/// at the top edge of a tab bar. The horizontal inset is the web client's
/// drag image offset.
const DRAG_PREVIEW_LEFT_OF_POINTER: f32 = 30.;
const DRAG_PREVIEW_BELOW_POINTER: f32 = 4.;
impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = self.appearance.zoom.window_scale();
        // GPUI draws this view with `grab` under the pointer; the margins move
        // the tab from there to its place beside the pointer.
        div().child(
            screen_motion::tab_surface(&self.appearance, self.active, true, true)
                .when(cfg!(all(test, feature = "ui-test-support")), |tab| {
                    tab.debug_selector(|| "tab-drag-preview".into())
                })
                .when(!self.active, |tab| tab.bg(self.appearance.raised_bg()))
                .h(chrome_rems(self.appearance.tab_height))
                .ml(self.grab.x - px(DRAG_PREVIEW_LEFT_OF_POINTER * scale))
                .mt(self.grab.y + px(DRAG_PREVIEW_BELOW_POINTER * scale))
                .font(font(self.appearance.font_family.clone()))
                // A bevel theme's tab has its own edge.
                .when(self.appearance.bevel.is_none(), |tab| {
                    tab.border_1().border_color(self.appearance.border_rgba())
                })
                .child(screen_motion::passive_tab_label(&self.title, cx))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .ml(chrome_rems(screen_motion::TAB_LABEL_GAP))
                        .size(chrome_rems(screen_motion::TAB_CLOSE_BOX))
                        .child(
                            Icon::new(IconName::X).size(chrome_rems(screen_motion::TAB_CLOSE_ICON)),
                        ),
                ),
        )
    }
}

fn drop_zone(bounds: Bounds<Pixels>, point: Point<Pixels>) -> Option<MovePlacement> {
    if !bounds.contains(&point) || bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
        return None;
    }
    let x = (point.x - bounds.left()) / bounds.size.width;
    let y = (point.y - bounds.top()) / bounds.size.height;
    let edges = [
        (x, MovePlacement::Left),
        (1. - x, MovePlacement::Right),
        (y, MovePlacement::Above),
        (1. - y, MovePlacement::Below),
    ];
    edges
        .into_iter()
        .filter(|(distance, _)| *distance < CONTENT_EDGE_ZONE)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, placement)| placement)
        .or(Some(MovePlacement::Tab))
}

/// The layout edge within `activation` of `point`, nearest first.
fn layout_edge_zone(
    viewport: Bounds<Pixels>,
    point: Point<Pixels>,
    activation: Pixels,
) -> Option<MovePlacement> {
    if !viewport.contains(&point) {
        return None;
    }
    [
        (point.x - viewport.left(), MovePlacement::Left),
        (viewport.right() - point.x, MovePlacement::Right),
        (point.y - viewport.top(), MovePlacement::Above),
        (viewport.bottom() - point.y, MovePlacement::Below),
    ]
    .into_iter()
    .filter(|(distance, _)| *distance < activation)
    .min_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)))
    .map(|(_, placement)| placement)
}

/// The band marking a layout edge, relative to the layout's origin.
fn layout_edge_marker(
    viewport: Size<Pixels>,
    placement: MovePlacement,
    width: Pixels,
) -> Bounds<Pixels> {
    let width = width.min(viewport.width).min(viewport.height);
    match placement {
        MovePlacement::Left => Bounds::new(point(px(0.), px(0.)), size(width, viewport.height)),
        MovePlacement::Right => Bounds::new(
            point(viewport.width - width, px(0.)),
            size(width, viewport.height),
        ),
        MovePlacement::Above => Bounds::new(point(px(0.), px(0.)), size(viewport.width, width)),
        MovePlacement::Below => Bounds::new(
            point(px(0.), viewport.height - width),
            size(viewport.width, width),
        ),
        MovePlacement::Tab => Bounds::new(point(px(0.), px(0.)), viewport),
    }
}

/// `element` with a border of any width on all sides.
fn bordered<E: Styled>(mut element: E, width: Pixels) -> E {
    let width = Some(AbsoluteLength::Pixels(width));
    element.style().border_widths = EdgesRefinement {
        top: width,
        right: width,
        bottom: width,
        left: width,
    };
    element
}

fn drop_highlight(bounds: Bounds<Pixels>, placement: MovePlacement) -> Bounds<Pixels> {
    let mut result = Bounds {
        origin: point(px(0.), px(0.)),
        size: bounds.size,
    };
    match placement {
        MovePlacement::Left => result.size.width /= 2.,
        MovePlacement::Right => {
            result.size.width /= 2.;
            result.origin.x = result.size.width;
        }
        MovePlacement::Above => result.size.height /= 2.,
        MovePlacement::Below => {
            result.size.height /= 2.;
            result.origin.y = result.size.height;
        }
        MovePlacement::Tab => {}
    }
    result
}

// The worker queue is the only admission boundary. A successful terminal send
// already owns one of its bounded slots, with the pane/session route captured.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ResizeCapture {
    route: TerminalToken,
    screen: ScreenKey,
    route_generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingResize {
    capture: ResizeCapture,
    cols: u16,
    rows: u16,
}

fn terminal_commands(
    sender: Commands,
    capture: ResizeCapture,
    pending_resize: Arc<Mutex<Option<PendingResize>>>,
) -> impl Fn(terminal::Command) -> Result<(), String> {
    move |command| {
        let resize = match &command {
            terminal::Command::Resize(cols, rows) => Some(PendingResize {
                capture: capture.clone(),
                cols: *cols,
                rows: *rows,
            }),
            _ => None,
        };
        let command = match command {
            terminal::Command::Input {
                generation: 0,
                bytes,
            } => Command::Input {
                route: capture.route.clone(),
                bytes,
            },
            terminal::Command::Input { .. } => {
                return Err("Terminal generation changed".into());
            }
            terminal::Command::Resize(cols, rows) => Command::ResizePane {
                route: capture.route.clone(),
                screen: capture.screen.clone(),
                route_generation: capture.route_generation,
                cols,
                rows,
            },
            terminal::Command::TakeOver => Command::TakeOverSize {
                route: capture.route.clone(),
            },
        };
        match sender.try_send(WorkerCommand::new(capture.route.source_token(), command)) {
            Ok(()) => {
                if resize.is_some() {
                    if let Ok(mut pending) = pending_resize.lock() {
                        if pending
                            .as_ref()
                            .is_some_and(|pending| pending.capture == capture)
                        {
                            *pending = None;
                        }
                    }
                }
                Ok(())
            }
            Err(error) => {
                if let Some(size) = resize {
                    if let Ok(mut pending) = pending_resize.lock() {
                        *pending = Some(size);
                    }
                }
                Err(error.to_string())
            }
        }
    }
}

fn workspace_terminal_commands(
    sender: Commands,
    capture: ResizeCapture,
    pending_resize: Arc<Mutex<Option<PendingResize>>>,
    inputs: Option<Arc<AtomicU64>>,
    last_pane: Option<Arc<Mutex<Option<String>>>>,
) -> impl Fn(terminal::Command) -> Result<(), String> {
    let input_pane = capture.route.pane_id().to_owned();
    let route = terminal_commands(sender, capture, pending_resize);
    move |command| {
        if matches!(&command, terminal::Command::Input { .. }) {
            if let Some(inputs) = &inputs {
                inputs.fetch_add(1, Ordering::Relaxed);
            }
            if let Some(last_pane) = &last_pane {
                if let Ok(mut last) = last_pane.lock() {
                    *last = Some(input_pane.clone());
                }
            }
        }
        route(command)
    }
}

fn retry_pending_resize(
    sender: &Commands,
    expected: &ResizeCapture,
    pending: &Arc<Mutex<Option<PendingResize>>>,
) -> Result<(), String> {
    let size = pending.lock().map_err(|error| error.to_string())?.take();
    let Some(size) = size else {
        return Ok(());
    };
    if size.capture != *expected {
        return Ok(());
    }
    if let Err(error) = sender.try_send(WorkerCommand::new(
        size.capture.route.source_token(),
        Command::ResizePane {
            route: size.capture.route.clone(),
            screen: size.capture.screen.clone(),
            route_generation: size.capture.route_generation,
            cols: size.cols,
            rows: size.rows,
        },
    )) {
        let mut current = pending.lock().map_err(|error| error.to_string())?;
        if current.is_none() {
            *current = Some(size);
        }
        return Err(error.to_string());
    }
    Ok(())
}

/// What a pane says before its terminal has a picture.
const OPENING: &str = "Opening the terminal…";

struct PaneView {
    agent: Option<Entity<agent::Panel>>,
    show_agent: bool,
    agent_start: agent::Start,
    /// What a chat in another window has left for the one here.
    moved: agent::Moved,
    /// The chat shows this terminal and it has the keyboard.
    terminal_focused: Rc<Cell<bool>>,
    // A replacement terminal always gets a new identity, even in the same pane.
    agent_route: String,
    route: TerminalToken,
    capture: ResizeCapture,
    terminal: Entity<Terminal>,
    /// They act in the name of `route`.
    _subscriptions: [Subscription; 6],
    pending_resize: Arc<Mutex<Option<PendingResize>>>,
    marker: bool,
    tail: String,
}
impl PaneView {
    // Terminal subscriptions stay live while only the visible surface can
    // receive focus and local clipboard or scrollback commands.
    fn visible_terminal(&self) -> Option<Entity<Terminal>> {
        if self.show_agent && !self.terminal_focused.get() {
            return None;
        }
        Some(self.terminal.clone())
    }

    fn focus_surface(&self, window: &mut Window, cx: &mut App) {
        if let Some(panel) = self.agent.as_ref().filter(|_| self.show_agent) {
            panel.update(cx, |panel, cx| panel.focus(window, cx));
            return;
        }
        self.terminal
            .update(cx, |terminal, cx| terminal.focus(window, cx));
    }
}

/// Whether a start with this backend shows and keeps what the app's windows
/// remember (the look before the service answers, the key bindings). An
/// explicit WSL target is an isolated preview and leaves the user's own files
/// alone; with a configuration directory of its own it remembers there.
pub(crate) fn remembers_for(backend: &splitty_client_core::owned_service::LocalBackend) -> bool {
    !matches!(
        backend,
        splitty_client_core::owned_service::LocalBackend::Wsl(_)
    ) || AppearanceMemory::in_own_directory()
}

#[cfg(all(test, feature = "ui-test-support"))]
impl Workspace {
    /// Answers `command`, a close assessment, as a service would from this
    /// window's snapshots: busy sessions run, scratchpads hold text, viewer
    /// panes hold annotations. View tests use it in place of a service.
    pub(crate) fn answer_close_assessment_for_test(
        &mut self,
        command: &WorkerCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Command::AssessClose { request_id, scope } = command.kind() else {
            return false;
        };
        let Some(source) = command.source_token() else {
            return false;
        };
        let Some(model) = self.model_for_source(source.source_id()) else {
            return false;
        };
        let mut entries = Vec::new();
        for info in model.screens() {
            let screen = info.id.as_str();
            let Some(snapshot) = model.screen(screen).and_then(ScreenModel::snapshot) else {
                continue;
            };
            let mut panes: Vec<_> = snapshot.panes.values().collect();
            panes.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
            for pane in panes {
                let wanted = match scope {
                    CloseScope::Panes {
                        screen_id,
                        pane_ids,
                    } => {
                        screen_id.as_str() == screen
                            && pane_ids.iter().any(|id| id.as_str() == pane.id.as_str())
                    }
                    CloseScope::Screens { screen_ids } => {
                        screen_ids.iter().any(|id| id.as_str() == screen)
                    }
                    CloseScope::Workspace => true,
                };
                let session = pane
                    .session_id
                    .as_ref()
                    .and_then(|id| snapshot.sessions.get(id));
                use splitty_client_core::workspace::SessionStatus;
                let running =
                    session.is_some_and(|s| s.busy && matches!(s.status, SessionStatus::Running));
                let starting = session.is_some_and(|s| matches!(s.status, SessionStatus::Starting));
                let scratchpad = session.is_some_and(|session| !session.scratchpad.is_empty());
                let annotations = pane
                    .viewer
                    .as_ref()
                    .map_or(0, |viewer| viewer.annotations.len());
                if wanted && (running || starting || scratchpad || annotations != 0) {
                    entries.push(serde_json::json!({
                        "screenId": screen, "paneId": pane.id.as_str(),
                        "sessionId": pane.session_id.as_ref().map(|id| id.as_str()),
                        "running": running, "starting": starting,
                        "scratchpad": scratchpad, "annotations": annotations,
                    }));
                }
            }
        }
        let count = |key: &str| entries.iter().filter(|e| e[key] == true).count();
        let assessment: CloseAssessment = serde_json::from_value(serde_json::json!({
            "confirm": !entries.is_empty(),
            "running": count("running"),
            "starting": count("starting"),
            "scratchpads": count("scratchpad"),
            "annotations": entries.iter().map(|e| e["annotations"].as_u64().unwrap_or(0)).sum::<u64>(),
            "entries": entries,
        }))
        .expect("assessment");
        self.close_assessed(
            source,
            *request_id,
            CloseImpact::Assessed(assessment),
            window,
            cx,
        );
        true
    }
}

/// Answers the next close assessment the window asked for, dropping the
/// commands before it.
#[cfg(all(test, feature = "ui-test-support"))]
pub(crate) fn answer_close_assessment(
    window: &mut gpui_kit::VisualTestContext,
    view: &Entity<Workspace>,
    receiver: &mut mpsc::Receiver<WorkerCommand>,
) {
    loop {
        let command = receiver.try_recv().expect("close assessment asked");
        if window.update(|window, cx| {
            view.update(cx, |workspace, cx| {
                workspace.answer_close_assessment_for_test(&command, window, cx)
            })
        }) {
            break;
        }
    }
    window.update(|window, cx| window.draw(cx).clear(cx));
}

#[cfg(test)]
fn dispatch_owned_update<T>(
    model: Option<&SourceWorkspace>,
    source: SourceToken,
    connection: Option<Uuid>,
    consume: impl FnOnce(&SourceWorkspace) -> T,
) -> Option<T> {
    let model = model.filter(|model| model.source_token() == source)?;
    if connection.is_some_and(|connection| connection != source.connection_id()) {
        return None;
    }
    Some(consume(model))
}
struct ResizeDrag {
    node: LayoutKey,
    source: SourceToken,
    axis: Axis,
    index: usize,
    start: Point<Pixels>,
    bounds: Bounds<Pixels>,
    children: Vec<String>,
    sizes: Vec<f64>,
    last_sent: Instant,
    pending: Vec<f64>,
    /// The button is up; the sizes hold until the model has them.
    released: bool,
}
fn resize_split<'a>(
    model: &'a SourceWorkspace,
    node: &LayoutKey,
) -> Option<(Axis, Vec<String>, &'a [f64])> {
    if model.screen_key(model.shown_screen_id()?) != *node.screen() {
        return None;
    }
    let LayoutNode::Split {
        axis,
        children,
        sizes,
        ..
    } = layout_node_by_id(model.presentation_root()?, node.node_id())?
    else {
        return None;
    };
    Some((
        axis.clone(),
        children
            .iter()
            .map(|child| child.id().to_string())
            .collect(),
        sizes,
    ))
}
/// The divider follows the pointer from where the drag began, whatever the
/// model reports meanwhile; only another split under the same ID ends it.
fn refresh_resize_drag(drag: &mut ResizeDrag, model: &SourceWorkspace) -> bool {
    if model.source_token() != drag.source {
        return false;
    }
    let Some((axis, children, sizes)) = resize_split(model, &drag.node) else {
        return false;
    };
    axis == drag.axis && children == drag.children && drag.index + 1 < sizes.len() && !drag.released
}
struct RenameEditor {
    owner: SourceToken,
    screen: ScreenKey,
    source: SourceToken,
    input: Entity<InputState>,
}

fn rename_binding_current(
    model: &WindowWorkspace,
    owner: SourceToken,
    source: SourceToken,
    screen: &ScreenKey,
) -> bool {
    model.lifecycle_token() == owner
        && model.execution_token(screen.source_id()) == Some(source)
        && model.source(screen.source_id()).is_some_and(|current| {
            current.source_token() == source
                && current.screen_key(screen.screen_id()) == *screen
                && current
                    .validate_screen_rename_target(screen.screen_id())
                    .is_ok()
        })
}

#[derive(Clone, Copy)]
struct PendingDrawerPin {
    owner: SourceToken,
    request_id: Uuid,
    desired: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PendingTransfer {
    source: SourceToken,
    request_id: Uuid,
    /// A whole tab group rather than one terminal.
    group: bool,
}

impl PendingTransfer {
    fn matches(self, connection_id: Uuid, request_id: Uuid) -> bool {
        self.source.connection_id() == connection_id && self.request_id == request_id
    }
}
struct PendingClose {
    plan: ClosePlan,
    prompting: bool,
    /// Further pane closes of one tab-menu action, assessed with `plan` and
    /// covered by its one decision. Each is submitted only after the previous
    /// one settles and is validated again then.
    queued: VecDeque<ClosePlan>,
    confirmed: bool,
}
impl PendingClose {
    fn matches_response(
        &self,
        request_id: u64,
        source: Option<SourceToken>,
        model: Option<&SourceWorkspace>,
    ) -> bool {
        self.plan.request_id == request_id
            && self.plan.source_token() == source
            && source.is_none_or(|source| model.is_some_and(|model| model.source_token() == source))
    }
    fn is_prompt_for(&self, request_id: u64) -> bool {
        self.prompting && self.plan.request_id == request_id
    }
    fn resolve_prompt(
        &self,
        model: Option<&SourceWorkspace>,
        confirmed: bool,
    ) -> Result<Option<ClosePlan>, String> {
        if !self.prompting {
            return Err("Close prompt is no longer pending".into());
        }
        if !confirmed {
            return Ok(None);
        }
        if self.plan == ClosePlan::startup_window(self.plan.request_id) {
            return Ok(Some(self.plan.clone()));
        }
        match model {
            Some(model) => {
                for plan in std::iter::once(&self.plan).chain(&self.queued) {
                    model
                        .validate_close(plan, true)
                        .map_err(|error| error.to_string())?;
                }
            }
            None => return Err("Close target is gone".into()),
        }
        Ok(Some(self.plan.clone()))
    }
    fn matches_window_approval(&self, update: &Update, model: Option<&SourceWorkspace>) -> bool {
        matches!(update, Update::WindowCloseApproved { request_id, source }
            if !self.prompting
                && self.matches_response(*request_id, *source, model)
                && self.plan.target == CloseTarget::Window)
    }
}
/// What a close confirmation says and offers; the second answer confirms.
struct ClosePrompt<'a> {
    title: &'a str,
    detail: &'a str,
    answers: &'a [&'a str],
    /// Where there are any, the last answer saves these before it closes.
    saves: Vec<viewer::SaveAt>,
}
/// What closing a window that holds Screens with something running offers.
const WINDOW_CLOSE_ANSWERS: &[&str] = &[
    "Keep open",
    "Close",
    "Move to Other Window",
    "Save and close",
];
/// How long a close waits for the service's assessment before it asks a
/// generic question.
const CLOSE_ASSESSMENT_WAIT: Duration = Duration::from_secs(5);
/// The question when the service does not say what a close ends.
const UNKNOWN_CLOSE_IMPACT: &str =
    "This service does not say what closing ends: running programs, scratchpad text and comments may be lost.";

/// A close waiting for its service's assessment (`mux-protocol`, Close Assessment).
struct AssessingClose {
    source: SourceToken,
    request_id: u64,
    plans: VecDeque<ClosePlan>,
    follow_up: CloseFollowUp,
}
/// How the close goes on once the assessment is there.
enum CloseFollowUp {
    Single {
        source: Option<SourceId>,
        remote_terminate: bool,
    },
    /// Several tabs of one Screen, with their titles for the prompt.
    Tabs { titles: HashMap<String, String> },
    /// The local Screens of a window that closes while another is open,
    /// with the hosts' Screens it holds, which are detached.
    WindowScreens { remotes: Vec<ScreenKey> },
}

fn comments_end(count: usize) -> String {
    match count {
        1 => "1 comment ends".to_owned(),
        count => format!("{count} comments end"),
    }
}

/// What the server says a close ends, as the prompt's detail.
fn impact_detail(assessment: &CloseAssessment) -> String {
    let running = format!("Running sessions: {}", assessment.running);
    let extras = impact_extras(assessment, true);
    if assessment.running == 0 && !extras.is_empty() {
        extras.trim_start_matches(". ").trim_start().to_owned()
    } else {
        format!("{running}{extras}")
    }
}

/// The losses besides running programs, each as a sentence, led by a space
/// (or by ". " after a running count when `after_count`).
fn impact_extras(assessment: &CloseAssessment, after_count: bool) -> String {
    let mut parts = Vec::new();
    match assessment.starting {
        0 => {}
        1 => parts.push("1 terminal is still starting.".to_owned()),
        count => parts.push(format!("{count} terminals are still starting.")),
    }
    match assessment.scratchpads {
        0 => {}
        1 => parts.push("1 scratchpad holds text, which ends with it.".to_owned()),
        count => parts.push(format!(
            "{count} scratchpads hold text, which end with them."
        )),
    }
    if assessment.annotations != 0 {
        parts.push(format!(
            "{} with {}.",
            comments_end(assessment.annotations as usize),
            if assessment.annotations == 1 {
                "it"
            } else {
                "them"
            }
        ));
    }
    if parts.is_empty() {
        return String::new();
    }
    let lead = if after_count { ". " } else { " " };
    format!("{lead}{}", parts.join(" "))
}
/// What a close ends, led by the files with changes that are not saved.
fn with_unsaved(unsaved: Option<&viewer::Unsaved>, detail: String) -> String {
    match unsaved {
        Some(unsaved) if detail.is_empty() => unsaved.says.clone(),
        Some(unsaved) => format!("{} {detail}", unsaved.says),
        None => detail,
    }
}
fn close_answers(saves: &[viewer::SaveAt]) -> &'static [&'static str] {
    match saves {
        [] => &["Keep open", "Close"],
        _ => &["Keep open", "Close", "Save and close"],
    }
}
/// How many tabs of a stopped multi-tab close remain open.
fn tabs_stayed_open(count: usize) -> String {
    if count == 1 {
        "1 tab stayed open".to_owned()
    } else {
        format!("{count} tabs stayed open")
    }
}
fn admit_close(
    commands: &Commands,
    plan: ClosePlan,
    confirmed: bool,
) -> Result<PendingClose, String> {
    commands
        .try_send(WorkerCommand::close(plan.clone(), confirmed))
        .map_err(|error| format!("Close not sent: {error}"))?;
    Ok(PendingClose {
        plan,
        prompting: false,
        queued: VecDeque::new(),
        confirmed,
    })
}
pub struct Workspace {
    model: Option<WindowWorkspace>,
    focus: FocusHandle,
    hosts: HostsView,
    ports: PortsView,
    drawer_popover: Option<popover::DrawerPopover>,
    /// Pastes on their way to a pane's server, by request.
    file_stores: HashMap<Uuid, (SourceToken, file_transfer::StoreTarget)>,
    file_notices: Vec<file_transfer::FileNotice>,
    activity_serial: u64,
    /// The documents of the viewer panes that were shown, by pane.
    viewer_bar: Option<viewer::find::Bar>,
    awaited_place: Option<viewer::AwaitedPlace>,
    viewers: HashMap<PaneKey, viewer::ViewerPane>,
    edits: viewer::Edits,
    explorers: viewer::Explorers,
    html_trust: viewer::HtmlTrust,
    pages: HashMap<PaneKey, viewer::PagePane>,
    /// The picture of a viewer pane over the whole window.
    picture: Option<viewer::OpenPicture>,
    /// The local ports shared with hosts, as the local service has them.
    shares: Option<Arc<splitty_client_core::hub::SharesSnapshot>>,
    /// The dialogs of the local service's SSH questions.
    ssh_prompts: crate::askpass::Prompts,
    pending_notified: Option<(ScreenKey, PaneKey)>,
    /// Dropped files waiting for the user's Send.
    /// Dropped files waiting for the user's Send, with the directory of the
    /// pane they were dropped on, which can take them instead.
    file_drops: HashMap<
        Uuid,
        (
            Vec<terminal::PastedFile>,
            file_transfer::StoreTarget,
            Option<String>,
        ),
    >,
    /// Where Drawer rows that open a panel were last painted.
    drawer_anchors: Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>,
    remote_create_enqueues: HashMap<SourceId, RemoteScreenCreateRequest>,
    remote_create_follow: Option<RemoteScreenCreateRequest>,
    remote_create_latest: Option<remote_screen_create::RemoteCreateInterest>,
    remote_create_notice: Option<remote_screen_create::RemoteCreateNotice>,
    settings: Entity<SettingsView>,
    destination: Destination,
    host_connect_trigger: FocusHandle,
    host_browser_focus: FocusHandle,
    port_trigger: FocusHandle,
    settings_trigger: FocusHandle,
    _settings_subscription: Subscription,
    agents: agent::Agents,
    panes: HashMap<PaneKey, PaneView>,
    /// The hosts whose Screens show what was there before.
    away: HashMap<SourceId, host_sign::Away>,
    /// The window this view is, among the windows of the application.
    window_id: WindowId,
    /// The window shows one pane at a time (`compact`).
    compact: bool,
    /// The layout the worker was told last, and by which connection.
    compact_told: Option<(SourceToken, bool)>,
    /// The compact layout shows its list in place of the pane.
    compact_list: bool,
    /// Whether the window held a Screen since it opened or last emptied.
    held_screens: bool,
    commands: Commands,
    stopping: Arc<AtomicBool>,
    cleanup_complete: Arc<AtomicBool>,
    worker_finished: Arc<AtomicBool>,
    split_bounds: HashMap<LayoutKey, Bounds<Pixels>>,
    slot_bounds: HashMap<LayoutKey, Bounds<Pixels>>,
    /// What the next frame is wanted for, while screenshots are taken.
    wanted_frames: Vec<std::rc::Weak<screenshot::Wanted>>,
    /// Each group's empty tab bar space after its new-tab actions.
    tab_voids: HashMap<LayoutKey, Bounds<Pixels>>,
    tab_scrolls: HashMap<LayoutKey, TabScroll>,
    drawer_scroll: ScrollHandle,
    drawer_list: Rc<drawer::ListPosition>,
    drop_target: Option<DropTarget>,
    drop_motion_generation: u64,
    drop_motion_duration: Duration,
    drag: Option<ResizeDrag>,
    visible: Vec<PaneKey>,
    visible_screen: Option<ScreenKey>,
    visible_owner: Option<SourceToken>,
    visible_route_generation: u64,
    search_owner: Option<(PaneKey, Entity<Terminal>)>,
    visible_pending: bool,
    status: String,
    /// The start of the local backend, shown until the workspace arrives.
    startup: startup_page::Startup,
    appearance: NativeAppearance,
    tab_prefs: TabPrefs,
    /// Whether scrolled terminals show the control that returns to the bottom.
    scroll_to_bottom: bool,
    /// `terminal.allowOsc52Write` of the window's own settings, for every pane.
    clipboard_writes: bool,
    /// Which editor opens what when a pane's process asks.
    editor_prefs: splitty_client_core::native_workspace::EditorSettings,
    /// The themes and palettes the settings can name; reloaded with the
    /// settings view.
    themes: Rc<ThemeCatalog>,
    /// The file that keeps the applied appearance for the next start; `None`
    /// for a window that remembers nothing.
    appearance_memory: Option<AppearanceMemory>,
    /// The user's key bindings as this window applied them, and the file
    /// they are kept in; none in a start that keeps nothing of the app's.
    key_overrides: keymap::Overrides,
    keybindings: Option<keymap::KeybindingsFile>,
    appearance_error: Option<String>,
    appearance_generation: u64,
    /// The local service's settings this window applied last, which choices
    /// that wait for a write are drawn over.
    confirmed_appearance: Option<Arc<AppearanceSnapshot>>,
    appearance_choices: appearance_choices::AppearanceChoices,
    drawer_visible: bool,
    drawer_authoritative_pinned: bool,
    drawer_width: i32,
    /// The room of the pinned Drawer changes with each frame.
    drawer_moves: bool,
    drawer_edge_reveal: bool,
    drawer_overlay_open: bool,
    /// The overlay Drawer was opened by a keyboard command and closes when
    /// the keyboard leaves it.
    drawer_keyboard_reveal: bool,
    /// The keyboard focus of the Drawer's Screen list, on the row of
    /// `drawer_focus_row` or else of the shown Screen.
    drawer_focus: FocusHandle,
    drawer_focus_row: Option<ScreenKey>,
    drawer_edge_last: Option<(Point<Pixels>, Instant)>,
    drawer_edge_task: Option<Task<()>>,
    drawer_collapsed: HashSet<ScreenKey>,
    drawer_hovered: Option<ScreenKey>,
    /// The host group whose caption the pointer is over.
    drawer_host_hovered: Option<SourceId>,
    drawer_screen_menu: Option<ScreenKey>,
    notice: Option<(String, Instant)>,
    drawer_pane_hovered: Option<(ScreenKey, String)>,
    /// The Drawer Screen drag in progress or its held drop.
    drawer_drag: Option<ScreenDragSession>,
    drawer_host_drag: Option<ScreenDragSession<SourceId>>,
    drawer_host_press: Option<(SourceId, f32)>,
    drawer_host_slots: Rc<RefCell<HashMap<SourceId, RowSlot>>>,
    /// The last pressed Drawer row and its press height in list content coordinates.
    drawer_press: Option<(ScreenKey, f32)>,
    /// Drawer row slots measured at the last prepaint, without drag offsets.
    drawer_row_slots: Rc<RefCell<HashMap<ScreenKey, RowSlot>>>,
    drawer_pending: Option<PendingDrawerPin>,
    wheel_navigation: WheelNavigation,
    /// What the last row of clicks began on, where that was a group's header.
    header_click: Option<HeaderClick>,
    group_motion: Option<GroupMotion>,
    /// Where the shelf shows what is put aside, by its group or tab.
    shelf_bounds: HashMap<LayoutKey, Bounds<Pixels>>,
    /// The shelf itself, as drawn last.
    shelf_area: Option<Bounds<Pixels>>,
    /// What is being dragged can be put aside, so there is a shelf for it.
    shelf_wanted: bool,
    /// The zoom shown, ahead of the service's answer while steps are
    /// outstanding. `appearance.zoom` is what the layout was built with.
    zoom: PresentedZoom,
    zoom_feedback: Option<(String, Instant)>,
    profiles: Option<Arc<ShellProfilesSnapshot>>,
    profiles_error: Option<String>,
    profiles_generation: u64,
    profile_picker: Option<ProfilePicker>,
    template_dialog: Option<TemplateDialog>,
    palette: Option<palette::Palette>,
    /// The tabs and files that this window had last.
    recent: recent::Recent,
    voice: voice::State,
    pending_template_apply: Option<(Uuid, Uuid)>,
    tab_context_menu: Option<TabContextMenu>,
    terminal_menu: Option<TerminalMenu>,
    scratchpads: scratchpad::ScratchpadState,
    pending_transfer: Option<PendingTransfer>,
    float_order: HashMap<ScreenKey, Vec<String>>,
    float_viewport: Option<Bounds<Pixels>>,
    screen_viewport: Option<Bounds<Pixels>>,
    screen_motion: ScreenMotion,
    float_gesture: Option<FloatGesture>,
    pending_float: Option<PendingFloat>,
    desired_scheme: ColorScheme,
    sent_scheme: ColorScheme,
    scheme_pending: bool,
    _appearance_subscription: Subscription,
    _activation_subscription: Subscription,
    _focus_subscription: Subscription,
    _notification_visibility_subscription: Subscription,
    notifications: NotificationCenter,
    program_status_seen: ProgramStatusSeen,
    notification_settings_generation: u64,
    notification_settings_error: Option<String>,
    notification_window_active: bool,
    notification_window_visible: bool,
    view_watch: unread::ViewWatch,
    /// The window's visibility and focus, shared with the worker.
    presence: WindowPresenceCell,
    /// The latest PTY size of each session a route shows, by its connection.
    pty_sizes: HashMap<(SourceToken, String), PtySize>,
    _drawer_bounds_subscription: Subscription,
    /// GPUI refreshes even on a move that leaves the content size alone.
    last_bounds_change: Option<Instant>,
    ui_family: String,
    mono_family: String,
    rename: Option<RenameEditor>,
    /// Arranging the focused pane by keyboard, while on.
    arrange: Option<arrange::ArrangeMode>,
    rename_subscription: Option<Subscription>,
    pending_close: Option<PendingClose>,
    /// A close waiting for its service's assessment, before it asks or closes.
    assessing_close: Option<AssessingClose>,
    next_close_id: u64,
    _poll: Task<()>,
    started: Instant,
    smoke: bool,
    smoke_stage: u8,
    smoke_first: Option<String>,
    smoke_tab: Option<String>,
    smoke_screen: Option<String>,
    smoke_second_screen: Option<String>,
    smoke_initial: Option<Entity<Terminal>>,
    /// The Screen handed to another window and back, with its pane and the
    /// terminal view that has to come with it.
    smoke_moved: Option<(ScreenKey, PaneKey, EntityId)>,
    /// The key presses that ran a command before the window key was pressed.
    smoke_windows_keys: u64,
    smoke_markers: bool,
    smoke_hidden_output: bool,
    smoke_editor_reconciles: u64,
    smoke_editor_clean: Arc<AtomicBool>,
    smoke_terminal_inputs: Option<Arc<AtomicU64>>,
    smoke_last_input_pane: Option<Arc<Mutex<Option<String>>>>,
    smoke_shortcut_checks: Arc<AtomicU64>,
    smoke_shortcuts_clean: Arc<AtomicBool>,
    smoke_normal_input: Arc<AtomicBool>,
    outcome: Arc<AtomicBool>,
}
impl Workspace {
    pub(crate) fn refresh_desktop_appearance(&mut self, cx: &mut Context<Self>) {
        if self.appearance.system_style {
            self.appearance.apply_desktop(cx);
            self.appearance.apply_component_theme(cx);
            cx.notify();
        }
    }

    pub(crate) fn set_backdrop_image_error(
        &mut self,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.settings.update(cx, |settings, cx| {
            settings.set_backdrop_image_error(error, cx);
        });
    }

    fn selected_model(&self) -> Option<&SourceWorkspace> {
        let window = self.model.as_ref()?;
        window.source(window.shown_key()?.source_id())
    }

    fn local_model(&self) -> Option<&SourceWorkspace> {
        Some(self.model.as_ref()?.local_source())
    }

    fn model_for_source(&self, id: SourceId) -> Option<&SourceWorkspace> {
        self.model.as_ref()?.source(id)
    }

    fn is_remote_selected(&self) -> bool {
        self.current_screen_key().is_some_and(|screen| {
            self.model
                .as_ref()
                .is_some_and(|window| screen.source_id() != window.local_source().source_id())
        })
    }

    fn lifecycle_token(&self) -> Option<SourceToken> {
        Some(self.model.as_ref()?.lifecycle_token())
    }

    fn execution_token(&self, id: SourceId) -> Option<SourceToken> {
        self.model.as_ref()?.execution_token(id)
    }

    fn close_model(&self, plan: &ClosePlan) -> Option<&SourceWorkspace> {
        if plan.target == CloseTarget::Window {
            self.local_model()
        } else {
            self.model_for_source(plan.source_token()?.source_id())
        }
    }

    fn current_screen_key(&self) -> Option<ScreenKey> {
        self.model.as_ref()?.shown_key()
    }

    fn current_layout_key(&self, node: &str) -> Option<LayoutKey> {
        Some(self.current_screen_key()?.layout_key(node))
    }
    fn owns_surface(&self, source: SourceToken, screen: &ScreenKey) -> bool {
        self.model
            .as_ref()
            .is_some_and(|window| window.shown_key() == Some(screen.clone()))
            && self.selected_model().is_some_and(|model| {
                model.source_token() == source
                    && model.shown_screen_id() == Some(screen.screen_id())
                    && model.screen_key(screen.screen_id()) == *screen
            })
    }

    pub fn new(
        smoke: bool,
        outcome: Arc<AtomicBool>,
        backend: splitty_client_core::owned_service::LocalBackend,
        hosts: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Self, Worker, WorkerLink, mpsc::Receiver<Update>) {
        // A smoke run is a test and an explicit WSL target an isolated
        // preview: neither shows nor replaces what the app's windows remember.
        let remembers = !smoke && remembers_for(&backend);
        if !cfg!(test) {
            prompt::install(cx);
        }
        let (commands, receiver) = mpsc::channel(64);
        let (sender, updates) = mpsc::channel(64);
        let scheme = Self::window_scheme(window);
        let worker = Worker::start_with_backend(receiver, sender, scheme, backend, hosts);
        let link = WorkerLink {
            window: WindowId::FIRST,
            commands: Commands::new(commands, WindowId::FIRST),
            presence: worker.presence.clone(),
            stopping: worker.stop.clone(),
            cleanup_complete: worker.cleanup_complete.clone(),
            service_lost: worker.service_lost.clone(),
            worker_finished: worker.finished.clone(),
        };
        // The application's windows read the worker's stream through
        // `crate::windows`; this view polls nothing by itself.
        let shared = link.for_window(WindowId::FIRST, worker.presence.clone());
        let mut workspace = Self::assemble(smoke, outcome, link, Task::ready(()), window, cx);
        if remembers {
            workspace.remember_what_the_app_keeps(window, cx);
        }
        (workspace, worker, shared, updates)
    }

    /// Show the remembered look until the local service's arrives, and keep
    /// the look and the key bindings in the application's files.
    pub(crate) fn remember_what_the_app_keeps(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_appearance(
            AppearanceMemory::open(AppearanceMemory::default_path()),
            window,
            cx,
        );
        self.use_keybindings(
            keymap::KeybindingsFile::open(keymap::KeybindingsFile::default_path()),
            cx,
        );
    }

    /// Apply the bindings `file` holds and keep later changes in it.
    pub(crate) fn use_keybindings(
        &mut self,
        file: keymap::KeybindingsFile,
        cx: &mut Context<Self>,
    ) {
        self.keybindings = None;
        // Without a file nothing is written, so this cannot fail.
        let _ = self.apply_key_overrides(file.overrides().clone(), cx);
        self.keybindings = Some(file);
    }

    /// Apply `overrides` as the user's key bindings in every view and save
    /// them in the keybindings file of a start that keeps one. They apply
    /// also when the file cannot be written; the error says so.
    pub(super) fn apply_key_overrides(
        &mut self,
        overrides: keymap::Overrides,
        cx: &mut Context<Self>,
    ) -> std::io::Result<()> {
        crate::keys::set_keymap(
            keymap::Keymap::new(crate::keys::platform(cx), &overrides),
            cx,
        );
        crate::web_view::reserve_command_keys(cx);
        self.key_overrides = overrides.clone();
        // Every window of the application binds the same keys.
        cx.set_global(AppliedKeyOverrides(overrides.clone()));
        cx.refresh_windows();
        cx.notify();
        match &mut self.keybindings {
            Some(file) => file.save(overrides),
            None => Ok(()),
        }
    }

    /// Keep the applied appearance in `memory` from now on, and show what it
    /// holds until the local service's appearance arrives: the service may
    /// take seconds to start, and its settings stay the only source of what
    /// is shown afterwards.
    pub(crate) fn remember_appearance(
        &mut self,
        memory: AppearanceMemory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.appearance_generation == 0 {
            if let Some(remembered) = memory.stored() {
                let available_fonts = window.text_system().all_font_names();
                let mut next = NativeAppearance::from_remembered(
                    remembered,
                    Self::window_scheme(window),
                    &self.themes,
                    &available_fonts,
                    &self.ui_family,
                    &self.mono_family,
                );
                self.zoom = PresentedZoom::new(next.zoom);
                next.apply_desktop(cx);
                next.apply_component_theme(cx);
                self.appearance = next;
                cx.notify();
            }
        }
        self.appearance_memory = Some(memory);
    }

    /// A view that reads a queue of its own, as a view test builds one.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn new_with_worker(
        smoke: bool,
        outcome: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
        start_worker: impl FnOnce(
            mpsc::Receiver<WorkerCommand>,
            mpsc::Sender<Update>,
            ColorScheme,
        ) -> Worker,
    ) -> (Self, Worker) {
        // Tests answer the platform's prompt.
        if !cfg!(test) {
            prompt::install(cx);
        }
        let (commands, receiver) = mpsc::channel(64);
        let (sender, mut updates) = mpsc::channel(64);
        let initial_scheme = Self::window_scheme(window);
        let worker = start_worker(receiver, sender, initial_scheme);
        let link = WorkerLink {
            window: WindowId::FIRST,
            commands: Commands::new(commands, WindowId::FIRST),
            presence: worker.presence.clone(),
            stopping: worker.stop.clone(),
            cleanup_complete: worker.cleanup_complete.clone(),
            service_lost: worker.service_lost.clone(),
            worker_finished: worker.finished.clone(),
        };
        let stopping = worker.stop.clone();
        let poll = cx.spawn_in(window, async move |this, cx| {
            let maintenance = Duration::from_millis(16);
            let mut next_tick = Instant::now() + maintenance;
            let mut updates_open = true;
            let mut work_batches = 0_usize;
            let mut work_updates = 0_usize;
            loop {
                if stopping.load(Ordering::Acquire) {
                    break;
                }
                let now = Instant::now();
                let first = if now >= next_tick {
                    next_tick = now + maintenance;
                    None
                } else {
                    let timer = cx.background_executor().timer(next_tick - now);
                    if updates_open {
                        tokio::select! {
                            update = updates.recv() => {
                                if update.is_none() {
                                    updates_open = false;
                                }
                                update
                            }
                            _ = timer => {
                                next_tick = Instant::now() + maintenance;
                                None
                            }
                        }
                    } else {
                        timer.await;
                        next_tick = Instant::now() + maintenance;
                        None
                    }
                };
                let (paced, processed) = match this.update_in(cx, |this, window, cx| {
                    this.poll(first, &mut updates, window, cx)
                }) {
                    Ok(result) => result,
                    Err(_) => break,
                };
                if stopping.load(Ordering::Acquire) {
                    break;
                }
                if paced {
                    // Keep the existing 64-update/256 KiB output pacing under
                    // sustained traffic while small batches wake immediately.
                    cx.background_executor().timer(maintenance).await;
                    work_batches = 0;
                    work_updates = 0;
                } else if processed != 0 {
                    work_batches += 1;
                    work_updates += processed;
                    if work_batches >= 4 || work_updates >= 64 {
                        // Many small ready batches must still yield to GPUI.
                        cx.background_executor()
                            .timer(Duration::from_millis(1))
                            .await;
                        work_batches = 0;
                        work_updates = 0;
                    }
                }
            }
        });
        (
            Self::assemble(smoke, outcome, link, poll, window, cx),
            worker,
        )
    }

    /// A window of an application that reads the worker's one stream for all
    /// its windows (`crate::windows`): the view polls nothing by itself.
    pub(crate) fn new_in_app(
        smoke: bool,
        outcome: Arc<AtomicBool>,
        link: WorkerLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if !cfg!(test) {
            prompt::install(cx);
        }
        Self::assemble(smoke, outcome, link, Task::ready(()), window, cx)
    }

    fn assemble(
        smoke: bool,
        outcome: Arc<AtomicBool>,
        link: WorkerLink,
        poll: Task<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let WorkerLink {
            window: window_id,
            commands,
            presence,
            stopping,
            cleanup_complete,
            service_lost,
            worker_finished,
        } = link;
        agent::follow_service(service_lost, cx);
        presence.set(splitty_client_core::native_workspace::WindowPresence {
            visible: window.is_visible(),
            focused: window.is_window_active(),
        });
        let initial_scheme = Self::window_scheme(window);
        let entity = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = entity.update(cx, |this, cx| {
                this.request_window_close(window, cx);
            });
            false
        });
        let appearance_subscription = cx.observe_window_appearance(window, |this, window, _cx| {
            this.desired_scheme = Self::window_scheme(window);
            this.scheme_pending = this.desired_scheme != this.sent_scheme;
            this.flush_scheme();
        });
        // Tab moves focus by keyboard, which is when a focus ring helps.
        cx.intercept_keystrokes(|event, _, cx| {
            if event.keystroke.key == "tab" {
                set_focus_visible(true, cx);
            }
        })
        .detach();
        let activation_subscription = cx.observe_window_activation(window, |this, window, cx| {
            this.notification_window_active = window.is_window_active();
            this.window_presence_changed(window, cx);
            if window.is_window_active() {
                this.user_acted();
                crate::windows::Windows::activated(this.window_id, cx);
                this.refresh_own_daemon(cx);
                this.voice_window_entered(window, cx);
            }
            this.refresh_notification_watch(cx);
            if !window.is_window_active() && this.cancel_screen_drag() {
                cx.stop_active_drag(window);
                cx.notify();
            }
            if !window.is_window_active() {
                this.voice_window_left(cx);
                this.cancel_terminal_menu(window, cx);
                let changed = this.float_gesture.take().is_some() | this.screen_motion.clear();
                if changed {
                    cx.notify();
                }
            }
        });
        Self::follow_helper(window, cx);
        // What a viewer pane shows changes with its file, also what has the
        // keyboard there.
        let focus_subscription = cx.on_focus_lost(window, |this, window, cx| {
            let focused = this
                .selected_model()
                .and_then(SourceWorkspace::focused_pane);
            if focused.is_some_and(|pane| this.is_viewer_pane(pane)) {
                this.focus_current(window, cx);
            }
        });
        let notification_visibility_subscription =
            cx.observe_window_visibility(window, |this, _, window, cx| {
                this.notification_window_visible = window.is_visible();
                this.window_presence_changed(window, cx);
                this.refresh_notification_watch(cx);
            });
        let drawer_bounds_subscription = cx.observe_window_bounds(window, |this, window, cx| {
            this.last_bounds_change = Some(cx.background_executor().now());
            this.user_acted();
            if this.cancel_screen_drag() {
                cx.stop_active_drag(window);
                cx.notify();
            }
        });
        let typography = Theme::global(cx).tokens.typography;
        let ui_family = typography.sans.to_string();
        let mono_family = typography.mono.to_string();
        let available_fonts = window.text_system().all_font_names();
        let themes = Rc::new(ThemeCatalog::load(Some(
            &splitty_client_core::appearance::themes_dir(),
        )));
        let settings_themes = themes.clone();
        let workspace = cx.weak_entity();
        let settings =
            cx.new(|cx| SettingsView::new(settings_themes, available_fonts, workspace, window, cx));
        let settings_subscription = cx.subscribe_in(
            &settings,
            window,
            |this, _, event: &SettingsEvent, window, cx| match event {
                SettingsEvent::Close => this.close_settings(window, cx),
                SettingsEvent::Update {
                    connection_id,
                    request_id,
                    edit,
                } => {
                    let result = this
                        .local_model()
                        .filter(|model| model.connection_id() == *connection_id)
                        .ok_or_else(|| "Settings connection changed".to_owned())
                        .and_then(|model| {
                            this.commands
                                .try_send(WorkerCommand::new(
                                    model.source_token(),
                                    Command::UpdateSettings {
                                        connection: *connection_id,
                                        request_id: *request_id,
                                        edit: edit.clone(),
                                    },
                                ))
                                .map_err(|_| "Could not send settings change".to_owned())
                        });
                    match result {
                        // A sent choice of the window's look shows at once;
                        // its write result or readback settles it.
                        Ok(()) => {
                            if this.appearance_choices.submit(*request_id, edit) {
                                this.redraw_appearance(window, cx);
                            }
                        }
                        Err(reason) => this
                            .settings
                            .update(cx, |view, cx| view.reject_update(*request_id, reason, cx)),
                    }
                }
            },
        );
        Self {
            model: None,
            focus: cx.focus_handle(),
            hosts: HostsView::default(),
            ports: PortsView::default(),
            drawer_popover: None,
            file_stores: HashMap::new(),
            file_notices: Vec::new(),
            activity_serial: 0,
            viewer_bar: None,
            awaited_place: None,
            viewers: HashMap::new(),
            edits: Default::default(),
            explorers: Default::default(),
            html_trust: Default::default(),
            pages: HashMap::new(),
            picture: None,
            shares: None,
            ssh_prompts: Default::default(),
            pending_notified: None,
            file_drops: HashMap::new(),
            drawer_anchors: Rc::default(),
            remote_create_enqueues: HashMap::new(),
            remote_create_follow: None,
            remote_create_latest: None,
            remote_create_notice: None,
            settings,
            destination: Destination::Screens,
            host_browser_focus: cx.focus_handle(),
            host_connect_trigger: cx.focus_handle(),
            port_trigger: cx.focus_handle(),
            settings_trigger: cx.focus_handle(),
            _settings_subscription: settings_subscription,
            agents: Default::default(),
            panes: HashMap::new(),
            away: HashMap::new(),
            window_id,
            held_screens: false,
            compact: false,
            compact_told: None,
            compact_list: false,
            commands,
            stopping,
            cleanup_complete,
            worker_finished,
            split_bounds: HashMap::new(),
            slot_bounds: HashMap::new(),
            wanted_frames: Vec::new(),
            tab_voids: HashMap::new(),
            tab_scrolls: HashMap::new(),
            drawer_scroll: ScrollHandle::new(),
            drawer_list: Rc::default(),
            drop_target: None,
            drop_motion_generation: 0,
            drop_motion_duration: Duration::from_millis(70),
            drag: None,
            visible: Vec::new(),
            visible_screen: None,
            visible_owner: None,
            visible_route_generation: 0,
            search_owner: None,
            visible_pending: false,
            status: String::new(),
            startup: startup_page::Startup::default(),
            appearance: NativeAppearance::fallback(&ui_family),
            themes,
            appearance_memory: None,
            key_overrides: keymap::Overrides::default(),
            keybindings: None,
            tab_prefs: TabPrefs::default(),
            scroll_to_bottom: true,
            clipboard_writes: false,
            editor_prefs: Default::default(),
            appearance_error: None,
            appearance_generation: 0,
            confirmed_appearance: None,
            appearance_choices: Default::default(),
            drawer_visible: true,
            drawer_authoritative_pinned: true,
            drawer_width: 200,
            drawer_moves: false,
            drawer_edge_reveal: true,
            drawer_overlay_open: false,
            drawer_keyboard_reveal: false,
            drawer_focus: cx.focus_handle(),
            drawer_focus_row: None,
            drawer_edge_last: None,
            drawer_edge_task: None,
            drawer_collapsed: HashSet::new(),
            drawer_hovered: None,
            drawer_host_hovered: None,
            drawer_screen_menu: None,
            notice: None,
            drawer_pane_hovered: None,
            drawer_drag: None,
            drawer_host_drag: None,
            drawer_host_press: None,
            drawer_host_slots: Rc::default(),
            drawer_press: None,
            drawer_row_slots: Rc::default(),
            drawer_pending: None,
            wheel_navigation: WheelNavigation::default(),
            header_click: None,
            group_motion: None,
            shelf_bounds: HashMap::new(),
            shelf_area: None,
            shelf_wanted: false,
            zoom: PresentedZoom::new(Zoom::default()),
            zoom_feedback: None,
            profiles: None,
            profiles_error: None,
            profiles_generation: 0,
            profile_picker: None,
            template_dialog: None,
            palette: None,
            recent: recent::Recent::default(),
            voice: voice::State::default(),
            pending_template_apply: None,
            tab_context_menu: None,
            terminal_menu: None,
            scratchpads: scratchpad::ScratchpadState::default(),
            pending_transfer: None,
            float_order: HashMap::new(),
            float_viewport: None,
            screen_viewport: None,
            screen_motion: ScreenMotion::default(),
            float_gesture: None,
            pending_float: None,
            desired_scheme: initial_scheme,
            sent_scheme: initial_scheme,
            scheme_pending: false,
            _appearance_subscription: appearance_subscription,
            _activation_subscription: activation_subscription,
            _focus_subscription: focus_subscription,
            _notification_visibility_subscription: notification_visibility_subscription,
            notifications: NotificationCenter::default(),
            program_status_seen: ProgramStatusSeen::default(),
            notification_settings_generation: 0,
            notification_settings_error: None,
            notification_window_active: window.is_window_active(),
            notification_window_visible: window.is_visible(),
            view_watch: unread::ViewWatch::default(),
            presence,
            pty_sizes: HashMap::new(),
            _drawer_bounds_subscription: drawer_bounds_subscription,
            last_bounds_change: None,
            ui_family,
            mono_family,
            rename: None,
            arrange: None,
            rename_subscription: None,
            pending_close: None,
            assessing_close: None,
            next_close_id: window_id.ordinal() << 32,
            _poll: poll,
            started: Instant::now(),
            smoke,
            smoke_stage: 0,
            smoke_first: None,
            smoke_tab: None,
            smoke_screen: None,
            smoke_second_screen: None,
            smoke_initial: None,
            smoke_moved: None,
            smoke_windows_keys: 0,
            smoke_markers: false,
            smoke_hidden_output: false,
            smoke_editor_reconciles: 0,
            smoke_editor_clean: Arc::new(AtomicBool::new(false)),
            smoke_terminal_inputs: smoke.then(|| Arc::new(AtomicU64::new(0))),
            smoke_last_input_pane: smoke.then(|| Arc::new(Mutex::new(None))),
            smoke_shortcut_checks: Arc::new(AtomicU64::new(0)),
            smoke_shortcuts_clean: Arc::new(AtomicBool::new(true)),
            smoke_normal_input: Arc::new(AtomicBool::new(false)),
            outcome,
        }
    }
    /// Ends the application with every window, without a question.
    fn end_application(&mut self, cx: &mut Context<Self>) {
        self.cancel_remote_create_follow();
        restart::end_application(&self.stopping, cx);
    }
    /// Park every terminal view for the window that takes this one's Screens.
    fn park_terminals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.park_edits(cx);
        for (pane, mut view) in self.panes.drain() {
            let chat = view.leave(window, cx);
            crate::windows::Windows::park(pane, view.route, view.terminal, chat, cx);
        }
    }
    /// Ask the worker to remove this window; its Screens go to another one.
    /// The window closes when the worker says so.
    fn close_this_window(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.lifecycle_token() else {
            return;
        };
        if let Err(error) = self
            .commands
            .try_send(WorkerCommand::new(owner, Command::CloseWindow))
        {
            self.status = format!("Window not closed: {error}");
            cx.notify();
        }
    }
    /// A window whose last Screen was closed or moved away closes, unless it
    /// is the application's last.
    fn close_when_emptied(&mut self, cx: &mut Context<Self>) {
        let Some(model) = &self.model else {
            return;
        };
        if !model.opened().is_empty() {
            self.held_screens = true;
        } else if std::mem::take(&mut self.held_screens)
            && crate::windows::Windows::count(cx) > 1
            && !model.local_source().has_pending_creation()
        {
            self.close_this_window(cx);
        }
    }
    /// Show a Screen this window holds, as when its Drawer row is chosen.
    pub(crate) fn show_held_screen(
        &mut self,
        screen: ScreenKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .model
            .as_ref()
            .is_some_and(|model| model.opened().iter().any(|entry| entry.key() == &screen))
        {
            self.switch_screen_key(screen, window, cx);
        }
    }
    fn window_scheme(window: &Window) -> ColorScheme {
        match window.appearance() {
            WindowAppearance::Light | WindowAppearance::VibrantLight => ColorScheme::Light,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => ColorScheme::Dark,
        }
    }
    fn flush_scheme(&mut self) {
        if !self.scheme_pending {
            return;
        }
        let Some(model) = self.local_model() else {
            return;
        };
        if self
            .commands
            .try_send(WorkerCommand::new(
                model.source_token(),
                Command::SetColorScheme {
                    connection: model.connection_id(),
                    scheme: self.desired_scheme,
                },
            ))
            .is_ok()
        {
            self.sent_scheme = self.desired_scheme;
            self.scheme_pending = false;
        }
    }
    fn apply_appearance(
        &mut self,
        snapshot: &Arc<AppearanceSnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .local_model()
            .is_some_and(|model| model.connection_id() == snapshot.connection_id())
        {
            return;
        }
        if snapshot.generation() <= self.appearance_generation {
            return;
        }
        // Choices whose saved value this read shows give way to it; the
        // others stay drawn over it.
        let initial = self.appearance_generation == 0;
        let pinned_changed = snapshot.drawer().pinned != self.drawer_authoritative_pinned;
        self.appearance_choices.read(snapshot.generation());
        self.present_appearance(snapshot, true, window, cx);
        self.drawer_authoritative_pinned = snapshot.drawer().pinned;
        // A read already in flight can arrive after the click but before its
        // identified write result. Keep the submitted presentation until that
        // result settles; the local reader starts later reads after the write.
        // An unrelated settings read (theme, zoom, font) keeps each window's
        // own per-window Drawer pin state.
        if self.drawer_pending.is_none() && (initial || pinned_changed) {
            if self.drawer_visible != self.drawer_authoritative_pinned {
                self.wheel_navigation.reset();
            }
            self.drawer_visible = self.drawer_authoritative_pinned;
        }
        self.drawer_width = snapshot.drawer().sidebar_width.clamp(150, 400);
        if self.cancel_screen_drag() {
            cx.stop_active_drag(window);
        }
        self.drawer_edge_reveal = snapshot.drawer().edge_reveal;
        if self.drawer_visible {
            self.drawer_overlay_open = false;
        }
        self.scroll_to_bottom = snapshot.terminal().scroll_to_bottom();
        let scroll_to_bottom = self.scroll_to_bottom;
        self.clipboard_writes = snapshot.terminal().allow_osc52_write();
        let clipboard_writes = self.clipboard_writes;
        for view in self.panes.values() {
            view.terminal.update(cx, |terminal, cx| {
                terminal.set_scroll_to_bottom(scroll_to_bottom, cx);
                terminal.set_clipboard_writes(clipboard_writes);
            });
        }
        let agents = std::mem::replace(&mut self.tab_prefs, TabPrefs::read(snapshot)).agents;
        if agents != self.tab_prefs.agents {
            self.agents_switched(cx);
        }
        self.sync_chat_settings(cx);
        self.editor_prefs = snapshot.editors().clone();
        self.confirmed_appearance = Some(snapshot.clone());
        self.appearance_generation = snapshot.generation();
        if let Some(memory) = &mut self.appearance_memory {
            // Only the service's settings are remembered, never a choice
            // drawn over them. The next start falls back to the built-in
            // look if this fails.
            let _ = memory.remember(RememberedAppearance::from_snapshot(snapshot));
        }
        self.settings.update(cx, |view, cx| {
            view.set_snapshot(snapshot.clone(), window, cx)
        });
        self.sync_reconnect_hosts(cx);
        cx.emit(AppearanceSettled);
        cx.notify();
    }

    /// Draw the last confirmed settings again with the choices that still
    /// wait, after a choice was sent or dropped. Zoom stays as shown.
    fn redraw_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(snapshot) = self.confirmed_appearance.clone() {
            self.present_appearance(&snapshot, false, window, cx);
        }
    }

    /// Show `snapshot` with the outstanding appearance choices in place of
    /// its values: chrome, terminal colors and, for another terminal font or
    /// size, terminal metrics. The zoom of a snapshot that was just `read`
    /// goes to the presented zoom; otherwise the shown zoom stays. Neither
    /// the appearance generation nor the remembered appearance changes here.
    fn present_appearance(
        &mut self,
        snapshot: &AppearanceSnapshot,
        read: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let available_fonts = window.text_system().all_font_names();
        let mut next = NativeAppearance::from_snapshot(
            snapshot,
            &self.appearance_choices.values(),
            &self.themes,
            &available_fonts,
            &self.ui_family,
            &self.mono_family,
        );
        next.zoom = if read {
            // A read that arrives while zoom steps are outstanding does not
            // move the display back: what is shown stands until they settle.
            self.zoom.observe(next.zoom)
        } else {
            self.appearance.zoom
        };
        // Another terminal font restages every terminal at once; a zoom
        // change alone steps them as zoom does.
        if self.appearance.terminal_font != next.terminal_font
            || self.appearance.terminal_font_size != next.terminal_font_size
        {
            self.appearance.terminal_font = next.terminal_font.clone();
            self.appearance.terminal_font_size = next.terminal_font_size;
            self.apply_terminal_font(next.zoom, cx);
        }
        self.apply_zoom(next.zoom, window, cx);
        next.apply_desktop(cx);
        next.apply_component_theme(cx);
        let mut failure = None;
        for view in self.panes.values() {
            let applied = view.terminal.update(cx, |terminal, cx| {
                terminal.apply_presentation_style(
                    next.terminal_opacity,
                    (next.terminal_padding.x, next.terminal_padding.y),
                    next.terminal_line_height,
                    cx,
                );
                terminal.apply_colors(
                    next.terminal,
                    next.selection_foreground,
                    next.selection_background,
                    cx,
                )
            });
            if failure.is_none() {
                failure = applied.err();
            }
        }
        self.screen_motion.clear();
        self.appearance = next;
        self.appearance_error = failure;
        cx.notify();
    }

    fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.destination == Destination::Settings
            || self.pending_close.is_some()
            || self.rename.is_some()
            || self
                .template_dialog
                .as_ref()
                .is_some_and(|dialog| dialog.pending.is_some())
            || self.profile_picker.is_some()
            || self.tab_context_menu.is_some()
            || self.pending_template_apply.is_some()
            || self.drag.is_some()
            || self.float_gesture.is_some()
            || cx.has_active_drag()
        {
            return;
        }
        if self.template_dialog.is_some() {
            self.dismiss_templates(window, cx);
        }
        if self.destination == Destination::Hosts {
            self.show_screens(window, cx);
            if self.destination == Destination::Hosts {
                return;
            }
        }
        if !self.drawer_visible {
            self.drawer_overlay_open = true;
        }
        self.destination = Destination::Settings;
        self.cancel_remote_create_follow();
        self.wheel_navigation.reset();
        self.sync_visible(cx);
        // Files added to the themes directory since the last visit are offered.
        self.themes = Rc::new(ThemeCatalog::load(Some(
            &splitty_client_core::appearance::themes_dir(),
        )));
        let themes = self.themes.clone();
        self.settings.update(cx, |view, cx| {
            view.set_themes(themes, window, cx);
            view.focus(window, cx)
        });
        cx.notify();
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.destination != Destination::Settings {
            return;
        }
        self.destination = Destination::Screens;
        self.sync_visible(cx);
        if self.drawer_visible || self.drawer_overlay_open {
            self.settings_trigger.focus(window, cx);
        } else {
            self.focus_current(window, cx);
        }
        cx.notify();
    }

    pub(super) fn has_drawer_panel(&self) -> bool {
        self.destination != Destination::Screens || self.template_dialog.is_some()
    }

    pub(super) fn close_drawer_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.template_dialog.is_some() {
            self.dismiss_templates(window, cx);
        }
        if self.destination == Destination::Settings {
            self.close_settings(window, cx);
        } else if self.destination == Destination::Hosts {
            self.show_screens(window, cx);
        }
    }

    /// Whether this window currently keeps its Screen Drawer pinned open.
    pub(crate) fn drawer_pinned(&self) -> bool {
        self.drawer_visible
    }

    fn present_drawer_pin(&mut self, pinned: bool) {
        self.drawer_visible = pinned;
        self.drawer_overlay_open = !pinned;
        self.wheel_navigation.reset();
    }

    fn toggle_drawer(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.local_model() else {
            return;
        };
        if self.drawer_pending.is_some() {
            return;
        }
        let desired = !self.drawer_visible;
        // Pinning is per window. Persist the default `drawer.pinned` setting
        // when this is the only window, or when every open window now agrees on
        // a state different from the saved default.
        let persist = if crate::windows::Windows::count(cx) <= 1 {
            true
        } else {
            desired != self.drawer_authoritative_pinned
                && crate::windows::Windows::other_drawers_match(self.window_id, desired, cx)
        };
        if !persist {
            self.present_drawer_pin(desired);
            cx.notify();
            return;
        }
        let connection = model.connection_id();
        let owner = model.source_token();
        let request_id = Uuid::new_v4();
        if self
            .commands
            .try_send(WorkerCommand::new(
                owner,
                Command::SetDrawerVisibility {
                    connection,
                    request_id,
                    pinned: desired,
                },
            ))
            .is_ok()
        {
            self.drawer_pending = Some(PendingDrawerPin {
                owner,
                request_id,
                desired,
            });
            self.present_drawer_pin(desired);
        } else {
            self.status = "Could not send Drawer visibility change".into();
        }
        cx.notify();
    }

    fn apply_drawer_visibility(&mut self, result: DrawerVisibilityResult, cx: &mut Context<Self>) {
        let Some(pending) = self.drawer_pending else {
            return;
        };
        if pending.owner.connection_id() != result.connection_id
            || pending.request_id != result.request_id
            || self.lifecycle_token() != Some(pending.owner)
        {
            return;
        }
        self.drawer_pending = None;
        match result.outcome {
            DrawerVisibilityOutcome::Confirmed(pinned) => {
                self.drawer_authoritative_pinned = pinned;
                self.present_drawer_pin(pinned);
            }
            DrawerVisibilityOutcome::Rejected { reason } => {
                self.present_drawer_pin(self.drawer_authoritative_pinned);
                self.status = format!("Drawer update rejected: {reason}")
            }
            DrawerVisibilityOutcome::Uncertain { reason } => {
                self.present_drawer_pin(self.drawer_authoritative_pinned);
                self.status = format!("Drawer update uncertain: {reason}")
            }
        }
        cx.notify();
    }

    fn apply_zoom(&mut self, zoom: Zoom, window: &mut Window, cx: &mut Context<Self>) {
        if self.appearance.zoom == zoom {
            return;
        }
        if cx.has_active_drag() {
            cx.stop_active_drag(window);
        }
        self.drag = None;
        self.float_gesture = None;
        self.drop_target = None;
        self.split_bounds.clear();
        self.slot_bounds.clear();
        self.tab_voids.clear();
        gpui_kit::component::theme::Theme::update(cx, |theme| {
            theme.font_size = px(16. * zoom.window_scale());
        });
        let scale = zoom.terminal_scale(self.appearance.terminal_font_size);
        for view in self.panes.values() {
            view.terminal
                .update(cx, |terminal, cx| terminal.step_zoom(scale, cx));
        }
        self.appearance.zoom = zoom;
        cx.notify();
    }

    /// What terminals draw text in: the appearance's terminal font and size.
    fn terminal_font(&self) -> terminal::TerminalFont {
        terminal::TerminalFont {
            family: self
                .appearance
                .terminal_font
                .clone()
                .map(SharedString::from),
            size: self.appearance.terminal_font_size,
        }
    }

    /// Give every terminal the appearance's terminal font, at the scale
    /// `zoom` gives its size. Sessions and their output stay; each terminal
    /// measures the face again and reports a grid size that changed.
    fn apply_terminal_font(&mut self, zoom: Zoom, cx: &mut Context<Self>) {
        let font = self.terminal_font();
        let scale = zoom.terminal_scale(font.size);
        for view in self.panes.values() {
            view.terminal.update(cx, |terminal, cx| {
                terminal.set_font(font.clone(), scale, cx)
            });
        }
    }

    fn show_zoom_level(&mut self, zoom: Zoom) {
        self.zoom_feedback = Some((
            format!("Zoom {} %", (zoom.level() * 100.).round() as u32),
            Instant::now() + Duration::from_millis(1200),
        ));
    }

    /// Send a zoom action and show its step at once. The service's answer
    /// replaces what is shown when no step is outstanding any more.
    fn submit_zoom(&mut self, action: ZoomAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(model) = self.local_model() else {
            self.status = "Zoom is unavailable while the workspace starts".into();
            cx.notify();
            return;
        };
        let request_id = Uuid::new_v4();
        match self.commands.try_send(WorkerCommand::new(
            model.source_token(),
            Command::Zoom {
                connection: model.connection_id(),
                request_id,
                action,
            },
        )) {
            Ok(()) => {
                let zoom = self
                    .zoom
                    .step(request_id, action, &self.appearance.zoom_steps);
                self.apply_zoom(zoom, window, cx);
                self.show_zoom_level(zoom);
            }
            Err(error) => self.status = format!("Zoom request not sent: {error}"),
        }
        cx.notify();
    }

    fn apply_zoom_result(
        &mut self,
        result: ZoomResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .local_model()
            .is_some_and(|model| model.connection_id() == result.connection_id)
        {
            return;
        }
        let Some(zoom) = self.zoom.settle(result.request_id, &result.outcome) else {
            return;
        };
        if zoom != self.appearance.zoom {
            // The service holds another level than the steps led to, or the
            // write failed: show what it holds.
            self.apply_zoom(zoom, window, cx);
            self.show_zoom_level(zoom);
        }
        match result.outcome {
            ZoomOutcome::Confirmed(_) => {}
            ZoomOutcome::Rejected { reason } => self.status = format!("Zoom: {reason}"),
            ZoomOutcome::Uncertain { reason } => {
                self.status = format!("Zoom outcome uncertain: {reason}")
            }
        }
        cx.notify();
    }
    /// Questions are local hub work: answers go out on the window's own
    /// lifecycle, whichever Screen is shown.
    fn show_ssh_prompts(
        &mut self,
        list: &[splitty_client_core::native_workspace::SshPrompt],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (commands, owner) = (self.commands.clone(), self.lifecycle_token());
        let sink: crate::askpass::AnswerSink = std::rc::Rc::new(move |id, answer| {
            if let Some(owner) = owner {
                let _ = commands.try_send(WorkerCommand::new(
                    owner,
                    Command::AnswerSshPrompt { id, answer },
                ));
            }
        });
        if crate::device::remote_only(cx) {
            cx.default_global::<crate::askpass::Prompts>();
            cx.update_global::<crate::askpass::Prompts, _>(|prompts, cx| {
                prompts.show_in_place(list, &sink, window, cx)
            });
        } else if crate::windows::Windows::serving(cx) {
            // Every window hears of the questions; the application asks once.
            cx.default_global::<crate::askpass::Prompts>();
            cx.update_global::<crate::askpass::Prompts, _>(|prompts, cx| {
                prompts.show(list, &sink, cx)
            });
        } else {
            self.ssh_prompts.show(list, &sink, cx);
        }
    }
    fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        let Some(source) = self.selected_model().map(SourceWorkspace::source_token) else {
            return;
        };
        // Looking at another tab needs no host.
        let away = self.execution_token(source.source_id()) != Some(source);
        if away && !matches!(command, Command::Select { .. }) {
            self.tell_away(source.source_id(), cx);
            return;
        }
        self.send_captured(source, command, cx);
    }
    fn send_captured(&mut self, source: SourceToken, command: Command, cx: &mut Context<Self>) {
        let changes_screen = matches!(
            &command,
            Command::SwitchScreen(_) | Command::CycleScreen { .. } | Command::CreateScreen(_)
        );
        match self.commands.try_send(WorkerCommand::new(source, command)) {
            Ok(()) if changes_screen => self.cancel_remote_create_follow(),
            Ok(()) => {}
            Err(error) => {
                self.status = format!("Action not sent: {error}");
                cx.notify();
            }
        }
    }
    /// The page of a window without any Screen, local or of a host.
    fn render_no_screens_page(&self, cx: &mut Context<Self>) -> Div {
        if crate::device::remote_only(cx) {
            return self.render_empty_page(
                empty_page::EmptyPage {
                    id: "no-screens-page",
                    icon: IconName::Server,
                    title: "No Screens open",
                    detail: "Connect to a host to open its Screens or to create one there.",
                    action_id: "connect-host-empty",
                    action: "Connect to a Host",
                    shortcut: KeyCommand::ConnectHost,
                    disabled: self.local_model().is_none(),
                },
                cx,
                |this, window, cx| this.connect_host(window, cx),
            );
        }
        self.render_empty_page(
            empty_page::EmptyPage {
                id: "no-screens-page",
                icon: IconName::PanelsTopLeft,
                title: "No Screens open",
                detail: "Create a Screen to start a terminal.",
                action_id: "new-screen-empty",
                action: "New Screen",
                shortcut: KeyCommand::NewScreen,
                disabled: self
                    .local_model()
                    .is_none_or(SourceWorkspace::has_pending_create),
            },
            cx,
            |this, window, cx| {
                if this
                    .model
                    .as_ref()
                    .is_some_and(|model| model.opened().is_empty())
                {
                    this.create_screen(window, cx);
                }
            },
        )
    }
    /// A new Screen on the host of the shown one. Without a shown Screen the
    /// hosts are offered instead.
    fn create_screen_beside_the_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self
            .model
            .as_ref()
            .and_then(|model| Some(model.shown_key()?.source_id()));
        if !shown.is_some_and(|source| self.create_screen_on(source, window, cx)) {
            self.connect_host(window, cx)
        }
    }
    /// A new Screen on a host. Returns whether `source` is one.
    fn create_screen_on(
        &mut self,
        source: SourceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let capture = self.model.as_ref().and_then(|model| {
            let group = hosts::HostGroupTarget::capture(model, source)?;
            let target = model.host(source)?.action_target().clone();
            Some((group, target, model.source(source)?.source_token()))
        });
        let Some((group, target, source)) = capture else {
            return false;
        };
        if target.is_desktop() {
            // What is begun from afar belongs to the daemon there, which
            // outlasts the app. Its host may have to be connected for it.
            self.show_its_host(target.target(), window, cx);
            if let Some((host, source)) = self.popover_create_target(target.machine()) {
                self.create_remote_screen(None, &host, source, window, cx);
                self.close_drawer_popover(window, cx);
            }
            return true;
        }
        self.create_remote_screen(Some(&group), &target, source, window, cx);
        true
    }
    fn create_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_drawer_panel(window, cx);
        if self.destination != Destination::Screens || self.template_dialog.is_some() {
            return;
        }
        if crate::device::remote_only(cx) {
            return self.create_screen_beside_the_shown(window, cx);
        }
        let Some(model) = self.local_model() else {
            return;
        };
        if model.has_pending_create() {
            return;
        }
        // The service names it (`mux-protocol`, Server-Chosen Screen Names).
        self.send_captured(model.source_token(), Command::CreateScreen(None), cx);
    }
    fn switch_screen_key(
        &mut self,
        screen: ScreenKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .model
            .as_ref()
            .is_some_and(|model| model.opened().iter().any(|entry| entry.key() == &screen))
        {
            return;
        }
        self.close_drawer_panel(window, cx);
        if self.destination != Destination::Screens || self.template_dialog.is_some() {
            return;
        }
        self.float_gesture = None;
        self.tab_context_menu = None;
        if self.rename.is_some() {
            self.finish_rename(true, window, cx);
        }
        if self
            .model
            .as_ref()
            .is_some_and(|model| model.opened().iter().any(|entry| entry.key() == &screen))
        {
            if let Some(owner) = self.lifecycle_token() {
                self.send_captured(owner, Command::SwitchScreen(screen), cx);
            }
        }
    }
    fn start_captured_rename(
        &mut self,
        owner: SourceToken,
        source: SourceToken,
        screen: &ScreenKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_close.is_some()
            || !self.model.as_ref().is_some_and(|model| {
                rename_binding_current(model, owner, source, screen)
                    && model.source(screen.source_id()).is_some_and(|current| {
                        current.validate_screen_rename(screen.screen_id()).is_ok()
                    })
            })
        {
            return;
        }
        self.wheel_navigation.reset();
        self.tab_context_menu = None;
        self.close_profile_picker(window, cx);
        let name = self
            .model
            .as_ref()
            .and_then(|model| model.source(screen.source_id()))
            .and_then(|current| {
                current
                    .screens()
                    .iter()
                    .find(|info| info.id.as_str() == screen.screen_id())
            })
            .and_then(|info| info.name.as_deref())
            .unwrap_or("Screen")
            .to_owned();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        self.rename_subscription = Some(cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    this.finish_rename(true, window, cx);
                }
                _ => {}
            },
        ));
        self.rename = Some(RenameEditor {
            owner,
            screen: screen.clone(),
            source,
            input: input.clone(),
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.reveal_in_drawer(screen.clone());
        cx.notify();
    }

    fn start_rename(&mut self, screen: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((owner, source, screen_key)) = self.model.as_ref().and_then(|model| {
            let local = model.local_source();
            local
                .screens()
                .iter()
                .any(|info| info.id.as_str() == screen)
                .then(|| {
                    (
                        model.lifecycle_token(),
                        local.source_token(),
                        local.screen_key(screen),
                    )
                })
        }) else {
            return;
        };
        self.start_captured_rename(owner, source, &screen_key, window, cx);
    }
    fn finish_rename(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.rename.take() else {
            return;
        };
        self.rename_subscription = None;
        if save {
            let name = editor.input.read(cx).value().trim().to_owned();
            if !name.is_empty()
                && self.pending_close.is_none()
                && self.model.as_ref().is_some_and(|model| {
                    rename_binding_current(model, editor.owner, editor.source, &editor.screen)
                })
            {
                let validation = self
                    .model
                    .as_ref()
                    .and_then(|model| model.source(editor.screen.source_id()))
                    .expect("checked rename binding")
                    .validate_screen_rename_input(editor.screen.screen_id(), &name);
                match validation {
                    Ok(()) => self.send_captured(
                        editor.source,
                        Command::RenameScreen {
                            screen: editor.screen.screen_id().to_owned(),
                            connection: editor.source.connection_id(),
                            name,
                        },
                        cx,
                    ),
                    Err(error) => self.status = format!("Rename unavailable: {error}"),
                }
            }
        }
        self.end_keyboard_reveal(cx);
        self.focus_current(window, cx);
        cx.notify();
    }
    pub(crate) fn appearance(&self) -> &NativeAppearance {
        &self.appearance
    }
    /// Close this window. While the application has another one, the window
    /// closes with what it holds: its local Screens close, after their
    /// assessment, and the hosts' Screens are detached. The last window
    /// closes the application, after its assessment.
    pub(crate) fn request_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::windows::Windows::count(cx) > 1 && self.model.is_some() {
            if self.cleanup_complete.load(Ordering::Acquire)
                || self.worker_finished.load(Ordering::Acquire)
                || self.service_has_ended()
            {
                // Nobody is left to close or hand over anything.
                self.park_terminals(window, cx);
                crate::windows::Windows::closed(self.window_id, window, cx);
            } else {
                self.request_close_window_screens(window, cx);
            }
        } else {
            self.request_close(CloseTarget::Window, window, cx);
        }
    }
    /// Close the Screens this window holds; the emptied window then closes
    /// (`close_when_emptied`). One assessment covers its local Screens, and
    /// one question is asked when any of them ends something.
    fn request_close_window_screens(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(model) = &self.model else {
            return;
        };
        let local = model.local_source().source_id();
        let (locals, remotes): (Vec<ScreenKey>, Vec<ScreenKey>) = model
            .opened()
            .iter()
            .map(|entry| entry.key().clone())
            .partition(|key| key.source_id() == local);
        if locals.is_empty() {
            if remotes.is_empty() {
                // Nothing is held: the window only has to go.
                self.close_this_window(cx);
            }
            for screen in remotes {
                self.detach_remote_screen(screen, cx);
            }
            return;
        }
        self.wheel_navigation.reset();
        self.float_gesture = None;
        self.tab_context_menu = None;
        self.close_profile_picker(window, cx);
        self.dismiss_templates(window, cx);
        if self.pending_close.is_some() {
            self.status = "A close is still in progress".into();
            cx.notify();
            return;
        }
        let Some(model) = self.local_model() else {
            return;
        };
        let mut request_id = self.next_close_id;
        let mut plans = VecDeque::new();
        for screen in &locals {
            request_id = request_id.saturating_add(1);
            match model.assess_close(
                request_id,
                CloseTarget::Screen {
                    screen: screen.screen_id().to_owned(),
                },
            ) {
                Ok(plan) => plans.push_back(plan),
                Err(error) => {
                    self.status = error.to_string();
                    cx.notify();
                    return;
                }
            }
        }
        self.next_close_id = request_id;
        let scope = CloseScope::Screens {
            screen_ids: locals
                .iter()
                .map(|screen| screen.screen_id().into())
                .collect(),
        };
        self.assess_then_decide(
            plans,
            scope,
            CloseFollowUp::WindowScreens { remotes },
            window,
            cx,
        );
    }
    /// One decision for a window's local Screens: without anything that
    /// ends they close at once; otherwise one question offers to close
    /// them, to keep the window, or to hand its Screens to another window.
    fn decide_window_screens_close(
        &mut self,
        mut plans: VecDeque<ClosePlan>,
        remotes: Vec<ScreenKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = plans.len();
        let mut unresolved = 0;
        let mut unknown = false;
        let mut total = splitty_client_core::workspace::CloseAssessment::default();
        for plan in &plans {
            unresolved += plan.unresolved_count;
            let Some(assessment) = plan.impact.assessment() else {
                unknown = true;
                continue;
            };
            total.running += assessment.running;
            total.starting += assessment.starting;
            total.scratchpads += assessment.scratchpads;
            total.annotations = total.annotations.saturating_add(assessment.annotations);
        }
        let unsaved = self.unsaved_with(&plans, cx);
        let needs_confirmation = plans.iter().any(ClosePlan::needs_confirmation);
        let Some(first) = plans.pop_front() else {
            return;
        };
        if !needs_confirmation && unsaved.is_none() {
            for screen in remotes {
                self.detach_remote_screen(screen, cx);
            }
            self.submit_close_queued(first, false, plans, cx);
            return;
        }
        let screens = match count {
            1 => "Its Screen closes".to_owned(),
            count => format!("Its {count} Screens close"),
        };
        let detail = if !needs_confirmation {
            format!("{screens}.")
        } else if unresolved != 0 {
            format!("{screens}. Session state is still loading.")
        } else if unknown {
            format!("{screens}. {UNKNOWN_CLOSE_IMPACT}")
        } else {
            format!("{screens}. {}", impact_detail(&total))
        };
        let detail = with_unsaved(unsaved.as_ref(), detail);
        let saves = unsaved.map(|unsaved| unsaved.saves).unwrap_or_default();
        let answers = match saves.is_empty() {
            true => &WINDOW_CLOSE_ANSWERS[..3],
            false => WINDOW_CLOSE_ANSWERS,
        };
        let request_id = first.request_id;
        self.pending_close = Some(PendingClose {
            plan: first,
            prompting: true,
            queued: plans,
            confirmed: false,
        });
        self.asks_about_edits(cx);
        prompt::set_theme(&self.appearance, cx);
        let prompt = window.prompt(
            PromptLevel::Warning,
            "Close this window?",
            Some(&detail),
            answers,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = prompt.await.ok();
            if answer == Some(3) {
                viewer::save_all(&saves, cx).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if !this
                    .pending_close
                    .as_ref()
                    .is_some_and(|pending| pending.is_prompt_for(request_id))
                {
                    return;
                }
                let pending = this.pending_close.take().expect("checked prompt");
                let answer = match answer {
                    Some(1) if this.is_left_unsaved(&pending, true, cx) => None,
                    Some(3) if this.is_left_unsaved(&pending, false, cx) => None,
                    Some(3) => Some(1),
                    answer => answer,
                };
                if answer != Some(1) {
                    this.keeps_edits(&pending);
                }
                match answer {
                    Some(1 | 2) if this.service_has_ended() => {
                        this.request_window_close(window, cx);
                    }
                    // The Screens go to another window, and nothing ends.
                    Some(2) => this.close_this_window(cx),
                    Some(1) => {
                        match pending.resolve_prompt(this.close_model(&pending.plan), true) {
                            Ok(Some(plan)) => {
                                for screen in remotes {
                                    this.detach_remote_screen(screen, cx);
                                }
                                this.submit_close_queued(plan, true, pending.queued, cx);
                            }
                            Ok(None) => {}
                            Err(error) => this.status = error,
                        }
                    }
                    _ => {}
                }
                this.focus_current(window, cx);
                cx.notify();
            });
        })
        .detach();
    }
    /// Detach a host's Screen this window holds; its sessions stay on the host.
    fn detach_remote_screen(&mut self, screen: ScreenKey, cx: &mut Context<Self>) {
        let Some(owner) = self.lifecycle_token() else {
            return;
        };
        match self.commands.try_send(WorkerCommand::new(
            owner,
            Command::DetachRemoteScreen {
                screen: screen.clone(),
            },
        )) {
            Ok(()) => {
                self.cancel_remote_create_follow_for_detach(&screen);
                self.revoke_screen_links(&screen, cx);
            }
            Err(error) => {
                self.status = format!("Detach was not sent: {error}");
                cx.notify();
            }
        }
    }
    fn request_close(&mut self, target: CloseTarget, window: &mut Window, cx: &mut Context<Self>) {
        let source = if target == CloseTarget::Window {
            None
        } else {
            self.current_screen_key().map(|key| key.source_id())
        };
        self.request_close_from(target, source, window, cx);
    }
    fn request_close_from(
        &mut self,
        target: CloseTarget,
        source: Option<SourceId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.wheel_navigation.reset();
        self.float_gesture = None;
        self.tab_context_menu = None;
        self.close_profile_picker(window, cx);
        self.dismiss_templates(window, cx);
        // While the WSL target is prepared the worker reads no commands yet;
        // its stop ends the preparation.
        if target == CloseTarget::Window
            && (self.cleanup_complete.load(Ordering::Acquire)
                || self.worker_finished.load(Ordering::Acquire)
                || self.service_has_ended()
                || (self.model.is_none() && self.startup.preparing()))
        {
            if !self.asks_before_end(|this, _, cx| this.end_application(cx), window, cx) {
                self.end_application(cx);
            }
            return;
        }
        if self.close_blocks(&target) {
            return;
        }
        let request_id = self.next_close_id.saturating_add(1);
        let plan = match if target == CloseTarget::Window {
            self.local_model()
        } else {
            source.and_then(|source| self.model_for_source(source))
        } {
            Some(model) => model.assess_close(request_id, target.clone()),
            None if target == CloseTarget::Window => Ok(ClosePlan::startup_window(request_id)),
            None => return,
        };
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        self.next_close_id = request_id;
        let remote_terminate = matches!(&target, CloseTarget::Screen { .. })
            && source.is_some_and(|source| {
                self.model
                    .as_ref()
                    .is_some_and(|model| source != model.local_source().source_id())
            });
        let scope = close_scope(&plan.target);
        self.assess_then_decide(
            VecDeque::from([plan]),
            scope,
            CloseFollowUp::Single {
                source,
                remote_terminate,
            },
            window,
            cx,
        );
    }

    /// Whether another close comes first. The end of the app does not wait for
    /// a pane or Screen that the service has yet to confirm: it may stand still.
    fn close_blocks(&self, target: &CloseTarget) -> bool {
        self.pending_close.as_ref().is_some_and(|pending| {
            pending.prompting
                || *target != CloseTarget::Window
                || pending.plan.target == CloseTarget::Window
        })
    }

    /// Asks the service of `plans` what closing `scope` ends, then decides
    /// (`mux-protocol`, Close Assessment). A plan without a source, the
    /// window before discovery, and a command that cannot be sent decide at
    /// once with a generic question; an answer that does not come in time
    /// does too. A newer close request replaces one still waiting.
    fn assess_then_decide(
        &mut self,
        plans: VecDeque<ClosePlan>,
        scope: CloseScope,
        follow_up: CloseFollowUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(last) = plans.back() else {
            return;
        };
        let request_id = last.request_id;
        let Some(source) = last.source_token() else {
            self.decide_close(plans, follow_up, &CloseImpact::Unknown, window, cx);
            return;
        };
        if self
            .commands
            .try_send(WorkerCommand::new(
                source,
                Command::AssessClose { request_id, scope },
            ))
            .is_err()
        {
            self.decide_close(plans, follow_up, &CloseImpact::Unknown, window, cx);
            return;
        }
        self.assessing_close = Some(AssessingClose {
            source,
            request_id,
            plans,
            follow_up,
        });
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(CLOSE_ASSESSMENT_WAIT).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.close_assessed(source, request_id, CloseImpact::Unknown, window, cx);
            });
        })
        .detach();
    }

    /// The service's answer for the close waiting for it; any other answer
    /// is stale and ignored.
    fn close_assessed(
        &mut self,
        source: SourceToken,
        request_id: u64,
        impact: CloseImpact,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.template_replacement_assessed(source, request_id, &impact) {
            cx.notify();
            return;
        }
        if !self
            .assessing_close
            .as_ref()
            .is_some_and(|waiting| waiting.source == source && waiting.request_id == request_id)
        {
            return;
        }
        let waiting = self.assessing_close.take().expect("matched assessment");
        if waiting
            .plans
            .back()
            .is_none_or(|plan| self.close_blocks(&plan.target))
        {
            return;
        }
        self.decide_close(waiting.plans, waiting.follow_up, &impact, window, cx);
        cx.notify();
    }

    /// Nobody is left to assess a close once the service has ended, and nothing
    /// that it could end. So one of the window or the application goes ahead.
    fn close_unassessed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(waiting) = self.assessing_close.take() else {
            return;
        };
        let target = waiting.plans.back().map(|plan| &plan.target);
        if matches!(waiting.follow_up, CloseFollowUp::WindowScreens { .. }) {
            self.request_window_close(window, cx);
        } else if target == Some(&CloseTarget::Window) {
            self.request_close(CloseTarget::Window, window, cx);
        }
    }

    fn decide_close(
        &mut self,
        plans: VecDeque<ClosePlan>,
        follow_up: CloseFollowUp,
        impact: &CloseImpact,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let plans: VecDeque<_> = plans
            .into_iter()
            .map(|plan| plan.with_impact(impact))
            .collect();
        match follow_up {
            CloseFollowUp::Single {
                source,
                remote_terminate,
            } => {
                if let Some(plan) = plans.into_iter().next() {
                    self.decide_single_close(plan, source, remote_terminate, window, cx);
                }
            }
            CloseFollowUp::Tabs { titles } => self.decide_tabs_close(plans, &titles, window, cx),
            CloseFollowUp::WindowScreens { remotes } => {
                self.decide_window_screens_close(plans, remotes, window, cx)
            }
        }
    }

    fn decide_single_close(
        &mut self,
        plan: ClosePlan,
        source: Option<SourceId>,
        remote_terminate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unsaved = self.unsaved_with([&plan], cx);
        let is_agreed = self.has_agreed_to(&plan);
        let ends_app = plan.target == CloseTarget::Window;
        let devices = self.devices_lose().filter(|_| ends_app);
        if is_agreed || !plan.needs_confirmation() && devices.is_none() {
            let Some(unsaved) = unsaved else {
                self.submit_close(plan, is_agreed, cx);
                return;
            };
            let (title, answers) = unsaved.question();
            let prompt = ClosePrompt {
                title,
                detail: &unsaved.says,
                answers,
                saves: unsaved.saves,
            };
            self.prompt_close(plan, VecDeque::new(), prompt, window, cx);
            return;
        }
        let target = plan.target.clone();
        let assessment = plan.impact.assessment();
        // Annotations end with their viewer pane: that is asked with its own words.
        if let Some(notes) = assessment
            .filter(|_| plan.unresolved_count == 0 && devices.is_none())
            .filter(|a| a.running == 0 && a.starting == 0 && a.scratchpads == 0)
            .map(|a| a.annotations as usize)
            .filter(|notes| *notes != 0)
        {
            let comments = comments_end(notes);
            let (title, detail) = match &target {
                CloseTarget::Pane { .. } => {
                    ("Close this document?", format!("{comments} with it."))
                }
                _ => (
                    "Close this Screen?",
                    format!("{comments} with its documents."),
                ),
            };
            let detail = with_unsaved(unsaved.as_ref(), detail);
            let saves = unsaved.map(|unsaved| unsaved.saves).unwrap_or_default();
            self.prompt_close(
                plan,
                VecDeque::new(),
                ClosePrompt {
                    title,
                    detail: &detail,
                    answers: close_answers(&saves),
                    saves,
                },
                window,
                cx,
            );
            return;
        }
        let title = match &target {
            CloseTarget::Pane { .. } => "Close terminal pane?".to_owned(),
            CloseTarget::Screen { screen } if remote_terminate => {
                let name = source
                    .and_then(|source| self.model.as_ref()?.source(source))
                    .and_then(|current| {
                        current
                            .screens()
                            .iter()
                            .find(|info| info.id.as_str() == screen.as_str())
                    })
                    .and_then(|info| info.name.as_deref());
                match name {
                    Some(name) => format!("Terminate {}?", hosts::display(name)),
                    None => "Terminate this Screen?".to_owned(),
                }
            }
            CloseTarget::Screen { .. } => "Close Screen?".to_owned(),
            CloseTarget::Window => "End this local workspace?".to_owned(),
        };
        let lost = assessment.map(impact_detail).unwrap_or_default();
        let detail = if remote_terminate {
            let host = source
                .and_then(|source| self.model.as_ref()?.machine(source))
                .unwrap_or("host");
            let sessions = plan
                .affected
                .iter()
                .filter_map(|affected| match &affected.identity {
                    CloseIdentity::Session { session, .. } => Some(session.as_str()),
                    CloseIdentity::Pane {
                        session: Some(session),
                        ..
                    } => Some(session.as_str()),
                    _ => None,
                })
                .collect::<BTreeSet<_>>();
            let ends = match sessions.len() {
                0 => "Ends the Screen".to_owned(),
                1 => "Ends 1 terminal".to_owned(),
                count => format!("Ends {count} terminals"),
            };
            let busy = match plan.running_count() {
                0 => String::new(),
                1 => " 1 is still running a command.".to_owned(),
                count => format!(" {count} are still running a command."),
            };
            let extra = assessment
                .map(|a| impact_extras(a, false))
                .unwrap_or_default();
            format!("{ends} on {}.{busy}{extra}", hosts::display(host))
        } else if target == CloseTarget::Window {
            let ends = format!(
                "Ends all local terminal sessions.{}",
                assessment
                    .map(|a| impact_extras(a, false))
                    .unwrap_or_default()
            );
            match &devices {
                Some(devices) => format!("{devices} {ends}"),
                None => ends,
            }
        } else if plan.unresolved_count != 0 {
            "Session state is still loading.".to_owned()
        } else if assessment.is_none() {
            UNKNOWN_CLOSE_IMPACT.to_owned()
        } else {
            lost
        };
        let detail = with_unsaved(unsaved.as_ref(), detail);
        let saves = unsaved.map(|unsaved| unsaved.saves).unwrap_or_default();
        self.prompt_close(
            plan,
            VecDeque::new(),
            ClosePrompt {
                title: &title,
                detail: &detail,
                answers: match (remote_terminate, saves.is_empty()) {
                    (true, true) => &["Cancel", "Terminate"],
                    (true, false) => &["Cancel", "Terminate", "Save and terminate"],
                    (false, _) => close_answers(&saves),
                },
                saves,
            },
            window,
            cx,
        );
    }

    /// Shows one confirmation for `plan` and its queued closes; only the
    /// confirming answer submits them, after validating each again.
    fn prompt_close(
        &mut self,
        plan: ClosePlan,
        queued: VecDeque<ClosePlan>,
        prompt: ClosePrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request_id = plan.request_id;
        // Only the end of the app comes before a close that the service has
        // yet to confirm. The tabs that were to follow it then stay open.
        let earlier = self.pending_close.take();
        let left = earlier.map_or(0, |earlier| earlier.queued.len());
        self.pending_close = Some(PendingClose {
            plan,
            prompting: true,
            queued,
            confirmed: false,
        });
        self.asks_about_edits(cx);
        prompt::set_theme(&self.appearance, cx);
        let level = match prompt.answers == viewer::SAVE_ANSWERS {
            true => PromptLevel::Info,
            false => PromptLevel::Warning,
        };
        let saves = prompt.saves;
        let saving = (!saves.is_empty()).then(|| prompt.answers.len() - 1);
        let prompt = window.prompt(level, prompt.title, Some(prompt.detail), prompt.answers, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = prompt.await.ok();
            let saves_first = answer.is_some() && answer == saving;
            if saves_first {
                viewer::save_all(&saves, cx).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let is_asked = |pending: &PendingClose| pending.is_prompt_for(request_id);
                let Some(pending) = this.pending_close.take_if(|it| is_asked(it)) else {
                    return;
                };
                let confirmed = (saves_first || answer == Some(1))
                    && !this.is_left_unsaved(&pending, !saves_first, cx);
                if !confirmed {
                    this.keeps_edits(&pending);
                }
                let is_over = this.worker_finished.load(Ordering::Acquire)
                    || this.cleanup_complete.load(Ordering::Acquire)
                    || this.service_has_ended();
                if confirmed && is_over && pending.plan.target == CloseTarget::Window {
                    // Nobody is left to approve it.
                    return this.end_application(cx);
                }
                let decision = pending.resolve_prompt(this.close_model(&pending.plan), confirmed);
                let queued = pending.queued;
                match decision {
                    Ok(Some(plan)) => this.submit_close_queued(plan, true, queued, cx),
                    Ok(None) if left > 0 => this.status = tabs_stayed_open(left),
                    Ok(None) => {}
                    Err(error) => this.status = error,
                }
                this.focus_current(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The application ends, unless they have gone on writing since they
    /// agreed to that.
    fn end_as_agreed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending = self.pending_close.take();
        let has_new = pending.is_some_and(|it| self.edits_since(&it.plan, cx).is_some());
        let ends = |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            this.end_application(cx);
        };
        if !has_new || !self.asks_before_end(ends, window, cx) {
            self.end_application(cx);
        }
    }

    /// It was asked and stays open. Another question may be open elsewhere, and
    /// its answer is not meant for what was written since.
    fn keeps_edits(&mut self, pending: &PendingClose) {
        for plan in std::iter::once(&pending.plan).chain(&pending.queued) {
            self.give_up_edits(plan, false);
        }
    }

    /// Whether something of this close is not saved after all, or with `is_new`
    /// was written after the question. It stays open then.
    fn is_left_unsaved(
        &mut self,
        pending: &PendingClose,
        is_new: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut plans = std::iter::once(&pending.plan).chain(&pending.queued);
        let left = match is_new {
            true => plans.find_map(|plan| self.edits_since(plan, cx)),
            false => self.unsaved_with(plans, cx),
        };
        if let Some(left) = &left {
            self.status = format!("Not closed: {}", left.says);
        }
        left.is_some()
    }

    /// Closes several tabs of one captured Screen. Every pane is assessed
    /// now; busy or unresolved ones get one confirmation for all of them.
    /// The closes then run one after another through the single-pane close,
    /// each validated again when it is submitted, and the first rejection
    /// leaves the remaining tabs open.
    fn request_close_tabs_captured(
        &mut self,
        source: SourceToken,
        screen: &str,
        panes: Vec<String>,
        titles: &HashMap<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self
            .model_for_source(source.source_id())
            .filter(|model| model.source_token() == source)
        else {
            return;
        };
        if panes.is_empty() || !self.owns_surface(source, &model.screen_key(screen)) {
            return;
        }
        self.wheel_navigation.reset();
        self.float_gesture = None;
        self.tab_context_menu = None;
        self.close_profile_picker(window, cx);
        self.dismiss_templates(window, cx);
        if self.pending_close.is_some() {
            self.status = "A close is still in progress".into();
            cx.notify();
            return;
        }
        let model = self
            .model_for_source(source.source_id())
            .expect("checked source");
        let mut request_id = self.next_close_id;
        let mut plans = VecDeque::new();
        for pane in panes {
            request_id = request_id.saturating_add(1);
            match model.assess_close(
                request_id,
                CloseTarget::Pane {
                    screen: screen.to_owned(),
                    pane,
                },
            ) {
                Ok(plan) => plans.push_back(plan),
                Err(error) => {
                    self.status = error.to_string();
                    cx.notify();
                    return;
                }
            }
        }
        self.next_close_id = request_id;
        let scope = tabs_close_scope(
            screen,
            plans.iter().filter_map(|plan| match &plan.target {
                CloseTarget::Pane { pane, .. } => Some(pane.as_str()),
                _ => None,
            }),
        );
        self.assess_then_decide(
            plans,
            scope,
            CloseFollowUp::Tabs {
                titles: titles.clone(),
            },
            window,
            cx,
        );
    }

    /// One decision for several tabs: one confirmation when any of them
    /// asks, and none of them closes on "Keep open".
    fn decide_tabs_close(
        &mut self,
        mut plans: VecDeque<ClosePlan>,
        titles: &HashMap<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = plans.len();
        let mut running = 0;
        let mut busy_tabs = Vec::new();
        let mut unresolved = 0;
        let mut unknown = false;
        let mut total = splitty_client_core::workspace::CloseAssessment::default();
        for plan in &plans {
            unresolved += plan.unresolved_count;
            let Some(assessment) = plan.impact.assessment() else {
                unknown = true;
                continue;
            };
            running += assessment.running as usize;
            total.running += assessment.running;
            total.starting += assessment.starting;
            total.scratchpads += assessment.scratchpads;
            total.annotations = total.annotations.saturating_add(assessment.annotations);
            if let (true, CloseTarget::Pane { pane, .. }) = (assessment.running != 0, &plan.target)
            {
                busy_tabs.push(
                    titles
                        .get(pane)
                        .cloned()
                        .unwrap_or_else(|| "Terminal".into()),
                );
            }
        }
        let unsaved = self.unsaved_with(&plans, cx);
        let needs_confirmation = plans.iter().any(ClosePlan::needs_confirmation);
        let Some(first) = plans.pop_front() else {
            return;
        };
        if !needs_confirmation && unsaved.is_none() {
            self.submit_close_queued(first, false, plans, cx);
            return;
        }
        let only_unsaved = unsaved.as_ref().filter(|_| !needs_confirmation);
        let only_unsaved = only_unsaved.map(viewer::Unsaved::question);
        let title = if let Some((title, _)) = only_unsaved {
            title.to_owned()
        } else if count == 1 {
            "Close terminal pane?".to_owned()
        } else {
            format!("Close {count} tabs?")
        };
        let only_notes = !unknown
            && unresolved == 0
            && total.running == 0
            && total.starting == 0
            && total.scratchpads == 0
            && total.annotations != 0;
        let detail = if !needs_confirmation {
            String::new()
        } else if only_notes {
            format!(
                "{} with these documents.",
                comments_end(total.annotations as usize)
            )
        } else if unresolved != 0 {
            "Session state is still loading.".to_owned()
        } else if unknown {
            UNKNOWN_CLOSE_IMPACT.to_owned()
        } else if running != 0 {
            let mut names = busy_tabs
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            if busy_tabs.len() > 3 {
                names.push_str(&format!(" and {} more", busy_tabs.len() - 3));
            }
            format!(
                "Running sessions: {running} ({names}){}",
                impact_extras(&total, true)
            )
        } else {
            impact_detail(&total)
        };
        let detail = with_unsaved(unsaved.as_ref(), detail);
        let saves = unsaved.map(|unsaved| unsaved.saves).unwrap_or_default();
        self.prompt_close(
            first,
            plans,
            ClosePrompt {
                title: &title,
                detail: &detail,
                answers: only_unsaved.map_or_else(|| close_answers(&saves), |(_, it)| it),
                saves,
            },
            window,
            cx,
        );
    }

    /// Submits the next queued close once the previous one settled, if its
    /// Screen is still the shown one and its impact is still what was decided.
    fn continue_close_queue(
        &mut self,
        mut queued: VecDeque<ClosePlan>,
        confirmed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(plan) = queued.pop_front() else {
            self.focus_current(window, cx);
            cx.notify();
            return;
        };
        let check = match (&plan.target, plan.source_token(), self.close_model(&plan)) {
            (CloseTarget::Pane { screen, .. }, Some(source), Some(model))
                if self.owns_surface(source, &model.screen_key(screen)) =>
            {
                model
                    .validate_close(&plan, confirmed)
                    .map_err(|error| error.to_string())
            }
            // A closing window's Screens: each is one this window holds,
            // shown or not.
            (CloseTarget::Screen { screen }, Some(source), Some(model))
                if model.source_token() == source
                    && self.holds_screen(&model.screen_key(screen)) =>
            {
                model
                    .validate_close(&plan, confirmed)
                    .map_err(|error| error.to_string())
            }
            _ => Err("The Screen changed".to_owned()),
        };
        // They have gone on writing since they agreed.
        let check = check.and_then(|()| match self.edits_since(&plan, cx) {
            Some(unsaved) => Err(unsaved.says.trim_end_matches('.').to_owned()),
            None => Ok(()),
        });
        match check {
            Ok(()) => self.submit_close_queued(plan, confirmed, queued, cx),
            Err(error) => {
                self.status = format!("{error}; {}", tabs_stayed_open(queued.len() + 1));
                self.focus_current(window, cx);
                cx.notify();
            }
        }
    }

    fn request_close_captured(
        &mut self,
        source: SourceToken,
        target: CloseTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .model_for_source(source.source_id())
            .is_some_and(|model| model.source_token() == source)
        {
            return;
        }
        let screen = match &target {
            CloseTarget::Pane { screen, .. } | CloseTarget::Screen { screen } => {
                Some(screen.as_str())
            }
            CloseTarget::Window => None,
        };
        if screen.is_some_and(|screen| {
            !self.owns_surface(
                source,
                &self
                    .model_for_source(source.source_id())
                    .expect("checked source")
                    .screen_key(screen),
            )
        }) {
            return;
        }
        self.request_close(target, window, cx);
    }
    fn submit_close(&mut self, plan: ClosePlan, confirmed: bool, cx: &mut Context<Self>) {
        self.submit_close_queued(plan, confirmed, VecDeque::new(), cx);
    }
    fn submit_close_queued(
        &mut self,
        plan: ClosePlan,
        confirmed: bool,
        queued: VecDeque<ClosePlan>,
        cx: &mut Context<Self>,
    ) {
        // Its stop ends the start, and whatever has come of that by then.
        if confirmed
            && plan.target == CloseTarget::Window
            && self.model.is_none()
            && self.startup.starts_backend()
        {
            self.end_application(cx);
            return;
        }
        match admit_close(&self.commands, plan, confirmed) {
            Ok(mut pending) => {
                pending.queued = queued;
                if pending.plan.target == CloseTarget::Window {
                    self.cancel_remote_create_follow();
                }
                self.revoke_close_links(&pending.plan, cx);
                if confirmed {
                    self.give_up_edits(&pending.plan, true);
                }
                self.pending_close = Some(pending);
            }
            Err(error) => {
                self.pending_close = None;
                self.status = error;
            }
        }
        cx.notify();
    }
    fn request_close_screen(
        &mut self,
        screen: ScreenKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .model
            .as_ref()
            .is_some_and(|model| model.opened().iter().any(|entry| entry.key() == &screen))
        {
            return;
        }
        let source = screen.source_id();
        if self
            .model
            .as_ref()
            .is_some_and(|model| source != model.local_source().source_id())
        {
            self.detach_remote_screen(screen, cx);
        } else {
            self.request_close_from(
                CloseTarget::Screen {
                    screen: screen.screen_id().to_owned(),
                },
                Some(source),
                window,
                cx,
            );
        }
    }
    fn request_terminate_screen(
        &mut self,
        captured: SourceToken,
        screen: ScreenKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.execution_token(screen.source_id()) != Some(captured) {
            return;
        }
        let source = screen.source_id();
        self.request_close_from(
            CloseTarget::Screen {
                screen: screen.screen_id().to_owned(),
            },
            Some(source),
            window,
            cx,
        );
    }
    fn ensure_pane(
        &mut self,
        route: TerminalToken,
        screen: ScreenKey,
        generation: u64,
        origin: terminal::LinkOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = route.pane_key();
        let capture = ResizeCapture {
            route: route.clone(),
            screen,
            route_generation: generation,
        };
        if self.panes.get(&key).is_some_and(|v| v.capture == capture) {
            return;
        }
        let pending_resize = Arc::new(Mutex::new(None));
        let commands = workspace_terminal_commands(
            self.commands.clone(),
            capture.clone(),
            pending_resize.clone(),
            self.smoke_terminal_inputs.clone(),
            self.smoke_last_input_pane.clone(),
        );
        if let Some(view) = self.panes.get_mut(&key) {
            if view.route.session_id() == route.session_id() {
                if view.route == route {
                    view.terminal.update(cx, |terminal, cx| {
                        terminal.replace_commands(commands);
                        terminal.invalidate_size_report(cx);
                    });
                } else {
                    // The same terminal on another connection of its host.
                    view.terminal
                        .update(cx, |terminal, cx| terminal.rejoin(commands, cx));
                    view._subscriptions =
                        Self::subscribe_terminal(&view.terminal, &route, window, cx);
                    view.follow_route(&route, cx);
                }
                view.capture = capture;
                view.pending_resize = pending_resize;
                let terminal = view.terminal.clone();
                self.apply_known_pty_size(&route, &terminal, cx);
                return;
            }
            view.terminal
                .update(cx, |terminal, _| terminal.cancel_pointer());
        }
        let colors = self.appearance.terminal;
        let terminal_font = self.terminal_font();
        let terminal_scale = self.appearance.zoom.terminal_scale(terminal_font.size);
        let selection_foreground = self.appearance.selection_foreground;
        let selection_background = self.appearance.selection_background;
        // A terminal view another window showed for this terminal comes with
        // its Screen; any other terminal starts a view of its own.
        let (terminal, mut moved) = match crate::windows::Windows::take_parked(&key, &route, cx) {
            Some((terminal, moved)) => {
                terminal.update(cx, |terminal, cx| {
                    terminal.replace_commands(commands);
                    terminal.enter_window();
                    terminal.invalidate_size_report(cx);
                });
                (terminal, moved)
            }
            None => {
                let terminal = cx.new(|cx| Terminal::new(commands, origin, cx));
                (terminal, agent::Moved::default())
            }
        };
        self.apply_known_pty_size(&route, &terminal, cx);
        let subscriptions = Self::subscribe_terminal(&terminal, &route, window, cx);
        let scroll_to_bottom = self.scroll_to_bottom;
        let clipboard_writes = self.clipboard_writes;
        let terminal_opacity = self.appearance.terminal_opacity;
        let terminal_padding = (
            self.appearance.terminal_padding.x,
            self.appearance.terminal_padding.y,
        );
        let terminal_line_height = self.appearance.terminal_line_height;
        if let Err(error) = terminal.update(cx, |terminal, cx| {
            terminal.set_search_active(false, cx);
            terminal.set_font(terminal_font, terminal_scale, cx);
            terminal.apply_presentation_style(
                terminal_opacity,
                terminal_padding,
                terminal_line_height,
                cx,
            );
            terminal.set_scroll_to_bottom(scroll_to_bottom, cx);
            terminal.set_clipboard_writes(clipboard_writes);
            terminal.apply_colors(colors, selection_foreground, selection_background, cx)
        }) {
            self.appearance_error = Some(error);
        }
        self.panes.insert(
            key,
            PaneView {
                agent: None,
                show_agent: false,
                agent_start: std::mem::take(&mut moved.start),
                moved,
                terminal_focused: Rc::default(),
                agent_route: Uuid::new_v4().to_string(),
                route,
                capture,
                terminal,
                _subscriptions: subscriptions,
                pending_resize,
                marker: false,
                tail: String::new(),
            },
        );
    }
    /// What the window does when something happens in a terminal, in the name
    /// of its present route.
    fn subscribe_terminal(
        terminal: &Entity<Terminal>,
        route: &TerminalToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 6] {
        let owned = route.clone();
        let link = cx.subscribe(terminal, move |this, _, event: &terminal::LinkEvent, cx| {
            let terminal::LinkEvent::RemoteLoopback(url) = event;
            this.remote_link(owned.clone(), url.clone(), cx);
        });
        let owned = route.clone();
        let menu = cx.subscribe_in(
            terminal,
            window,
            move |this, terminal, request: &terminal::ContextMenuRequest, window, cx| {
                let (terminal, request) = (terminal.clone(), request.clone());
                this.open_terminal_menu(owned.clone(), terminal, request, window, cx);
            },
        );
        let owned = route.clone();
        let paste = cx.subscribe(
            terminal,
            move |this, terminal, event: &terminal::FilePaste, cx| {
                this.paste_files_into_terminal(owned.clone(), terminal, event.0.clone(), cx);
            },
        );
        let owned = route.clone();
        let drop = cx.subscribe(
            terminal,
            move |this, terminal, event: &terminal::FileDrop, cx| {
                this.drop_files_into_terminal(owned.clone(), terminal, event.0.clone(), cx);
            },
        );
        let host = route.source_token().source_id();
        let refused = cx.subscribe(terminal, move |this, _, _: &terminal::Refused, cx| {
            this.tell_away(host, cx);
        });
        let inset = cx.subscribe_in(
            terminal,
            window,
            |this, terminal, _: &terminal::Inset, window, cx| {
                this.dictation_loses(terminal, window, cx);
            },
        );
        [link, menu, paste, drop, refused, inset]
    }

    fn reconcile(
        &mut self,
        mut window_model: WindowWorkspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ends = window_model.service_end().is_some() && !self.service_has_ended();
        // The layout is the window's; the worker may not have heard of it yet.
        if self.compact != window_model.is_compact() {
            window_model.set_compact(self.compact);
            self.visible_pending = true;
        }
        self.notifications.reconcile(&window_model);
        self.program_status_seen.reconcile(&window_model);
        self.prepare_screen_motion(&window_model, window, cx);
        self.prepare_group_motion(&window_model, window, cx);
        self.ports_owner_changed(window_model.local_source().source_token(), window, cx);
        self.revoke_missing_terminal_links(&window_model);
        self.reconcile_drawer_popover(&window_model, cx);
        self.reconcile_file_transfers(&window_model, cx);
        self.reconcile_remote_create(&window_model);
        self.settings.update(cx, |view, cx| {
            view.set_owner(window_model.local_source().connection_id(), window, cx);
            view.set_backend_version(window_model.backend_version(), cx);
        });
        let model = window_model
            .shown_key()
            .and_then(|key| window_model.source(key.source_id()))
            .unwrap_or_else(|| window_model.local_source());
        let old_preview = self
            .local_model()
            .is_some_and(|old| old.pending_template().is_some());
        let new_preview = window_model.local_source().pending_template().is_some();
        let opened_keys: HashSet<_> = window_model
            .opened()
            .iter()
            .map(|entry| entry.key().clone())
            .collect();
        self.drawer_collapsed
            .retain(|key| opened_keys.contains(key));
        if self
            .drawer_screen_menu
            .as_ref()
            .is_some_and(|key| !opened_keys.contains(key))
        {
            self.drawer_screen_menu = None;
        }
        if self
            .drawer_hovered
            .as_ref()
            .is_some_and(|key| !opened_keys.contains(key))
        {
            self.drawer_hovered = None;
        }
        if self
            .drawer_pane_hovered
            .as_ref()
            .is_some_and(|(screen, pane)| {
                !opened_keys.contains(screen)
                    || window_model
                        .source(screen.source_id())
                        .and_then(|source| source.screen(screen.screen_id()))
                        .and_then(ScreenModel::snapshot)
                        .is_none_or(|snapshot| !snapshot.panes.keys().any(|id| id.as_str() == pane))
            })
        {
            self.drawer_pane_hovered = None;
        }
        if self
            .local_model()
            .is_some_and(|old| old.source_token() != window_model.local_source().source_token())
        {
            if self.hosts.has_open_form() {
                window.close_dialog(cx);
            }
            self.hosts
                .set_owner(window_model.local_source().connection_id());
            self.zoom = PresentedZoom::new(Zoom::default());
            self.apply_zoom(self.zoom.presented(), window, cx);
            self.appearance_generation = 0;
            self.confirmed_appearance = None;
            self.appearance_choices.clear();
            self.notification_settings_generation = 0;
            self.notification_settings_error = None;
            self.drawer_visible = true;
            self.drawer_authoritative_pinned = true;
            self.drawer_width = 200;
            self.drawer_edge_reveal = true;
            self.drawer_overlay_open = false;
            self.drawer_edge_last = None;
            self.drawer_edge_task = None;
            self.drawer_collapsed.clear();
            self.drawer_hovered = None;
            self.drawer_screen_menu = None;
            self.drawer_pane_hovered = None;
            if self
                .drawer_drag
                .take()
                .is_some_and(|session| session.is_dragging())
            {
                cx.stop_active_drag(window);
            }
            self.drawer_press = None;
            self.drawer_pending = None;
            self.wheel_navigation.reset();
            self.appearance_error = None;
            self.appearance = NativeAppearance::fallback(&self.ui_family);
            self.apply_terminal_font(self.appearance.zoom, cx);
            self.zoom_feedback = None;
            self.scheme_pending = true;
            self.profiles = None;
            self.profiles_error = None;
            self.profiles_generation = 0;
            self.profile_picker = None;
            self.template_dialog = None;
            self.pending_template_apply = None;
            self.tab_context_menu = None;
            self.scratchpads = scratchpad::ScratchpadState::default();
            self.pending_transfer = None;
            self.pending_float = None;
            self.float_order.clear();
            self.float_gesture = None;
            self.float_viewport = None;
            self.pending_close = None;
            self.drag = None;
            self.drop_target = None;
        }
        if self.model.is_none() {
            self.hosts
                .set_owner(window_model.local_source().connection_id());
        }
        if self.rename.is_some() {
            self.smoke_editor_reconciles += u64::from(self.smoke);
        }
        let old_screen = self.current_screen_key();
        let new_screen = window_model.shown_key();
        let catalog_changed = self.model.as_ref().is_none_or(|old| {
            old.opened()
                .iter()
                .map(|entry| entry.key().clone())
                .collect::<Vec<_>>()
                != window_model
                    .opened()
                    .iter()
                    .map(|entry| entry.key().clone())
                    .collect::<Vec<_>>()
        });
        let old_focus = self
            .selected_model()
            .and_then(SourceWorkspace::focused_pane)
            .map(str::to_owned);
        let old_entity = old_focus
            .as_deref()
            .and_then(|pane| {
                self.selected_model()
                    .and_then(|old| self.panes.get(&old.pane_key(pane)))
            })
            .map(|view| view.terminal.entity_id());
        if let (Some(root), Some(screen)) = (model.presentation_root(), model.shown_screen_id()) {
            let screen = model.screen_key(screen);
            let roots = std::iter::once(root)
                .chain(model.presented_floats().iter().map(|entry| &entry.root));
            let slots = prune_layout_bounds(
                &screen,
                roots,
                &mut self.split_bounds,
                &mut self.slot_bounds,
            );
            self.tab_scrolls.retain(|id, _| slots.contains(id));
            self.tab_voids.retain(|id, _| slots.contains(id));
            for slot in slots {
                self.tab_scrolls.entry(slot).or_default();
            }
            reveal_changed_tabs(self.selected_model(), model, &self.tab_scrolls);
        } else {
            self.split_bounds.clear();
            self.slot_bounds.clear();
            self.tab_voids.clear();
            self.tab_scrolls.clear();
        }
        self.retain_pty_sizes(&window_model);
        let mut left = Vec::new();
        self.panes.retain(|pane, view| {
            let retained = *pane == view.route.pane_key()
                && (window_model.contains_terminal_binding(&view.route)
                    || window_model.successor(&view.route).is_some());
            if !retained {
                let chat = view.leave(window, cx);
                left.push((
                    pane.clone(),
                    view.route.clone(),
                    view.terminal.clone(),
                    chat,
                ));
            }
            retained
        });
        // The Screen may have gone to another window, which then shows the
        // same terminal views.
        for (pane, route, terminal, chat) in left {
            self.dictation_loses(&terminal, window, cx);
            crate::windows::Windows::park(pane, route, terminal, chat, cx);
        }
        self.follow_agent_hosts(&window_model, cx);
        for route in window_model.routes() {
            let source = route.terminal().source_token().source_id();
            let origin = if window_model.is_on_this_computer(source) {
                terminal::LinkOrigin::Local
            } else {
                terminal::LinkOrigin::Remote
            };
            self.ensure_pane(
                route.terminal().clone(),
                route.screen().clone(),
                route.generation(),
                origin,
                window,
                cx,
            );
        }
        let routes_changed = self.selected_model().is_none_or(|previous| {
            previous.connection_id() != model.connection_id()
                || previous.route_generation() != model.route_generation()
        });
        if routes_changed {
            let displayed: HashSet<_> = model
                .displayed_panes()
                .into_iter()
                .map(|pane| model.pane_key(&pane))
                .collect();
            for (pane, view) in &self.panes {
                if let Ok(mut pending) = view.pending_resize.lock() {
                    *pending = None;
                }
                if displayed.contains(pane) {
                    view.terminal.update(cx, |terminal, cx| {
                        terminal.invalidate_size_report(cx);
                    });
                }
            }
        }
        if model.snapshot().is_some() {
            self.status.clear();
        }
        if self.pending_close.as_ref().is_some_and(|pending| {
            pending.plan.target != CloseTarget::Window
                && pending.plan.source_token().is_some_and(|source| {
                    source.source_id() != window_model.local_source().source_id()
                        && window_model.execution_token(source.source_id()) != Some(source)
                })
        }) {
            if let Some(pending) = self.pending_close.take() {
                self.give_up_edits(&pending.plan, false);
            }
            self.status = "Remote close decision expired after the connection changed".into();
        }
        let new_focus = model.focused_pane().map(str::to_owned);
        let new_entity = new_focus
            .as_deref()
            .and_then(|pane| self.panes.get(&model.pane_key(pane)))
            .map(|view| view.terminal.entity_id());
        let editor_cancelled = self.rename.as_ref().is_some_and(|editor| {
            !rename_binding_current(&window_model, editor.owner, editor.source, &editor.screen)
        });
        let picker_cancelled = self
            .profile_picker
            .as_ref()
            .is_some_and(|picker| !picker.valid_for(model));
        let transfer_cancelled = self
            .tab_context_menu
            .as_ref()
            .is_some_and(|menu| model.validate_pane_action(&menu.source).is_err());
        if picker_cancelled {
            self.profile_picker = None;
        }
        if transfer_cancelled {
            self.tab_context_menu = None;
        }
        if editor_cancelled {
            self.rename = None;
            self.rename_subscription = None;
        }
        if old_screen != new_screen || catalog_changed {
            self.wheel_navigation.reset();
            if let Some(key) = &new_screen {
                self.follow_selected_screen(key, old_screen != new_screen, window);
            }
        }
        if old_screen != new_screen {
            self.drag = None;
            self.scratchpads.resize = None;
            self.float_gesture = None;
            self.float_viewport = None;
        }
        if self
            .drag
            .as_mut()
            .is_some_and(|drag| !refresh_resize_drag(drag, model))
        {
            self.drag = None;
        }
        let refocused = old_screen == new_screen && old_focus.as_deref() != model.focused_pane();
        self.reconcile_float_order(&window_model, model, refocused);
        if self.float_gesture.as_ref().is_some_and(|gesture| {
            model.source_token() != gesture.source
                || model.shown_screen_id() != Some(gesture.screen.screen_id())
                || model.screen_key(gesture.screen.screen_id()) != gesture.screen
                || model.validate_float(&gesture.target).is_err()
        }) {
            self.float_gesture = None;
        }
        self.drop_target = None;
        self.drawer_row_slots
            .borrow_mut()
            .retain(|key, _| opened_keys.contains(key));
        self.reconcile_screen_drag(&window_model, window, cx);
        self.reconcile_host_drag(&window_model, window, cx);
        self.reconcile_scratchpads(&window_model, window, cx);
        self.model = Some(window_model);
        self.assistant_notices(cx);
        self.reconcile_html_trust();
        if ends {
            self.service_ended(window, cx);
        }
        self.follow_agent_terminals(window, cx);
        self.sync_agents(cx);
        self.join_agents(window, cx);
        self.reconcile_host_open(window, cx);
        self.reconcile_terminal_menu(window, cx);
        self.host_update_reconcile(window, cx);
        self.flush_scheme();
        self.sync_visible(cx);
        self.follow_hosts(cx);
        self.open_agent_tabs(window, cx);
        self.show_moved_agents(window, cx);
        if self.destination == Destination::Screens
            && self.rename.is_none()
            && !self
                .pending_close
                .as_ref()
                .is_some_and(|pending| pending.prompting)
            && (editor_cancelled
                || picker_cancelled
                || transfer_cancelled
                || old_screen != new_screen
                || (old_preview && !new_preview)
                || old_focus != new_focus
                || old_entity != new_entity)
        {
            self.focus_current(window, cx);
        }
        cx.notify();
    }
    fn sync_visible(&mut self, cx: &mut Context<Self>) {
        if self.destination != Destination::Screens {
            self.screen_motion.clear();
            self.terminal_menu = None;
        }
        let mut visible = self.selected_model().map_or_else(Vec::new, |model| {
            model
                .displayed_panes()
                .into_iter()
                .map(|pane| model.pane_key(&pane))
                .collect()
        });
        if self.pending_template_apply.is_some()
            || (!self.is_remote_selected()
                && self
                    .local_model()
                    .is_some_and(|model| model.pending_template().is_some()))
            || self
                .current_screen_key()
                .is_some_and(|key| self.execution_token(key.source_id()).is_none())
        {
            visible.clear();
        }
        visible.sort_by(|a, b| a.pane_id().cmp(b.pane_id()));
        let screen = self.current_screen_key();
        let owner = screen
            .as_ref()
            .and_then(|key| self.execution_token(key.source_id()));
        let generation = self
            .selected_model()
            .map(SourceWorkspace::route_generation)
            .unwrap_or(0);
        let route_changed =
            owner != self.visible_owner || generation != self.visible_route_generation;
        if visible != self.visible || screen != self.visible_screen || route_changed {
            for pane in &self.visible {
                if !visible.contains(pane) {
                    if let Some(view) = self.panes.get(pane) {
                        view.terminal
                            .update(cx, |terminal, _| terminal.cancel_pointer());
                    }
                }
            }
            self.visible = visible;
            self.visible_screen = screen;
            self.visible_owner = owner;
            self.visible_route_generation = generation;
            self.visible_pending = true;
            for pane in &self.visible {
                if let Some(view) = self.panes.get(pane) {
                    if !route_changed {
                        view.terminal
                            .update(cx, |terminal, cx| terminal.invalidate_size_report(cx));
                    }
                }
            }
        }
        self.sync_search_owner(cx);
        self.flush_visible(cx);
        self.refresh_notification_watch(cx);
        self.rest_agents(cx);
    }
    fn sync_search_owner(&mut self, cx: &mut Context<Self>) {
        let next = self
            .selected_model()
            .and_then(SourceWorkspace::focused_pane)
            .and_then(|pane| self.selected_model().map(|model| model.pane_key(pane)))
            .filter(|pane| {
                self.destination == Destination::Screens
                    && self.pending_template_apply.is_none()
                    && self.selected_model().is_some_and(|source| {
                        source.pending_template().is_none()
                            && source.terminal_token(pane.pane_id()).is_some_and(|route| {
                                self.model.as_ref().is_some_and(|model| {
                                    model.shown_key().is_some_and(|screen| {
                                        model.validate_terminal_focus(&screen, &route).is_ok()
                                    })
                                })
                            })
                    })
            })
            .and_then(|pane| {
                self.panes
                    .get(&pane)
                    .map(|view| (pane, view.terminal.clone()))
            });
        if self
            .search_owner
            .as_ref()
            .map(|(_, entity)| entity.entity_id())
            == next.as_ref().map(|(_, entity)| entity.entity_id())
        {
            return;
        }
        // Release the previous index before activating the next one. Pane
        // replacement can keep the same pane ID while changing its entity.
        if let Some((_, previous)) = self.search_owner.take() {
            previous.update(cx, |terminal, cx| terminal.set_search_active(false, cx));
        }
        if let Some((_, next)) = &next {
            next.update(cx, |terminal, cx| terminal.set_search_active(true, cx));
        }
        self.search_owner = next;
    }
    fn flush_visible(&mut self, cx: &mut Context<Self>) {
        if self.visible_pending {
            if !self.tell_layout() {
                return;
            }
            let Some(source) = self.visible_owner else {
                return;
            };
            match self.commands.try_send(WorkerCommand::new(
                source,
                Command::Visible {
                    screen: self.visible_screen.clone(),
                    route_generation: self.visible_route_generation,
                    panes: self
                        .visible
                        .iter()
                        .map(|pane| pane.pane_id().to_owned())
                        .collect(),
                },
            )) {
                Ok(()) => self.visible_pending = false,
                Err(error) => {
                    self.status = format!("Visibility pending: {error}");
                    cx.notify();
                }
            }
        }
    }
    fn flush_resizes(&mut self, cx: &mut Context<Self>) {
        for pane in &self.visible {
            let Some(view) = self.panes.get(pane) else {
                continue;
            };
            if let Err(error) =
                retry_pending_resize(&self.commands, &view.capture, &view.pending_resize)
            {
                let status = format!("Resize pending: {error}");
                if self.status != status {
                    self.status = status;
                    cx.notify();
                }
            }
        }
    }
    fn focus_current(&self, window: &mut Window, cx: &mut App) {
        if self.assistant_keeps_keyboard(window, cx) {
            return;
        }
        if self.destination == Destination::Settings {
            self.settings.update(cx, |view, cx| view.focus(window, cx));
            return;
        }
        if self.destination == Destination::Hosts {
            self.focus.focus(window, cx);
            return;
        }
        if self.rename.is_some()
            || self.palette.is_some()
            || self.popover_has_field()
            || self.template_dialog.is_some()
            || self.profile_picker.is_some()
            || self.tab_context_menu.is_some()
            || self.terminal_menu.is_some()
            || self
                .pending_close
                .as_ref()
                .is_some_and(|pending| pending.prompting)
        {
            return;
        }
        if self
            .selected_model()
            .is_some_and(|model| model.pending_template().is_some())
        {
            self.focus.focus(window, cx);
            return;
        }
        if self.focused_pane_scratchpad_focused(window, cx)
            || self.field_focused(window, cx)
            || self.folder_filter_focused(window, cx)
            || self.viewer_field_has_keyboard(window, cx)
            || self.edit_has_keyboard(window, cx)
            || self.focus_edit(window, cx)
            || self.page_field_has_keyboard(window, cx)
        {
            return;
        }
        if let Some(pane) = self
            .selected_model()
            .and_then(SourceWorkspace::focused_pane)
            .and_then(|pane| {
                self.selected_model()
                    .and_then(|model| self.panes.get(&model.pane_key(pane)))
            })
        {
            pane.focus_surface(window, cx);
        } else if !self.focus_web_view(window, cx) {
            self.focus.focus(window, cx);
        }
    }
    fn select(&mut self, pane: &str, window: &mut Window, cx: &mut Context<Self>) {
        let screen = self.selected_model().and_then(|model| {
            model
                .shown_screen_id()
                .map(|screen| model.screen_key(screen))
        });
        if let Some(source) = screen.as_ref().map(ScreenKey::source_id) {
            if let Some(mut model) = self
                .model
                .as_mut()
                .and_then(|window| window.source_mut(source))
            {
                model.select_tab(pane);
            }
        }
        self.reveal_pane(pane);
        if let Some(screen) = screen {
            self.send(
                Command::Select {
                    screen,
                    pane: pane.to_owned(),
                },
                cx,
            );
        }
        self.sync_visible(cx);
        self.focus_current(window, cx);
        cx.notify();
    }

    fn select_captured(
        &mut self,
        source: SourceToken,
        screen: &ScreenKey,
        pane: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.selected_model().is_some_and(|model| {
            model.source_token() == source
                && model.shown_screen_id() == Some(screen.screen_id())
                && model.screen_key(screen.screen_id()) == *screen
                && model.screen_for(pane) == Some(screen.screen_id())
        }) {
            return;
        }
        self.select(pane, window, cx);
    }
    fn reveal_pane(&self, pane: &str) {
        let Some(model) = self.selected_model() else {
            return;
        };
        let Some(slot) = model.focused_slot_id() else {
            return;
        };
        let Some(LayoutNode::Slot { pane_ids, .. }) = presented_slot_by_id(model, slot) else {
            return;
        };
        if let (Some(handle), Some(index)) = (
            self.current_layout_key(slot)
                .and_then(|key| self.tab_scrolls.get(&key)),
            pane_ids.iter().position(|id| id.as_str() == pane),
        ) {
            handle.handle.scroll_to_item(index);
        }
    }
    fn reveal_selected_slot(&self, slot: &str) {
        let Some(model) = self.selected_model() else {
            return;
        };
        let Some(node @ LayoutNode::Slot { pane_ids, .. }) = presented_slot_by_id(model, slot)
        else {
            return;
        };
        let Some(selected) = model.selected_pane(node) else {
            return;
        };
        if let (Some(scroll), Some(index)) = (
            self.current_layout_key(slot)
                .and_then(|key| self.tab_scrolls.get(&key)),
            pane_ids.iter().position(|pane| pane.as_str() == selected),
        ) {
            scroll.handle.scroll_to_item(index);
        }
    }
    fn focus(&mut self, pane: &str, cx: &mut Context<Self>) {
        let Some((screen, route)) = self.selected_model().and_then(|model| {
            Some((
                model.screen_key(model.shown_screen_id()?),
                model.terminal_token(pane)?,
            ))
        }) else {
            return;
        };
        let Some(model) = self.model.as_mut() else {
            return;
        };
        if model.validate_terminal_focus(&screen, &route).is_err() {
            return;
        }
        if model
            .source(screen.source_id())
            .and_then(|source| source.focused_pane())
            == Some(pane)
        {
            return;
        }
        // Admit the captured worker intent before optimistic presentation. The
        // same shared validation owns focus when later workspace updates arrive.
        if let Err(error) = self.commands.try_send(WorkerCommand::new(
            route.source_token(),
            Command::Focus {
                screen: screen.clone(),
                route: route.clone(),
            },
        )) {
            self.status = format!("Action not sent: {error}");
            cx.notify();
            return;
        }
        let _ = model.focus_terminal(&screen, &route);
        self.sync_visible(cx);
        cx.notify();
    }
    fn focus_captured(
        &mut self,
        source: SourceToken,
        screen: &ScreenKey,
        pane: &str,
        cx: &mut Context<Self>,
    ) {
        if self.selected_model().is_some_and(|model| {
            model.source_token() == source
                && model.shown_screen_id() == Some(screen.screen_id())
                && model.screen_key(screen.screen_id()) == *screen
                && model.screen_for(pane) == Some(screen.screen_id())
        }) {
            self.focus(pane, cx);
        }
    }
    fn focus_neighbor(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self.selected_model() else {
            return;
        };
        let Some(root) = model.presentation_root() else {
            return;
        };
        let Some(focused) = model.focused_pane() else {
            return;
        };
        let mut slots = Vec::new();
        let Some(shown) = model.shown() else {
            return;
        };
        let Some(screen) = self.current_screen_key() else {
            return;
        };
        visible_slots(shown, &screen, root, &self.slot_bounds, &mut slots);
        for entry in model.presented_floats() {
            visible_slots(shown, &screen, &entry.root, &self.slot_bounds, &mut slots);
        }
        let Some(current) = slots.iter().find(|slot| slot.pane == focused) else {
            return;
        };
        if let Some(next) = nearest_slot(&slots, &current.id, direction) {
            let pane = next.pane.clone();
            if model.terminal_token(&pane).is_none() {
                // A document's pane is focused by its tab.
                self.select(&pane, window, cx);
                return;
            }
            self.focus(&pane, cx);
            self.focus_current(window, cx);
        }
    }
    fn cycle_tab(&mut self, step: TabStep, cx: &mut Context<Self>) {
        let Some(model) = self.selected_model() else {
            return;
        };
        let Some(screen) = model.shown_screen_id() else {
            return;
        };
        let Some(slot) = model.focused_slot_id() else {
            return;
        };
        self.send(
            Command::CycleTab {
                connection: model.connection_id(),
                screen: screen.to_owned(),
                slot: slot.to_owned(),
                step,
            },
            cx,
        );
    }
    /// The command the key event runs in the keymap in effect.
    fn key_command(&self, key: &Keystroke, window: &Window, cx: &App) -> Option<KeyCommand> {
        crate::keys::command(key, window.modifiers().shift, cx.keyboard_layout().id(), cx)
    }
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.record_key(event, window, cx) || self.voice_key(event, window, cx) {
            return;
        }
        if self.palette.is_some() {
            self.palette_key(&event.keystroke, window, cx);
            return;
        }
        if self.rename.is_some() || self.template_dialog.is_some() || self.arrange.is_some() {
            // Something else has taken the keyboard since the picture opened.
            self.picture = None;
        }
        if self.viewer_picture_key(&event.keystroke, window, cx) {
            return;
        }
        if self.drawer_popover.is_some() {
            // The panel took the keys it uses before any binding ran.
            return;
        }
        if self.terminal_menu.is_some() {
            self.terminal_menu_key(&event.keystroke, window, cx);
            return;
        }
        if self
            .pending_close
            .as_ref()
            .is_some_and(|pending| pending.prompting)
        {
            // A native confirmation owns keyboard input until it settles.
            cx.stop_propagation();
            return;
        }
        if self.arrange.is_some() && self.arrange_key(event, window, cx) {
            return;
        }
        let command = self
            .key_command(&event.keystroke, window, cx)
            .filter(|_| !crate::keys::types_with_alt_gr(event));
        if self.agents.open && self.agent_overview_key(event, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.template_dialog.is_some() {
            // The Templates panel is a destination of the Drawer as well:
            // its own key closes it and the others' keys leave it, unless a
            // request of the panel is under way.
            match command.filter(|command| {
                // The panel keeps the keyboard, so the Drawer cannot take it.
                works_off_screens(*command) && *command != KeyCommand::FocusDrawer
            }) {
                Some(command) => {
                    cx.stop_propagation();
                    self.run_key_command(command, window, cx);
                }
                None => self.template_key(&event.keystroke, window, cx),
            }
            return;
        }
        if self.pending_template_apply.is_some()
            || self
                .selected_model()
                .is_some_and(|model| model.pending_template().is_some())
        {
            // Placeholder panes have no admitted session routes. Screen
            // navigation remains available; every other key stays local.
            if let Some(KeyCommand::SelectScreen(number)) = command {
                self.select_screen_number(number, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.tab_context_menu.is_some() {
            self.tab_context_menu_key(&event.keystroke, window, cx);
            return;
        }
        if let Some(action) = command.and_then(zoom_action) {
            cx.stop_propagation();
            self.submit_zoom(action, window, cx);
            return;
        }
        if self.rename.is_some() {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                self.finish_rename(false, window, cx);
            }
            return;
        }
        if self.profile_picker.is_some() {
            self.profile_key(&event.keystroke, window, cx);
            return;
        }
        if event.keystroke.key == "escape" && self.float_gesture.take().is_some() {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if event.keystroke.key == "escape" && cx.has_active_drag() {
            cx.stop_active_drag(window);
            self.drop_target = None;
            self.cancel_screen_drag();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self
            .search_owner
            .as_ref()
            .is_some_and(|(_, terminal)| terminal.read(cx).search_input_focused(window, cx))
        {
            self.wheel_navigation.reset();
            return;
        }
        if self.scratchpad_focused(window, cx) {
            self.wheel_navigation.reset();
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                if let Some(pane) = self
                    .selected_model()
                    .and_then(SourceWorkspace::focused_pane)
                    .map(str::to_owned)
                {
                    self.focus_pane_terminal(&pane, window, cx);
                }
                return;
            }
        }
        if self.pane_key_action(&event.keystroke, command, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if matches!(
            command,
            Some(KeyCommand::ToggleAgentChat | KeyCommand::Agents)
        ) {
            if event.is_held {
                cx.stop_propagation();
                return;
            }
            if !self.tab_prefs.agents {
                return;
            }
            // Only the overview's own shortcut may dismiss this popover.
            if self.agents.open && command == Some(KeyCommand::Agents) {
                cx.stop_propagation();
                self.toggle_agents_overview(window, cx);
                return;
            }
        }
        if GlobalState::is_in_deferred_context(cx) {
            return;
        }
        if self.destination == Destination::Settings {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                self.close_settings(window, cx);
            } else if let Some(command) = command.filter(|command| {
                works_off_screens(*command)
                    || matches!(
                        command,
                        KeyCommand::CommandPalette
                            | KeyCommand::RecentTabs
                            | KeyCommand::RecentFiles
                            | KeyCommand::ToggleDrawer
                    )
            }) {
                cx.stop_propagation();
                self.run_key_command(command, window, cx);
            }
            return;
        }
        if self.destination == Destination::Hosts {
            if self.host_alias_key(&event.keystroke, window, cx) {
                return;
            }
            if let Some(command) = command.filter(|command| works_off_screens(*command)) {
                cx.stop_propagation();
                self.run_key_command(command, window, cx);
                return;
            }
            if self.host_search_focused(window, cx) && event.keystroke.key != "escape" {
                return;
            }
            if let Some(action) = HostKey::from_keystroke(&event.keystroke) {
                cx.stop_propagation();
                match action {
                    HostKey::Back => self.show_screens(window, cx),
                    HostKey::Refresh => self.refresh_hosts(cx),
                }
                return;
            }
        }
        if command == Some(KeyCommand::ToggleDrawer) {
            cx.stop_propagation();
            self.toggle_drawer_overlay(cx);
            return;
        }
        if event.keystroke.key == "escape"
            && self.drawer_overlay_open
            && self.destination != Destination::Hosts
        {
            cx.stop_propagation();
            self.close_drawer_overlay(cx);
            self.focus_current(window, cx);
            return;
        }
        if self.destination == Destination::Hosts {
            return;
        }
        let Some(command) = command else {
            if self.turn_viewer_by_key(&event.keystroke, window, cx) {
                cx.stop_propagation();
            }
            return;
        };
        if terminal_key_command(command) {
            // The focused terminal runs it from the same key.
            return;
        }
        cx.stop_propagation();
        self.run_key_command(command, window, cx);
    }
    /// Carry out a command from its key. The key of a destination that is
    /// open leaves it for the Screens, as its Drawer entry does.
    fn run_key_command(
        &mut self,
        command: KeyCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            KeyCommand::Settings if self.destination == Destination::Settings => {
                self.close_settings(window, cx)
            }
            KeyCommand::Hosts if self.destination == Destination::Hosts => {
                self.show_screens(window, cx)
            }
            _ => self.run_command(command, window, cx),
        }
    }
    /// Show Screen `number` (1 to 9) of the Drawer's order.
    fn select_screen_number(&mut self, number: u8, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = usize::from(number).checked_sub(1) else {
            return;
        };
        if let Some(key) = self
            .model
            .as_ref()
            .and_then(|model| model.opened().get(index).map(|entry| entry.key().clone()))
        {
            self.switch_screen_key(key, window, cx);
        }
    }
    /// Carry out a command, from its key or from the command palette.
    pub(super) fn run_command(
        &mut self,
        command: KeyCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::device::remote_only(cx) && palette::needs_windows(command) {
            return;
        }
        match command {
            KeyCommand::NewScreen => self.create_screen(window, cx),
            KeyCommand::NextScreen => self.next_screen(window, cx),
            KeyCommand::PreviousScreen => self.previous_screen(window, cx),
            KeyCommand::SelectScreen(number) => self.select_screen_number(number, window, cx),
            KeyCommand::CloseScreen => self.close_shown_screen(window, cx),
            KeyCommand::RenameScreen => self.rename_shown_screen(window, cx),
            KeyCommand::MoveScreenUp => self.move_shown_screen(true, cx),
            KeyCommand::MoveScreenDown => self.move_shown_screen(false, cx),
            KeyCommand::MoveScreenToNewWindow => self.move_shown_screen_to_new_window(cx),
            KeyCommand::MoveScreenToNextWindow => self.move_shown_screen_to_next_window(cx),
            KeyCommand::MoveScreenGroupToNewWindow => {
                if let Some(source) = self.current_screen_key().map(|key| key.source_id()) {
                    self.move_group_to_new_window(source, cx);
                }
            }
            KeyCommand::MoveScreenGroupToNextWindow => {
                if let Some(source) = self.current_screen_key().map(|key| key.source_id()) {
                    match self.next_window(cx) {
                        Some(target) => self.move_group_to_window(source, target, cx),
                        None => {
                            self.status = "There is no other window to move the Screens to".into();
                            cx.notify();
                        }
                    }
                }
            }
            KeyCommand::NewTab => self.tab(cx),
            KeyCommand::NewTabWithProfile => self.new_tab_with_profile(window, cx),
            KeyCommand::CloseTab => self.close_focused_pane(window, cx),
            KeyCommand::CloseOtherTabs => self.close_other_tabs(window, cx),
            KeyCommand::NextTab => self.cycle_tab(TabStep::Next, cx),
            KeyCommand::PreviousTab => self.cycle_tab(TabStep::Previous, cx),
            KeyCommand::RecentTabs => self.show_recent(recent::List::Tabs, window, cx),
            KeyCommand::RecentFiles => self.show_recent(recent::List::Files, window, cx),
            KeyCommand::MoveTabRight => self.move_tab(true, cx),
            KeyCommand::MoveTabLeft => self.move_tab(false, cx),
            KeyCommand::MoveTabToScreen => self.move_tab_to_screen(window, cx),
            KeyCommand::SplitRight => self.split(Axis::Horizontal, cx),
            KeyCommand::SplitDown => self.split(Axis::Vertical, cx),
            KeyCommand::FocusPane(direction) => self.focus_neighbor(direction, window, cx),
            KeyCommand::MaximizePane => self.toggle_maximized_focused(window, cx),
            KeyCommand::MinimizeGroup => self.minimize_focused(window, cx),
            KeyCommand::RestoreMinimized => self.restore_minimized(window, cx),
            KeyCommand::FloatPane => self.toggle_float(cx),
            KeyCommand::ArrangePanes => self.start_arrange(window, cx),
            KeyCommand::WidenGroup
            | KeyCommand::NarrowGroup
            | KeyCommand::HeightenGroup
            | KeyCommand::ShortenGroup
            | KeyCommand::EqualizeGroups => {
                let _ = self.size_groups(command, cx);
            }
            KeyCommand::ToggleAgentChat => self.toggle_focused_agent(window, cx),
            KeyCommand::TerminalInAgentFolder => self.terminal_in_agent_folder(cx),
            KeyCommand::Agents => self.toggle_agents_overview(window, cx),
            KeyCommand::ToggleScratchpad => self.toggle_focused_scratchpad(window, cx),
            KeyCommand::HeightenScratchpad | KeyCommand::ShortenScratchpad => {
                let _ = self.size_scratchpad(command, cx);
            }
            KeyCommand::Find => {
                if !self.find_content(window, cx) {
                    self.focused_terminal_action(terminal::LocalAction::Find, window, cx)
                }
            }
            KeyCommand::Copy => {
                self.focused_terminal_action(terminal::LocalAction::Copy, window, cx)
            }
            KeyCommand::Paste => {
                self.focused_terminal_action(terminal::LocalAction::Paste, window, cx)
            }
            KeyCommand::ClearBuffer => self.clear_terminal(window, cx),
            KeyCommand::ScrollPageUp => {
                self.scroll_terminal(terminal::ScrollStep::PageUp, window, cx)
            }
            KeyCommand::ScrollPageDown => {
                self.scroll_terminal(terminal::ScrollStep::PageDown, window, cx)
            }
            KeyCommand::ScrollTop => self.scroll_terminal(terminal::ScrollStep::Top, window, cx),
            KeyCommand::ScrollBottom => {
                self.scroll_terminal(terminal::ScrollStep::Bottom, window, cx)
            }
            KeyCommand::CopyWorkingDirectory => self.copy_working_directory(cx),
            KeyCommand::OpenSelectionInViewer => self.open_selection_in_viewer(cx),
            KeyCommand::ReviewChanges => self.review_focused_changes(cx),
            KeyCommand::FileExplorer
            | KeyCommand::CompareBranch
            | KeyCommand::NewFile
            | KeyCommand::NewFolder
            | KeyCommand::RenameFile
            | KeyCommand::Download
            | KeyCommand::UploadFiles
            | KeyCommand::UploadFolder
            | KeyCommand::UndoMove
            | KeyCommand::ChangedFilesOnly => {
                if let Some(Err(why)) = self.file_command(command, window, cx) {
                    self.status = why.into();
                    cx.notify();
                }
            }
            KeyCommand::Assistant => self.toggle_assistant(window, cx),
            KeyCommand::AskWhenRisky | KeyCommand::ReviewMessages | KeyCommand::AskEveryTime => {
                self.set_asks(command, cx)
            }
            KeyCommand::Dictate => self.toggle_dictation(window, cx),
            KeyCommand::ToggleDrawer => self.toggle_drawer_overlay(cx),
            KeyCommand::FocusDrawer => self.focus_drawer(window, cx),
            KeyCommand::Hosts => self.show_hosts(window, cx),
            KeyCommand::Templates => {
                self.wheel_navigation.reset();
                self.toggle_templates(window, cx)
            }
            KeyCommand::SaveTemplate => {
                self.wheel_navigation.reset();
                self.save_shown_screen(window, cx)
            }
            KeyCommand::Settings => self.show_settings(window, cx),
            KeyCommand::CommandPalette => self.toggle_palette(window, cx),
            KeyCommand::KeyboardShortcuts => self.show_keyboard_page(window, cx),
            KeyCommand::ConnectHost => self.connect_host(window, cx),
            KeyCommand::ZoomIn => self.submit_zoom(ZoomAction::In, window, cx),
            KeyCommand::ZoomOut => self.submit_zoom(ZoomAction::Out, window, cx),
            KeyCommand::ZoomReset => self.submit_zoom(ZoomAction::Reset, window, cx),
            KeyCommand::ToggleFullScreen => self.toggle_fullscreen(window),
            KeyCommand::MaximizeWindow => self.maximize_window(true, window, cx),
            KeyCommand::MinimizeWindow => window.minimize_window(),
            KeyCommand::RestoreWindow => self.maximize_window(false, window, cx),
            KeyCommand::CopyPaneScreenshot
            | KeyCommand::SavePaneScreenshot
            | KeyCommand::CopyWindowScreenshot
            | KeyCommand::SaveWindowScreenshot => {
                if let Some(taken) = self.take_screenshot(command, cx) {
                    taken.detach();
                }
            }
            KeyCommand::NewWindow => self.new_window(cx),
            KeyCommand::CloseWindow => self.request_window_close(window, cx),
            KeyCommand::Quit => self.quit(window, cx),
        }
    }
    /// Close the focused pane of the shown Screen, after its assessment.
    fn close_focused_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self
            .selected_model()
            .and_then(SourceWorkspace::focused_pane)
            .map(str::to_owned)
        {
            if let Some(screen) = self
                .selected_model()
                .and_then(SourceWorkspace::shown_screen_id)
            {
                self.request_close(
                    CloseTarget::Pane {
                        screen: screen.to_owned(),
                        pane,
                    },
                    window,
                    cx,
                );
            }
        }
    }
    fn split(&mut self, axis: Axis, cx: &mut Context<Self>) {
        if let Some(pane) = self
            .selected_model()
            .and_then(SourceWorkspace::focused_pane)
            .map(str::to_owned)
        {
            if self
                .selected_model()
                .is_some_and(|model| !model.is_root_pane(&pane))
            {
                self.status = "Split is available for tiled groups".into();
                cx.notify();
                return;
            }
            if let Some(screen) = self.selected_model().and_then(|model| {
                model
                    .shown_screen_id()
                    .map(|screen| model.screen_key(screen))
            }) {
                self.send(Command::Split { screen, pane, axis }, cx);
            }
        }
    }
    fn tab(&mut self, cx: &mut Context<Self>) {
        if self.misses_host(cx) {
            return;
        }
        if self
            .selected_model()
            .and_then(SourceWorkspace::snapshot)
            .is_some_and(|screen| screen.panes.is_empty())
        {
            if let Some(model) = self.selected_model() {
                if let Some(screen) = model.shown_screen_id() {
                    self.send(
                        Command::NewTerminal {
                            screen: screen.to_owned(),
                            connection: model.connection_id(),
                        },
                        cx,
                    );
                }
            }
            return;
        }
        if let Some(pane) = self
            .selected_model()
            .and_then(SourceWorkspace::focused_pane)
            .map(str::to_owned)
        {
            if let Some(screen) = self.selected_model().and_then(|model| {
                model
                    .shown_screen_id()
                    .map(|screen| model.screen_key(screen))
            }) {
                self.send(Command::Tab { screen, pane }, cx);
            }
        }
    }
    pub(crate) fn poll(
        &mut self,
        first: Option<Update>,
        updates: &mut impl UpdateSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (bool, usize) {
        let mut bytes = 0;
        let mut first = first;
        let mut processed = 0;
        for _ in 0..64 {
            if bytes >= 256 * 1024 {
                break;
            }
            let update = if let Some(update) = first.take() {
                update
            } else {
                let Some(update) = updates.next_update() else {
                    break;
                };
                update
            };
            processed += 1;
            match update {
                Update::Workspace(model) => {
                    self.reconcile(*model, window, cx);
                    self.settle_notified(window, cx);
                    self.close_when_emptied(cx);
                }
                // The application's pump unwraps these for their window.
                Update::ForWindow { .. } => {}
                Update::WindowClosed { .. } => {
                    // The window is gone with this: nothing of it is kept up.
                    self.forget_pictures(cx);
                    self.park_terminals(window, cx);
                    crate::windows::Windows::closed(self.window_id, window, cx);
                    return (false, processed);
                }
                Update::ScreenElsewhere {
                    screen,
                    window: holder,
                } => {
                    // The Screen is another window's: that window shows it.
                    cx.defer(move |cx| crate::windows::Windows::show(holder, screen, cx));
                }
                Update::RemoteScreenCreateRejected {
                    owner,
                    source,
                    request_id,
                    reason,
                } => self.remote_create_rejected(owner, source, request_id, reason, cx),
                Update::HostDirectory(update) => {
                    if self.hosts.accept(update) {
                        let hosts = self.hosts.snapshot();
                        let daemon = hosts.and_then(|hosts| hosts.own_daemon_version());
                        self.settings
                            .update(cx, |view, cx| view.set_daemon_version(daemon, cx));
                        cx.notify();
                    }
                }
                Update::HostManagement(result) => {
                    self.host_management_result(result, window, cx);
                }
                Update::Viewer(update) => self.viewer_update(update, cx),
                Update::ViewerWritten(written) => self.viewer_written(written, window, cx),
                Update::InputRefused { source } => self.tell_away(source.source_id(), cx),
                Update::ReviewAnswered(answer) => self.review_answered(answer, cx),
                Update::ViewerAnchors(update) => self.viewer_anchors(update, cx),
                Update::ViewerReview(update) => self.viewer_reviewed(update, window, cx),
                Update::Editor(update) => self.editor_update(update, cx),
                Update::Shares(list) => {
                    self.shares = Some(list);
                    cx.notify();
                }
                Update::SshPrompts(list) => self.show_ssh_prompts(&list, window, cx),
                Update::RememberedScreens(list) => {
                    self.hosts.remembered = Some(list);
                    cx.notify();
                }
                Update::HostReconnectFailed { target } => {
                    self.host_reconnect_failed(&target, cx);
                }
                Update::HostUpdatePrepared(plan) => {
                    self.host_update_prepared(plan, window, cx);
                }
                Update::HostUpdateRejected {
                    owner,
                    request_id,
                    reason,
                } => self.host_update_rejected(owner, request_id, reason, window, cx),
                Update::Forwards(snapshot) => {
                    if self.ports.accept(snapshot) {
                        self.stop_left_forwards(cx);
                        cx.notify();
                    }
                }
                Update::PortCatalogResult {
                    source,
                    request_id,
                    error,
                } => self.port_catalog_result(source, request_id, error, window, cx),
                Update::Forward(result) => self.forward_result(result, window, cx),
                Update::TemplateApi(result) => self.template_result(result, window, cx),
                Update::TemplateApply(result) => self.template_apply_result(result, window, cx),
                Update::Appearance(snapshot) => self.apply_appearance(&snapshot, window, cx),
                Update::SettingsWrite(result) => {
                    if self
                        .local_model()
                        .is_some_and(|model| model.connection_id() == result.connection_id())
                    {
                        self.settings
                            .update(cx, |view, cx| view.apply_write_result(&result, window, cx));
                        if self
                            .appearance_choices
                            .settle(&result, self.appearance_generation)
                        {
                            self.redraw_appearance(window, cx);
                        }
                        self.sync_reconnect_hosts(cx);
                    }
                }
                Update::SettingsReconciled(result) => {
                    if self
                        .local_model()
                        .is_some_and(|model| model.connection_id() == result.connection_id())
                    {
                        self.settings
                            .update(cx, |view, cx| view.apply_reconciled(&result, cx));
                        self.sync_reconnect_hosts(cx);
                    }
                }
                Update::DrawerVisibility(result) => self.apply_drawer_visibility(result, cx),
                Update::Zoom(result) => self.apply_zoom_result(result, window, cx),
                Update::ScreenTransfer(result) => {
                    if self.pending_transfer.is_some_and(|pending| {
                        self.selected_model()
                            .is_some_and(|model| model.source_token() == pending.source)
                            && pending.matches(result.connection_id, result.request_id)
                    }) {
                        let group = self.pending_transfer.take().is_some_and(|p| p.group);
                        match result.outcome {
                            ScreenTransferOutcome::Confirmed => {
                                self.status = if group {
                                    "Tab group moved to Screen"
                                } else {
                                    "Terminal moved to Screen"
                                }
                                .into();
                            }
                            ScreenTransferOutcome::Rejected(reason) => {
                                self.status = format!("Move rejected: {reason}");
                            }
                            ScreenTransferOutcome::Unverified(reason) => {
                                self.status = format!("Move unverified: {reason}");
                            }
                        }
                        cx.notify();
                    }
                }
                Update::FloatingAction(result) => {
                    if self.pending_float.as_ref().is_some_and(|pending| {
                        self.selected_model()
                            .is_some_and(|model| model.source_token() == pending.source)
                            && pending.source.connection_id() == result.connection_id
                            && pending.request_id == result.request_id
                    }) {
                        let restore_focus = self
                            .pending_float
                            .take()
                            .is_some_and(|pending| pending.restore_focus);
                        self.status = match result.outcome {
                            FloatingActionOutcome::Confirmed => "Floating group updated".into(),
                            FloatingActionOutcome::Rejected(reason) => {
                                format!("Floating action rejected: {reason}")
                            }
                            FloatingActionOutcome::Unverified(reason) => {
                                format!("Floating action unverified: {reason}")
                            }
                        };
                        if restore_focus {
                            self.focus_current(window, cx);
                        }
                        cx.notify();
                    }
                }
                Update::ShellProfiles(snapshot) => self.apply_profiles(snapshot, cx),
                Update::ShellProfilesError { connection, reason } => {
                    self.profile_error(&connection.to_string(), reason, cx);
                }
                Update::AppearanceError { connection, reason } => {
                    if self
                        .local_model()
                        .is_some_and(|model| model.connection_id() == connection)
                    {
                        self.appearance_error = Some(reason);
                        cx.emit(AppearanceSettled);
                        cx.notify();
                    }
                }
                Update::Status(status) | Update::ServerOutdated(status) => {
                    self.status = status;
                    cx.notify();
                }
                Update::Startup(phase) => {
                    if let splitty_client_core::owned_service::StartupPhase::StartingBackend(
                        Some(_),
                    ) = &phase
                    {
                        // A prepared WSL target is known only from now on.
                        self.settings
                            .update(cx, |view, cx| view.local_distribution_known(cx));
                    }
                    self.startup.entered(phase);
                    cx.notify();
                }
                Update::LocalServiceFailed(reason) => {
                    // A workspace that the window shows says so by its model.
                    if !self.service_has_ended() {
                        self.startup.failed(reason);
                        cx.notify();
                    }
                }
                Update::CloseAssessed {
                    source,
                    request_id,
                    impact,
                } => self.close_assessed(source, request_id, impact, window, cx),
                Update::CloseSubmitted { request_id, source } => {
                    if !self.pending_close.as_ref().is_some_and(|pending| {
                        pending.matches_response(
                            request_id,
                            source,
                            self.close_model(&pending.plan),
                        )
                    }) {
                        self.status = "Close submission belonged to an earlier request".into();
                    }
                }
                Update::CloseRejected {
                    source,
                    request_id,
                    reason,
                } => {
                    if self.pending_close.as_ref().is_some_and(|pending| {
                        pending.matches_response(
                            request_id,
                            source,
                            self.close_model(&pending.plan),
                        )
                    }) {
                        let pending = self.pending_close.take().expect("matched close");
                        self.give_up_edits(&pending.plan, false);
                        let remaining = pending.queued.len();
                        self.status = if remaining == 0 {
                            reason
                        } else {
                            format!("{reason}; {}", tabs_stayed_open(remaining))
                        };
                        self.focus_current(window, cx);
                        cx.notify();
                    }
                }
                Update::CloseSettled { source, request_id } => {
                    if self.pending_close.as_ref().is_some_and(|pending| {
                        pending.matches_response(
                            request_id,
                            source,
                            self.close_model(&pending.plan),
                        )
                    }) {
                        let pending = self.pending_close.take().expect("matched close");
                        self.continue_close_queue(pending.queued, pending.confirmed, window, cx);
                    }
                }
                update @ Update::WindowCloseApproved { .. } => {
                    if self.pending_close.as_ref().is_some_and(|pending| {
                        pending.matches_window_approval(&update, self.close_model(&pending.plan))
                    }) {
                        self.end_as_agreed(window, cx);
                    }
                }
                Update::Attached { source, session } => {
                    if self.execution_token(source.source_id()) != Some(source) {
                        continue;
                    }
                    let views = self
                        .panes
                        .iter()
                        .filter(|(_, view)| {
                            view.route.source_token() == source
                                && view.route.session_id() == session
                        })
                        .map(|(pane, view)| (view.terminal.clone(), self.visible.contains(pane)))
                        .collect::<Vec<_>>();
                    for (terminal_view, visible) in views {
                        terminal_view.update(cx, |terminal, cx| {
                            terminal.attached(cx);
                            if terminal.engine_ready() {
                                terminal.status = "Attached".into();
                            }
                            if visible {
                                terminal.report_size();
                            }
                            cx.notify();
                        });
                    }
                }
                Update::PtySize {
                    source,
                    session,
                    size,
                } => self.pty_size_changed(source, session, size, cx),
                Update::NotificationSettings { owner, read } => {
                    self.apply_notification_settings(owner, read, cx);
                }
                Update::Files(update) => self.file_update(update, window, cx),
                Update::Event { source, event } => {
                    self.observe_notification(source, &event, cx);
                    if event.connection_id != source.connection_id()
                        || self.execution_token(source.source_id()) != Some(source)
                    {
                        continue;
                    }
                    self.observe_pane_command(source, &event, window, cx);
                    if let Some(output) = event.terminal_output() {
                        let route = self.model.as_ref().and_then(|model| {
                            model
                                .route_for_session(source, output.session_id)
                                .map(|route| {
                                    let source = route.terminal().source_token().source_id();
                                    let origin = if model.is_on_this_computer(source) {
                                        terminal::LinkOrigin::Local
                                    } else {
                                        terminal::LinkOrigin::Remote
                                    };
                                    (route, origin)
                                })
                        });
                        bytes += output.bytes.len();
                        if let Some((route, origin)) = route {
                            // A known pending spawn can stream before its layout snapshot.
                            // Retain its emulator immediately rather than discarding replay/prompt bytes.
                            let pane = route.terminal().pane_key();
                            self.ensure_pane(
                                route.terminal().clone(),
                                route.screen().clone(),
                                route.generation(),
                                origin,
                                window,
                                cx,
                            );
                            if let Some(view) = self.panes.get_mut(&pane) {
                                if view.route != *route.terminal() {
                                    continue;
                                }
                                view.terminal
                                    .update(cx, |terminal, cx| match output.snapshot {
                                        Some(SnapshotPart::Begin {
                                            cols,
                                            rows,
                                            initial,
                                            skipped,
                                        }) => terminal.begin_snapshot(cols, rows, initial, skipped),
                                        Some(SnapshotPart::Chunk) => {
                                            terminal.snapshot_chunk(output.bytes)
                                        }
                                        Some(SnapshotPart::Ready) => {
                                            terminal.finish_snapshot(window, cx)
                                        }
                                        None => terminal.feed(output.bytes, output.replay, cx),
                                    });
                                if self.smoke {
                                    view.tail.push_str(&String::from_utf8_lossy(output.bytes));
                                    view.marker |= view.tail.contains(&format!(
                                        "NATIVE_WORKSPACE_{}_OK",
                                        pane.pane_id()
                                    ));
                                    if view.tail.len() > 4096 {
                                        let start = view
                                            .tail
                                            .char_indices()
                                            .rev()
                                            .nth(2048)
                                            .map(|(i, _)| i)
                                            .unwrap_or(0);
                                        view.tail.drain(..start);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if self.stopping.load(Ordering::Acquire) {
                break;
            }
        }
        if self.smoke {
            self.smoke_tick(window, cx);
        }
        for feedback in [&mut self.zoom_feedback, &mut self.notice] {
            if feedback
                .as_ref()
                .is_some_and(|(_, until)| Instant::now() >= *until)
            {
                *feedback = None;
                cx.notify();
            }
        }
        self.expire_file_notices(cx);
        if !self.away.is_empty() {
            self.follow_hosts(cx);
        }
        self.sync_viewers(cx);
        self.sync_edits(window, cx);
        self.sync_running(window, cx);
        self.reach_edited_place(window, cx);
        self.sync_pages(window, cx);
        self.sync_web_looks(cx);
        self.flush_visible(cx);
        self.flush_resizes(cx);
        self.flush_scheme();
        let has_ended = self.service_has_ended();
        if has_ended {
            self.close_unassessed(window, cx);
        }
        if updates.ended() || has_ended {
            // The question about text that is not saved still counts.
            let whole = ClosePlan::startup_window(0);
            let quits = (self.pending_close.as_ref()).is_some_and(|pending| {
                let waits = pending.prompting && self.unsaved_with([&whole], cx).is_some();
                pending.plan.target == CloseTarget::Window && !waits
            });
            let clean = self.cleanup_complete.load(Ordering::Acquire);
            if quits && (clean || has_ended || self.worker_finished.load(Ordering::Acquire)) {
                // Nobody is left to approve it, also where the service has
                // never answered.
                self.end_as_agreed(window, cx);
            } else if clean && (self.pending_close.take_if(|close| !close.prompting)).is_some() {
                self.status = "Local service ended after close cleanup".into();
                self.focus_current(window, cx);
                cx.notify();
            }
        }
        (processed == 64 || bytes >= 256 * 1024, processed)
    }
    fn smoke_key(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        mac: &'static str,
        other: &'static str,
        expected_input_pane: Option<String>,
    ) {
        let chord = if cx.platform_info().is_mac() {
            mac
        } else {
            other
        };
        let key = Keystroke::parse(chord).expect("fixed smoke keystroke");
        let inputs = self
            .smoke_terminal_inputs
            .as_ref()
            .expect("smoke input counter")
            .clone();
        let checks = self.smoke_shortcut_checks.clone();
        let clean = self.smoke_shortcuts_clean.clone();
        let normal = self.smoke_normal_input.clone();
        let last_input = self
            .smoke_last_input_pane
            .as_ref()
            .expect("smoke last input pane")
            .clone();
        // Dispatch after this Workspace update returns. The capture callback
        // updates the same entity, so synchronous dispatch would reborrow it.
        window.defer(cx, move |window, cx| {
            let before = inputs.load(Ordering::Relaxed);
            let handled = window.dispatch_keystroke(key, cx);
            let after = inputs.load(Ordering::Relaxed);
            if let Some(expected) = expected_input_pane {
                let routed_to_focused = last_input
                    .lock()
                    .is_ok_and(|last| last.as_deref() == Some(expected.as_str()));
                normal.store(
                    handled && after > before && routed_to_focused,
                    Ordering::Release,
                );
            } else if handled && after == before {
                checks.fetch_add(1, Ordering::Release);
            } else {
                clean.store(false, Ordering::Release);
            }
        });
    }
    fn smoke_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.started.elapsed() > Duration::from_secs(40) {
            self.finish_smoke(false, cx);
            return;
        }
        let Some(model) = self.model.as_ref().map(WindowWorkspace::local_source) else {
            return;
        };
        if self.smoke_stage == 17 && model.catalog_initialized() && model.screens().is_empty() {
            if !self.panes.is_empty() || !self.visible.is_empty() {
                self.finish_smoke(false, cx);
                return;
            }
            self.create_screen(window, cx);
            self.smoke_stage = 18;
            return;
        }
        let Some(screen) = model.snapshot() else {
            return;
        };
        let ready = screen.panes.keys().all(|pane| {
            model
                .session_for(pane.as_str())
                .is_some_and(|session| model.session_ready(session))
        });
        if !ready {
            return;
        }
        let count = screen.panes.len();
        match self.smoke_stage {
            0 if count == 1 => {
                let Some(first) = model.focused_pane().map(str::to_owned) else {
                    return;
                };
                self.smoke_screen = model.shown_screen_id().map(str::to_owned);
                self.smoke_initial = self
                    .panes
                    .get(&model.pane_key(&first))
                    .map(|view| view.terminal.clone());
                self.smoke_first = Some(first.clone());
                self.focus_current(window, cx);
                self.smoke_key(window, cx, "cmd-d", "alt-d", None);
                self.smoke_stage = 1;
            }
            1 if count == 2 && self.smoke_shortcut_checks.load(Ordering::Acquire) >= 1 => {
                self.smoke_key(window, cx, "cmd-shift-d", "alt-shift-d", None);
                self.smoke_stage = 2;
            }
            2 if count == 3 && self.smoke_shortcut_checks.load(Ordering::Acquire) >= 2 => {
                self.smoke_key(window, cx, "cmd-t", "alt-t", None);
                self.smoke_stage = 3;
            }
            3 if count == 4 && self.smoke_shortcut_checks.load(Ordering::Acquire) >= 3 => {
                let Some(screen) = model.shown_screen_id() else {
                    return;
                };
                // Attachment can finish while a shell still reads terminal
                // queries during startup. Wait for its observed idle state
                // before injecting commands into all four real terminals.
                if !model.terminals_observed_idle(screen) {
                    return;
                }
                self.smoke_tab = model.focused_pane().map(str::to_owned);
                let commands: Vec<_> = self
                    .panes
                    .iter()
                    .map(|(pane, view)| Command::Input {
                        route: view.route.clone(),
                        bytes: format!("printf 'NATIVE_WORKSPACE_%s_OK\\n' '{}'\r", pane.pane_id())
                            .into_bytes(),
                    })
                    .collect();
                for command in commands {
                    self.send(command, cx);
                }
                self.smoke_stage = 4;
            }
            4 if count == 4 && self.panes.values().all(|view| view.marker) => {
                self.smoke_markers = true;
                if let Some(first) = self.smoke_first.clone() {
                    self.select(&first, window, cx);
                }
                self.smoke_key(window, cx, "cmd-shift-right", "alt-shift-right", None);
                self.smoke_stage = 8;
            }
            8 if self.smoke_shortcut_checks.load(Ordering::Acquire) >= 4
                && model.focused_pane() != self.smoke_first.as_deref() =>
            {
                self.smoke_key(
                    window,
                    cx,
                    "ctrl-c",
                    "ctrl-c",
                    model.focused_pane().map(str::to_owned),
                );
                self.smoke_stage = 9;
            }
            9 if self.smoke_normal_input.load(Ordering::Acquire) => {
                if let LayoutNode::Split { id, children, .. } = &screen.root {
                    if children.len() == 2 {
                        self.send(
                            Command::ResizeSplit {
                                screen: model
                                    .screen_key(model.shown_screen_id().unwrap_or_default()),
                                node: id.to_string(),
                                sizes: vec![0.65, 0.35],
                            },
                            cx,
                        );
                        self.smoke_stage = 5;
                    }
                }
            }
            5 if matches!(&screen.root,LayoutNode::Split{sizes,..} if (sizes[0]-0.65).abs()<0.001) =>
            {
                let Some(tab) = self.smoke_tab.clone() else {
                    self.finish_smoke(false, cx);
                    return;
                };
                let Some(screen_id) = model.shown_screen_id() else {
                    return;
                };
                let target = CloseTarget::Pane {
                    screen: screen_id.to_owned(),
                    pane: tab.clone(),
                };
                if model.assess_close(0, target).is_err()
                    || !model.terminals_observed_idle(screen_id)
                {
                    // The marker can arrive before the shell's later idle
                    // snapshot. This smoke exercises the no-prompt shortcut.
                    return;
                }
                self.select(&tab, window, cx);
                self.smoke_key(window, cx, "cmd-w", "alt-w", None);
                self.smoke_stage = 6;
            }
            6 if count == 3
                && self.smoke_shortcut_checks.load(Ordering::Acquire) >= 5
                && self.visible.iter().all(|pane| {
                    self.panes
                        .get(pane)
                        .is_some_and(|view| view.terminal.read(cx).painted_current())
                }) =>
            {
                let stable = self
                    .smoke_first
                    .as_ref()
                    .and_then(|pane| self.panes.get(&model.pane_key(pane)))
                    .zip(self.smoke_initial.as_ref())
                    .is_some_and(|(view, original)| {
                        view.terminal.entity_id() == original.entity_id()
                    });
                if !stable
                    || !self.smoke_markers
                    || !self.smoke_shortcuts_clean.load(Ordering::Acquire)
                    || !self.smoke_normal_input.load(Ordering::Acquire)
                {
                    self.finish_smoke(false, cx);
                    return;
                }
                self.send(Command::CreateScreen(Some("Native Smoke 2".into())), cx);
                self.smoke_stage = 10;
            }
            10 if model.screens().len() == 2
                && model.shown_screen_id() != self.smoke_screen.as_deref()
                && count == 1 =>
            {
                self.smoke_second_screen = model.shown_screen_id().map(str::to_owned);
                let Some(first) = self.smoke_first.as_ref() else {
                    return;
                };
                let Some(view) = self.panes.get(&model.pane_key(first)) else {
                    return;
                };
                if self
                    .smoke_initial
                    .as_ref()
                    .is_none_or(|old| old.entity_id() != view.terminal.entity_id())
                {
                    self.finish_smoke(false, cx);
                    return;
                }
                self.send(
                    Command::Input {
                        route: view.route.clone(),
                        bytes: b"printf 'NATIVE_HIDDEN_SCREEN_OK\\n'\r".into(),
                    },
                    cx,
                );
                self.smoke_stage = 11;
            }
            11 if self
                .smoke_first
                .as_deref()
                .and_then(|first| self.panes.get(&model.pane_key(first)))
                .is_some_and(|view| view.tail.contains("NATIVE_HIDDEN_SCREEN_OK")) =>
            {
                self.smoke_hidden_output = true;
                if let Some(old) = self.smoke_screen.clone() {
                    self.send_captured(
                        model.source_token(),
                        Command::SwitchScreen(model.screen_key(&old)),
                        cx,
                    );
                    self.smoke_stage = 12;
                }
            }
            12 if model.shown_screen_id() == self.smoke_screen.as_deref() && count == 3 => {
                let Some(old) = self.smoke_screen.clone() else {
                    return;
                };
                let focused = model.focused_pane().map(str::to_owned);
                self.start_rename(&old, window, cx);
                self.smoke_editor_reconciles = 0;
                if let Some(pane) = focused {
                    if let Some(screen) = self.current_screen_key() {
                        if let Some(route) = self
                            .selected_model()
                            .and_then(|model| model.terminal_token(&pane))
                        {
                            self.send_captured(
                                route.source_token(),
                                Command::Focus { screen, route },
                                cx,
                            );
                        }
                    }
                }
                let Some(editor) = self.rename.as_ref() else {
                    return;
                };
                let input = editor.input.clone();
                let counter = self.smoke_terminal_inputs.as_ref().unwrap().clone();
                let clean = self.smoke_editor_clean.clone();
                let key = Keystroke::parse(if cx.platform_info().is_mac() {
                    "cmd-d"
                } else {
                    "alt-d"
                })
                .expect("fixed editor smoke keystroke");
                window.defer(cx, move |window, cx| {
                    let before = counter.load(Ordering::Relaxed);
                    window.dispatch_keystroke(key, cx);
                    let focused = input.read(cx).focus_handle(cx).is_focused(window);
                    clean.store(
                        focused && counter.load(Ordering::Relaxed) == before,
                        Ordering::Release,
                    );
                });
                self.smoke_stage = 13;
            }
            13 if count == 3
                && self.smoke_editor_reconciles > 0
                && self.smoke_editor_clean.load(Ordering::Acquire) =>
            {
                let Some(editor) = self.rename.as_ref() else {
                    return;
                };
                if !editor.input.read(cx).focus_handle(cx).is_focused(window) {
                    self.finish_smoke(false, cx);
                    return;
                }
                editor.input.update(cx, |input, cx| {
                    input.set_value("Renamed Native", window, cx)
                });
                self.finish_rename(true, window, cx);
                self.smoke_stage = 14;
            }
            14 if model.screens().iter().any(|info| {
                info.id.as_str() == self.smoke_screen.as_deref().unwrap_or("")
                    && info.name.as_deref() == Some("Renamed Native")
            }) =>
            {
                if let Some(second) = self.smoke_second_screen.clone() {
                    self.send_captured(
                        model.source_token(),
                        Command::SwitchScreen(model.screen_key(&second)),
                        cx,
                    );
                    self.smoke_stage = 15;
                }
            }
            15 if model.shown_screen_id() == self.smoke_second_screen.as_deref() => {
                if let Some(second) = self.smoke_second_screen.clone() {
                    let request_id = self.next_close_id.saturating_add(1);
                    if let Ok(plan) =
                        model.assess_close(request_id, CloseTarget::Screen { screen: second })
                    {
                        self.next_close_id = request_id;
                        self.submit_close(plan, true, cx);
                    }
                    self.smoke_stage = 16;
                }
            }
            16 if model.screens().len() == 1
                && model.shown_screen_id() == self.smoke_screen.as_deref() =>
            {
                if let Some(old) = self.smoke_screen.clone() {
                    let request_id = self.next_close_id.saturating_add(1);
                    if let Ok(plan) =
                        model.assess_close(request_id, CloseTarget::Screen { screen: old })
                    {
                        self.next_close_id = request_id;
                        self.submit_close(plan, true, cx);
                    }
                    self.smoke_stage = 17;
                }
            }
            18 if model.screens().len() == 1
                && count == 1
                && model.shown_screen_id() != self.smoke_screen.as_deref() =>
            {
                // A second Screen, to hand to another window and take back.
                self.create_screen(window, cx);
                self.smoke_stage = 19;
            }
            19 if model.screens().len() == 2 && count == 1 => {
                let (Some(key), Some(pane)) = (
                    self.current_screen_key(),
                    model.focused_pane().map(|pane| model.pane_key(pane)),
                ) else {
                    return;
                };
                let Some(terminal) = self.panes.get(&pane).map(|view| view.terminal.entity_id())
                else {
                    return;
                };
                self.smoke_moved = Some((key, pane, terminal));
                self.move_shown_screen_to_new_window(cx);
                self.smoke_stage = 20;
            }
            // The new window shows the very terminal view this one showed.
            20 if model.screens().len() == 1 && crate::windows::Windows::count(cx) == 2 => {
                let Some((key, pane, terminal)) = self.smoke_moved.clone() else {
                    return;
                };
                if !crate::windows::Windows::shows_elsewhere(self.window_id, &pane, terminal, cx) {
                    return;
                }
                let owner = model.source_token();
                self.send_captured(
                    owner,
                    Command::MoveScreenToWindow {
                        screen: key,
                        target: self.window_id,
                    },
                    cx,
                );
                self.smoke_stage = 21;
            }
            // Back here with the same view, and the emptied window closed.
            21 if model.screens().len() == 2 && crate::windows::Windows::count(cx) == 1 => {
                let same = self
                    .smoke_moved
                    .as_ref()
                    .is_some_and(|(key, pane, terminal)| {
                        self.current_screen_key().as_ref() == Some(key)
                            && self
                                .panes
                                .get(pane)
                                .is_some_and(|view| view.terminal.entity_id() == *terminal)
                    });
                if !same {
                    self.finish_smoke(false, cx);
                    return;
                }
                // The key of `window.new`, through the keymap as a key press.
                self.smoke_windows_keys = self.smoke_shortcut_checks.load(Ordering::Acquire);
                self.focus_current(window, cx);
                self.smoke_key(window, cx, "cmd-n", "ctrl-shift-n", None);
                self.smoke_stage = 22;
            }
            // The key opened a window and reached no terminal.
            22 if crate::windows::Windows::count(cx) == 2
                && self.smoke_shortcut_checks.load(Ordering::Acquire) > self.smoke_windows_keys =>
            {
                self.finish_smoke(
                    self.smoke_hidden_output && self.smoke_editor_clean.load(Ordering::Acquire),
                    cx,
                );
            }
            _ => {}
        }
    }
    /// Whether this window shows exactly this terminal view for the pane.
    pub(crate) fn shows_terminal(&self, pane: &PaneKey, terminal: EntityId) -> bool {
        self.panes
            .get(pane)
            .is_some_and(|view| view.terminal.entity_id() == terminal)
    }
    fn finish_smoke(&mut self, passed: bool, cx: &mut Context<Self>) {
        self.outcome.store(passed, Ordering::Release);
        eprintln!(
            "{}",
            serde_json::json!({"probe":"splitty-local-workspace","passed":passed,"stage":self.smoke_stage,"panes":self.panes.len(),"distinctSessionMarkers":self.smoke_markers,"shortcutChecks":self.smoke_shortcut_checks.load(Ordering::Acquire),"shortcutsNoInput":self.smoke_shortcuts_clean.load(Ordering::Acquire),"normalInput":self.smoke_normal_input.load(Ordering::Acquire),"hiddenOutput":self.smoke_hidden_output,"renameEditorKeptFocus":self.smoke_editor_reconciles > 0 && self.smoke_editor_clean.load(Ordering::Acquire),"visiblePanes":self.visible.len(),"elapsedMs":self.started.elapsed().as_millis(),"status":self.status})
        );
        self.end_application(cx);
    }
    fn drag_hover(
        &mut self,
        event: &DragMoveEvent<TabDrag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if GlobalState::is_in_deferred_context(cx) {
            if self.drop_target.take().is_some() {
                cx.notify();
            }
            return;
        }
        let drag = event.drag(cx).clone();
        let target = if drag.owner == cx.entity().entity_id() {
            let dragged = Dragged::Tab(&drag.origin);
            self.want_shelf(dragged, cx);
            self.drop_target_at(dragged, event.event.position)
        } else {
            None
        };
        self.set_drop_target(target, cx);
    }

    fn group_drag_hover(
        &mut self,
        event: &DragMoveEvent<GroupTabsDrag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if GlobalState::is_in_deferred_context(cx) {
            if self.drop_target.take().is_some() {
                cx.notify();
            }
            return;
        }
        let drag = event.drag(cx).clone();
        let target = if drag.owner == cx.entity().entity_id() {
            let dragged = Dragged::Group(&drag.origin);
            self.want_shelf(dragged, cx);
            self.drop_target_at(dragged, event.event.position)
        } else {
            None
        };
        self.set_drop_target(target, cx);
    }

    fn set_drop_target(&mut self, target: Option<DropTarget>, cx: &mut Context<Self>) {
        if self.drop_target != target {
            let previous_body = match &self.drop_target {
                Some(DropTarget::Body { slot, .. }) => Some(slot),
                _ => None,
            };
            let next_body = match &target {
                Some(DropTarget::Body { slot, .. }) => Some(slot),
                _ => None,
            };
            let marks = |target: &Option<DropTarget>| {
                matches!(
                    target,
                    Some(DropTarget::Body { .. } | DropTarget::Layout { .. })
                )
            };
            if marks(&target) && !marks(&self.drop_target) {
                self.drop_motion_generation = self.drop_motion_generation.wrapping_add(1);
            }
            self.drop_motion_duration = if previous_body
                .zip(next_body)
                .is_some_and(|(old, new)| old != new)
            {
                Duration::from_millis(300)
            } else {
                Duration::from_millis(70)
            };
            self.drop_target = target;
            cx.notify();
        }
    }

    fn tab_header_height(&self) -> Pixels {
        tab_header_pixels(
            self.appearance.tab_height,
            self.appearance.zoom.window_scale(),
        )
    }

    fn drop_target_at(&self, drag: Dragged<'_>, position: Point<Pixels>) -> Option<DropTarget> {
        let model = self.selected_model()?;
        let root = model.presentation_root()?;
        let screen = self.current_screen_key()?;
        // It covers what is under it while it is there for the drag alone.
        if self.shelf_shown().is_some_and(|it| it.contains(&position)) {
            return drag.can_minimize(model).then_some(DropTarget::Shelf);
        }
        if let Some(viewport) = self.float_viewport {
            if model.presented_floats().iter().any(|entry| {
                let projected = self
                    .float_gesture
                    .as_ref()
                    .filter(|gesture| gesture.target.floating_id() == entry.id.as_str())
                    .map_or_else(
                        || {
                            floating::project(
                                &entry.bounds,
                                viewport,
                                self.appearance.zoom.window_scale(),
                            )
                        },
                        |gesture| gesture.preview,
                    );
                projected.contains(&position)
            }) {
                return None;
            }
        }
        // As in the web client, the layout's own edges win over the groups'.
        if let (Some(viewport), LayoutNode::Split { id: root_id, .. }) = (self.drop_area(), root) {
            let activation = px(LAYOUT_EDGE_ACTIVATION * self.appearance.zoom.window_scale());
            if let Some(placement) = model
                .maximized_slot_id()
                .is_none()
                .then(|| layout_edge_zone(viewport, position, activation))
                .flatten()
            {
                if drag
                    .check_move(model, root_id.as_str(), placement)
                    .is_ok_and(|moves| moves)
                {
                    return Some(DropTarget::Layout { placement });
                }
            }
        }
        self.slot_bounds.iter().find_map(|(slot, bounds)| {
            if slot.screen() != &screen {
                return None;
            }
            slot_by_id(root, slot.node_id())?;
            if !bounds.contains(&position) {
                return None;
            }
            if position.y < bounds.top() + self.tab_header_height() {
                let LayoutNode::Slot { pane_ids, .. } = slot_by_id(root, slot.node_id())? else {
                    return None;
                };
                let scroll = self.tab_scrolls.get(slot)?;
                let relative = |marker: Bounds<Pixels>| Bounds {
                    origin: point(marker.left() - bounds.left(), marker.top() - bounds.top()),
                    size: marker.size,
                };
                // Over a tab, mark its left/right half and place before/after it;
                // over the empty bar space, mark that space and place last.
                let (before, marker) = match tab_drop(
                    scroll.handle.bounds(),
                    position,
                    pane_ids.len(),
                    scroll.handle.offset().x,
                    |index| scroll.handle.bounds_for_item(index),
                ) {
                    Some((index, marker)) => (
                        tab_drop_before(
                            &pane_ids
                                .iter()
                                .map(|pane| pane.as_str())
                                .collect::<Vec<_>>(),
                            index,
                            drag.pane_id(),
                        )
                        .map(ToOwned::to_owned),
                        marker,
                    ),
                    None => (
                        None,
                        *self
                            .tab_voids
                            .get(slot)
                            .filter(|void| void.contains(&position))?,
                    ),
                };
                drag.can_place(model, slot.node_id(), before.as_deref())
                    .then(|| DropTarget::Header {
                        slot: slot.clone(),
                        before,
                        marker: relative(marker),
                    })
            } else {
                let placement = body_drop_zone(*bounds, self.tab_header_height(), position)?;
                drag.check_move(model, slot.node_id(), placement)
                    .is_ok()
                    .then(|| DropTarget::Body {
                        slot: slot.clone(),
                        placement,
                    })
            }
        })
    }

    fn drop_pane(
        &mut self,
        drag: &TabDrag,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop_target = None;
        if drag.owner != cx.entity().entity_id() || GlobalState::is_in_deferred_context(cx) {
            return;
        }
        let intent = self.drop_target_at(Dragged::Tab(&drag.origin), window.mouse_position());
        if let (Some(model), Some(intent)) = (self.selected_model(), intent) {
            match intent {
                DropTarget::Body { slot, placement } if slot.node_id() == target => {
                    match model.check_move(&drag.origin, slot.node_id(), placement) {
                        Ok(true) => self.send_captured(
                            drag.origin.source_token(),
                            Command::MovePane {
                                drag: drag.origin.clone(),
                                target: slot.node_id().to_owned(),
                                placement,
                            },
                            cx,
                        ),
                        Ok(false) => {}
                        Err(error) => self.status = error.to_string(),
                    }
                }
                DropTarget::Layout { placement } => {
                    let root = model
                        .presentation_root()
                        .map(|root| root.id().to_string())
                        .unwrap_or_default();
                    match model.check_move(&drag.origin, &root, placement) {
                        Ok(true) => self.send_captured(
                            drag.origin.source_token(),
                            Command::MovePane {
                                drag: drag.origin.clone(),
                                target: root,
                                placement,
                            },
                            cx,
                        ),
                        Ok(false) => {}
                        Err(error) => self.status = error.to_string(),
                    }
                }
                DropTarget::Header { slot, before, .. } if slot.node_id() == target => {
                    match model.check_place_tab(&drag.origin, slot.node_id(), before.as_deref()) {
                        Ok(true) => self.send_captured(
                            drag.origin.source_token(),
                            Command::PlaceTab {
                                drag: drag.origin.clone(),
                                target: slot.node_id().to_owned(),
                                before,
                            },
                            cx,
                        ),
                        Ok(false) => {}
                        Err(error) => self.status = error.to_string(),
                    }
                }
                _ => {}
            }
        }
        cx.notify();
    }

    /// The empty area of a group's tab bar, right of its tabs and new tab
    /// actions: dragging it drags a tiled group as a whole, a double click
    /// maximizes the group.
    fn render_group_grip(
        &self,
        slot: &str,
        slot_key: &LayoutKey,
        ready: bool,
        surface: Surface,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let grip = div()
            .id(SharedString::from(format!("group-grip-{slot_key}")))
            .when(cfg!(all(test, feature = "ui-test-support")), |grip| {
                let slot = slot.to_owned();
                grip.debug_selector(move || format!("group-grip-{slot}"))
            })
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(ready, |grip| {
                let bar = slot_key.clone();
                grip.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if !GlobalState::is_in_deferred_context(cx) {
                        this.click_bar(&bar, event.click_count(), window, cx);
                    }
                }))
            });
        let origin = (ready
            && !self.tab_prefs.locked
            && surface == Surface::Tiled
            && !GlobalState::is_in_deferred_context(cx))
        .then(|| {
            // A maximized group has nowhere to go.
            let model = self.selected_model()?;
            let tiled = model.maximized_slot_id().is_none();
            tiled.then(|| model.capture_group_drag(slot)).flatten()
        })
        .flatten();
        let Some(origin) = origin else {
            return grip;
        };
        let title = self
            .selected_model()
            .and_then(|model| {
                let shown = origin.shown_pane();
                let (_, tabs) = model.displayed_tabs(slot)?;
                let index = tabs.iter().position(|pane| *pane == shown)?;
                Some(
                    model
                        .snapshot()?
                        .panes
                        .iter()
                        .find(|(id, _)| id.as_str() == shown)
                        .and_then(|(_, pane)| pane.title.clone())
                        .filter(|title| !title.is_empty())
                        .unwrap_or_else(|| {
                            let number = model.tab_number(shown).unwrap_or(index + 1);
                            format!("Terminal {number}")
                        }),
                )
            })
            .unwrap_or_default();
        let title = match origin.tab_count() {
            0 | 1 => title,
            count => format!("{title} (+{})", count - 1),
        };
        let appearance = self.appearance.clone();
        grip.on_drag(
            GroupTabsDrag {
                origin,
                owner: cx.entity().entity_id(),
            },
            move |_, grab, _, cx| {
                cx.new(|_| DragPreview {
                    title: title.clone(),
                    active: true,
                    appearance: appearance.clone(),
                    grab,
                })
            },
        )
    }

    /// A tab group dropped on group `target`'s body or tab bar, or on an edge
    /// of the whole layout: one `arrange_panes` with the moved group.
    fn drop_group(
        &mut self,
        drag: &GroupTabsDrag,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop_target = None;
        if drag.owner != cx.entity().entity_id() || GlobalState::is_in_deferred_context(cx) {
            return;
        }
        let intent = self.drop_target_at(Dragged::Group(&drag.origin), window.mouse_position());
        let (Some(model), Some(intent)) = (self.selected_model(), intent) else {
            cx.notify();
            return;
        };
        let (node, placement, before) = match intent {
            DropTarget::Body { slot, placement } if slot.node_id() == target => {
                (slot.node_id().to_owned(), placement, None)
            }
            DropTarget::Header { slot, before, .. } if slot.node_id() == target => {
                (slot.node_id().to_owned(), MovePlacement::Tab, before)
            }
            DropTarget::Layout { placement } => (
                model
                    .presentation_root()
                    .map(|root| root.id().to_string())
                    .unwrap_or_default(),
                placement,
                None,
            ),
            _ => {
                cx.notify();
                return;
            }
        };
        match model.check_group_move(&drag.origin, &node, placement, before.as_deref()) {
            Ok(true) => self.send_captured(
                drag.origin.source_token(),
                Command::MoveGroup {
                    drag: drag.origin.clone(),
                    target: node,
                    placement,
                    before,
                },
                cx,
            ),
            Ok(false) => {}
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Whether a divider is held or the Drawer makes or takes room.
    fn resizes_panes(&self) -> bool {
        self.drag.is_some() || self.drawer_moves
    }

    fn begin_resize(
        &mut self,
        source: SourceToken,
        node: LayoutKey,
        split: (Axis, usize, Vec<f64>),
        position: Point<Pixels>,
    ) {
        let (axis, index, sizes) = split;
        let Some(children) = self.selected_model().and_then(|model| {
            (model.source_token() == source)
                .then(|| resize_split(model, &node))
                .flatten()
                .and_then(|(current_axis, children, current_sizes)| {
                    (current_axis == axis && current_sizes == sizes).then_some(children)
                })
        }) else {
            return;
        };
        if let Some(bounds) = self.split_bounds.get(&node).copied() {
            self.drag = Some(ResizeDrag {
                node,
                source,
                axis,
                index,
                start: position,
                bounds,
                children,
                pending: sizes.clone(),
                sizes,
                last_sent: Instant::now() - Duration::from_secs(1),
                released: false,
            });
        }
    }
    fn drag_resize(&mut self, position: Point<Pixels>, force: bool, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        if drag.released {
            return;
        }
        if !self
            .model
            .as_ref()
            .and_then(|window| {
                window
                    .shown_key()
                    .and_then(|key| window.source(key.source_id()))
            })
            .is_some_and(|model| {
                model.source_token() == drag.source
                    && resize_split(model, &drag.node).is_some_and(|(axis, children, _)| {
                        axis == drag.axis && children == drag.children
                    })
            })
        {
            self.drag = None;
            return;
        }
        let (delta, extent) = match drag.axis {
            Axis::Horizontal => (position.x - drag.start.x, drag.bounds.size.width),
            Axis::Vertical => (position.y - drag.start.y, drag.bounds.size.height),
        };
        if let Some(sizes) = resized_pair(
            &drag.sizes,
            drag.index,
            f64::from(f32::from(delta)) / f64::from(f32::from(extent).max(1.)),
        ) {
            if drag.pending != sizes {
                drag.pending = sizes;
                // The divider is drawn from the drag, ahead of the model.
                cx.notify();
            }
        }
        if force || drag.last_sent.elapsed() >= Duration::from_millis(32) {
            drag.last_sent = Instant::now();
            let command = Command::ResizeSplit {
                screen: drag.node.screen().clone(),
                node: drag.node.node_id().to_owned(),
                sizes: drag.pending.clone(),
            };
            let source = drag.source;
            self.send_captured(source, command, cx);
        }
    }
    /// The button went up: send the last sizes and keep drawing them until
    /// the model, which has them next, is published.
    fn end_resize(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.drag_resize(position, true, cx);
        let Some(drag) = &mut self.drag else {
            return;
        };
        drag.released = true;
        // A resize that was not admitted publishes no model.
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.drag.take_if(|drag| drag.released).is_some() {
                    cx.notify();
                }
            });
        })
        .detach();
    }
    /// `refocused` when the keyboard has gone to another pane of the Screen.
    fn reconcile_float_order(
        &mut self,
        window: &WindowWorkspace,
        model: &SourceWorkspace,
        refocused: bool,
    ) {
        let known_screens: HashSet<_> = window
            .opened()
            .iter()
            .map(|entry| entry.key().clone())
            .collect();
        self.float_order
            .retain(|screen, _| known_screens.contains(screen));
        let Some(screen) = model.shown_screen_id() else {
            return;
        };
        let canonical = model
            .snapshot()
            .map_or(&[][..], |snapshot| snapshot.floating.as_slice());
        let order = self
            .float_order
            .entry(model.screen_key(screen))
            .or_default();
        let ids: Vec<_> = canonical.iter().map(|entry| entry.id.to_string()).collect();
        floating::reconcile_order(order, &ids);
        // Coming from the shelf or the Drawer, a group can lie behind others.
        let focused = model.focused_pane().filter(|_| refocused);
        if let Some(entry) = focused.and_then(|pane| model.floating_for_pane(pane)) {
            floating::raise(order, entry.id.as_str());
        }
    }
    fn raise_float(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(screen) = self.selected_model().and_then(|model| {
            model
                .shown_screen_id()
                .map(|screen| model.screen_key(screen))
        }) else {
            return;
        };
        if floating::raise(self.float_order.entry(screen).or_default(), id) {
            cx.notify();
        }
    }
    fn float_at(&self, position: Point<Pixels>) -> Option<String> {
        let model = self.selected_model()?;
        let viewport = self.float_viewport?;
        let order = self
            .float_order
            .get(&model.screen_key(model.shown_screen_id()?))?;
        order.iter().rev().find_map(|id| {
            let entry = model
                .presented_floats()
                .iter()
                .find(|entry| entry.id.as_str() == id)?;
            let bounds = self
                .float_gesture
                .as_ref()
                .filter(|gesture| gesture.target.floating_id() == id)
                .map_or_else(
                    || {
                        floating::project(
                            &entry.bounds,
                            viewport,
                            self.appearance.zoom.window_scale(),
                        )
                    },
                    |gesture| gesture.preview,
                );
            bounds.contains(&position).then(|| id.clone())
        })
    }
    fn submit_float_action(
        &mut self,
        source: SourceToken,
        request_id: Uuid,
        command: Command,
        restore_focus: bool,
        cx: &mut Context<Self>,
    ) {
        if self.pending_float.is_some() {
            return;
        }
        match self.commands.try_send(WorkerCommand::new(source, command)) {
            Ok(()) => {
                self.pending_float = Some(PendingFloat {
                    source,
                    request_id,
                    restore_focus,
                })
            }
            Err(error) => {
                self.status = format!("Floating action not sent: {error}");
                cx.notify();
            }
        }
    }
    fn dock_float(&mut self, id: &str, cx: &mut Context<Self>) {
        let target = self
            .selected_model()
            .and_then(|model| model.capture_float(id).ok());
        if let Some(target) = target {
            let request_id = Uuid::new_v4();
            self.submit_float_action(
                target.source_token(),
                request_id,
                Command::DockFloat { request_id, target },
                true,
                cx,
            );
        } else {
            self.status = "Floating group changed; Dock was not sent".into();
            cx.notify();
        }
    }
    fn begin_float_gesture(
        &mut self,
        id: &str,
        kind: FloatGestureKind,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if GlobalState::is_in_deferred_context(cx) {
            return;
        }
        let Some(viewport) = self.float_viewport else {
            return;
        };
        let Some(model) = self.selected_model() else {
            return;
        };
        let Some(entry) = model.floating(id) else {
            return;
        };
        let Ok(target) = model.capture_float(id) else {
            return;
        };
        let zoom = self.appearance.zoom.window_scale();
        let initial = floating::project(&entry.bounds, viewport, zoom);
        self.float_gesture = Some(FloatGesture {
            target,
            source: model.source_token(),
            screen: model.screen_key(model.shown_screen_id().unwrap_or_default()),
            kind,
            origin: position,
            viewport,
            zoom,
            initial,
            preview: initial,
        });
        self.raise_float(id, cx);
    }
    fn move_float_gesture(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(gesture) = self.float_gesture.as_ref() else {
            return;
        };
        let valid = self.float_viewport == Some(gesture.viewport)
            && self.appearance.zoom.window_scale() == gesture.zoom
            && self
                .selected_model()
                .is_some_and(|model| model.validate_float(&gesture.target).is_ok());
        if !valid {
            self.float_gesture = None;
            cx.notify();
            return;
        }
        let next = floating::moved(gesture, position);
        if let Some(gesture) = self.float_gesture.as_mut() {
            if gesture.preview != next {
                gesture.preview = next;
                cx.notify();
            }
        }
    }
    fn finish_float_gesture(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.move_float_gesture(position, cx);
        let Some(gesture) = self.float_gesture.take() else {
            return;
        };
        if !floating::changed(gesture.initial, gesture.preview) {
            return;
        }
        let request_id = Uuid::new_v4();
        let bounds = floating::normalized(gesture.preview, gesture.viewport);
        self.submit_float_action(
            gesture.source,
            request_id,
            Command::MoveFloat {
                request_id,
                target: gesture.target,
                bounds,
            },
            false,
            cx,
        );
        cx.notify();
    }
    fn render_drop_highlight(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let viewport = self.float_viewport?;
        let target = match &self.drop_target {
            Some(DropTarget::Body { slot, placement }) => {
                // Like the web client, the marker covers the group's content
                // below its tab bar, the area the body drop zones measure.
                let bounds = slot_body(*self.slot_bounds.get(slot)?, self.tab_header_height())?;
                let local = drop_highlight(bounds, *placement);
                Bounds {
                    origin: point(
                        bounds.origin.x + local.origin.x - viewport.origin.x,
                        bounds.origin.y + local.origin.y - viewport.origin.y,
                    ),
                    size: local.size,
                }
            }
            Some(DropTarget::Layout { placement }) => layout_edge_marker(
                self.drop_area().unwrap_or(viewport).size,
                *placement,
                px(LAYOUT_EDGE_MARKER * self.appearance.zoom.window_scale()),
            ),
            _ => return None,
        };
        let bounds = transition(
            format!("drop-highlight-{}", self.drop_motion_generation),
            target,
            Transition::new(self.drop_motion_duration).easing(Easing::EaseOut),
            window,
            cx,
        );
        Some(
            div()
                .id("workspace-drop-highlight")
                .when(cfg!(all(test, feature = "ui-test-support")), |highlight| {
                    highlight.debug_selector(|| "workspace-drop-highlight".into())
                })
                .absolute()
                .left(bounds.origin.x)
                .top(bounds.origin.y)
                .w(bounds.size.width)
                .h(bounds.size.height)
                // The theme's `hover-bg` fill and `drag-over-border`.
                .bg(rgba(self.appearance.hover_overlay))
                .when_some(self.appearance.drag_over_border, |marker, border| {
                    bordered(marker, px(border.width)).border_color(rgb(border.color))
                })
                .into_any_element(),
        )
    }

    /// Why a pane shows no terminal.
    /// Why the terminal of a pane does not open. None while it still may.
    fn missing_terminal(&self, pane: &str) -> Option<String> {
        self.selected_model()
            .and_then(|model| model.template_launch_error(pane))
            .map(|reason| format!("Terminal failed to start: {reason}"))
            .or_else(|| job_outcome(self.selected_model()?.snapshot()?, pane))
    }
    /// What keeps the shown Screen of a host from being used right now.
    fn shown_screen_message(&self) -> Option<&'static str> {
        use splitty_client_core::workspace::OpenedScreenState;
        if !self.is_remote_selected() {
            return None;
        }
        let key = self.current_screen_key()?;
        let opened = self.model.as_ref()?.opened();
        match opened.iter().find(|entry| entry.key() == &key)?.state() {
            OpenedScreenState::Ready => None,
            OpenedScreenState::Loading => Some("Opening remote Screen…"),
            OpenedScreenState::Missing => {
                Some("This Screen is missing on its host. Detach it from Screens.")
            }
            OpenedScreenState::Reconnecting => Some("Reconnecting to the host… Terminal input is paused, and the picture is the last one received."),
            OpenedScreenState::Offline => {
                Some("Host offline. Terminal input is unavailable until reconnection.")
            }
        }
    }
    fn render_node(
        &self,
        node: &LayoutNode,
        surface: Surface,
        projection: &ScreenProjection<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let interactive = projection.is_interactive();
        match node {
            LayoutNode::Slot { id, pane_ids, .. } => {
                if let Some(slot) = self.render_presented_slot(node, projection, cx) {
                    return slot;
                }
                let slot_key = projection.key().layout_key(id.as_str());
                let selected = self
                    .selected_model()
                    .and_then(|model| model.selected_pane(node));
                let scroll = self.tab_scrolls.get(&slot_key).cloned().unwrap_or_default();
                let tracked = scroll.clone();
                let weak = cx.entity().downgrade();
                let slot_for_width = slot_key.clone();
                let identity = self.selected_model().map(SourceWorkspace::source_token);
                let ready = identity.is_some_and(|source| self.looks_ready(source));
                let focused = self
                    .selected_model()
                    .and_then(SourceWorkspace::focused_pane)
                    .is_some_and(|pane| pane_ids.iter().any(|id| id.as_str() == pane));
                let chrome_scale = self.appearance.zoom.window_scale();
                let mut tabs = screen_motion::style_tab_strip(
                    &self.appearance,
                    div()
                        .on_children_prepainted(move |_, window, _| {
                            let width = tracked.handle.bounds().size.width;
                            if width <= px(0.) {
                                return;
                            }
                            let previous = tracked.last_width.replace(Some(width));
                            if previous.is_some_and(|old| width >= old) {
                                return;
                            }
                            let Some(owner) = identity else {
                                return;
                            };
                            let weak = weak.clone();
                            let slot = slot_for_width.clone();
                            let tracked = tracked.clone();
                            window.on_next_frame(move |_, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    let same_handle =
                                        this.tab_scrolls.get(&slot).is_some_and(|current| {
                                            Rc::ptr_eq(&current.last_width, &tracked.last_width)
                                        });
                                    let same_screen = this.selected_model().is_some_and(|model| {
                                        model.source_token() == owner
                                            && model.shown_screen_id()
                                                == Some(slot.screen().screen_id())
                                            && model.screen_key(slot.screen().screen_id())
                                                == *slot.screen()
                                    });
                                    if same_handle && same_screen {
                                        this.reveal_selected_slot(slot.node_id());
                                        cx.notify();
                                    }
                                });
                            });
                        })
                        .id(SharedString::from(format!("tab-strip-{slot_key}")))
                        .flex()
                        .flex_initial()
                        .min_w_0()
                        .h(chrome_rems(self.appearance.tab_height))
                        .overflow_x_scroll()
                        .restrict_scroll_to_axis()
                        .track_scroll(&scroll.handle),
                )
                .on_scroll({
                    let slot = id.to_string();
                    let screen = self
                        .selected_model()
                        .and_then(SourceWorkspace::shown_screen_id)
                        .unwrap_or_default()
                        .to_owned();
                    let source = identity;
                    cx.listener(move |this, event: &ScrollEvent, window, cx| {
                        if let Some(source) = source {
                            this.chrome_wheel(
                                source,
                                WheelTarget::Slot {
                                    screen: screen.clone(),
                                    slot: slot.clone(),
                                },
                                event,
                                window,
                                cx,
                            );
                        }
                    })
                });
                let maximized = self
                    .selected_model()
                    .is_some_and(|model| model.maximized_slot_id() == Some(id.as_str()));
                for (index, pane) in pane_ids.iter().enumerate() {
                    let Some(pane_key) = self
                        .selected_model()
                        .map(|model| model.pane_key(pane.as_str()))
                    else {
                        continue;
                    };
                    let key = pane.to_string();
                    let close = key.clone();
                    let middle_close = key.clone();
                    let right_click = key.clone();
                    let close_weak = cx.entity().downgrade();
                    let tab_source = identity;
                    let tab_screen = slot_key.screen().clone();
                    let tab_bar = slot_key.clone();
                    let close_bar = slot_key.clone();
                    let scratchpad_bar = slot_key.clone();
                    let close_selector = pane.to_string();
                    let right_screen = slot_key.screen().clone();
                    let close_source = identity;
                    let close_screen = slot_key.screen().clone();
                    let middle_source = identity;
                    let middle_screen = slot_key.screen().clone();
                    let active = selected == Some(pane.as_str());
                    let title = self
                        .selected_model()
                        .and_then(SourceWorkspace::snapshot)
                        .and_then(|screen| screen.panes.get(pane))
                        .and_then(|pane| pane.title.clone())
                        .filter(|title| !title.is_empty())
                        .unwrap_or_else(|| {
                            let model = self.selected_model();
                            let number = model.and_then(|model| model.tab_number(pane.as_str()));
                            format!("Terminal {}", number.unwrap_or(index + 1))
                        });
                    let title = self
                        .folder_path(&pane_key)
                        .map(|path| {
                            path.rsplit('/')
                                .next()
                                .filter(|s| !s.is_empty())
                                .unwrap_or("/")
                                .to_owned()
                        })
                        .or_else(|| self.page_title(&pane_key, cx))
                        .unwrap_or(title);
                    let drag_title = title.clone();
                    let drag_appearance = self.appearance.clone();
                    let has_scratchpad = self.pane_has_scratchpad_text(pane.as_str(), cx);
                    let scratchpad_pane = pane.to_string();
                    let scratchpad_screen = slot_key.screen().clone();
                    let scratchpad_source = identity;
                    let scratchpad_weak = cx.entity().downgrade();
                    tabs = tabs.child(
                        screen_motion::tab_surface(&self.appearance, active, focused, index == 0)
                            .when(maximized && !active, |tab| {
                                tab.text_color(look::dyed_tab_text(&self.appearance))
                            })
                            .id(SharedString::from(format!("tab-{slot_key}-{pane_key}")))
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                if ready && !GlobalState::is_in_deferred_context(cx) {
                                    let clicks = event.click_count();
                                    let Some(source) = tab_source.filter(|_| {
                                        this.click_bar(&tab_bar, clicks, window, cx)
                                    }) else {
                                        return;
                                    };
                                    this.select_captured(source, &tab_screen, &key, window, cx);
                                }
                            }))
                            .on_aux_click(cx.listener(
                                move |this, event: &ClickEvent, window, cx| {
                                    if !matches!(event, ClickEvent::Mouse(click) if click.up.button == MouseButton::Middle)
                                    {
                                        return;
                                    }
                                    cx.stop_propagation();
                                    if ready && !GlobalState::is_in_deferred_context(cx) {
                                        if let Some(source) = middle_source {
                                            this.request_close_captured(
                                                source,
                                                CloseTarget::Pane {
                                                    screen: middle_screen.screen_id().to_owned(),
                                                    pane: middle_close.clone(),
                                                },
                                                window,
                                                cx,
                                            );
                                        }
                                    }
                                },
                            ))
                            .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                        cx.stop_propagation();
                                        if let Some(source) = tab_source {
                                            this.open_tab_context_menu_captured(
                                                source,
                                                &right_screen,
                                                &right_click,
                                                event.position,
                                                window,
                                                cx,
                                            );
                                        }
                                    }),
                                )
                            .when_some(
                                (ready
                                    && !self.tab_prefs.locked
                                    && surface == Surface::Tiled
                                    && !GlobalState::is_in_deferred_context(cx))
                                .then(|| {
                                    self.selected_model()
                                        .and_then(|model| model.capture_drag(pane.as_str()))
                                })
                                .flatten(),
                                |view, origin| {
                                    view.on_drag(
                                        TabDrag {
                                            origin,
                                            owner: cx.entity().entity_id(),
                                        },
                                        move |_, grab, _, cx| {
                                            cx.new(|_| DragPreview {
                                                title: drag_title.clone(),
                                                active,
                                                appearance: drag_appearance.clone(),
                                                grab,
                                            })
                                        },
                                    )
                                },
                            )
                            .child(
                                {
                                    let (icon, text) = drawer::split_title_icon(&title);
                                    screen_motion::tab_label(
                                        self.render_tab_mark(&pane_key, icon, cx),
                                        text,
                                    )
                                }
                                    .id(SharedString::from(format!("drag-tab-{slot_key}-{pane_key}")))
                                    // A menu opened on the tab is not covered by its title.
                                    .when(self.tab_context_menu.is_none(), |label| {
                                        let title = title.clone();
                                        label.tooltip(move |window, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(
                                                title.clone(),
                                            )
                                            .build(window, cx)
                                        })
                                    })
                                    .when(cfg!(all(test, feature = "ui-test-support")), |label| {
                                        label.debug_selector(|| {
                                            format!("tab-title-{}-{title}", pane.as_str())
                                        })
                                    }),
                            )
                            .when(has_scratchpad, |tab| {
                                tab.child(
                                    Button::new(SharedString::from(format!(
                                        "tab-scratchpad-{slot_key}-{pane_key}"
                                    )))
.focus_ring(focus_visible(cx))
                                    .accessibility_label("Scratchpad holds text")
                                    .tooltip("The scratchpad holds text")
                                    .child(
                                        Icon::new(IconName::FileText)
                                            .size(chrome_rems(11.))
                                            .text_color(rgb(self.appearance.accent)),
                                    )
                                    .ghost()
                                    .compact()
                                    .with_size(px(screen_motion::TAB_CLOSE_BOX * chrome_scale))
                                    .size(chrome_rems(screen_motion::TAB_CLOSE_BOX))
                                    .p_0()
                                    .ml(chrome_rems(4.))
                                    .disabled(!ready)
                                    .on_click(move |event, window, cx| {
                                        cx.stop_propagation();
                                        let clicks = event.click_count();
                                        let _ = scratchpad_weak.update(cx, |this, cx| {
                                            let source = scratchpad_source.filter(|_| {
                                                let button = "tab-scratchpad";
                                                this.click_tab_button(&scratchpad_bar, button, clicks, window, cx)
                                            });
                                            if let Some(source) = source {
                                                this.select_captured(
                                                    source,
                                                    &scratchpad_screen,
                                                    &scratchpad_pane,
                                                    window,
                                                    cx,
                                                );
                                                this.toggle_scratchpad(
                                                    &scratchpad_pane,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        });
                                    }),
                                )
                            })
                            .when(active || !self.tab_prefs.close_selected_only, |tab| tab.child(
                                Button::new(SharedString::from(format!(
                                    "close-{slot_key}-{pane_key}"
                                )))
.focus_ring(focus_visible(cx))
                                .accessibility_label(format!("Close {title}"))
                                .tooltip(format!("Close {title}"))
                                .child(
                                    Icon::new(IconName::X)
                                        .size(chrome_rems(screen_motion::TAB_CLOSE_ICON)),
                                )
                                .ghost()
                                .compact()
                                .with_size(px(screen_motion::TAB_CLOSE_BOX * chrome_scale))
                                .size(chrome_rems(screen_motion::TAB_CLOSE_BOX))
                                .p_0()
                                .ml(chrome_rems(screen_motion::TAB_LABEL_GAP))
                                .disabled(!ready)
                                .debug_selector(move || format!("tab-close-{close_selector}"))
                                .on_click(
                                    move |event, window, cx| {
                                        cx.stop_propagation();
                                        let clicks = event.click_count();
                                        let _ = close_weak.update(cx, |this, cx| {
                                            // Closing one tab after the other is meant.
                                            let source = close_source.filter(|_| {
                                                this.click_tab_button(&close_bar, "tab-close", clicks, window, cx)
                                            });
                                            if let Some(source) = source {
                                                this.request_close_captured(
                                                    source,
                                                    CloseTarget::Pane {
                                                        screen: close_screen.screen_id().to_owned(),
                                                        pane: close.clone(),
                                                    },
                                                    window,
                                                    cx,
                                                );
                                            }
                                        });
                                    },
                                ),
                            )),
                    );
                }
                let header = look::tab_bar(&self.appearance, maximized)
                    .group(screen_motion::TAB_BAR_GROUP)
                    .children(self.render_restore(&slot_key, selected, cx))
                    .child(tabs)
                    .child(self.render_group_new_tab_actions(id.as_str(), selected, window, cx))
                    .child(
                        self.render_group_grip(id.as_str(), &slot_key, ready, surface, cx)
                            .child({
                                let entity = cx.entity();
                                let void_key = slot_key.clone();
                                canvas(
                                    move |bounds, _, cx| {
                                        entity.update(cx, |this, _| {
                                            this.tab_voids.insert(void_key.clone(), bounds);
                                        })
                                    },
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .size_full()
                            }),
                    )
                    .child(self.render_group_actions(id.as_str(), selected, surface, cx));
                let bounds_id = slot_key.clone();
                let bounds_source = identity;
                let target = id.to_string();
                let entity = cx.entity();
                let mut slot = div()
                    .id(SharedString::from(format!("slot-{slot_key}")))
                    .relative()
                    .when(surface == Surface::Tiled, |slot| {
                        let group_target = target.clone();
                        slot.on_drop(cx.listener(move |this, drag: &TabDrag, window, cx| {
                            this.drop_pane(drag, &target, window, cx)
                        }))
                        .on_drop(cx.listener(
                            move |this, drag: &GroupTabsDrag, window, cx| {
                                this.drop_group(drag, &group_target, window, cx)
                            },
                        ))
                    })
                    .size_full()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                entity.update(cx, |this, cx| {
                                    if !this.selected_model().is_some_and(|model| {
                                        Some(model.source_token()) == bounds_source
                                            && model.shown_screen_id()
                                                == Some(bounds_id.screen().screen_id())
                                            && model.screen_key(bounds_id.screen().screen_id())
                                                == *bounds_id.screen()
                                    }) {
                                        return;
                                    }
                                    let previous =
                                        this.slot_bounds.insert(bounds_id.clone(), bounds);
                                    if chrome::compact_group_actions(
                                        previous.map(|bounds| bounds.size.width),
                                        chrome_scale,
                                    ) != chrome::compact_group_actions(
                                        Some(bounds.size.width),
                                        chrome_scale,
                                    ) {
                                        cx.notify();
                                    }
                                })
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(header);
                if let Some(pane) = selected {
                    if let Some(view) = self
                        .selected_model()
                        .and_then(|model| self.panes.get(&model.pane_key(pane)))
                    {
                        let focus = pane.to_owned();
                        let focus_source = identity;
                        let focus_screen = slot_key.screen().clone();
                        let model = self.selected_model();
                        let attached =
                            model.is_some_and(|m| m.session_ready(view.route.session_id()));
                        let blank = !attached && view.terminal.read(cx).bytes == 0;
                        if interactive && self.agent_in_sight(&view.route) {
                            if let Some(strip) = self.agent_strip(view, cx) {
                                slot = slot.child(strip);
                            }
                        }
                        slot = slot.child(
                            div()
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .min_w_0()
                                .overflow_hidden()
                                // Entries of an explorer leave their paths.
                                .when(interactive && !view.show_agent, |body| {
                                    let (owner, key) = (cx.weak_entity(), view.route.pane_key());
                                    let to = key.clone();
                                    body.can_drop(move |drag, _, cx| {
                                        let drag = drag.downcast_ref::<viewer::EntryDrag>();
                                        let owner = drag.zip(owner.upgrade());
                                        owner.is_some_and(|(drag, owner)| {
                                            owner.read(cx).takes_entry_paths(&key, drag)
                                        })
                                    })
                                    .drag_over::<viewer::EntryDrag>(|body, _, _, _| {
                                        body.opacity(0.7)
                                    })
                                    .on_drop(cx.listener(
                                        move |this, drag: &viewer::EntryDrag, window, cx| {
                                            this.drop_entry_paths(&to, drag, window, cx)
                                        },
                                    ))
                                })
                                .capture_any_mouse_down(cx.listener(
                                    move |this, event: &MouseDownEvent, _, cx| {
                                        if event.button == MouseButton::Left {
                                            if let Some(source) = focus_source {
                                                this.focus_captured(
                                                    source,
                                                    &focus_screen,
                                                    &focus,
                                                    cx,
                                                );
                                            }
                                        }
                                    },
                                ))
                                .child({
                                    if let Some(panel) =
                                        view.agent.as_ref().filter(|_| view.show_agent)
                                    {
                                        panel.clone().into_any_element()
                                    } else {
                                        view.terminal.read(cx).surface().into_any_element()
                                    }
                                })
                                .when(blank, |d| d.child(working::Wait(OPENING.into()))),
                        );
                        if interactive {
                            if let Some(scratchpad) = self.render_scratchpad(pane, &slot_key, cx) {
                                slot = slot.child(scratchpad);
                            }
                        }
                    } else if self.is_viewer_pane(pane) {
                        slot = slot
                            .child(div().flex_1().min_h_0().child(self.render_viewer(pane, cx)));
                    } else {
                        slot = slot.child(div().relative().flex_1().min_h_0().map(|d| {
                            match self.missing_terminal(pane) {
                                Some(message) => d.p_3().child(message),
                                None => d.child(working::Wait(OPENING.into())),
                            }
                        }));
                    }
                }
                match if surface == Surface::Tiled {
                    self.drop_target.as_ref()
                } else {
                    None
                } {
                    Some(DropTarget::Header {
                        slot: target,
                        marker,
                        ..
                    }) if target == &slot_key => {
                        slot = slot.child(
                            div()
                                .absolute()
                                .left(marker.left())
                                .top(marker.top())
                                .w(marker.size.width)
                                .h(marker.size.height)
                                .bg(rgba(self.appearance.hover_overlay))
                                .when_some(self.appearance.drag_over_border, |mark, border| {
                                    bordered(mark, px(border.width)).border_color(rgb(border.color))
                                }),
                        );
                    }
                    _ => {}
                }
                slot.children(selected.and_then(|pane| self.render_assistant_frame(pane, cx)))
                    .children(self.render_arrange_mark(focused && interactive))
                    .into_any_element()
            }
            LayoutNode::Split {
                id,
                axis,
                children,
                sizes,
            } => {
                let split_key = projection.key().layout_key(id.as_str());
                let horizontal = *axis == Axis::Horizontal;
                let bounds_id = split_key.clone();
                let bounds_source = Some(projection.owner());
                let entity = cx.entity();
                let mut split = div()
                    .id(SharedString::from(format!("split-{split_key}")))
                    .relative()
                    .size_full()
                    .flex()
                    .min_w_0()
                    .min_h_0()
                    .when(!horizontal, |view| view.flex_col())
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                if !interactive {
                                    return;
                                }
                                entity.update(cx, |this, _| {
                                    if !this.selected_model().is_some_and(|model| {
                                        Some(model.source_token()) == bounds_source
                                            && model.shown_screen_id()
                                                == Some(bounds_id.screen().screen_id())
                                            && model.screen_key(bounds_id.screen().screen_id())
                                                == *bounds_id.screen()
                                    }) {
                                        return;
                                    }
                                    this.split_bounds.insert(bounds_id.clone(), bounds);
                                })
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    );
                // As in the web client, groups meet at a 1 px line; its wider
                // resize handle is laid over both neighbors after them, so it
                // stays on top of their content.
                // A divider being dragged leads the model: its split is laid
                // out from the drag.
                let dragged = self
                    .drag
                    .as_ref()
                    .filter(|drag| drag.node == split_key && drag.pending.len() == sizes.len())
                    .map(|drag| &drag.pending);
                let shown_sizes = dragged.unwrap_or(sizes);
                let ratios: Vec<f32> = (0..children.len())
                    .map(|index| {
                        shown_sizes
                            .get(index)
                            .copied()
                            .filter(|n| n.is_finite() && *n > 0.)
                            .unwrap_or(1.) as f32
                    })
                    .collect();
                let total = ratios.iter().sum::<f32>().max(f32::EPSILON);
                let mut before = 0f32;
                let mut handles = Vec::new();
                for (index, child) in children.iter().enumerate() {
                    let ratio = ratios[index];
                    split = split.child(
                        div()
                            .flex_basis(px(0.))
                            // Shares of less than 1 in all, as those beside a
                            // group put aside, would leave room empty.
                            .flex_grow(ratio / total * 100.)
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .child(self.render_node(child, surface, projection, window, cx)),
                    );
                    before += ratio;
                    if index + 1 < children.len() {
                        // A groove between the groups in a bevel theme.
                        split = split.child(
                            div()
                                .flex_none()
                                .edged_or(
                                    &self.appearance,
                                    Relief::Etched,
                                    if horizontal { Sides::LEFT } else { Sides::TOP },
                                    |line| {
                                        let sized = line
                                            .when(horizontal, |view| view.w(px(1.)).h_full())
                                            .when(!horizontal, |view| view.h(px(1.)).w_full());
                                        if self.appearance.is_translucent() {
                                            sized.bg(self.appearance.surface_bg()).child(
                                                div()
                                                    .size_full()
                                                    .bg(self.appearance.subtle_border_rgba()),
                                            )
                                        } else {
                                            sized.bg(self.appearance.subtle_border_rgba())
                                        }
                                    },
                                )
                                .when(horizontal, |view| view.h_full())
                                .when(!horizontal, |view| view.w_full()),
                        );
                        let node = split_key.clone();
                        let source = self.selected_model().map(SourceWorkspace::source_token);
                        let axis = axis.clone();
                        let sizes = sizes.clone();
                        let offset = (before / total).clamp(0., 1.);
                        let hit = chrome_rems(SPLIT_HANDLE);
                        let half = chrome_rems(-SPLIT_HANDLE / 2.);
                        handles.push(
                            div()
                                .id(SharedString::from(format!("divider-{split_key}-{index}")))
                                .absolute()
                                .occlude()
                                .when(horizontal, |view| {
                                    view.top_0()
                                        .bottom_0()
                                        .left(relative(offset))
                                        .ml(half)
                                        .w(hit)
                                })
                                .when(!horizontal, |view| {
                                    view.left_0()
                                        .right_0()
                                        .top(relative(offset))
                                        .mt(half)
                                        .h(hit)
                                })
                                .when(interactive, |view| {
                                    view.cursor(if horizontal {
                                        CursorStyle::ResizeColumn
                                    } else {
                                        CursorStyle::ResizeRow
                                    })
                                })
                                .when(interactive && surface == Surface::Tiled, |divider| {
                                    divider.on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                            if GlobalState::is_in_deferred_context(cx) {
                                                return;
                                            }
                                            if let Some(source) = source {
                                                this.begin_resize(
                                                    source,
                                                    node.clone(),
                                                    (axis.clone(), index, sizes.clone()),
                                                    event.position,
                                                );
                                            }
                                            cx.stop_propagation();
                                        }),
                                    )
                                }),
                        );
                    }
                }
                split = split.children(handles);
                split.into_any_element()
            }
        }
    }
    /// A button in the header of a floating group, which `owner` shows.
    fn float_button(
        &self,
        (id, label, icon): (String, &'static str, IconName),
        owner: Option<(SourceToken, ScreenKey)>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selector = id.clone();
        let id = SharedString::from(id);
        let weak = cx.entity().downgrade();
        div()
            .id(SharedString::from(format!("{id}-press")))
            .flex_none()
            // The header under it would take the press for a move.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(
                Button::new(id.clone())
                    .debug_selector(move || selector.clone())
                    .focus_ring(focus_visible(cx))
                    .accessibility_label(label)
                    .tooltip(label)
                    .icon(Icon::new(icon))
                    .ghost()
                    .compact()
                    .small()
                    .on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        let _ = weak.update(cx, |this, cx| {
                            let owned = owner
                                .as_ref()
                                .is_some_and(|(source, screen)| this.owns_surface(*source, screen));
                            if owned && this.click_button(&id, event.click_count()) {
                                act(this, window, cx);
                            }
                        });
                    }),
            )
            .into_any_element()
    }

    fn render_float(
        &self,
        entry: &splitty_client_core::workspace::FloatingEntry,
        projection: &ScreenProjection<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(group) = self.render_presented_float(entry, projection, window, cx) {
            return group;
        }
        let Some(viewport) = self.float_viewport else {
            return div().into_any_element();
        };
        let id = entry.id.to_string();
        let projected = self
            .float_gesture
            .as_ref()
            .filter(|gesture| gesture.target.floating_id() == id)
            .map_or_else(
                || floating::project(&entry.bounds, viewport, self.appearance.zoom.window_scale()),
                |gesture| gesture.preview,
            );
        let left = projected.left() - viewport.left();
        let top = projected.top() - viewport.top();
        let header_height = chrome_rems(self.appearance.tab_height);
        let move_id = id.clone();
        let dock_id = id.clone();
        let maximize_id = id.clone();
        let minimize_id = id.clone();
        let resize_id = id.clone();
        let raise_id = id.clone();
        let float_owner = self.selected_model().and_then(|model| {
            Some((
                model.source_token(),
                model.screen_key(model.shown_screen_id()?),
            ))
        });
        let raise_owner = float_owner.clone();
        let move_owner = float_owner.clone();
        let resize_owner = float_owner.clone();
        let can_minimize = self.shown_in_float(&id).is_some_and(|(slot, _)| {
            self.selected_model()
                .is_some_and(|model| model.can_minimize(&slot))
        });
        let mut group = div()
            .id(SharedString::from(format!("float-{id}")))
            .absolute()
            .left(left)
            .top(top)
            .w(projected.size.width)
            .h(projected.size.height)
            .flex()
            .flex_col()
            .overflow_hidden()
            .occlude()
            // The web client's floating group frame.
            .edged(&self.appearance, Relief::Frame)
            .shadow_lg()
            .bg(if self.appearance.is_translucent() {
                self.appearance.overlay_bg()
            } else {
                self.appearance.surface_bg()
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if raise_owner
                        .as_ref()
                        .is_some_and(|(source, screen)| this.owns_surface(*source, screen))
                    {
                        this.raise_float(&raise_id, cx);
                    }
                }),
            )
            .child(
                div()
                    .id(SharedString::from(format!("float-drag-{id}")))
                    .flex_none()
                    .h(header_height)
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .cursor(CursorStyle::OpenHand)
                    .bg(self.appearance.raised_bg())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            if move_owner
                                .as_ref()
                                .is_some_and(|(source, screen)| this.owns_surface(*source, screen))
                            {
                                if this.double_clicks_float(&move_id, event.click_count) {
                                    this.maximize_float(&move_id, window, cx);
                                } else {
                                    this.begin_float_gesture(
                                        &move_id,
                                        FloatGestureKind::Move,
                                        event.position,
                                        cx,
                                    );
                                }
                            }
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child("Floating group"),
                    )
                    .child(self.float_button(
                        (
                            format!("float-dock-{id}"),
                            "Dock this floating group",
                            IconName::PanelsTopLeft,
                        ),
                        float_owner.clone(),
                        move |this, _, cx| this.dock_float(&dock_id, cx),
                        cx,
                    ))
                    .children(can_minimize.then(|| {
                        self.float_button(
                            (
                                format!("float-minimize-{id}"),
                                "Minimize this floating group",
                                IconName::Minus,
                            ),
                            float_owner.clone(),
                            move |this, window, cx| this.minimize_float(&minimize_id, window, cx),
                            cx,
                        )
                    }))
                    .child(self.float_button(
                        (
                            format!("float-maximize-{id}"),
                            "Maximize this floating group (or double-click its header)",
                            IconName::Maximize,
                        ),
                        float_owner.clone(),
                        move |this, window, cx| this.maximize_float(&maximize_id, window, cx),
                        cx,
                    )),
            )
            .child(div().flex_1().min_h_0().min_w_0().child(self.render_node(
                &entry.root,
                Surface::Floating,
                projection,
                window,
                cx,
            )));
        group = group.child(
            div()
                .id(SharedString::from(format!("float-resize-{id}")))
                .absolute()
                .right_0()
                .bottom_0()
                .w(chrome_rems(18.))
                .h(chrome_rems(18.))
                .bg(rgb(self.appearance.accent))
                .cursor(CursorStyle::ResizeUpLeftDownRight)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        if resize_owner
                            .as_ref()
                            .is_some_and(|(source, screen)| this.owns_surface(*source, screen))
                        {
                            this.begin_float_gesture(
                                &resize_id,
                                FloatGestureKind::Resize,
                                event.position,
                                cx,
                            );
                        }
                        cx.stop_propagation();
                    }),
                ),
        );
        group.into_any_element()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(all(test, feature = "ui-test-support"))]
        surface_tests::note_frame();
        // The pointer took over: whatever Tab focused shows no ring any more.
        if !window.last_input_was_keyboard() {
            set_focus_visible(false, cx);
        }
        self.sample_screen_motion(window, cx);
        self.sample_group_motion(window, cx);
        self.expire_screen_drag(cx);
        self.shelf_wanted &= cx.has_active_drag();
        self.watch_agent_starts(window, cx);
        self.settle_web_keyboard(window, cx);
        self.settle_layout(window, cx);
        let mut messages = Vec::new();
        if !self.status.is_empty() {
            messages.push(self.status.clone());
        }
        if let Some(notice) = &self.remote_create_notice {
            messages.push(notice.message().to_owned());
        }
        if self.destination != Destination::Hosts {
            if let Some(notice) = &self.ports.link_notice {
                messages.push(notice.clone());
            }
        }
        if let Some((message, _)) = &self.zoom_feedback {
            messages.push(message.clone());
        }
        if let Some((message, _)) = &self.notice {
            messages.push(message.clone());
        }
        if let Some(error) = &self.appearance_error {
            messages.push(format!("Appearance: {error}"));
        } else if let Some(notice) = &self.appearance.notice {
            messages.push(notice.clone());
        }
        if let Some(error) = &self.profiles_error {
            messages.push(format!("Profiles: {error}"));
        }
        if let Some(error) = &self.notification_settings_error {
            messages.push(format!("Notifications: {error}"));
        }
        messages.extend(self.voice_message());
        messages.extend(self.arrange_hint());
        if self.compact {
            return self.render_compact(messages, window, cx);
        }
        let drawer_fraction = transition(
            "drawer-visibility",
            if self.drawer_visible || self.drawer_overlay_open || self.has_drawer_panel() {
                1.
            } else {
                0.
            },
            drawer_transition(),
            window,
            cx,
        );
        let reserved_width = transition(
            "drawer-reserved-width",
            if self.drawer_visible {
                self.drawer_width as f32
            } else {
                0.
            },
            drawer_transition(),
            window,
            cx,
        );
        let room = i32::from(self.drawer_visible) * self.drawer_width;
        self.drawer_moves = reserved_width != room as f32;
        let template_overlay = self.template_overlay(window, cx);
        let max_panel_width = (f32::from(window.viewport_size().width)
            / self.appearance.zoom.window_scale()
            - self.drawer_width as f32)
            .max(240.);
        let panel_width = 360.0_f32.min(max_panel_width);
        let drawer_panel = if self.destination == Destination::Settings {
            Some(self.settings.clone().into_any_element())
        } else {
            template_overlay
        }
        .map(|panel_content| {
            div()
                .id("drawer-panel")
                .when(cfg!(all(test, feature = "ui-test-support")), |panel| {
                    panel.debug_selector(|| "drawer-panel".into())
                })
                .w(chrome_rems(panel_width))
                .h_full()
                .min_h_0()
                .flex_none()
                .overflow_hidden()
                .bg(self.appearance.raised_bg())
                .edged_subtle(&self.appearance, Relief::Etched, Sides::RIGHT)
                .occlude()
                .on_scroll(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                .child(panel_content)
                .into_any_element()
        });
        let covered_left =
            if self.appearance.is_translucent() && (drawer_fraction > 0. || reserved_width > 0.) {
                drawer_fraction * self.drawer_width as f32
                    + if drawer_panel.is_some() {
                        panel_width
                    } else {
                        0.
                    }
            } else {
                0.
            };
        let hosts_overlay = if self.destination == Destination::Hosts {
            let width = (f32::from(window.viewport_size().width)
                / self.appearance.zoom.window_scale()
                - 32.)
                .clamp(320., 800.);
            let height = (f32::from(window.viewport_size().height)
                / self.appearance.zoom.window_scale()
                - 48.)
                .clamp(260., 580.);
            Some(
                div()
                    .id("hosts-overlay")
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(cx.theme().overlay)
                    .occlude()
                    .on_scroll(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                    .on_click(cx.listener(|this, _, window, cx| this.show_screens(window, cx)))
                    .child(
                        div()
                            .id("hosts-browser")
                            .w(chrome_rems(width))
                            .h(chrome_rems(height))
                            .rounded(chrome_rems(self.appearance.radius))
                            .overflow_hidden()
                            .edged_or(&self.appearance, Relief::Frame, Sides::ALL, |browser| {
                                browser.border_1().border_color(cx.theme().border)
                            })
                            .bg(cx.theme().popover)
                            .occlude()
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(self.render_hosts(window, cx))
                            .focus_trap("hosts-browser-trap", &self.host_browser_focus),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };
        let translucent_panes = self.appearance.is_translucent()
            && self.selected_model().is_some_and(|model| {
                let pending_template =
                    !self.is_remote_selected() && model.pending_template().is_some();
                !pending_template
                    && !model.screens().is_empty()
                    && model
                        .snapshot()
                        .is_some_and(|screen| !screen.panes.is_empty())
            });
        let view = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .when(!translucent_panes, |view| {
                view.bg(self.appearance.surface_bg())
            })
            .track_focus(&self.focus)
            .when(self.drawer_overlay_open, |view| {
                view.key_context(crate::web_view::DISMISSIBLE)
            })
            .on_drag_move(cx.listener(Self::drag_hover))
            .on_drag_move(cx.listener(Self::group_drag_hover))
            .text_color(rgb(self.appearance.text))
            .font(font(self.appearance.font_family.clone()))
            .text_size(chrome_rems(self.appearance.font_size))
            .capture_key_down(cx.listener(Self::key))
            .capture_key_up(cx.listener(Self::voice_key_up))
            .on_modifiers_changed(cx.listener(Self::voice_modifiers))
            .capture_any_mouse_down(cx.listener(Self::preserve_screen_motion_focus))
            // The user's own interaction, for the servers' PTY size policy
            // and for documents that arrive.
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, _| {
                this.user_acted();
                this.user_writes(event);
            }))
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, _| {
                this.user_acted();
                this.forget_click(event);
            }))
            .id("workspace-root")
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(|this, hovered: &bool, _, _| {
                if !hovered {
                    this.drawer_edge_last = None;
                    this.drawer_edge_task = None;
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.drawer_edge_hover(event, window, cx);
                if this.drag.is_some() && event.dragging() {
                    this.drag_resize(event.position, false, cx);
                }
                if this.scratchpads.resize.is_some() && event.dragging() {
                    this.drag_scratchpad_resize(event.position, cx);
                }
            }))
            .on_mouse_exit(cx.listener(|this, _: &MouseExitEvent, _, _| {
                this.drawer_edge_last = None;
                this.drawer_edge_task = None;
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    this.end_resize(event.position, cx);
                    this.scratchpads.resize = None;
                    if this.drop_target.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    this.end_resize(event.position, cx);
                    this.scratchpads.resize = None;
                    if this.drop_target.take().is_some() {
                        cx.notify();
                    }
                }),
            );
        let mut content = div().flex().flex_1().min_h_0().min_w_0();
        let mut main_content = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .ml(chrome_rems(reserved_width));
        if let Some(model) = self.selected_model() {
            if let Some(preview) = self
                .selected_model()
                .filter(|_| !self.is_remote_selected())
                .and_then(SourceWorkspace::pending_template)
            {
                main_content = main_content.child(self.render_template_preview(preview, cx));
            } else if model.screens().is_empty() {
                main_content = main_content.child(self.render_no_screens_page(cx));
            } else if let Some(screen) = model.snapshot() {
                if screen.panes.is_empty() {
                    // Reached only with a service that keeps a Screen without
                    // panes; the same action as the new-tab shortcut.
                    main_content = main_content.child(self.render_empty_page(
                        empty_page::EmptyPage {
                            id: "empty-screen-page",
                            icon: IconName::Terminal,
                            title: "No terminals in this Screen",
                            detail: "Start a terminal to use this Screen again.",
                            action_id: "new-terminal-empty",
                            action: "New Terminal",
                            shortcut: KeyCommand::NewTab,
                            disabled: false,
                        },
                        cx,
                        |this, _, cx| {
                            if this.selected_model().is_some_and(|model| {
                                model
                                    .snapshot()
                                    .is_some_and(|screen| screen.panes.is_empty())
                            }) {
                                this.tab(cx);
                            }
                        },
                    ));
                } else {
                    let entity = cx.entity();
                    let weak_move = entity.downgrade();
                    let weak_up = entity.downgrade();
                    let weak_down = entity.downgrade();
                    let mut viewport = div()
                        .id("workspace-viewport")
                        .when(cfg!(all(test, feature = "ui-test-support")), |viewport| {
                            viewport.debug_selector(|| "workspace-viewport".into())
                        })
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            canvas(
                                move |bounds, _, cx| {
                                    entity.update(cx, |this, cx| {
                                        if this.float_viewport != Some(bounds) {
                                            this.float_viewport = Some(bounds);
                                            if this.float_gesture.take().is_some() {
                                                cx.notify();
                                            }
                                            cx.notify();
                                        }
                                    })
                                },
                                move |_, (), window, _| {
                                    let weak = weak_down.clone();
                                    window.on_mouse_event(
                                        move |event: &MouseDownEvent, phase, _, cx| {
                                            if phase == DispatchPhase::Capture {
                                                let _ = weak.update(cx, |this, cx| {
                                                    if let Some(id) = this.float_at(event.position)
                                                    {
                                                        this.raise_float(&id, cx);
                                                    }
                                                });
                                            }
                                        },
                                    );
                                    let weak = weak_move.clone();
                                    window.on_mouse_event(
                                        move |event: &MouseMoveEvent, phase, _, cx| {
                                            if phase == DispatchPhase::Capture {
                                                let active = weak
                                                    .update(cx, |this, cx| {
                                                        let active = this.float_gesture.is_some();
                                                        this.move_float_gesture(event.position, cx);
                                                        active
                                                    })
                                                    .unwrap_or(false);
                                                if active {
                                                    cx.stop_propagation();
                                                }
                                            }
                                        },
                                    );
                                    let weak = weak_up.clone();
                                    window.on_mouse_event(
                                        move |event: &MouseUpEvent, phase, _, cx| {
                                            if phase == DispatchPhase::Capture
                                                && event.button == MouseButton::Left
                                            {
                                                let active = weak
                                                    .update(cx, |this, cx| {
                                                        let active = this.float_gesture.is_some();
                                                        this.finish_float_gesture(
                                                            event.position,
                                                            cx,
                                                        );
                                                        active
                                                    })
                                                    .unwrap_or(false);
                                                if active {
                                                    cx.stop_propagation();
                                                }
                                            }
                                        },
                                    );
                                },
                            )
                            .absolute()
                            .size_full(),
                        );
                    let root = model.presentation_root().unwrap_or(&screen.root);
                    let root_surface = if model.maximized_slot_id().is_some()
                        && slot_by_id(&screen.root, model.maximized_slot_id().unwrap_or_default())
                            .is_none()
                    {
                        Surface::Floating
                    } else {
                        Surface::Tiled
                    };
                    let projection = ScreenProjection::Interactive(model);
                    viewport = viewport.child(self.render_node(
                        root,
                        root_surface,
                        &projection,
                        window,
                        cx,
                    ));
                    let mut floats: Vec<_> = model.presented_floats().iter().collect();
                    if let Some(order) = model
                        .shown_screen_id()
                        .and_then(|screen| self.float_order.get(&model.screen_key(screen)))
                    {
                        floats.sort_by_key(|entry| {
                            order
                                .iter()
                                .position(|id| id == entry.id.as_str())
                                .unwrap_or(usize::MAX)
                        });
                    }
                    for entry in floats {
                        viewport =
                            viewport.child(self.render_float(entry, &projection, window, cx));
                    }
                    if let Some(highlight) = self.render_drop_highlight(window, cx) {
                        viewport = viewport.child(highlight);
                    }
                    let entity = cx.entity();
                    let mut layers = div()
                        .id("screen-viewport")
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            canvas(
                                move |bounds, _, cx| {
                                    entity.update(cx, |this, cx| {
                                        if this.screen_viewport != Some(bounds) {
                                            this.screen_viewport = Some(bounds);
                                            cx.notify();
                                        }
                                    });
                                },
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        );
                    if let Some(outgoing) = self.render_outgoing_screen(window, cx) {
                        layers = layers.child(outgoing);
                    }
                    main_content = main_content.child(
                        layers.child(
                            viewport
                                .absolute()
                                .left_0()
                                .top(self.screen_offset())
                                .w_full()
                                .h_full(),
                        ),
                    );
                    main_content = main_content
                        .children(self.render_shelf(cx))
                        .children(self.render_group_motion());
                }
            } else {
                let waits = !self.waits_for_nothing();
                let wait = waits.then(|| working::Wait("Loading the Screen…".into()));
                main_content = main_content.child(div().relative().flex_1().children(wait));
            }
        } else if self.model.as_ref().is_some_and(|window| {
            window.opened().is_empty() && window.local_source().catalog_initialized()
        }) {
            main_content = main_content.child(self.render_no_screens_page(cx));
        } else {
            main_content = main_content.child(self.render_startup_page(cx));
        }
        content = content.child(main_content.children(self.render_host_sign(cx)));
        let clip_covered = self.appearance.is_translucent() && covered_left > reserved_width;
        let content_el: AnyElement = if clip_covered {
            ClipLeft::new(chrome_rems(covered_left), content).into_any_element()
        } else {
            content.into_any_element()
        };
        let notices = self.backend_notices(reserved_width, window, cx).map(|row| {
            if clip_covered {
                ClipLeft::new(chrome_rems(covered_left), row).into_any_element()
            } else {
                row
            }
        });
        view.child(content_el)
            .children(notices)
            .when(!messages.is_empty(), |view| {
                let status_bar = div()
                    .id("workspace-status")
                    .when(cfg!(all(test, feature = "ui-test-support")), |status| {
                        status.debug_selector(|| "workspace-status".into())
                    })
                    .px_3()
                    .py_1()
                    .ml(chrome_rems(reserved_width))
                    .when(translucent_panes, |bar| bar.bg(self.appearance.raised_bg()))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .text_size(chrome_rems((self.appearance.font_size - 2.).max(11.)))
                    .text_color(rgb(self.appearance.secondary))
                    .children(messages.into_iter().map(|message| {
                        div()
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(message)
                    }));
                if clip_covered {
                    view.child(ClipLeft::new(chrome_rems(covered_left), status_bar))
                } else {
                    view.child(status_bar)
                }
            })
            .when(drawer_fraction > 0. || reserved_width > 0., |view| {
                let owner = self.lifecycle_token();
                let has_panel = self.has_drawer_panel();
                let shade =
                    (drawer_fraction * (1. - reserved_width / self.drawer_width as f32) * 68.)
                        .round()
                        .clamp(0., 68.) as u32;
                view.when(shade > 0 || has_panel, |view| {
                    view.child(
                        div()
                            .id("drawer-backdrop")
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right_0()
                            .left(if self.appearance.is_translucent() {
                                chrome_rems(covered_left)
                            } else {
                                chrome_rems(0.)
                            })
                            .bg(rgba((self.appearance.overlay << 8) | shade))
                            .occlude()
                            .on_scroll(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.lifecycle_token() == owner
                                    && !GlobalState::is_in_deferred_context(cx)
                                {
                                    this.close_drawer_panel(window, cx);
                                    this.close_drawer_overlay(cx);
                                }
                            })),
                    )
                })
                .child(
                    div()
                        .id("drawer-container")
                        .absolute()
                        .top_0()
                        .left(chrome_rems(
                            (drawer_fraction - 1.) * self.drawer_width as f32,
                        ))
                        .h_full()
                        .flex()
                        .flex_row()
                        .occlude()
                        .child(
                            div()
                                .id("drawer-slide")
                                .when(cfg!(all(test, feature = "ui-test-support")), |drawer| {
                                    drawer.debug_selector(|| "drawer-slide".into())
                                })
                                .h_full()
                                .flex_none()
                                .child(self.render_drawer(window, cx)),
                        )
                        .when_some(drawer_panel, |view, panel| view.child(panel)),
                )
            })
            .children(hosts_overlay)
            .children(self.render_viewer_picture(window, cx))
            .children(self.render_terminal_menu(window, cx))
            .children(self.render_file_notices(cx))
            .children(self.render_tab_context_menu(window, cx))
            .children(self.render_drawer_popover(window, cx))
            .children(self.render_palette(cx))
            .children(self.render_voice(window, cx))
            .children(self.render_screenshot(cx))
            .into_any_element()
    }
}
fn first_selected_slot(model: &SourceWorkspace, node: &LayoutNode) -> Option<(String, String)> {
    match node {
        LayoutNode::Slot { id, .. } => {
            Some((id.to_string(), model.selected_pane(node)?.to_owned()))
        }
        LayoutNode::Split { children, .. } => children
            .iter()
            .find_map(|child| first_selected_slot(model, child)),
    }
}
fn presented_slot_by_id<'a>(model: &'a SourceWorkspace, id: &str) -> Option<&'a LayoutNode> {
    presented_slot_in(model.presentation_root(), model.presented_floats(), id)
}
fn presented_slot_in<'a>(
    root: Option<&'a LayoutNode>,
    floats: &'a [splitty_client_core::workspace::FloatingEntry],
    id: &str,
) -> Option<&'a LayoutNode> {
    root.and_then(|root| slot_by_id(root, id))
        .or_else(|| floats.iter().find_map(|entry| slot_by_id(&entry.root, id)))
}
fn visible_slots(
    model: &ScreenModel,
    screen: &ScreenKey,
    node: &LayoutNode,
    bounds: &HashMap<LayoutKey, Bounds<Pixels>>,
    out: &mut Vec<VisibleSlot>,
) {
    match node {
        LayoutNode::Slot { id, .. } => {
            if let (Some(pane), Some(bounds)) = (
                model.selected_pane(node),
                bounds.get(&screen.layout_key(id.as_str())).copied(),
            ) {
                out.push(VisibleSlot {
                    id: id.to_string(),
                    pane: pane.to_owned(),
                    bounds,
                });
            }
        }
        LayoutNode::Split { children, .. } => {
            for child in children {
                visible_slots(model, screen, child, bounds, out);
            }
        }
    }
}
fn prune_layout_bounds<'a>(
    screen: &ScreenKey,
    roots: impl IntoIterator<Item = &'a LayoutNode>,
    split_bounds: &mut HashMap<LayoutKey, Bounds<Pixels>>,
    slot_bounds: &mut HashMap<LayoutKey, Bounds<Pixels>>,
) -> HashSet<LayoutKey> {
    fn collect<'a>(
        node: &'a LayoutNode,
        splits: &mut HashSet<&'a str>,
        slots: &mut HashSet<&'a str>,
    ) {
        match node {
            LayoutNode::Slot { id, .. } => {
                slots.insert(id.as_str());
            }
            LayoutNode::Split { id, children, .. } => {
                splits.insert(id.as_str());
                for child in children {
                    collect(child, splits, slots);
                }
            }
        }
    }
    let mut splits = HashSet::new();
    let mut slots = HashSet::new();
    for root in roots {
        collect(root, &mut splits, &mut slots);
    }
    split_bounds.retain(|id, _| id.screen() == screen && splits.contains(id.node_id()));
    slot_bounds.retain(|id, _| id.screen() == screen && slots.contains(id.node_id()));
    slots
        .into_iter()
        .map(|slot| screen.layout_key(slot))
        .collect()
}
fn reveal_changed_tabs(
    previous: Option<&SourceWorkspace>,
    current: &SourceWorkspace,
    handles: &HashMap<LayoutKey, TabScroll>,
) {
    fn visit(
        node: &LayoutNode,
        previous: Option<&SourceWorkspace>,
        current: &SourceWorkspace,
        screen: &ScreenKey,
        handles: &HashMap<LayoutKey, TabScroll>,
    ) {
        match node {
            LayoutNode::Slot { id, pane_ids, .. } => {
                let old_slot = previous.and_then(|model| presented_slot_by_id(model, id.as_str()));
                let changed = match old_slot {
                    Some(
                        old_slot @ LayoutNode::Slot {
                            pane_ids: old_ids, ..
                        },
                    ) => {
                        old_ids != pane_ids
                            || previous.and_then(|model| model.selected_pane(old_slot))
                                != current.selected_pane(node)
                    }
                    _ => true,
                };
                // A document that has just come to wait shows its mark.
                let news = pane_ids.iter().rposition(|pane| {
                    let waits = |model: &SourceWorkspace| model.document_waits(pane.as_str());
                    waits(current) && !previous.is_some_and(waits)
                });
                let index = news.or_else(|| {
                    let selected = current.selected_pane(node).filter(|_| changed)?;
                    pane_ids.iter().position(|pane| pane.as_str() == selected)
                });
                if let Some(index) = index {
                    if let Some(handle) = handles.get(&screen.layout_key(id.as_str())) {
                        handle.handle.scroll_to_item(index);
                    }
                }
            }
            LayoutNode::Split { children, .. } => {
                for child in children {
                    visit(child, previous, current, screen, handles);
                }
            }
        }
    }
    let Some(screen_id) = current.shown_screen_id() else {
        return;
    };
    let screen = current.screen_key(screen_id);
    let previous = previous.filter(|previous| {
        previous.source_id() == current.source_id() && previous.shown_screen_id() == Some(screen_id)
    });
    if let Some(root) = current.presentation_root() {
        visit(root, previous, current, &screen, handles);
    }
    for entry in current.presented_floats() {
        visit(&entry.root, previous, current, &screen, handles);
    }
}
/// What became of a managed job whose pane has no terminal to show, as the
/// web client words it: the state and, if the service gave one, its reason.
fn job_outcome(screen: &splitty_client_core::workspace::ScreenState, pane: &str) -> Option<String> {
    let job = screen
        .panes
        .values()
        .find(|entry| entry.id.as_str() == pane)?;
    let job = screen.jobs.get(job.job_id.as_ref()?)?;
    let state = match job.state {
        splitty_client_core::workspace::JobState::Starting => "Job starting…",
        splitty_client_core::workspace::JobState::Running => "Job running",
        splitty_client_core::workspace::JobState::Stopping => "Job stopping…",
        splitty_client_core::workspace::JobState::Exited => "Job exited",
        splitty_client_core::workspace::JobState::Failed => "Job failed",
        splitty_client_core::workspace::JobState::Interrupted => "Job interrupted",
    };
    Some(match &job.error {
        Some(error) => format!("{state}: {}", error.chars().take(2000).collect::<String>()),
        None => state.to_owned(),
    })
}
/// The sizes after divider `index` has moved by `share` of the split's length.
fn resized_pair(sizes: &[f64], index: usize, share: f64) -> Option<Vec<f64>> {
    if index + 1 >= sizes.len()
        || !share.is_finite()
        || sizes.iter().any(|n| !n.is_finite() || *n <= 0.)
    {
        return None;
    }
    // Beside a group put aside, the sizes in sight are not the whole.
    let length: f64 = sizes.iter().sum();
    let total = sizes[index] + sizes[index + 1];
    let minimum = (total * 0.1).min(0.05 * length);
    let left = (sizes[index] + share * length).clamp(minimum, total - minimum);
    let mut next = sizes.to_vec();
    next[index] = left;
    next[index + 1] = total - left;
    Some(next)
}
#[cfg(test)]
mod tests {
    use super::{
        admit_close, dispatch_owned_update, nearest_slot, prune_layout_bounds, refresh_resize_drag,
        resized_pair, tab_header_pixels, visible_slots, Command, Direction, PendingClose,
        ResizeDrag, Update, VisibleSlot, WorkerCommand,
    };
    use gpui_kit::{point, px, size, Bounds, Pixels};
    #[cfg(not(target_os = "windows"))]
    use splitty_client_core::EmbeddedService;
    use splitty_client_core::{
        workspace::{ClosePlan, CloseTarget, LayoutNode, ScreenModel, SourceWorkspace},
        ScreenIds,
    };
    use std::{
        cell::Cell,
        collections::{HashMap, VecDeque},
        time::{Duration, Instant},
    };

    #[test]
    fn scaled_tab_header_and_insertion_marker_match_visible_geometry() {
        assert_eq!(tab_header_pixels(28., 0.5), px(14.));
        assert_eq!(tab_header_pixels(32., 1.25), px(40.));
        assert_eq!(tab_header_pixels(32., 3.), px(96.));
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(540.), px(97.)));
        let tab = |index| {
            Some(Bounds::new(
                point(px(index as f32 * 180.), px(0.)),
                size(px(180.), px(97.)),
            ))
        };
        // The mark is the pointer's half of the tab and as high as the
        // scaled tab bar.
        assert_eq!(
            super::tab_drop(viewport, point(px(530.), px(48.)), 3, px(0.), tab),
            Some((
                3,
                Bounds::new(point(px(450.), px(0.)), size(px(90.), px(97.)))
            ))
        );
        let slot = Bounds::new(point(px(0.), px(0.)), size(px(540.), px(400.)));
        assert_eq!(
            super::body_drop_zone(slot, tab_header_pixels(32., 3.), point(px(200.), px(95.))),
            None
        );
        assert!(
            super::body_drop_zone(slot, tab_header_pixels(32., 3.), point(px(200.), px(150.)))
                .is_some()
        );
    }

    #[test]
    fn only_matching_submitted_window_close_can_approve_exit() {
        let connection = "00000000-0000-4000-8000-000000000001".parse().unwrap();
        let model = SourceWorkspace::new(connection);
        let plan = model.assess_close(9, CloseTarget::Window).unwrap();
        let pending = PendingClose {
            plan: plan.clone(),
            prompting: false,
            queued: VecDeque::new(),
            confirmed: false,
        };
        let approval = |request_id, source| Update::WindowCloseApproved { request_id, source };
        let foreign = SourceWorkspace::new("00000000-0000-4000-8000-000000000002".parse().unwrap());
        assert!(pending.matches_response(9, Some(model.source_token()), Some(&model)));
        assert!(!pending.matches_response(9, Some(foreign.source_token()), Some(&model)));
        assert!(
            pending.matches_window_approval(&approval(9, Some(model.source_token())), Some(&model))
        );
        assert!(!pending
            .matches_window_approval(&approval(8, Some(model.source_token())), Some(&model)));
        assert!(!pending
            .matches_window_approval(&approval(9, Some(foreign.source_token())), Some(&model)));
        assert!(!pending
            .matches_window_approval(&approval(9, Some(model.source_token())), Some(&foreign)));
        assert!(!PendingClose {
            plan,
            prompting: true,
            queued: VecDeque::new(),
            confirmed: false,
        }
        .matches_window_approval(&approval(9, Some(model.source_token())), Some(&model)));
        let pane = PendingClose {
            plan: ClosePlan::startup_window(9),
            prompting: false,
            queued: VecDeque::new(),
            confirmed: false,
        };
        assert!(pane.matches_window_approval(&approval(9, None), None));
        assert!(
            !pane.matches_window_approval(&approval(9, Some(model.source_token())), Some(&model))
        );
    }

    #[test]
    fn stale_output_and_attach_callbacks_never_enter_the_view_consumer() {
        let old_connection = uuid::Uuid::new_v4();
        let new_connection = uuid::Uuid::new_v4();
        let old = SourceWorkspace::new(old_connection);
        let mut current = SourceWorkspace::new(new_connection);
        let old_source = old.source_token();
        let current_source = current.source_token();
        let delivered = Cell::new(0);
        let consume = |model: &SourceWorkspace| {
            // Identical raw IDs are deliberate; only source ownership may admit them.
            assert_eq!(model.pane_key("pane").pane_id(), "pane");
            delivered.set(delivered.get() + 1);
        };
        assert!(
            dispatch_owned_update(Some(&current), old_source, Some(old_connection), consume)
                .is_none()
        );
        assert!(dispatch_owned_update(Some(&current), old_source, None, consume).is_none());
        assert_eq!(
            delivered.get(),
            0,
            "neither stale output nor Attached reached its consumer"
        );
        assert!(dispatch_owned_update(
            Some(&current),
            current_source,
            Some(old_connection),
            consume
        )
        .is_none());
        assert_eq!(
            delivered.get(),
            0,
            "underlying Event connection also gates output access"
        );
        assert!(dispatch_owned_update(
            Some(&current),
            current_source,
            Some(new_connection),
            consume
        )
        .is_some());
        assert!(dispatch_owned_update(Some(&current), current_source, None, consume).is_some());
        assert_eq!(
            delivered.get(),
            2,
            "current output and Attached reach the same consumer seam"
        );
        current.reset_connection(uuid::Uuid::new_v4());
        assert_eq!(current.source_id(), current_source.source_id());
        assert!(dispatch_owned_update(Some(&current), current_source, None, consume).is_none());
        assert!(dispatch_owned_update(
            Some(&current),
            current_source,
            Some(new_connection),
            consume
        )
        .is_none());
        assert_eq!(
            delivered.get(),
            2,
            "same-source connection replacement revokes old callbacks"
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn divider_drag_keeps_its_origin_while_split_structure_survives() {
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
        let ids = model.create_screen(&client, "Drag").unwrap();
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
        assert_eq!(model.shown_screen_id(), Some(ids.screen_id.as_str()));
        let snapshot = |revision, right: &str, sizes: [f64; 2]| {
            serde_json::json!({
                "type":"mux.screen_snapshot",
                "screen":{"id":ids.screen_id,"revision":revision,
                    "root":{"type":"split","id":"root","axis":"horizontal","sizes":sizes,
                        "children":[{"type":"slot","id":"left","paneIds":[ids.pane_id]},
                            {"type":"slot","id":right,"paneIds":[]}]},
                    "panes":{ids.pane_id.clone():{"id":ids.pane_id}},"sessions":{}}
            })
        };
        model
            .apply_snapshot(connection, &snapshot(1, "right", [0.5, 0.5]))
            .unwrap();
        let source = model.source_token();
        let mut drag = ResizeDrag {
            node: model.screen_key(&ids.screen_id).layout_key("root"),
            source,
            axis: super::Axis::Horizontal,
            index: 0,
            start: point(px(10.), px(10.)),
            bounds: rectangle(0., 0., 200., 100.),
            children: vec!["left".into(), "right".into()],
            sizes: vec![0.5, 0.5],
            pending: vec![0.6, 0.4],
            last_sent: Instant::now() - Duration::from_millis(40),
            released: false,
        };
        assert!(refresh_resize_drag(&mut drag, &model));
        model
            .apply_snapshot(connection, &snapshot(2, "right", [0.7, 0.3]))
            .unwrap();
        assert!(refresh_resize_drag(&mut drag, &model));
        assert_eq!(
            (drag.sizes.as_slice(), drag.start),
            ([0.5, 0.5].as_slice(), point(px(10.), px(10.))),
            "a snapshot during the drag moves neither its sizes nor its origin"
        );
        assert!(!refresh_resize_drag(
            &mut drag,
            &SourceWorkspace::new(uuid::Uuid::new_v4())
        ));
        model
            .apply_snapshot(connection, &snapshot(3, "replacement", [0.7, 0.3]))
            .unwrap();
        assert!(
            !refresh_resize_drag(&mut drag, &model),
            "reused split ID with new children cancels the old drag"
        );
        client.finish().await.unwrap();
        service.close().await.unwrap();
    }

    #[test]
    fn cancelled_and_removed_prompt_targets_do_not_submit_close() {
        let startup = PendingClose {
            plan: ClosePlan::startup_window(4),
            prompting: true,
            queued: VecDeque::new(),
            confirmed: false,
        };
        assert!(startup.is_prompt_for(4));
        assert!(
            !startup.is_prompt_for(3),
            "an old prompt cannot act on a new request"
        );
        assert!(startup.resolve_prompt(None, false).unwrap().is_none());
        assert!(startup.resolve_prompt(None, true).unwrap().is_some());
        let connection = "00000000-0000-4000-8000-000000000001".parse().unwrap();
        let model = SourceWorkspace::new(connection);
        assert_eq!(
            startup.resolve_prompt(Some(&model), true).unwrap(),
            Some(ClosePlan::startup_window(4)),
            "an exact confirmed startup plan remains valid after readiness publication"
        );
        let removed = PendingClose {
            plan: model.assess_close(5, CloseTarget::Window).unwrap(),
            prompting: true,
            queued: VecDeque::new(),
            confirmed: false,
        };
        let replacement =
            SourceWorkspace::new("00000000-0000-4000-8000-000000000002".parse().unwrap());
        assert!(removed.resolve_prompt(Some(&replacement), true).is_err());
        assert!(removed
            .resolve_prompt(Some(&replacement), false)
            .unwrap()
            .is_none());
    }

    #[test]
    fn full_close_command_queue_leaves_no_pending_close_and_recovers() {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let sender = crate::workspace::Commands::from(sender);
        sender
            .try_send(WorkerCommand::close(ClosePlan::startup_window(1), false))
            .unwrap();
        let plan = ClosePlan::startup_window(2);
        assert!(admit_close(&sender, plan.clone(), true).is_err());
        assert!(
            matches!(receiver.try_recv(), Ok(command) if matches!(command.kind(), Command::RequestClose { .. }))
        );
        let pending = admit_close(&sender, plan, true).unwrap();
        assert_eq!(pending.plan.request_id, 2);
        assert!(matches!(
            receiver.try_recv(),
            Ok(command) if matches!(command.kind(), Command::RequestClose { .. })
        ));
    }

    fn rectangle(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(width), px(height)),
        }
    }

    #[test]
    fn visible_tab_and_nearest_split_neighbor_follow_screen_geometry() {
        let connection = Default::default();
        let mut model = ScreenModel::new(
            ScreenIds {
                screen_id: "screen".into(),
                pane_id: "a".into(),
            },
            connection,
        );
        let snapshot = serde_json::json!({
            "type":"mux.screen_snapshot",
            "screen":{"id":"screen","revision":1,
                "root":{"type":"split","id":"root","axis":"horizontal","sizes":[0.5,0.5],"children":[
                    {"type":"slot","id":"left","paneIds":["a","b"]},
                    {"type":"split","id":"right","axis":"vertical","sizes":[0.5,0.5],"children":[
                        {"type":"slot","id":"upper","paneIds":["c"]},
                        {"type":"slot","id":"lower","paneIds":["d"]}
                    ]}
                ]},
                "panes":{"a":{"id":"a"},"b":{"id":"b"},"c":{"id":"c"},"d":{"id":"d"}},
                "sessions":{}}
        });
        model
            .apply_snapshot(connection, &snapshot)
            .expect("snapshot");
        let screen_key = SourceWorkspace::new(connection).screen_key("screen");
        assert!(model.select_tab("b"));
        let bounds = HashMap::from([
            (screen_key.layout_key("left"), rectangle(0., 0., 100., 200.)),
            (
                screen_key.layout_key("upper"),
                rectangle(100., 0., 100., 100.),
            ),
            (
                screen_key.layout_key("lower"),
                rectangle(100., 100., 100., 100.),
            ),
            (
                screen_key.layout_key("stale"),
                rectangle(200., 0., 100., 100.),
            ),
        ]);
        let mut slots = Vec::new();
        visible_slots(
            &model,
            &screen_key,
            &model.snapshot().unwrap().root,
            &bounds,
            &mut slots,
        );
        assert_eq!(slots.len(), 3, "stale slot bounds are excluded");
        assert_eq!(slots[0].pane, "b", "window-local selected tab is visible");
        assert_eq!(
            nearest_slot(&slots, "left", Direction::Right).map(|slot| slot.pane.as_str()),
            Some("c"),
            "equal distance chooses canonical tree order"
        );
        assert_eq!(
            nearest_slot(&slots, "upper", Direction::Down).map(|slot| slot.pane.as_str()),
            Some("d")
        );
        assert!(nearest_slot(&slots, "left", Direction::Left).is_none());
        assert!(nearest_slot(&slots, "stale", Direction::Right).is_none());
        let mut missing = bounds;
        missing.remove(&screen_key.layout_key("left"));
        let mut slots = Vec::new();
        visible_slots(
            &model,
            &screen_key,
            &model.snapshot().unwrap().root,
            &missing,
            &mut slots,
        );
        assert!(nearest_slot(&slots, "left", Direction::Right).is_none());
    }

    #[test]
    fn nearest_slot_rejects_diagonal_outside_cone() {
        let slots = [
            VisibleSlot {
                id: "current".into(),
                pane: "a".into(),
                bounds: rectangle(0., 0., 100., 100.),
            },
            VisibleSlot {
                id: "diagonal".into(),
                pane: "b".into(),
                bounds: rectangle(100., 300., 100., 100.),
            },
        ];
        assert!(nearest_slot(&slots, "current", Direction::Right).is_none());
    }

    #[test]
    fn authoritative_layout_releases_closed_slot_and_replaced_split_bounds() {
        let root: LayoutNode = serde_json::from_value(serde_json::json!({
            "type":"split","id":"current-split","axis":"horizontal","sizes":[0.5,0.5],
            "children":[
                {"type":"slot","id":"left","paneIds":["a"]},
                {"type":"slot","id":"right","paneIds":["b"]}
            ]
        }))
        .expect("valid authoritative layout");
        let screen = SourceWorkspace::new(uuid::Uuid::new_v4()).screen_key("screen");
        let mut splits = HashMap::from([
            (
                screen.layout_key("old-split"),
                rectangle(0., 0., 100., 100.),
            ),
            (
                screen.layout_key("current-split"),
                rectangle(0., 0., 200., 100.),
            ),
        ]);
        let mut slots = HashMap::from([
            (
                screen.layout_key("closed-slot"),
                rectangle(0., 0., 100., 100.),
            ),
            (screen.layout_key("left"), rectangle(0., 0., 100., 100.)),
            (screen.layout_key("right"), rectangle(100., 0., 100., 100.)),
        ]);
        prune_layout_bounds(&screen, std::iter::once(&root), &mut splits, &mut slots);
        assert_eq!(
            splits.keys().map(|key| key.node_id()).collect::<Vec<_>>(),
            ["current-split"]
        );
        assert_eq!(slots.len(), 2);
        assert!(
            slots.contains_key(&screen.layout_key("left"))
                && slots.contains_key(&screen.layout_key("right"))
        );
        assert!(!slots.contains_key(&screen.layout_key("closed-slot")));
    }

    #[test]
    fn layout_edges_react_within_their_activation_and_mark_a_band() {
        use gpui_kit::{point, px, size, Bounds};
        use splitty_client_core::workspace::MovePlacement::*;
        let viewport = Bounds::new(point(px(200.), px(40.)), size(px(900.), px(600.)));
        for (x, y, expected) in [
            (550., 635., Some(Below)),
            (205., 300., Some(Left)),
            (1095., 300., Some(Right)),
            (550., 45., Some(Above)),
            (550., 300., None),
            (550., 625., None),
            (100., 300., None),
        ] {
            assert_eq!(
                super::layout_edge_zone(viewport, point(px(x), px(y)), px(10.)),
                expected
            );
        }
        assert_eq!(
            super::layout_edge_marker(viewport.size, Below, px(20.)),
            Bounds::new(point(px(0.), px(580.)), size(px(900.), px(20.)))
        );
        assert_eq!(
            super::layout_edge_marker(viewport.size, Right, px(20.)),
            Bounds::new(point(px(880.), px(0.)), size(px(20.), px(600.)))
        );
    }

    #[test]
    fn drop_zones_are_bounded_and_cover_center_and_four_edges() {
        use gpui_kit::{point, px, size, Bounds};
        use splitty_client_core::workspace::MovePlacement::*;
        let bounds = Bounds {
            origin: point(px(10.), px(20.)),
            size: size(px(100.), px(200.)),
        };
        for (x, y, expected) in [
            (60., 120., Tab),
            (12., 120., Left),
            (108., 120., Right),
            (60., 22., Above),
            (60., 218., Below),
            (11., 21., Above),
        ] {
            assert_eq!(
                super::drop_zone(bounds, point(px(x), px(y))),
                Some(expected)
            );
        }
        assert_eq!(super::drop_zone(bounds, point(px(0.), px(120.))), None);
        assert_eq!(
            super::drop_zone(Bounds::default(), point(px(0.), px(0.))),
            None
        );
        let right = super::drop_highlight(bounds, Right);
        assert_eq!(right.origin.x, px(50.));
        assert_eq!(right.size.width, px(50.));
    }

    #[test]
    fn tab_header_insertion_clips_to_viewport_and_body_remains_a_distinct_target() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(180.), px(32.)));
        let tab = |index| {
            Some(Bounds::new(
                point(px(index as f32 * 60.), px(0.)),
                size(px(60.), px(32.)),
            ))
        };
        // A narrow tab is marked on the pointer's half like a wide one, and
        // the right half inserts after the tab; the
        // point beyond the last tab is the bar's empty space, not a tab.
        for (x, expected_index, expected_left) in
            [(10., 0, 0.), (40., 1, 30.), (90., 2, 90.), (170., 3, 150.)]
        {
            assert_eq!(
                super::tab_drop(viewport, point(px(x), px(16.)), 3, px(0.), tab),
                Some((
                    expected_index,
                    Bounds::new(point(px(expected_left), px(0.)), size(px(30.), px(32.)))
                )),
            );
        }
        assert_eq!(
            super::tab_drop(viewport, point(px(190.), px(16.)), 3, px(0.), tab),
            None
        );
        // A scrolled strip clips the marked half to its visible part.
        let clipped = Bounds::new(point(px(100.), px(0.)), size(px(120.), px(32.)));
        let shifted = |index| {
            Some(Bounds::new(
                point(px(80. + index as f32 * 60.), px(0.)),
                size(px(60.), px(32.)),
            ))
        };
        assert_eq!(
            super::tab_drop(clipped, point(px(105.), px(16.)), 3, px(-20.), shifted),
            Some((
                1,
                Bounds::new(point(px(100.), px(0.)), size(px(20.), px(32.)))
            )),
        );
        assert_eq!(
            super::tab_drop(clipped, point(px(99.), px(16.)), 3, px(-20.), shifted),
            None
        );
        // The marked half decides the place: the insertion index names the
        // tab the dropped one lands before, never the dragged tab itself.
        let panes = ["a", "b", "c"];
        assert_eq!(super::tab_drop_before(&panes, 1, "a"), Some("b"));
        assert_eq!(super::tab_drop_before(&panes, 2, "a"), Some("c"));
        assert_eq!(super::tab_drop_before(&panes, 3, "a"), None);
        assert_eq!(super::tab_drop_before(&panes, 0, "a"), Some("b"));
        assert_eq!(super::tab_drop_before(&panes, 2, "c"), None);
        assert_eq!(super::tab_drop_before(&panes, 0, "c"), Some("a"));
        assert_eq!(super::tab_drop_before(&panes, 1, "other"), Some("b"));
        let slot = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(120.)));
        assert_eq!(
            super::body_drop_zone(slot, px(33.), point(px(100.), px(20.))),
            None
        );
        assert_eq!(
            super::body_drop_zone(slot, px(33.), point(px(100.), px(60.))),
            Some(super::MovePlacement::Tab)
        );
        assert_eq!(
            super::body_drop_zone(slot, px(33.), point(px(100.), px(34.))),
            Some(super::MovePlacement::Above)
        );
    }

    #[test]
    fn divider_keeps_other_siblings_and_adjacent_total() {
        let result = resized_pair(&[0.2, 0.3, 0.5], 1, 0.1).unwrap();
        assert_eq!(result[0], 0.2);
        assert!((result[1] - 0.4).abs() < 1e-9);
        assert!((result.iter().sum::<f64>() - 1.).abs() < 1e-9);
        let edge = resized_pair(&[0.5, 0.5], 0, 10.).unwrap();
        assert_eq!(edge, vec![0.95, 0.050000000000000044]);
        // With a third group put aside, a tenth of the length is as far.
        let beside = resized_pair(&[0.2, 0.5], 0, 0.1).unwrap();
        assert!((beside[0] - 0.27).abs() < 1e-9 && (beside[1] - 0.43).abs() < 1e-9);
        assert!(resized_pair(&[0.5, 0.5], 1, 0.).is_none());
        assert!(resized_pair(&[0.5, 0.5], 0, f64::NAN).is_none());
    }
}
