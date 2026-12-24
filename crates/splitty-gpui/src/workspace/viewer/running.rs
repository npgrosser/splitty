//! An HTML document with its scripts running, in place of its inert rendering.
//!
//! Running is the user's choice for one document in one pane. Another document
//! in the pane, a pane opened anew and a new start of the app begin with the
//! inert rendering again.
#[cfg(all(test, feature = "ui-test-support"))]
mod tests;

use super::*;
use crate::web_view::{Focused, Look, WebView};

pub(super) struct Running {
    /// The document that the user chose to run.
    name: String,
    view: Entity<WebView>,
    _events: [Subscription; 2],
}

impl ViewerPane {
    /// The running document, while it is what the pane shows.
    pub(super) fn shown_running(&self) -> Option<&Running> {
        self.running
            .as_ref()
            .filter(|_| !self.show_source && self.failure.is_none())
    }

    /// Hands the running document its new version, and ends it when the pane
    /// shows something else. It waits for a file that cannot be read.
    pub(super) fn keep_running(&mut self, name: &str, cx: &mut App) {
        match (&self.running, self.runnable()) {
            (Some(running), Some(text)) if running.name == name => {
                running.view.update(cx, |view, cx| view.load(text, cx));
            }
            (Some(running), None) if running.name == name && self.failure.is_some() => {}
            _ => self.running = None,
        }
    }

    /// The document, if it may have scripts to run.
    fn runnable(&self) -> Option<Arc<str>> {
        self.text.clone().filter(|_| self.html)
    }
}

impl Workspace {
    fn document_look(&self) -> Look {
        Look {
            dark: self.appearance.scheme == ColorScheme::Dark,
            background: rgb(self.appearance.surface).into(),
            zoom: self.appearance.zoom.window_scale(),
        }
    }

    fn toggle_running(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .viewer_source(key.pane_id())
            .map(|source| describe(&source).name);
        let look = self.document_look();
        let Some(entry) = self.viewers.get_mut(key) else {
            return;
        };
        cx.notify();
        if entry.running.take().is_some() {
            // The click has taken the keyboard from whoever had it.
            self.focus_current(window, cx);
            return;
        }
        let (Some(name), Some(text)) = (name, entry.runnable()) else {
            return;
        };
        let view = cx.new(|cx| WebView::new(text, look, window, cx));
        let pane = key.clone();
        entry.show_source = false;
        entry.running = Some(Running {
            name,
            _events: [
                cx.observe(&view, |_, _, cx| cx.notify()),
                // A click in the document gives it the keyboard, and with it
                // its pane the focus.
                cx.subscribe_in(&view, window, move |this, _, _: &Focused, window, cx| {
                    let is_unfocused = this.selected_model().is_some_and(|model| {
                        model.pane_key(pane.pane_id()) == pane
                            && model.focused_pane() != Some(pane.pane_id())
                    });
                    if is_unfocused {
                        this.select(pane.pane_id(), window, cx);
                    }
                }),
            ],
            view,
        });
        // Whoever has it run wants to use it.
        self.select(key.pane_id(), window, cx);
    }

    /// Lets running documents follow the theme and the zoom.
    pub(in crate::workspace) fn sync_running_documents(&self, cx: &mut Context<Self>) {
        let look = self.document_look();
        for running in self
            .viewers
            .values()
            .filter_map(|entry| entry.running.as_ref())
        {
            running.view.update(cx, |view, cx| view.set_look(look, cx));
        }
    }

    pub(in crate::workspace) fn focused_viewer(&self) -> Option<&ViewerPane> {
        let model = self.selected_model()?;
        self.viewers.get(&model.pane_key(model.focused_pane()?))
    }

    /// Gives the keyboard to the running document of the focused pane, if it
    /// shows one.
    pub(in crate::workspace) fn focus_running_document(
        &self,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let running = self.focused_viewer().and_then(ViewerPane::shown_running);
        let Some(running) = running.filter(|running| running.view.read(cx).failure().is_none())
        else {
            return false;
        };
        running.view.update(cx, |view, cx| view.focus(window, cx));
        true
    }

    /// Whether the window itself uses the keys at present.
    fn uses_keys(&self, cx: &App) -> bool {
        self.destination != Destination::Screens
            || self.arrange.is_some()
            || self.drawer_popover.is_some()
            || self.float_gesture.is_some()
            || self.palette.is_some()
            || self.picture.is_some()
            || self.profile_picker.is_some()
            || self.rename.is_some()
            || self.tab_context_menu.is_some()
            || self.template_dialog.is_some()
            || self.terminal_menu.is_some()
            || cx.has_active_drag()
    }

    /// Keeps the keyboard from a running document while the window uses the
    /// keys itself, since a document sees them first. Otherwise the document of
    /// the focused pane has it, also after a click beside it, which leaves the
    /// keyboard with the window.
    pub(in crate::workspace) fn settle_document_keyboard(&self, window: &mut Window, cx: &mut App) {
        let Some(running) = self.focused_viewer().and_then(ViewerPane::shown_running) else {
            return;
        };
        if self.uses_keys(cx) {
            if running.view.read(cx).has_keyboard(window, cx) {
                self.focus.focus(window, cx);
            }
        } else if self.focus.is_focused(window) {
            self.focus_running_document(window, cx);
        }
    }

    /// The switch between the inert rendering and the running document, where
    /// the pane shows HTML and the system has an engine for it.
    pub(super) fn render_run_toggle(
        &self,
        key: &PaneKey,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let entry = self.viewers.get(key)?;
        let runs = entry.running.is_some();
        if !runs && (entry.runnable().is_none() || !WebView::is_available()) {
            return None;
        }
        let colors = &self.appearance;
        let toggle = key.clone();
        Some(
            div()
                .id(SharedString::from(format!("viewer-run-{key}")))
                .debug_selector(|| "viewer-run".into())
                .flex_none()
                .px(chrome_rems(6.))
                .py(chrome_rems(2.))
                .rounded(chrome_rems(colors.corner(4.)))
                .cursor_pointer()
                .text_color(rgb(colors.secondary))
                .hover(|style| style.bg(rgba(colors.hover_overlay)))
                .child(if runs { "Stop scripts" } else { "Run scripts" })
                .on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.toggle_running(&toggle, window, cx)
                    }),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_running(&self, key: &PaneKey, cx: &mut Context<Self>) -> AnyElement {
        let Some(running) = self
            .viewers
            .get(key)
            .and_then(|entry| entry.running.as_ref())
        else {
            return div().into_any_element();
        };
        let Some(failure) = running.view.read(cx).failure() else {
            return running.view.clone().into_any_element();
        };
        let colors = &self.appearance;
        let view = running.view.clone();
        div()
            .flex()
            .flex_col()
            .items_start()
            .child(
                div()
                    .p(chrome_rems(14.))
                    .text_size(chrome_rems(12.))
                    .text_color(rgb(colors.secondary))
                    .child(failure),
            )
            .child(
                div()
                    .id(SharedString::from(format!("viewer-run-again-{key}")))
                    .debug_selector(|| "viewer-run-again".into())
                    .ml(chrome_rems(14.))
                    .px(chrome_rems(8.))
                    .py(chrome_rems(4.))
                    .rounded(chrome_rems(colors.corner(4.)))
                    .edged(colors, Relief::Raised)
                    .text_size(chrome_rems(12.))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(colors.hover_overlay)))
                    .child("Run again")
                    .on_click(move |_, window, cx| {
                        view.update(cx, |view, cx| view.restart(window, cx))
                    }),
            )
            .into_any_element()
    }
}
