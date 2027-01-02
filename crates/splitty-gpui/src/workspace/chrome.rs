//! Group-local chrome. Each command carries the pane displayed in its own slot.
use super::popover::{MenuEntry, PopoverAnchor, PopoverKind};
use super::*;
use gpui_kit::assets::IconName;
use gpui_kit::base::{FocusableExt as _, Selectable as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    Disableable, Icon, Sizable,
};

/// How a link in a text was clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LinkClick {
    Pointer,
    /// A key, or a finger.
    Key,
    /// Not so that it is followed.
    None,
}

pub(super) fn link_click(event: &ClickEvent) -> LinkClick {
    match event {
        ClickEvent::Mouse(click) => {
            let keys = click.down.modifiers;
            // The second click of a double click selects a word.
            let selects = click.down.click_count > 1 || keys.shift || keys.alt;
            if click.up.button == MouseButton::Left && !selects {
                LinkClick::Pointer
            } else {
                LinkClick::None
            }
        }
        ClickEvent::Touch(click) if click.long_press => LinkClick::None,
        _ => LinkClick::Key,
    }
}

pub(super) fn compact_group_actions(width: Option<Pixels>, window_scale: f32) -> bool {
    width.is_none_or(|width| f32::from(width) < 400. * window_scale)
}

#[derive(Clone, Debug)]
pub(super) struct GroupTarget {
    slot: String,
    pane: PaneActionTarget,
}

fn selected_slot_matches(
    slot: &str,
    pane: &str,
    node: &LayoutNode,
    selected: Option<&str>,
) -> bool {
    matches!(node, LayoutNode::Slot { .. }) && node.id().as_str() == slot && selected == Some(pane)
}

impl GroupTarget {
    pub(super) fn capture_pane(model: &SourceWorkspace, pane: &str) -> Option<Self> {
        fn slot<'a>(model: &SourceWorkspace, node: &'a LayoutNode, pane: &str) -> Option<&'a str> {
            match node {
                LayoutNode::Slot { id, .. } => {
                    (model.selected_pane(node) == Some(pane)).then_some(id.as_str())
                }
                LayoutNode::Split { children, .. } => {
                    children.iter().find_map(|child| slot(model, child, pane))
                }
            }
        }
        let id = model
            .presentation_root()
            .and_then(|root| slot(model, root, pane))
            .or_else(|| {
                model
                    .presented_floats()
                    .iter()
                    .find_map(|entry| slot(model, &entry.root, pane))
            })?;
        Self::capture(model, id, pane)
    }

    fn capture(model: &SourceWorkspace, slot: &str, pane: &str) -> Option<Self> {
        let node = presented_slot_by_id(model, slot)?;
        if !selected_slot_matches(slot, pane, node, model.selected_pane(node)) {
            return None;
        }
        Some(Self {
            slot: slot.to_owned(),
            pane: model.capture_pane_action(pane).ok()?,
        })
    }

    fn valid_for(&self, model: &SourceWorkspace) -> bool {
        model.validate_pane_action(&self.pane).is_ok()
            && presented_slot_by_id(model, &self.slot).is_some_and(|node| {
                selected_slot_matches(
                    &self.slot,
                    &self.pane.pane_id,
                    node,
                    model.selected_pane(node),
                )
            })
    }
}

#[derive(Clone)]
pub(super) enum GroupCommand {
    NewTab,
    Scratchpad,
    Split(Axis),
    Float,
    Minimize,
    Maximize,
}

impl Workspace {
    pub(super) fn group_command(
        &mut self,
        target: &GroupTarget,
        action: GroupCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self.selected_model() else {
            return;
        };
        if !target.valid_for(model) {
            self.status = "Group changed; action was not sent".into();
            cx.notify();
            return;
        }
        match action {
            GroupCommand::NewTab => {
                self.send_captured(
                    target.pane.source_token(),
                    Command::Tab {
                        screen: model.screen_key(&target.pane.screen_id),
                        pane: target.pane.pane_id.clone(),
                    },
                    cx,
                );
            }
            GroupCommand::Scratchpad => {
                self.toggle_scratchpad(&target.pane.pane_id, window, cx);
                return;
            }
            GroupCommand::Split(axis) => {
                if !model.is_root_pane(&target.pane.pane_id) {
                    return;
                }
                self.send_captured(
                    target.pane.source_token(),
                    Command::Split {
                        screen: model.screen_key(&target.pane.screen_id),
                        pane: target.pane.pane_id.clone(),
                        axis,
                    },
                    cx,
                );
            }
            GroupCommand::Float => {
                if !model.can_float_pane(&target.pane) {
                    return;
                }
                let request_id = Uuid::new_v4();
                self.submit_float_action(
                    target.pane.source_token(),
                    request_id,
                    Command::FloatPane {
                        request_id,
                        source: target.pane.clone(),
                    },
                    true,
                    cx,
                );
            }
            GroupCommand::Minimize => {
                let (slot, pane) = (target.slot.as_str(), target.pane.pane_id.as_str());
                self.minimize_group(slot, pane, window, cx);
                return;
            }
            GroupCommand::Maximize => {
                self.toggle_maximized(&target.slot, window, cx);
                return;
            }
        }
        self.focus_current(window, cx);
    }

    fn group_button(
        weak: WeakEntity<Self>,
        (id, label, icon): (String, &'static str, IconName),
        disabled: bool,
        target: Option<GroupTarget>,
        action: GroupCommand,
        focus_ring: bool,
    ) -> AnyElement {
        let selector = id.clone();
        let id = SharedString::from(id);
        Button::new(id.clone())
            .debug_selector(move || selector.clone())
            .accessibility_label(label)
            .tooltip(label)
            .icon(Icon::new(icon))
            .ghost()
            .compact()
            .xsmall()
            .focus_ring(focus_ring)
            .disabled(disabled)
            .on_click(move |event, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if !this.click_button(&id, event.click_count()) {
                        return;
                    }
                    match &target {
                        Some(target) => this.group_command(target, action.clone(), window, cx),
                        None => {
                            this.misses_host(cx);
                        }
                    }
                });
            })
            .into_any_element()
    }

    /// What the buttons of a group act on, and whether they are disabled. A loss
    /// that nobody is told about leaves them as they are, and a click tells.
    pub(super) fn group_target(
        &self,
        slot: &str,
        selected: Option<&str>,
    ) -> (Option<GroupTarget>, bool) {
        let target = self
            .selected_model()
            .and_then(|model| GroupTarget::capture(model, slot, selected?))
            .filter(|target| {
                let source = target.pane.source_token();
                self.execution_token(source.source_id()) == Some(source)
            });
        let shown = self.current_screen_key().map(|key| key.source_id());
        let quiet = shown.is_some_and(|id| self.is_quietly_away(id));
        let disabled = target.is_none() && !quiet;
        (target, disabled)
    }

    pub(super) fn render_group_new_tab_actions(
        &self,
        slot: &str,
        selected: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let remote = self.is_remote_selected();
        let (target, disabled) = self.group_target(slot, selected);
        let weak = cx.entity().downgrade();
        let mut actions = div()
            .id(SharedString::from(format!("group-new-tab-actions-{slot}")))
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_1()
            .child(Self::group_button(
                weak.clone(),
                (
                    format!("group-new-tab-{slot}"),
                    "New tab in this group",
                    IconName::Plus,
                ),
                disabled,
                target.clone(),
                GroupCommand::NewTab,
                focus_visible(cx),
            ));
        if !remote
            || self
                .selected_model()
                .is_some_and(|model| model.offers_agents() || model.folders_supported())
        {
            let trigger_selector = format!("shell-profile-trigger-{slot}");
            let trigger_focus = window
                .use_keyed_state(
                    SharedString::from(format!("group-profile-trigger-focus-{slot}")),
                    cx,
                    |_, cx| cx.focus_handle().tab_stop(true),
                )
                .read(cx)
                .clone();
            let button = Button::new(SharedString::from(format!("group-profile-{slot}")))
                .focus_ring(focus_visible(cx))
                .debug_selector(move || trigger_selector.clone())
                .track_focus(&trigger_focus)
                .accessibility_label("New tab options for this group")
                .tooltip("New tab options")
                .icon(Icon::new(IconName::ChevronDown))
                .ghost()
                .compact()
                .xsmall()
                .disabled(disabled);
            if let Some(picker_target) = target {
                let picker_slot = slot.to_owned();
                let close_focus = trigger_focus.clone();
                let open = self.profile_picker_open_for(slot);
                let content = self.profile_picker_content(slot, window, cx);
                actions = actions.child(
                    Popover::new(SharedString::from(format!("group-profile-popover-{slot}")))
                        .anchor(Anchor::TopLeft)
                        .open(open)
                        .trigger(button)
                        .on_open_change(move |open, window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                if *open {
                                    if this
                                        .selected_model()
                                        .is_some_and(|model| picker_target.valid_for(model))
                                    {
                                        this.toggle_profile_picker(
                                            &picker_slot,
                                            &picker_target.pane.pane_id,
                                            window,
                                            cx,
                                        );
                                    }
                                } else {
                                    if this.dismiss_profile_picker(
                                        &picker_slot,
                                        &picker_target.pane,
                                        window,
                                        cx,
                                    ) {
                                        // Only the keyboard returns to the
                                        // trigger; a click goes back to work.
                                        if window.last_input_was_keyboard() {
                                            close_focus.focus(window, cx);
                                        } else {
                                            this.focus_current(window, cx);
                                        }
                                    }
                                }
                            });
                        })
                        .content(move |_, _, _| {
                            content.unwrap_or_else(|| div().into_any_element())
                        }),
                );
            } else {
                actions = actions.child(button.on_click(cx.listener(|this, _, _, cx| {
                    this.misses_host(cx);
                })));
            }
        }
        actions.into_any_element()
    }

    pub(super) fn render_group_actions(
        &self,
        slot: &str,
        selected: Option<&str>,
        surface: Surface,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (target, disabled) = self.group_target(slot, selected);
        let can_float = target.as_ref().map_or(!disabled, |target| {
            self.selected_model()
                .is_some_and(|model| model.can_float_pane(&target.pane))
        });
        let can_maximize = self.tab_prefs.show_maximize
            && self.selected_model().is_some_and(|model| {
                model.maximized_slot_id().is_none() && model.can_maximize(slot)
            });
        let can_minimize = self.tab_prefs.show_maximize
            && self
                .selected_model()
                .is_some_and(|model| model.can_minimize(slot));
        let tiled = surface == Surface::Tiled;
        let compact = compact_group_actions(
            self.current_layout_key(slot)
                .and_then(|key| self.slot_bounds.get(&key))
                .map(|bounds| bounds.size.width),
            self.appearance.zoom.window_scale(),
        );
        // Like the web client, group actions show while the pointer is over
        // their tab bar. Without a gap they leave the tabs their room.
        let mut actions = div()
            .id(SharedString::from(format!("group-actions-{slot}")))
            .flex()
            .flex_none()
            .items_center()
            .px_1()
            .opacity(0.)
            .group_hover(screen_motion::TAB_BAR_GROUP, |style| style.opacity(1.));
        if tiled {
            if compact {
                let menu_target = target.clone();
                actions = actions.child(
                    Button::new(SharedString::from(format!("group-more-{slot}")))
                        .accessibility_label("More group actions")
                        .tooltip("More group actions")
                        .icon(Icon::new(IconName::Ellipsis))
                        .ghost()
                        .compact()
                        .xsmall()
                        .focus_ring(focus_visible(cx))
                        .selected(self.drawer_popover_is("group-more"))
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            let Some(target) = menu_target.clone() else {
                                this.misses_host(cx);
                                return;
                            };
                            let mut entries = Vec::new();
                            for (key, label, icon, enabled, command) in [
                                (
                                    "scratchpad",
                                    "Scratchpad",
                                    IconName::FileText,
                                    true,
                                    GroupCommand::Scratchpad,
                                ),
                                (
                                    "split-right",
                                    "Split Right",
                                    IconName::SquareSplitHorizontal,
                                    true,
                                    GroupCommand::Split(Axis::Horizontal),
                                ),
                                (
                                    "split-below",
                                    "Split Below",
                                    IconName::SquareSplitVertical,
                                    true,
                                    GroupCommand::Split(Axis::Vertical),
                                ),
                                (
                                    "float",
                                    "Float Tab",
                                    IconName::PanelsTopLeft,
                                    can_float,
                                    GroupCommand::Float,
                                ),
                                (
                                    "minimize",
                                    "Minimize Group",
                                    IconName::Minus,
                                    true,
                                    GroupCommand::Minimize,
                                ),
                                (
                                    "maximize",
                                    "Maximize Group",
                                    IconName::Maximize,
                                    true,
                                    GroupCommand::Maximize,
                                ),
                            ] {
                                let shown = match command {
                                    GroupCommand::Split(_) => this.tab_prefs.show_split,
                                    GroupCommand::Float => this.tab_prefs.show_float,
                                    GroupCommand::Minimize => can_minimize,
                                    GroupCommand::Maximize => can_maximize,
                                    _ => true,
                                };
                                if !shown {
                                    continue;
                                }
                                let target = target.clone();
                                entries.push(
                                    MenuEntry::new(key, label, move |this, window, cx| {
                                        this.group_command(&target, command.clone(), window, cx)
                                    })
                                    .icon(icon)
                                    .enabled(enabled),
                                );
                            }
                            this.wheel_navigation.reset();
                            this.drop_target = None;
                            this.open_drawer_popover(
                                PopoverKind::Actions(entries),
                                PopoverAnchor::Pointer(event.position()),
                                None,
                                window,
                                cx,
                            );
                            this.tag_drawer_popover("group-more");
                        })),
                );
            } else {
                for (suffix, label, icon, action) in [
                    (
                        "scratchpad",
                        "Toggle scratchpad",
                        IconName::FileText,
                        GroupCommand::Scratchpad,
                    ),
                    (
                        "split-right",
                        "Split this group right",
                        IconName::SquareSplitHorizontal,
                        GroupCommand::Split(Axis::Horizontal),
                    ),
                    (
                        "split-below",
                        "Split this group below",
                        IconName::SquareSplitVertical,
                        GroupCommand::Split(Axis::Vertical),
                    ),
                ] {
                    if matches!(action, GroupCommand::Split(_)) && !self.tab_prefs.show_split {
                        continue;
                    }
                    actions = actions.child(Self::group_button(
                        cx.entity().downgrade(),
                        (format!("group-{suffix}-{slot}"), label, icon),
                        disabled,
                        target.clone(),
                        action,
                        focus_visible(cx),
                    ));
                }
                if self.tab_prefs.show_float {
                    actions = actions.child(Self::group_button(
                        cx.entity().downgrade(),
                        (
                            format!("group-float-{slot}"),
                            "Float this tab",
                            IconName::PanelsTopLeft,
                        ),
                        !can_float,
                        target.clone(),
                        GroupCommand::Float,
                        focus_visible(cx),
                    ));
                }
                if can_minimize {
                    actions = actions.child(Self::group_button(
                        cx.entity().downgrade(),
                        (
                            format!("group-minimize-{slot}"),
                            "Minimize this group",
                            IconName::Minus,
                        ),
                        disabled,
                        target.clone(),
                        GroupCommand::Minimize,
                        focus_visible(cx),
                    ));
                }
                if can_maximize {
                    actions = actions.child(Self::group_button(
                        cx.entity().downgrade(),
                        (
                            format!("group-maximize-{slot}"),
                            "Maximize this group (or double-click the tab bar)",
                            IconName::Maximize,
                        ),
                        disabled,
                        target.clone(),
                        GroupCommand::Maximize,
                        focus_visible(cx),
                    ));
                }
            }
        }
        actions.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{compact_group_actions, selected_slot_matches};
    use gpui_kit::px;
    use splitty_client_core::workspace::LayoutNode;

    #[test]
    fn group_action_rejects_a_different_slot_or_selected_tab() {
        let slot: LayoutNode = serde_json::from_value(serde_json::json!({
            "type": "slot", "id": "right", "paneIds": ["a", "b"], "activePaneId": "b"
        }))
        .expect("slot");
        assert!(selected_slot_matches("right", "b", &slot, Some("b")));
        assert!(!selected_slot_matches("left", "b", &slot, Some("b")));
        assert!(!selected_slot_matches("right", "a", &slot, Some("b")));
        assert!(!selected_slot_matches("right", "b", &slot, None));
    }

    #[test]
    fn group_actions_leave_room_for_tabs_at_window_zoom() {
        assert!(compact_group_actions(None, 1.));
        assert!(compact_group_actions(Some(px(399.)), 1.));
        assert!(!compact_group_actions(Some(px(400.)), 1.));
        assert!(compact_group_actions(Some(px(500.)), 1.5));
        assert!(!compact_group_actions(Some(px(800.)), 1.5));
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
pub(super) mod view_tests {
    use super::{Command, Destination, GroupTarget, MaximizeTarget, Workspace};
    use gpui_kit::{
        px, size, AppContext, Context, Entity, Modifiers, MouseButton, MouseDownEvent,
        MouseUpEvent, TestAppContext, VisualTestContext, Window,
    };
    use splitty_client_core::{native_workspace::Worker, workspace::WindowWorkspace};
    use std::{
        cell::RefCell,
        rc::Rc,
        sync::{atomic::AtomicBool, Arc},
    };
    use tokio::sync::mpsc;
    use uuid::Uuid;

    pub(in crate::workspace) fn with_view(
        run: impl FnOnce(&mut VisualTestContext, Entity<Workspace>),
    ) {
        with_prepared_view(|_, _, _| {}, run)
    }

    /// A view whose workspace `prepare` completes while the window is built,
    /// where `Workspace::new` completes the app's.
    pub(in crate::workspace) fn with_prepared_view(
        prepare: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
        run: impl FnOnce(&mut VisualTestContext, Entity<Workspace>),
    ) {
        let mut app = TestAppContext::single();
        app.update(gpui_kit::init);
        let content = Rc::new(RefCell::new(None));
        let (_, window) = app.add_window_view({
            let content = content.clone();
            move |window, cx| {
                let view = cx.new(|cx| {
                    let (mut workspace, worker) = Workspace::new_with_worker(
                        false,
                        Arc::new(AtomicBool::new(false)),
                        window,
                        cx,
                        |_, _, _| Worker::ui_test_fixture(),
                    );
                    worker.shutdown().unwrap();
                    prepare(&mut workspace, window, cx);
                    workspace
                });
                *content.borrow_mut() = Some(view.clone());
                gpui_kit::base::Root::new(view, window, cx)
            }
        });
        let view = content.borrow_mut().take().unwrap();
        run(window, view);
    }

    pub(in crate::workspace) fn click(window: &mut VisualTestContext, selector: &'static str) {
        let center = window.debug_bounds(selector).expect(selector).center();
        window.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: center,
            click_count: 1,
            modifiers: Modifiers::default(),
            first_mouse: false,
        });
        window.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: center,
            click_count: 1,
            modifiers: Modifiers::default(),
        });
    }

    #[test]
    fn a_zoom_step_shows_at_once_and_settles_on_the_service_value() {
        use splitty_client_core::appearance::test_support::{settings_snapshot, Availability};
        use splitty_client_core::zoom::{Zoom, ZoomAction, ZoomOutcome, ZoomResult, ZoomSteps};
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let (commands, mut receiver) = mpsc::channel(8);
            let at = |level| Zoom::from_values(level, "window", &ZoomSteps::default());
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.commands = commands.into();
                    workspace.model = Some(WindowWorkspace::new(owner));
                    workspace.apply_appearance(
                        &settings_snapshot(owner, 1, Availability::Full),
                        window,
                        cx,
                    );
                    assert_eq!(workspace.appearance.zoom, at(1.0));
                    // Each key is shown before any answer.
                    for level in [1.1, 1.25, 1.5] {
                        workspace.submit_zoom(ZoomAction::In, window, cx);
                        assert_eq!(workspace.appearance.zoom, at(level));
                    }
                    assert_eq!(workspace.zoom_feedback.as_ref().unwrap().0, "Zoom 150 %");
                });
            });
            let ids: Vec<_> = std::iter::from_fn(|| receiver.try_recv().ok())
                .filter_map(|command| match command.kind() {
                    Command::Zoom {
                        connection,
                        request_id,
                        action: ZoomAction::In,
                    } if *connection == owner => Some(*request_id),
                    _ => None,
                })
                .collect();
            assert_eq!(ids.len(), 3, "one action per key");
            let result = |request_id, outcome| ZoomResult {
                connection_id: owner,
                request_id,
                outcome,
            };
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    // Answers and reads behind the display do not move it back.
                    workspace.apply_zoom_result(
                        result(ids[0], ZoomOutcome::Confirmed(at(1.1))),
                        window,
                        cx,
                    );
                    assert_eq!(workspace.appearance.zoom, at(1.5));
                    workspace.apply_appearance(
                        &settings_snapshot(owner, 2, Availability::Full),
                        window,
                        cx,
                    );
                    assert_eq!(workspace.appearance.zoom, at(1.5));
                    workspace.apply_zoom_result(
                        result(
                            ids[1],
                            ZoomOutcome::Rejected {
                                reason: "queue is full".into(),
                            },
                        ),
                        window,
                        cx,
                    );
                    assert_eq!(workspace.appearance.zoom, at(1.5));
                    // The last answer is the service's value.
                    workspace.apply_zoom_result(
                        result(ids[2], ZoomOutcome::Confirmed(at(1.25))),
                        window,
                        cx,
                    );
                    assert_eq!(workspace.appearance.zoom, at(1.25));
                    assert_eq!(workspace.zoom_feedback.as_ref().unwrap().0, "Zoom 125 %");
                    // A step whose write is not known to have happened is
                    // taken back; nothing is sent again.
                    workspace.submit_zoom(ZoomAction::Out, window, cx);
                    assert_eq!(workspace.appearance.zoom, at(1.1));
                });
            });
            let sent = receiver.try_recv().expect("the step is sent");
            let Command::Zoom { request_id, .. } = sent.kind() else {
                panic!("expected a zoom action");
            };
            let request_id = *request_id;
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.apply_zoom_result(
                        result(
                            request_id,
                            ZoomOutcome::Uncertain {
                                reason: "reply lost".into(),
                            },
                        ),
                        window,
                        cx,
                    );
                    assert_eq!(workspace.appearance.zoom, at(1.25));
                    assert!(workspace.status.contains("uncertain"));
                    // With nothing outstanding a read is shown as it is.
                    workspace.apply_appearance(
                        &settings_snapshot(owner, 3, Availability::Full),
                        window,
                        cx,
                    );
                    assert_eq!(workspace.appearance.zoom, at(1.0));
                });
            });
            assert!(receiver.try_recv().is_err());
        });
    }

    /// settings, Native Terminal Font Application: the local service's
    /// terminal font size reaches new and existing terminals, composed with
    /// terminal zoom; settings, Native Terminal Font Choice: a family the
    /// computer does not have keeps the bundled face, with a notice.
    #[test]
    fn the_terminal_font_reaches_every_terminal_with_the_zoom() {
        use splitty_client_core::appearance::test_support::settings_snapshot_with_terminal;
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            model.ui_test_local_screen_fixture("Work").unwrap();
            let source = model.lifecycle_token();
            let owner = source.connection_id();
            model
                .source_mut(source.source_id())
                .unwrap()
                .apply_snapshot(
                    owner,
                    &serde_json::json!({"type":"mux.screen_snapshot","screen":{
                        "id":"work","revision":2,
                        "root":{"type":"slot","id":"only","paneIds":["p0"],"activePaneId":"p0"},
                        "panes":{"p0":{"id":"p0","sessionId":"s0"}},
                        "sessions":{"s0":{"id":"s0","status":"running"}}
                    }}),
                )
                .unwrap();
            let (commands, _receiver) = mpsc::channel(64);
            let fonts = |window: &mut VisualTestContext| {
                window.update(|_, cx| {
                    let workspace = view.read(cx);
                    assert!(!workspace.panes.is_empty(), "the fixture shows a terminal");
                    workspace
                        .panes
                        .values()
                        .map(|pane| {
                            let (face, size) = pane.terminal.read(cx).ui_test_font();
                            (face.family.to_string(), f32::from(size))
                        })
                        .collect::<Vec<_>>()
                })
            };
            let bundled = window.update(|_, cx| crate::terminal::terminal_family(cx).to_string());
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.commands = commands.into();
                    workspace.destination = Destination::Screens;
                    workspace.model = Some(model.clone());
                    workspace.apply_appearance(
                        &settings_snapshot_with_terminal(
                            owner,
                            1,
                            serde_json::json!({"fontSize": 18}),
                            serde_json::json!({}),
                        ),
                        window,
                        cx,
                    );
                    assert!(workspace.panes.is_empty());
                    // Terminals made afterwards take the size.
                    workspace.reconcile(model, window, cx);
                });
                window.draw(cx).clear(cx);
            });
            for (family, size) in fonts(window) {
                assert_eq!((family.as_str(), size), (bundled.as_str(), 18.));
            }
            // settings, Size with terminal zoom: 18 px at 110 % is 20 px.
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.apply_appearance(
                        &settings_snapshot_with_terminal(
                            owner,
                            2,
                            serde_json::json!({"fontSize": 18}),
                            serde_json::json!({"zoom": 1.1, "zoomScope": "terminals"}),
                        ),
                        window,
                        cx,
                    );
                });
                window.draw(cx).clear(cx);
            });
            for (_, size) in fonts(window) {
                assert_eq!(size, 20.);
            }
            // A family the computer does not have: the bundled face.
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.apply_appearance(
                        &settings_snapshot_with_terminal(
                            owner,
                            3,
                            serde_json::json!({"fontFamily": "Missing Mono"}),
                            serde_json::json!({}),
                        ),
                        window,
                        cx,
                    );
                    assert!(workspace
                        .appearance
                        .notice
                        .as_deref()
                        .is_some_and(|notice| notice.contains("terminal font is not installed")));
                });
                window.draw(cx).clear(cx);
            });
            for (family, size) in fonts(window) {
                assert_eq!((family.as_str(), size), (bundled.as_str(), 14.));
            }
            // An installed family the appearance chose reaches the terminals.
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.appearance.terminal_font = Some("Installed Mono".into());
                    let zoom = workspace.appearance.zoom;
                    workspace.apply_terminal_font(zoom, cx);
                });
                window.draw(cx).clear(cx);
            });
            for (family, size) in fonts(window) {
                assert_eq!((family.as_str(), size), ("Installed Mono", 14.));
            }
        });
    }

    /// display-zoom, Levels from the server: the window steps through the
    /// local service's levels and shows one beyond 300 %.
    #[test]
    fn zoom_steps_through_the_services_levels() {
        use splitty_client_core::appearance::test_support::{
            server_metadata, settings_snapshot_with_metadata,
        };
        use splitty_client_core::zoom::ZoomAction;
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let (commands, _receiver) = mpsc::channel(8);
            let mut metadata = server_metadata();
            metadata["limits"]["appearance.zoom"] =
                serde_json::json!({"min": 0.25, "max": 4, "values": [0.25, 0.5, 1, 2, 4]});
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.commands = commands.into();
                    workspace.model = Some(WindowWorkspace::new(owner));
                    workspace.apply_appearance(
                        &settings_snapshot_with_metadata(owner, 1, metadata),
                        window,
                        cx,
                    );
                    for level in [2., 4., 4.] {
                        workspace.submit_zoom(ZoomAction::In, window, cx);
                        assert_eq!(workspace.appearance.zoom.level(), level);
                    }
                    assert_eq!(workspace.appearance.zoom.window_scale(), 4.);
                    assert_eq!(workspace.zoom_feedback.as_ref().unwrap().0, "Zoom 400 %");
                });
            });
        });
    }

    #[test]
    fn a_maximized_group_keeps_its_way_back_in_a_narrow_window() {
        with_view(|window, view| {
            let owner = Uuid::new_v4();
            let mut model = WindowWorkspace::new(owner);
            model.ui_test_local_screen_fixture("Work").unwrap();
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
                        "panes":{"p0":{"id":"p0","sessionId":"s0"},
                            "p1":{"id":"p1","sessionId":"s1"}},
                        "sessions":{"s0":{"id":"s0","status":"running"},
                            "s1":{"id":"s1","status":"running"}}
                    }}),
                )
                .unwrap();
            let (commands, mut receiver) = mpsc::channel(32);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.model = Some(model);
                    workspace.commands = commands.into();
                    workspace.destination = Destination::Screens;
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            window.simulate_resize(size(px(560.), px(420.)));
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    let model = workspace.model.as_mut().unwrap();
                    let group = MaximizeTarget {
                        slot: "left".into(),
                        pane: "p0".into(),
                    };
                    let mut source = model.source_mut(source.source_id()).unwrap();
                    assert!(source.set_maximized(Some(&group)));
                    cx.notify();
                });
                window.draw(cx).clear(cx);
                window.draw(cx).clear(cx);
            });
            let restore = window
                .debug_bounds("group-restore-button")
                .expect("visible compact restore control");
            let viewport = window
                .debug_bounds("workspace-viewport")
                .expect("terminal viewport");
            assert!(
                f32::from(viewport.size.width) < 400.,
                "compact viewport width: {}",
                f32::from(viewport.size.width)
            );
            assert!(f32::from(restore.origin.x) >= f32::from(viewport.origin.x) - 1.);
            assert!(
                f32::from(restore.origin.x + restore.size.width)
                    <= f32::from(viewport.origin.x + viewport.size.width) + 1.,
                "Restore remains inside the compact viewport"
            );
            window.update(|_, cx| {
                let workspace = view.read(cx);
                let source = workspace.model.as_ref().unwrap().local_source();
                assert_eq!(source.presentation_root().unwrap().id().as_str(), "left");
                assert_eq!(source.snapshot().unwrap().root.id().as_str(), "split");
                assert!(GroupTarget::capture(source, "left", "p0").is_some());
                assert_eq!(
                    workspace.execution_token(source.source_id()),
                    Some(source.source_token())
                );
            });
            click(window, "group-restore-button");
            let sent = loop {
                let sent = receiver.try_recv().expect("restore sent");
                if matches!(sent.kind(), Command::SetMaximized { .. }) {
                    break sent;
                }
            };
            assert!(matches!(
                sent.kind(),
                Command::SetMaximized { target: None, .. }
            ));
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    let model = workspace.model.as_mut().unwrap();
                    let mut source = model.source_mut(source.source_id()).unwrap();
                    assert!(source.set_maximized(None));
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            assert!(window.debug_bounds("group-restore-button").is_none());
            window.update(|_, cx| {
                let workspace = view.read(cx);
                let source = workspace.model.as_ref().unwrap().local_source();
                assert_eq!(source.presentation_root().unwrap().id().as_str(), "split");
            });
        });
    }
}
