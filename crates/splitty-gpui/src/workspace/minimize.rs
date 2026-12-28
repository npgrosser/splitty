//! Tab groups and single tabs that are put aside (`workspace-model`, Native
//! Minimized Groups): the command, and the shelf under the layout on which they
//! wait. Going to one of the tabs, here or anywhere else, brings it back. A tab
//! or a group dropped on the shelf is put aside; for a drag there is one also
//! while it holds nothing.
use super::*;
use gpui_kit::component::button::ButtonCustomVariant;
use splitty_client_core::{
    notifications::Severity,
    workspace::{MinimizedEntry, ProgramState},
};

/// The shelf and a group on it, in pixels at zoom 1.
const SHELF_HEIGHT: f32 = 30.;
const GROUP_HEIGHT: f32 = 22.;
const GROUP_MIN_WIDTH: f32 = 96.;

impl Workspace {
    /// Put group `slot` aside, in which the gesture saw tab `pane`.
    pub(super) fn minimize_group(
        &mut self,
        slot: &str,
        pane: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.put_aside(slot, pane, false, window, cx);
    }

    /// Put tab `pane` of group `slot` aside if it is `alone`, or the group.
    pub(super) fn put_aside(
        &mut self,
        slot: &str,
        pane: &str,
        alone: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self.selected_model() else {
            return;
        };
        let source = model.source_token();
        if self.execution_token(source.source_id()) != Some(source) {
            self.misses_host(cx);
            return;
        }
        let Some(screen) = model.shown_screen_id() else {
            return;
        };
        let can = if alone {
            model.can_minimize_tab(slot, pane)
        } else {
            model.can_minimize(slot)
        };
        if can {
            let command = Command::Minimize {
                screen: screen.to_owned(),
                connection: model.connection_id(),
                slot: slot.to_owned(),
                pane: pane.to_owned(),
                alone,
            };
            self.send_captured(source, command, cx);
            self.focus_current(window, cx);
        }
    }

    /// Have a shelf while something is dragged that can be put aside.
    pub(super) fn want_shelf(&mut self, drag: Dragged<'_>, cx: &mut Context<Self>) {
        let wanted = self
            .selected_model()
            .is_some_and(|model| drag.can_minimize(model));
        if self.shelf_wanted != wanted {
            self.shelf_wanted = wanted;
            // It is not where the last one was.
            self.shelf_area = None;
            cx.notify();
        }
    }

    /// Where the shelf is, while there is one.
    pub(super) fn shelf_shown(&self) -> Option<Bounds<Pixels>> {
        let screen = self.selected_model()?.shown()?;
        let is_there = self.shelf_wanted || !screen.minimized().is_empty();
        self.shelf_area
            .filter(|_| is_there && screen.maximized_slot_id().is_none())
    }

    /// The layout area as far as no shelf covers it.
    pub(super) fn drop_area(&self) -> Option<Bounds<Pixels>> {
        let mut area = self.float_viewport?;
        if let Some(shelf) = self.shelf_shown() {
            let bottom = area.bottom().min(shelf.top()).max(area.top());
            area.size.height = bottom - area.top();
        }
        Some(area)
    }

    /// A tab dropped on the shelf.
    fn shelve_tab(&mut self, drag: &TabDrag, window: &mut Window, cx: &mut Context<Self>) {
        let pane = drag.origin.pane_id();
        let slot = self.selected_model().and_then(|model| model.slot_for(pane));
        let slot = slot.map(str::to_owned);
        if let Some(slot) =
            slot.filter(|_| self.takes_drop(drag.owner, drag.origin.source_token(), cx))
        {
            self.put_aside(&slot, pane, true, window, cx);
        }
    }

    /// A group dropped there.
    fn shelve_group(&mut self, drag: &GroupTabsDrag, window: &mut Window, cx: &mut Context<Self>) {
        if self.takes_drop(drag.owner, drag.origin.source_token(), cx) {
            let origin = &drag.origin;
            self.put_aside(origin.slot_id(), origin.shown_pane(), false, window, cx);
        }
    }

    /// End a drag on the shelf. Whether it is one of the Screen in sight.
    fn takes_drop(&mut self, owner: EntityId, from: SourceToken, cx: &mut Context<Self>) -> bool {
        self.drop_target = None;
        self.shelf_wanted = false;
        cx.notify();
        let here = self.selected_model().map(SourceWorkspace::source_token);
        owner == cx.entity().entity_id()
            && here == Some(from)
            && !GlobalState::is_in_deferred_context(cx)
    }

    /// The same for the group with the focus, from a key or the palette.
    pub(super) fn minimize_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.selected_model().and_then(|model| {
            let slot = model.focused_slot_id()?.to_owned();
            Some((slot, model.focused_pane()?.to_owned()))
        });
        if let Some((slot, pane)) = focused {
            self.minimize_group(&slot, &pane, window, cx);
        }
    }

    /// The same for a floating group, from its header.
    pub(super) fn minimize_float(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((slot, pane)) = self.shown_in_float(id) {
            self.minimize_group(&slot, &pane, window, cx);
        }
    }

    /// Have back what was put aside last.
    pub(super) fn restore_minimized(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.selected_model().and_then(|model| {
            let screen = model.shown()?;
            let pane = screen.minimized().last()?.shown;
            let screen = model.screen_key(screen.screen_id());
            Some((model.source_token(), screen, pane.to_owned()))
        });
        if let Some((source, screen, pane)) = last {
            self.send_captured(source, Command::Select { screen, pane }, cx);
            self.focus_current(window, cx);
        }
    }

    /// What is put aside, in a row under the layout; none while there is
    /// nothing, and behind a maximized view. A drag gets an empty one, over the
    /// lower edge of the layout: no terminal changes its size for it.
    pub(super) fn render_shelf(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let source = self.selected_model()?;
        let screen = source.shown()?;
        let entries = screen.minimized();
        let is_empty = entries.is_empty();
        if is_empty && !self.shelf_wanted || screen.maximized_slot_id().is_some() {
            return None;
        }
        let entries: Vec<_> = entries
            .iter()
            .filter_map(|entry| self.render_minimized(source, entry, cx))
            .collect();
        let appearance = &self.appearance;
        let entity = cx.entity();
        let is_target = self.drop_target == Some(DropTarget::Shelf);
        let shelf = div()
            .id("group-shelf")
            .when(cfg!(all(test, feature = "ui-test-support")), |shelf| {
                shelf.debug_selector(|| "group-shelf".into())
            })
            .flex()
            .flex_none()
            .items_center()
            .gap(chrome_rems(6.))
            .h(chrome_rems(SHELF_HEIGHT))
            .pl(chrome_rems(12.))
            .pr(chrome_rems(8.))
            .overflow_x_scroll()
            .bg(appearance.raised_bg())
            .edged_subtle(appearance, Relief::Etched, Sides::TOP)
            .text_size(chrome_rems(appearance.tab_font_size))
            .on_drop(cx.listener(|this, drag: &TabDrag, window, cx| {
                this.shelve_tab(drag, window, cx);
            }))
            .on_drop(cx.listener(|this, drag: &GroupTabsDrag, window, cx| {
                this.shelve_group(drag, window, cx);
            }))
            .child(
                div()
                    .flex_none()
                    .mr(chrome_rems(4.))
                    .text_color(rgb(appearance.muted))
                    .child(if is_empty {
                        "Drop here to minimize"
                    } else {
                        "Minimized"
                    }),
            )
            .children(entries);
        // Around the row, which scrolls: the place and the mark of a drop.
        Some(
            div()
                .relative()
                .flex_none()
                .when(is_empty, |shelf| {
                    shelf
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .occlude()
                        .bg(rgb(appearance.raised))
                })
                .child(shelf)
                .child(
                    canvas(
                        move |bounds, _, cx| {
                            entity.update(cx, |this, _| this.shelf_area = Some(bounds));
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
                .when(is_target, |shelf| {
                    shelf.child(
                        div()
                            .when(cfg!(all(test, feature = "ui-test-support")), |mark| {
                                mark.debug_selector(|| "group-shelf-target".into())
                            })
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .bg(rgba(appearance.hover_overlay))
                            .when_some(appearance.drag_over_border, |mark, border| {
                                bordered(mark, px(border.width)).border_color(rgb(border.color))
                            }),
                    )
                })
                .into_any_element(),
        )
    }

    /// A group or a tab on the shelf: the tab to go to, which is one that has
    /// something to say where there is one, and how many more there are.
    fn render_minimized(
        &self,
        source: &SourceWorkspace,
        entry: &MinimizedEntry<'_>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = |pane: &str| {
            let status = self.tab_program_status(&source.pane_key(pane))?;
            Some(status.state())
        };
        let says = |wanted: &[ProgramState]| {
            let mut panes = entry.tabs.iter().map(|pane| pane.as_str());
            panes.find(|pane| state(pane).is_some_and(|state| wanted.contains(&state)))
        };
        let pane = says(&[ProgramState::Blocked])
            .or_else(|| says(&[ProgramState::Error, ProgramState::Done]))
            .unwrap_or(entry.shown);
        let waits = state(pane) == Some(ProgramState::Blocked);
        let id = entry.tabs.iter().find(|id| id.as_str() == pane)?;
        let title = source.snapshot()?.panes.get(*id)?.title.clone();
        let title = self
            .page_title(&source.pane_key(pane), cx)
            .or(title.filter(|title| !title.is_empty()))
            .unwrap_or_else(|| {
                let number = source.tab_number(pane).unwrap_or(1);
                format!("Terminal {number}")
            });
        let more = entry.tabs.len() - 1;
        let appearance = &self.appearance;
        let warning = super::unread::severity_color(Severity::Warning, cx);
        let (fill, border, text) = if waits {
            let border = warning.opacity(0.6);
            (warning.opacity(0.14), border, appearance.text)
        } else {
            let border = appearance.subtle_border_rgba().into();
            (transparent_black(), border, appearance.secondary)
        };
        let hover = if waits {
            warning.opacity(0.24)
        } else {
            appearance.hover_bg().into()
        };
        let note = if waits {
            Some((program_status::WAITING.to_owned(), warning))
        } else {
            let more = (more > 0).then(|| format!("+{more}"));
            more.map(|more| (more, rgb(appearance.muted).into()))
        };
        let (icon, label) = drawer::split_title_icon(&title);
        let mark = self.render_tab_mark(&source.pane_key(pane), icon, cx);
        let key = self.current_layout_key(entry.id())?;
        let screen = key.screen().clone();
        let token = source.source_token();
        let target = pane.to_owned();
        let bounds_key = key.clone();
        let selector = entry.id().to_owned();
        let is_tab = entry.tab.is_some();
        let entity = cx.entity();
        let button = SharedString::from(format!("minimized-{key}"));
        let clicked = button.clone();
        let button = Button::new(button)
            .when(cfg!(all(test, feature = "ui-test-support")), |button| {
                button.debug_selector(move || format!("minimized-{selector}"))
            })
            .accessibility_label(match more {
                _ if is_tab => format!("Restore the tab {title}"),
                0 => format!("Restore the group of {title}"),
                1 => format!("Restore the group of {title} and another tab"),
                more => format!("Restore the group of {title} and {more} other tabs"),
            })
            .tooltip(if waits {
                "A program is waiting for you"
            } else if is_tab {
                "Restore this tab"
            } else {
                "Restore this group"
            })
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(border)
                    .foreground(rgb(appearance.text).into())
                    .hover(hover)
                    .active(hover),
            )
            .focus_ring(focus_visible(cx))
            .disabled(!self.looks_ready(token))
            .w_full()
            .h(chrome_rems(GROUP_HEIGHT))
            .px(chrome_rems(9.))
            .map(|button| Styled::rounded(button, chrome_rems(appearance.corner(6.))))
            .bg(fill)
            .text_color(rgb(text))
            .when(appearance.bevel.is_none(), |button| {
                button.border_1().border_color(border)
            })
            .child(
                div()
                    .flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(chrome_rems(6.))
                    .text_size(chrome_rems(appearance.tab_font_size))
                    .child(screen_motion::tab_label(mark, label).flex_1())
                    .when_some(note, |label, (note, color)| {
                        label.child(div().flex_none().text_color(color).child(note))
                    }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                // The next group moves up under the pointer.
                if !this.click_button(&clicked, event.click_count()) {
                    return;
                }
                let command = Command::Select {
                    screen: screen.clone(),
                    pane: target.clone(),
                };
                this.send_captured(token, command, cx);
                this.focus_current(window, cx);
            }));
        Some(
            div()
                .relative()
                .flex_initial()
                .min_w(chrome_rems(GROUP_MIN_WIDTH))
                .max_w(chrome_rems(screen_motion::TAB_MAX_WIDTH))
                .child(
                    canvas(
                        move |bounds, _, cx| {
                            entity.update(cx, |this, _| {
                                this.shelf_bounds.insert(bounds_key.clone(), bounds);
                            })
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .child(button)
                .into_any_element(),
        )
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod view_tests;
