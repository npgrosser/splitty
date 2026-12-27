//! Tab groups that are put aside (`workspace-model`, Native Minimized Groups):
//! the command, and the shelf under the layout on which they wait. Going to
//! one of their tabs, here or anywhere else, brings a group back.
use super::*;
use gpui_kit::component::button::ButtonCustomVariant;
use splitty_client_core::{notifications::Severity, workspace::ProgramState};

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
        if model.can_minimize(slot) {
            let command = Command::Minimize {
                screen: screen.to_owned(),
                connection: model.connection_id(),
                slot: slot.to_owned(),
                pane: pane.to_owned(),
            };
            self.send_captured(source, command, cx);
            self.focus_current(window, cx);
        }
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

    /// Have the group back that was put aside last.
    pub(super) fn restore_minimized(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.selected_model().and_then(|model| {
            let screen = model.shown()?;
            let pane = screen.selected_pane(screen.minimized_groups().last()?)?;
            let screen = model.screen_key(screen.screen_id());
            Some((model.source_token(), screen, pane.to_owned()))
        });
        if let Some((source, screen, pane)) = last {
            self.send_captured(source, Command::Select { screen, pane }, cx);
            self.focus_current(window, cx);
        }
    }

    /// The groups put aside, in a row under the layout; none while there are
    /// none, and behind a maximized view.
    pub(super) fn render_shelf(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let source = self.selected_model()?;
        let screen = source.shown()?;
        let groups = screen.minimized_groups();
        if groups.is_empty() || screen.maximized_slot_id().is_some() {
            return None;
        }
        let groups: Vec<_> = groups
            .into_iter()
            .filter_map(|group| self.render_minimized(source, group, cx))
            .collect();
        let appearance = &self.appearance;
        Some(
            div()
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
                .child(
                    div()
                        .flex_none()
                        .mr(chrome_rems(4.))
                        .text_color(rgb(appearance.muted))
                        .child("Minimized"),
                )
                .children(groups)
                .into_any_element(),
        )
    }

    /// A group on the shelf: the tab to go to, which is one that has something
    /// to say where there is one, and how many more it has.
    fn render_minimized(
        &self,
        source: &SourceWorkspace,
        group: &LayoutNode,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let LayoutNode::Slot { id, pane_ids, .. } = group else {
            return None;
        };
        let state = |pane: &str| {
            let status = self.tab_program_status(&source.pane_key(pane))?;
            Some(status.state())
        };
        let says = |wanted: &[ProgramState]| {
            let mut panes = pane_ids.iter().map(|pane| pane.as_str());
            panes.find(|pane| state(pane).is_some_and(|state| wanted.contains(&state)))
        };
        let pane = says(&[ProgramState::Blocked])
            .or_else(|| says(&[ProgramState::Error, ProgramState::Done]))
            .or_else(|| source.selected_pane(group))?;
        let waits = state(pane) == Some(ProgramState::Blocked);
        let index = pane_ids.iter().position(|id| id.as_str() == pane)?;
        let title = source
            .snapshot()?
            .panes
            .get(&pane_ids[index])?
            .title
            .clone();
        let title = self
            .page_title(&source.pane_key(pane), cx)
            .or(title.filter(|title| !title.is_empty()))
            .unwrap_or_else(|| format!("Terminal {}", index + 1));
        let more = pane_ids.len() - 1;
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
        let key = self.current_layout_key(id.as_str())?;
        let screen = key.screen().clone();
        let token = source.source_token();
        let target = pane.to_owned();
        let bounds_key = key.clone();
        let selector = id.to_string();
        let entity = cx.entity();
        let button = SharedString::from(format!("minimized-{key}"));
        let clicked = button.clone();
        let button = Button::new(button)
            .when(cfg!(all(test, feature = "ui-test-support")), |button| {
                button.debug_selector(move || format!("minimized-{selector}"))
            })
            .accessibility_label(match more {
                0 => format!("Restore the group of {title}"),
                1 => format!("Restore the group of {title} and another tab"),
                more => format!("Restore the group of {title} and {more} other tabs"),
            })
            .tooltip(if waits {
                "A program is waiting for you"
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
