//! Window-local Screen catalog presentation. The service catalog remains authoritative.
mod overflow;

pub(super) use self::overflow::{FadingRow, ListPosition};
use self::overflow::{Notice, ScreenNotice};
use super::popover::{MenuEntry, PopoverAnchor, PopoverKind};
use super::*;
use gpui_kit::assets::IconName;
use gpui_kit::base::FocusableExt as _;
use gpui_kit::base::Selectable as _;
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants},
    Disableable, Icon, Sizable,
};
use splitty_client_core::assistant::Target;
use splitty_client_core::notifications::Severity;
use splitty_client_core::ports::ForwardState;
use splitty_client_core::workspace::ScreenState;

// Drawer metrics from the web client's `Drawer.svelte`, in CSS pixels at zoom
// 1; every one passes through `chrome_rems`. Colors come from the theme.

/// `.drawer-sidebar`: the Drawer's own text size, independent of the theme's.
/// Its text inherits the web client's body weight, 500. Both are set on each
/// text element rather than the Drawer itself: menus opened from the Drawer
/// inherit its text style.
pub(super) const SIDEBAR_TEXT: f32 = 12.5;
/// `.drawer-head`: `padding: 10px 8px 6px 16px`.
const HEAD_PADDING: [f32; 4] = [10., 8., 6., 16.];
/// `.drawer-head-label`: 10.5px, weight 600, uppercase.
pub(super) const HEAD_LABEL_TEXT: f32 = 10.5;
/// `.drawer-icon-btn`: a 24 px square with radius 5.
const ICON_BUTTON: f32 = 24.;
pub(super) const ICON_BUTTON_RADIUS: f32 = 5.;
/// `.drawer-screens`: `padding: 2px 0 4px`. The native cards keep only their
/// top margin, so the bottom padding also takes the last card's 1 px margin.
const LIST_PADDING_TOP: f32 = 2.;
const LIST_PADDING_BOTTOM: f32 = 5.;
/// `.drawer-screen`: `margin: 1px 8px`, where the vertical margins of
/// neighboring cards collapse into one 1 px gap; `padding: 1px 0 3px`.
pub(super) const CARD_INSET: f32 = 8.;
const CARD_GAP: f32 = 1.;
const CARD_PADDING_TOP: f32 = 1.;
const CARD_PADDING_BOTTOM: f32 = 3.;
/// `.drawer-screen`: `border-radius: 6px`, bounded by the theme's control
/// radius.
const CARD_RADIUS: f32 = 6.;
/// `.drawer-screen.unreachable:not(.active)`: a Screen of a host that failed
/// or went offline.
const UNREACHABLE_OPACITY: f32 = 0.55;
/// `.drawer-screen-row`: `height: 30px; padding: 0 4px 0 8px; gap: 8px`.
const ROW_HEIGHT: f32 = 30.;
const ROW_PADDING_LEFT: f32 = 8.;
const ROW_PADDING_RIGHT: f32 = 4.;
const ROW_GAP: f32 = 8.;
/// `.drawer-screen-index`: 14 px wide, 10.5px monospace.
const INDEX_WIDTH: f32 = 14.;
const INDEX_TEXT: f32 = 10.5;
/// `.drawer-screen-actions`: `gap: 1px` between the 24 px buttons.
const ACTION_GAP: f32 = 1.;
/// A Screen's own status ("Loading", "Offline"), sized as `.drawer-host-note`.
pub(super) const NOTE_TEXT: f32 = 10.5;
/// `.drawer-screen-input`: `padding: 2px 6px; border-radius: 4px`.
const RENAME_PADDING: [f32; 2] = [2., 6.];
const RENAME_RADIUS: f32 = 4.;
/// `.drawer-pane-item`: `height: 21px; padding: 0 8px 0 30px; gap: 7px`,
/// 11px monospace.
const PANE_HEIGHT: f32 = 21.;
const PANE_INDENT: f32 = 30.;
const PANE_PADDING_RIGHT: f32 = 8.;
const PANE_GAP: f32 = 7.;
const PANE_TEXT: f32 = 11.;
/// `.drawer-pane-dot`: a 5 px dot in a 12 px slot, which also holds the
/// leading title icon and the viewer's document icon.
const PANE_GLYPH_SLOT: f32 = 12.;
const PANE_DOT: f32 = 5.;
/// `.drawer-pane-icon`: 10px, 12px while a process runs; `.drawer-pane-doc`: 10 px.
const PANE_ICON_TEXT: f32 = 10.;
const PANE_RUNNING_ICON_TEXT: f32 = 12.;
const PANE_DOC_ICON: f32 = 10.;
/// `.drawer-pane-badge`: a 6 px unread dot.
pub(super) const PANE_BADGE: f32 = 6.;
/// The rail beside the tabs of one pane group, inset 4 px from both ends and
/// rounded by 1 px. It stands in the space before the pane indent: the rows of
/// every group start at the same place, since an indented one reads as a child
/// of the row above it. It alone shows the group, so it is no hairline, but
/// fainter than the text beside it.
const STACK_RAIL_LEFT: f32 = 23.;
const STACK_RAIL_WIDTH: f32 = 2.;
const STACK_RAIL_INSET: f32 = 4.;
const STACK_RAIL_RADIUS: f32 = 1.;
const STACK_RAIL_OPACITY: f32 = 0.5;
/// `.drawer-new`: `margin: 4px 8px 0`, 32 px tall, radius 6, `gap: 8px`, and
/// a 14 px plus in a 14 px slot.
/// `.drawer-spacer`: `min-height: 8px`.
const SPACER_MIN_HEIGHT: f32 = 8.;
/// `.drawer-nav`: `padding: 6px 8px 10px; gap: 1px`.
const NAV_PADDING: [f32; 3] = [6., 8., 10.];
const NAV_GAP: f32 = 1.;
/// `.drawer-nav-item`: 30 px tall, `padding: 0 8px`, `gap: 10px`, radius 6,
/// and a 15 px icon at opacity .8 (1 while active).
const NAV_ITEM_HEIGHT: f32 = 30.;
const NAV_ITEM_PADDING_X: f32 = 8.;
const NAV_ITEM_GAP: f32 = 10.;
const NAV_ITEM_RADIUS: f32 = 6.;
const NAV_ICON: f32 = 15.;
const NAV_ICON_OPACITY: f32 = 0.8;
/// `.drawer-nav-shortcut`: 10px in the system face.
const NAV_SHORTCUT_TEXT: f32 = 10.;

/// The key of a destination as its Drawer entry shows it, from the keymap
/// the command palette and the shortcut list read; none when it is unbound.
pub(super) fn nav_shortcut(command: KeyCommand, cx: &App) -> Option<SharedString> {
    crate::keys::label(command, cx)
}

/// One destination of the Drawer's bottom navigation.
pub(super) struct NavItem {
    pub(super) icon: IconName,
    pub(super) label: &'static str,
    /// The destination's keyboard shortcut or a short state, shown as a hint.
    pub(super) shortcut: Option<SharedString>,
    pub(super) active: bool,
}

/// A Drawer control in the web client's `.drawer-icon-btn` manner: `rest` at
/// rest; on hover the primary text color over one `hover-bg` layer, which
/// stacks over a hovered or active card as the translucent web color does.
/// `radius` applies as given: a control passes `NativeAppearance::corner`
/// of its own, a pill its half height.
pub(super) fn drawer_control(
    id: impl Into<ElementId>,
    rest: Hsla,
    radius: f32,
    appearance: &NativeAppearance,
    window: &Window,
    cx: &App,
) -> Button {
    drawer_control_on(id, rest, appearance.text, radius, appearance, window, cx)
}

/// A `drawer_control` whose hover text is `hover_text`: `active_text` on a
/// selected entry.
pub(super) fn drawer_control_on(
    id: impl Into<ElementId>,
    rest: Hsla,
    hover_text: u32,
    radius: f32,
    appearance: &NativeAppearance,
    window: &Window,
    cx: &App,
) -> Button {
    let hover: Hsla = rgba(appearance.hover_overlay).into();
    Button::new(id)
        .focus_ring(focus_visible(cx))
        .custom(
            ButtonCustomVariant::new(cx)
                .foreground(rgb(hover_text).into())
                .hover(hover)
                .active(hover),
        )
        .bg(transparent_black())
        .text_color(rest)
        .rounded(chrome_rems(radius).to_pixels(window.rem_size()))
        .cursor_pointer()
        // A ring marks keyboard focus only; a click leaves none behind.
        .focus_ring(focus_visible(cx))
}

/// A Drawer control of `size` with a button face: a bevel theme raises it
/// in a frame of that size, a flat theme draws `button` as it is.
pub(super) fn raised_control(
    appearance: &NativeAppearance,
    size: f32,
    button: Button,
) -> AnyElement {
    if appearance.bevel.is_some() {
        div()
            .flex_none()
            .size(chrome_rems(size))
            .edged(appearance, Relief::Raised)
            .child(button.size_full())
            .into_any_element()
    } else {
        button.into_any_element()
    }
}

fn pane_list_transition() -> Transition {
    Transition::new(Duration::from_millis(150)).easing(Easing::CubicBezier {
        x1: 0.25,
        y1: 0.1,
        x2: 0.25,
        y2: 1.,
    })
}

#[derive(Clone)]
pub(super) struct ScreenDrag {
    pub(super) owner: SourceToken,
    pub(super) screen: ScreenKey,
    pub(super) view: EntityId,
}

/// The platform drag's own preview stays empty: the lifted row is painted in
/// the Drawer list itself, where it follows the pointer vertically.
pub(super) struct ScreenDragPreview;

impl Render for ScreenDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum WheelTarget {
    Screens,
    Slot { screen: String, slot: String },
}

impl Workspace {
    /// A Screen card's top or bottom padding. It is part of the highlighted
    /// card, so a click there selects the Screen like a click on its row.
    fn card_padding(
        &self,
        key: &ScreenKey,
        owner: Option<SourceToken>,
        editing: bool,
        edge: &str,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let weak = cx.entity().downgrade();
        let select = key.clone();
        div()
            .id(SharedString::from(format!("drawer-card-{edge}-{key}")))
            .flex_none()
            .w_full()
            .h(chrome_rems(height))
            .when(!editing, |padding| {
                padding.cursor_pointer().on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    if !event.standard_click() {
                        return;
                    }
                    let _ = weak.update(cx, |this, cx| {
                        if this.lifecycle_token() == owner
                            && !GlobalState::is_in_deferred_context(cx)
                        {
                            this.click_screen(select.clone(), event, window, cx);
                            this.focus_current(window, cx);
                        }
                    });
                })
            })
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod view_tests {
    use super::{
        Command, Destination, DropTarget, HandoffDesktop, HandoffState, ScreenKey, WorkerCommand,
        Workspace,
    };
    use gpui_kit::{
        point, px, size, AppContext, Entity, Focusable, Modifiers, MouseButton, MouseDownEvent,
        MouseUpEvent, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase,
        VisualTestContext,
    };
    use serde_json::json;
    use splitty_client_core::{
        appearance::{
            test_support::{settings_snapshot_with_pin, Availability},
            DrawerVisibilityOutcome, DrawerVisibilityResult,
        },
        native_workspace::Worker,
        workspace::{MovePlacement, WindowWorkspace},
    };
    use std::{
        cell::RefCell,
        rc::Rc,
        sync::{atomic::AtomicBool, Arc},
        time::Duration,
    };
    use tokio::sync::mpsc;
    use uuid::Uuid;

    fn with_view(run: impl FnOnce(&mut VisualTestContext, Entity<Workspace>)) {
        let mut app = TestAppContext::single();
        app.update(gpui_kit::init);
        let content = Rc::new(RefCell::new(None));
        let (_, window) = app.add_window_view({
            let content = content.clone();
            move |window, cx| {
                let view = cx.new(|cx| {
                    let (workspace, worker) = Workspace::new_with_worker(
                        false,
                        Arc::new(AtomicBool::new(false)),
                        window,
                        cx,
                        |_, _, _| Worker::ui_test_fixture(),
                    );
                    worker.shutdown().unwrap();
                    workspace
                });
                *content.borrow_mut() = Some(view.clone());
                gpui_kit::base::Root::new(view, window, cx)
            }
        });
        let view = content.borrow_mut().take().unwrap();
        run(window, view);
    }

    #[test]
    fn remote_screen_menu_survives_leaving_its_row() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let (key, _) = model.ui_test_remote_terminal_fixture("menu.test").unwrap();
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.reconcile(model, window, cx);
                    workspace.drawer_hovered = Some(key.clone());
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            let selector = Box::leak(format!("drawer-more-{key}").into_boxed_str());
            let button = window.debug_bounds(selector).unwrap();
            window.simulate_click(button.center(), Modifiers::default());
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    assert_eq!(workspace.drawer_screen_menu.as_ref(), Some(&key));
                    workspace.drawer_hovered = None;
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            assert!(
                window.debug_bounds(selector).is_some(),
                "keep the dropdown mounted while the pointer enters its menu"
            );
            window.simulate_click(point(px(700.), px(400.)), Modifiers::default());
            window.update(|_, cx| {
                view.update(cx, |workspace, _| {
                    assert!(workspace.drawer_screen_menu.is_none());
                })
            });
        });
    }

    fn mouse_click(
        window: &mut VisualTestContext,
        position: Point<Pixels>,
        button: MouseButton,
        count: usize,
    ) {
        window.simulate_event(MouseDownEvent {
            button,
            position,
            click_count: count,
            modifiers: Modifiers::default(),
            first_mouse: false,
        });
        window.simulate_event(MouseUpEvent {
            button,
            position,
            click_count: count,
            modifiers: Modifiers::default(),
        });
    }

    fn redraw(window: &mut VisualTestContext) {
        window.update(|window, cx| window.draw(cx).clear(cx));
    }

    #[test]
    fn hidden_screen_title_snapshot_updates_drawer_label_and_leading_icon() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B")], None)
                .unwrap();
            let owner = model.lifecycle_token();
            for (screen, title, revision) in [("a", "Old title", 1), ("b", "Other", 1)] {
                let pane = format!("pane-{screen}");
                let mut snapshot = json!({"type":"mux.screen_snapshot","screen":{
                    "id":screen,"revision":revision,
                    "root":{"type":"slot","id":format!("slot-{screen}"),"paneIds":[pane.clone()]},
                    "panes":{},
                    "sessions":{}
                }});
                snapshot["screen"]["panes"][pane.as_str()] = json!({"id":pane,"title":title});
                model
                    .source_mut(owner.source_id())
                    .unwrap()
                    .apply_snapshot(owner.connection_id(), &snapshot)
                    .unwrap();
            }
            model.select(owner, &keys[1]).unwrap();
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.reconcile(model.clone(), window, cx)
                });
                window.draw(cx).clear(cx);
            });
            assert!(window
                .debug_bounds("drawer-title-label-pane-a-Old title")
                .is_some());
            assert!(window.debug_bounds("drawer-title-icon-pane-a-✳").is_none());

            model
                .source_mut(owner.source_id())
                .unwrap()
                .apply_snapshot(
                    owner.connection_id(),
                    &json!({"type":"mux.screen_snapshot","screen":{
                        "id":"a","revision":2,
                        "root":{"type":"slot","id":"slot-a","paneIds":["pane-a"]},
                        "panes":{"pane-a":{"id":"pane-a","title":"✳ Live work"}},
                        "sessions":{}
                    }}),
                )
                .unwrap();
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.reconcile(model.clone(), window, cx)
                });
                window.draw(cx).clear(cx);
            });
            assert!(window
                .debug_bounds("drawer-title-label-pane-a-Old title")
                .is_none());
            assert!(window
                .debug_bounds("drawer-title-label-pane-a-Live work")
                .is_some());
            assert!(window.debug_bounds("drawer-title-icon-pane-a-✳").is_some());
            assert_eq!(
                view.read_with(window, |workspace, _| workspace.current_screen_key()),
                Some(keys[1].clone())
            );

            model.select(owner, &keys[0]).unwrap();
            window.update(|window, cx| {
                cx.set_reduce_motion(true);
                view.update(cx, |workspace, cx| {
                    workspace.reconcile(model.clone(), window, cx)
                });
                window.draw(cx).clear(cx);
                cx.set_reduce_motion(false);
            });
            assert!(window
                .debug_bounds("tab-title-pane-a-✳ Live work")
                .is_some());

            model
                .source_mut(owner.source_id())
                .unwrap()
                .apply_snapshot(
                    owner.connection_id(),
                    &json!({"type":"mux.screen_snapshot","screen":{
                        "id":"a","revision":3,
                        "root":{"type":"slot","id":"slot-a","paneIds":["pane-a"]},
                        "panes":{"pane-a":{"id":"pane-a"}},
                        "sessions":{}
                    }}),
                )
                .unwrap();
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| workspace.reconcile(model, window, cx));
                window.draw(cx).clear(cx);
            });
            assert!(window.debug_bounds("tab-title-pane-a-Terminal 1").is_some());
            assert!(window
                .debug_bounds("tab-title-pane-a-✳ Live work")
                .is_none());
            assert!(window
                .debug_bounds("drawer-title-label-pane-a-Terminal")
                .is_some());
        });
    }

    #[test]
    fn drawer_wheel_keeps_one_swipe_across_selection_updates_until_idle() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B"), ("c", "C")], None)
                .unwrap();
            let owner = model.lifecycle_token();
            model.select(owner, &keys[0]).unwrap();
            let (commands, mut receiver) = mpsc::channel(16);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.commands = commands.into();
                    workspace.reconcile(model.clone(), window, cx);
                });
                window.draw(cx).clear(cx);
            });
            while receiver.try_recv().is_ok() {}
            let selector: &'static str =
                Box::leak(format!("drawer-select-{}", keys[0]).into_boxed_str());
            let position = window.debug_bounds(selector).unwrap().center();
            let scroll = |window: &mut VisualTestContext| {
                window.simulate_event(ScrollEvent {
                    position,
                    delta: ScrollDelta::Lines(point(0., -3.)),
                    touch_phase: TouchPhase::Moved,
                    ..Default::default()
                });
            };
            scroll(window);
            assert!(matches!(
                receiver.try_recv().unwrap().kind(),
                Command::CycleScreen {
                    step: splitty_client_core::workspace::TabStep::Next
                }
            ));
            model.select(owner, &keys[1]).unwrap();
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| workspace.reconcile(model, window, cx))
            });
            while let Ok(command) = receiver.try_recv() {
                assert!(
                    matches!(command.kind(), Command::Visible { .. }),
                    "selection only updates visible routing"
                );
            }
            for _ in 0..10 {
                advance(window, Duration::from_millis(20));
                scroll(window);
            }
            assert!(
                receiver.try_recv().is_err(),
                "selection acknowledgement and momentum cannot repeat the swipe"
            );
            advance(window, Duration::from_millis(120));
            scroll(window);
            assert!(
                receiver.try_recv().is_err(),
                "idle threshold is strict and follows the last event"
            );
            advance(window, Duration::from_millis(121));
            scroll(window);
            assert!(matches!(
                receiver.try_recv().unwrap().kind(),
                Command::CycleScreen {
                    step: splitty_client_core::workspace::TabStep::Next
                }
            ));
            assert!(receiver.try_recv().is_err(), "one command per new swipe");
        });
    }

    fn advance(window: &mut VisualTestContext, duration: Duration) {
        window.executor().advance_clock(duration);
        redraw(window);
    }

    fn drag_screen(
        window: &mut VisualTestContext,
        from: &splitty_client_core::workspace::ScreenKey,
        to: &splitty_client_core::workspace::ScreenKey,
        after: bool,
    ) {
        let from_selector: &'static str =
            Box::leak(format!("drawer-select-{from}").into_boxed_str());
        let to_selector: &'static str = Box::leak(format!("drawer-block-{to}").into_boxed_str());
        let start = window.debug_bounds(from_selector).unwrap().center();
        let bounds = window.debug_bounds(to_selector).unwrap();
        let finish = point(
            bounds.center().x,
            if after {
                bounds.bottom() - px(3.)
            } else {
                bounds.top() + px(3.)
            },
        );
        window.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        window.simulate_mouse_move(
            start + point(px(9.), px(0.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        window.simulate_mouse_move(finish, MouseButton::Left, Modifiers::default());
        redraw(window);
        window.simulate_mouse_up(finish, MouseButton::Left, Modifiers::default());
    }

    fn hover_screen_drop(
        window: &mut VisualTestContext,
        from: &splitty_client_core::workspace::ScreenKey,
        to: &splitty_client_core::workspace::ScreenKey,
    ) -> Point<Pixels> {
        let from_selector: &'static str =
            Box::leak(format!("drawer-select-{from}").into_boxed_str());
        let to_selector: &'static str = Box::leak(format!("drawer-block-{to}").into_boxed_str());
        let start = window.debug_bounds(from_selector).unwrap().center();
        let bounds = window.debug_bounds(to_selector).unwrap();
        let finish = point(bounds.center().x, bounds.top() + px(3.));
        window.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        window.simulate_mouse_move(
            start + point(px(9.), px(0.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        window.simulate_mouse_move(finish, MouseButton::Left, Modifiers::default());
        redraw(window);
        finish
    }

    #[test]
    fn screen_drag_submits_one_relative_move_without_navigation() {
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let mut model = WindowWorkspace::new(owner);
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B"), ("c", "C")], None)
                .unwrap();
            let shown = model.shown_key();
            let (commands, mut receiver) = mpsc::channel(4);
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace.commands = commands.into();
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            drag_screen(window, &keys[2], &keys[0], false);
            let command = receiver.try_recv().expect("one relative placement");
            assert!(matches!(
                command.kind(),
                Command::MoveScreen { screen, before }
                    if screen == &keys[2] && before.as_ref() == Some(&keys[0])
            ));
            assert!(receiver.try_recv().is_err(), "one command per release");
            window.update(|_, cx| {
                let workspace = view.read(cx);
                assert_eq!(workspace.model.as_ref().unwrap().shown_key(), shown);
                assert!(
                    workspace
                        .drawer_drag
                        .as_ref()
                        .is_some_and(|session| !session.is_dragging()),
                    "the dropped arrangement waits for the service's order"
                );
            });
        });
    }

    #[test]
    fn card_padding_selects_its_screen_like_the_row() {
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let mut model = WindowWorkspace::new(owner);
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B")], None)
                .unwrap();
            let (commands, mut receiver) = mpsc::channel(4);
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace.commands = commands.into();
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            let other = keys
                .iter()
                .find(|key| {
                    window.update(|_, cx| {
                        view.read(cx).model.as_ref().unwrap().shown_key().as_ref() != Some(*key)
                    })
                })
                .expect("a Screen that is not shown")
                .clone();
            let card = block_bounds(window, &other);
            // The bottom padding lies below the row and any pane entries.
            let padding = point(card.center().x, card.bottom() - px(1.));
            mouse_click(window, padding, MouseButton::Left, 1);
            let command = receiver.try_recv().expect("the padding selects its Screen");
            assert!(matches!(command.kind(), Command::SwitchScreen(screen) if screen == &other));
            assert!(receiver.try_recv().is_err(), "one selection per click");
        });
    }

    #[test]
    fn screen_drag_places_before_middle_and_at_current_end() {
        for (from, target, after, expected_before) in [(2, 1, false, Some(1)), (0, 2, true, None)] {
            with_view(|window, view| {
                let mut model = WindowWorkspace::new(Uuid::new_v4());
                let keys = model
                    .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B"), ("c", "C")], None)
                    .unwrap();
                let (commands, mut receiver) = mpsc::channel(2);
                window.update(|window, cx| {
                    view.update(cx, |workspace, _| {
                        workspace.commands = commands.into();
                        workspace.model = Some(model);
                        workspace.destination = Destination::Screens;
                    });
                    window.draw(cx).clear(cx);
                });
                drag_screen(window, &keys[from], &keys[target], after);
                let sent = receiver.try_recv().expect("relative move admitted");
                assert!(matches!(
                    sent.kind(),
                    Command::MoveScreen { screen, before }
                        if screen == &keys[from]
                            && before.as_ref() == expected_before.map(|index| &keys[index])
                ));
                assert!(receiver.try_recv().is_err());
            });
        }
    }

    #[test]
    fn screen_index_and_name_keep_web_drawer_spacing() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "Screen 1"), ("b", "Screen 2")], None)
                .unwrap();
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            for key in keys {
                let index_selector: &'static str =
                    Box::leak(format!("drawer-index-{key}").into_boxed_str());
                let name_selector: &'static str =
                    Box::leak(format!("drawer-select-{key}").into_boxed_str());
                let index = window.debug_bounds(index_selector).unwrap();
                let name = window.debug_bounds(name_selector).unwrap();
                assert!(
                    f32::from(name.left() - index.right()) >= 7.,
                    "visible gap separates Screen index and name"
                );
            }
        });
    }

    #[test]
    fn header_cards_rows_and_panes_keep_web_drawer_metrics() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B")], None)
                .unwrap();
            let owner = model.lifecycle_token();
            // A stacked group of two panes beside a single pane.
            model
                .source_mut(owner.source_id())
                .unwrap()
                .apply_snapshot(
                    owner.connection_id(),
                    &json!({"type":"mux.screen_snapshot","screen":{
                        "id":"a","revision":1,
                        "root":{"type":"split","id":"split","axis":"horizontal",
                            "sizes":[0.5,0.5],"children":[
                                {"type":"slot","id":"left","paneIds":["p0","p1"]},
                                {"type":"slot","id":"right","paneIds":["p2"]}
                            ]},
                        "panes":{"p0":{"id":"p0"},"p1":{"id":"p1"},"p2":{"id":"p2"}},
                        "sessions":{}
                    }}),
                )
                .unwrap();
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            let bounds = |window: &mut VisualTestContext, selector: String| {
                window
                    .debug_bounds(Box::leak(selector.into_boxed_str()))
                    .unwrap()
            };
            let pin = window.debug_bounds("drawer-pin").unwrap();
            assert_near(pin.size.width, px(24.), "pin width");
            assert_near(pin.size.height, px(24.), "pin height");
            assert_near(pin.top(), px(10.), "header top padding");
            let first = block_bounds(window, &keys[0]);
            let second = block_bounds(window, &keys[1]);
            assert_near(
                first.top(),
                pin.bottom() + px(6. + 2. + 34. + 1.),
                "header, local group caption, list padding and card margin",
            );
            assert_near(first.left(), px(8.), "card inset");
            assert_near(first.size.width, px(200. - 1. - 16.), "card width");
            assert_near(
                first.size.height,
                px(1. + 30. + 3. * 21. + 3.),
                "card padding, row and three panes",
            );
            assert_near(second.size.height, px(1. + 30. + 3.), "card without panes");
            assert_near(second.top() - first.bottom(), px(1.), "gap between cards");
            let index = bounds(window, format!("drawer-index-{}", keys[0]));
            assert_near(index.left() - first.left(), px(8.), "row left padding");
            assert_near(index.size.width, px(14.), "index width");
            let stacked = bounds(window, format!("drawer-pane-{}-p0", keys[0]));
            let single = bounds(window, format!("drawer-pane-{}-p2", keys[0]));
            assert_near(stacked.size.height, px(21.), "pane height");
            assert_near(
                stacked.top() - first.top(),
                px(1. + 30.),
                "panes follow the row",
            );
            assert_near(single.left(), first.left(), "a pane indents inside");
            assert_near(
                stacked.left(),
                single.left(),
                "a stacked pane starts where a single one does",
            );
            let rail = bounds(window, format!("drawer-pane-rail-{}-p0", keys[0]));
            assert_near(
                rail.left() - first.left(),
                px(23.),
                "rail before the indent",
            );
            assert_near(rail.size.width, px(2.), "rail width");
            assert_near(rail.top() - stacked.top(), px(4.), "rail inset");
            assert_near(
                rail.size.height,
                px(2. * 21. - 2. * 4.),
                "the rail covers the tabs of its group alone",
            );
        });
    }

    #[test]
    fn a_rail_joins_the_tabs_of_one_group_and_leaves_single_tabs_alone() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B")], None)
                .unwrap();
            let owner = model.lifecycle_token();
            // The same two panes, as the tabs of one group and side by side.
            let tabs = json!({"type":"slot","id":"slot-a","paneIds":["a0","a1"]});
            let split = json!({"type":"split","id":"split-b","axis":"horizontal",
            "sizes":[0.5,0.5],"children":[
                {"type":"slot","id":"left","paneIds":["b0"]},
                {"type":"slot","id":"right","paneIds":["b1"]}
            ]});
            for (screen, root) in [("a", tabs), ("b", split)] {
                let panes = [0, 1].map(|at| format!("{screen}{at}"));
                let panes: serde_json::Map<_, _> = panes
                    .into_iter()
                    .map(|id| (id.clone(), json!({ "id": id })))
                    .collect();
                model
                    .source_mut(owner.source_id())
                    .unwrap()
                    .apply_snapshot(
                        owner.connection_id(),
                        &json!({"type":"mux.screen_snapshot","screen":{
                            "id":screen,"revision":1,"root":root,"panes":panes,"sessions":{}
                        }}),
                    )
                    .unwrap();
            }
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            let mut shown = |selector: String| {
                window
                    .debug_bounds(Box::leak(selector.into_boxed_str()))
                    .is_some()
            };
            assert!(shown(format!("drawer-pane-rail-{}-a0", keys[0])));
            for pane in ["b0", "b1"] {
                assert!(shown(format!("drawer-pane-{}-{pane}", keys[1])));
                assert!(!shown(format!("drawer-pane-rail-{}-{pane}", keys[1])));
            }
        });
    }

    #[test]
    fn a_bevel_theme_edges_the_drawer_and_selects_in_its_own_text_color() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B")], None)
                .unwrap();
            let shown = model.shown_key().expect("a Screen is shown");
            let other = keys.iter().find(|key| **key != shown).unwrap().clone();
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            let flat = block_bounds(window, &shown);
            let bevel = crate::appearance::edges::bevel_test_appearance();
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.appearance = bevel.clone();
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            let beveled = block_bounds(window, &shown);
            assert_near(
                beveled.size.width,
                flat.size.width - px(1.),
                "the Drawer's etched edge is 2 px where the flat line is 1",
            );
            assert_near(beveled.left(), flat.left(), "the edge is on the right");
            let selected: &'static str = Box::leak(
                format!("drawer-screen-text-{shown}-{:06x}", bevel.active_text).into_boxed_str(),
            );
            assert!(
                window.debug_bounds(selected).is_some(),
                "the selected Screen's name is drawn in active-text"
            );
            let unselected: &'static str = Box::leak(
                format!("drawer-screen-text-{other}-{:06x}", bevel.secondary).into_boxed_str(),
            );
            assert!(
                window.debug_bounds(unselected).is_some(),
                "an unselected Screen keeps the secondary text"
            );
            let create = window.debug_bounds("drawer-create").unwrap();
            assert_near(
                create.size.width,
                px(26. - 4.),
                "the new Screen button sits inside its raised edge",
            );
        });
    }

    #[test]
    fn screen_drag_rejects_noop_cross_group_and_stale_geometry() {
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let mut model = WindowWorkspace::new(owner);
            let local = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B"), ("c", "C")], None)
                .unwrap();
            let remote = model
                .ui_test_screen_order_fixture(&[("r1", "R1"), ("r2", "R2")], Some("vm.test"))
                .unwrap();
            let remote_id = remote[0].source_id();
            model.disconnect(remote_id).unwrap();
            model.finish_attempt(remote_id).unwrap();
            let (commands, mut receiver) = mpsc::channel(4);
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace.commands = commands.into();
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            drag_screen(window, &local[1], &local[0], true);
            assert!(
                receiver.try_recv().is_err(),
                "already-positioned drop is a no-op"
            );
            drag_screen(window, &local[2], &remote[0], false);
            assert!(receiver.try_recv().is_err(), "cannot cross a host group");
            let finish = hover_screen_drop(window, &local[2], &local[0]);
            assert!(window.update(|_, cx| view
                .read(cx)
                .drawer_drag
                .as_ref()
                .is_some_and(|session| session.is_lifted())));
            window.simulate_resize(size(px(900.), px(620.)));
            window.simulate_mouse_up(finish, MouseButton::Left, Modifiers::default());
            assert!(
                receiver.try_recv().is_err(),
                "resize invalidates measured row"
            );
            redraw(window);
            drag_screen(window, &remote[1], &remote[0], false);
            let sent = receiver
                .try_recv()
                .expect("offline remote references arrange locally");
            assert!(matches!(
                sent.kind(),
                Command::MoveScreen { screen, before }
                    if screen == &remote[1] && before.as_ref() == Some(&remote[0])
            ));
            assert!(receiver.try_recv().is_err());
            redraw(window);
            let finish = hover_screen_drop(window, &remote[1], &remote[0]);
            window.update(|_, cx| {
                view.update(cx, |workspace, _| {
                    let model = workspace.model.as_mut().unwrap();
                    let owner = model.lifecycle_token();
                    model.detach(owner, &remote[0]).unwrap();
                });
            });
            window.simulate_mouse_up(finish, MouseButton::Left, Modifiers::default());
            assert!(
                receiver.try_recv().is_err(),
                "removed anchor cannot be reused"
            );
        });
    }

    #[test]
    fn screen_drag_escape_and_owner_replacement_never_send() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B"), ("c", "C")], None)
                .unwrap();
            let (commands, mut receiver) = mpsc::channel(2);
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace.commands = commands.into();
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            let finish = hover_screen_drop(window, &keys[2], &keys[0]);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| workspace.focus.focus(window, cx));
            });
            window.simulate_keystrokes("escape");
            assert!(
                window.update(|_, cx| !cx.has_active_drag() && view.read(cx).drawer_drag.is_none())
            );
            window.simulate_mouse_up(finish, MouseButton::Left, Modifiers::default());
            assert!(
                receiver.try_recv().is_err(),
                "Escape cancels before admission"
            );
            redraw(window);
            let finish = hover_screen_drop(window, &keys[2], &keys[0]);
            window.update(|_, cx| {
                view.update(cx, |workspace, _| {
                    workspace.model = Some(WindowWorkspace::new(Uuid::new_v4()));
                });
            });
            window.simulate_mouse_up(finish, MouseButton::Left, Modifiers::default());
            assert!(
                receiver.try_recv().is_err(),
                "old owner never retargets a move"
            );
        });
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B")], None)
                .unwrap();
            let (commands, mut receiver) = mpsc::channel(1);
            window.update(|window, cx| {
                window.activate_window();
                view.update(cx, |workspace, _| {
                    workspace.commands = commands.into();
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            let finish = hover_screen_drop(window, &keys[1], &keys[0]);
            window.deactivate_window();
            window.simulate_mouse_up(finish, MouseButton::Left, Modifiers::default());
            assert!(
                receiver.try_recv().is_err(),
                "deactivation cancels captured drag"
            );
            assert!(window.update(|_, cx| view.read(cx).drawer_drag.is_none()));
        });
    }

    fn block_bounds(
        window: &mut VisualTestContext,
        screen: &splitty_client_core::workspace::ScreenKey,
    ) -> gpui_kit::Bounds<Pixels> {
        let selector: &'static str = Box::leak(format!("drawer-block-{screen}").into_boxed_str());
        window.debug_bounds(selector).unwrap()
    }

    fn assert_near(actual: Pixels, expected: Pixels, what: &str) {
        assert!(
            (f32::from(actual) - f32::from(expected)).abs() < 1.,
            "{what}: {actual:?} is not {expected:?}"
        );
    }

    fn sent_moves(
        receiver: &mut mpsc::Receiver<splitty_client_core::native_workspace::Command>,
    ) -> Vec<(
        splitty_client_core::workspace::ScreenKey,
        Option<splitty_client_core::workspace::ScreenKey>,
    )> {
        let mut moves = Vec::new();
        while let Ok(command) = receiver.try_recv() {
            if let Command::MoveScreen { screen, before } = command.kind() {
                moves.push((screen.clone(), before.clone()));
            }
        }
        moves
    }

    #[test]
    fn screen_drag_rows_make_room_with_web_motion_and_cancel_returns_them_at_once() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B"), ("c", "C")], None)
                .unwrap();
            let (commands, mut receiver) = mpsc::channel(4);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.commands = commands.into();
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                    workspace.focus.focus(window, cx);
                });
                window.draw(cx).clear(cx);
            });
            let before: Vec<_> = keys.iter().map(|key| block_bounds(window, key)).collect();
            let room = before[1].top() - before[0].top();
            let select: &'static str =
                Box::leak(format!("drawer-select-{}", keys[2]).into_boxed_str());
            let press = window.debug_bounds(select).unwrap().center();
            let finish = hover_screen_drop(window, &keys[2], &keys[0]);
            let lift = finish.y - press.y;
            assert_near(
                block_bounds(window, &keys[2]).top(),
                before[2].top() + lift,
                "the lifted row keeps the grabbed point under the pointer",
            );
            assert_near(
                block_bounds(window, &keys[0]).top(),
                before[0].top(),
                "neighbors start from their slots",
            );
            advance(window, Duration::from_millis(100));
            let halfway = block_bounds(window, &keys[0]).top() - before[0].top();
            assert!(
                halfway > room * 0.5 && halfway < room,
                "the shift eases out: {halfway:?} of {room:?} at half time"
            );
            advance(window, Duration::from_millis(150));
            for index in 0..2 {
                assert_near(
                    block_bounds(window, &keys[index]).top(),
                    before[index].top() + room,
                    "passed rows make room by one row pitch",
                );
            }
            assert_near(
                block_bounds(window, &keys[2]).top(),
                before[2].top() + lift,
                "the lifted row does not ease",
            );
            window.simulate_keystrokes("escape");
            redraw(window);
            for (key, slot) in keys.iter().zip(&before) {
                assert_near(
                    block_bounds(window, key).top(),
                    slot.top(),
                    "a cancel returns every row to its slot at once",
                );
            }
            window.simulate_mouse_up(finish, MouseButton::Left, Modifiers::default());
            assert!(sent_moves(&mut receiver).is_empty());
        });
    }

    #[test]
    fn screen_drop_holds_the_landed_order_until_the_service_order_arrives() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B"), ("c", "C")], None)
                .unwrap();
            let (commands, mut receiver) = mpsc::channel(32);
            let reconcile = |window: &mut VisualTestContext, model: &WindowWorkspace| {
                window.update(|window, cx| {
                    view.update(cx, |workspace, cx| {
                        workspace.reconcile(model.clone(), window, cx)
                    });
                    window.draw(cx).clear(cx);
                });
            };
            window.update(|_, cx| {
                view.update(cx, |workspace, _| {
                    workspace.commands = commands.into();
                    workspace.destination = Destination::Screens;
                });
            });
            reconcile(window, &model);
            let slots: Vec<_> = keys
                .iter()
                .map(|key| block_bounds(window, key).top())
                .collect();
            let tops = |window: &mut VisualTestContext| {
                keys.iter()
                    .map(|key| block_bounds(window, key).top())
                    .collect::<Vec<_>>()
            };
            let assert_tops = |actual: Vec<Pixels>, expected: [Pixels; 3], what: &str| {
                for (actual, expected) in actual.into_iter().zip(expected) {
                    assert_near(actual, expected, what);
                }
            };
            sent_moves(&mut receiver);

            drag_screen(window, &keys[0], &keys[2], true);
            assert_eq!(sent_moves(&mut receiver), [(keys[0].clone(), None)]);
            redraw(window);
            assert_tops(
                tops(window),
                [slots[2], slots[0], slots[1]],
                "the dropped row sits in its gap while the order is submitted",
            );
            reconcile(window, &model);
            assert_tops(
                tops(window),
                [slots[2], slots[0], slots[1]],
                "an update with the old order keeps the landed presentation",
            );

            model
                .ui_test_screen_order_fixture(&[("b", "B"), ("c", "C"), ("a", "A")], None)
                .unwrap();
            reconcile(window, &model);
            assert!(window.update(|_, cx| view.read(cx).drawer_drag.is_none()));
            assert_tops(
                tops(window),
                [slots[2], slots[0], slots[1]],
                "the service's order takes over without a visible jump",
            );

            drag_screen(window, &keys[1], &keys[0], true);
            assert_eq!(sent_moves(&mut receiver), [(keys[1].clone(), None)]);
            redraw(window);
            assert_tops(
                tops(window),
                [slots[1], slots[2], slots[0]],
                "a second drop is held as well",
            );
            advance(window, Duration::from_millis(999));
            assert_tops(
                tops(window),
                [slots[1], slots[2], slots[0]],
                "the hold lasts while an answer may still come",
            );
            advance(window, Duration::from_millis(2));
            assert!(window.update(|_, cx| view.read(cx).drawer_drag.is_none()));
            assert_tops(
                tops(window),
                [slots[2], slots[0], slots[1]],
                "an unanswered drop returns to the model's order",
            );
        });
    }

    #[test]
    fn handoff_menu_requires_local_confirmed_state_and_rechecks_after_prompt() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let key = model
                .ui_test_local_screens_fixture(&["work"])
                .unwrap()
                .remove(0);
            let remote = model
                .ui_test_screen_order_fixture(&[("work", "remote")], Some("example.test"))
                .unwrap()
                .remove(0);
            let owner = model.lifecycle_token();
            model.select(owner, &key).unwrap();
            let (commands, mut receiver) = mpsc::channel(16);
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace.commands = commands.into();
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            let open = |window: &mut VisualTestContext, key: &ScreenKey| {
                let selector: &'static str =
                    Box::leak(format!("drawer-select-{key}").into_boxed_str());
                redraw(window);
                let bounds = window.debug_bounds(selector).unwrap();
                mouse_click(window, bounds.center(), MouseButton::Right, 1);
                redraw(window);
            };
            let click = |window: &mut VisualTestContext, selector: &'static str| {
                let bounds = window.debug_bounds(selector).expect(selector);
                mouse_click(window, bounds.center(), MouseButton::Left, 1);
                window.run_until_parked();
            };
            open(window, &key);
            assert!(window.debug_bounds("popover-handoff-unavailable").is_none());
            assert!(window.debug_bounds("popover-handoff-keep").is_none());
            window.simulate_keystrokes("escape");
            window.update(|_, cx| cx.set_global(HandoffDesktop::Bundled));
            open(window, &key);
            assert!(window.debug_bounds("popover-handoff-unavailable").is_some());
            assert!(window.debug_bounds("popover-handoff-keep").is_none());
            window.simulate_keystrokes("escape");
            let set = |window: &mut VisualTestContext, screens| {
                window.update(|_, cx| {
                    view.update(cx, |workspace, cx| {
                        workspace.handoff = Some(HandoffState::ui_test(owner, screens));
                        cx.notify();
                    })
                });
            };
            set(window, Some(vec![]));
            open(window, &remote);
            assert!(window.debug_bounds("popover-handoff-keep").is_none());
            window.simulate_keystrokes("escape");
            open(window, &key);
            click(window, "popover-handoff-keep");
            let next_action = |receiver: &mut mpsc::Receiver<WorkerCommand>| {
                std::iter::from_fn(|| receiver.try_recv().ok()).find_map(|command| {
                    match command.kind() {
                        Command::Handoff(action) => Some(action.clone()),
                        _ => None,
                    }
                })
            };
            let keep = next_action(&mut receiver).unwrap();
            assert!(keep.keep());
            assert_eq!(keep.screen(), &key);
            let badge: &'static str =
                Box::leak(format!("drawer-state-{key}-Kept").into_boxed_str());
            assert!(window.debug_bounds(badge).is_none());
            set(window, Some(vec!["work".into()]));
            open(window, &key);
            assert!(window.debug_bounds(badge).is_some());
            click(window, "popover-handoff-copy-id");
            window.update(|_, cx| {
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text(),
                    Some("a".repeat(32))
                );
            });
            open(window, &key);
            click(window, "popover-handoff-take");
            assert!(window.pending_prompt().is_some());
            set(window, None);
            window.simulate_prompt_answer("End on Quit");
            window.run_until_parked();
            assert!(next_action(&mut receiver).is_none());
            set(window, Some(vec!["work".into()]));
            open(window, &key);
            click(window, "popover-handoff-take");
            window.simulate_prompt_answer("End on Quit");
            window.run_until_parked();
            assert!(!next_action(&mut receiver).unwrap().keep());
        });
    }

    #[test]
    fn screen_context_menu_keyboard_moves_adjacent_identity_and_disables_old_service() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let keys = model
                .ui_test_screen_order_fixture(&[("a", "A"), ("b", "B"), ("c", "C")], None)
                .unwrap();
            let (commands, mut receiver) = mpsc::channel(3);
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace.commands = commands.into();
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            let selector: &'static str =
                Box::leak(format!("drawer-select-{}", keys[1]).into_boxed_str());
            let name = window.debug_bounds(selector).unwrap();
            mouse_click(window, name.center(), MouseButton::Right, 1);
            window.simulate_keystrokes("down down enter");
            let sent = receiver.try_recv().expect("keyboard Move Up admitted");
            assert!(matches!(
                sent.kind(),
                Command::MoveScreen { screen, before }
                    if screen == &keys[1] && before.as_ref() == Some(&keys[0])
            ));
            assert!(receiver.try_recv().is_err());
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace
                        .model
                        .as_mut()
                        .unwrap()
                        .source_mut(keys[1].source_id())
                        .unwrap()
                        .set_screen_placement_supported(false);
                });
                window.draw(cx).clear(cx);
            });
            drag_screen(window, &keys[2], &keys[0], false);
            assert!(
                receiver.try_recv().is_err(),
                "unsupported local drag is inert"
            );
            let name = window.debug_bounds(selector).unwrap();
            mouse_click(window, name.center(), MouseButton::Right, 1);
            window.simulate_keystrokes("down down enter");
            assert!(
                !std::iter::from_fn(|| receiver.try_recv().ok())
                    .any(|command| !matches!(command.kind(), Command::AssessClose { .. })),
                "disabled menu cannot send fallback"
            );
        });
    }

    #[test]
    fn name_double_click_f2_and_context_menu_enter_exact_local_rename_editor() {
        exercise_name_interactions();
    }

    #[test]
    fn remote_name_editor_keeps_its_source_when_selected_ids_collide() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let local = model
                .ui_test_screen_order_fixture(&[("same", "Local")], None)
                .unwrap()[0]
                .clone();
            let remote = model
                .ui_test_screen_order_fixture(
                    &[("same", "A longer live remote screen title")],
                    Some("vm.test"),
                )
                .unwrap()[0]
                .clone();
            let owner = model.lifecycle_token();
            let remote_source = model.execution_token(remote.source_id()).unwrap();
            assert!(model
                .source(remote.source_id())
                .unwrap()
                .validate_screen_rename(remote.screen_id())
                .is_ok());
            assert!(super::super::rename_binding_current(
                &model,
                owner,
                remote_source,
                &remote
            ));
            model.select(owner, &local).unwrap();
            let (commands, mut receiver) = mpsc::channel(16);
            window.update(|window, cx| {
                cx.set_reduce_motion(true);
                window.resize(size(px(900.), px(620.)));
                view.update(cx, |workspace, cx| {
                    workspace.commands = commands.into();
                    workspace.reconcile(model.clone(), window, cx);
                    workspace.drawer_visible = true;
                });
                window.draw(cx).clear(cx);
            });
            window.run_until_parked();
            redraw(window);
            while receiver.try_recv().is_ok() {}
            let selector: &'static str =
                Box::leak(format!("drawer-select-{remote}").into_boxed_str());
            let bounds = window.debug_bounds(selector).unwrap();
            let click_point = bounds.center();
            window.simulate_mouse_move(click_point, None, Modifiers::default());
            redraw(window);
            window.update(|_, cx| assert_eq!(view.read(cx).drawer_hovered, Some(remote.clone())));
            assert_eq!(
                window.debug_bounds(selector),
                Some(bounds),
                "hover keeps the rename/select hitbox stable"
            );
            let more_selector: &'static str =
                Box::leak(format!("drawer-more-{remote}").into_boxed_str());
            let more = window.debug_bounds(more_selector).unwrap();
            assert!(
                bounds.right() < more.origin.x,
                "the complete title remains available in its tooltip without drawing into the action lane"
            );
            let state_selector: &'static str =
                Box::leak(format!("drawer-state-{remote}-Loading").into_boxed_str());
            let state = window.debug_bounds(state_selector).unwrap();
            assert!(
                state.right() < more.origin.x,
                "loading status stays outside the action lane"
            );
            window.simulate_mouse_down(click_point, MouseButton::Left, Modifiers::default());
            window.simulate_mouse_up(click_point, MouseButton::Left, Modifiers::default());
            assert!(matches!(
                receiver.try_recv().expect("first click selects row").kind(),
                Command::SwitchScreen(screen) if screen == &remote
            ));
            mouse_click(window, click_point, MouseButton::Left, 2);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    let editor = workspace.rename.as_ref().unwrap();
                    assert_eq!(editor.owner, owner);
                    assert_eq!(editor.source, remote_source);
                    assert_eq!(editor.screen, remote);
                    assert!(editor.input.read(cx).focus_handle(cx).is_focused(window));
                    workspace.reconcile(model.clone(), window, cx);
                    let editor = workspace.rename.as_ref().unwrap();
                    assert!(editor.input.read(cx).focus_handle(cx).is_focused(window));
                    editor.input.update(cx, |input, cx| {
                        input.set_value("Renamed Remote", window, cx)
                    });
                });
            });
            window.simulate_keystrokes("enter");
            let command = receiver.try_recv().expect("one exact rename");
            assert_eq!(command.source_token(), Some(remote_source));
            assert!(matches!(
                command.kind(),
                Command::RenameScreen { screen, connection, name }
                    if screen == "same"
                        && *connection == remote_source.connection_id()
                        && name == "Renamed Remote"
            ));
            assert!(receiver.try_recv().is_err());
            window.update(|_, cx| {
                let workspace = view.read(cx);
                let model = workspace.model.as_ref().unwrap();
                assert_eq!(model.shown_key(), Some(local.clone()));
                assert_eq!(
                    model.local_source().screens()[0].name.as_deref(),
                    Some("Local")
                );
                assert_eq!(
                    model.source(remote.source_id()).unwrap().screens()[0]
                        .name
                        .as_deref(),
                    Some("A longer live remote screen title"),
                    "queue admission does not optimistically change the name"
                );
            });
        });
    }

    #[test]
    fn remote_name_editor_refuses_invalid_full_queue_and_lost_connection() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let remote = model
                .ui_test_screen_order_fixture(&[("work", "Original")], Some("vm.test"))
                .unwrap()[0]
                .clone();
            let owner = model.lifecycle_token();
            let source = model.execution_token(remote.source_id()).unwrap();
            let (commands, mut receiver) = mpsc::channel(1);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.reconcile(model.clone(), window, cx);
                    workspace.commands = commands.clone().into();
                    workspace.start_captured_rename(owner, source, &remote, window, cx);
                    workspace
                        .rename
                        .as_ref()
                        .unwrap()
                        .input
                        .update(cx, |input, cx| input.set_value("x".repeat(257), window, cx));
                    workspace.finish_rename(true, window, cx);
                    assert!(workspace.status.contains("Rename unavailable"));
                    assert!(workspace.status.contains("screen name too long"));
                    assert!(workspace.rename.is_none());
                });
            });
            assert!(receiver.try_recv().is_err());

            commands
                .try_send(super::super::WorkerCommand::new(
                    owner,
                    Command::SwitchScreen(remote.clone()),
                ))
                .unwrap();
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.start_captured_rename(owner, source, &remote, window, cx);
                    workspace
                        .rename
                        .as_ref()
                        .unwrap()
                        .input
                        .update(cx, |input, cx| {
                            input.set_value("Valid new name", window, cx)
                        });
                    workspace.finish_rename(true, window, cx);
                    assert!(workspace.status.contains("Action not sent"));
                    assert_eq!(
                        workspace
                            .model
                            .as_ref()
                            .unwrap()
                            .source(remote.source_id())
                            .unwrap()
                            .screens()[0]
                            .name
                            .as_deref(),
                        Some("Original")
                    );
                });
            });
            assert!(matches!(
                receiver.try_recv().unwrap().kind(),
                Command::SwitchScreen(_)
            ));
            assert!(
                receiver.try_recv().is_err(),
                "full queue does not replay rename"
            );

            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.start_captured_rename(owner, source, &remote, window, cx);
                    let editor = workspace.rename.as_ref().unwrap();
                    assert!(editor.input.read(cx).focus_handle(cx).is_focused(window));
                    model.disconnect(remote.source_id()).unwrap();
                    workspace.reconcile(model.clone(), window, cx);
                    assert!(
                        workspace.rename.is_none(),
                        "lost source discards exact editor"
                    );
                    workspace.start_captured_rename(owner, source, &remote, window, cx);
                    assert!(
                        workspace.rename.is_none(),
                        "old capture cannot revive offline"
                    );
                });
            });
            assert!(receiver.try_recv().is_err());
        });
    }

    #[test]
    fn remote_name_context_and_f2_share_editor_and_escape_cancels() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let remote = model
                .ui_test_screen_order_fixture(&[("work", "Work")], Some("vm.test"))
                .unwrap()[0]
                .clone();
            let source = model.execution_token(remote.source_id()).unwrap();
            let (commands, mut receiver) = mpsc::channel(2);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.commands = commands.into();
                    workspace.reconcile(model, window, cx);
                    workspace.drawer_visible = true;
                });
                window.draw(cx).clear(cx);
            });
            while receiver.try_recv().is_ok() {}
            window.update(|window, _| window.activate_window());
            window.run_until_parked();
            let selector: &'static str =
                Box::leak(format!("drawer-select-{remote}").into_boxed_str());
            let name = window.debug_bounds(selector).unwrap();
            mouse_click(window, name.center(), MouseButton::Right, 1);
            window.simulate_keystrokes("down enter");
            window.update(|window, cx| {
                let workspace = view.read(cx);
                let editor = workspace.rename.as_ref().expect("remote menu editor");
                assert_eq!(editor.screen, remote);
                assert_eq!(editor.source, source);
                assert!(editor.input.read(cx).focus_handle(cx).is_focused(window));
            });
            window.simulate_keystrokes("escape");
            assert!(window.update(|_, cx| view.read(cx).rename.is_none()));
            assert!(receiver.try_recv().is_err());

            for _ in 0..48 {
                window.simulate_keystrokes("tab f2");
                if window.update(|_, cx| view.read(cx).rename.is_some()) {
                    break;
                }
            }
            redraw(window);
            window.run_until_parked();
            window.update(|window, cx| {
                let workspace = view.read(cx);
                let editor = workspace.rename.as_ref().expect("remote F2 editor");
                assert_eq!(editor.screen, remote);
                assert_eq!(editor.source, source);
                assert!(editor.input.read(cx).focus_handle(cx).is_focused(window));
            });
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace
                        .rename
                        .as_ref()
                        .unwrap()
                        .input
                        .update(cx, |input, cx| input.set_value("From Blur", window, cx));
                });
                window.blur(cx);
            });
            window.run_until_parked();
            assert!(window.update(|_, cx| view.read(cx).rename.is_none()));
            let sent = receiver.try_recv().expect("blur submits one rename");
            assert_eq!(sent.source_token(), Some(source));
            assert!(
                matches!(sent.kind(), Command::RenameScreen { name, .. } if name == "From Blur")
            );
            assert!(receiver.try_recv().is_err());
        });
    }

    fn exercise_name_interactions() {
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let mut model = WindowWorkspace::new(owner);
            let screen = model.ui_test_local_screen_fixture("Work").unwrap();
            let source = model.lifecycle_token();
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            let selector: &'static str =
                Box::leak(format!("drawer-select-{screen}").into_boxed_str());
            let name = window
                .debug_bounds(selector)
                .expect("Screen name is rendered");
            mouse_click(window, name.center(), MouseButton::Left, 1);
            mouse_click(window, name.center(), MouseButton::Left, 2);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    let editor = workspace.rename.as_ref().expect("double-click editor");
                    assert_eq!(editor.screen, screen);
                    assert_eq!(editor.source, source);
                    assert!(editor.input.read(cx).focus_handle(cx).is_focused(window));
                    workspace.finish_rename(false, window, cx);
                });
                window.draw(cx).clear(cx);
            });

            // Keyboard navigation must reach the same focused name control.
            for _ in 0..32 {
                window.simulate_keystrokes("tab f2");
                if window.update(|_, cx| view.read(cx).rename.is_some()) {
                    break;
                }
            }
            assert!(window.update(|_, cx| view.read(cx).rename.is_some()));
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.finish_rename(false, window, cx)
                });
                window.draw(cx).clear(cx);
            });

            let name = window
                .debug_bounds(selector)
                .expect("Screen name is rendered");
            mouse_click(window, name.center(), MouseButton::Right, 1);
            window.simulate_keystrokes("down enter");
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    assert_eq!(
                        workspace.rename.as_ref().expect("menu editor").screen,
                        screen
                    );
                    workspace.finish_rename(false, window, cx);
                    workspace.model = Some(WindowWorkspace::new(Uuid::new_v4()));
                    workspace.start_captured_rename(source, source, &screen, window, cx);
                    assert!(
                        workspace.rename.is_none(),
                        "old owner cannot retarget rename"
                    );
                });
            });
        });
    }

    #[test]
    fn pane_hover_tracks_whole_screen_and_only_the_pointed_pane() {
        exercise_pane_hover();
    }

    #[test]
    fn pane_list_collapse_reverses_from_displayed_height_and_respects_reduced_motion() {
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let mut model = WindowWorkspace::new(owner);
            let screen = model.ui_test_local_screen_fixture("Work").unwrap();
            let source = model.lifecycle_token();
            model
                .source_mut(source.source_id())
                .unwrap()
                .apply_snapshot(
                    owner,
                    &json!({"type":"mux.screen_snapshot","screen":{
                        "id":"work","revision":2,
                        "root":{"type":"split","id":"split","axis":"horizontal",
                            "sizes":[0.5,0.5],"children":[
                                {"type":"slot","id":"left","paneIds":["p0"]},
                                {"type":"slot","id":"right","paneIds":["p1"]}
                            ]},
                        "panes":{"p0":{"id":"p0"},"p1":{"id":"p1"}},
                        "sessions":{}
                    }}),
                )
                .unwrap();
            let (commands, mut receiver) = mpsc::channel(2);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.model = Some(model);
                    workspace.commands = commands.into();
                    workspace.destination = Destination::Screens;
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            let selector: &'static str =
                Box::leak(format!("drawer-panes-{screen}").into_boxed_str());
            let height = |window: &mut VisualTestContext| {
                f32::from(window.debug_bounds(selector).unwrap().size.height)
            };
            let full = height(window);
            assert!(full > 0.);
            let pane_selector: &'static str =
                Box::leak(format!("drawer-pane-{screen}-p0").into_boxed_str());
            let second_pane_selector: &'static str =
                Box::leak(format!("drawer-pane-{screen}-p1").into_boxed_str());
            let pane_position = window.debug_bounds(pane_selector).unwrap().center();
            let row_distance = |window: &mut VisualTestContext| {
                let first = window.debug_bounds(pane_selector).unwrap();
                let second = window.debug_bounds(second_pane_selector).unwrap();
                f32::from(second.origin.y - first.origin.y)
            };
            let full_row_distance = row_distance(window);
            assert!(full_row_distance > 0.);

            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.drawer_collapsed.insert(screen.clone());
                    cx.notify();
                });
            });
            redraw(window);
            assert!((height(window) - full).abs() < 1.);
            mouse_click(window, pane_position, MouseButton::Left, 1);
            assert!(
                receiver.try_recv().is_err(),
                "a closing pane cannot be selected"
            );
            advance(window, Duration::from_millis(50));
            let midway = height(window);
            assert!(midway > 0. && midway < full);
            assert!(
                (row_distance(window) - full_row_distance).abs() < 1.,
                "pane groups keep their row positions while the outer list clips"
            );

            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.drawer_collapsed.remove(&screen);
                    cx.notify();
                });
            });
            redraw(window);
            assert!((height(window) - midway).abs() < 1.);
            advance(window, Duration::from_millis(150));
            assert!((height(window) - full).abs() < 1.);

            window.update(|window, cx| {
                cx.set_reduce_motion(true);
                view.update(cx, |workspace, cx| {
                    workspace.drawer_collapsed.insert(screen.clone());
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            assert!(height(window) < 1.);
            assert!(
                receiver.try_recv().is_err(),
                "pane motion sends no commands"
            );

            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.drawer_collapsed.clear();
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            let block_selector: &'static str =
                Box::leak(format!("drawer-block-{screen}").into_boxed_str());
            let block = window.debug_bounds(block_selector).unwrap();
            window.simulate_mouse_move(block.center(), None, Modifiers::default());
            redraw(window);
            let collapse_selector: &'static str =
                Box::leak(format!("drawer-collapse-{screen}").into_boxed_str());
            let collapse_position = window.debug_bounds(collapse_selector).unwrap().center();
            mouse_click(window, collapse_position, MouseButton::Left, 1);
            assert!(window.update(|window, cx| view.read(cx).focus.is_focused(window)));
            assert!(receiver.try_recv().is_err());
        });
    }

    fn exercise_pane_hover() {
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let mut model = WindowWorkspace::new(owner);
            let screen = model.ui_test_local_screen_fixture("Work").unwrap();
            let (commands, mut receiver) = mpsc::channel(2);
            window.update(|window, cx| {
                view.update(cx, |workspace, _| {
                    workspace.commands = commands.into();
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                });
                window.draw(cx).clear(cx);
            });
            let block_selector: &'static str =
                Box::leak(format!("drawer-block-{screen}").into_boxed_str());
            let pane_selector: &'static str =
                Box::leak(format!("drawer-pane-{screen}-p0").into_boxed_str());
            let block = window.debug_bounds(block_selector).unwrap();
            let pane = window.debug_bounds(pane_selector).unwrap();
            window.simulate_mouse_move(pane.center(), None, Modifiers::default());
            window.update(|_, cx| {
                let workspace = view.read(cx);
                assert_eq!(workspace.drawer_hovered, Some(screen.clone()));
                assert_eq!(
                    workspace.drawer_pane_hovered,
                    Some((screen.clone(), "p0".into()))
                );
            });
            window.simulate_mouse_move(
                point(block.origin.x + px(4.), block.origin.y + px(8.)),
                None,
                Modifiers::default(),
            );
            window.update(|_, cx| {
                let workspace = view.read(cx);
                assert_eq!(workspace.drawer_hovered, Some(screen.clone()));
                assert!(workspace.drawer_pane_hovered.is_none());
            });
            window.simulate_mouse_move(point(px(600.), px(500.)), None, Modifiers::default());
            window.update(|_, cx| {
                let workspace = view.read(cx);
                assert!(workspace.drawer_hovered.is_none());
                assert!(workspace.drawer_pane_hovered.is_none());
            });
            window.update(|window, cx| {
                cx.set_reduce_motion(true);
                window.draw(cx).clear(cx);
            });
            window.simulate_mouse_move(pane.center(), None, Modifiers::default());
            window.update(|_, cx| {
                let workspace = view.read(cx);
                assert_eq!(workspace.drawer_hovered, Some(screen));
            });
            assert!(
                receiver.try_recv().is_err(),
                "hover only changes presentation"
            );
        });
    }

    #[test]
    fn pin_click_presents_immediately_and_stale_read_cannot_override_pending_intent() {
        exercise_pin_reconciliation();
    }

    fn exercise_pin_reconciliation() {
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let (commands, mut receiver) = mpsc::channel(4);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.commands = commands.into();
                    workspace.model = Some(WindowWorkspace::new(owner));
                    workspace.apply_appearance(
                        &settings_snapshot_with_pin(owner, 1, Availability::Full, false),
                        window,
                        cx,
                    );
                    workspace.drawer_overlay_open = true;
                });
                window.draw(cx).clear(cx);
            });
            let pin = window
                .debug_bounds("drawer-pin")
                .expect("Pin button is rendered");
            window.simulate_click(pin.center(), Modifiers::default());
            let sent = receiver.try_recv().expect("pin request admitted");
            let request_id = match sent.kind() {
                Command::SetDrawerVisibility {
                    request_id,
                    pinned: true,
                    ..
                } => *request_id,
                _ => panic!("unexpected pin command"),
            };
            window.update(|_, cx| {
                let workspace = view.read(cx);
                assert!(workspace.drawer_visible);
                assert!(!workspace.drawer_overlay_open);
                assert_eq!(workspace.drawer_pending.unwrap().request_id, request_id);
                assert!(workspace.drawer_pending.unwrap().desired);
            });
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.apply_appearance(
                        &settings_snapshot_with_pin(owner, 2, Availability::Full, false),
                        window,
                        cx,
                    );
                    assert!(workspace.drawer_visible, "old read cannot undo the click");
                    workspace.apply_drawer_visibility(
                        DrawerVisibilityResult {
                            connection_id: owner,
                            request_id: Uuid::new_v4(),
                            outcome: DrawerVisibilityOutcome::Rejected {
                                reason: "old".into(),
                            },
                        },
                        cx,
                    );
                    assert!(
                        workspace.drawer_visible,
                        "foreign request cannot settle pin"
                    );
                    workspace.apply_drawer_visibility(
                        DrawerVisibilityResult {
                            connection_id: owner,
                            request_id,
                            outcome: DrawerVisibilityOutcome::Rejected {
                                reason: "denied".into(),
                            },
                        },
                        cx,
                    );
                    assert!(!workspace.drawer_visible, "rejection restores latest read");
                    assert!(workspace.drawer_overlay_open);
                    assert!(workspace.drawer_pending.is_none());
                    assert!(workspace.status.contains("denied"));
                });
            });
            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.toggle_drawer(cx);
                    assert!(workspace.drawer_visible);
                });
            });
            let sent = receiver.try_recv().expect("retry pin request admitted");
            let retry_id = match sent.kind() {
                Command::SetDrawerVisibility {
                    request_id,
                    pinned: true,
                    ..
                } => *request_id,
                _ => panic!("unexpected retry command"),
            };
            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.apply_drawer_visibility(
                        DrawerVisibilityResult {
                            connection_id: owner,
                            request_id: retry_id,
                            outcome: DrawerVisibilityOutcome::Confirmed(true),
                        },
                        cx,
                    );
                    assert!(workspace.drawer_visible);
                    assert!(workspace.drawer_pending.is_none());
                    assert!(workspace.drawer_authoritative_pinned);
                    workspace.toggle_drawer(cx);
                    assert!(!workspace.drawer_visible);
                });
            });
            let sent = receiver.try_recv().expect("unpin request admitted");
            let unpin_id = match sent.kind() {
                Command::SetDrawerVisibility {
                    request_id,
                    pinned: false,
                    ..
                } => *request_id,
                _ => panic!("unexpected unpin command"),
            };
            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.apply_drawer_visibility(
                        DrawerVisibilityResult {
                            connection_id: owner,
                            request_id: unpin_id,
                            outcome: DrawerVisibilityOutcome::Rejected {
                                reason: "denied again".into(),
                            },
                        },
                        cx,
                    );
                    assert!(workspace.drawer_visible, "rollback uses confirmed baseline");
                    assert!(workspace.drawer_pending.is_none());
                });
            });
        });
    }

    #[test]
    fn drawer_overlay_and_pinned_inset_reverse_without_extra_settings_writes() {
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let mut model = WindowWorkspace::new(owner);
            model.ui_test_local_screen_fixture("Work").unwrap();
            let (commands, mut receiver) = mpsc::channel(4);
            window.update(|window, cx| {
                cx.set_reduce_motion(true);
                view.update(cx, |workspace, cx| {
                    workspace.commands = commands.into();
                    workspace.model = Some(model);
                    workspace.apply_appearance(
                        &settings_snapshot_with_pin(owner, 1, Availability::Full, false),
                        window,
                        cx,
                    );
                });
                window.draw(cx).clear(cx);
                cx.set_reduce_motion(false);
                window.draw(cx).clear(cx);
            });
            let base = window
                .debug_bounds("workspace-viewport")
                .expect("workspace viewport");
            let base_x = f32::from(base.origin.x);
            let base_width = f32::from(base.size.width);

            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.toggle_drawer_overlay(cx);
                })
            });
            redraw(window);
            advance(window, Duration::from_millis(110));
            let slide = window.debug_bounds("drawer-slide").expect("sliding Drawer");
            let slide_x = f32::from(slide.origin.x);
            assert!(
                slide_x > -200. && slide_x < 0.,
                "overlay moves through viewport"
            );
            let unchanged = window.debug_bounds("workspace-viewport").unwrap();
            assert!((f32::from(unchanged.origin.x) - base_x).abs() < 1.);
            assert!((f32::from(unchanged.size.width) - base_width).abs() < 1.);
            advance(window, Duration::from_millis(180));

            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.toggle_drawer(cx);
                    workspace.toggle_drawer(cx);
                })
            });
            let sent = receiver.try_recv().expect("one admitted pin write");
            let request_id = match sent.kind() {
                Command::SetDrawerVisibility {
                    request_id,
                    pinned: true,
                    ..
                } => *request_id,
                _ => panic!("unexpected Drawer command"),
            };
            assert!(
                receiver.try_recv().is_err(),
                "pending toggle cannot repeat write"
            );
            redraw(window);
            let start = f32::from(window.debug_bounds("workspace-viewport").unwrap().origin.x);
            assert!((start - base_x).abs() < 1.);
            advance(window, Duration::from_millis(110));
            let middle = f32::from(window.debug_bounds("workspace-viewport").unwrap().origin.x);
            assert!(middle > base_x && middle < base_x + 200.);

            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.apply_drawer_visibility(
                        DrawerVisibilityResult {
                            connection_id: owner,
                            request_id,
                            outcome: DrawerVisibilityOutcome::Rejected {
                                reason: "denied".into(),
                            },
                        },
                        cx,
                    );
                })
            });
            redraw(window);
            let reversal = f32::from(window.debug_bounds("workspace-viewport").unwrap().origin.x);
            assert!(
                (reversal - middle).abs() < 1.,
                "reversal begins at displayed inset"
            );
            advance(window, Duration::from_millis(250));
            let restored = f32::from(window.debug_bounds("workspace-viewport").unwrap().origin.x);
            assert!((restored - base_x).abs() < 1.);

            window.update(|window, cx| {
                cx.set_reduce_motion(true);
                view.update(cx, |workspace, cx| workspace.toggle_drawer(cx));
                window.draw(cx).clear(cx);
            });
            let settled = f32::from(window.debug_bounds("workspace-viewport").unwrap().origin.x);
            assert!(
                (settled - base_x - 200.).abs() < 1.,
                "reduced motion settles immediately"
            );
            assert!(matches!(
                receiver.try_recv().unwrap().kind(),
                Command::SetDrawerVisibility { pinned: true, .. }
            ));
            assert!(receiver.try_recv().is_err());
        });
    }

    #[test]
    fn split_drop_rect_moves_within_and_between_measured_slots_without_ops() {
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let mut model = WindowWorkspace::new(owner);
            let screen = model.ui_test_local_screen_fixture("Work").unwrap();
            let source = model.lifecycle_token();
            model
                .source_mut(source.source_id())
                .unwrap()
                .apply_snapshot(
                    owner,
                    &serde_json::json!({"type":"mux.screen_snapshot","screen":{
                        "id":"work","revision":2,
                        "root":{"type":"split","id":"split","axis":"horizontal",
                            "sizes":[0.5,0.5],"children":[
                                {"type":"slot","id":"left","paneIds":["p0"],"activePaneId":"p0"},
                                {"type":"slot","id":"right","paneIds":["p1"],"activePaneId":"p1"}
                            ]},
                        "panes":{"p0":{"id":"p0"},"p1":{"id":"p1"}},
                        "sessions":{}
                    }}),
                )
                .unwrap();
            let (commands, mut receiver) = mpsc::channel(2);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.model = Some(model);
                    workspace.commands = commands.into();
                    workspace.destination = Destination::Screens;
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            let left = screen.layout_key("left");
            let right = screen.layout_key("right");
            let (left_bounds, right_bounds) = window.update(|_, cx| {
                let workspace = view.read(cx);
                (
                    *workspace.slot_bounds.get(&left).expect("left measured"),
                    *workspace.slot_bounds.get(&right).expect("right measured"),
                )
            });
            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.set_drop_target(
                        Some(DropTarget::Body {
                            slot: left.clone(),
                            placement: MovePlacement::Tab,
                        }),
                        cx,
                    );
                })
            });
            redraw(window);
            let whole = window
                .debug_bounds("workspace-drop-highlight")
                .expect("whole slot");
            assert!((f32::from(whole.size.width) - f32::from(left_bounds.size.width)).abs() < 1.);
            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.set_drop_target(
                        Some(DropTarget::Body {
                            slot: left.clone(),
                            placement: MovePlacement::Left,
                        }),
                        cx,
                    );
                    assert_eq!(workspace.drop_motion_duration, Duration::from_millis(70));
                })
            });
            redraw(window);
            advance(window, Duration::from_millis(35));
            let half = window.debug_bounds("workspace-drop-highlight").unwrap();
            assert!(half.size.width < whole.size.width);
            assert!(f32::from(half.size.width) > f32::from(whole.size.width) / 2.);

            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.set_drop_target(
                        Some(DropTarget::Body {
                            slot: right.clone(),
                            placement: MovePlacement::Tab,
                        }),
                        cx,
                    );
                    assert_eq!(workspace.drop_motion_duration, Duration::from_millis(300));
                })
            });
            redraw(window);
            advance(window, Duration::from_millis(150));
            let moving = window.debug_bounds("workspace-drop-highlight").unwrap();
            assert!(moving.origin.x > left_bounds.origin.x);
            assert!(moving.origin.x < right_bounds.origin.x);
            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.set_drop_target(
                        Some(DropTarget::Body {
                            slot: left.clone(),
                            placement: MovePlacement::Right,
                        }),
                        cx,
                    );
                });
            });
            redraw(window);
            let reversed = window.debug_bounds("workspace-drop-highlight").unwrap();
            assert!(
                (f32::from(reversed.origin.x) - f32::from(moving.origin.x)).abs() < 1.,
                "rapid target reversal starts at the displayed rectangle"
            );
            advance(window, Duration::from_millis(150));
            let returning = window.debug_bounds("workspace-drop-highlight").unwrap();
            assert!(returning.origin.x < moving.origin.x);
            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.set_drop_target(None, cx);
                })
            });
            redraw(window);
            assert!(window.debug_bounds("workspace-drop-highlight").is_none());
            assert!(
                receiver.try_recv().is_err(),
                "preview and cancel submit no layout op"
            );
        });
    }

    #[test]
    fn pinned_inset_reports_only_changed_terminal_grid_sizes() {
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let mut model = WindowWorkspace::new(owner);
            model
                .ui_test_remote_terminal_fixture("me@192.0.2.7")
                .expect("in-memory attached remote terminal");
            let (commands, mut receiver) = mpsc::channel(256);
            window.update(|window, cx| {
                cx.set_reduce_motion(true);
                view.update(cx, |workspace, cx| {
                    workspace.commands = commands.into();
                    workspace.reconcile(model, window, cx);
                    workspace.apply_appearance(
                        &settings_snapshot_with_pin(owner, 1, Availability::Full, false),
                        window,
                        cx,
                    );
                });
                window.draw(cx).clear(cx);
                cx.set_reduce_motion(false);
                window.draw(cx).clear(cx);
            });
            assert!(!window.update(|_, cx| view.read(cx).panes.is_empty()));
            while receiver.try_recv().is_ok() {}

            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.toggle_drawer(cx);
                })
            });
            redraw(window);
            for _ in 0..15 {
                advance(window, Duration::from_millis(16));
            }
            let mut pin_writes = 0;
            let mut resizes = 0;
            while let Ok(command) = receiver.try_recv() {
                match command.kind() {
                    Command::SetDrawerVisibility { .. } => pin_writes += 1,
                    Command::ResizePane { .. } => resizes += 1,
                    Command::Input { .. } => panic!("presentation sent terminal input"),
                    _ => {}
                }
            }
            assert_eq!(pin_writes, 1);
            eprintln!("Drawer inset motion: {resizes} ResizePane commands in 15 frames");
            assert!(resizes > 0, "animated grid width is reported");
            assert!(
                resizes <= 32,
                "one 220 ms transition stays bounded by frame samples"
            );
        });
    }
}

#[derive(Default)]
pub(super) struct WheelNavigation {
    target: Option<WheelTarget>,
    pixels: f32,
    /// The swipe has done its step. What follows is its rest or momentum.
    switched: bool,
    /// The swipe scrolls the list of Screens.
    browses: bool,
    last_scroll: Option<Instant>,
    /// The swipe comes from a mouse wheel.
    lines: bool,
}

/// How far a swipe over tabs goes before it changes one. Their strip also
/// scrolls sideways, and that motion is rarely perfectly level.
const TAB_SWIPE: f32 = 24.;
/// A pause that ends a swipe where the platform reports no contact.
const SWIPE_IDLE: Duration = Duration::from_millis(120);

impl WheelNavigation {
    /// Forget the way of an unfinished swipe. One that has done its step
    /// stays done: the fingers or the momentum may still be moving.
    pub(super) fn reset(&mut self) {
        self.pixels = 0.;
    }

    fn admit(
        &mut self,
        target: WheelTarget,
        event: &ScrollEvent,
        blocked: bool,
        now: Instant,
    ) -> i32 {
        if blocked {
            self.follow(&target, event, now);
            self.reset();
            return 0;
        }
        self.steps(target, event, now)
    }

    /// Notice where one swipe ends and the next begins, whatever its
    /// direction and target. Returns whether the event belongs to a swipe.
    fn follow(&mut self, target: &WheelTarget, event: &ScrollEvent, now: Instant) -> bool {
        let lines = matches!(event.delta, ScrollDelta::Lines(_));
        if *target != WheelTarget::Screens && lines {
            return false;
        }
        let other_device = std::mem::replace(&mut self.lines, lines) != lines;
        let idle = |last| now.saturating_duration_since(last) > SWIPE_IDLE;
        let paused = self.last_scroll.replace(now).is_none_or(idle);
        // New finger contact is a new gesture. macOS reports trackpad
        // momentum as ordinary moves, so the idle gap alone would keep the
        // next swipe blocked until the momentum has died out.
        let contact = matches!(
            event.touch_phase,
            TouchPhase::Started | TouchPhase::Cancelled
        );
        if paused || contact || other_device {
            self.switched = false;
            self.browses = false;
            self.reset();
        }
        true
    }

    /// Whether the event may scroll the list of Screens. A swipe does one
    /// thing: the rest of one that changed a Screen or a tab does not scroll,
    /// and one that scrolled changes nothing, also where the list ends up
    /// short enough for the wheel to select.
    fn browse(&mut self, event: &ScrollEvent, now: Instant) -> bool {
        self.follow(&WheelTarget::Screens, event, now);
        if !Self::vertical(event) {
            return false;
        }
        self.browses |= !self.switched;
        self.switched = true;
        self.browses
    }

    /// One swipe is one step, for Screens and for tabs. A mouse wheel over
    /// tabs steps with each event. Terminal content never uses this.
    fn steps(&mut self, target: WheelTarget, event: &ScrollEvent, now: Instant) -> i32 {
        let swipe = self.follow(&target, event, now);
        if event.touch_phase == TouchPhase::Cancelled {
            return 0;
        }
        if !Self::vertical(event) {
            // Trackpad momentum may continue after finger contact ends.
            if event.touch_phase != TouchPhase::Ended {
                self.reset();
            }
            return 0;
        }
        let (pixels, y) = match event.delta {
            ScrollDelta::Lines(delta) => (false, delta.y),
            ScrollDelta::Pixels(delta) => (true, f32::from(delta.y)),
        };
        let step = if y > 0. { 1 } else { -1 };
        if !swipe {
            // The line value is an OS scroll setting, not a detent count.
            return step;
        }
        if self.target.as_ref() != Some(&target) {
            self.reset();
            self.target = Some(target.clone());
        }
        if self.switched {
            return 0;
        }
        let far_enough = match target {
            // Native line events already represent wheel movement and need no
            // noise floor.
            WheelTarget::Screens => !pixels || y.abs() >= 2.,
            WheelTarget::Slot { .. } => {
                if self.pixels.signum() != y.signum() {
                    self.pixels = 0.;
                }
                self.pixels += y;
                self.pixels.abs() >= TAB_SWIPE
            }
        };
        if !far_enough {
            return 0;
        }
        self.switched = true;
        step
    }

    fn vertical(event: &ScrollEvent) -> bool {
        if event.modifiers.shift {
            return false;
        }
        let (x, y) = match event.delta {
            ScrollDelta::Lines(delta) => (delta.x, delta.y),
            ScrollDelta::Pixels(delta) => (f32::from(delta.x), f32::from(delta.y)),
        };
        x.is_finite() && y.is_finite() && y != 0. && y.abs() > x.abs()
    }
}

fn wheel_step(direction: i32) -> TabStep {
    if direction > 0 {
        TabStep::Previous
    } else {
        TabStep::Next
    }
}

const EDGE_WIDTH: f32 = 18.;
const EDGE_DWELL: Duration = Duration::from_millis(200);
const EDGE_INTENT_SPEED: f32 = 800.;

fn workspace_left_inset(window: &Window) -> Pixels {
    let padding = gpui_kit::component::window_paddings(window).left;
    if padding > px(0.) {
        padding + px(1.)
    } else {
        px(0.)
    }
}

fn edge_motion(
    previous: Option<(Point<Pixels>, Instant)>,
    now: Instant,
    position: Point<Pixels>,
) -> bool {
    let x = f32::from(position.x);
    if !(0. ..=EDGE_WIDTH).contains(&x) {
        return false;
    }
    previous.is_none_or(|(point, then)| {
        let prev_x = f32::from(point.x);
        let dx = x - prev_x;
        let dy = f32::from(position.y - point.y);
        if prev_x > EDGE_WIDTH || (dx <= 0. && dy.abs() <= -dx) {
            return true;
        }
        let elapsed = now.saturating_duration_since(then).as_secs_f32();
        elapsed == 0. || dx.hypot(dy) / elapsed < EDGE_INTENT_SPEED
    })
}

fn collect_pane_groups<'a>(node: &'a LayoutNode, out: &mut Vec<Vec<&'a str>>) {
    match node {
        LayoutNode::Slot { pane_ids, .. } => {
            out.push(pane_ids.iter().map(|id| id.as_str()).collect())
        }
        LayoutNode::Split { children, .. } => {
            for child in children {
                collect_pane_groups(child, out);
            }
        }
    }
}

pub(super) fn drawer_pane_groups(screen: &ScreenState) -> Vec<Vec<&str>> {
    let mut groups = Vec::new();
    collect_pane_groups(&screen.root, &mut groups);
    for floating in &screen.floating {
        collect_pane_groups(&floating.root, &mut groups);
    }
    groups
}

/// The family a title's leading icon is drawn in: the platform's symbol font,
/// whose glyphs are monochrome and take the text color. Without it the
/// fallback reaches the color emoji font first for symbols such as U+2733.
/// A character the symbol font lacks still falls back as before.
pub(super) fn title_icon_family() -> Option<SharedString> {
    if cfg!(target_os = "windows") {
        Some("Segoe UI Symbol".into())
    } else if cfg!(target_os = "macos") {
        Some("Apple Symbols".into())
    } else {
        None
    }
}

pub(super) fn split_title_icon(title: &str) -> (Option<char>, &str) {
    let mut chars = title.chars();
    let Some(first) = chars.next() else {
        return (None, title);
    };
    // A leading non-ASCII character followed by a plain space is an icon.
    if !first.is_ascii() && !first.is_whitespace() && chars.next() == Some(' ') {
        (Some(first), &title[first.len_utf8() + 1..])
    } else {
        (None, title)
    }
}

impl Workspace {
    pub(super) fn screen_menu_before(
        &self,
        screen: &ScreenKey,
        down: bool,
    ) -> Option<Option<ScreenKey>> {
        let opened: Vec<_> = self
            .model
            .as_ref()?
            .opened()
            .into_iter()
            .filter(|entry| entry.key().source_id() == screen.source_id())
            .map(|entry| entry.key().clone())
            .collect();
        let index = opened.iter().position(|key| key == screen)?;
        if down {
            (index + 1 < opened.len()).then(|| opened.get(index + 2).cloned())
        } else {
            index
                .checked_sub(1)
                .map(|previous| Some(opened[previous].clone()))
        }
    }

    pub(super) fn show_handoff_notice(&mut self, message: String, cx: &mut Context<Self>) {
        // Unlike the connection status, a result should survive incoming
        // Screen snapshots while a command is producing output.
        self.handoff_notice = Some((message, Instant::now() + Duration::from_secs(8)));
        cx.notify();
    }

    fn held_desktop_id(&self, key: &ScreenKey) -> Option<&str> {
        let state = self.handoff.as_ref()?;
        let model = self.model.as_ref()?;
        if state.owner() != model.lifecycle_token()
            || model.holder(key) != Some(model.window())
            || state.pending() == Some(key)
            || state.kept(key) != Some(true)
        {
            return None;
        }
        state.desktop_id()
    }

    fn handoff_menu_entry(&self, model: &WindowWorkspace, key: &ScreenKey) -> MenuEntry {
        let Some(action) = self
            .handoff
            .as_ref()
            .and_then(|state| state.action(model, key))
        else {
            let detail = match &self.handoff {
                None => "Waiting for the local helper",
                Some(state) if state.pending().is_some() => "A Screen handoff is pending",
                Some(state) if state.desktop_id().is_none() => {
                    "Cannot read helper status. Retrying…"
                }
                Some(_) => "Requires a local Screen with a terminal",
            };
            return MenuEntry::new("handoff-unavailable", "Handoff unavailable", |_, _, _| {})
                .detail(detail)
                .enabled(false);
        };
        if action.keep() {
            MenuEntry::new(
                "handoff-keep",
                "Keep Running After Quit",
                move |this, _, cx| this.submit_handoff(action.clone(), cx),
            )
            .detail("Reopen Splitty to return to these live terminals")
        } else {
            MenuEntry::new("handoff-take", "End on Quit…", move |this, window, cx| {
                this.confirm_handoff_take(action.clone(), window, cx)
            })
            .detail("End its terminals when Splitty quits")
        }
    }

    fn confirm_handoff_take(
        &mut self,
        action: HandoffAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        prompt::set_theme(&self.appearance, cx);
        let answer = window.prompt(
            PromptLevel::Warning,
            "Stop keeping this Screen after quit?",
            Some("Its terminals stay open now and will end when you quit Splitty."),
            &["Cancel", "End on Quit"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let confirmed = answer.await.ok() == Some(1);
            let _ = this.update_in(cx, |this, window, cx| {
                if confirmed {
                    this.submit_handoff(action, cx);
                }
                this.focus_current(window, cx);
            });
        })
        .detach();
    }

    fn submit_handoff(&mut self, action: HandoffAction, cx: &mut Context<Self>) {
        let current = self
            .handoff
            .as_ref()
            .zip(self.model.as_ref())
            .filter(|_| self.pending_close.is_none() && cx.try_global::<HandoffDesktop>().is_some())
            .filter(|(state, model)| {
                state.action(model, action.screen()).as_ref() == Some(&action)
            });
        if let Some((state, _)) = current {
            self.send_captured(state.owner(), Command::Handoff(action), cx);
        } else {
            self.show_handoff_notice(
                "Screen or handoff state changed. Reopen its menu.".into(),
                cx,
            );
        }
    }

    /// A Screen's commands, the same from its row and its More button.
    fn screen_menu_entries(&self, key: &ScreenKey, cx: &App) -> Vec<MenuEntry> {
        let Some(model) = self.model.as_ref() else {
            return Vec::new();
        };
        let owner = model.lifecycle_token();
        let remote = key.source_id() != model.local_source().source_id();
        let source = model.source(key.source_id());
        let mut entries = Vec::new();
        if let Some(rename) = source
            .filter(|source| source.validate_screen_rename(key.screen_id()).is_ok())
            .map(SourceWorkspace::source_token)
        {
            let screen = key.clone();
            entries.push(MenuEntry::new(
                "rename",
                "Rename Screen…",
                move |this, window, cx| {
                    this.start_captured_rename(owner, rename, &screen, window, cx)
                },
            ));
        }
        for (id, label, down) in [
            ("move-up", "Move Up", false),
            ("move-down", "Move Down", true),
        ] {
            let before = self.screen_menu_before(key, down);
            let enabled = before
                .as_ref()
                .is_some_and(|before| self.can_place_screen(owner, key, before.as_ref()));
            let screen = key.clone();
            entries.push(
                MenuEntry::new(id, label, move |this, _, cx| {
                    if let Some(before) = before.clone() {
                        this.place_screen(owner, screen.clone(), before, cx);
                    }
                })
                .enabled(enabled),
            );
        }
        // The windows of the application hand Screens to each other.
        if crate::windows::Windows::serving(cx) && !crate::device::remote_only(cx) {
            let screen = key.clone();
            entries.push(
                MenuEntry::new(
                    "move-to-new-window",
                    "Move to New Window",
                    move |this, _, cx| this.move_screen_to_new_window(screen.clone(), cx),
                )
                .separated(),
            );
            for (index, (target, title)) in crate::windows::Windows::others(self.window_id, cx)
                .into_iter()
                .enumerate()
            {
                let screen = key.clone();
                entries.push(MenuEntry::new(
                    format!("move-to-window-{index}"),
                    format!("Move to Window \u{201c}{title}\u{201d}"),
                    move |this, _, cx| this.move_screen_to_window(screen.clone(), target, cx),
                ));
            }
        }
        if !remote && cx.try_global::<HandoffDesktop>().is_some() {
            entries.push(self.handoff_menu_entry(model, key).separated());
            if let Some(id) = self.held_desktop_id(key).map(str::to_owned) {
                let screen = key.clone();
                entries.push(MenuEntry::new(
                    "handoff-copy-id",
                    "Copy Desktop ID",
                    move |this, _, cx| {
                        if this.held_desktop_id(&screen) == Some(id.as_str()) {
                            cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
                            this.show_handoff_notice("Desktop ID copied.".into(), cx);
                        }
                    },
                ));
            }
        }
        let screen = key.clone();
        let close = MenuEntry::new(
            "close",
            if remote {
                "Detach from This Window"
            } else {
                "Close Screen"
            },
            move |this, window, cx| this.request_close_screen(screen.clone(), window, cx),
        )
        .separated();
        entries.push(if remote {
            close.detail("Keeps running on the host")
        } else {
            close
        });
        if remote {
            let ready = model.opened().iter().any(|entry| {
                entry.key() == key
                    && entry.state() == splitty_client_core::workspace::OpenedScreenState::Ready
            });
            let token = model.execution_token(key.source_id()).filter(|_| ready);
            let screen = key.clone();
            entries.push(
                MenuEntry::new(
                    "terminate",
                    "Terminate Screen…",
                    move |this, window, cx| {
                        if let Some(token) = token {
                            this.request_terminate_screen(token, screen.clone(), window, cx);
                        }
                    },
                )
                .detail("Ends its terminals on the host")
                .danger()
                .enabled(token.is_some()),
            );
        }
        entries
    }

    pub(super) fn open_screen_menu(
        &mut self,
        key: &ScreenKey,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .model
            .as_ref()
            .is_some_and(|model| model.opened().iter().any(|entry| entry.key() == key))
        {
            return;
        }
        let entries = self.screen_menu_entries(key, cx);
        self.open_drawer_popover(
            PopoverKind::Actions(entries),
            PopoverAnchor::Pointer(position),
            Some(key.clone()),
            window,
            cx,
        );
        if cx.try_global::<HandoffDesktop>().is_some()
            && self
                .lifecycle_token()
                .is_some_and(|owner| owner.source_id() == key.source_id())
        {
            self.tag_drawer_popover("handoff-screen");
        }
    }

    fn can_place_screen(
        &self,
        owner: SourceToken,
        screen: &ScreenKey,
        before: Option<&ScreenKey>,
    ) -> bool {
        self.model.as_ref().is_some_and(|model| {
            model.can_move_screen(screen)
                && matches!(model.validate_screen_move(owner, screen, before), Ok(true))
        })
    }

    /// Submits one relative placement; returns whether it was admitted.
    pub(super) fn place_screen(
        &mut self,
        owner: SourceToken,
        screen: ScreenKey,
        before: Option<ScreenKey>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.lifecycle_token() != Some(owner)
            || !self.can_place_screen(owner, &screen, before.as_ref())
        {
            return false;
        }
        self.send_captured(owner, Command::MoveScreen { screen, before }, cx);
        true
    }

    fn set_drawer_overlay(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.drawer_visible || self.drawer_overlay_open == open {
            return;
        }
        self.drawer_overlay_open = open;
        self.drawer_keyboard_reveal = false;
        self.wheel_navigation.reset();
        cx.notify();
    }

    pub(super) fn toggle_drawer_overlay(&mut self, cx: &mut Context<Self>) {
        if self.drawer_visible {
            return;
        }
        self.drawer_edge_task = None;
        self.set_drawer_overlay(!self.drawer_overlay_open, cx);
    }

    pub(super) fn open_drawer_overlay(&mut self, cx: &mut Context<Self>) {
        self.drawer_edge_task = None;
        self.set_drawer_overlay(true, cx);
    }

    pub(super) fn close_drawer_overlay(&mut self, cx: &mut Context<Self>) {
        self.drawer_edge_task = None;
        self.set_drawer_overlay(false, cx);
    }

    pub(super) fn drawer_edge_hover(
        &mut self,
        event: &MouseMoveEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let inset = workspace_left_inset(window);
        let position = point(event.position.x - inset, event.position.y);
        let eligible = !self.drawer_visible
            && !self.drawer_overlay_open
            && self.drawer_edge_reveal
            && !event.dragging()
            && !GlobalState::is_in_deferred_context(cx)
            && edge_motion(self.drawer_edge_last, now, position);
        self.drawer_edge_last = Some((position, now));
        if !eligible {
            self.drawer_edge_task = None;
            return;
        }
        if self.drawer_edge_task.is_some() {
            return;
        }
        let owner = self.lifecycle_token();
        self.drawer_edge_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(EDGE_DWELL).await;
            let _ = this.update(cx, |this, cx| {
                if this.lifecycle_token() == owner
                    && !this.drawer_visible
                    && !this.drawer_overlay_open
                    && this.drawer_edge_reveal
                    && this
                        .drawer_edge_last
                        .is_some_and(|(point, _)| (0. ..=EDGE_WIDTH).contains(&f32::from(point.x)))
                    && !GlobalState::is_in_deferred_context(cx)
                {
                    this.set_drawer_overlay(true, cx);
                }
                this.drawer_edge_task = None;
            });
        }));
    }

    /// `.drawer-nav-item`: one destination of the Drawer's bottom navigation,
    /// with its look for `active`; the caller adds identity and actions.
    pub(super) fn drawer_nav_item(
        &self,
        id: impl Into<ElementId>,
        NavItem {
            icon,
            label,
            shortcut,
            active,
        }: NavItem,
        window: &Window,
        cx: &App,
    ) -> Button {
        let icon = Icon::new(icon).size(chrome_rems(NAV_ICON));
        self.drawer_nav_row(id, icon, label, shortcut, active, window, cx)
    }

    /// The same with a sign of its own in place of the icon.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn drawer_nav_row(
        &self,
        id: impl Into<ElementId>,
        sign: impl IntoElement,
        label: &'static str,
        shortcut: Option<SharedString>,
        active: bool,
        window: &Window,
        cx: &App,
    ) -> Button {
        drawer_control_on(
            id,
            rgb(if active {
                self.appearance.active_text
            } else {
                self.appearance.secondary
            })
            .into(),
            if active {
                self.appearance.active_text
            } else {
                self.appearance.text
            },
            self.appearance.corner(NAV_ITEM_RADIUS),
            &self.appearance,
            window,
            cx,
        )
        .when(active, |item| {
            item.bg(self.appearance.active_bg())
                .when_some(self.appearance.card_border_rgba(), |item, rim| {
                    item.border_1().border_color(rim)
                })
        })
        .small()
        .w_full()
        .h(chrome_rems(NAV_ITEM_HEIGHT))
        .px(chrome_rems(NAV_ITEM_PADDING_X))
        .child(
            div()
                .when(cfg!(all(test, feature = "ui-test-support")), |row| {
                    let text = if active {
                        self.appearance.active_text
                    } else {
                        self.appearance.secondary
                    };
                    row.debug_selector(move || format!("drawer-nav-{label}-{text:06x}"))
                })
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(chrome_rems(NAV_ITEM_GAP))
                .text_size(chrome_rems(SIDEBAR_TEXT))
                .font_weight(FontWeight::MEDIUM)
                .child(
                    div()
                        .w(chrome_rems(NAV_ICON))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .opacity(if active { 1. } else { NAV_ICON_OPACITY })
                        .child(sign),
                )
                .child(label)
                .when_some(shortcut, |row, shortcut| {
                    row.child(
                        div()
                            .ml_auto()
                            .flex_none()
                            .font(font(self.ui_family.clone()))
                            .text_size(chrome_rems(NAV_SHORTCUT_TEXT))
                            .text_color(rgb(if active {
                                self.appearance.on_active(self.appearance.muted)
                            } else {
                                self.appearance.muted
                            }))
                            .child(shortcut),
                    )
                }),
        )
    }

    fn render_local_group(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let owner = self.lifecycle_token();
        div()
            .flex()
            .items_center()
            .gap_2()
            .px(chrome_rems(CARD_INSET + 4.))
            .h(chrome_rems(34.))
            .text_size(chrome_rems(SIDEBAR_TEXT))
            .text_color(rgb(self.appearance.secondary))
            .child(Icon::new(IconName::Monitor).size(chrome_rems(14.)))
            .child(div().flex_1().child("This computer"))
            .child(raised_control(
                &self.appearance,
                26.,
                drawer_control(
                    "drawer-create",
                    rgb(self.appearance.secondary).into(),
                    self.appearance.corner(CARD_RADIUS),
                    &self.appearance,
                    window,
                    cx,
                )
                .debug_selector(|| "drawer-create".into())
                .small()
                .w(chrome_rems(26.))
                .h(chrome_rems(26.))
                .icon(Icon::new(IconName::Plus).size(chrome_rems(14.)))
                .tooltip("New screen on this computer")
                .accessibility_label("Create local Screen")
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.lifecycle_token() == owner {
                        this.create_screen(window, cx);
                    }
                })),
            ))
            .into_any_element()
    }

    pub(super) fn render_drawer(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let owner = self.lifecycle_token();
        let pin_label = match self.drawer_pending {
            Some(pending) if pending.desired => "Pinning drawer…",
            Some(_) => "Unpinning drawer…",
            None if self.drawer_visible => "Unpin drawer",
            None => "Pin drawer",
        };
        let muted: Hsla = rgb(self.appearance.muted).into();
        let mono = terminal::terminal_family(cx);
        let mut list = div()
            .id("drawer-screen-list")
            .flex_shrink_1()
            .min_h_0()
            // The wheel reaches it through `drawer_wheel`, from anywhere over
            // the Drawer.
            .overflow_hidden()
            .track_scroll(&self.drawer_scroll)
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<ScreenDrag>, _, cx| {
                    this.track_screen_drag(event, cx);
                }),
            )
            .on_drag_move(cx.listener(
                |this, event: &DragMoveEvent<super::host_drag::HostDrag>, _, cx| {
                    this.track_host_drag(event, cx)
                },
            ))
            .pt(chrome_rems(LIST_PADDING_TOP))
            .pb(chrome_rems(LIST_PADDING_BOTTOM));
        let mut notices = Vec::<ScreenNotice>::new();
        if let Some(window_model) = &self.model {
            // Per host target: its known ports and how many are forwarded.
            let mut port_counts = HashMap::<String, (usize, usize)>::new();
            for row in self.ports.rows(Some(window_model)) {
                let counts = port_counts
                    .entry(row.key().target().to_owned())
                    .or_default();
                counts.0 += 1;
                counts.1 += usize::from(row.state() == ForwardState::Up);
            }
            let shown = window_model.shown_key();
            let opened = window_model.opened();
            let local = window_model.local_source().source_id();
            let mut group = Some(local);
            let mut group_header = if crate::device::remote_only(cx) {
                div().into_any_element()
            } else {
                self.render_local_group(window, cx)
            };
            let mut group_rows = div()
                .id(SharedString::from(format!("drawer-group-screens-{local}")))
                .debug_selector(move || format!("drawer-group-screens-{local}"))
                .relative()
                .flex()
                .flex_col()
                .overflow_hidden();
            let mut remote_groups = div()
                .id("drawer-remote-groups")
                .relative()
                .flex()
                .flex_col()
                .overflow_hidden();
            for (index, entry) in opened.iter().enumerate() {
                let key = entry.key().clone();
                let remote = key.source_id() != window_model.local_source().source_id();
                let rename_source = window_model
                    .source(key.source_id())
                    .map(SourceWorkspace::source_token);
                if group != Some(key.source_id()) {
                    if let Some(previous) = group {
                        let block = self.render_drawer_group(
                            previous,
                            group_header,
                            group_rows,
                            window,
                            cx,
                        );
                        if previous == local {
                            list = list.child(block);
                        } else {
                            remote_groups = remote_groups.child(block);
                        }
                    }
                    group = Some(key.source_id());
                    let source = key.source_id();
                    group_rows = div()
                        .id(SharedString::from(format!("drawer-group-screens-{source}")))
                        .debug_selector(move || format!("drawer-group-screens-{source}"))
                        .relative()
                        .flex()
                        .flex_col()
                        .overflow_hidden();
                    group_header = div().into_any_element();
                    if remote {
                        let title = window_model
                            .source_target(key.source_id())
                            .map(|target| {
                                owner
                                    .and_then(|owner| self.hosts.accepted_alias(owner, target))
                                    .unwrap_or_else(|| match target.rsplit_once('@') {
                                        Some((user, host)) if !user.is_empty() => host,
                                        _ => target,
                                    })
                            })
                            .map(super::hosts::display)
                            .unwrap_or_else(|| "Host".into());
                        if let Some(group) =
                            super::hosts::HostGroupTarget::capture(window_model, key.source_id())
                        {
                            let counts =
                                port_counts.get(group.target()).copied().unwrap_or_default();
                            group_header =
                                self.render_drawer_host(group, title, counts, window, cx);
                        }
                    }
                }
                let active = shown.as_ref() == Some(&key);
                // The selected card's text and icons read on `active`.
                let on_card = |color: u32| {
                    if active {
                        self.appearance.on_active(color)
                    } else {
                        color
                    }
                };
                let card_text = if active {
                    self.appearance.active_text
                } else {
                    self.appearance.text
                };
                let card_muted: Hsla = rgb(on_card(self.appearance.muted)).into();
                let mark_color = |severity, cx: &App| {
                    let color = super::unread::severity_color(severity, cx);
                    if active {
                        self.appearance.mark_on_active(color)
                    } else {
                        color
                    }
                };
                let unreachable = remote
                    && self
                        .host_indicator(window_model, key.source_id())
                        .unreachable();
                let editing = self
                    .rename
                    .as_ref()
                    .is_some_and(|editor| editor.screen == key);
                // GPUI reports no hover while a drag is active; the pressed row
                // keeps its hover look, as the web drawer's dragged row stays
                // under the pointer.
                let held = self
                    .drawer_drag
                    .as_ref()
                    .is_some_and(|session| session.holds(&key));
                let actions_visible = (self.drawer_hovered.as_ref() == Some(&key)
                    || self.drawer_screen_menu.as_ref() == Some(&key)
                    || held)
                    && !editing;
                let hover_transition =
                    Transition::new(Duration::from_millis(80)).easing(Easing::Ease);
                // Never a label by position: it could repeat a real Screen's
                // name (`mux-protocol`, Server-Chosen Screen Names).
                let label = entry.name().map(super::hosts::display).unwrap_or_else(|| {
                    if !remote {
                        let creating = window_model
                            .source(key.source_id())
                            .is_some_and(|source| source.is_creating(key.screen_id()));
                        return if creating {
                            "Creating Screen…".into()
                        } else {
                            "Unnamed Screen".into()
                        };
                    }
                    match window_model
                        .source(key.source_id())
                        .and_then(SourceWorkspace::remote_screen_creation)
                        .filter(|creation| creation.screen_id() == key.screen_id())
                        .map(|creation| creation.status())
                    {
                        Some(splitty_client_core::workspace::RemoteScreenCreateStatus::Pending) => {
                            "Creating Screen…".into()
                        }
                        Some(
                            splitty_client_core::workspace::RemoteScreenCreateStatus::Uncertain,
                        ) => "Unconfirmed Screen".into(),
                        _ => "Unnamed Screen".into(),
                    }
                });
                let unread_summary = self.screen_unread_summary(&key);
                let state = match entry.state() {
                    splitty_client_core::workspace::OpenedScreenState::Ready => self
                        .handoff
                        .as_ref()
                        .filter(|status| {
                            !remote && status.owner() == window_model.lifecycle_token()
                        })
                        .and_then(|status| {
                            if status.pending() == Some(&key) {
                                Some("Updating…")
                            } else {
                                (status.kept(&key) == Some(true)).then_some("Kept")
                            }
                        }),
                    splitty_client_core::workspace::OpenedScreenState::Loading => Some("Loading"),
                    splitty_client_core::workspace::OpenedScreenState::Missing => Some("Missing"),
                    // The caption of its host says so for all of its Screens.
                    splitty_client_core::workspace::OpenedScreenState::Reconnecting
                    | splitty_client_core::workspace::OpenedScreenState::Offline => None,
                };
                let screen_snapshot = window_model
                    .source(key.source_id())
                    .and_then(|source| source.screen(key.screen_id()))
                    .and_then(ScreenModel::snapshot);
                let can_collapse = screen_snapshot.is_some_and(|screen| {
                    drawer_pane_groups(screen)
                        .iter()
                        .map(Vec::len)
                        .sum::<usize>()
                        > 1
                });
                // The row actions are 24 px buttons 1 px apart: close or
                // detach, a remote Screen's more menu and, with several
                // panes, the collapse toggle. Their lane stays reserved while
                // they are hidden, so hovering never moves the name's
                // rename/select target.
                let actions = if editing {
                    0
                } else {
                    1 + usize::from(remote) + usize::from(can_collapse)
                };
                let action_lane = if actions == 0 {
                    0.
                } else {
                    actions as f32 * ICON_BUTTON + (actions - 1) as f32 * ACTION_GAP + ROW_GAP
                };
                let label_color = if active || actions_visible {
                    card_text
                } else {
                    on_card(self.appearance.secondary)
                };
                let is_folded = self.drawer_collapsed.contains(&key);
                let mark = self.render_assistant_row(&Target::Screen(key.clone()), is_folded, cx);
                let mut row = div()
                    .id(SharedString::from(format!("drawer-screen-{key}")))
                    .children(mark)
                    .when(cfg!(all(test, feature = "ui-test-support")), |row| {
                        let key = key.clone();
                        row.debug_selector(move || {
                            format!("drawer-screen-text-{key}-{label_color:06x}")
                        })
                    })
                    .flex()
                    .relative()
                    .items_center()
                    .min_w_0()
                    .h(chrome_rems(ROW_HEIGHT))
                    .pl(chrome_rems(ROW_PADDING_LEFT))
                    .pr(chrome_rems(ROW_PADDING_RIGHT + action_lane))
                    .gap(chrome_rems(ROW_GAP))
                    .when(!editing, |row| {
                        let menu_key = key.clone();
                        row.on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                if this.lifecycle_token() == owner
                                    && !GlobalState::is_in_deferred_context(cx)
                                {
                                    this.open_screen_menu(&menu_key, event.position, window, cx);
                                }
                            }),
                        )
                    })
                    .when(!editing, |row| {
                        let select = key.clone();
                        let rename_on_click = key.clone();
                        let weak = cx.entity().downgrade();
                        row.cursor_pointer().on_click(move |event, window, cx| {
                            cx.stop_propagation();
                            let _ = weak.update(cx, |this, cx| {
                                if this.lifecycle_token() == owner
                                    && !GlobalState::is_in_deferred_context(cx)
                                {
                                    if event.click_count() == 2 {
                                        if let (Some(owner), Some(source)) = (owner, rename_source)
                                        {
                                            this.start_captured_rename(
                                                owner,
                                                source,
                                                &rename_on_click,
                                                window,
                                                cx,
                                            );
                                        }
                                    } else if event.standard_click() {
                                        this.click_screen(select.clone(), event, window, cx);
                                        this.focus_current(window, cx);
                                    }
                                }
                            });
                        })
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("drawer-index-{key}")))
                            .when(cfg!(all(test, feature = "ui-test-support")), |index| {
                                index.debug_selector(|| format!("drawer-index-{key}"))
                            })
                            .w(chrome_rems(INDEX_WIDTH))
                            .flex_none()
                            .text_size(chrome_rems(INDEX_TEXT))
                            .font_weight(FontWeight::MEDIUM)
                            .font(font(mono.clone()))
                            .text_align(TextAlign::Right)
                            .text_color(if active {
                                rgb(on_card(self.appearance.accent))
                            } else {
                                card_muted.into()
                            })
                            .child(format!("{}", index + 1)),
                    );
                let mut row_actions = div()
                    .id(SharedString::from(format!("drawer-row-actions-{key}")))
                    .absolute()
                    .right(chrome_rems(ROW_PADDING_RIGHT))
                    .top_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(chrome_rems(ACTION_GAP))
                    .on_click(|_, _, cx| cx.stop_propagation());
                if editing {
                    if let Some(editor) = &self.rename {
                        row = row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .py(chrome_rems(RENAME_PADDING[0]))
                                .px(chrome_rems(RENAME_PADDING[1]))
                                .edged_sides(
                                    &self.appearance,
                                    Relief::Sunken,
                                    Sides::ALL,
                                    self.appearance.accent,
                                )
                                .rounded(chrome_rems(self.appearance.corner(RENAME_RADIUS)))
                                .bg(self
                                    .appearance
                                    .field_bg()
                                    .unwrap_or_else(|| self.appearance.surface_bg()))
                                .text_color(rgb(self.appearance.text))
                                .text_size(chrome_rems(SIDEBAR_TEXT))
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(relative(1.2))
                                .child(Input::new(&editor.input)),
                        );
                    }
                } else {
                    let select = key.clone();
                    let weak = cx.entity().downgrade();
                    let rename_on_click = key.clone();
                    let rename_on_key = key.clone();
                    let key_weak = cx.entity().downgrade();
                    let keyboard_row = match &self.drawer_focus_row {
                        Some(row) => *row == key,
                        None => active,
                    };
                    let select_button =
                        Button::new(SharedString::from(format!("drawer-select-{key}")))
                            .when(keyboard_row, |button| {
                                button.track_focus(&self.drawer_focus)
                            })
                            .accessibility_label(match &unread_summary {
                                Some(summary) => format!("Select {label}, {summary}"),
                                None => format!("Select {label}"),
                            })
                            .when(cfg!(all(test, feature = "ui-test-support")), |button| {
                                button.debug_selector(|| format!("drawer-select-{key}"))
                            })
                            .text()
                            .compact()
                            .small()
                            .flex_1()
                            .min_w_0()
                            .justify_start()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .font(font(self.ui_family.clone()))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(chrome_rems(SIDEBAR_TEXT))
                            .tooltip(label.clone())
                            .child(
                                div()
                                    .when(cfg!(all(test, feature = "ui-test-support")), |view| {
                                        view.debug_selector(|| {
                                            format!("drawer-screen-label-{key}-{label}")
                                        })
                                    })
                                    .w_full()
                                    .min_w_0()
                                    // Kit sizes button content itself; the
                                    // label restates the Drawer's size.
                                    .font(font(self.ui_family.clone()))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(chrome_rems(SIDEBAR_TEXT))
                                    .text_color(transition::<Hsla>(
                                        format!("drawer-screen-text-{key}"),
                                        rgb(label_color).into(),
                                        hover_transition.clone(),
                                        window,
                                        cx,
                                    ))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(label.clone()),
                            )
                            .on_key_down(move |event, window, cx| {
                                let plain = event.keystroke.modifiers == Modifiers::default();
                                if plain
                                    && matches!(
                                        event.keystroke.key.as_str(),
                                        "up" | "down" | "escape"
                                    )
                                {
                                    let key = event.keystroke.key.clone();
                                    let handled = key_weak
                                        .update(cx, |this, cx| {
                                            this.drawer_row_key(&rename_on_key, &key, window, cx)
                                        })
                                        .unwrap_or(false);
                                    if handled {
                                        cx.stop_propagation();
                                        window.prevent_default();
                                    }
                                    return;
                                }
                                if event.keystroke.key == "f2" && plain {
                                    cx.stop_propagation();
                                    window.prevent_default();
                                    if let (Some(owner), Some(source)) = (owner, rename_source) {
                                        let _ = key_weak.update(cx, |this, cx| {
                                            this.start_captured_rename(
                                                owner,
                                                source,
                                                &rename_on_key,
                                                window,
                                                cx,
                                            );
                                        });
                                    }
                                }
                            })
                            .on_click(move |event, window, cx| {
                                cx.stop_propagation();
                                let _ = weak.update(cx, |this, cx| {
                                    if this.lifecycle_token() == owner
                                        && !GlobalState::is_in_deferred_context(cx)
                                    {
                                        if event.click_count() == 2 {
                                            if let (Some(owner), Some(source)) =
                                                (owner, rename_source)
                                            {
                                                this.start_captured_rename(
                                                    owner,
                                                    source,
                                                    &rename_on_click,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        } else if event.standard_click() {
                                            this.click_screen(select.clone(), event, window, cx);
                                            this.leave_drawer_focus(window, cx);
                                        }
                                    }
                                });
                            });
                    row = row.child(div().flex_1().min_w_0().child(select_button));
                }
                // Rows in sight say themselves what is unread. One dot on the
                // Screen stands for them while they are folded away.
                let rows_hidden = screen_snapshot.is_none() || self.drawer_collapsed.contains(&key);
                let new_document = window_model
                    .source(key.source_id())
                    .zip(screen_snapshot)
                    .is_some_and(|(source, screen)| {
                        let mut panes = screen.panes.iter();
                        panes.any(|(id, _)| source.document_waits(id.as_str()))
                    });
                let unread = self
                    .notifications
                    .screen_severity(&key)
                    .or(new_document.then_some(Severity::Info));
                let blocked = self.screen_blocked(&key);
                notices.push((
                    key.clone(),
                    blocked
                        .then_some(Notice::Blocked)
                        .or(unread.map(Notice::Unread)),
                ));
                if blocked {
                    row = row.child(self.render_blocked_mark(format!("drawer-blocked-{key}"), cx));
                } else if let Some(severity) = unread.filter(|_| rows_hidden) {
                    row = row.child(program_status::render_dot(
                        format!("drawer-unread-{key}"),
                        mark_color(severity, cx),
                        unread_summary.unwrap_or_else(|| program_status::NEW_DOCUMENT.into()),
                    ));
                }
                if let Some(state) = state {
                    row = row.child(
                        div()
                            .when(cfg!(all(test, feature = "ui-test-support")), |label| {
                                label.debug_selector(|| format!("drawer-state-{key}-{state}"))
                            })
                            .flex_none()
                            .text_size(chrome_rems(NOTE_TEXT))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(card_muted)
                            .when(state == "Kept", |badge| {
                                badge
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(Icon::new(IconName::Pin).size(chrome_rems(12.)))
                            })
                            .child(state),
                    );
                }
                if actions_visible && can_collapse {
                    let collapsed = self.drawer_collapsed.contains(&key);
                    let collapse_key = key.clone();
                    let weak = cx.entity().downgrade();
                    row_actions = row_actions.child(
                        drawer_control_on(
                            SharedString::from(format!("drawer-collapse-{key}")),
                            card_muted,
                            card_text,
                            self.appearance.corner(ICON_BUTTON_RADIUS),
                            &self.appearance,
                            window,
                            cx,
                        )
                        .accessibility_label(if collapsed {
                            format!("Show panes in {label}")
                        } else {
                            format!("Hide panes in {label}")
                        })
                        .when(cfg!(all(test, feature = "ui-test-support")), |button| {
                            button.debug_selector(|| format!("drawer-collapse-{key}"))
                        })
                        .xsmall()
                        .w(chrome_rems(ICON_BUTTON))
                        .h(chrome_rems(ICON_BUTTON))
                        .icon(Icon::new(if collapsed {
                            IconName::ChevronRight
                        } else {
                            IconName::ChevronDown
                        }))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            let _ = weak.update(cx, |this, cx| {
                                if this.lifecycle_token() != owner {
                                    return;
                                }
                                if !this.drawer_collapsed.insert(collapse_key.clone()) {
                                    this.drawer_collapsed.remove(&collapse_key);
                                } else {
                                    if this
                                        .drawer_pane_hovered
                                        .as_ref()
                                        .is_some_and(|(screen, _)| screen == &collapse_key)
                                    {
                                        this.drawer_pane_hovered = None;
                                    }
                                    if this.destination == Destination::Screens {
                                        this.focus_current(window, cx);
                                    }
                                }
                                cx.notify();
                            });
                        }),
                    );
                }
                if actions_visible && remote {
                    let menu_key = key.clone();
                    let menu_open = self.drawer_popover_screen() == Some(&key);
                    row_actions = row_actions.child(
                        drawer_control_on(
                            SharedString::from(format!("drawer-more-{key}")),
                            card_muted,
                            card_text,
                            self.appearance.corner(ICON_BUTTON_RADIUS),
                            &self.appearance,
                            window,
                            cx,
                        )
                        .accessibility_label(format!("More actions for {label}"))
                        .when(cfg!(all(test, feature = "ui-test-support")), |button| {
                            button.debug_selector(|| format!("drawer-more-{key}"))
                        })
                        .icon(Icon::new(IconName::Ellipsis))
                        .xsmall()
                        .w(chrome_rems(ICON_BUTTON))
                        .h(chrome_rems(ICON_BUTTON))
                        .selected(menu_open)
                        .when(menu_open, |button| {
                            button.bg(rgba(self.appearance.hover_overlay))
                        })
                        .on_click(cx.listener(
                            move |this, event: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                if this.lifecycle_token() == owner {
                                    this.open_screen_menu(&menu_key, event.position(), window, cx);
                                }
                            },
                        )),
                    );
                }
                if actions_visible {
                    let close = key.clone();
                    let weak = cx.entity().downgrade();
                    let close_tooltip = if remote {
                        "Detach screen: keeps running on the host"
                    } else {
                        "Close screen"
                    };
                    row_actions = row_actions.child(
                        drawer_control_on(
                            SharedString::from(format!("drawer-close-{key}")),
                            card_muted,
                            card_text,
                            self.appearance.corner(ICON_BUTTON_RADIUS),
                            &self.appearance,
                            window,
                            cx,
                        )
                        .accessibility_label(if remote {
                            format!("Detach {label}: keeps running on the host")
                        } else {
                            format!("Close {label}")
                        })
                        .xsmall()
                        .w(chrome_rems(ICON_BUTTON))
                        .h(chrome_rems(ICON_BUTTON))
                        .tooltip(close_tooltip)
                        .icon(Icon::new(if remote {
                            IconName::Unplug
                        } else {
                            IconName::X
                        }))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            let _ = weak.update(cx, |this, cx| {
                                if this.lifecycle_token() == owner
                                    && this.model.as_ref().is_some_and(|model| {
                                        model.opened().iter().any(|entry| entry.key() == &close)
                                    })
                                {
                                    this.request_close_screen(close.clone(), window, cx);
                                }
                            });
                        }),
                    );
                }
                if actions_visible {
                    row = row.child(row_actions);
                }
                // Keep inactive cards transparent so a translucent Drawer never
                // double-composites; share hover's hue/lightness so transitions
                // fade smoothly in alpha.
                let hover_bg: Hsla = self.appearance.hover_bg().into();
                let block_background: Hsla = if active {
                    self.appearance.active_bg().into()
                } else if actions_visible {
                    hover_bg
                } else {
                    Hsla { a: 0., ..hover_bg }
                };
                let block_background = transition(
                    format!("drawer-screen-background-{key}"),
                    block_background,
                    hover_transition.clone(),
                    window,
                    cx,
                );
                // The row's part in a Screen drag: the lifted row follows the
                // pointer, the rows it passes make room, and a cancel or a
                // landed drop returns everything to its slot at once.
                let motion = self
                    .drawer_drag
                    .as_ref()
                    .map(|session| session.motion(&key))
                    .unwrap_or_default();
                let offset = transition(
                    format!("drawer-drag-offset-{key}"),
                    motion.offset,
                    if motion.animate {
                        screen_drag::screen_shift_transition()
                    } else {
                        Transition::new(Duration::ZERO)
                    },
                    window,
                    cx,
                );
                let opacity = transition(
                    format!("drawer-drag-opacity-{key}"),
                    if motion.lifted {
                        screen_drag::SCREEN_DRAG_OPACITY
                    } else {
                        1.
                    },
                    screen_drag::screen_lift_transition(),
                    window,
                    cx,
                );
                let opacity = if unreachable && !active {
                    opacity * UNREACHABLE_OPACITY
                } else {
                    opacity
                };
                let measured = self.drawer_row_slots.clone();
                let measured_scroll = self.drawer_scroll.clone();
                let measured_key = key.clone();
                let drag_owner = owner.filter(|_| window_model.can_move_screen(&key) && !editing);
                let mut block = div()
                    .id(SharedString::from(format!("drawer-block-{key}")))
                    .when(cfg!(all(test, feature = "ui-test-support")), |block| {
                        block.debug_selector(|| format!("drawer-block-{key}"))
                    })
                    .mx(chrome_rems(CARD_INSET))
                    .mt(chrome_rems(CARD_GAP))
                    .relative()
                    .top(px(offset))
                    .when(opacity < 1., |block| block.opacity(opacity))
                    .child(FadingRow::behind(
                        div()
                            .size_full()
                            .rounded(chrome_rems(self.appearance.corner(CARD_RADIUS)))
                            .bg(block_background)
                            .when_some(
                                active.then(|| self.appearance.card_border_rgba()).flatten(),
                                |ground, rim| ground.border_1().border_color(rim),
                            ),
                        &self.drawer_scroll,
                    ))
                    .when(!editing, |block| {
                        let select = key.clone();
                        let rename_on_click = key.clone();
                        let weak = cx.entity().downgrade();
                        block.cursor_pointer().on_click(move |event, window, cx| {
                            cx.stop_propagation();
                            if !event.standard_click() {
                                return;
                            }
                            let _ = weak.update(cx, |this, cx| {
                                if this.lifecycle_token() == owner
                                    && !GlobalState::is_in_deferred_context(cx)
                                {
                                    if event.click_count() == 2 {
                                        if let (Some(owner), Some(source)) = (owner, rename_source)
                                        {
                                            this.start_captured_rename(
                                                owner,
                                                source,
                                                &rename_on_click,
                                                window,
                                                cx,
                                            );
                                        }
                                    } else {
                                        this.click_screen(select.clone(), event, window, cx);
                                        this.focus_current(window, cx);
                                    }
                                }
                            });
                        })
                    })
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                measured.borrow_mut().insert(
                                    measured_key,
                                    RowSlot {
                                        top: f32::from(bounds.top() - measured_scroll.offset().y)
                                            - offset,
                                        height: f32::from(bounds.size.height),
                                    },
                                );
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                    .when_some(drag_owner, |block, owner| {
                        let press_key = key.clone();
                        let weak = cx.entity().downgrade();
                        block
                            .capture_any_mouse_down(cx.listener(
                                move |this, event: &MouseDownEvent, _, _| {
                                    if event.button == MouseButton::Left {
                                        this.press_screen_row(&press_key, event.position);
                                    }
                                },
                            ))
                            .on_drag(
                                ScreenDrag {
                                    owner,
                                    screen: key.clone(),
                                    view: cx.entity().entity_id(),
                                },
                                move |drag, _, window, cx| {
                                    let position = window.mouse_position();
                                    let _ = weak.update(cx, |this, cx| {
                                        this.begin_screen_drag(drag.owner, &drag.screen, position);
                                        cx.notify();
                                    });
                                    cx.new(|_| ScreenDragPreview)
                                },
                            )
                    })
                    .on_hover({
                        let hover_key = key.clone();
                        cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered {
                                this.drawer_hovered = Some(hover_key.clone());
                                cx.notify();
                            } else if this.drawer_hovered.as_ref() == Some(&hover_key) {
                                this.drawer_hovered = None;
                                cx.notify();
                            }
                        })
                    })
                    .child(self.card_padding(&key, owner, editing, "top", CARD_PADDING_TOP, cx))
                    .child(FadingRow::new(row, &self.drawer_scroll));
                if let Some(screen) = screen_snapshot {
                    let groups = drawer_pane_groups(screen);
                    let pane_source = window_model.execution_token(key.source_id());
                    let collapsed = self.drawer_collapsed.contains(&key);
                    let pane_count = groups.iter().map(Vec::len).sum::<usize>();
                    let pane_height = transition(
                        format!("drawer-panes-height-{key}"),
                        if collapsed {
                            0.
                        } else {
                            PANE_HEIGHT * pane_count as f32
                        },
                        pane_list_transition(),
                        window,
                        cx,
                    );
                    let mut pane_list = div()
                        .id(SharedString::from(format!("drawer-panes-{key}")))
                        .when(cfg!(all(test, feature = "ui-test-support")), |list| {
                            list.debug_selector(|| format!("drawer-panes-{key}"))
                        })
                        .flex()
                        .flex_col()
                        .h(chrome_rems(pane_height))
                        .overflow_hidden();
                    let screen_model = window_model
                        .source(key.source_id())
                        .and_then(|source| source.screen(key.screen_id()));
                    for group in groups {
                        let mut group_view = div().relative().flex().flex_col().flex_none();
                        if let [first, _, ..] = group.as_slice() {
                            group_view = group_view.child(FadingRow::behind(
                                div()
                                    .when(cfg!(all(test, feature = "ui-test-support")), |rail| {
                                        rail.debug_selector(|| {
                                            format!("drawer-pane-rail-{key}-{first}")
                                        })
                                    })
                                    .absolute()
                                    .left(chrome_rems(STACK_RAIL_LEFT))
                                    .top(chrome_rems(STACK_RAIL_INSET))
                                    .bottom(chrome_rems(STACK_RAIL_INSET))
                                    .w(chrome_rems(STACK_RAIL_WIDTH))
                                    .rounded(chrome_rems(self.appearance.corner(STACK_RAIL_RADIUS)))
                                    // A border color disappears on the
                                    // selected card of some themes.
                                    .bg(card_muted.opacity(STACK_RAIL_OPACITY)),
                                &self.drawer_scroll,
                            ));
                        }
                        for pane_id in group {
                            let Some((_, pane)) =
                                screen.panes.iter().find(|(id, _)| id.as_str() == pane_id)
                            else {
                                continue;
                            };
                            let minimized =
                                screen_model.is_some_and(|model| model.is_minimized_tab(pane_id));
                            let pane_key = pane_id.to_owned();
                            let select_key = key.clone();
                            let weak = cx.entity().downgrade();
                            let hover_weak = cx.entity().downgrade();
                            let hover_screen = key.clone();
                            let hover_pane = pane_key.clone();
                            let pane_hovered = self
                                .drawer_pane_hovered
                                .as_ref()
                                .is_some_and(|(screen, pane)| screen == &key && pane == pane_id);
                            let title = pane.title.as_deref().unwrap_or("Terminal");
                            let page = window_model
                                .source(key.source_id())
                                .and_then(|source| self.page_title(&source.pane_key(pane_id), cx));
                            let title = page.unwrap_or_else(|| super::hosts::display(title));
                            let (leading_icon, pane_label) = split_title_icon(&title);
                            let unread_severity =
                                window_model.source(key.source_id()).and_then(|source| {
                                    self.notifications.severity(&source.pane_key(pane_id))
                                });
                            let new_document = window_model
                                .source(key.source_id())
                                .is_some_and(|source| source.document_waits(pane_id));
                            let is_viewer = pane.viewer.is_some();
                            let is_page = pane
                                .viewer
                                .as_ref()
                                .is_some_and(|viewer| viewer.source.page_address().is_some());
                            // "Running" as the web Drawer has it: the
                            // foreground process is not the session's own
                            // shell. The service derives `busy` from exactly
                            // that and clears it when the process exits.
                            let busy = pane
                                .session_id
                                .as_ref()
                                .and_then(|id| screen.sessions.get(id))
                                .is_some_and(|session| session.busy);
                            let agent = window_model
                                .source(key.source_id())
                                .and_then(|source| self.pane_agent(&source.pane_key(pane_id), cx));
                            let mark = self.pane_title_mark(
                                key.source_id(),
                                pane_id,
                                leading_icon,
                                agent.is_some(),
                            );
                            let agent = agent.map(|cli| {
                                let muted = self.appearance.muted;
                                program_status::SignColors::of_agent(cli, muted, cx)
                            });
                            let text = on_card(if is_viewer || (busy && !minimized) {
                                self.appearance.secondary
                            } else {
                                self.appearance.muted
                            });
                            let is_unsaved = window_model
                                .source(key.source_id())
                                .is_some_and(|source| self.is_unsaved(&source.pane_key(pane_id)));
                            let glyph: AnyElement = if is_unsaved {
                                let id = format!("drawer-unsaved-{pane_id}");
                                let color = cx.theme().warning;
                                program_status::render_dot(id, color, program_status::NOT_SAVED)
                            } else if is_viewer {
                                Icon::new(if is_page {
                                    IconName::Globe
                                } else {
                                    IconName::FileText
                                })
                                .size(chrome_rems(PANE_DOC_ICON))
                                .into_any_element()
                            } else if let Some(mark) = mark {
                                div()
                                    .when(cfg!(all(test, feature = "ui-test-support")), |view| {
                                        view.debug_selector(|| match mark {
                                            program_status::TitleMark::Icon(icon) => {
                                                format!("drawer-title-icon-{pane_id}-{icon}")
                                            }
                                            program_status::TitleMark::Idle => {
                                                format!("drawer-status-{pane_id}-rest")
                                            }
                                            program_status::TitleMark::Status(state) => {
                                                format!(
                                                    "drawer-status-{pane_id}-{}",
                                                    state.as_str()
                                                )
                                            }
                                        })
                                    })
                                    .text_size(chrome_rems(if busy {
                                        PANE_RUNNING_ICON_TEXT
                                    } else {
                                        PANE_ICON_TEXT
                                    }))
                                    .child(program_status::title_mark_glyph(mark, agent, cx))
                                    .into_any_element()
                            } else {
                                // No brighter than the row's text: a plain
                                // terminal asks for no attention.
                                let dot = div().size(chrome_rems(PANE_DOT)).rounded_full();
                                if busy {
                                    dot.bg(rgb(text))
                                } else {
                                    dot.border(chrome_rems(1.)).border_color(card_muted)
                                }
                                .into_any_element()
                            };
                            let place = window_model
                                .source(key.source_id())
                                .map(|source| Target::Pane(source.pane_key(pane_id)));
                            let mark = place
                                .and_then(|place| self.render_assistant_row(&place, false, cx));
                            let pane_row =
                                div().id(SharedString::from(format!("drawer-pane-hover-{key}-{pane_id}")))
                                .relative()
                                .children(mark)
                                .on_hover(move |hovered, _, cx| {
                                    let _ = hover_weak.update(cx, |this, cx| {
                                        if this.lifecycle_token() != owner {
                                            return;
                                        }
                                        let identity = (hover_screen.clone(), hover_pane.clone());
                                        if *hovered && !this.drawer_collapsed.contains(&hover_screen) {
                                            if this.drawer_pane_hovered.as_ref() != Some(&identity)
                                            {
                                                this.drawer_pane_hovered = Some(identity);
                                                cx.notify();
                                            }
                                        } else if this.drawer_pane_hovered.as_ref()
                                            == Some(&identity)
                                        {
                                            this.drawer_pane_hovered = None;
                                            cx.notify();
                                        }
                                    });
                                })
                                .child(
                                Button::new(SharedString::from(format!(
                                    "drawer-pane-{key}-{pane_id}"
                                )))
                                .accessibility_label(match unread_severity {
                                    Some(severity) => format!("Open {title} in {label}, unread {} notification", super::unread::severity_label(severity)),
                                    None => format!("Open {title} in {label}"),
                                })
                                .tooltip(match unread_severity {
                                    Some(severity) => format!("{title}\nUnread {} notification", super::unread::severity_label(severity)),
                                    None if new_document => format!("{title}\n{}", program_status::NEW_DOCUMENT),
                                    None if minimized => format!("{title}\nMinimized"),
                                    None => title.clone(),
                                })
                                .when(cfg!(all(test, feature = "ui-test-support")), |button| {
                                    button.debug_selector(|| format!("drawer-pane-{key}-{pane_id}"))
                                })
                                .disabled(collapsed || pane_source.is_none())
                                .text()
                                .when(pane_source.is_some(), |button| button.cursor_pointer())
                                .compact()
                                .xsmall()
                                .w_full()
                                .h(chrome_rems(PANE_HEIGHT))
                                .pl(chrome_rems(PANE_INDENT))
                                .pr(chrome_rems(PANE_PADDING_RIGHT))
                                .justify_start()
                                .font(font(mono.clone()))
                                .font_weight(FontWeight::NORMAL)
                                .text_size(chrome_rems(PANE_TEXT))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(chrome_rems(PANE_GAP))
                                        .text_size(chrome_rems(PANE_TEXT))
                                        .text_color(transition::<Hsla>(
                                            format!("drawer-pane-text-{key}-{pane_id}"),
                                            // A viewer keeps its color on
                                            // hover, as the web rule order
                                            // has it.
                                            rgb(if pane_hovered && !is_viewer {
                                                card_text
                                            } else {
                                                text
                                            })
                                            .into(),
                                            hover_transition.clone(),
                                            window,
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .relative()
                                                .w(chrome_rems(PANE_GLYPH_SLOT))
                                                .h_full()
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(glyph),
                                        )
                                        .child(
                                            div()
                                                .when(cfg!(all(test, feature = "ui-test-support")), |view| {
                                                    view.debug_selector(|| format!("drawer-title-label-{pane_id}-{pane_label}"))
                                                })
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                .child(pane_label.to_owned()),
                                        )
                                        .when(minimized, |view| view.child(
                                            div()
                                                .when(cfg!(all(test, feature = "ui-test-support")), |mark| {
                                                    mark.debug_selector(|| format!("drawer-pane-minimized-{pane_id}"))
                                                })
                                                .flex_none()
                                                .child(Icon::new(IconName::Minus).size(chrome_rems(PANE_DOC_ICON)))
                                        ))
                                        .when_some(unread_severity.or(new_document.then_some(Severity::Info)), |view, severity| view.child(
                                            div()
                                                .id(SharedString::from(format!("drawer-pane-unread-{key}-{pane_id}")))
                                                .when(cfg!(all(test, feature = "ui-test-support")), |badge| {
                                                    badge.debug_selector(|| format!("drawer-pane-unread-{key}-{pane_id}-{}", super::unread::severity_label(severity)))
                                                })
                                                .flex_none()
                                                .size(chrome_rems(PANE_BADGE))
                                                .rounded_full()
                                                .bg(mark_color(severity, cx))
                                        )),
                                )
                                .on_click(
                                    move |event, window, cx| {
                                        cx.stop_propagation();
                                        let _ = weak.update(cx, |this, cx| {
                                            if this.lifecycle_token() != owner
                                                || this.drawer_collapsed.contains(&select_key)
                                                || !pane_source.is_some_and(|token| {
                                                    this.model.as_ref().is_some_and(|model| {
                                                        model
                                                            .execution_token(select_key.source_id())
                                                            == Some(token)
                                                            && model
                                                                .source(select_key.source_id())
                                                                .and_then(|source| {
                                                                    source.screen(
                                                                        select_key.screen_id(),
                                                                    )
                                                                })
                                                                .and_then(ScreenModel::snapshot)
                                                                .is_some_and(|screen| {
                                                                    screen.panes.keys().any(|id| {
                                                                        id.as_str() == pane_key
                                                                    })
                                                                })
                                                    })
                                                })
                                            {
                                                return;
                                            }
                                            let token = pane_source
                                                .expect("checked captured pane authority");
                                            this.click_screen(select_key.clone(), event, window, cx);
                                            this.send_captured(
                                                token,
                                                Command::Select {
                                                    screen: select_key.clone(),
                                                    pane: pane_key.clone(),
                                                },
                                                cx,
                                            );
                                        });
                                    },
                                ),
                                );
                            group_view =
                                group_view.child(FadingRow::new(pane_row, &self.drawer_scroll));
                        }
                        pane_list = pane_list.child(group_view);
                    }
                    block = block.child(pane_list);
                }
                block = block.child(self.card_padding(
                    &key,
                    owner,
                    editing,
                    "bottom",
                    CARD_PADDING_BOTTOM,
                    cx,
                ));
                if motion.lifted {
                    group_rows = group_rows.child(screen_drag::RaisedInClip::new(block));
                } else {
                    group_rows = group_rows.child(block);
                }
            }
            if let Some(source) = group {
                let block = self.render_drawer_group(source, group_header, group_rows, window, cx);
                if source == local {
                    list = list.child(block);
                } else {
                    remote_groups = remote_groups.child(block);
                }
            }
            list = list.children(self.render_own_daemon_offer(window, cx));
            list = list.child(remote_groups);
            if let Some(pending) =
                window_model
                    .local_source()
                    .pending_template()
                    .filter(|pending| {
                        !window_model
                            .local_source()
                            .screens()
                            .iter()
                            .any(|info| info.id.as_str() == pending.screen_id())
                    })
            {
                list = list.child(
                    div()
                        .px_3()
                        .py_2()
                        .text_color(rgb(self.appearance.secondary))
                        .child(format!("{} · Applying…", pending.display_name())),
                );
            }
            if opened.is_empty() && window_model.local_source().pending_template().is_none() {
                list = list.child(
                    div()
                        .px_2()
                        .py_3()
                        .text_color(muted)
                        .child("No Screens yet"),
                );
            }
        } else if !self.startup.has_failed() {
            let connecting = div().debug_selector(|| "drawer-connecting".into());
            list = list.child(
                connecting
                    .px_2()
                    .py_3()
                    .text_color(muted)
                    .child("Connecting…"),
            );
        }
        let weak = cx.entity().downgrade();
        let templates_active = self.template_dialog.is_some();
        let templates = self
            .drawer_nav_item(
                "drawer-templates",
                NavItem {
                    icon: IconName::LayoutGrid,
                    label: "Templates",
                    shortcut: nav_shortcut(KeyCommand::Templates, cx),
                    active: templates_active,
                },
                window,
                cx,
            )
            .accessibility_label("Open local Templates")
            .selected(templates_active)
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                let _ = weak.update(cx, |this, cx| {
                    if this.lifecycle_token() == owner {
                        this.toggle_templates(window, cx);
                    }
                });
            });
        div()
            .id("screen-drawer")
            .flex_none()
            .flex()
            .flex_col()
            .w(chrome_rems(self.drawer_width as f32))
            .min_h_0()
            .h_full()
            .bg(self.appearance.raised_bg())
            .occlude()
            .edged_subtle(&self.appearance, Relief::Etched, Sides::RIGHT)
            .on_click(cx.listener(|this, _, window, cx| {
                if this.has_drawer_panel() && !GlobalState::is_in_deferred_context(cx) {
                    this.close_drawer_panel(window, cx);
                }
            }))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                this.drawer_wheel(owner, event, window, cx);
            }))
            .child(
                div()
                    .id("drawer-header")
                    .flex_none()
                    .pt(chrome_rems(HEAD_PADDING[0]))
                    .pr(chrome_rems(HEAD_PADDING[1]))
                    .pb(chrome_rems(HEAD_PADDING[2]))
                    .pl(chrome_rems(HEAD_PADDING[3]))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        // GPUI has no letter spacing; the web label adds .06em.
                        div()
                            .text_size(chrome_rems(HEAD_LABEL_TEXT))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted)
                            .child("SCREENS"),
                    )
                    .child(div().flex_1())
                    .child(
                        // One pin icon in both states, as the web Drawer has
                        // it: pinned shows in the secondary text color.
                        drawer_control(
                            "drawer-pin",
                            if self.drawer_visible {
                                rgb(self.appearance.secondary).into()
                            } else {
                                muted
                            },
                            self.appearance.corner(ICON_BUTTON_RADIUS),
                            &self.appearance,
                            window,
                            cx,
                        )
                        .when(cfg!(all(test, feature = "ui-test-support")), |button| {
                            button.debug_selector(|| "drawer-pin".into())
                        })
                        .accessibility_label(pin_label)
                        .tooltip(pin_label)
                        .selected(self.drawer_visible)
                        .disabled(self.drawer_pending.is_some() || owner.is_none())
                        .when(self.drawer_pending.is_some() || owner.is_none(), |button| {
                            button.cursor_default()
                        })
                        .small()
                        .w(chrome_rems(ICON_BUTTON))
                        .h(chrome_rems(ICON_BUTTON))
                        .icon(Icon::new(IconName::Pin))
                        .on_click({
                            let weak = cx.entity().downgrade();
                            move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = weak.update(cx, |this, cx| {
                                    if this.lifecycle_token() == owner {
                                        this.toggle_drawer(cx);
                                    }
                                });
                            }
                        }),
                    ),
            )
            .child(self.render_drawer_list(list, notices, window, cx))
            .child(div().flex_1().min_h(chrome_rems(SPACER_MIN_HEIGHT)))
            .children(self.render_assistant_home(window, cx))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(chrome_rems(NAV_GAP))
                    .pt(chrome_rems(NAV_PADDING[0]))
                    .px(chrome_rems(NAV_PADDING[1]))
                    .pb(chrome_rems(NAV_PADDING[2]))
                    .edged_subtle(&self.appearance, Relief::Etched, Sides::TOP)
                    .when(self.assistant_needs_drawer(window, cx), |nav| nav.hidden())
                    .children(self.assistant_navigation(window, cx))
                    .when(self.tab_prefs.agents, |nav| {
                        nav.child(self.agents_navigation(window, cx))
                    })
                    .child(self.render_hosts_navigation(window, cx))
                    .child(templates)
                    .child(
                        self.drawer_nav_item(
                            "drawer-settings",
                            NavItem {
                                icon: IconName::SlidersHorizontal,
                                label: "Settings",
                                shortcut: nav_shortcut(KeyCommand::Settings, cx),
                                active: self.destination == Destination::Settings,
                            },
                            window,
                            cx,
                        )
                        .accessibility_label("Open Settings")
                        .track_focus(&self.settings_trigger)
                        .selected(self.destination == Destination::Settings)
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            if this.destination == Destination::Settings {
                                this.close_settings(window, cx);
                            } else {
                                this.show_settings(window, cx);
                            }
                        })),
                    ),
            )
            .children(
                (self
                    .drawer_drag
                    .as_ref()
                    .is_some_and(|session| session.is_dragging())
                    || self
                        .drawer_host_drag
                        .as_ref()
                        .is_some_and(|session| session.is_dragging()))
                .then(|| {
                    // A drag ends wherever the button is released, inside the
                    // Drawer or not, as the web list's window listener does.
                    let weak = cx.entity().downgrade();
                    canvas(
                        |_, _, _| {},
                        move |_, (), window, _| {
                            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Capture
                                    && event.button == MouseButton::Left
                                {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.finish_screen_drag(cx);
                                        this.finish_host_drag(cx);
                                    });
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_0()
                }),
            )
            .child(
                // In front of everything in the Drawer: a hint keeps the mouse
                // off the rows behind it, which is not leaving the Drawer.
                div()
                    .id("drawer-hover")
                    .absolute()
                    .inset_0()
                    .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if !hovered
                            && this.drawer_overlay_open
                            && !this.has_drawer_panel()
                            && this.rename.is_none()
                            && this.tab_context_menu.is_none()
                            && this.profile_picker.is_none()
                            && this
                                .pending_close
                                .as_ref()
                                .is_none_or(|close| !close.prompting)
                            && this.drag.is_none()
                            && this.float_gesture.is_none()
                            && !GlobalState::is_in_deferred_context(cx)
                            && !cx.has_active_drag()
                        {
                            this.close_drawer_overlay(cx);
                        }
                    })),
            )
            .into_any_element()
    }
    pub(super) fn chrome_wheel(
        &mut self,
        source: SourceToken,
        target: WheelTarget,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if match &target {
            WheelTarget::Screens => self.lifecycle_token() != Some(source),
            WheelTarget::Slot { .. } => !self
                .selected_model()
                .is_some_and(|model| model.source_token() == source),
        } {
            if WheelNavigation::vertical(event) {
                cx.stop_propagation();
            }
            return;
        }
        let blocked =
            (self.destination != Destination::Screens && !matches!(&target, WheelTarget::Screens))
                || self.rename.is_some()
                || self.template_dialog.is_some()
                || self.profile_picker.is_some()
                || self.tab_context_menu.is_some()
                || self.pending_template_apply.is_some()
                || self.search_owner.as_ref().is_some_and(|(_, terminal)| {
                    terminal.read(cx).search_input_focused(window, cx)
                })
                || self
                    .pending_close
                    .as_ref()
                    .is_some_and(|close| close.prompting)
                || self.drag.is_some()
                || self.float_gesture.is_some()
                || GlobalState::is_in_deferred_context(cx)
                || cx.has_active_drag();
        if blocked {
            self.wheel_navigation
                .admit(target, event, true, cx.background_executor().now());
            if WheelNavigation::vertical(event) {
                cx.stop_propagation();
            }
            return;
        }
        let vertical = WheelNavigation::vertical(event);
        let steps = self.wheel_navigation.admit(
            target.clone(),
            event,
            false,
            cx.background_executor().now(),
        );
        if vertical {
            cx.stop_propagation();
        }
        if steps == 0 {
            return;
        }
        if matches!(&target, WheelTarget::Screens) {
            self.close_drawer_panel(window, cx);
            if self.destination != Destination::Screens {
                return;
            }
        }
        for _ in 0..steps.unsigned_abs() {
            match &target {
                WheelTarget::Screens => self.send_captured(
                    source,
                    Command::CycleScreen {
                        step: wheel_step(steps),
                    },
                    cx,
                ),
                WheelTarget::Slot { screen, slot } => {
                    let connection = source.connection_id();
                    self.send_captured(
                        source,
                        Command::CycleTabInSlot {
                            connection,
                            screen: screen.clone(),
                            slot: slot.clone(),
                            step: wheel_step(steps),
                        },
                        cx,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{edge_motion, split_title_icon, wheel_step, WheelNavigation, WheelTarget};
    use gpui_kit::{point, px, ScrollDelta, ScrollEvent, TouchPhase};
    use splitty_client_core::workspace::TabStep;
    use std::time::{Duration, Instant};

    fn event(delta: ScrollDelta, phase: TouchPhase) -> ScrollEvent {
        ScrollEvent {
            delta,
            touch_phase: phase,
            ..Default::default()
        }
    }
    fn tab_target() -> WheelTarget {
        WheelTarget::Slot {
            screen: "s".into(),
            slot: "tabs".into(),
        }
    }

    #[test]
    fn tab_line_steps_are_discrete_and_bounded() {
        assert_eq!(wheel_step(1), TabStep::Previous);
        assert_eq!(wheel_step(-1), TabStep::Next);
        let mut wheel = WheelNavigation::default();
        for y in [1., 1., -8., 3., -0.5] {
            let event = event(ScrollDelta::Lines(point(0., y)), TouchPhase::Moved);
            assert_eq!(
                wheel.steps(tab_target(), &event, Instant::now()),
                if y > 0. { 1 } else { -1 }
            );
        }
    }

    #[test]
    fn a_swipe_over_tabs_changes_one_whatever_its_momentum() {
        let mut wheel = WheelNavigation::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let pixels = |x: f32, y: f32, phase| event(ScrollDelta::Pixels(point(px(x), px(y))), phase);
        // The view learns about the new tab at any time.
        let mut step = |x, y, phase, ms| {
            wheel.reset();
            wheel.steps(tab_target(), &pixels(x, y, phase), at(ms))
        };
        // Contact, too short a way, and enough of it.
        assert_eq!(step(0., 0., TouchPhase::Started, 0), 0);
        assert_eq!(step(0., -14., TouchPhase::Moved, 8), 0);
        assert_eq!(step(0., -26., TouchPhase::Moved, 16), -1);
        for ms in (24..=100).step_by(8) {
            assert_eq!(step(0., -40., TouchPhase::Moved, ms), 0);
        }
        // The momentum is not another step, also where it drifts sideways.
        assert_eq!(step(0., 0., TouchPhase::Ended, 104), 0);
        for ms in (112..=1200).step_by(16) {
            let x = if ms % 5 == 0 { 40. } else { 0. };
            assert_eq!(step(x, -30., TouchPhase::Moved, ms), 0, "{ms}ms");
        }
        // The next contact is, in the middle of it and in either direction.
        assert_eq!(step(0., 0., TouchPhase::Started, 1208), 0);
        assert_eq!(step(0., 30., TouchPhase::Moved, 1216), 1);
        // Without a report of contact a pause ends the swipe.
        assert_eq!(step(0., 30., TouchPhase::Moved, 1330), 0);
        assert_eq!(step(0., 30., TouchPhase::Moved, 1451), 1);
    }

    #[test]
    fn a_sideways_or_unfinished_swipe_changes_no_tab() {
        let mut wheel = WheelNavigation::default();
        let now = Instant::now();
        let pixels =
            |x: f32, y: f32| event(ScrollDelta::Pixels(point(px(x), px(y))), TouchPhase::Moved);
        for _ in 0..8 {
            assert_eq!(wheel.steps(tab_target(), &pixels(0., 10.), now), 0);
            assert_eq!(wheel.steps(tab_target(), &pixels(30., 4.), now), 0);
        }
        // Another group counts from the start.
        let other = WheelTarget::Slot {
            screen: "s".into(),
            slot: "other".into(),
        };
        assert_eq!(wheel.steps(tab_target(), &pixels(0., 20.), now), 0);
        assert_eq!(wheel.steps(other, &pixels(0., 20.), now), 0);
        assert_eq!(wheel.steps(tab_target(), &pixels(0., 20.), now), 0);
        wheel.reset();
        assert_eq!(wheel.steps(tab_target(), &pixels(0., 20.), now), 0);
        assert_eq!(wheel.steps(tab_target(), &pixels(0., 20.), now), 1);
    }

    #[test]
    fn drawer_swipe_waits_for_idle_after_last_event_even_after_screen_changes() {
        let mut wheel = WheelNavigation::default();
        let down = event(ScrollDelta::Lines(point(0., -3.)), TouchPhase::Moved);
        let start = Instant::now();
        assert_eq!(wheel.steps(WheelTarget::Screens, &down, start), -1);
        for ms in (20..=300).step_by(20) {
            wheel.reset();
            assert_eq!(
                wheel.steps(
                    WheelTarget::Screens,
                    &down,
                    start + Duration::from_millis(ms)
                ),
                0
            );
        }
        assert_eq!(
            wheel.steps(
                WheelTarget::Screens,
                &down,
                start + Duration::from_millis(420)
            ),
            0
        );
        assert_eq!(
            wheel.steps(
                WheelTarget::Screens,
                &down,
                start + Duration::from_millis(541)
            ),
            -1
        );
    }

    #[test]
    fn drawer_swipe_matches_web_noise_floor_and_idle_debounce() {
        let mut wheel = WheelNavigation::default();
        let start = Instant::now();
        for (ms, y, expected) in [
            (0, -1., 0),
            (10, -2., -1),
            (20, -2., 0),
            (30, -1., 0),
            (40, -4., 0),
            (50, -12., 0),
            (60, 3., 0),
            (181, 3., 1),
        ] {
            let event = event(ScrollDelta::Pixels(point(px(0.), px(y))), TouchPhase::Moved);
            assert_eq!(
                wheel.steps(
                    WheelTarget::Screens,
                    &event,
                    start + Duration::from_millis(ms)
                ),
                expected,
                "sample at {ms}ms"
            );
        }
    }

    #[test]
    fn drawer_new_contact_rearms_during_trackpad_momentum() {
        let mut wheel = WheelNavigation::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let pixels = |y: f32, phase| event(ScrollDelta::Pixels(point(px(0.), px(y))), phase);
        assert_eq!(
            wheel.steps(
                WheelTarget::Screens,
                &pixels(-20., TouchPhase::Moved),
                at(0)
            ),
            -1
        );
        let end = pixels(0., TouchPhase::Ended);
        assert_eq!(wheel.steps(WheelTarget::Screens, &end, at(40)), 0);
        // Momentum arrives as moves without gaps and must not switch again.
        for ms in (56..=1500).step_by(16) {
            let y = -(30. - ms as f32 / 60.).max(1.);
            assert_eq!(
                wheel.steps(WheelTarget::Screens, &pixels(y, TouchPhase::Moved), at(ms)),
                0,
                "momentum at {ms}ms"
            );
        }
        // The next finger contact interrupts momentum and swipes at once.
        let touch = pixels(0., TouchPhase::Started);
        assert_eq!(wheel.steps(WheelTarget::Screens, &touch, at(1510)), 0);
        assert_eq!(
            wheel.steps(
                WheelTarget::Screens,
                &pixels(-6., TouchPhase::Moved),
                at(1520)
            ),
            -1
        );
        assert_eq!(
            wheel.steps(
                WheelTarget::Screens,
                &pixels(-9., TouchPhase::Moved),
                at(1536)
            ),
            0,
            "one switch per contact"
        );
    }

    #[test]
    fn only_contact_cancel_or_a_pause_ends_a_swipe() {
        let mut wheel = WheelNavigation::default();
        let now = Instant::now();
        let swipe = event(
            ScrollDelta::Pixels(point(px(0.), px(20.))),
            TouchPhase::Moved,
        );
        assert_eq!(wheel.steps(WheelTarget::Screens, &swipe, now), 1);
        let mut end = event(
            ScrollDelta::Pixels(point(px(0.), px(0.))),
            TouchPhase::Ended,
        );
        assert_eq!(wheel.steps(WheelTarget::Screens, &end, now), 0);
        assert_eq!(wheel.steps(WheelTarget::Screens, &swipe, now), 0);
        end.touch_phase = TouchPhase::Cancelled;
        assert_eq!(wheel.steps(WheelTarget::Screens, &end, now), 0);
        assert_eq!(wheel.steps(WheelTarget::Screens, &swipe, now), 1);
        // The same motion does nothing elsewhere, nor after an interruption.
        let far = event(
            ScrollDelta::Pixels(point(px(0.), px(40.))),
            TouchPhase::Moved,
        );
        let mut shifted = far.clone();
        shifted.modifiers.shift = true;
        assert_eq!(wheel.steps(tab_target(), &far, now), 0);
        assert_eq!(wheel.steps(tab_target(), &shifted, now), 0);
        assert_eq!(wheel.admit(tab_target(), &far, true, now), 0);
        wheel.reset();
        assert_eq!(wheel.steps(tab_target(), &far, now), 0);
        assert_eq!(wheel.steps(WheelTarget::Screens, &far, now), 0);
        // Sideways motion for longer than the pause is no pause.
        let level = event(
            ScrollDelta::Pixels(point(px(40.), px(0.))),
            TouchPhase::Moved,
        );
        let at = |ms: u64| now + Duration::from_millis(ms);
        for ms in (10..=300).step_by(10) {
            assert_eq!(wheel.steps(tab_target(), &level, at(ms)), 0);
        }
        assert_eq!(wheel.steps(tab_target(), &far, at(310)), 0);
        assert_eq!(wheel.steps(tab_target(), &far, at(440)), 1);
        // A mouse wheel is no part of a touchpad's swipe.
        let notch = event(ScrollDelta::Lines(point(0., 3.)), TouchPhase::Moved);
        assert_eq!(wheel.steps(WheelTarget::Screens, &notch, at(450)), 1);
        assert_eq!(wheel.steps(tab_target(), &far, at(460)), 1);
    }

    #[test]
    fn horizontal_has_priority() {
        let mut wheel = WheelNavigation::default();
        let horizontal = event(
            ScrollDelta::Pixels(point(px(60.), px(20.))),
            TouchPhase::Moved,
        );
        assert_eq!(
            wheel.steps(WheelTarget::Screens, &horizontal, Instant::now()),
            0
        );
        let vertical = event(
            ScrollDelta::Pixels(point(px(0.), px(48.))),
            TouchPhase::Ended,
        );
        assert_eq!(
            wheel.steps(WheelTarget::Screens, &vertical, Instant::now()),
            1
        );
    }

    #[test]
    fn blocked_navigation_clears_partial_distance() {
        let mut wheel = WheelNavigation::default();
        let part = event(
            ScrollDelta::Pixels(point(px(0.), px(20.))),
            TouchPhase::Moved,
        );
        let now = Instant::now();
        assert_eq!(wheel.admit(tab_target(), &part, false, now), 0);
        assert_eq!(wheel.admit(tab_target(), &part, true, now), 0);
        assert_eq!(wheel.admit(tab_target(), &part, false, now), 0);
        assert_eq!(wheel.admit(WheelTarget::Screens, &part, true, now), 0);
        assert_eq!(wheel.admit(WheelTarget::Screens, &part, false, now), 1);
    }

    #[test]
    fn edge_reveal_requires_slow_unpressed_motion_inside_edge_strip() {
        let now = Instant::now();
        assert!(edge_motion(None, now, point(px(12.), px(20.))));
        assert!(!edge_motion(None, now, point(px(19.), px(20.))));
        assert!(edge_motion(
            Some((point(px(80.), px(20.)), now)),
            now + Duration::from_millis(10),
            point(px(12.), px(20.)),
        ));
        assert!(!edge_motion(
            Some((point(px(1.), px(0.)), now)),
            now + Duration::from_millis(10),
            point(px(3.), px(20.)),
        ));
        assert!(edge_motion(
            Some((point(px(1.), px(0.)), now)),
            now + Duration::from_millis(200),
            point(px(3.), px(20.)),
        ));
    }

    #[test]
    fn leading_pane_icon_requires_a_separate_non_ascii_symbol() {
        assert_eq!(split_title_icon("⚡ Build"), (Some('⚡'), "Build"));
        assert_eq!(split_title_icon("Ä offen"), (Some('Ä'), "offen"));
        assert_eq!(split_title_icon("🙂 Running"), (Some('🙂'), "Running"));
        assert_eq!(split_title_icon("Terminal"), (None, "Terminal"));
        assert_eq!(split_title_icon("Änderung"), (None, "Änderung"));
        assert_eq!(split_title_icon("⚡Build"), (None, "⚡Build"));
    }
}
