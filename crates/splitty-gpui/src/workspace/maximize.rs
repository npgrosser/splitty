//! Seeing a tab group alone (`client-connections`, Native Local Group
//! Maximization): the clicks and commands that begin and end it.
use super::*;

pub(super) mod look;

/// What the first click of a row hit in the header of a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum HeaderClick {
    /// A tab bar: one of its tabs, or the empty part.
    Bar(LayoutKey),
    /// The header of a floating group.
    Float(String),
    Button(SharedString),
}

// The first click of a row can bring something else under the pointer: the
// next tab when one closes, a scrolled tab bar, the buttons of another group
// when the layout comes back. So what a further click does depends on what
// the first one hit, not on what is under it.
impl Workspace {
    /// Take the click on the tab bar `bar`, one of its tabs or the empty part,
    /// the `clicks`th of a row. Every second click of a row that began in this
    /// bar shows its group alone, or brings the layout back. True for the first
    /// click, which has its usual effect.
    pub(super) fn click_bar(
        &mut self,
        bar: &LayoutKey,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let click = HeaderClick::Bar(bar.clone());
        if clicks <= 1 {
            self.header_click = Some(click);
            return true;
        }
        if clicks % 2 == 0 && self.header_click == Some(click) {
            self.toggle_maximized(bar.node_id(), window, cx);
        }
        false
    }

    /// Take a click on the button that brings the layout back. It can appear
    /// under a row of clicks that began in its bar.
    pub(super) fn click_restore(
        &mut self,
        bar: &LayoutKey,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if clicks > 1 {
            self.click_bar(bar, clicks, window, cx);
        } else {
            self.header_click = None;
            self.toggle_maximized(bar.node_id(), window, cx);
        }
    }

    /// Whether the click on `button` of a group's header, the `clicks`th of a
    /// row, is meant for it.
    pub(super) fn click_button(&mut self, button: &SharedString, clicks: usize) -> bool {
        let button = HeaderClick::Button(button.clone());
        if clicks <= 1 {
            self.header_click = Some(button);
            return true;
        }
        self.header_click == Some(button)
    }

    /// The same for a `button` inside the tabs of `bar`, which selecting a tab
    /// can bring under the pointer. A row of clicks that began in the bar goes on
    /// there.
    pub(super) fn click_tab_button(
        &mut self,
        bar: &LayoutKey,
        button: &str,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let button = SharedString::from(format!("{button}-{bar}"));
        let meant = self.click_button(&button, clicks);
        if !meant {
            self.click_bar(bar, clicks, window, cx);
        }
        meant
    }

    /// Whether the press on the header of floating group `id`, the `clicks`th
    /// of a row, makes a double click there.
    pub(super) fn double_clicks_float(&mut self, id: &str, clicks: usize) -> bool {
        let float = HeaderClick::Float(id.to_owned());
        if clicks <= 1 {
            self.header_click = Some(float);
            return false;
        }
        clicks == 2 && self.header_click == Some(float)
    }

    /// A press that begins a new row forgets the one before, whatever it hits.
    pub(super) fn forget_click(&mut self, event: &MouseDownEvent) {
        if event.click_count <= 1 {
            self.header_click = None;
        }
    }

    /// Show group `slot` alone. While something is maximized, bring the whole
    /// layout back instead.
    pub(super) fn toggle_maximized(
        &mut self,
        slot: &str,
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
        let target = if model.maximized_slot_id().is_some() {
            None
        } else {
            let group = presented_slot_by_id(model, slot).filter(|_| model.can_maximize(slot));
            let Some(pane) = group.and_then(|group| model.selected_pane(group)) else {
                return;
            };
            Some(MaximizeTarget {
                slot: slot.to_owned(),
                pane: pane.to_owned(),
            })
        };
        let Some(screen) = model.shown_screen_id() else {
            return;
        };
        match self.commands.try_send(WorkerCommand::new(
            source,
            Command::SetMaximized {
                screen: screen.to_owned(),
                connection: model.connection_id(),
                target,
            },
        )) {
            Ok(()) => self.focus_current(window, cx),
            Err(error) => {
                self.status = format!("Action not sent: {error}");
                cx.notify();
            }
        }
    }

    /// The same for the group with the focus, from a key or the palette.
    pub(super) fn toggle_maximized_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.selected_model().and_then(|model| {
            let slot = model.focused_slot_id()?;
            Some(slot.to_owned())
        });
        if let Some(slot) = focused {
            self.toggle_maximized(&slot, window, cx);
        }
    }

    /// The same for a floating group, from its header.
    pub(super) fn maximize_float(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((slot, _)) = self.shown_in_float(id) {
            self.toggle_maximized(&slot, window, cx);
        }
    }

    /// The group of floating entry `id` that has the focus, else its first
    /// one, and the tab it shows.
    pub(super) fn shown_in_float(&self, id: &str) -> Option<(String, String)> {
        let model = self.selected_model()?;
        let entry = model.floating(id)?;
        model
            .focused_slot_id()
            .and_then(|slot| slot_by_id(&entry.root, slot))
            .and_then(|node| Some((node.id().to_string(), model.selected_pane(node)?.to_owned())))
            .or_else(|| first_selected_slot(model, &entry.root))
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
pub(super) mod view_tests;
